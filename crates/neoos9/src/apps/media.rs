//! Media Player: movies, music and pictures, in the manner of QuickTime
//! Player and PictureViewer. Movies and sound play through ffmpeg (decoded
//! in the background, paced to a clock, sound through PulseAudio,
//! PipeWire or ALSA); pictures open directly.

use super::common_menu;
use neoui::{App, Cx, Key, Menu, MenuItem, Ui, WinId, WindowSpec};
use platinum::{font, gray, icons, Image, Rect, BLACK, WHITE};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The movie controller's height (QuickTime's was 16).
const CTRL_H: i32 = 16;
const BTN: i32 = 16;
/// Room for the window's grow box at the controller's right end.
const GROW: i32 = 15;
const RATE: u32 = 44100;
/// Sound reaches the speakers about this much after it's written.
const AUDIO_LAG: f64 = 0.09;

pub fn run(args: Vec<String>) {
    neoui::run("Media Player", "NeoOS9-Media", icons::icon("app-media", 32), |cx| {
        let mut m = Media { docs: vec![] };
        let files: Vec<PathBuf> = args.iter().map(PathBuf::from).filter(|p| p.exists()).collect();
        if files.is_empty() {
            cx.ask_open(None, "open", dirs_movies());
        }
        for f in files {
            m.open(cx, &f);
        }
        m
    });
}

fn dirs_movies() -> Option<PathBuf> {
    let h = platinum::theme::home();
    ["Videos", "Movies", "Pictures"].iter().map(|d| h.join(d)).find(|p| p.is_dir()).or(Some(h))
}

fn ffmpeg_ok() -> bool {
    neoui::xdg::which("ffmpeg").is_some() && neoui::xdg::which("ffprobe").is_some()
}

// ---- probing ---------------------------------------------------------------------

#[derive(Clone, Default, Debug)]
struct Probe {
    w: i32,
    h: i32,
    fps: f64,
    dur: f64,
    video: bool,
    audio: bool,
    /// More than one frame (a movie, an animated GIF).
    frames: u64,
    title: String,
    artist: String,
}

fn probe(p: &Path) -> Option<Probe> {
    let o = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "stream=codec_type,width,height,avg_frame_rate,r_frame_rate,nb_frames,disposition:stream_side_data=rotation:format=duration:format_tags=title,artist", "-of", "default=nw=1"])
        .arg(p)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&o.stdout);
    let mut pr = Probe::default();
    let mut cur_video = false;
    let mut attached = false;
    let mut rot = 0;
    let rate = |v: &str| -> f64 {
        let (a, b) = v.split_once('/').unwrap_or((v, "1"));
        let (a, b): (f64, f64) = (a.parse().unwrap_or(0.0), b.parse().unwrap_or(1.0));
        if b > 0.0 { a / b } else { 0.0 }
    };
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        match k {
            "codec_type" => {
                cur_video = v == "video";
                attached = false;
                if v == "audio" {
                    pr.audio = true;
                }
            }
            "DISPOSITION:attached_pic" if v == "1" => attached = true,
            "width" if cur_video && pr.w == 0 => pr.w = v.parse().unwrap_or(0),
            "height" if cur_video && pr.h == 0 => {
                pr.h = v.parse().unwrap_or(0);
                pr.video = pr.w > 0 && !attached;
            }
            "avg_frame_rate" | "r_frame_rate" if cur_video && pr.fps == 0.0 => pr.fps = rate(v),
            "nb_frames" if cur_video && pr.frames == 0 => pr.frames = v.parse().unwrap_or(0),
            "rotation" => rot = v.parse::<f64>().unwrap_or(0.0) as i32,
            "duration" => pr.dur = v.parse().unwrap_or(0.0),
            "TAG:title" => pr.title = v.to_string(),
            "TAG:artist" => pr.artist = v.to_string(),
            _ => {}
        }
    }
    // Cover art is not a movie.
    if attached && pr.audio {
        pr.video = false;
    }
    if rot.rem_euclid(180) == 90 {
        std::mem::swap(&mut pr.w, &mut pr.h);
    }
    if !(1.0..=120.0).contains(&pr.fps) {
        pr.fps = 30.0;
    }
    pr.fps = pr.fps.min(60.0);
    if pr.dur.is_nan() {
        pr.dur = 0.0;
    }
    (pr.video || pr.audio).then_some(pr)
}

// ---- playing -----------------------------------------------------------------------

/// The playback clock, in seconds of media time.
#[derive(Clone, Copy)]
struct Clock {
    media: f64,
    at: Instant,
    paused: bool,
}

impl Clock {
    fn now(&self) -> f64 {
        if self.paused {
            self.media
        } else {
            self.media + self.at.elapsed().as_secs_f64()
        }
    }
}

#[derive(Default)]
struct Shared {
    frame: Option<Image>,
    video_done: bool,
    audio_done: bool,
}

/// One run of the decoders, from one point in the movie.
struct Pipe {
    stop: Arc<AtomicBool>,
    pids: Arc<Mutex<Vec<u32>>>,
}

impl Drop for Pipe {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for &pid in self.pids.lock().unwrap().iter() {
            unsafe {
                libc::kill(pid as i32, libc::SIGKILL);
            }
        }
    }
}

fn track(pids: &Arc<Mutex<Vec<u32>>>, c: &Child) {
    pids.lock().unwrap().push(c.id());
}

