//! The Control Strip: a strip of small modules along the bottom of the
//! screen, each a pop-up menu for a setting you change often. Click the tab
//! to tuck the strip away or bring it back; drag the tab to move the strip
//! up or down, or across to the other side of the screen.

use crate::apps::{output, run_cmd};
use crate::panels;
use neoui::{Cx, MenuItem, Ui, WinId, WinKind, WindowSpec};
use platinum::menu as pmenu;
use platinum::{gray, icons, Image, Rect, BLACK, WHITE};
use std::time::{Duration, Instant};
use x11rb::protocol::xproto::*;

/// The collapse box at the strip's screen-edge end, and the scroll arrows.
const CB: i32 = 12;
const AR: i32 = 11;
/// The pointed tab narrows over this many pixels.
const TAB_SLOPE: i32 = 8;

/// Where everything sits, in strip coordinates (0 = the strip's own left
/// end at full width).
struct Slots {
    mods: Vec<Rect>,
    trays: Vec<Rect>,
    tray_box: Option<Rect>,
    collapse: Rect,
    left_arrow: Rect,
    right_arrow: Rect,
    tab: Rect,
    /// The open windows section: its dividing line and a button per window.
    sep: Option<Rect>,
    wins: Vec<Rect>,
}

/// An open window, shown in the strip when "control-strip-apps" is on.
#[derive(Clone)]
pub struct StripWin {
    pub win: u32,
    pub icon: Option<Image>,
    pub title: String,
    pub minimized: bool,
    pub active: bool,
}

/// The most windows the strip shows.
pub const MAX_WINS: usize = 16;
/// The dividing line's width.
const SEP_W: i32 = 8;

/// The strip's measurements for its size setting (small, medium, large).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Dims {
    pub h: i32,
    mw: i32,
    tw: i32,
    tab: i32,
    pub icon: i32,
}

pub const SIZES: &[(&str, &str)] = &[("small", "Small"), ("medium", "Medium"), ("large", "Large")];

pub fn dims(size: &str) -> Dims {
    let icon = match size {
        "medium" => 24,
        "large" => 32,
        _ => 16,
    };
    Dims { h: icon + 8, mw: icon + 14, tw: icon + 6, tab: 15 + (icon - 16) / 2, icon }
}
const ANIM_MS: f32 = 140.0;
/// How long an auto-hiding strip stays after the pointer leaves it.
const LINGER: Duration = Duration::from_millis(800);

/// Where the strip sits among windows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layer {
    Above,
    Below,
    /// In front, but slides out of the way while a window covers it; the
    /// pointer at the screen edge brings it back.
    AutoHide,
}

pub const LAYERS: &[(&str, &str)] = &[("above", "In Front of Windows"), ("below", "Behind Windows"), ("autohide", "Hide When a Window Covers It")];

pub fn layer(s: &platinum::Settings) -> Layer {
    match s.str_or("control-strip-layer", "above") {
        "below" => Layer::Below,
        "autohide" => Layer::AutoHide,
        _ => Layer::Above,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Module {
    Sound,
    Media,
    Monitor,
    Network,
    Bluetooth,
    Battery,
    Energy,
    Session,
    DoNotDisturb,
    Record,
    AirPods,
    Desktops,
}

pub const ALL: &[(Module, &str, &str)] = &[
    (Module::Sound, "sound", "Sound Volume"),
    (Module::Media, "media", "Media Player"),
    (Module::Monitor, "monitor", "Monitor Resolution"),
    (Module::Network, "network", "Network"),
    (Module::Bluetooth, "bluetooth", "Bluetooth"),
    (Module::Battery, "battery", "Battery"),
    (Module::Energy, "energy", "Energy Settings"),
    (Module::Session, "session", "Log Out"),
    (Module::DoNotDisturb, "dnd", "Do Not Disturb"),
    (Module::Record, "record", "Screen Recording"),
    (Module::AirPods, "airpods", "AirPods"),
    (Module::Desktops, "desktops", "Virtual Desktops"),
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
            Module::Bluetooth | Module::AirPods => crate::bluetooth::available(),
            Module::Record => neoui::xdg::which("ffmpeg").is_some(),
            _ => true,
        }
    }
    fn icon(self, size: i32) -> Option<Image> {
        let img = icons::icon(
            match self {
                Module::Sound => "ext-audio",
                Module::Media => "audio-cd",
                Module::Monitor => "ext-display",
                Module::Network => "ext-wifi",
                Module::Bluetooth => "ext-bluetooth",
                Module::Battery => "ext-power",
                Module::Energy => "ext-power",
                Module::Session => "cp-users",
                Module::Record => "ext-camera",
                Module::DoNotDisturb => "sf-system-logs",
                Module::AirPods => "ext-audio",
                Module::Desktops => "ext-display",
            },
            if size > 16 { 32 } else { 16 },
        )?;
        Some(if img.w == size { img } else { img.resized(size, size) })
    }
}

