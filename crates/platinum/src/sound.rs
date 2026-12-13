//! Sound: alert sounds and the Platinum theme sound track (menus, buttons,
//! windows, Seeker), mixed in-process and fed to one player program.
//!
//! The theme sounds are the Mac OS 9 "Platinum Sounds" (four-letter
//! Appearance Manager codes such as `mnuo` = menu open). NeoOS does not ship
//! them; `neoos9 get-sounds` (run by install.sh) downloads them into
//! `<sound dir>/platinum/<code>.wav`.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const RATE: u32 = 44100;

/// Theme sound categories (bit flags), switchable in Appearance ▸ Sound.
pub const MENUS: u8 = 1;
pub const WINDOWS: u8 = 2;
pub const CONTROLS: u8 = 4;
pub const FINDER: u8 = 8;

static ENABLED: AtomicU8 = AtomicU8::new(MENUS | WINDOWS | CONTROLS | FINDER);
/// How loud NeoOS's own sounds play, 0-100 (apart from the system volume).
static LEVEL: AtomicU8 = AtomicU8::new(100);

/// What the theme sounds are for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ui {
    MenuOpen,
    MenuClose,
    MenuItem,
    MenuSelect,
    ButtonPress,
    ButtonRelease,
    BevelRelease,
    CheckPress,
    CheckRelease,
    RadioPress,
    RadioRelease,
    PopupPress,
    PopupRelease,
    TabPress,
    TabRelease,
    DisclosurePress,
    DisclosureRelease,
    ArrowPress,
    ArrowRelease,
    TrackPress,
    ThumbPress,
    SliderPress,
    SliderRelease,
    LittleArrowUp,
    LittleArrowDown,
    WindowCollapse,
    WindowExpand,
    ZoomIn,
    ZoomOut,
    ClosePress,
    CloseRelease,
    WindowActivate,
    WindowOpen,
    Trash,
    Drop,
    NewFolder,
    CopyDone,
    Launch,
    Select,
    DiskInsert,
    DiskEject,
    BalloonOpen,
    BalloonClose,
}

impl Ui {
    fn code(self) -> (&'static str, u8) {
        use Ui::*;
        match self {
            MenuOpen => ("mnuo", MENUS),
            MenuClose => ("mnuc", MENUS),
            MenuItem => ("mnui", MENUS),
            MenuSelect => ("mnus", MENUS),
            ButtonPress => ("btnp", CONTROLS),
            ButtonRelease => ("btnr", CONTROLS),
            BevelRelease => ("bevr", CONTROLS),
            CheckPress => ("chkp", CONTROLS),
            CheckRelease => ("chkr", CONTROLS),
            RadioPress => ("radp", CONTROLS),
            RadioRelease => ("radr", CONTROLS),
            PopupPress => ("popp", CONTROLS),
            PopupRelease => ("popr", CONTROLS),
            TabPress => ("tabp", CONTROLS),
            TabRelease => ("tabr", CONTROLS),
            DisclosurePress => ("dscp", CONTROLS),
            DisclosureRelease => ("dscr", CONTROLS),
            ArrowPress => ("sbap", CONTROLS),
            ArrowRelease => ("sbar", CONTROLS),
            TrackPress => ("sbtp", CONTROLS),
            ThumbPress => ("sbth", CONTROLS),
            SliderPress => ("slgh", CONTROLS),
            SliderRelease => ("slte", CONTROLS),
            LittleArrowUp => ("laup", CONTROLS),
            LittleArrowDown => ("ladr", CONTROLS),
            WindowCollapse => ("wcol", WINDOWS),
            WindowExpand => ("wexp", WINDOWS),
            ZoomIn => ("wzmi", WINDOWS),
            ZoomOut => ("wzmo", WINDOWS),
            ClosePress => ("wclp", WINDOWS),
            CloseRelease => ("wclr", WINDOWS),
            WindowActivate => ("wact", WINDOWS),
            WindowOpen => ("wopn", WINDOWS),
            Trash => ("ftrs", FINDER),
            Drop => ("fdrp", FINDER),
            NewFolder => ("fnew", FINDER),
            CopyDone => ("fcpd", FINDER),
            Launch => ("flap", FINDER),
            Select => ("fsel", FINDER),
            DiskInsert => ("dski", FINDER),
            DiskEject => ("dske", FINDER),
            BalloonOpen => ("blno", CONTROLS),
            BalloonClose => ("blnc", CONTROLS),
        }
    }
}