fn audio_out() -> Option<Child> {
    let players: [&[&str]; 3] = [
        &["pacat", "--playback", "--raw", "--format=s16le", "--rate=44100", "--channels=2", "--latency-msec=60", "--client-name=NeoOS Media Player", "--stream-name=Media"],
        &["pw-cat", "--playback", "--raw", "--format", "s16", "--rate", "44100", "--channels", "2", "--latency", "60ms", "-"],
        &["aplay", "-q", "-t", "raw", "-f", "S16_LE", "-r", "44100", "-c", "2", "--buffer-time=80000"],
    ];
    for p in players {
        if neoui::xdg::which(p[0]).is_none() {
            continue;
        }
        if let Ok(c) = Command::new(p[0]).args(&p[1..]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            return Some(c);
        }
    }
    None
}

struct Movie {
    pr: Probe,
    clock: Arc<Mutex<Clock>>,
    shared: Arc<Mutex<Shared>>,
    pipe: Option<Pipe>,
    volume: Arc<AtomicU32>,
    muted: Arc<AtomicBool>,
    /// The size frames are decoded at (logical), and a pending change.
    dsize: (i32, i32),
    want: Option<((i32, i32), Instant)>,
    /// Scrubbing: whether it was playing, and the last preview.
    scrub: Option<(bool, Instant)>,
    looping: bool,
    waker: neoui::Waker,
}

impl Movie {
    fn now(&self) -> f64 {
        self.clock.lock().unwrap().now().clamp(0.0, self.pr.dur.max(0.0))
    }
    fn paused(&self) -> bool {
        self.clock.lock().unwrap().paused
    }

    /// (Re)start the decoders at `t`.
    fn start(&mut self, path: &Path, t: f64, paused: bool) {
        self.pipe = None;
        let t = if self.pr.dur > 0.0 { t.clamp(0.0, (self.pr.dur - 0.05).max(0.0)) } else { t.max(0.0) };
        *self.clock.lock().unwrap() = Clock { media: t, at: Instant::now(), paused };
        {
            let mut s = self.shared.lock().unwrap();
            s.video_done = !self.pr.video;
            s.audio_done = !self.pr.audio;
        }
        let pipe = Pipe { stop: Arc::new(AtomicBool::new(false)), pids: Arc::new(Mutex::new(vec![])) };
        if self.pr.video && self.dsize.0 > 0 && self.dsize.1 > 0 {
            let (path, stop, pids, clock, shared, waker) = (path.to_path_buf(), pipe.stop.clone(), pipe.pids.clone(), self.clock.clone(), self.shared.clone(), self.waker.clone());
            let (w, h, fps) = (self.dsize.0, self.dsize.1, self.pr.fps);
            let lag = if self.pr.audio { AUDIO_LAG } else { 0.0 };
            std::thread::spawn(move || video_thread(&path, t, w, h, fps, lag, stop, pids, clock, shared, waker));
        }
        if self.pr.audio {
            let (path, stop, pids, clock, shared, waker, vol, muted) = (path.to_path_buf(), pipe.stop.clone(), pipe.pids.clone(), self.clock.clone(), self.shared.clone(), self.waker.clone(), self.volume.clone(), self.muted.clone());
            std::thread::spawn(move || audio_thread(&path, t, stop, pids, clock, shared, waker, vol, muted));
        }
        self.pipe = Some(pipe);
    }

    fn set_paused(&mut self, path: &Path, paused: bool) {
        let mut c = self.clock.lock().unwrap();
        if c.paused == paused {
            return;
        }
        let now = c.now();
        let ended = self.pr.dur > 0.0 && now >= self.pr.dur - 0.06;
        *c = Clock { media: now, at: Instant::now(), paused };
        drop(c);
        // Play at the end: start over.
        if !paused && (ended || self.pipe.is_none()) {
            self.start(path, if ended { 0.0 } else { now }, false);
        }
    }

    fn seek(&mut self, path: &Path, t: f64) {
        let paused = self.paused();
        self.start(path, t, paused);
    }
}

