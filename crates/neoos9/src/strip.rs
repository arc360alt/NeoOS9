//! The Control Strip: a strip of small modules along the bottom of the
//! screen, each a pop-up menu for a setting you change often. Click the tab
//! to tuck the strip away or bring it back; drag the tab to move the strip
//! up or down, or across to the other side of the screen.

use crate::apps::{output, run_cmd};
use crate::panels;
use neoui::{Cx, MenuItem, Ui, WinId, WinKind, WindowSpec};
use platinum::menu::{self as pmenu, BAR_H};
use platinum::{gray, icons, Image, Rect, BLACK, WHITE};
use std::time::Instant;
use x11rb::protocol::xproto::*;

pub const H: i32 = 22;
const MW: i32 = 30;
const TW: i32 = 22;
const TAB: i32 = 14;
const CAP: i32 = 2;
const ANIM_MS: f32 = 140.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Module {
    Sound,
    Media,
    Monitor,
    Network,
    Battery,
    Energy,
}

pub const ALL: &[(Module, &str, &str)] = &[
    (Module::Sound, "sound", "Sound Volume"),
    (Module::Media, "media", "Media Player"),
    (Module::Monitor, "monitor", "Monitor Resolution"),
    (Module::Network, "network", "Network"),
    (Module::Battery, "battery", "Battery"),
    (Module::Energy, "energy", "Energy Settings"),
];

impl Module {
    fn id(self) -> &'static str {
        ALL.iter().find(|m| m.0 == self).map(|m| m.1).unwrap_or("")
    }
    /// Whether this computer can use the module.
    pub fn available(self) -> bool {
        match self {
            Module::Media => neoui::xdg::which("playerctl").is_some(),
            Module::Network => neoui::xdg::which("nmcli").is_some(),
            Module::Battery => battery().is_some(),
            Module::Monitor => neoui::xdg::which("xrandr").is_some(),
            _ => true,
        }
    }
    fn icon(self) -> Option<Image> {
        icons::icon(
            match self {
                Module::Sound => "ext-audio",
                Module::Media => "audio-cd",
                Module::Monitor => "ext-display",
                Module::Network => "ext-wifi",
                Module::Battery => "ext-power",
                Module::Energy => "ext-power",
            },
            16,
        )
    }
}

/// Modules switched on in settings (and usable here), in strip order.
pub fn enabled_modules(s: &platinum::Settings) -> Vec<Module> {
    let off: Vec<&str> = s.str_or("control-strip-off", "").split(',').map(str::trim).collect();
    ALL.iter().filter(|m| !off.contains(&m.1) && m.0.available()).map(|m| m.0).collect()
}

fn battery() -> Option<(i32, String)> {
    let rd = std::fs::read_dir("/sys/class/power_supply").ok()?;
    for e in rd.flatten() {
        let p = e.path();
        if std::fs::read_to_string(p.join("type")).map(|t| t.trim() == "Battery").unwrap_or(false) && std::fs::read_to_string(p.join("scope")).map(|s| s.trim() != "Device").unwrap_or(true) {
            let cap = std::fs::read_to_string(p.join("capacity")).ok()?.trim().parse().ok()?;
            let st = std::fs::read_to_string(p.join("status")).unwrap_or_default().trim().to_string();
            return Some((cap, st));
        }
    }
    None
}

struct Drag {
    rx0: i32,
    ry0: i32,
    y0: i32,
    moved: bool,
}

pub struct Strip {
    pub win: WinId,
    pub right: bool,
    /// Top of the strip, logical; None: along the bottom.
    pub y: Option<i32>,
    pub collapsed: bool,
    pub modules: Vec<Module>,
    anim: Option<(i32, i32, Instant)>,
    drag: Option<Drag>,
    pressed: Option<usize>,
    menu_due: bool,
    geom: (i32, i32, i32, i32),
    icons: Vec<Option<Image>>,
}