/// Modules switched on in settings (and usable here), in strip order.
pub fn enabled_modules(s: &platinum::Settings) -> Vec<Module> {
    let off: Vec<&str> = s.str_or("control-strip-off", "").split(',').map(str::trim).collect();
    // AirPods only while some are connected.
    // Virtual Desktops only while they're switched on.
    let desks = s.bool_or("virtual-desktops", false);
    ALL.iter()
        .filter(|m| !off.contains(&m.1) && m.0.available() && (m.0 != Module::AirPods || crate::airpods::current().is_some()) && (m.0 != Module::Desktops || desks))
        .map(|m| m.0)
        .collect()
}

/// Whether the AirPods module is switched on (it shows while AirPods are
/// connected); otherwise they show in the menu bar.
pub fn airpods_in_strip(s: &platinum::Settings) -> bool {
    s.bool_or("control-strip", true) && !s.str_or("control-strip-off", "").split(',').any(|o| o.trim() == "airpods")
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
    pub d: Dims,
    pub layer: Layer,
    /// What the window manager was told (behind windows or not).
    below_sent: Option<bool>,
    /// Bottom of the menu bar, logical.
    bar_h: i32,
    /// Auto-hide: hidden (or going), the slide, the last time the pointer
    /// was on the strip or at the edge.
    hidden: bool,
    hide_anim: Option<(f32, f32, Instant)>,
    hide_at: f32,
    hover_at: Option<Instant>,
    cb_down: bool,
    /// Open windows (set by the menu bar before drawing).
    pub windows: Vec<StripWin>,
}

#[allow(non_snake_case)]
impl Strip {
    pub fn open(cx: &mut Cx) -> Strip {
        let s = &cx.settings;
        let right = s.str_or("control-strip-side", "left") == "right";
        let y = s.get("control-strip-y").and_then(|v| v.parse().ok());
        let collapsed = s.bool_or("control-strip-collapsed", false);
        let modules = enabled_modules(s);
        let d = dims(s.str_or("control-strip-size", "small"));
        let (lay, bar_h) = (layer(s), pmenu::bar_dims_for(s).h);
        let win = cx.open_window(WindowSpec::new("Control Strip", d.tab + 2, d.h).kind(WinKind::Panel).at(0, 0).min(1, 1).fixed());
        let icons = modules.iter().map(|m| m.icon(d.icon)).collect();
        refresh_volume();
        let mut st = Strip {
            win,
            right,
            y,
            collapsed,
            modules,
            anim: None,
            drag: None,
            pressed: None,
            menu_due: false,
            geom: (0, 0, 0, 0),
            icons,
            d,
            layer: lay,
            below_sent: None,
            bar_h,
            hidden: false,
            hide_anim: None,
            hide_at: 0.0,
            hover_at: None,
            cb_down: false,
            windows: vec![],
        };
        st.send_layer(cx);
        st
    }

    /// Tell the window manager whether the strip sits behind windows.
    fn send_layer(&mut self, cx: &Cx) {
        let below = self.layer == Layer::Below;
        if self.below_sent == Some(below) {
            return;
        }
        self.below_sent = Some(below);
        let a = cx.x.atoms;
        cx.x.wm_request(self.win, a._NET_WM_STATE, [below as u32, a._NET_WM_STATE_BELOW, 0, 1, 0]);
    }

    /// Along the bottom of the screen (rather than moved up a side).
    fn at_bottom(&self, sh: i32) -> bool {
        self.top(sh) >= sh - self.d.h
    }

    /// How far hidden now (0 shown, 1 hidden), partway through the slide.
    fn hide_now(&mut self) -> (f32, bool) {
        if let Some((from, to, t0)) = self.hide_anim {
            let t = t0.elapsed().as_millis() as f32 / (ANIM_MS * 1.5);
            if t >= 1.0 {
                self.hide_anim = None;
                self.hide_at = to;
            } else {
                let e = 1.0 - (1.0 - t) * (1.0 - t);
                self.hide_at = from + (to - from) * e;
                return (self.hide_at, true);
            }
        }
        (self.hide_at, false)
    }

    /// Auto-hide: slide away while a window covers the strip, come back
    /// when the pointer touches the screen edge beside it.
    pub fn autohide_tick(&mut self, cx: &mut Cx, tray: usize) {
        let s = cx.scale;
        // Everything relative to the main display.
        let m = cx.x.primary_monitor();
        let (sw, sh) = (m.w, m.h);
        let w = self.target_width(tray);
        let top = self.top(sh / s);
        let x = if self.right { sw / s - w } else { 0 };
        let shown = Rect::new(x * s, top * s, w * s, self.d.h * s);
        let Some(p) = cx.x.conn.query_pointer(cx.x.root).ok().and_then(|c| c.reply().ok()) else { return };
        let (px, py) = (p.root_x as i32 - m.x, p.root_y as i32 - m.y);
        let shown_abs = shown.offset(m.x, m.y);
        let edge = 2 * s;
        let at_edge = if self.at_bottom(sh / s) {
            py >= sh - edge && px >= shown.x - 40 * s && px < shown.right() + 40 * s
        } else if self.right {
            px >= sw - edge && py >= shown.y && py < shown.bottom()
        } else {
            px < edge && py >= shown.y && py < shown.bottom()
        };
        let on_strip = !self.hidden && shown.contains(px, py);
        if at_edge || on_strip || self.drag.is_some() || self.menu_due {
            self.hover_at = Some(Instant::now());
        }
        let lingering = self.hover_at.map(|t| t.elapsed() < LINGER).unwrap_or(false);
        let hide = !lingering && covered(cx, shown_abs, self.win);
        self.slide(cx, hide);
    }

