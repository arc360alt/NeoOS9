//! The Extensions Manager control panel (`neoos9 panel extensions`): turn
//! NeoOS's own parts, startup items and other programs that start at login
//! on or off, with sets like Mac OS 9's. Also the startup screen
//! (`neoos9 splash`), with extension icons marching along the bottom.

use neoui::xdg::{self, DesktopEntry};
use neoui::{App, Cx, Menu, Ui, WinId, WindowSpec};
use platinum::{font, gray, icons, theme, widgets, Image, Rect, Settings, BLACK, WHITE};
use std::path::{Path, PathBuf};

/// NeoOS's own parts: (id, name, icon, what it does). The setting
/// "ext-off" lists the ones turned off.
pub const PARTS: &[(&str, &str, &str, &str)] = &[
    ("seeker", "Seeker Desktop", "neo-logo", "Desktop icons and the file browser"),
    ("notifyd", "Notifications", "clipping", "Shows notifications and the volume display"),
    ("updater", "Software Update", "sf-software-components", "Checks GitHub for new versions"),
    ("strip", "Control Strip", "control-panels", "Quick settings along the bottom of the screen"),
    ("splash", "Startup Screen", "sf-startup-items", "The NeoOS screen while you log in"),
];

pub fn part_enabled(s: &Settings, id: &str) -> bool {
    match id {
        "strip" => s.bool_or("control-strip", true),
        _ => !s.str_or("ext-off", "").split(',').any(|p| p.trim() == id),
    }
}

fn set_part(s: &mut Settings, id: &str, on: bool) {
    if id == "strip" {
        s.set_bool("control-strip", on);
        return;
    }
    let mut off: Vec<String> = s.str_or("ext-off", "").split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty() && p != id).collect();
    if !on {
        off.push(id.to_string());
    }
    s.set("ext-off", &off.join(","));
}

fn items_path(off: bool) -> PathBuf {
    theme::config_dir().join(if off { "startup-items-off" } else { "startup-items" })
}

fn read_items(off: bool) -> Vec<String> {
    std::fs::read_to_string(items_path(off)).unwrap_or_default().lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(String::from).collect()
}

fn write_items(off: bool, items: &[String]) {
    let _ = std::fs::create_dir_all(theme::config_dir());
    let _ = std::fs::write(items_path(off), items.join("\n") + if items.is_empty() { "" } else { "\n" });
}

fn item_name(l: &str) -> String {
    if l.ends_with(".desktop") {
        xdg::find_app(l).or_else(|| DesktopEntry::parse(Path::new(l), l)).map(|e| e.name).unwrap_or_else(|| l.to_string())
    } else {
        l.to_string()
    }
}

#[derive(Clone)]
enum Row {
    Header(&'static str),
    Part(usize),
    Item(String),
    Auto(PathBuf, String),
}

struct Panel {
    rows: Vec<(Row, bool)>,
    top: i32,
    set: usize,
}

pub fn run() {
    let icon = icons::icon("sf-extensions", 32).unwrap_or_else(|| icons::icon_or_doc("application", 32));
    neoui::run("Extensions Manager", "NeoOS9-Panel-extensions", Some(icon.clone()), move |cx| {
        cx.open_window(WindowSpec::new("Extensions Manager", 500, 420).min(400, 300).at(150, 60).icon(Some(icon)));
        let mut p = Panel { rows: vec![], top: 0, set: 0 };
        p.load();
        p
    });
}

impl Panel {
    fn load(&mut self) {
        let s = Settings::load();
        let mut rows = vec![(Row::Header("NeoOS"), true)];
        for (i, p) in PARTS.iter().enumerate() {
            rows.push((Row::Part(i), part_enabled(&s, p.0)));
        }
        let (on, off) = (read_items(false), read_items(true));
        if !on.is_empty() || !off.is_empty() {
            rows.push((Row::Header("Startup Items"), true));
            for l in on {
                rows.push((Row::Item(l), true));
            }
            for l in off {
                rows.push((Row::Item(l), false));
            }
        }
        let auto = crate::panels::autostart_list();
        if !auto.is_empty() {
            rows.push((Row::Header("Programs That Start Automatically"), true));
            for (p, name, en) in auto {
                rows.push((Row::Auto(p, name), en));
            }
        }
        self.rows = rows;
    }