impl Strip {
    pub fn open(cx: &mut Cx) -> Strip {
        let s = &cx.settings;
        let right = s.str_or("control-strip-side", "left") == "right";
        let y = s.get("control-strip-y").and_then(|v| v.parse().ok());
        let collapsed = s.bool_or("control-strip-collapsed", false);
        let modules = enabled_modules(s);
        let win = cx.open_window(WindowSpec::new("Control Strip", TAB + 2, H).kind(WinKind::Panel).at(0, 0).min(1, 1).fixed());
        let icons = modules.iter().map(|m| m.icon()).collect();
        refresh_volume();
        Strip { win, right, y, collapsed, modules, anim: None, drag: None, pressed: None, menu_due: false, geom: (0, 0, 0, 0), icons }
    }

    /// Pick up changed settings (not while the user is dragging).
    pub fn reload(&mut self, s: &platinum::Settings) {
        if self.drag.is_some() {
            return;
        }
        self.right = s.str_or("control-strip-side", "left") == "right";
        self.y = s.get("control-strip-y").and_then(|v| v.parse().ok());
        let c = s.bool_or("control-strip-collapsed", false);
        if c != self.collapsed && self.anim.is_none() {
            self.collapsed = c;
        }
        let m = enabled_modules(s);
        if m != self.modules {
            self.icons = m.iter().map(|m| m.icon()).collect();
            self.modules = m;
        }
    }

    fn full_width(&self, tray: usize) -> i32 {
        CAP + self.modules.len() as i32 * MW + tray as i32 * TW + if tray > 0 { 4 } else { 0 } + TAB
    }

    fn target_width(&self, tray: usize) -> i32 {
        if self.collapsed {
            TAB + 1
        } else {
            self.full_width(tray)
        }
    }

    /// The width now, partway through an animation.
    fn width_now(&mut self, tray: usize) -> (i32, bool) {
        let target = self.target_width(tray);
        if let Some((from, to, t0)) = self.anim {
            let t = t0.elapsed().as_millis() as f32 / ANIM_MS;
            if t >= 1.0 || to != target {
                self.anim = None;
                return (target, false);
            }
            let e = 1.0 - (1.0 - t) * (1.0 - t);
            return ((from as f32 + (to - from) as f32 * e) as i32, true);
        }
        (target, false)
    }

    fn top(&self, sh: i32) -> i32 {
        let bottom = sh - H;
        self.y.unwrap_or(bottom).clamp(BAR_H, bottom.max(BAR_H))
    }

    /// Move the window to its place for width `w` (logical).
    fn place(&mut self, cx: &Cx, w: i32) {
        let s = cx.scale;
        let (sw, sh) = cx.x.screen_size();
        let (sw, sh) = (sw / s, sh / s);
        let x = if self.right { sw - w } else { 0 };
        let y = self.top(sh);
        let g = (x, y, w, H);
        if g != self.geom {
            self.geom = g;
            let _ = cx.x.conn.configure_window(self.win, &ConfigureWindowAux::new().x(x * s).y(y * s).width((w * s) as u32).height((H * s) as u32).stack_mode(StackMode::ABOVE));
            cx.x.flush();
        }
    }

    pub fn screen_changed(&mut self) {
        self.geom = (0, 0, 0, 0);
    }

    /// Slots in strip coordinates (0 = the strip's own left end at full
    /// width): modules, tray icons and the tab.
    fn slots(&self, tray: usize) -> (Vec<Rect>, Vec<Rect>, Rect) {
        let full = self.full_width(tray);
        let mut x = if self.right { TAB } else { CAP };
        let mut m = vec![];
        for _ in &self.modules {
            m.push(Rect::new(x, 0, MW, H));
            x += MW;
        }
        if tray > 0 {
            x += 2;
        }
        let mut t = vec![];
        for _ in 0..tray {
            t.push(Rect::new(x, 0, TW, H));
            x += TW;
        }
        let tab = if self.right { Rect::new(0, 0, TAB, H) } else { Rect::new(full - TAB, 0, TAB, H) };
        (m, t, tab)
    }