    fn slide(&mut self, cx: &mut Cx, hide: bool) {
        if hide == self.hidden {
            return;
        }
        self.hidden = hide;
        let (now, _) = self.hide_now();
        self.hide_anim = Some((now, if hide { 1.0 } else { 0.0 }, Instant::now()));
        cx.redraw(self.win);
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
        self.bar_h = pmenu::bar_dims_for(s).h;
        self.layer = layer(s);
        if self.layer != Layer::AutoHide {
            self.hidden = false;
            self.hide_anim = None;
            self.hide_at = 0.0;
        }
        self.geom = (0, 0, 0, 0);
        let m = enabled_modules(s);
        let d = dims(s.str_or("control-strip-size", "small"));
        if m != self.modules || d != self.d {
            self.icons = m.iter().map(|m| m.icon(d.icon)).collect();
            self.modules = m;
            self.d = d;
        }
    }

    fn full_width(&self, tray: usize) -> i32 {
        let Dims { mw: MW, tw: TW, tab: TAB, .. } = self.d;
        1 + CB + 1 + AR + 1 + self.modules.len() as i32 * (MW + 1) + if tray > 0 { tray as i32 * TW + 4 + 1 } else { 0 } + self.wins_width() + AR + TAB
    }

    /// A window button's width.
    fn win_w(&self) -> i32 {
        self.d.icon + 8
    }

    /// The open windows section's width (with its dividing line).
    fn wins_width(&self) -> i32 {
        if self.windows.is_empty() {
            0
        } else {
            SEP_W + 1 + self.windows.len() as i32 * (self.win_w() + 1)
        }
    }