    fn toggle(&mut self, cx: &mut Cx, i: usize, on: bool) {
        let row = self.rows[i].0.clone();
        self.rows[i].1 = on;
        match row {
            Row::Header(_) => {}
            Row::Part(k) => crate::apps::change_settings(cx, |s| set_part(s, PARTS[k].0, on)),
            Row::Item(l) => {
                let (mut a, mut b) = (read_items(false), read_items(true));
                a.retain(|x| x != &l);
                b.retain(|x| x != &l);
                if on { a.push(l) } else { b.push(l) }
                write_items(false, &a);
                write_items(true, &b);
            }
            Row::Auto(p, _) => crate::panels::set_autostart_pub(&p, on),
        }
    }

    fn apply_set(&mut self, cx: &mut Cx, set: usize) {
        for i in 0..self.rows.len() {
            let want = match (&self.rows[i].0, set) {
                (Row::Header(_), _) => continue,
                (_, 1) => true,
                (Row::Part(_), 2) => true,
                (_, 2) => false,
                _ => continue,
            };
            if self.rows[i].1 != want {
                self.toggle(cx, i, want);
            }
        }
    }
}

impl App for Panel {
    fn ui(&mut self, ui: &mut Ui) {
        let (w, h) = (ui.w, ui.h);
        ui.label(14, 24, "Selected Set:");
        let sets = ["My Settings", "All On", "NeoOS Only"];
        let mut set = self.set;
        if ui.popup_str(Rect::new(110, 10, 160, 20), &sets, &mut set) {
            let cx = &mut *ui.cx;
            self.apply_set(cx, set);
            self.set = 0;
        }
        let box_r = Rect::new(14, 40, w - 28, h - 100);
        widgets::edit_frame(ui.c, box_r);
        let inner = box_r.inset(2);
        // Column heads.
        let head = Rect::new(inner.x, inner.y, inner.w, 18);
        ui.c.fill(head, gray(0xD));
        ui.c.hline(head.x, head.right() - 1, head.bottom() - 1, gray(8));
        let f = font::views();
        f.draw(ui.c, head.x + 6, head.y + 13, "On", BLACK);
        f.draw(ui.c, head.x + 56, head.y + 13, "Name", BLACK);
        f.draw(ui.c, head.x + inner.w * 3 / 5, head.y + 13, "Kind", BLACK);
        let list = Rect::new(inner.x, head.bottom(), inner.w - 16, inner.h - 18);
        let rh = 22;
        let rows = (list.h / rh).max(1);
        let max_top = (self.rows.len() as i32 - rows).max(0);
        let d = ui.take_scroll(box_r);
        self.top = (self.top - d).clamp(0, max_top);
        let mut toggled = None;
        ui.c.push_clip(list);
        for (i, (row, on)) in self.rows.iter().enumerate().skip(self.top as usize).take(rows as usize + 1) {
            let y = list.y + (i as i32 - self.top) * rh;
            match row {
                Row::Header(t) => {
                    ui.c.fill(Rect::new(list.x, y, list.w, rh), gray(0xE));
                    font::system().draw(ui.c, list.x + 8, y + 16, t, BLACK);
                }
                _ => {
                    let mut v = *on;
                    let (name, kind, icon) = match row {
                        Row::Part(k) => (PARTS[*k].1.to_string(), PARTS[*k].3.to_string(), icons::icon(PARTS[*k].2, 16)),
                        Row::Item(l) => (item_name(l), "Startup item".to_string(), icons::icon("sf-startup-items", 16)),
                        Row::Auto(_, n) => (n.clone(), "Starts automatically".to_string(), icons::icon("ext-generic", 16)),
                        Row::Header(_) => unreachable!(),
                    };
                    if ui.checkbox(list.x + 8, y + 3, "", &mut v) {
                        toggled = Some((i, v));
                    }
                    if let Some(ic) = icon {
                        ui.image(&ic, list.x + 32, y + 3);
                    }
                    let nx = list.x + 54;
                    let kx = inner.x + inner.w * 3 / 5;
                    f.draw(ui.c, nx, y + 15, &f.truncate(&name, kx - nx - 8), if v { BLACK } else { gray(7) });
                    f.draw(ui.c, kx, y + 15, &f.truncate(&kind, list.right() - kx - 4), gray(4));
                    ui.c.hline(list.x, list.right() - 1, y + rh - 1, gray(0xE));
                }
            }
        }
        ui.c.pop();
        let mut t = self.top;
        if ui.scrollbar(Rect::new(inner.right() - 16, head.bottom(), 16, list.h), true, &mut t, max_top, rows, 1) {
            self.top = t;
        }
        if let Some((i, v)) = toggled {
            let cx = &mut *ui.cx;
            self.toggle(cx, i, v);
        }
        ui.small(14, h - 38, "Changes take effect the next time you log in.");
        if ui.button(Rect::new(w - 196, h - 32, 84, 20), "Revert") {
            self.load();
        }
        if ui.default_button(Rect::new(w - 102, h - 32, 88, 20), "Log Out…") {
            ui.cx.alert(None, "logout", "caution", "Log out now?", "Your applications will be closed. The changes take effect when you log back in.", &["Log Out", "Cancel"]);
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![crate::apps::file_menu_close_quit(), neoui::std_menus::edit(false, false, true), crate::apps::help_menu("Extensions Manager")]
    }

    fn alert_result(&mut self, cx: &mut Cx, tag: &str, button: usize) {
        if tag == "logout" && button == 0 {
            crate::catalog::log_out(&cx.x);
        }
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        crate::apps::common_menu(cx, win, id, "Extensions Manager", "Turn the parts of NeoOS and the programs that start when you log in on or off.");
    }
}

// ---- the startup screen ---------------------------------------------------------------------

/// Icons to show while starting: system "extensions", NeoOS's parts, then
/// programs that start automatically.
fn splash_icons() -> Vec<Image> {
    let s = Settings::load();
    let mut names: Vec<&str> = vec!["ext-chip", "ext-display", "ext-audio", "ext-input", "ext-usb", "ext-security"];
    if crate::network::available() {
        names.push("ext-wifi");
    }
    if crate::bluetooth::available() {
        names.push("ext-bluetooth");
    }
    if crate::printing::available() {
        names.push("ext-printmonitor");
    }
    names.push("cp-zacmenu");
    for p in PARTS.iter().filter(|p| p.0 != "splash" && part_enabled(&s, p.0)) {
        names.push(p.2);
    }
    let mut v: Vec<Image> = names.iter().filter_map(|n| icons::icon(n, 32)).collect();
    for (path, _, on) in crate::panels::autostart_list() {
        if !on {
            continue;
        }
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let icon = xdg::find_app(&name).and_then(|e| xdg::find_icon(&e.icon, 32)).or_else(|| icons::icon("ext-generic", 32));
        v.extend(icon);
    }
    v
}

pub fn splash_enabled() -> bool {
    part_enabled(&Settings::load(), "splash")
}

/// Tell the startup screen the session is up.
/// The session clears the signal before the startup screen opens, so a
/// slow-starting splash can't wipe a signal that already came.
pub fn clear_started() {
    use x11rb::protocol::xproto::ConnectionExt as _;
    let Ok(x) = neoui::X::connect() else { return };
    if let Ok(Ok(a)) = x.conn.intern_atom(false, b"_NEOOS9_STARTED").map(|c| c.reply()) {
        let _ = x.conn.delete_property(x.root, a.atom);
        x.flush();
    }
}

pub fn signal_started() {
    use x11rb::protocol::xproto::{ConnectionExt as _, AtomEnum, PropMode};
    let Ok(x) = neoui::X::connect() else { return };
    let Ok(a) = x.conn.intern_atom(false, b"_NEOOS9_STARTED").map(|c| c.reply()) else { return };
    if let Ok(a) = a {
        let _ = x.conn.change_property(PropMode::REPLACE, x.root, a.atom, AtomEnum::CARDINAL, 32, 1, &1u32.to_ne_bytes());
        x.flush();
    }
}

/// `neoos9 splash`.
/// How long the startup screen shows at least (Appearance ▸ Options).
pub fn splash_secs(s: &Settings) -> u64 {
    s.int_or("splash-seconds", 7).clamp(1, 15) as u64
}

/// When each startup icon appears (ms from the start, ascending). Each
/// "loads" for a different, random-looking time — some quick, a few slow —
/// and together they take `total_ms`.
fn load_times(n: usize, total_ms: u64) -> Vec<u64> {
    // A small xorshift generator seeded from the clock: different every login.
    let mut x = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1) | 1;
    let mut rnd = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % 1000) as f64 / 1000.0
    };
    // Mostly short steps, with the odd long pause (a "slow" module).
    let steps: Vec<f64> = (0..n).map(|_| { let r = rnd(); if r > 0.85 { 2.5 + rnd() * 2.5 } else { 0.3 + r * 1.2 } }).collect();
    let sum: f64 = steps.iter().sum::<f64>().max(f64::EPSILON);
    let mut acc = 0.0;
    steps.iter().map(|w| { acc += w; (acc / sum * total_ms as f64) as u64 }).collect()
}

