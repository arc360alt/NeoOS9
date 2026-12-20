//! `neoos9 notifyd`: the notification server (org.freedesktop.Notifications).
//!
//! Every program that sends desktop notifications (notify-send, browsers,
//! chat apps, Voyager's extensions, the screenshot tool…) talks to this over
//! DBus. Each notification is a small Platinum floating window in the
//! top-right corner, under the menu bar; they stack downwards and go away
//! after a few seconds (not while the pointer is over them).

use neoui::{App, Cx, Ui, WinId, WinKind, WindowSpec};
use platinum::{font, Image, Rect, BLACK, WHITE};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::Value;

const PATH: &str = "/org/freedesktop/Notifications";
const IFACE: &str = "org.freedesktop.Notifications";
const W: i32 = 320;
const TITLE_H: i32 = 16;
const GAP: i32 = 8;
const ICON: i32 = 40;
const DEFAULT_MS: u64 = 6000;

struct Note {
    id: u32,
    app: String,
    summary: String,
    body: String,
    icon: Option<Image>,
    /// (key, label); "default" is clicking the notification.
    actions: Vec<(String, String)>,
    /// None: stays until dismissed.
    timeout: Option<Duration>,
    resident: bool,
    /// Urgent: shows even with Do Not Disturb on.
    critical: bool,
}

enum Cmd {
    Show(Note),
    Close(u32),
    Osd(String),
}

struct Shared {
    cmds: Mutex<Vec<Cmd>>,
    next: Mutex<u32>,
    waker: neoui::x::Waker,
}

struct Server {
    sh: Arc<Shared>,
}

/// Plain text from the little HTML subset notifications may use.
fn strip_markup(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#39;", "'").replace("&amp;", "&")
}

/// The (iiibiiay) raw image hint.
fn raw_image(v: &Value) -> Option<Image> {
    let Value::Structure(st) = v else { return None };
    let f = st.fields();
    if f.len() < 7 {
        return None;
    }
    let int = |i: usize| -> Option<i32> {
        match &f[i] {
            Value::I32(n) => Some(*n),
            _ => None,
        }
    };
    let (w, h, stride) = (int(0)?, int(1)?, int(2)?);
    let alpha = matches!(&f[3], Value::Bool(true));
    let channels = int(5)?;
    let data: Vec<u8> = match &f[6] {
        Value::Array(a) => a.iter().filter_map(|b| if let Value::U8(b) = b { Some(*b) } else { None }).collect(),
        _ => return None,
    };
    if w <= 0 || h <= 0 || w > 4096 || h > 4096 || channels < 3 {
        return None;
    }
    let mut img = Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let o = (y * stride + x * channels) as usize;
            if o + channels as usize > data.len() {
                return None;
            }
            let a = if alpha && channels >= 4 { data[o + 3] as u32 } else { 255 };
            img.px[(y * w + x) as usize] = (a << 24) | ((data[o] as u32) << 16) | ((data[o + 1] as u32) << 8) | data[o + 2] as u32;
        }
    }
    Some(img)
}

fn icon_from_name(name: &str) -> Option<Image> {
    if name.is_empty() {
        return None;
    }
    let path = name.strip_prefix("file://").unwrap_or(name);
    if path.starts_with('/') {
        return neoui::xdg::load_image(std::path::Path::new(path), ICON);
    }
    neoui::xdg::find_icon(name, ICON).or_else(|| platinum::icons::icon(name, 32))
}