    fn target_width(&self, tray: usize) -> i32 {
        if self.collapsed {
            self.d.tab + 1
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
        let bottom = sh - self.d.h;
        self.y.unwrap_or(bottom).clamp(self.bar_h, bottom.max(self.bar_h))
    }

    /// Move the window to its place for width `w` (logical).
    fn place(&mut self, cx: &Cx, w: i32) {
        self.send_layer(cx);
        let s = cx.scale;
        let m = cx.x.primary_monitor();
        let (sw, sh) = (m.w / s, m.h / s);
        let mut x = if self.right { sw - w } else { 0 } + m.x / s;
        let mut y = self.top(sh) + m.y / s;
        let H = self.d.h;
        // Auto-hidden: slid off the screen but for a sliver.
        let (f, _) = self.hide_now();
        if f > 0.0 {
            if self.at_bottom(sh) {
                y += ((H - 2) as f32 * f) as i32;
            } else if self.right {
                x += ((w - 2) as f32 * f) as i32;
            } else {
                x -= ((w - 2) as f32 * f) as i32;
            }
        }
        let g = (x, y, w, H);
        if g != self.geom {
            self.geom = g;
            let mut aux = ConfigureWindowAux::new().x(x * s).y(y * s).width((w * s) as u32).height((H * s) as u32);
            if self.layer != Layer::Below {
                aux = aux.stack_mode(StackMode::ABOVE);
            }
            let _ = cx.x.conn.configure_window(self.win, &aux);
            self.reshape(cx, w);
            cx.x.flush();
        }
    }

    pub fn screen_changed(&mut self) {
        self.geom = (0, 0, 0, 0);
    }

    fn slots(&self, tray: usize) -> Slots {
        let full = self.full_width(tray);
        let Dims { h: H, mw: MW, tw: TW, tab: TAB, .. } = self.d;
        let bh = H - 2;
        let mut x = if self.right { TAB } else { 1 };
        let mut collapse = Rect::new(x, 1, CB, bh);
        if !self.right {
            x += CB + 1;
        }
        let left_arrow = Rect::new(x, 1, AR, bh);
        x += AR + 1;
        let mut mods = vec![];
        for _ in &self.modules {
            mods.push(Rect::new(x, 1, MW, bh));
            x += MW + 1;
        }
        let mut trays = vec![];
        let mut tray_box = None;
        if tray > 0 {
            let r = Rect::new(x, 1, tray as i32 * TW + 4, bh);
            for i in 0..tray as i32 {
                trays.push(Rect::new(x + 2 + i * TW, 0, TW, H));
            }
            tray_box = Some(r);
            x += r.w + 1;
        }
        let mut sep = None;
        let mut wins = vec![];
        if !self.windows.is_empty() {
            sep = Some(Rect::new(x, 1, SEP_W, bh));
            x += SEP_W + 1;
            for _ in &self.windows {
                wins.push(Rect::new(x, 1, self.win_w(), bh));
                x += self.win_w() + 1;
            }
        }
        let right_arrow = Rect::new(x, 1, AR, bh);
        x += AR + 1;
        if self.right {
            collapse = Rect::new(x, 1, CB, bh);
        }
        let tab = if self.right { Rect::new(0, 0, TAB, H) } else { Rect::new(full - TAB, 0, TAB, H) };
        Slots { mods, trays, tray_box, collapse, left_arrow, right_arrow, tab, sep, wins }
    }

    /// How far the pointed tab reaches across on row `y`, from its flat side.
    fn tab_reach(&self, y: i32) -> i32 {
        let Dims { h: H, tab: TAB, .. } = self.d;
        let e = y.min(H - 1 - y);
        (TAB - TAB_SLOPE + e).min(TAB)
    }

    /// Cut the window to the strip's outline, so the desktop shows around
    /// the tab's point.
    fn reshape(&self, cx: &Cx, w: i32) {
        use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
        let s = cx.scale;
        let Dims { h: H, tab: TAB, .. } = self.d;
        // Physical edges come from rounding each logical edge, so
        // neighbouring rows and columns always meet (at fractional
        // scales, rounding positions and sizes separately left gaps).
        let px = |v: i32| v * s;
        let rect = |x0: i32, y0: i32, x1: i32, y1: i32| Rectangle { x: px(x0) as i16, y: px(y0) as i16, width: (px(x1) - px(x0)).max(0) as u16, height: (px(y1) - px(y0)).max(0) as u16 };
        let mut rects = vec![];
        if w > TAB {
            rects.push(if self.right { rect(TAB, 0, w, H) } else { rect(0, 0, w - TAB, H) });
        }
        for y in 0..H {
            let reach = self.tab_reach(y);
            let x = if self.right { TAB - reach } else { w - TAB };
            rects.push(rect(x, y, x + reach, y + 1));
        }
        let _ = cx.x.conn.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::UNSORTED, self.win, 0, 0, &rects);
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
        let Dims { h: H, tw: TW, tab: TAB, icon: IC, .. } = self.d;
        let (w, animating) = self.width_now(tray);
        self.place(ui.cx, w);
        let (_, sliding) = self.hide_now();
        if animating || sliding {
            ui.frame_in(16);
        }
        if self.modules.contains(&Module::Record) && crate::screenshot::recording() {
            ui.frame_in(1000);
        }
        let full = self.full_width(tray);
        // Draw against the window's actual width (it lags while resizing).
        let ox = if self.right { 0 } else { ui.w - full };
        let sl = self.slots(tray);
        let (mods, trays) = (&sl.mods, &sl.trays);
        let tab = sl.tab;
        let c = &mut *ui.c;
        // The body is black; every control is a raised button on it.
        c.fill(Rect::new(0, 0, ui.w, H), BLACK);
        for (k, r) in mods.iter().enumerate() {
            let r = r.offset(ox, 0);
            bevel(c, r, self.pressed == Some(k));
            let iy = (H - IC) / 2;
            let m = self.modules[k];
            match m {
                Module::Battery | Module::Sound | Module::DoNotDisturb | Module::AirPods | Module::Record | Module::Desktops => {
                    // Drawn at 16 pixels, then scaled to the strip's size.
                    let mut small = platinum::Canvas::new(16, 16);
                    small.fill(Rect::new(0, 0, 16, 16), gray(0xC));
                    match m {
                        Module::Sound => draw_speaker(&mut small, 0, 0),
                        Module::DoNotDisturb => draw_moon(&mut small, 0, 0, ui.cx.settings.bool_or("do-not-disturb", false)),
                        Module::AirPods => crate::airpods::draw_icon(&mut small, 0, 0),
                        Module::Record => draw_record(&mut small, 0, 0, crate::screenshot::recording()),
                        Module::Desktops => draw_desktops(&mut small, 0, 0, current_desktop(&ui.cx.x) + 1),
                        _ => draw_battery(&mut small, 0, 3),
                    }
                    let img = small.snapshot(Rect::new(0, 0, 16, 16));
                    let img = if IC == 16 { img } else { img.resized(IC, IC) };
                    c.image(&img, r.x + 4, iy);
                }
                _ => {
                    if let Some(i) = &self.icons[k] {
                        c.image(i, r.x + 4, iy);
                    }
                }
            }
            // The pop-up arrow.
            let (ax, ay) = (r.x + IC + 7, H / 2 - 3);
            for i in 0..3 {
                c.vline(ax + i, ay + i, ay + 6 - i, BLACK);
            }
        }
        if let Some(b) = sl.tray_box {
            bevel(c, b.offset(ox, 0), false);
        }
        // The open windows, after a dividing line like the menu bar's
        // (an etched groove and a column of dots).
        if let Some(r) = sl.sep {
            let r = r.offset(ox, 0);
            bevel(c, r, false);
            let gx = r.x + 2;
            c.vline(gx, r.y + 3, r.bottom() - 4, gray(8));
            c.vline(gx + 1, r.y + 3, r.bottom() - 4, WHITE);
            let mut y = r.y + 4;
            while y + 1 < r.bottom() - 4 {
                c.put(gx + 3, y, gray(6));
                c.put(gx + 4, y + 1, WHITE);
                y += 3;
            }
        }
        for (k, r) in sl.wins.iter().enumerate() {
            let r = r.offset(ox, 0);
            let w = &self.windows[k];
            bevel(c, r, w.active && !w.minimized);
            let icon = w.icon.clone().or_else(|| icons::icon("application", 16)).map(|i| if i.w == IC { i } else { i.resized(IC, IC) });
            if let Some(i) = icon {
                // Minimised windows show a ghost of their icon.
                let i = if w.minimized { i.ghosted() } else { i };
                let d = if w.active && !w.minimized { 1 } else { 0 };
                c.image(&i, r.x + 4 + d, (H - IC) / 2 + d);
            }
        }
        let cb = sl.collapse.offset(ox, 0);
        bevel(c, cb, self.cb_down);
        let (bx, by) = (cb.x + (cb.w - 8) / 2, cb.y + (cb.h - 8) / 2);
        c.fill(Rect::new(bx, by, 8, 8), gray(8));
        c.hline(bx, bx + 7, by, gray(4));
        c.vline(bx, by, by + 7, gray(4));
        c.hline(bx + 1, bx + 7, by + 7, WHITE);
        c.vline(bx + 7, by + 1, by + 7, WHITE);
        for (r, left) in [(sl.left_arrow, true), (sl.right_arrow, false)] {
            let r = r.offset(ox, 0);
            bevel(c, r, false);
            scroll_arrow(c, r, left);
        }
        // The pointed tab, its flat side against the strip.
        let t = tab.offset(ox, 0);
        let right = self.right;
        let px = |dx: i32| if right { t.right() - 1 - dx } else { t.x + dx };
        for y in 0..H {
            let reach = self.tab_reach(y);
            for dx in 0..reach {
                let edge = y == 0 || y == H - 1 || dx == 0 || dx == reach - 1;
                let col = if edge {
                    BLACK
                } else if y == 1 || dx == 1 {
                    WHITE
                } else if y == H - 2 || dx == reach - 2 {
                    gray(8)
                } else {
                    gray(0xC)
                };
                c.put(px(dx), y, col);
            }
        }
        // A grip of dots, and the little pill.
        let mut y = 5;
        let mut j = 0;
        while y < H - 5 {
            let dx = 3 + (j % 2) * 2;
            c.put(px(dx), y, gray(6));
            c.put(px(dx + 1), y + 1, WHITE);
            y += 2;
            j += 1;
        }
        let pill = TAB - TAB_SLOPE + 1;
        for y in H / 2 - 5..H / 2 + 5 {
            let end = y == H / 2 - 5 || y == H / 2 + 4;
            for dx in pill..pill + 4 {
                let side = dx == pill || dx == pill + 3;
                if end && side {
                    continue;
                }
                c.put(px(dx), y, if end || side { BLACK } else { WHITE });
            }
        }

        // Input.
        let (mx, my) = ui.mouse();
        let s = ui.cx.scale;
        if ui.pressed() && cb.contains(mx, my) {
            self.cb_down = true;
        }
        if self.cb_down && !ui.mouse_down() {
            self.cb_down = false;
            if cb.contains(mx, my) {
                chosen = Some("cs.collapse".into());
            }
        }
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
        let win_at = |x: i32, y: i32| sl.wins.iter().position(|r| r.offset(ox, 0).contains(x, y));
        if let Some(k) = (ui.pressed() && self.drag.is_none()).then(|| win_at(mx, my)).flatten() {
            ui.cancel_press();
            chosen = Some(format!("cs.win:{}", self.windows[k].win));
        } else if let Some(k) = ui.right_pressed_in(Rect::new(0, 0, ui.w, H)).then(|| win_at(mx, my)).flatten() {
            let w = &self.windows[k];
            let id = w.win;
            let items = vec![
                header(&platinum::font::system().truncate(if w.title.is_empty() { "Untitled" } else { &w.title }, 260)),
                MenuItem::sep(),
                MenuItem::new(&format!("cs.winfront:{id}"), "Bring to Front"),
                MenuItem::new(&format!("cs.winmin:{id}"), "Minimize").enabled(!w.minimized),
                MenuItem::sep(),
                MenuItem::new(&format!("cs.winclose:{id}"), "Close"),
            ];
            let (rx, ry) = ui.root_mouse();
            chosen = ui.popup_menu_at(&items, rx, ry);
        } else if ui.right_pressed_in(Rect::new(0, 0, ui.w, H)) {
            let items = vec![
                MenuItem::new("cs.collapse", if self.collapsed { "Show Control Strip" } else { "Tuck Away Control Strip" }),
                MenuItem::new("cs.side", if self.right { "Move to Left Side" } else { "Move to Right Side" }),
                MenuItem::new("", "Size").sub(SIZES.iter().map(|(id, label)| MenuItem::new(&format!("cs.size:{id}"), label).checked(dims(id) == self.d)).collect()),
                MenuItem::new("", "Position").sub(LAYERS.iter().map(|(id, label)| MenuItem::new(&format!("cs.layer:{id}"), label).checked(layer_id(self.layer) == *id)).collect()),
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
                    let m = ui.cx.x.primary_monitor();
                    self.y = Some(d.y0 - m.y / s + (ry - d.ry0) / s);
                    self.right = rx > m.x + m.w / 2;
                    ui.changed();
                }
            } else {
                let moved = d.moved;
                self.drag = None;
                if moved {
                    let sh = ui.cx.x.primary_monitor().h;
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
        let pos = trays.iter().map(|r| ((r.x + ox + (TW - IC) / 2) * s, (H - IC) / 2 * s)).collect();
        (pos, chosen)
    }

    /// Toggle tucked away, with the slide.
    pub fn toggle(&mut self, cx: &mut Cx, tray: usize) {
        let from = self.geom.2.max(self.d.tab + 1);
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
        let r = self.slots(tray).mods[k].offset(ox, 0);
        let s = ui.cx.scale;
        let (_, mh) = pmenu::menu_size(&items);
        let (rx, top) = ui.to_root(r.x, 0);
        let ry = if top - mh * s >= self.bar_h * s { top - mh * s + 1 * s } else { top + self.d.h * s - 1 * s };
        ui.popup_menu_at(&items, rx, ry)
    }
}

/// A Platinum raised button (pushed in when `down`).
fn bevel(c: &mut platinum::Canvas, r: Rect, down: bool) {
    let (face, hi, lo) = if down { (gray(9), gray(6), gray(0xB)) } else { (gray(0xC), WHITE, gray(8)) };
    c.fill(r, face);
    c.hline(r.x, r.right() - 2, r.y, hi);
    c.vline(r.x, r.y, r.bottom() - 2, hi);
    c.hline(r.x + 1, r.right() - 1, r.bottom() - 1, lo);
    c.vline(r.right() - 1, r.y + 1, r.bottom() - 1, lo);
}

/// A hollow scroll arrow pointing left or right, centred in `r`.
fn scroll_arrow(c: &mut platinum::Canvas, r: Rect, left: bool) {
    let inside = |x: i32, dy: i32| (0..=7).contains(&x) && if x <= 4 { dy.abs() <= x } else { dy.abs() <= 2 };
    let (x0, cy) = (r.x + (r.w - 8) / 2, r.y + r.h / 2 - 1);
    for x in 0..8 {
        for dy in -4..=4 {
            if !inside(x, dy) {
                continue;
            }
            let edge = !inside(x - 1, dy) || !inside(x + 1, dy) || !inside(x, dy - 1) || !inside(x, dy + 1);
            let px = if left { x0 + x } else { x0 + 7 - x };
            c.put(px, cy + dy, if edge { gray(4) } else { gray(0xE) });
        }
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
/// Do Not Disturb: a crescent moon (filled in while it's on).
fn draw_moon(c: &mut platinum::Canvas, x: i32, y: i32, on: bool) {
    let (cx0, cy0, r) = (7.5f32, 7.5f32, 6.0f32);
    let (cx1, cy1) = (10.5f32, 5.0f32);
    for py in 0..16 {
        for px in 0..16 {
            let (fx, fy) = (px as f32 + 0.5, py as f32 + 0.5);
            let d0 = ((fx - cx0).powi(2) + (fy - cy0).powi(2)).sqrt();
            let d1 = ((fx - cx1).powi(2) + (fy - cy1).powi(2)).sqrt();
            if d0 <= r && d1 > r - 1.0 {
                let edge = d0 > r - 1.0 || d1 < r;
                let col = if edge { BLACK } else if on { platinum::rgb(0x33, 0x33, 0x99) } else { WHITE };
                c.put(x + px, y + py, col);
            }
        }
    }
}

/// Virtual desktops: a screen in front of another, showing the number of
/// the one in use.
fn draw_desktops(c: &mut platinum::Canvas, x: i32, y: i32, n: u32) {
    let back = Rect::new(x + 4, y + 1, 11, 9);
    c.fill(back, gray(9));
    c.outline(back, BLACK);
    let front = Rect::new(x + 1, y + 4, 11, 10);
    c.fill(front, WHITE);
    c.outline(front, BLACK);
    // The number, in a tiny 3×5 digit.
    const DIGITS: [[u8; 5]; 10] = [
        [7, 5, 5, 5, 7],
        [2, 6, 2, 2, 7],
        [7, 1, 7, 4, 7],
        [7, 1, 3, 1, 7],
        [5, 5, 7, 1, 1],
        [7, 4, 7, 1, 7],
        [7, 4, 7, 5, 7],
        [7, 1, 1, 2, 2],
        [7, 5, 7, 5, 7],
        [7, 5, 7, 1, 7],
    ];
    let g = DIGITS[(n % 10) as usize];
    let (gx, gy) = (front.x + 4, front.y + 2);
    for (row, bits) in g.iter().enumerate() {
        for col in 0..3 {
            if bits & (4 >> col) != 0 {
                c.put(gx + col, gy + row as i32, BLACK);
            }
        }
    }
}

/// The virtual desktop showing (0-based).
fn current_desktop(x: &neoui::X) -> u32 {
    x.get_prop_u32s(x.root, x.atoms._NET_CURRENT_DESKTOP, x11rb::protocol::xproto::AtomEnum::CARDINAL).first().copied().unwrap_or(0)
}

/// Screen recording: a little movie camera, with a red light while
/// recording.
fn draw_record(c: &mut platinum::Canvas, x: i32, y: i32, on: bool) {
    let body = Rect::new(x + 1, y + 5, 10, 8);
    c.fill(body, gray(6));
    c.outline(body, BLACK);
    // The lens hood.
    for i in 0..4 {
        c.vline(x + 11 + i, y + 7 - i, y + 10 + i, BLACK);
    }
    // Reels.
    for rx in [x + 2, x + 6] {
        let r = Rect::new(rx, y + 1, 4, 4);
        c.fill(r, WHITE);
        c.outline(r, BLACK);
    }
    let light = Rect::new(x + 3, y + 7, 3, 3);
    c.fill(light, if on { platinum::rgb(0xEE, 0x11, 0x11) } else { gray(0xA) });
}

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
                v.extend(crate::network::strip_items());
            }
            v.push(MenuItem::sep());
            v.push(MenuItem::new("mb.builtin:panel:network", "Network…"));
            v
        }
        Module::Bluetooth => crate::bluetooth::strip_menu(),
        Module::AirPods => crate::airpods::menu(),
        Module::Desktops => {
            let n = platinum::Settings::load().str_or("desktop-count", "4").parse::<u32>().unwrap_or(4).clamp(2, 9);
            let cur = neoui::X::connect().ok().map(|x| current_desktop(&x)).unwrap_or(0);
            let mut v: Vec<MenuItem> = (0..n).map(|d| MenuItem::new(&format!("cs.desk:{d}"), &format!("Desktop {}", d + 1)).checked(d == cur)).collect();
            v.push(MenuItem::sep());
            v.push(header("Move the Front Window To:"));
            for d in (0..n).filter(|&d| d != cur) {
                v.push(MenuItem::new(&format!("cs.deskmove:{d}"), &format!("    Desktop {}", d + 1)));
            }
            v.push(MenuItem::sep());
            v.push(MenuItem::new("mb.builtin:panel:controlstrip", "Control Strip Settings…"));
            v
        }
        Module::DoNotDisturb => {
            let on = platinum::Settings::load().bool_or("do-not-disturb", false);
            vec![
                MenuItem::new("cs.dnd", "Do Not Disturb").checked(on),
                header(if on { "Notifications are held until you turn it off." } else { "Notifications appear as they arrive." }),
                MenuItem::sep(),
                MenuItem::new("cs.notes", "Notification Center…"),
            ]
        }
        Module::Record => {
            if crate::screenshot::recording() {
                vec![header("Recording the Screen…"), MenuItem::sep(), MenuItem::new("cs.rec:stop", "Stop Recording")]
            } else {
                let audio = platinum::Settings::load().bool_or("record-audio", false);
                vec![
                    MenuItem::new("cs.rec:full", "Record Entire Screen"),
                    MenuItem::new("cs.rec:area", "Record Part of the Screen…"),
                    MenuItem::sep(),
                    MenuItem::new("cs.rec-audio", "Record Sound").checked(audio),
                    MenuItem::sep(),
                    MenuItem::new("cs.rec:folder", "Show Recordings"),
                ]
            }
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
        Module::Session => {
            let user = std::env::var("USER").unwrap_or_default();
            vec![
                header(&if user.is_empty() { "Log Out".to_string() } else { format!("Logged in as {user}") }),
                MenuItem::sep(),
                MenuItem::new("power.logout", "Log Out…"),
                MenuItem::new("power.restart", "Restart…"),
                MenuItem::new("power.shutdown", "Shut Down…"),
                MenuItem::sep(),
                MenuItem::new("power.sleep", "Sleep"),
            ]
        }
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
            // Keep the refresh rate when the display offers it at the new size.
            let rate = panels::parse_xrandr().into_iter().find(|o| o.name == out).and_then(|o| {
                let r = o.current_rate?;
                o.modes.iter().any(|m| m.0 == mode && m.1.contains(&r)).then_some(r)
            });
            let mut args = vec!["--output", out, "--mode", mode];
            if let Some(r) = &rate {
                args.extend(["--rate", r.as_str()]);
            }
            match run_cmd("xrandr", &args) {
                Ok(()) => {
                    let v = panels::set_saved_mode(&cx.settings, out, mode, rate.as_deref());
                    crate::apps::change_settings(cx, |s| s.set("monitor-modes", &v));
                }
                Err(e) => cx.alert(None, "err", "stop", "The display could not be changed.", &e, &["OK"]),
            }
        }
    } else if let Some(a) = id.strip_prefix("cs.wifi:") {
        let _ = run_cmd("nmcli", &["radio", "wifi", a]);
    } else if let Some(size) = id.strip_prefix("cs.size:") {
        let size = size.to_string();
        crate::apps::change_settings(cx, |s| s.set("control-strip-size", &size));
    } else if let Some(l) = id.strip_prefix("cs.layer:") {
        let l = l.to_string();
        crate::apps::change_settings(cx, |s| s.set("control-strip-layer", &l));
    } else if let Some(d) = id.strip_prefix("cs.desk:").and_then(|d| d.parse::<u32>().ok()) {
        cx.x.wm_request(cx.x.root, cx.x.atoms._NET_CURRENT_DESKTOP, [d, 0, 0, 0, 0]);
    } else if let Some(d) = id.strip_prefix("cs.deskmove:").and_then(|d| d.parse::<u32>().ok()) {
        let x = &cx.x;
        if let Some(w) = x.get_window_prop(x.root, x.atoms._NET_ACTIVE_WINDOW).filter(|&w| w != 0) {
            x.wm_request(w, x.atoms._NET_WM_DESKTOP, [d, 2, 0, 0, 0]);
        }
    } else if id == "cs.dnd" {
        crate::apps::change_settings(cx, |s| {
            let on = s.bool_or("do-not-disturb", false);
            s.set_bool("do-not-disturb", !on);
        });
    } else if id == "cs.notes" {
        crate::catalog::launch("notifications");
    } else if id == "cs.rec-audio" {
        crate::apps::change_settings(cx, |s| {
            let on = s.bool_or("record-audio", false);
            s.set_bool("record-audio", !on);
        });
    } else if let Some(a) = id.strip_prefix("cs.rec:") {
        if a == "folder" {
            let dir = crate::screenshot::folder();
            let _ = std::fs::create_dir_all(&dir);
            crate::catalog::launch_args("open", &[dir.to_string_lossy().to_string()]);
        } else {
            crate::catalog::launch_args("screenrec", &[format!("--{a}")]);
        }
    } else if crate::airpods::command(id) {
    } else if crate::bluetooth::strip_command(id) || crate::network::strip_command(id) {
    } else if id == "cs.hide" {
        crate::apps::change_settings(cx, |s| s.set_bool("control-strip", false));
    } else {
        return false;
    }
    let _ = Module::Sound.id();
    true
}