#[allow(clippy::too_many_arguments)]
fn video_thread(path: &Path, t: f64, w: i32, h: i32, fps: f64, lag: f64, stop: Arc<AtomicBool>, pids: Arc<Mutex<Vec<u32>>>, clock: Arc<Mutex<Clock>>, shared: Arc<Mutex<Shared>>, waker: neoui::Waker) {
    let child = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-ss", &format!("{t:.3}"), "-i"])
        .arg(path)
        .args(["-map", "0:v:0", "-an", "-sn", "-vf", &format!("fps={fps:.4},scale={w}:{h}:flags=bicubic"), "-f", "rawvideo", "-pix_fmt", "bgra", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        shared.lock().unwrap().video_done = true;
        waker.wake();
        return;
    };
    track(&pids, &child);
    let mut out = child.stdout.take().unwrap();
    let size = (w * h * 4) as usize;
    let mut buf = vec![0u8; size];
    let mut n: u64 = 0;
    loop {
        if stop.load(Ordering::Relaxed) || out.read_exact(&mut buf).is_err() {
            break;
        }
        let pts = t + n as f64 / fps;
        n += 1;
        // Wait for the frame's moment (the first frame shows at once, so a
        // paused movie or a scrub shows where it is).
        let mut late = false;
        if n > 1 {
            loop {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let c = *clock.lock().unwrap();
                let now = c.now() - lag;
                if c.paused {
                    std::thread::sleep(Duration::from_millis(15));
                    continue;
                }
                if pts <= now + 0.004 {
                    late = pts < now - 0.2;
                    break;
                }
                std::thread::sleep(Duration::from_secs_f64((pts - now).min(0.02)));
            }
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if late {
            continue;
        }
        let mut img = Image::new(w, h);
        for (i, c) in buf.chunks_exact(4).enumerate() {
            img.px[i] = u32::from_le_bytes([c[0], c[1], c[2], 0xFF]);
        }
        shared.lock().unwrap().frame = Some(img);
        waker.wake();
    }
    let _ = child.kill();
    let _ = child.wait();
    if !stop.load(Ordering::Relaxed) {
        shared.lock().unwrap().video_done = true;
        waker.wake();
    }
}

#[allow(clippy::too_many_arguments)]
fn audio_thread(path: &Path, t: f64, stop: Arc<AtomicBool>, pids: Arc<Mutex<Vec<u32>>>, clock: Arc<Mutex<Clock>>, shared: Arc<Mutex<Shared>>, waker: neoui::Waker, volume: Arc<AtomicU32>, muted: Arc<AtomicBool>) {
    let dec = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-ss", &format!("{t:.3}"), "-i"])
        .arg(path)
        .args(["-map", "0:a:0", "-vn", "-sn", "-f", "s16le", "-ac", "2", "-ar", &RATE.to_string(), "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let (Ok(mut dec), Some(mut out)) = (dec, audio_out()) else {
        shared.lock().unwrap().audio_done = true;
        waker.wake();
        return;
    };
    track(&pids, &dec);
    track(&pids, &out);
    let mut src = dec.stdout.take().unwrap();
    let mut sink = out.stdin.take().unwrap();
    let mut buf = vec![0u8; 4096];
    let mut written: u64 = 0;
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let c = *clock.lock().unwrap();
        if c.paused {
            std::thread::sleep(Duration::from_millis(15));
            continue;
        }
        // Don't run ahead of the clock (the output only buffers a little).
        let ahead = t + written as f64 / (RATE as f64 * 4.0) - c.now();
        if ahead > 0.25 {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        let n = match src.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n & !3,
        };
        let v = if muted.load(Ordering::Relaxed) { 0 } else { volume.load(Ordering::Relaxed).min(100) as i32 };
        let gain = v * v; // out of 10000, on a curve
        if gain < 10000 {
            for s in buf[..n].chunks_exact_mut(2) {
                let x = i16::from_le_bytes([s[0], s[1]]) as i32 * gain / 10000;
                s.copy_from_slice(&(x as i16).to_le_bytes());
            }
        }
        if sink.write_all(&buf[..n]).is_err() {
            break;
        }
        written += n as u64;
    }
    drop(sink);
    let _ = dec.kill();
    let _ = dec.wait();
    if stop.load(Ordering::Relaxed) {
        let _ = out.kill();
    }
    let _ = out.wait();
    if !stop.load(Ordering::Relaxed) {
        shared.lock().unwrap().audio_done = true;
        waker.wake();
    }
}

// ---- pictures ----------------------------------------------------------------------

struct Picture {
    img: Image,
    /// None: fit the window.
    zoom: Option<f32>,
    rot: i32,
    cache: Option<((i32, i32, i32), Image)>,
}

fn is_picture(p: &Path) -> bool {
    neoui::xdg::file_kind(p).0 == "picture"
}

pub(crate) fn load_picture(p: &Path) -> Option<Image> {
    if let Some(i) = neoui::xdg::load_image(p, 1024) {
        return Some(i);
    }
    if !ffmpeg_ok() {
        return None;
    }
    let pr = probe(p)?;
    let (w, h) = (pr.w, pr.h);
    if w <= 0 || h <= 0 {
        return None;
    }
    let o = Command::new("ffmpeg").args(["-nostdin", "-v", "error", "-i"]).arg(p).args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "bgra", "-"]).stdin(Stdio::null()).output().ok()?;
    if o.stdout.len() < (w * h * 4) as usize {
        return None;
    }
    let mut img = Image::new(w, h);
    for (i, c) in o.stdout.chunks_exact(4).take((w * h) as usize).enumerate() {
        img.px[i] = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
    }
    Some(img)
}

fn rotate(img: &Image, quarter: i32) -> Image {
    match quarter.rem_euclid(4) {
        0 => img.clone(),
        2 => {
            let mut o = img.clone();
            o.px.reverse();
            o
        }
        q => {
            let mut o = Image::new(img.h, img.w);
            for y in 0..img.h {
                for x in 0..img.w {
                    let (nx, ny) = if q == 1 { (img.h - 1 - y, x) } else { (y, img.w - 1 - x) };
                    o.px[(ny * o.w + nx) as usize] = img.px[(y * img.w + x) as usize];
                }
            }
            o
        }
    }
}

// ---- documents ---------------------------------------------------------------------

enum Body {
    Pic(Picture),
    Mov(Movie),
}

struct Doc {
    win: WinId,
    path: PathBuf,
    body: Body,
    full: bool,
}

pub struct Media {
    docs: Vec<Doc>,
}

/// Fit (w, h) inside (mw, mh), keeping its shape.
fn fit(w: i32, h: i32, mw: i32, mh: i32) -> (i32, i32) {
    if w <= 0 || h <= 0 {
        return (0, 0);
    }
    let s = (mw as f64 / w as f64).min(mh as f64 / h as f64);
    (((w as f64 * s).round() as i32).max(1), ((h as f64 * s).round() as i32).max(1))
}

fn fmt_time(t: f64) -> String {
    let t = t.max(0.0) as u64;
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
    } else {
        format!("{}:{:02}", t / 60, t % 60)
    }
}