/// Fit an icon (or a picture, like a screenshot) in the icon square.
fn fit(img: Image) -> Image {
    if img.w <= ICON && img.h <= ICON {
        return img;
    }
    let k = (ICON as f32 / img.w as f32).min(ICON as f32 / img.h as f32);
    img.resized(((img.w as f32 * k) as i32).max(1), ((img.h as f32 * k) as i32).max(1))
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
    #[allow(clippy::too_many_arguments)]
    fn notify(&self, app_name: &str, replaces_id: u32, app_icon: &str, summary: &str, body: &str, actions: Vec<String>, hints: HashMap<&str, Value<'_>>, expire_timeout: i32) -> u32 {
        let id = if replaces_id != 0 {
            replaces_id
        } else {
            let mut n = self.sh.next.lock().unwrap();
            *n += 1;
            *n
        };
        let mut icon = ["image-data", "image_data"].iter().find_map(|k| hints.get(k).and_then(raw_image));
        if icon.is_none() {
            icon = ["image-path", "image_path"].iter().find_map(|k| match hints.get(k) {
                Some(Value::Str(s)) => icon_from_name(s),
                _ => None,
            });
        }
        if icon.is_none() {
            icon = icon_from_name(app_icon);
        }
        if icon.is_none() {
            icon = hints.get("icon_data").and_then(raw_image);
        }
        if icon.is_none() {
            // The sender's own icon, from its .desktop file.
            if let Some(Value::Str(d)) = hints.get("desktop-entry") {
                icon = neoui::xdg::find_app(&format!("{d}.desktop")).and_then(|e| e.icon_image(ICON));
            }
        }
        let critical = matches!(hints.get("urgency"), Some(Value::U8(2)));
        let resident = matches!(hints.get("resident"), Some(Value::Bool(true)));
        let timeout = match expire_timeout {
            0 => None,
            t if t < 0 => (!critical).then(|| Duration::from_millis(DEFAULT_MS)),
            t => Some(Duration::from_millis(t.max(1500) as u64)),
        };
        let actions = actions.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0].clone(), c[1].clone())).collect();
        let note = Note { id, app: app_name.to_string(), summary: strip_markup(summary), body: strip_markup(body), icon: icon.map(fit), actions, timeout, resident, critical };
        self.sh.cmds.lock().unwrap().push(Cmd::Show(note));
        self.sh.waker.wake();
        id
    }

    fn close_notification(&self, id: u32) {
        self.sh.cmds.lock().unwrap().push(Cmd::Close(id));
        self.sh.waker.wake();
    }

    fn get_capabilities(&self) -> Vec<&'static str> {
        vec!["body", "actions", "icon-static", "persistence"]
    }

    fn get_server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        ("NeoOS 9", "NeoOS", env!("CARGO_PKG_VERSION"), "1.2")
    }

    #[zbus(signal)]
    async fn notification_closed(e: &SignalEmitter<'_>, id: u32, reason: u32) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn action_invoked(e: &SignalEmitter<'_>, id: u32, action_key: &str) -> zbus::Result<()>;
}

/// Volume and brightness keys (from `neoos9 osd`).
struct OsdServer {
    sh: Arc<Shared>,
}

#[zbus::interface(name = "org.neoos9.OSD")]
impl OsdServer {
    fn key(&self, action: &str) {
        self.sh.cmds.lock().unwrap().push(Cmd::Osd(action.to_string()));
        self.sh.waker.wake();
    }
}

struct Shown {
    note: Note,
    win: WinId,
    h: i32,
    until: Option<Instant>,
}

struct Notifyd {
    sh: Arc<Shared>,
    conn: zbus::blocking::Connection,
    shown: Vec<Shown>,
    /// The volume/brightness display: window, what it shows, when it goes.
    osd: Option<(WinId, crate::osd::Level, Instant)>,
    /// Do Not Disturb as last seen, and how many were held while it's on.
    dnd: bool,
    held: u32,
}

/// The notification log Notification Center shows: one line per
/// notification, tab separated: time, application, summary, body, held.
pub fn log_path() -> std::path::PathBuf {
    platinum::theme::data_dir().join("notifications.log")
}

/// One line of the log.
pub struct Logged {
    pub time: i64,
    pub app: String,
    pub summary: String,
    pub body: String,
    pub held: bool,
}

pub fn read_log() -> Vec<Logged> {
    std::fs::read_to_string(log_path())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() >= 5).then(|| Logged { time: f[0].parse().unwrap_or(0), app: f[1].to_string(), summary: f[2].to_string(), body: f[3].to_string(), held: f[4] == "1" })
        })
        .collect()
}

/// Add a notification to the log (keeping the newest 500).
fn log_note(note: &Note, held: bool) {
    use std::io::Write;
    let clean = |s: &str| s.replace(['\t', '\r'], " ").replace('\n', " / ");
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let line = format!("{t}\t{}\t{}\t{}\t{}\n", clean(&note.app), clean(&note.summary), clean(&note.body), held as u8);
    let p = log_path();
    let _ = std::fs::create_dir_all(platinum::theme::data_dir());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = f.write_all(line.as_bytes());
    }
    if std::fs::metadata(&p).map(|m| m.len() > 200_000).unwrap_or(false) {
        let text = std::fs::read_to_string(&p).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        let keep = lines[lines.len().saturating_sub(500)..].join("\n") + "\n";
        let _ = std::fs::write(&p, keep);
    }
}