/// Every code the sound track uses (for the downloader).
pub const CODES: &[&str] = &[
    "mnuo", "mnuc", "mnui", "mnus", "btnp", "btnr", "btne", "btnx", "bevr", "chkp", "chkr", "radp", "radr", "rade", "radx", "popp", "popr", "tabp", "tabr", "tabe", "tabx", "dscp", "dscr", "dsce", "dscx", "sbap", "sbar",
    "sbtp", "sbth", "slgh", "sltp", "slte", "laup", "ladr", "wcol", "wexp", "wzmi", "wzmo", "wclp", "wclr", "wcle", "wclx", "wcls", "wact", "wopn", "ftrs", "fdrp", "fnew", "fcpd", "flap", "fsel", "fral", "fdon", "fdof",
    "dski", "dske", "blno", "blnc", "pwop", "pwcl", "tshd", "dbtr",
];

/// Apply sound settings: call at start-up and whenever settings change.
pub fn configure(s: &crate::Settings) {
    let mut m = 0;
    if s.str_or("sound-track", "platinum") != "none" {
        for (k, bit) in [("sounds-menus", MENUS), ("sounds-windows", WINDOWS), ("sounds-controls", CONTROLS), ("sounds-finder", FINDER)] {
            if s.bool_or(k, true) {
                m |= bit;
            }
        }
    }
    ENABLED.store(m, Ordering::Relaxed);
    LEVEL.store(s.int_or("sound-effects-volume", 100).clamp(0, 100) as u8, Ordering::Relaxed);
}

/// Where the theme sounds live, if installed.
pub fn track_dir() -> Option<PathBuf> {
    crate::theme::sound_dirs().into_iter().map(|d| d.join("platinum")).find(|d| d.join("mnuo.wav").exists())
}

/// Play a theme sound (if that category is on and the sounds are installed).
pub fn ui(ev: Ui) {
    let (code, cat) = ev.code();
    if ENABLED.load(Ordering::Relaxed) & cat == 0 {
        return;
    }
    let Some(dir) = dir() else { return };
    play_file(&dir.join(format!("{code}.wav")));
}

fn dir() -> Option<&'static PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(track_dir).as_ref()
}

/// Play a WAV file through the mixer.
pub fn play_file(p: &Path) {
    if LEVEL.load(Ordering::Relaxed) == 0 {
        return;
    }
    let Some(samples) = load(p) else { return };
    send(Msg::Play(samples));
}

/// Keep a theme sound playing over and over while `on` (a scroll bar held
/// or dragged), and cut it short as soon as it goes off.
pub fn ui_loop(ev: Ui, on: bool) {
    let (code, cat) = ev.code();
    let key = ev as u32;
    if !on {
        send(Msg::Stop(key));
        return;
    }
    if ENABLED.load(Ordering::Relaxed) & cat == 0 || LEVEL.load(Ordering::Relaxed) == 0 {
        return;
    }
    let Some(dir) = dir() else { return };
    let Some(samples) = load(&dir.join(format!("{code}.wav"))) else { return };
    send(Msg::Loop(key, samples));
}

fn send(m: Msg) {
    if let Ok(tx) = player().lock() {
        let _ = tx.send(m);
    }
}

enum Msg {
    Play(Pcm),
    /// Repeat until stopped; a loop already playing under this key goes on.
    Loop(u32, Pcm),
    Stop(u32),
}

struct Voice {
    pcm: Pcm,
    pos: usize,
    looping: Option<u32>,
    /// Fading out over the next chunk, then gone.
    fading: bool,
}

// ---- decoding ---------------------------------------------------------------------

type Pcm = Arc<Vec<i16>>;

fn cache() -> &'static Mutex<HashMap<PathBuf, Option<Pcm>>> {
    static C: OnceLock<Mutex<HashMap<PathBuf, Option<Pcm>>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn load(p: &Path) -> Option<Pcm> {
    if let Some(v) = cache().lock().unwrap().get(p) {
        return v.clone();
    }
    let v = std::fs::read(p).ok().and_then(|b| decode_wav(&b)).map(Arc::new);
    cache().lock().unwrap().insert(p.to_path_buf(), v.clone());
    v
}