impl Media {
    fn idx(&self, win: WinId) -> Option<usize> {
        self.docs.iter().position(|d| d.win == win)
    }

    fn open(&mut self, cx: &mut Cx, p: &Path) {
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Untitled".into());
        let (sw, sh) = cx.x.screen_size();
        let (mw, mh) = (sw / cx.scale * 85 / 100, sh / cx.scale * 78 / 100);
        let n = self.docs.len() as i32;
        let at = (60 + n * 24, 50 + n * 24);
        let gif = p.extension().map(|e| e.eq_ignore_ascii_case("gif")).unwrap_or(false);
        // Pictures (a GIF that moves plays like a movie).
        if is_picture(p) && !(gif && ffmpeg_ok() && probe(p).map(|pr| pr.frames > 1 || pr.dur > 0.2).unwrap_or(false)) {
            let Some(img) = load_picture(p) else {
                cx.alert(None, "err", "stop", &format!("“{name}” could not be opened."), if ffmpeg_ok() { "The picture may be damaged, or in a format NeoOS can't read." } else { "Install ffmpeg to open this kind of picture." }, &["OK"]);
                self.quit_if_empty(cx);
                return;
            };
            let (w, h) = if img.w > mw || img.h > mh { fit(img.w, img.h, mw, mh) } else { (img.w, img.h) };
            let win = cx.open_window(WindowSpec::new(&name, w.max(200), h.max(120)).at(at.0, at.1).min(120, 80).bg(WHITE).icon(icons::icon("doc-image", 16)));
            let zoom = if img.w > mw || img.h > mh { None } else { Some(1.0) };
            self.docs.push(Doc { win, path: p.to_path_buf(), body: Body::Pic(Picture { img, zoom, rot: 0, cache: None }), full: false });
            return;
        }
        if !ffmpeg_ok() {
            cx.alert(None, "err", "stop", &format!("“{name}” can't be played."), "Media Player plays movies and sound with ffmpeg, which isn't installed. Install the “ffmpeg” package and try again.", &["OK"]);
            self.quit_if_empty(cx);
            return;
        }
        let Some(pr) = probe(p) else {
            cx.alert(None, "err", "stop", &format!("“{name}” can't be played."), "It isn't a movie or sound file ffmpeg understands.", &["OK"]);
            self.quit_if_empty(cx);
            return;
        };
        let (w, h) = if pr.video {
            let (w, h) = if pr.w > mw || pr.h > mh - CTRL_H { fit(pr.w, pr.h, mw, mh - CTRL_H) } else { (pr.w, pr.h) };
            (w.max(240), h + CTRL_H)
        } else {
            (340, 64 + CTRL_H)
        };
        let win = cx.open_window(WindowSpec::new(&name, w, h).at(at.0, at.1).min(200, CTRL_H + 40).bg(BLACK).icon(icons::icon(if pr.video { "doc-video" } else { "doc-audio" }, 16)));
        let looping = gif;
        let mut mv = Movie {
            pr,
            clock: Arc::new(Mutex::new(Clock { media: 0.0, at: Instant::now(), paused: true })),
            shared: Arc::new(Mutex::new(Shared::default())),
            pipe: None,
            volume: Arc::new(AtomicU32::new(100)),
            muted: Arc::new(AtomicBool::new(false)),
            dsize: (0, 0),
            want: None,
            scrub: None,
            looping,
            waker: cx.waker(win),
        };
        if mv.pr.video {
            mv.dsize = fit(mv.pr.w, mv.pr.h, w, h - CTRL_H);
        }
        // Movies start playing, like QuickTime Player with "play on open".
        mv.start(p, 0.0, false);
        self.docs.push(Doc { win, path: p.to_path_buf(), body: Body::Mov(mv), full: false });
    }

    fn quit_if_empty(&self, cx: &mut Cx) {
        if self.docs.is_empty() {
            cx.quit();
        }
    }

    fn close_doc(&mut self, cx: &mut Cx, win: WinId) {
        if let Some(i) = self.idx(win) {
            self.docs.remove(i);
        }
        cx.close(win);
        if self.docs.is_empty() {
            cx.quit();
        }
    }

    /// Pictures beside this one, for Next and Previous.
    fn neighbour(path: &Path, d: i32) -> Option<PathBuf> {
        let dir = path.parent()?;
        let mut v: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| is_picture(p)).collect();
        v.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
        let i = v.iter().position(|p| p == path)? as i32;
        let n = v.len() as i32;
        v.get((i + d).rem_euclid(n) as usize).cloned()
    }

    fn show_picture(&mut self, cx: &mut Cx, i: usize, p: PathBuf) {
        if let Some(img) = load_picture(&p) {
            let d = &mut self.docs[i];
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            cx.set_title(d.win, &name);
            d.path = p;
            d.body = Body::Pic(Picture { img, zoom: None, rot: 0, cache: None });
            cx.redraw(d.win);
        }
    }

    fn toggle_full(&mut self, cx: &mut Cx, win: WinId) {
        if let Some(i) = self.idx(win) {
            self.docs[i].full = !self.docs[i].full;
            let a = cx.x.atoms;
            cx.x.wm_request(win, a._NET_WM_STATE, [2, a._NET_WM_STATE_FULLSCREEN, 0, 1, 0]);
        }
    }

    /// Size a movie's window to `k` times the movie (0: fit the screen).
    fn movie_size(&mut self, cx: &mut Cx, win: WinId, k: f64) {
        let Some(i) = self.idx(win) else { return };
        let Body::Mov(m) = &self.docs[i].body else { return };
        if !m.pr.video {
            return;
        }
        let (sw, sh) = cx.x.screen_size();
        let (mw, mh) = (sw / cx.scale - 40, sh / cx.scale - 80);
        let (w, h) = if k <= 0.0 { fit(m.pr.w, m.pr.h, mw, mh - CTRL_H) } else { ((m.pr.w as f64 * k) as i32, (m.pr.h as f64 * k) as i32) };
        cx.resize(win, w.max(200), h + CTRL_H);
    }
}