/// Wrapped lines of the summary and body for the text column.
fn lines(note: &Note) -> (Vec<String>, Vec<String>) {
    let tw = text_w(note);
    let s: Vec<String> = font::system().wrap(&note.summary, tw).into_iter().take(2).collect();
    let b: Vec<String> = note.body.lines().flat_map(|l| font::views().wrap(l, tw)).take(6).collect();
    (s, b)
}

fn text_x(note: &Note) -> i32 {
    if note.icon.is_some() {
        ICON + 20
    } else {
        12
    }
}

fn text_w(note: &Note) -> i32 {
    W - text_x(note) - 12
}

fn buttons(note: &Note) -> Vec<&(String, String)> {
    note.actions.iter().filter(|a| a.0 != "default" && !a.1.is_empty()).take(3).collect()
}

fn height(note: &Note) -> i32 {
    let (s, b) = lines(note);
    let text = s.len() as i32 * 16 + b.len() as i32 * 13 + if b.is_empty() { 0 } else { 4 };
    let mut h = TITLE_H + 10 + text.max(if note.icon.is_some() { ICON } else { 0 }) + 10;
    if !buttons(note).is_empty() {
        h += 28;
    }
    h
}

impl Notifyd {
    fn top(cx: &Cx) -> (i32, i32) {
        let (sw, _) = cx.x.screen_size();
        let bar = platinum::menu::bar_dims_for(&cx.settings).h;
        (sw / cx.scale - W - GAP, bar + GAP)
    }

    fn layout(&mut self, cx: &mut Cx) {
        let (x, mut y) = Self::top(cx);
        for s in &self.shown {
            cx.move_window(s.win, x, y);
            y += s.h + GAP;
        }
    }

    fn show(&mut self, cx: &mut Cx, note: Note) {
        // Do Not Disturb: into Notification Center only (urgent ones still
        // show; replacements of one on screen too).
        let replacing = self.shown.iter().any(|s| s.note.id == note.id);
        let hold = cx.settings.bool_or("do-not-disturb", false) && !note.critical && !replacing;
        if !replacing {
            log_note(&note, hold);
        }
        if hold {
            self.held += 1;
            let _ = self.conn.emit_signal(None::<&str>, PATH, IFACE, "NotificationClosed", &(note.id, 1u32));
            return;
        }
        let h = height(&note);
        if let Some(i) = self.shown.iter().position(|s| s.note.id == note.id) {
            // Replaced: same place in the stack.
            let s = &mut self.shown[i];
            s.until = note.timeout.map(|t| Instant::now() + t);
            if s.h != h {
                cx.resize(s.win, W, h);
                s.h = h;
            }
            s.note = note;
            cx.redraw(s.win);
            self.layout(cx);
            return;
        }
        let (x, mut y) = Self::top(cx);
        for s in &self.shown {
            y += s.h + GAP;
        }
        let win = cx.open_window(WindowSpec::new("Notification", W, h).kind(WinKind::Panel).at(x, y).min(1, 1).fixed());
        let until = note.timeout.map(|t| Instant::now() + t);
        self.shown.push(Shown { note, win, h, until });
        cx.play_sound("notification");
    }

    /// Take a notification away; reason 1 expired, 2 dismissed, 3 closed by
    /// the program.
    fn remove(&mut self, cx: &mut Cx, id: u32, reason: u32) {
        let Some(i) = self.shown.iter().position(|s| s.note.id == id) else { return };
        let s = self.shown.remove(i);
        cx.close(s.win);
        let _ = self.conn.emit_signal(None::<&str>, PATH, IFACE, "NotificationClosed", &(id, reason));
        self.layout(cx);
    }

    fn invoke(&mut self, cx: &mut Cx, id: u32, key: &str) {
        let _ = self.conn.emit_signal(None::<&str>, PATH, IFACE, "ActionInvoked", &(id, key));
        // Software Update's "Log Out Now": done here, so it works even if
        // the updater that sent it isn't listening any more.
        if key == "logout" && self.shown.iter().any(|s| s.note.id == id && s.note.app == "Software Update") {
            crate::catalog::log_out(&cx.x);
        }
        if key == "open-center" {
            crate::catalog::launch("notifications");
        }
        let resident = self.shown.iter().find(|s| s.note.id == id).map(|s| s.note.resident).unwrap_or(false);
        if !resident {
            self.remove(cx, id, 2);
        }
    }