    /// Draw and handle input. Returns physical positions for tray icons
    /// (in this window) and a menu id the user chose.
    pub fn ui(&mut self, ui: &mut Ui, tray: usize) -> (Vec<(i32, i32)>, Option<String>) {
        let mut chosen = None;
        // A module's menu, after its pressed look reached the screen.
        if self.menu_due {
            self.menu_due = false;
            if let Some(k) = self.pressed {
                chosen = self.run_menu(ui, k, tray);
            }
            self.pressed = None;
        }
        let (w, animating) = self.width_now(tray);
        self.place(ui.cx, w);
        if animating {
            ui.frame_in(16);
        }
        let full = self.full_width(tray);
        // Draw against the window's actual width (it lags while resizing).
        let ox = if self.right { 0 } else { ui.w - full };
        let (mods, trays, tab) = self.slots(tray);
        let c = &mut *ui.c;
        c.fill(Rect::new(0, 0, ui.w, H), gray(0xD));
        // The body: outlined except along the screen edge.
        let body = if self.right { Rect::new(ox + TAB - 1, 0, full - TAB + 1, H) } else { Rect::new(ox, 0, full - TAB + 1, H) };
        c.hline(body.x, body.right() - 1, 0, BLACK);
        c.hline(body.x, body.right() - 1, H - 1, BLACK);
        c.hline(body.x, body.right() - 1, 1, WHITE);
        c.hline(body.x, body.right() - 1, H - 2, gray(0xA));
        for (k, r) in mods.iter().enumerate() {
            let r = r.offset(ox, 0);
            if self.pressed == Some(k) {
                c.fill(Rect::new(r.x, 1, r.w, H - 2), gray(0x9));
                c.hline(r.x, r.right() - 1, 1, gray(6));
            }
            let m = self.modules[k];
            match m {
                Module::Battery => draw_battery(c, r.x + 3, 6),
                Module::Sound => draw_speaker(c, r.x + 3, 3),
                _ => {
                    if let Some(i) = &self.icons[k] {
                        c.image(i, r.x + 3, 3);
                    }
                }
            }
            // The pop-up arrow.
            let (ax, ay) = (r.x + 22, 8);
            for i in 0..3 {
                c.vline(ax + i, ay + i, ay + 6 - i, BLACK);
            }
            c.vline(r.right() - 1, 2, H - 3, gray(9));
            c.vline(r.right(), 2, H - 3, WHITE);
        }
        if let Some(first) = trays.first() {
            let x = first.x + ox - 2;
            c.vline(x, 2, H - 3, gray(9));
            c.vline(x + 1, 2, H - 3, WHITE);
        }
        // The tab.
        let t = tab.offset(ox, 0);
        c.fill(t, gray(0xC));
        c.outline(t, BLACK);
        // Rounded outer corners.
        let (cx0, cx1) = if self.right { (t.x, t.x + 1) } else { (t.right() - 1, t.right() - 2) };
        for &(x, y) in &[(cx0, t.y), (cx0, t.bottom() - 1)] {
            c.put(x, y, gray(0xD));
        }
        c.put(cx1, t.y + 1, BLACK);
        c.put(cx1, t.bottom() - 2, BLACK);
        c.put(cx0, t.y + 1, gray(0xD));
        c.put(cx0, t.bottom() - 2, gray(0xD));
        c.vline(if self.right { t.x + 1 } else { t.x + 1 }, t.y + 2, t.bottom() - 3, WHITE);
        for k in 0..3 {
            let x = t.x + 4 + k * 2;
            c.vline(x, 6, H - 7, gray(6));
            c.vline(x + 1, 6, H - 7, WHITE);
        }

        // Input.
        let (mx, my) = ui.mouse();
        let s = ui.cx.scale;
        if ui.pressed() && t.contains(mx, my) {
            let (rx, ry) = ui.root_mouse();
            self.drag = Some(Drag { rx0: rx, ry0: ry, y0: self.geom.1, moved: false });
        } else if ui.pressed() {
            if let Some(k) = mods.iter().position(|r| r.offset(ox, 0).contains(mx, my)) {
                self.pressed = Some(k);
                self.menu_due = true;
                platinum::sound::ui(platinum::sound::Ui::MenuOpen);
                ui.frame_in(1);
            }
        }
        if ui.right_pressed_in(Rect::new(0, 0, ui.w, H)) {
            let items = vec![
                MenuItem::new("cs.collapse", if self.collapsed { "Show Control Strip" } else { "Tuck Away Control Strip" }),
                MenuItem::new("cs.side", if self.right { "Move to Left Side" } else { "Move to Right Side" }),
                MenuItem::sep(),
                MenuItem::new("cs.hide", "Hide Control Strip"),
                MenuItem::new("mb.builtin:panel:controlstrip", "Control Strip Settings…"),
            ];
            let (rx, ry) = ui.root_mouse();
            chosen = ui.popup_menu_at(&items, rx, ry);
        }
        if let Some(d) = &mut self.drag {
            let (rx, ry) = ui.root_mouse();
            if ui.mouse_down() {
                if (rx - d.rx0).abs() > 3 || (ry - d.ry0).abs() > 3 {
                    d.moved = true;
                }
                if d.moved {
                    let (sw, _) = ui.cx.x.screen_size();
                    self.y = Some(d.y0 + (ry - d.ry0) / s);
                    self.right = rx > sw / 2;
                    ui.changed();
                }
            } else {
                let moved = d.moved;
                self.drag = None;
                if moved {
                    let (_, sh) = ui.cx.x.screen_size();
                    let top = self.top(sh / s);
                    let right = self.right;
                    let bottom = top >= sh / s - H;
                    crate::apps::change_settings(ui.cx, |st| {
                        st.set("control-strip-side", if right { "right" } else { "left" });
                        if bottom {
                            st.set("control-strip-y", "");
                        } else {
                            st.set("control-strip-y", top);
                        }
                    });
                } else {
                    chosen = Some("cs.collapse".into());
                }
            }
        }
        let pos = trays.iter().map(|r| ((r.x + ox + (TW - 16) / 2) * s, 3 * s)).collect();
        (pos, chosen)
    }