/// Decode PCM WAV (8/16/24/32-bit, any rate, mono or stereo) to 44.1 kHz
/// interleaved stereo i16.
pub fn decode_wav(b: &[u8]) -> Option<Vec<i16>> {
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let (mut ch, mut rate, mut bits, mut fmt) = (0u16, 0u32, 0u16, 0u16);
    let mut data: Option<&[u8]> = None;
    let mut i = 12;
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let len = u32::from_le_bytes(b[i + 4..i + 8].try_into().ok()?) as usize;
        let body = &b[i + 8..(i + 8 + len).min(b.len())];
        if id == b"fmt " && body.len() >= 16 {
            fmt = u16::from_le_bytes([body[0], body[1]]);
            ch = u16::from_le_bytes([body[2], body[3]]);
            rate = u32::from_le_bytes(body[4..8].try_into().ok()?);
            bits = u16::from_le_bytes([body[14], body[15]]);
        } else if id == b"data" {
            data = Some(body);
        }
        i += 8 + len + (len & 1);
    }
    let data = data?;
    if !(fmt == 1 || fmt == 0xFFFE) || ch == 0 || rate == 0 {
        return None;
    }
    let bps = (bits / 8) as usize;
    let frame = bps * ch as usize;
    if frame == 0 {
        return None;
    }
    let n = data.len() / frame;
    let sample = |f: usize, c: usize| -> f32 {
        let o = f * frame + c * bps;
        match bits {
            8 => (data[o] as f32 - 128.0) / 128.0,
            16 => i16::from_le_bytes([data[o], data[o + 1]]) as f32 / 32768.0,
            24 => (((data[o] as i32) << 8 | (data[o + 1] as i32) << 16 | (data[o + 2] as i32) << 24) >> 8) as f32 / 8_388_608.0,
            32 => i32::from_le_bytes(data[o..o + 4].try_into().unwrap()) as f32 / 2_147_483_648.0,
            _ => 0.0,
        }
    };
    let out_n = (n as u64 * RATE as u64 / rate as u64) as usize;
    let mut out = Vec::with_capacity(out_n * 2);
    for k in 0..out_n {
        let pos = k as f64 * rate as f64 / RATE as f64;
        let f0 = (pos as usize).min(n.saturating_sub(1));
        let f1 = (f0 + 1).min(n.saturating_sub(1));
        let t = (pos - f0 as f64) as f32;
        let l = sample(f0, 0) * (1.0 - t) + sample(f1, 0) * t;
        let r = if ch > 1 { sample(f0, 1) * (1.0 - t) + sample(f1, 1) * t } else { l };
        out.push((l * 32767.0) as i16);
        out.push((r * 32767.0) as i16);
    }
    Some(out)
}

// ---- the mixer ---------------------------------------------------------------------

fn player() -> &'static Mutex<Sender<Msg>> {
    static P: OnceLock<Mutex<Sender<Msg>>> = OnceLock::new();
    P.get_or_init(|| {
        let (tx, rx) = channel();
        std::thread::Builder::new().name("neoos9-sound".into()).spawn(move || mixer(rx)).ok();
        Mutex::new(tx)
    })
}

fn open_output() -> Option<std::process::Child> {
    use std::process::{Command, Stdio};
    let players: [&[&str]; 3] = [
        &["pacat", "--playback", "--raw", "--format=s16le", "--rate=44100", "--channels=2", "--latency-msec=40", "--client-name=NeoOS 9", "--stream-name=Interface sounds"],
        &["pw-cat", "--playback", "--raw", "--format", "s16", "--rate", "44100", "--channels", "2", "--latency", "40ms", "-"],
        &["aplay", "-q", "-t", "raw", "-f", "S16_LE", "-r", "44100", "-c", "2", "--buffer-time=60000"],
    ];
    for p in players {
        if let Ok(c) = Command::new(p[0]).args(&p[1..]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            if let Some(stdin) = &c.stdin {
                // A small pipe keeps sounds in step with what's on screen.
                use std::os::fd::AsRawFd;
                unsafe {
                    libc_fcntl_pipe_size(stdin.as_raw_fd(), 4096);
                }
            }
            return Some(c);
        }
    }
    None
}

unsafe fn libc_fcntl_pipe_size(fd: i32, size: i32) {
    extern "C" {
        fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    }
    const F_SETPIPE_SZ: i32 = 1031;
    fcntl(fd, F_SETPIPE_SZ, size);
}