    fn show_osd(&mut self, cx: &mut Cx, action: &str) {
        let Some(lv) = crate::osd::apply(action) else { return };
        let until = Instant::now() + Duration::from_millis(1500);
        match &mut self.osd {
            Some((w, l, u)) => {
                *l = lv;
                *u = until;
                cx.redraw(*w);
            }
            None => {
                let (sw, sh) = cx.x.screen_size();
                let (sw, sh) = (sw / cx.scale, sh / cx.scale);
                let (ow, oh) = (crate::osd::W, crate::osd::H);
                let w = cx.open_window(WindowSpec::new("Volume", ow, oh).kind(WinKind::Panel).at((sw - ow) / 2, sh * 3 / 4 - oh / 2).min(1, 1).fixed());
                self.osd = Some((w, lv, until));
            }
        }
    }

    fn schedule(&self, cx: &mut Cx) {
        if let Some(t) = self.shown.iter().filter_map(|s| s.until).chain(self.osd.map(|o| o.2)).min() {
            let ms = t.saturating_duration_since(Instant::now()).as_millis() as u64;
            cx.set_timer(ms.max(50));
        }
    }
}

pub fn run() {
    neoui::run("Notifications", "NeoOS9-Notifications", platinum::icons::icon("sf-system", 32), |cx| {
        let sh = Arc::new(Shared { cmds: Mutex::new(vec![]), next: Mutex::new(0), waker: cx.app_waker() });
        let conn = zbus::blocking::connection::Builder::session()
            .and_then(|b| b.serve_at(PATH, Server { sh: sh.clone() }))
            .and_then(|b| b.serve_at("/org/neoos9/OSD", OsdServer { sh: sh.clone() }))
            .and_then(|b| b.build())
            .and_then(|c| {
                c.request_name_with_flags("org.freedesktop.Notifications", zbus::fdo::RequestNameFlags::DoNotQueue.into())
                    .map_err(zbus::Error::from)
                    .and_then(|r| if r == zbus::fdo::RequestNameReply::PrimaryOwner { Ok(c) } else { Err(zbus::Error::NameTaken) })
            });
        match conn {
            Ok(conn) => {
                let dnd = cx.settings.bool_or("do-not-disturb", false);
                Notifyd { sh, conn, shown: vec![], osd: None, dnd, held: 0 }
            }
            Err(e) => {
                // Another notification server is already running.
                eprintln!("neoos9 notifyd: {e}");
                std::process::exit(0);
            }
        }
    });
}

impl App for Notifyd {
    fn persistent(&self) -> bool {
        true
    }

    fn settings_changed(&mut self, cx: &mut Cx) {
        let dnd = cx.settings.bool_or("do-not-disturb", false);
        if self.dnd && !dnd && self.held > 0 {
            // Back from Do Not Disturb: say what was held.
            let n = self.held;
            let id = {
                let mut g = self.sh.next.lock().unwrap();
                *g += 1;
                *g
            };
            let note = Note {
                id,
                app: "Notification Center".into(),
                summary: if n == 1 { "1 notification arrived while Do Not Disturb was on.".into() } else { format!("{n} notifications arrived while Do Not Disturb was on.") },
                body: String::new(),
                icon: platinum::icons::icon("sf-system-logs", 32).map(fit),
                actions: vec![("open-center".into(), "Show".into())],
                timeout: Some(Duration::from_millis(DEFAULT_MS * 2)),
                resident: false,
                critical: false,
            };
            self.held = 0;
            self.dnd = dnd;
            // Not logged: it's about the log.
            let h = height(&note);
            let (x, mut y) = Self::top(cx);
            for s in &self.shown {
                y += s.h + GAP;
            }
            let win = cx.open_window(WindowSpec::new("Notification", W, h).kind(WinKind::Panel).at(x, y).min(1, 1).fixed());
            let until = note.timeout.map(|t| Instant::now() + t);
            self.shown.push(Shown { note, win, h, until });
            return;
        }
        if dnd && !self.dnd {
            self.held = 0;
        }
        self.dnd = dnd;
    }