    /// Toggle tucked away, with the slide.
    pub fn toggle(&mut self, cx: &mut Cx, tray: usize) {
        let from = self.geom.2.max(TAB + 1);
        self.collapsed = !self.collapsed;
        self.anim = Some((from, self.target_width(tray), Instant::now()));
        platinum::sound::ui(if self.collapsed { platinum::sound::Ui::WindowCollapse } else { platinum::sound::Ui::WindowExpand });
        let c = self.collapsed;
        crate::apps::change_settings(cx, |s| s.set_bool("control-strip-collapsed", c));
        cx.redraw(self.win);
    }

    fn run_menu(&mut self, ui: &mut Ui, k: usize, tray: usize) -> Option<String> {
        let m = *self.modules.get(k)?;
        let items = module_menu(m);
        let full = self.full_width(tray);
        let ox = if self.right { 0 } else { ui.w - full };
        let (mods, _, _) = self.slots(tray);
        let r = mods[k].offset(ox, 0);
        let s = ui.cx.scale;
        let (_, mh) = pmenu::menu_size(&items);
        let (rx, top) = ui.to_root(r.x, 0);
        let ry = if top - mh * s >= BAR_H * s { top - mh * s + s } else { top + H * s - s };
        ui.popup_menu_at(&items, rx, ry)
    }
}

/// The Sound Volume module's speaker, with waves for the volume.
fn draw_speaker(c: &mut platinum::Canvas, x: i32, y: i32) {
    let (pct, mute) = *VOLUME.lock().unwrap();
    c.fill(Rect::new(x + 1, y + 5, 3, 6), BLACK);
    for i in 0..5 {
        c.vline(x + 4 + i, y + 5 - i, y + 10 + i, BLACK);
    }
    if mute {
        c.line(x + 11, y + 5, x + 15, y + 9, 0xFFCC_2222);
        c.line(x + 15, y + 5, x + 11, y + 9, 0xFFCC_2222);
        c.line(x + 11, y + 6, x + 14, y + 9, 0xFFCC_2222);
        c.line(x + 14, y + 6, x + 11, y + 9, 0xFFCC_2222);
        return;
    }
    let waves = if pct <= 0 { 0 } else if pct < 34 { 1 } else if pct < 67 { 2 } else { 3 };
    for k in 0..waves {
        let wx = x + 11 + k * 2;
        let h = 2 + k * 2;
        c.vline(wx, y + 7 - h, y + 8 + h, BLACK);
        c.put(wx - 1, y + 7 - h - 1 + 1, BLACK);
        c.put(wx - 1, y + 8 + h, BLACK);
    }
}