fn mixer(rx: Receiver<Msg>) {
    let chunk = (RATE / 100) as usize * 2; // 10 ms, stereo
    fn take(voices: &mut Vec<Voice>, m: Msg) {
        match m {
            Msg::Play(p) => {
                // The same sound restarting replaces itself (menus).
                voices.retain(|v| !(Arc::ptr_eq(&v.pcm, &p) && v.looping.is_none()));
                voices.push(Voice { pcm: p, pos: 0, looping: None, fading: false });
            }
            Msg::Loop(k, p) => {
                if let Some(v) = voices.iter_mut().find(|v| v.looping == Some(k)) {
                    v.fading = false;
                } else {
                    voices.push(Voice { pcm: p, pos: 0, looping: Some(k), fading: false });
                }
            }
            Msg::Stop(k) => {
                for v in voices.iter_mut().filter(|v| v.looping == Some(k)) {
                    v.fading = true;
                }
            }
        }
    }
    loop {
        // Idle: wait for a sound, then start the output.
        let Ok(first) = rx.recv() else { return };
        let mut voices: Vec<Voice> = vec![];
        take(&mut voices, first);
        if voices.is_empty() {
            continue;
        }
        let Some(mut child) = open_output() else { continue };
        let mut idle = 0;
        let mut buf = vec![0i16; chunk];
        let mut bytes = vec![0u8; chunk * 2];
        let mut stdin = child.stdin.take();
        while idle < 150 {
            loop {
                match if voices.is_empty() { rx.recv_timeout(Duration::from_millis(10)) } else { rx.try_recv().map_err(|_| RecvTimeoutError::Timeout) } {
                    Ok(m) => take(&mut voices, m),
                    Err(RecvTimeoutError::Disconnected) => return,
                    Err(_) => break,
                }
            }
            for s in buf.iter_mut() {
                *s = 0;
            }
            for v in voices.iter_mut() {
                let n = v.pcm.len();
                if n == 0 {
                    v.pos = 0;
                    v.looping = None;
                    continue;
                }
                for (i, out) in buf.iter_mut().enumerate() {
                    if v.pos >= n {
                        if v.looping.is_some() {
                            v.pos = 0;
                        } else {
                            break;
                        }
                    }
                    let mut s = v.pcm[v.pos] as i32;
                    if v.fading {
                        s = s * (chunk - i) as i32 / chunk as i32;
                    }
                    *out = out.saturating_add(s as i16);
                    v.pos += 1;
                }
            }
            voices.retain(|v| !v.fading && (v.looping.is_some() || v.pos < v.pcm.len()));
            idle = if voices.is_empty() { idle + 1 } else { 0 };
            // Effects volume, on a curve so the slider feels even.
            let lv = LEVEL.load(Ordering::Relaxed) as i32;
            let gain = lv * lv; // out of 10000
            for (i, s) in buf.iter().enumerate() {
                let v = if gain >= 10000 { *s } else { ((*s as i32 * gain) / 10000) as i16 };
                bytes[i * 2..i * 2 + 2].copy_from_slice(&v.to_le_bytes());
            }
            match stdin.as_mut() {
                Some(w) => {
                    if w.write_all(&bytes).is_err() {
                        break;
                    }
                }
                None => break,
            }
        }
        drop(stdin);
        let _ = child.wait();
    }
}

/// The downloader: a shell script using git or curl.
pub const GET_SOUNDS_SCRIPT: &str = r#"
set -e
DEST="$1"
REPO=https://github.com/EHowardHill/Mac-OS-9-Platinum-Sounds
RAW=https://raw.githubusercontent.com/EHowardHill/Mac-OS-9-Platinum-Sounds/HEAD/wav
mkdir -p "$DEST"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
if command -v git >/dev/null 2>&1 && git clone -q --depth 1 "$REPO" "$TMP/src" 2>/dev/null; then
    for f in "$TMP"/src/wav/*_mp3-to.wav; do
        code=$(basename "$f" _mp3-to.wav)
        case "$code" in *" "*) continue;; esac
        cp "$f" "$DEST/$code.wav"
    done
else
    for code in $CODES; do
        curl -fsSL "$RAW/${code}_mp3-to.wav" -o "$DEST/$code.wav" || rm -f "$DEST/$code.wav"
    done
fi
test -f "$DEST/mnuo.wav"
"#;

/// Download the Platinum sound track into `dest`. Blocking.
pub fn download(dest: &Path) -> Result<(), String> {
    let out = std::process::Command::new("sh")
        .arg("-c")
        .arg(GET_SOUNDS_SCRIPT)
        .arg("get-sounds")
        .arg(dest)
        .env("CODES", CODES.join(" "))
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let e: String = String::from_utf8_lossy(&out.stderr).trim().chars().take(300).collect();
        Err(if e.is_empty() { "The download failed. Is git or curl installed, and are you online?".into() } else { e })
    }
}