    fn tick(&mut self, cx: &mut Cx) {
        self.sh.waker.clear();
        let cmds: Vec<Cmd> = std::mem::take(&mut *self.sh.cmds.lock().unwrap());
        for c in cmds {
            match c {
                Cmd::Show(n) => self.show(cx, n),
                Cmd::Close(id) => self.remove(cx, id, 3),
                Cmd::Osd(a) => self.show_osd(cx, &a),
            }
        }
        let now = Instant::now();
        if let Some((w, _, until)) = self.osd {
            if until <= now {
                cx.close(w);
                self.osd = None;
            }
        }
        let expired: Vec<u32> = self.shown.iter().filter(|s| s.until.map(|t| t <= now).unwrap_or(false)).map(|s| s.note.id).collect();
        for id in expired {
            self.remove(cx, id, 1);
        }
        self.schedule(cx);
    }

    fn ui(&mut self, ui: &mut Ui) {
        if let Some((w, lv, _)) = self.osd {
            if w == ui.win {
                let ac = ui.accent();
                crate::osd::paint(ui.c, lv, &ac);
                self.schedule(ui.cx);
                return;
            }
        }
        let Some(i) = self.shown.iter().position(|s| s.win == ui.win) else { return };
        ui.want_motion();
        let (w, h) = (ui.w, ui.h);
        let all = Rect::new(0, 0, w, h);
        let hover = ui.hover(all);
        let c = &mut *ui.c;
        // A Platinum floating window: black edge, bevel, striped title bar.
        c.fill(all, 0xDDDDDD);
        c.outline(all, BLACK);
        c.bevel(all.inset(1), WHITE, 0x999999);
        for yy in (4..TITLE_H - 3).step_by(2) {
            c.hline(22, w - 6, yy, 0x999999);
            c.hline(22, w - 6, yy + 1, WHITE);
        }
        let note = &self.shown[i].note;
        let small = font::views();
        let app = if note.app.is_empty() { "Notification".to_string() } else { note.app.clone() };
        let tw = small.width(&app).min(w - 80);
        let tx = (w - tw) / 2;
        c.fill(Rect::new(tx - 6, 2, tw + 12, TITLE_H - 3), 0xDDDDDD);
        small.draw(c, tx, 12, &app, BLACK);
        c.hline(2, w - 3, TITLE_H, 0x999999);
        // Close box.
        let close = Rect::new(7, 3, 11, 11);
        c.fill(close, 0xDDDDDD);
        c.outline(close, BLACK);
        c.bevel(close.inset(1), 0x999999, WHITE);
        let tx = text_x(note);
        let mut y = TITLE_H + 10;
        if let Some(img) = &note.icon {
            c.image(img, 12 + (ICON - img.w) / 2, y + (ICON - img.h) / 2);
        }
        let (sl, bl) = lines(note);
        for l in &sl {
            font::system().draw(c, tx, y + 12, l, BLACK);
            y += 16;
        }
        if !bl.is_empty() {
            y += 4;
        }
        for l in &bl {
            small.draw(c, tx, y + 10, l, BLACK);
            y += 13;
        }
        let id = note.id;
        let btns: Vec<(String, String)> = buttons(note).into_iter().cloned().collect();
        let has_default = note.actions.iter().any(|a| a.0 == "default");
        let mut bx = w - 12;
        let mut chosen = None;
        for (key, label) in btns.iter().rev() {
            let bw = (font::system().width(label) + 24).max(64);
            bx -= bw;
            if ui.button(Rect::new(bx, h - 30, bw, 20), label) {
                chosen = Some(key.clone());
            }
            bx -= 8;
        }
        if hover {
            // Not while you're reading it.
            if let Some(t) = self.shown[i].note.timeout {
                self.shown[i].until = Some(Instant::now() + t.max(Duration::from_secs(3)));
            }
        }
        if let Some(k) = chosen {
            self.invoke(ui.cx, id, &k);
        } else if ui.pressed_in(close.inset(-3)) {
            self.remove(ui.cx, id, 2);
        } else if ui.pressed_in(Rect::new(0, TITLE_H, w, h - TITLE_H - if btns.is_empty() { 0 } else { 34 })) {
            if has_default {
                self.invoke(ui.cx, id, "default");
            } else {
                self.remove(ui.cx, id, 2);
            }
        }
        self.schedule(ui.cx);
    }
}