// ---- drawing the controller -------------------------------------------------------

fn bevel(c: &mut platinum::Canvas, r: Rect, pressed: bool) {
    c.fill(r, if pressed { gray(0x9) } else { gray(0xD) });
    c.hline(r.x, r.right() - 1, r.y, if pressed { gray(0x6) } else { WHITE });
    c.vline(r.x, r.y, r.bottom() - 1, if pressed { gray(0x6) } else { WHITE });
    c.hline(r.x, r.right() - 1, r.bottom() - 1, if pressed { gray(0xB) } else { gray(0x8) });
    c.vline(r.right() - 1, r.y, r.bottom() - 1, if pressed { gray(0xB) } else { gray(0x8) });
}

fn draw_speaker(c: &mut platinum::Canvas, x: i32, y: i32, level: u32, muted: bool) {
    c.fill(Rect::new(x + 3, y + 6, 3, 4), BLACK);
    for i in 0..4 {
        c.vline(x + 6 + i, y + 5 - i, y + 10 + i, BLACK);
    }
    if muted {
        c.line(x + 11, y + 5, x + 14, y + 10, BLACK);
        c.line(x + 14, y + 5, x + 11, y + 10, BLACK);
        return;
    }
    let waves = if level == 0 { 0 } else { 1 + (level as i32 - 1) / 34 };
    for k in 0..waves {
        let wx = x + 11 + k * 2;
        c.vline(wx, y + 6 - k, y + 9 + k, BLACK);
    }
}