/// The last volume read (percent, muted), for the speaker.
static VOLUME: std::sync::Mutex<(i32, bool)> = std::sync::Mutex::new((50, false));

/// Read the volume again (when the strip opens and after changes).
pub fn refresh_volume() {
    if let Some(v) = panels::get_volume() {
        *VOLUME.lock().unwrap() = v;
    }
}

fn draw_battery(c: &mut platinum::Canvas, x: i32, y: i32) {
    let (cap, st) = battery().unwrap_or((0, String::new()));
    let r = Rect::new(x, y, 15, 9);
    c.fill(r, WHITE);
    c.outline(r, BLACK);
    c.fill(Rect::new(x + 15, y + 2, 2, 5), BLACK);
    let fill = (11 * cap / 100).clamp(0, 11);
    let col = if cap <= 15 { 0xFFCC_2222 } else { 0xFF22_8833 };
    c.fill(Rect::new(x + 2, y + 2, fill, 5), col);
    if st == "Charging" {
        c.line(x + 8, y + 1, x + 6, y + 4, BLACK);
        c.line(x + 6, y + 4, x + 9, y + 4, BLACK);
        c.line(x + 9, y + 4, x + 7, y + 7, BLACK);
    }
}

fn header(label: &str) -> MenuItem {
    MenuItem::new("", label).enabled(false)
}