pub fn run_splash() {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::*;
    let Ok(x) = neoui::X::connect() else { return };
    let s = Settings::load();
    let scale = s.scale();
    let (sw, sh) = x.screen_size();
    let (w, h) = (sw / scale, sh / scale);
    let win = x.conn.generate_id().unwrap();
    let aux = CreateWindowAux::new().override_redirect(1).background_pixel(0x66_66_99).event_mask(EventMask::EXPOSURE);
    let _ = x.conn.create_window(x.depth, win, x.root, 0, 0, sw as u16, sh as u16, 0, WindowClass::INPUT_OUTPUT, x.visual, &aux);
    let started = x.conn.intern_atom(false, b"_NEOOS9_STARTED").ok().and_then(|c| c.reply().ok()).map(|r| r.atom).unwrap_or(0);
    let _ = x.conn.map_window(win);
    x.flush();
    // The desktop as it will look: pattern and desktop picture.
    // Each display shows its own desktop; the box sits on the main display.
    let mons: Vec<Rect> = x.monitors().iter().map(|m| Rect::new(m.x / scale, m.y / scale, m.w / scale, m.h / scale)).collect();
    let backdrop = crate::login::desktop_screens(&s, w, h, &mons);
    let pm = x.primary_monitor();
    let main = Rect::new(pm.x / scale, pm.y / scale, pm.w / scale, pm.h / scale).intersect(&Rect::new(0, 0, w, h));
    let main = if main.is_empty() { Rect::new(0, 0, w, h) } else { main };
    let icons = splash_icons();
    let logo = icons::logo(64);
    let t0 = std::time::Instant::now();
    // The icons march in over the chosen time; it stays up at least that long.
    let total = splash_secs(&s);
    let due = load_times(icons.len(), total * 1000);
    let mut done_at: Option<std::time::Instant> = None;
    let mut all_at: Option<std::time::Instant> = None;
    loop {
        let ms = t0.elapsed().as_millis() as u64;
        let shown = due.iter().take_while(|&&t| t <= ms).count();
        let up = x.conn.get_property(false, x.root, started, AtomEnum::ANY, 0, 1).ok().and_then(|c| c.reply().ok()).map(|r| r.value_len > 0).unwrap_or(false);
        if up && shown == icons.len() && done_at.is_none() {
            done_at = Some(std::time::Instant::now());
        }
        if shown == icons.len() && all_at.is_none() {
            all_at = Some(std::time::Instant::now());
        }
        // Done: shortly after startup finished, or (if that signal never
        // comes) 2 seconds after the last icon.
        if done_at.map(|t| t.elapsed().as_millis() > 400).unwrap_or(false) || all_at.map(|t| t.elapsed().as_secs() >= 2).unwrap_or(false) {
            break;
        }
        // Draw.
        let mut c = platinum::Canvas::new(w, h);
        c.image(&backdrop, 0, 0);
        let (bw, bh) = (380, 200);
        let b = Rect::new(main.x + (main.w - bw) / 2, main.y + (main.h - bh) / 2 - 30, bw, bh);
        c.fill(b.offset(2, 2), gray(3));
        c.fill(b, gray(0xD));
        c.outline(b, BLACK);
        c.bevel(b.inset(1), WHITE, gray(9));
        c.image(&logo, b.x + 28, b.y + 30);
        let big = font::sized(font::Face::SansBold, 26);
        big.draw(&mut c, b.x + 112, b.y + 66, "NeoOS 9", BLACK);
        font::system().draw(&mut c, b.x + 114, b.y + 88, "Welcome to NeoOS.", BLACK);
        let frac = if done_at.is_some() { 1.0 } else { (shown as f32 / icons.len().max(1) as f32) * if up { 1.0 } else { 0.9 } };
        font::views().draw(&mut c, b.x + 28, b.y + 140, if done_at.is_some() { "Ready" } else { "Starting Up…" }, BLACK);
        widgets::progress(&mut c, b.x + 28, b.y + 150, bw - 56, frac, &s.accent());
        // Extensions along the bottom, left to right, wrapping upwards.
        let per_row = ((main.w - 16) / 40).max(1) as usize;
        for (i, ic) in icons.iter().take(shown).enumerate() {
            let (col, row) = ((i % per_row) as i32, (i / per_row) as i32);
            c.image(ic, main.x + 8 + col * 40, main.bottom() - 42 - row * 40);
        }
        x.put_canvas(win, &c, Rect::new(0, 0, w, h), scale);
        let _ = x.conn.configure_window(win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
        x.flush();
        while let Ok(Some(_)) = x.conn.poll_for_event() {}
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    let _ = x.conn.destroy_window(win);
    let _ = x.conn.delete_property(x.root, started);
    x.flush();
}