impl App for Media {
    fn ui(&mut self, ui: &mut Ui) {
        let Some(i) = self.idx(ui.win) else { return };
        let (w, h) = (ui.w, ui.h);
        let win = ui.win;
        let path = self.docs[i].path.clone();
        let mut next_pic = None;
        let mut full = false;
        let is_full = self.docs[i].full;
        match &mut self.docs[i].body {
            Body::Pic(pic) => {
                ui.c.fill(Rect::new(0, 0, w, h), WHITE);
                let (iw, ih) = if pic.rot.rem_euclid(2) == 1 { (pic.img.h, pic.img.w) } else { (pic.img.w, pic.img.h) };
                let (dw, dh) = match pic.zoom {
                    None => {
                        let (fw, fh) = fit(iw, ih, w, h);
                        // Never enlarge to fit.
                        if fw > iw { (iw, ih) } else { (fw, fh) }
                    }
                    Some(z) => (((iw as f32) * z) as i32, ((ih as f32) * z) as i32),
                };
                let key = (dw, dh, pic.rot);
                if pic.cache.as_ref().map(|c| c.0 != key).unwrap_or(true) {
                    let r = rotate(&pic.img, pic.rot);
                    pic.cache = Some((key, r.resized(dw.max(1), dh.max(1))));
                }
                if let Some((_, img)) = &pic.cache {
                    ui.c.image(img, (w - img.w) / 2, (h - img.h) / 2);
                }
                if ui.double_clicked_in(Rect::new(0, 0, w, h)) {
                    full = true;
                }
                for k in ui.keys() {
                    if k.mods.cmd() {
                        continue;
                    }
                    match k.key {
                        Key::Right | Key::Down | Key::Char(' ') | Key::PageDown => next_pic = Self::neighbour(&path, 1),
                        Key::Left | Key::Up | Key::Backspace | Key::PageUp => next_pic = Self::neighbour(&path, -1),
                        Key::Escape if is_full => full = true,
                        _ => {}
                    }
                }
            }
            Body::Mov(m) => {
                m.waker.clear();
                let vh = h - CTRL_H;
                // Ended: loop, or stop at the end.
                let (vdone, adone) = {
                    let s = m.shared.lock().unwrap();
                    (s.video_done, s.audio_done)
                };
                if vdone && adone && m.pipe.is_some() && !m.paused() && m.scrub.is_none() {
                    if m.looping {
                        m.start(&path, 0.0, false);
                    } else {
                        let end = m.now().max(m.pr.dur);
                        *m.clock.lock().unwrap() = Clock { media: end, at: Instant::now(), paused: true };
                        m.pipe = None;
                    }
                }
                // The picture area.
                ui.c.fill(Rect::new(0, 0, w, vh), BLACK);
                if m.pr.video {
                    let want = fit(m.pr.w, m.pr.h, w, vh);
                    if want != m.dsize {
                        match m.want {
                            Some((s, t)) if s == want && t.elapsed() > Duration::from_millis(250) => {
                                m.dsize = want;
                                m.want = None;
                                let (t, p) = (m.now(), m.paused());
                                m.start(&path, t, p);
                            }
                            Some((s, _)) if s == want => ui.frame_in(60),
                            _ => {
                                m.want = Some((want, Instant::now()));
                                ui.frame_in(60);
                            }
                        }
                    }
                    let frame = m.shared.lock().unwrap().frame.clone();
                    if let Some(f) = frame {
                        let f = if (f.w, f.h) != want { f.resized(want.0, want.1) } else { f };
                        ui.c.image(&f, (w - f.w) / 2, (vh - f.h) / 2);
                    }
                } else {
                    // Sound only: its icon and name.
                    ui.c.fill(Rect::new(0, 0, w, vh), gray(0xD));
                    if let Some(icon) = icons::icon("doc-audio", 32) {
                        ui.c.image(&icon, 14, (vh - 32) / 2);
                    }
                    let title = if m.pr.title.is_empty() { path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default() } else { m.pr.title.clone() };
                    let f = font::system();
                    f.draw(ui.c, 58, vh / 2 - 2, &f.truncate(&title, w - 70), BLACK);
                    let v = font::views();
                    let sub = if m.pr.artist.is_empty() { fmt_time(m.pr.dur) } else { format!("{} — {}", m.pr.artist, fmt_time(m.pr.dur)) };
                    v.draw(ui.c, 58, vh / 2 + 13, &v.truncate(&sub, w - 70), gray(4));
                    ui.c.hline(0, w - 1, vh - 1, gray(8));
                    if !m.paused() {
                        ui.frame_in(250);
                    }
                }
                let video_r = Rect::new(0, 0, w, vh);
                if ui.double_clicked_in(video_r) && m.pr.video {
                    full = true;
                    // The first click of the pair toggled playing; undo it.
                    let p = m.paused();
                    m.set_paused(&path, !p);
                } else if ui.pressed_in(video_r) && m.pr.video {
                    let p = m.paused();
                    m.set_paused(&path, !p);
                }

                // The controller.
                let y = vh;
                let c = &mut *ui.c;
                c.fill(Rect::new(0, y, w, CTRL_H), gray(0xD));
                let spk = Rect::new(0, y, BTN, CTRL_H);
                let play = Rect::new(BTN, y, BTN, CTRL_H);
                let back = Rect::new(w - GROW - BTN * 2, y, BTN, CTRL_H);
                let fwd = Rect::new(w - GROW - BTN, y, BTN, CTRL_H);
                let fv = font::views();
                let now = m.now();
                let label = if m.pr.dur > 0.0 { format!("{} / {}", fmt_time(now), fmt_time(m.pr.dur)) } else { fmt_time(now) };
                let tw = fv.width(&label) + 10;
                let track = Rect::new(BTN * 2 + 6, y + 5, (w - GROW - BTN * 4 - 12 - tw).max(10), 6);
                let (mx, my) = ui.mouse();
                let down = ui.mouse_down();
                let c = &mut *ui.c;
                bevel(c, spk, false);
                draw_speaker(c, spk.x, spk.y, m.volume.load(Ordering::Relaxed), m.muted.load(Ordering::Relaxed));
                let held_play = down && play.contains(mx, my);
                bevel(c, play, held_play);
                if m.paused() {
                    for k in 0..5 {
                        c.vline(play.x + 6 + k, y + 4 + k, y + 12 - k, BLACK);
                    }
                } else {
                    c.fill(Rect::new(play.x + 5, y + 4, 2, 8), BLACK);
                    c.fill(Rect::new(play.x + 9, y + 4, 2, 8), BLACK);
                }
                // Track: a groove, the played part darker, and the playhead.
                c.fill(track, gray(0xB));
                c.hline(track.x, track.right() - 1, track.y, gray(0x6));
                c.vline(track.x, track.y, track.bottom() - 1, gray(0x6));
                c.hline(track.x, track.right() - 1, track.bottom(), WHITE);
                c.vline(track.right(), track.y, track.bottom(), WHITE);
                let frac = if m.pr.dur > 0.0 { (now / m.pr.dur).clamp(0.0, 1.0) } else { 0.0 };
                let hx = track.x + (frac * (track.w - 1) as f64) as i32;
                c.fill(Rect::new(track.x + 1, track.y + 1, hx - track.x, track.h - 1), gray(0x8));
                // A small pentagon pointing down.
                for k in 0..5 {
                    c.hline(hx - 4 + k, hx + 4 - k, y + 9 + k, BLACK);
                }
                c.fill(Rect::new(hx - 4, y + 2, 9, 7), BLACK);
                c.fill(Rect::new(hx - 3, y + 3, 7, 6), ui.cx.accent.light);
                for k in 0..3 {
                    c.hline(hx - 3 + k + 1, hx + 3 - k - 1, y + 9 + k, ui.cx.accent.light);
                }
                fv.draw(c, track.right() + 6, y + 11, &label, BLACK);
                let held_back = down && back.contains(mx, my);
                let held_fwd = down && fwd.contains(mx, my);
                bevel(c, back, held_back);
                bevel(c, fwd, held_fwd);
                // Step arrows: |◀ and ▶|.
                c.vline(back.x + 4, y + 4, y + 11, BLACK);
                for k in 0..4 {
                    c.vline(back.x + 6 + k, y + 7 - k, y + 8 + k, BLACK);
                }
                c.vline(fwd.x + 11, y + 4, y + 11, BLACK);
                for k in 0..4 {
                    c.vline(fwd.x + 9 - k, y + 7 - k, y + 8 + k, BLACK);
                }
                c.hline(0, w - 1, y, gray(0x6));

                // Controller input.
                let step = 1.0 / m.pr.fps.max(1.0);
                if ui.clicked(play, 41) {
                    let p = m.paused();
                    m.set_paused(&path, !p);
                }
                if ui.clicked(back, 42) {
                    let t = m.now();
                    m.set_paused(&path, true);
                    m.start(&path, (t - if m.pr.video { step } else { 5.0 }).max(0.0), true);
                }
                if ui.clicked(fwd, 43) {
                    let t = m.now();
                    m.set_paused(&path, true);
                    m.start(&path, t + if m.pr.video { step } else { 5.0 }, true);
                }
                let sc = ui.take_scroll(Rect::new(0, 0, w, h));
                if sc != 0 {
                    let v = (m.volume.load(Ordering::Relaxed) as i32 - sc * 5).clamp(0, 100);
                    m.volume.store(v as u32, Ordering::Relaxed);
                }
                if ui.pressed_in(spk) {
                    let cur = m.volume.load(Ordering::Relaxed);
                    let muted = m.muted.load(Ordering::Relaxed);
                    let mut items = vec![MenuItem::new("v.mute", "Mute").checked(muted), MenuItem::sep()];
                    for lv in [100u32, 75, 50, 25, 10] {
                        items.push(MenuItem::new(&format!("v.{lv}"), &format!("{lv}%")).checked(!muted && cur == lv));
                    }
                    let (rx, ry) = ui.to_root(spk.x, spk.y);
                    let (_, mh) = platinum::menu::menu_size(&items);
                    if let Some(id) = ui.popup_menu_at(&items, rx, ry - mh * ui.cx.scale) {
                        if id == "v.mute" {
                            m.muted.store(!muted, Ordering::Relaxed);
                        } else if let Some(v) = id.strip_prefix("v.").and_then(|v| v.parse().ok()) {
                            m.volume.store(v, Ordering::Relaxed);
                            m.muted.store(false, Ordering::Relaxed);
                        }
                    }
                    ui.changed();
                }
                // Scrubbing.
                let hit = Rect::new(track.x - 4, y, track.w + 8, CTRL_H);
                if ui.pressed_in(hit) && m.pr.dur > 0.0 {
                    let was = !m.paused();
                    m.set_paused(&path, true);
                    m.scrub = Some((was, Instant::now() - Duration::from_secs(1)));
                }
                if let Some((was, last)) = m.scrub {
                    let t = ((mx - track.x) as f64 / track.w.max(1) as f64).clamp(0.0, 1.0) * m.pr.dur;
                    if down {
                        *m.clock.lock().unwrap() = Clock { media: t, at: Instant::now(), paused: true };
                        if last.elapsed() > Duration::from_millis(120) {
                            m.start(&path, t, true);
                            m.scrub = Some((was, Instant::now()));
                        } else {
                            ui.frame_in(60);
                        }
                    } else {
                        m.scrub = None;
                        m.start(&path, t, !was);
                    }
                }

                // Keys, as in QuickTime Player.
                for k in ui.keys() {
                    if k.mods.cmd() {
                        continue;
                    }
                    match k.key {
                        Key::Char(' ') | Key::Enter => {
                            let p = m.paused();
                            m.set_paused(&path, !p);
                        }
                        Key::Left => {
                            let t = m.now() - if k.mods.alt || !m.pr.video { 5.0 } else { step };
                            if m.paused() && m.pr.video && !k.mods.alt {
                                m.start(&path, t.max(0.0), true);
                            } else {
                                m.seek(&path, t.max(0.0));
                            }
                        }
                        Key::Right => {
                            let t = m.now() + if k.mods.alt || !m.pr.video { 5.0 } else { step };
                            if m.paused() && m.pr.video && !k.mods.alt {
                                m.start(&path, t, true);
                            } else {
                                m.seek(&path, t);
                            }
                        }
                        Key::Up | Key::Down => {
                            let d = if k.key == Key::Up { 10 } else { -10 };
                            let v = (m.volume.load(Ordering::Relaxed) as i32 + d).clamp(0, 100);
                            m.volume.store(v as u32, Ordering::Relaxed);
                        }
                        Key::Home => m.seek(&path, 0.0),
                        Key::End => m.seek(&path, (m.pr.dur - 1.0).max(0.0)),
                        Key::Escape if is_full => full = true,
                        _ => {}
                    }
                }
            }
        }
        if let Some(p) = next_pic {
            self.show_picture(ui.cx, i, p);
        }
        if full {
            self.toggle_full(ui.cx, win);
        }
    }