/// A module's menu, made when it opens so it shows the current state.
fn module_menu(m: Module) -> Vec<MenuItem> {
    match m {
        Module::Sound => {
            let (pct, mute) = panels::get_volume().unwrap_or((50, false));
            *VOLUME.lock().unwrap() = (pct, mute);
            let mut v = vec![MenuItem::new("cs.mute", "Mute").checked(mute), MenuItem::sep()];
            let near = (pct + 5) / 10 * 10;
            for l in (0..=100).step_by(10) {
                v.push(MenuItem::new(&format!("cs.vol:{l}"), &format!("Volume {l}%")).checked(!mute && l == near));
            }
            v.push(MenuItem::sep());
            v.push(MenuItem::new("mb.builtin:panel:sound", "Sound…"));
            v
        }
        Module::Media => {
            let status = output("playerctl", &["status"]).trim().to_string();
            if !matches!(status.as_str(), "Playing" | "Paused" | "Stopped") {
                return vec![header("No Music Playing")];
            }
            let title = output("playerctl", &["metadata", "--format", "{{title}}"]).trim().to_string();
            let artist = output("playerctl", &["metadata", "--format", "{{artist}}"]).trim().to_string();
            let what = match (title.is_empty(), artist.is_empty()) {
                (false, false) => format!("{title} — {artist}"),
                (false, true) => title,
                _ => status.clone(),
            };
            vec![
                header(&platinum::font::system().truncate(&what, 260)),
                MenuItem::sep(),
                MenuItem::new("cs.media:play-pause", if status == "Playing" { "Pause" } else { "Play" }),
                MenuItem::new("cs.media:previous", "Previous Track"),
                MenuItem::new("cs.media:next", "Next Track"),
                MenuItem::new("cs.media:stop", "Stop").enabled(status != "Stopped"),
            ]
        }
        Module::Monitor => {
            let outs = panels::parse_xrandr();
            let Some(o) = outs.iter().find(|o| o.primary).or(outs.first()) else { return vec![header("No Display Found"), MenuItem::new("mb.builtin:panel:monitors", "Monitors…")] };
            let mut v = vec![header(&o.name), MenuItem::sep()];
            let mut seen = vec![];
            for (mode, _) in &o.modes {
                if seen.contains(mode) || seen.len() >= 14 {
                    continue;
                }
                seen.push(mode.clone());
                let label = mode.replace('x', " × ");
                v.push(MenuItem::new(&format!("cs.res:{}:{mode}", o.name), &label).checked(o.current.as_deref() == Some(mode)));
            }
            v.push(MenuItem::sep());
            v.push(MenuItem::new("mb.builtin:panel:monitors", "Monitors…"));
            v
        }
        Module::Network => {
            let mut v = vec![];
            for l in output("nmcli", &["-t", "-f", "TYPE,STATE,CONNECTION", "device"]).lines() {
                let f: Vec<&str> = l.splitn(3, ':').collect();
                if f.len() < 3 {
                    continue;
                }
                let kind = match f[0] {
                    "wifi" => "Wi-Fi",
                    "ethernet" => "Ethernet",
                    _ => continue,
                };
                let what = if f[1] == "connected" { f[2].replace("\\:", ":") } else { "Not Connected".into() };
                v.push(header(&format!("{kind}: {what}")));
            }
            if v.is_empty() {
                v.push(header("No Network Connection"));
            }
            let radio = output("nmcli", &["radio", "wifi"]);
            if !radio.trim().is_empty() {
                let on = radio.trim() == "enabled";
                v.push(MenuItem::sep());
                v.push(MenuItem::new(if on { "cs.wifi:off" } else { "cs.wifi:on" }, if on { "Turn Wi-Fi Off" } else { "Turn Wi-Fi On" }));
            }
            v.push(MenuItem::sep());
            v.push(MenuItem::new("mb.builtin:panel:network", "Network…"));
            v
        }
        Module::Battery => {
            let (cap, st) = battery().unwrap_or((0, "Unknown".into()));
            let st = if st.is_empty() { String::new() } else { format!(" ({})", st.replace("Not charging", "Not Charging")) };
            vec![header(&format!("Battery: {cap}%{st}")), MenuItem::sep(), MenuItem::new("mb.builtin:panel:energy", "Energy Saver…")]
        }
        Module::Energy => vec![
            MenuItem::new("power.sleep", "Sleep Now"),
            MenuItem::new("power.restart", "Restart…"),
            MenuItem::new("power.shutdown", "Shut Down…"),
            MenuItem::sep(),
            MenuItem::new("mb.builtin:panel:energy", "Energy Saver…"),
        ],
    }
}

/// Carry out a strip command. False when it is not a strip command.
pub fn command(cx: &mut Cx, id: &str) -> bool {
    if let Some(l) = id.strip_prefix("cs.vol:").and_then(|l| l.parse::<i32>().ok()) {
        panels::set_volume(l, false);
        refresh_volume();
        cx.beep();
    } else if id == "cs.mute" {
        let (pct, mute) = panels::get_volume().unwrap_or((50, false));
        panels::set_volume(pct, !mute);
        refresh_volume();
    } else if let Some(a) = id.strip_prefix("cs.media:") {
        let _ = run_cmd("playerctl", &[a]);
    } else if let Some(rest) = id.strip_prefix("cs.res:") {
        if let Some((out, mode)) = rest.split_once(':') {
            match run_cmd("xrandr", &["--output", out, "--mode", mode]) {
                Ok(()) => {
                    let (o, m) = (out.to_string(), mode.to_string());
                    crate::apps::change_settings(cx, |s| {
                        s.set("monitor-output", &o);
                        s.set("monitor-mode", &m);
                    });
                }
                Err(e) => cx.alert(None, "err", "stop", "The display could not be changed.", &e, &["OK"]),
            }
        }
    } else if let Some(a) = id.strip_prefix("cs.wifi:") {
        let _ = run_cmd("nmcli", &["radio", "wifi", a]);
    } else if id == "cs.hide" {
        crate::apps::change_settings(cx, |s| s.set_bool("control-strip", false));
    } else {
        return false;
    }
    let _ = Module::Sound.id();
    true
}