fn layer_id(l: Layer) -> &'static str {
    match l {
        Layer::Above => "above",
        Layer::Below => "below",
        Layer::AutoHide => "autohide",
    }
}

/// Whether a visible window (frame included) overlaps `r` (physical, root).
fn covered(cx: &Cx, r: Rect, own: u32) -> bool {
    let x = &cx.x;
    let a = x.atoms;
    for w in x.get_prop_u32s(x.root, a._NET_CLIENT_LIST, AtomEnum::WINDOW) {
        if w == own {
            continue;
        }
        let ty = x.get_prop_u32s(w, a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM);
        if ty.contains(&a._NET_WM_WINDOW_TYPE_DOCK) || ty.contains(&a._NET_WM_WINDOW_TYPE_DESKTOP) {
            continue;
        }
        if x.get_prop_u32s(w, a._NET_WM_STATE, AtomEnum::ATOM).contains(&a._NET_WM_STATE_HIDDEN) {
            continue;
        }
        let viewable = x.conn.get_window_attributes(w).ok().and_then(|c| c.reply().ok()).map(|at| at.map_state == MapState::VIEWABLE).unwrap_or(false);
        if !viewable {
            continue;
        }
        let Some(g) = x.conn.get_geometry(w).ok().and_then(|c| c.reply().ok()) else { continue };
        let Some(t) = x.conn.translate_coordinates(w, x.root, 0, 0).ok().and_then(|c| c.reply().ok()) else { continue };
        let e = x.get_prop_u32s(w, a._NET_FRAME_EXTENTS, AtomEnum::CARDINAL);
        let (l, rt, tp, b) = if e.len() >= 4 { (e[0] as i32, e[1] as i32, e[2] as i32, e[3] as i32) } else { (0, 0, 0, 0) };
        let wr = Rect::new(t.dst_x as i32 - l, t.dst_y as i32 - tp, g.width as i32 + l + rt, g.height as i32 + tp + b);
        if wr.intersects(&r) {
            return true;
        }
    }
    false
}