    fn menus(&mut self, win: WinId) -> Vec<Menu> {
        let file = Menu::new("File", vec![MenuItem::new("m.open", "Open…").key("O"), MenuItem::sep(), MenuItem::new("m.print", "Print…").key("P").enabled(self.idx(win).map(|i| matches!(self.docs[i].body, Body::Pic(_))).unwrap_or(false)), MenuItem::sep(), MenuItem::new("file.close", "Close").key("W"), MenuItem::new("app.quit", "Quit").key("Q")]);
        let help = super::help_menu("Media Player");
        let Some(d) = self.idx(win).map(|i| &self.docs[i]) else { return vec![file, help] };
        let full = MenuItem::new("m.full", if d.full { "Exit Full Screen" } else { "Full Screen" }).key("F");
        let second = match &d.body {
            Body::Pic(p) => Menu::new(
                "Picture",
                vec![
                    MenuItem::new("p.actual", "Actual Size").key("1").checked(p.zoom == Some(1.0)),
                    MenuItem::new("p.fit", "Fit in Window").key("3").checked(p.zoom.is_none()),
                    MenuItem::new("p.in", "Zoom In").key("="),
                    MenuItem::new("p.out", "Zoom Out").key("-"),
                    MenuItem::sep(),
                    MenuItem::new("p.rotl", "Rotate Left").key("L"),
                    MenuItem::new("p.rotr", "Rotate Right").key("R"),
                    MenuItem::sep(),
                    MenuItem::new("p.next", "Next Picture").key("]"),
                    MenuItem::new("p.prev", "Previous Picture").key("["),
                    MenuItem::sep(),
                    full,
                    MenuItem::new("p.desktop", "Use as Desktop Picture"),
                ],
            ),
            Body::Mov(m) => {
                let mut v = vec![
                    MenuItem::new("v.play", if m.paused() { "Play" } else { "Pause" }).key("P"),
                    MenuItem::new("v.start", "Go to Start"),
                    MenuItem::new("v.end", "Go to End"),
                    MenuItem::new("v.loop", "Loop").key("L").checked(m.looping),
                    MenuItem::sep(),
                    MenuItem::new("v.louder", "Louder").key("Up"),
                    MenuItem::new("v.softer", "Softer").key("Down"),
                    MenuItem::new("v.mute", "Mute").checked(m.muted.load(Ordering::Relaxed)),
                ];
                if m.pr.video {
                    v.extend([
                        MenuItem::sep(),
                        MenuItem::new("v.half", "Half Size").key("0"),
                        MenuItem::new("v.normal", "Normal Size").key("1"),
                        MenuItem::new("v.double", "Double Size").key("2"),
                        MenuItem::new("v.screen", "Fit to Screen").key("3"),
                        full,
                    ]);
                }
                Menu::new("Movie", v)
            }
        };
        vec![file, second, help]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        match id {
            "m.print" => {
                if let Some(i) = self.idx(win) {
                    let p = self.docs[i].path.clone();
                    crate::printing::print_file(&p, &p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                }
                return;
            }
            "m.open" => {
                let dir = self.idx(win).and_then(|i| self.docs[i].path.parent().map(Path::to_path_buf)).or_else(dirs_movies);
                cx.ask_open(Some(win), "open", dir);
                return;
            }
            "file.close" => {
                self.close_doc(cx, win);
                return;
            }
            "m.full" => {
                self.toggle_full(cx, win);
                return;
            }
            "v.half" => return self.movie_size(cx, win, 0.5),
            "v.normal" => return self.movie_size(cx, win, 1.0),
            "v.double" => return self.movie_size(cx, win, 2.0),
            "v.screen" => return self.movie_size(cx, win, 0.0),
            _ => {}
        }
        let Some(i) = self.idx(win) else {
            common_menu(cx, win, id, "Media Player", ABOUT);
            return;
        };
        let path = self.docs[i].path.clone();
        let mut next = None;
        match &mut self.docs[i].body {
            Body::Pic(p) => {
                let cur = p.zoom.unwrap_or_else(|| p.cache.as_ref().map(|c| c.1.w as f32 / p.img.w.max(1) as f32).unwrap_or(1.0));
                match id {
                    "p.actual" => p.zoom = Some(1.0),
                    "p.fit" => p.zoom = None,
                    "p.in" => p.zoom = Some((cur * 1.5).min(16.0)),
                    "p.out" => p.zoom = Some((cur / 1.5).max(0.05)),
                    "p.rotl" => p.rot -= 1,
                    "p.rotr" => p.rot += 1,
                    "p.next" => next = Self::neighbour(&path, 1),
                    "p.prev" => next = Self::neighbour(&path, -1),
                    "p.desktop" => {
                        let ps = path.to_string_lossy().to_string();
                        if neoui::xdg::load_image(&path, 64).is_some() {
                            super::change_settings(cx, |s| s.set("wallpaper", &ps));
                        } else {
                            cx.alert(Some(win), "err", "caution", "Only PNG, JPEG and SVG pictures can be used on the desktop.", "", &["OK"]);
                        }
                    }
                    _ => {
                        common_menu(cx, win, id, "Media Player", ABOUT);
                    }
                }
            }
            Body::Mov(m) => match id {
                "v.play" => {
                    let p = m.paused();
                    m.set_paused(&path, !p);
                }
                "v.start" => m.seek(&path, 0.0),
                "v.end" => m.seek(&path, (m.pr.dur - 0.5).max(0.0)),
                "v.loop" => m.looping = !m.looping,
                "v.louder" | "v.softer" => {
                    let d = if id == "v.louder" { 10 } else { -10 };
                    let v = (m.volume.load(Ordering::Relaxed) as i32 + d).clamp(0, 100);
                    m.volume.store(v as u32, Ordering::Relaxed);
                }
                "v.mute" => {
                    let mu = m.muted.load(Ordering::Relaxed);
                    m.muted.store(!mu, Ordering::Relaxed);
                }
                _ => {
                    common_menu(cx, win, id, "Media Player", ABOUT);
                }
            },
        }
        if let Some(p) = next {
            self.show_picture(cx, i, p);
        }
        cx.redraw(win);
    }

    fn file_result(&mut self, cx: &mut Cx, tag: &str, path: Option<PathBuf>) {
        match (tag, path) {
            ("open", Some(p)) => self.open(cx, &p),
            _ => self.quit_if_empty(cx),
        }
    }

    fn alert_result(&mut self, cx: &mut Cx, _tag: &str, _button: usize) {
        self.quit_if_empty(cx);
    }

    fn close(&mut self, cx: &mut Cx, win: WinId) {
        self.close_doc(cx, win);
    }
}

const ABOUT: &str = "Plays movies and sound, and shows pictures.\n\nSpace plays and pauses; the arrow keys step through a movie (Option-arrow skips 5 seconds) or move to the next picture. Double-click a movie or picture for full screen. Movies and sound need ffmpeg.";
