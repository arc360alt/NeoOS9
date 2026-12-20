//! The menu bar: the NeoOS menu, the frontmost application's menus, the
//! clock and the Application menu.

use crate::catalog::{self, AppInfo};
use crate::strip::{self, Strip};
use crate::tray::Tray;
use neoui::menutrack::{self, BarContext, TrackOpts, TrackResult};
use neoui::xdg::{self, DesktopEntry};
use neoui::{App, Cx, Menu, MenuItem, Ui, WinId, WinKind, WindowSpec};
use platinum::menu::{self as pmenu, BarDims};
use platinum::{icons, Canvas, Image, Rect, BLACK, WHITE};
use std::path::PathBuf;
use std::time::Instant;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

const FOLDERS: &[&str] = &["Internet", "Office", "Graphics", "Sound & Video", "Games", "Development", "Education", "Utilities", "System", "Other"];

#[derive(Clone)]
struct Title {
    /// Highlight span, logical.
    x0: i32,
    x1: i32,
    ink_x: i32,
    label: String,
    icon: Option<Image>,
}

struct MenuBar {
    win: WinId,
    w: i32,
    active: u32,
    active_menus: Vec<Menu>,
    active_ours: bool,
    active_desktop: bool,
    info: AppInfo,
    apps: Vec<DesktopEntry>,
    apps_loaded: Instant,
    open: Option<usize>,
    show_date: bool,
    logo: Image,
    tray: Option<Tray>,
    strip: Option<Strip>,
    /// DBus (StatusNotifierItem) tray icons.
    sni: Option<crate::sni::Sni>,
    /// Where tray icons go: the menu bar or the Control Strip.
    tray_host: WinId,
    tray_atom: u32,
    /// The bar's size setting.
    bar: BarDims,
    /// When the clock next changes.
    clock_due: Instant,
    /// The keyboard layout shown in the Keyboard menu.
    kbd: String,
    /// The torn-off Application Switcher palette.
    switcher: Option<WinId>,
    /// Icons and titles of open windows for the Control Strip, by window.
    win_cache: std::collections::HashMap<u32, (Option<Image>, String)>,
    /// Woken by the AirPods watcher.
    pods_waker: neoui::x::Waker,
}

/// Set by the AirPods watcher when something about them changed.
static PODS_CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// An SNI icon at `size` pixels.
fn sni_icon(it: &crate::sni::Item, size: i32) -> Option<Image> {
    // No icon of its own: the generic application icon, so it can be clicked.
    let i = it.icon.clone().or_else(|| icons::icon("application", if size > 16 { 32 } else { 16 }))?;
    Some(if i.w == size && i.h == size { i } else { i.resized(size, size) })
}

/// The menu bar's colour as an X pixel (tray icons sit on it).
const BAR_PIXEL: u32 = 0xDDDDDD;

pub fn run() {
    neoui::run("Menu Bar", "NeoOS9-MenuBar", None, |cx| {
        // On the main display.
        let m = cx.x.primary_monitor();
        let w = m.w / cx.scale;
        let bar = pmenu::bar_dims_for(&cx.settings);
        let win = cx.open_window(WindowSpec::new("Menu Bar", w, bar.h).kind(WinKind::Dock).at(m.x / cx.scale, m.y / cx.scale).fixed());
        let root = cx.x.root;
        let _ = cx.x.conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY));
        // Warm the icon cache in the background.
        std::thread::spawn(|| {
            for e in xdg::applications() {
                let _ = e.icon_image(16);
            }
        });
        cx.set_timer(1000);
        let mut mb = MenuBar {
            win,
            w,
            active: 0,
            active_menus: vec![],
            active_ours: false,
            active_desktop: false,
            info: AppInfo { name: "Seeker".into(), icon: icons::icon("neo-logo", 16) },
            apps: xdg::applications(),
            apps_loaded: Instant::now(),
            open: None,
            show_date: false,
            logo: icons::logo(bar.icon),
            tray: None,
            strip: None,
            sni: None,
            tray_host: win,
            tray_atom: 0,
            bar,
            clock_due: Instant::now(),
            kbd: if crate::keyboard::enabled(&cx.settings) { crate::keyboard::current() } else { String::new() },
            switcher: None,
            win_cache: Default::default(),
            pods_waker: cx.app_waker(),
        };
        crate::clipboard::watch();
        let pw = mb.pods_waker.clone();
        crate::airpods::start(move || {
            PODS_CHANGED.store(true, std::sync::atomic::Ordering::Release);
            pw.wake();
        });
        mb.tray = Tray::start(&cx.x, win, bar.icon * cx.scale, BAR_PIXEL);
        // DBus tray items: the worker pokes us through X when they change.
        let atom = cx.x.conn.intern_atom(false, b"_NEOOS9_TRAY_CHANGED").ok().and_then(|c| c.reply().ok()).map(|r| r.atom).unwrap_or(0);
        mb.tray_atom = atom;
        let poke_conn: std::sync::Mutex<Option<x11rb::rust_connection::RustConnection>> = std::sync::Mutex::new(None);
        mb.sni = crate::sni::start(move || {
            use x11rb::connection::Connection as _;
            let mut g = poke_conn.lock().unwrap();
            if g.is_none() {
                *g = x11rb::connect(None).ok().map(|(c, _)| c);
            }
            if let Some(c) = g.as_ref() {
                let ev = ClientMessageEvent::new(32, win, atom, [0u32; 5]);
                let _ = c.send_event(false, win, EventMask::NO_EVENT, ev);
                let _ = c.flush();
            }
        });
        mb.apply_strip(cx);
        mb.refresh_active(cx);
        mb
    });
}

fn local_tm() -> libc::tm {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        tm
    }
}

pub fn format_time(s: &platinum::Settings, tm: &libc::tm) -> String {
    let (h, m, sec) = (tm.tm_hour, tm.tm_min, tm.tm_sec);
    let mut out = if s.clock_24h() {
        format!("{h:02}:{m:02}")
    } else {
        let h12 = if h % 12 == 0 { 12 } else { h % 12 };
        format!("{h12}:{m:02}")
    };
    if s.clock_seconds() {
        out.push_str(&format!(":{sec:02}"));
    }
    if !s.clock_24h() {
        out.push_str(if h < 12 { " AM" } else { " PM" });
    }
    out
}

pub fn format_date(tm: &libc::tm, long: bool) -> String {
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let d = DAYS[(tm.tm_wday as usize) % 7];
    let mo = MONTHS[(tm.tm_mon as usize) % 12];
    if long {
        format!("{d}, {mo} {}, {}", tm.tm_mday, tm.tm_year + 1900)
    } else {
        format!("{} {} {}", &d[..3], &mo[..3], tm.tm_mday)
    }
}

impl MenuBar {
    /// Open, close or update the Control Strip from settings, and put the
    /// tray icons where they belong.
    fn apply_strip(&mut self, cx: &mut Cx) {
        let want = cx.settings.bool_or("control-strip", true);
        if want && self.strip.is_none() {
            self.strip = Some(Strip::open(cx));
        }
        let in_strip = want && cx.settings.str_or("tray-location", "auto") != "menubar";
        let host = match (&self.strip, in_strip) {
            (Some(st), true) => st.win,
            _ => self.win,
        };
        if let Some(st) = &mut self.strip {
            st.reload(&cx.settings);
        }
        let size = match (&self.strip, in_strip) {
            (Some(st), true) => st.d.icon,
            _ => self.bar.icon,
        };
        if let Some(t) = &mut self.tray {
            t.set_host(&cx.x, host, size * cx.scale, BAR_PIXEL);
        }
        self.tray_host = host;
        if !want {
            if let Some(st) = self.strip.take() {
                cx.close(st.win);
            }
        }
        if let Some(st) = &mut self.strip {
            st.reload(&cx.settings);
            cx.redraw(st.win);
        }
        cx.redraw(self.win);
    }

    /// Fit the window and its strut to the screen width and the bar's size.
    fn resize_bar(&mut self, cx: &mut Cx) {
        let m = cx.x.primary_monitor();
        let s = cx.scale;
        self.w = m.w / s;
        let (w, h) = (self.w, self.bar.h);
        cx.resize(self.win, w, h);
        cx.move_window(self.win, m.x / s, m.y / s);
        let a = cx.x.atoms;
        // The strut counts from the top of the whole screen, over the main
        // display's columns only.
        let (h, w) = ((m.y + h * s) as u32, (w * s) as u32);
        let x0 = m.x.max(0) as u32;
        cx.x.set_cardinals(self.win, a._NET_WM_STRUT, &[0, 0, h, 0]);
        cx.x.set_cardinals(self.win, a._NET_WM_STRUT_PARTIAL, &[0, 0, h, 0, 0, 0, 0, 0, x0, x0 + w - 1, 0, 0]);
        cx.x.flush();
        cx.redraw(self.win);
    }

    /// XEmbed tray icons shown in `host`.
    fn xembed_count(&self, host: WinId) -> usize {
        self.tray.as_ref().filter(|t| t.host() == host).map(|t| t.visible()).unwrap_or(0)
    }

    fn sni_items(&self) -> Vec<crate::sni::Item> {
        self.sni.as_ref().map(|s| s.visible()).unwrap_or_default()
    }

    /// All tray icons shown in `host`.
    fn tray_count(&self, host: WinId) -> usize {
        if host != self.tray_host {
            return 0;
        }
        self.xembed_count(host) + self.sni_items().len()
    }

    /// Logical origins of the menu bar's tray slots.
    fn bar_slots(&self, cx: &Cx) -> Vec<(i32, i32)> {
        let n = self.tray_count(self.win) as i32;
        if n == 0 {
            return vec![];
        }
        let (_, _, app_r) = self.layout(cx);
        let b = self.bar;
        let step = b.icon + 4;
        let x0 = app_r.x - n * step - 4;
        (0..n).map(|k| (x0 + k * step + 2, (b.h - b.icon) / 2)).collect()
    }

    /// Clicks, the wheel and right clicks on DBus tray icons at `slots`.
    fn sni_input(&mut self, ui: &mut Ui, slots: &[(i32, i32)], size: i32) {
        let items = self.sni_items();
        let Some(sni) = &self.sni else { return };
        for (it, &(x, y)) in items.iter().zip(slots) {
            let r = Rect::new(x - 2, y - 2, size + 4, size + 4);
            let left = ui.pressed_in(r);
            let right = !left && ui.right_pressed_in(r);
            let middle = ui.input().middle_pressed && ui.hover(r);
            let sc = ui.take_scroll(r);
            if sc != 0 {
                sni.scroll(it, -sc);
            }
            let (rx, ry) = ui.root_mouse();
            if middle {
                sni.secondary_activate(it, rx, ry);
            }
            if !left && !right {
                continue;
            }
            ui.cancel_press();
            if left && !it.item_is_menu && sni.activate(it, rx, ry) {
                return;
            }
            let menu = sni.menu(it);
            if menu.is_empty() {
                sni.context_menu(it, rx, ry);
                return;
            }
            let s = ui.cx.scale;
            let (_, mh) = pmenu::menu_size(&menu);
            let (mx, top) = ui.to_root(r.x, r.y);
            let (_, sh) = ui.cx.x.screen_size();
            let my = if top > sh / 2 { top - mh * s } else { top + r.h * s };
            if let Some(id) = ui.popup_menu_at(&menu, mx, my) {
                sni.menu_event(it, &id);
            }
            ui.changed();
            return;
        }
    }

    /// Open windows for the Control Strip's windows section (empty when
    /// that's turned off).
    fn strip_windows(&mut self, cx: &Cx) -> Vec<strip::StripWin> {
        if !cx.settings.bool_or("control-strip-apps", false) {
            return vec![];
        }
        let x = &cx.x;
        let a = x.atoms;
        let ours = cx.windows();
        let mut v = vec![];
        let list = x.get_prop_u32s(x.root, a._NET_CLIENT_LIST, AtomEnum::WINDOW);
        let desk = x.get_prop_u32s(x.root, a._NET_CURRENT_DESKTOP, AtomEnum::CARDINAL).first().copied().unwrap_or(0);
        self.win_cache.retain(|w, _| list.contains(w));
        for w in list {
            if ours.contains(&w) {
                continue;
            }
            // Ordinary windows and desk accessories (utility windows of
            // their own), not dialogs, palettes, docks or the desktop.
            let types = x.get_prop_u32s(w, a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM);
            let ok = |t: &u32| *t == a._NET_WM_WINDOW_TYPE_NORMAL || *t == a._NET_WM_WINDOW_TYPE_UTILITY;
            if !types.is_empty() && !types.iter().any(ok) {
                continue;
            }
            if x.get_window_prop(w, a.WM_TRANSIENT_FOR).unwrap_or(0) != 0 {
                continue;
            }
            let state = x.get_prop_u32s(w, a._NET_WM_STATE, AtomEnum::ATOM);
            if state.contains(&a._NET_WM_STATE_SKIP_TASKBAR) {
                continue;
            }
            // Only the windows of the virtual desktop showing.
            if let Some(&d) = x.get_prop_u32s(w, a._NET_WM_DESKTOP, AtomEnum::CARDINAL).first() {
                if d != desk && d != 0xFFFF_FFFF {
                    continue;
                }
            }
            let apps = &self.apps;
            let (icon, title) = self.win_cache.entry(w).or_insert_with(|| (catalog::app_info(x, w, apps).icon, x.window_title(w))).clone();
            v.push(strip::StripWin { win: w, icon, title, minimized: state.contains(&a._NET_WM_STATE_HIDDEN), active: w == self.active });
            if v.len() >= strip::MAX_WINS {
                break;
            }
        }
        v
    }

    /// A click on a window in the Control Strip: bring it back or to the
    /// front; clicking the frontmost one minimises it.
    fn strip_window_command(&mut self, cx: &mut Cx, id: &str) -> bool {
        let x = &cx.x;
        let a = x.atoms;
        let num = |p: &str| id.strip_prefix(p).and_then(|n| n.parse::<u32>().ok());
        if let Some(w) = num("cs.win:") {
            let st = x.get_prop_u32s(w, a._NET_WM_STATE, AtomEnum::ATOM);
            let minimized = st.contains(&a._NET_WM_STATE_HIDDEN);
            if w == self.active && !minimized {
                x.wm_request(x.root, a._NEOOS9_WM_CMD, [5, w, 0, 0, 0]);
            } else {
                x.wm_request(w, a._NET_ACTIVE_WINDOW, [2, 0, 0, 0, 0]);
            }
        } else if let Some(w) = num("cs.winfront:") {
            x.wm_request(w, a._NET_ACTIVE_WINDOW, [2, 0, 0, 0, 0]);
        } else if let Some(w) = num("cs.winmin:") {
            x.wm_request(x.root, a._NEOOS9_WM_CMD, [5, w, 0, 0, 0]);
        } else if let Some(w) = num("cs.winclose:") {
            x.wm_request(w, a._NET_CLOSE_WINDOW, [0, 2, 0, 0, 0]);
        } else {
            return false;
        }
        x.flush();
        true
    }

    fn strip_ui(&mut self, ui: &mut Ui) {
        let Some(win) = self.strip.as_ref().map(|s| s.win) else { return };
        let wins = self.strip_windows(ui.cx);
        if let Some(st) = &mut self.strip {
            st.windows = wins;
        }
        let n = self.tray_count(win);
        let Some(st) = &mut self.strip else { return };
        let size = st.d.icon;
        let (pos, chosen) = st.ui(ui, n);
        let nx = self.xembed_count(win).min(pos.len());
        if let Some(t) = self.tray.as_mut().filter(|t| t.host() == win) {
            t.place(&ui.cx.x, &pos[..nx]);
        }
        // DBus icons in the slots after the XEmbed ones.
        let s = ui.cx.scale;
        let slots: Vec<(i32, i32)> = pos[nx..].iter().map(|&(x, y)| (x / s, y / s)).collect();
        for (it, &(x, y)) in self.sni_items().iter().zip(&slots) {
            if let Some(img) = sni_icon(it, size) {
                ui.c.image(&img, x, y);
            }
        }
        self.sni_input(ui, &slots, size);
        let Some(id) = chosen else { return };
        match id.as_str() {
            "cs.collapse" => {
                if let Some(st) = &mut self.strip {
                    st.toggle(ui.cx, n);
                }
            }
            "cs.side" => {
                let right = self.strip.as_ref().map(|s| s.right).unwrap_or(false);
                crate::apps::change_settings(ui.cx, |s| s.set("control-strip-side", if right { "left" } else { "right" }));
            }
            _ => {
                if self.strip_window_command(ui.cx, &id) {
                    // The window manager answers in a moment.
                    ui.frame_in(150);
                } else if !strip::command(ui.cx, &id) {
                    self.choose(ui.cx, 0, 2, &[], &id, &[]);
                }
            }
        }
        ui.changed();
    }

    fn refresh_apps(&mut self) {
        if self.apps_loaded.elapsed().as_secs() > 20 {
            self.apps = xdg::applications();
            self.apps_loaded = Instant::now();
        }
    }

    fn refresh_active(&mut self, cx: &mut Cx) {
        let x = &cx.x;
        let a = x.atoms;
        let active = x.get_window_prop(x.root, a._NET_ACTIVE_WINDOW).unwrap_or(0);
        // Not our own windows (an alert from the menu bar): that would replace
        // the event mask they need for clicks and keys.
        if active != self.active && active != 0 && !cx.windows().contains(&active) {
            let _ = x.conn.change_window_attributes(active, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY));
        }
        self.active = active;
        let types = if active != 0 { x.get_prop_u32s(active, a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM) } else { vec![] };
        self.active_desktop = types.contains(&a._NET_WM_WINDOW_TYPE_DESKTOP);
        let menus = if active != 0 { x.get_string(active, a._NEOOS9_MENUS) } else { None };
        self.active_ours = menus.is_some();
        self.active_menus = menus.map(|m| neoui::app::parse_menus(&m)).unwrap_or_default();
        self.info = if active == 0 { AppInfo { name: "Seeker".into(), icon: icons::icon("neo-logo", 16) } } else { catalog::app_info(x, active, &self.apps) };
        if self.info.icon.is_none() {
            self.info.icon = icons::icon("application", 16);
        }
        cx.redraw(self.win);
    }

    /// Menus to show for the frontmost application.
    fn app_menus(&self) -> Vec<Menu> {
        if self.active_ours && !self.active_menus.is_empty() {
            return self.active_menus.clone();
        }
        if self.active == 0 || self.active_desktop {
            return vec![
                Menu::new("File", vec![MenuItem::new("mb.seeker", "New Seeker Window").key("N")]),
                Menu::new("Special", power_items()),
            ];
        }
        let name = &self.info.name;
        vec![
            Menu::new(
                "File",
                vec![
                    MenuItem::new("mb.win.close", "Close Window").key("W"),
                    MenuItem::sep(),
                    MenuItem::new("mb.app.quit", &format!("Quit {name}")).key("Q"),
                ],
            ),
            Menu::new(
                "Window",
                vec![
                    MenuItem::new("mb.win.collapse", "Collapse"),
                    MenuItem::new("mb.win.zoom", "Zoom"),
                    MenuItem::new("mb.win.fullscreen", "Full Screen"),
                    MenuItem::sep(),
                    MenuItem::new("mb.win.collapse_all", "Collapse All Windows"),
                    MenuItem::new("mb.win.expand_all", "Expand All Windows"),
                ],
            ),
        ]
    }

    fn logo_menu(&mut self) -> Vec<MenuItem> {
        self.refresh_apps();
        let mut items = vec![MenuItem::new("mb.about", "About This Computer").icon(Some(self.logo.clone())), MenuItem::sep()];
        // Installed applications, by folder.
        let mut folders: Vec<MenuItem> = vec![];
        let fold16 = icons::icon("folder", 16);
        let app16 = icons::icon("application", 16);
        for f in FOLDERS {
            let apps: Vec<MenuItem> = self
                .apps
                .iter()
                .filter(|e| e.folder() == *f)
                .map(|e| MenuItem::new(&format!("mb.app:{}", e.id), &e.name).icon(e.icon_image(16).or_else(|| app16.clone())))
                .collect();
            if !apps.is_empty() {
                folders.push(MenuItem::new("", f).icon(fold16.clone()).sub(apps));
            }
        }
        let builtin_apps: Vec<MenuItem> = catalog::BUILTINS
            .iter()
            .filter(|b| matches!(b.kind, catalog::Kind::App) && b.id != "about")
            .map(|b| MenuItem::new(&format!("mb.builtin:{}", b.id), b.name).icon(Some(catalog::icon(b, 16))))
            .collect();
        folders.insert(0, MenuItem::new("", "NeoOS").icon(icons::icon("system-folder", 16)).sub(builtin_apps));
        items.push(MenuItem::new("", "Applications").icon(icons::icon("applications-folder", 16)).sub(folders));
        let panels: Vec<MenuItem> = catalog::panels().map(|b| MenuItem::new(&format!("mb.builtin:{}", b.id), b.name).icon(Some(catalog::icon(b, 16)))).collect();
        items.push(MenuItem::new("", "Control Panels").icon(icons::icon("control-panels", 16)).sub(panels));
        let recent: Vec<MenuItem> = xdg::recent_apps()
            .iter()
            .filter_map(|id| self.apps.iter().find(|e| &e.id == id))
            .map(|e| MenuItem::new(&format!("mb.app:{}", e.id), &e.name).icon(e.icon_image(16).or_else(|| app16.clone())))
            .collect();
        if !recent.is_empty() {
            items.push(MenuItem::new("", "Recent Applications").icon(icons::icon("sf-favorites", 16)).sub(recent));
        }
        items.push(MenuItem::new("", "Recent Servers").icon(icons::icon("network-disk", 16)).sub(crate::servers::menu_items()));
        items.push(MenuItem::sep());
        for b in catalog::accessories() {
            items.push(MenuItem::new(&format!("mb.builtin:{}", b.id), b.name).icon(Some(catalog::icon(b, 16))));
        }
        items.push(MenuItem::new("mb.terminal", "Terminal").icon(icons::icon("ext-generic", 16)));
        items.push(MenuItem::new("mb.builtin:seeker", "Seeker").icon(icons::icon("neo-logo", 16)));
        // The user's own items.
        let dir = menu_items_dir();
        let mut extra: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
            .map(|rd| rd.flatten().map(|e| (e.file_name().to_string_lossy().to_string(), e.path())).collect())
            .unwrap_or_default();
        extra.sort();
        if !extra.is_empty() {
            items.push(MenuItem::sep());
            for (name, path) in extra {
                let label = name.trim_end_matches(".desktop").to_string();
                let (label, icon) = if name.ends_with(".desktop") {
                    match DesktopEntry::parse(&path, &name) {
                        Some(e) => (e.name.clone(), e.icon_image(16)),
                        None => (label, None),
                    }
                } else if path.is_dir() {
                    (label, icons::icon("folder", 16))
                } else {
                    (label.clone(), icons::icon(xdg::file_kind(&path).1, 16))
                };
                items.push(MenuItem::new(&format!("mb.item:{}", path.display()), &label).icon(icon.or_else(|| app16.clone())));
            }
        }
        items
    }

    fn application_menu(&self, cx: &Cx) -> (Vec<MenuItem>, Vec<u32>) {
        let x = &cx.x;
        let a = x.atoms;
        let stack = x.get_prop_u32s(x.root, a._NET_CLIENT_LIST_STACKING, AtomEnum::WINDOW);
        let hidden: Vec<String> = x.get_string(x.root, a._NEOOS9_HIDDEN_APPS).unwrap_or_default().lines().map(String::from).collect();
        // One entry per application class, topmost window first.
        let mut seen: Vec<(String, u32)> = vec![];
        for &w in stack.iter().rev() {
            let types = x.get_prop_u32s(w, a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM);
            if types.contains(&a._NET_WM_WINDOW_TYPE_DOCK) || types.contains(&a._NET_WM_WINDOW_TYPE_NOTIFICATION) || types.contains(&a._NET_WM_WINDOW_TYPE_SPLASH) {
                continue;
            }
            let (_, class) = x.window_class(w);
            if !seen.iter().any(|(c, _)| *c == class) {
                seen.push((class, w));
            }
        }
        let active_class = x.window_class(self.active).1;
        let mut items = vec![
            MenuItem::new("mb.hide", &format!("Hide {}", self.info.name)).key("H").enabled(self.active != 0 && !self.active_desktop),
            MenuItem::new("mb.hide_others", "Hide Others"),
            MenuItem::new("mb.show_all", "Show All").enabled(!hidden.is_empty()),
            MenuItem::new("mb.switcher", if self.switcher.is_some() { "Hide Application Switcher" } else { "Show Application Switcher" }),
            MenuItem::sep(),
        ];
        let mut targets = vec![];
        let mut app_items: Vec<(String, MenuItem, u32)> = vec![];
        for (class, w) in &seen {
            let info = catalog::app_info(x, *w, &self.apps);
            let is_hidden = hidden.contains(class);
            let mut icon = info.icon.or_else(|| icons::icon("application", 16));
            if is_hidden {
                icon = icon.map(|i| i.ghosted());
            }
            let it = MenuItem::new(&format!("mb.activate:{}", w), &info.name).icon(icon).checked(*class == active_class);
            app_items.push((info.name.to_lowercase(), it, *w));
        }
        app_items.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, it, w) in app_items {
            items.push(it);
            targets.push(w);
        }
        (items, targets)
    }

    fn layout(&self, cx: &Cx) -> (Vec<Title>, Rect, Rect) {
        let b = self.bar;
        let f = b.font();
        let (h, ic, pad) = (b.h, b.icon, b.pad);
        let w = self.w;
        let logo_x1 = 5 + pad + ic + pad - 2;
        let mut titles = vec![Title { x0: 5, x1: logo_x1, ink_x: 5 + pad, label: String::new(), icon: Some(self.logo.clone()) }];
        // The Application menu and the clock on the right.
        let name = f.truncate(&self.info.name, 150 * ic / 16);
        let name_w = f.width(&name);
        let app_x1 = w - 6;
        let app_x0 = app_x1 - (ic + 6 + name_w) - 14;
        let app_r = Rect::new(app_x0, 0, app_x1 - app_x0 + 1, h);
        let tm = local_tm();
        let clock = if cx.settings.clock_visible() {
            let mut t = format_time(&cx.settings, &tm);
            if self.show_date || cx.settings.clock_show_date() {
                t = format!("{}  {}", format_date(&tm, false), t);
            }
            t
        } else {
            String::new()
        };
        let cw = f.width(&clock);
        let tray_n = self.tray_count(self.win) as i32;
        let tray_w = if tray_n > 0 { tray_n * (ic + 4) + 6 } else { 0 };
        let clock_r = Rect::new(app_x0 - 14 - cw - tray_w, 0, cw + 8, h);
        let mut ink = logo_x1 + 4;
        for m in self.app_menus() {
            let iw = f.ink_width(&m.title).max(4);
            let x1 = ink + iw - 1 + pad;
            if x1 > clock_r.x - pad - self.kbd_w(cx) - self.pods_w(cx) {
                break;
            }
            titles.push(Title { x0: ink - pad, x1, ink_x: ink, label: m.title.clone(), icon: None });
            ink += iw + pad + 6;
        }
        let icon = self.info.icon.clone().map(|i| if i.w == ic { i } else { i.resized(ic, ic) });
        titles.push(Title { x0: app_x0, x1: app_x1, ink_x: app_x0 + 7 + ic + 6, label: name, icon });
        (titles, clock_r, app_r)
    }

    fn kbd_w(&self, cx: &Cx) -> i32 {
        if crate::keyboard::enabled(&cx.settings) { crate::keyboard::FLAG_W + 14 } else { 0 }
    }

    /// The AirPods icon's width in the bar: shown while AirPods are
    /// connected, unless the Control Strip shows them.
    fn pods_w(&self, cx: &Cx) -> i32 {
        if crate::airpods::current().is_some() && !(crate::strip::airpods_in_strip(&cx.settings) && self.strip.is_some()) {
            16 + 12
        } else {
            0
        }
    }

    /// The AirPods icon's place, left of the Keyboard menu.
    fn pods_rect(&self, cx: &Cx) -> Option<Rect> {
        let pw = self.pods_w(cx);
        (pw > 0).then(|| {
            let (_, clock_r, _) = self.layout(cx);
            Rect::new(clock_r.x - self.kbd_w(cx) - pw, 0, pw, self.bar.h)
        })
    }

    /// The Keyboard menu's place, left of the clock.
    fn kbd_rect(&self, cx: &Cx) -> Option<Rect> {
        let kw = self.kbd_w(cx);
        (kw > 0).then(|| {
            let (_, clock_r, _) = self.layout(cx);
            Rect::new(clock_r.x - kw, 0, kw, self.bar.h)
        })
    }

    /// Open the Application Switcher palette near (x, y) (logical).
    fn open_switcher(&mut self, cx: &mut Cx, x: i32, y: i32) {
        // A toggle: showing it again hides it.
        if let Some(w) = self.switcher.take() {
            cx.close(w);
            return;
        }
        let n = self.application_menu(cx).1.len().max(1) as i32;
        let w = cx.open_window(WindowSpec::new("Applications", 180, n * 20 + 6).kind(WinKind::Panel).fixed().at(x, y));
        self.switcher = Some(w);
    }

    fn switcher_ui(&mut self, ui: &mut Ui) {
        let (items, targets) = self.application_menu(ui.cx);
        let apps: Vec<(MenuItem, u32)> = items.into_iter().filter(|i| i.id.starts_with("mb.activate:")).zip(targets).collect();
        let want_h = apps.len().max(1) as i32 * 20 + 6;
        if want_h != ui.h {
            let w = ui.win;
            ui.cx.resize(w, ui.w, want_h);
        }
        ui.c.fill(Rect::new(0, 0, ui.w, ui.h), WHITE);
        let ac = ui.accent();
        let f = self.bar.font();
        for (k, (it, target)) in apps.iter().enumerate() {
            let r = Rect::new(3, 3 + k as i32 * 20, ui.w - 6, 20);
            let hover = ui.hover(r);
            if it.checked || hover {
                ui.c.fill(r, if it.checked { ac.light } else { platinum::gray(0xE) });
            }
            if let Some(i) = &it.icon {
                ui.c.image(i, r.x + 4, r.y + 2);
            }
            f.draw(ui.c, r.x + 26, r.y + 15, &f.truncate(&it.label, r.w - 30), BLACK);
            if ui.clicked(r, k as u64) {
                let x = &ui.cx.x;
                x.wm_request(*target, x.atoms._NET_ACTIVE_WINDOW, [2, 0, 0, 0, 0]);
                x.flush();
            }
        }
        ui.want_motion();
        ui.frame_in(1500);
    }

    fn paint(&self, c: &mut Canvas, cx: &Cx) {
        let b = self.bar;
        let f = b.font();
        let (base, iy) = (b.baseline(), (b.h - b.icon) / 2);
        pmenu::paint_bar_h(c, self.w, b.h);
        let (titles, clock_r, app_r) = self.layout(cx);
        let accent = cx.accent;
        // The divider before the Application menu: an etched line and a
        // column of dots.
        let gx = app_r.x - 7;
        c.vline(gx, 1, b.h - 3, WHITE);
        c.vline(gx + 5, 1, b.h - 3, platinum::gray(0xA));
        c.vline(gx + 6, 1, b.h - 3, WHITE);
        let mut y = 4;
        while y + 1 < b.h - 4 {
            c.put(gx + 2, y, platinum::gray(8));
            c.put(gx + 3, y + 1, WHITE);
            y += 3;
        }
        let n = titles.len();
        for (i, t) in titles.iter().enumerate() {
            let open = self.open == Some(i);
            if open {
                pmenu::paint_title_hilite_h(c, t.x0, t.x1, b.h, &accent);
            }
            let col = if open { WHITE } else { BLACK };
            if i == 0 {
                c.image(&self.logo, t.ink_x, iy);
            } else if i == n - 1 {
                if let Some(ic) = &t.icon {
                    c.image(ic, t.x0 + 7, iy);
                }
                f.draw(c, t.ink_x, base, &t.label, col);
            } else {
                f.draw_ink_at(c, t.ink_x, base, &t.label, col);
            }
        }
        // DBus tray icons, after the XEmbed ones.
        let slots = self.bar_slots(cx);
        let nx = self.xembed_count(self.win).min(slots.len());
        for (it, &(x, y)) in self.sni_items().iter().zip(&slots[nx..]) {
            if let Some(img) = sni_icon(it, b.icon) {
                c.image(&img, x, y);
            }
        }
        if let Some(pr) = self.pods_rect(cx) {
            let mut small = Canvas::new(16, 16);
            small.fill(Rect::new(0, 0, 16, 16), BAR_PIXEL | 0xFF00_0000);
            crate::airpods::draw_icon(&mut small, 0, 0);
            let img = small.snapshot(Rect::new(0, 0, 16, 16));
            let img = if b.icon == 16 { img } else { img.resized(b.icon, b.icon) };
            c.image(&img, pr.x + 6, (b.h - b.icon) / 2);
        }
        if let Some(kr) = self.kbd_rect(cx) {
            if !self.kbd.is_empty() {
                c.image(&crate::keyboard::flag(&self.kbd), kr.x + 7, (b.h - crate::keyboard::FLAG_H) / 2);
            }
        }
        let tm = local_tm();
        if cx.settings.clock_visible() {
            let mut t = format_time(&cx.settings, &tm);
            if self.show_date || cx.settings.clock_show_date() {
                t = format!("{}  {}", format_date(&tm, false), t);
            }
            f.draw(c, clock_r.x + 4, base, &t, BLACK);
        }
    }

    fn paint_now(&self, cx: &Cx) {
        let h = self.bar.h;
        let mut c = Canvas::new(self.w, h);
        self.paint(&mut c, cx);
        cx.x.put_canvas(self.win, &c, Rect::new(0, 0, self.w, h), cx.scale);
        cx.x.flush();
    }

    fn menu_for(&mut self, i: usize, cx: &Cx, n: usize) -> (Vec<MenuItem>, Vec<u32>) {
        if i == 0 {
            (self.logo_menu(), vec![])
        } else if i == n - 1 {
            self.application_menu(cx)
        } else {
            (self.app_menus().get(i - 1).map(|m| m.items.clone()).unwrap_or_default(), vec![])
        }
    }

    fn track_from(&mut self, cx: &mut Cx, start: usize) {
        let s = cx.scale;
        let (titles, _, _) = self.layout(cx);
        let n = titles.len();
        let spans: Vec<(i32, i32)> = titles.iter().map(|t| (t.x0 * s, t.x1 * s)).collect();
        let mut cur = start;
        let mut sticky = false;
        let mut held = true;
        loop {
            self.open = Some(cur);
            self.paint_now(cx);
            let (items, targets) = self.menu_for(cur, cx, n);
            if items.is_empty() {
                break;
            }
            let t = &titles[cur];
            let (mw, _) = pmenu::menu_size(&items);
            let mx = if cur == n - 1 { (t.x1 + 1 - mw).max(0) } else { t.x0 };
            let opts = TrackOpts {
                x: mx * s,
                y: (self.bar.h - 1) * s,
                min_w: 0,
                bar: Some(BarContext { titles: &spans, current: cur, bar_h: self.bar.h * s }),
                hilite: None,
                accent: cx.accent,
                scale: s,
                blinks: cx.settings.menu_blinks(),
                held,
                sticky,
            };
            match menutrack::track(&cx.x, &items, opts) {
                TrackResult::Chosen(path) => {
                    self.open = None;
                    self.paint_now(cx);
                    let id = menutrack::item_at_path(&items, &path).map(|i| i.id.clone()).unwrap_or_default();
                    self.choose(cx, cur, n, &path, &id, &targets);
                    break;
                }
                TrackResult::Switch(next, st) => {
                    cur = next;
                    sticky = st;
                    held = !st;
                }
                TrackResult::Cancelled => break,
            }
        }
        neoui::menutrack::close_leftovers(&cx.x);
        let _ = cx.x.conn.ungrab_pointer(x11rb::CURRENT_TIME);
        self.open = None;
        self.paint_now(cx);
        cx.redraw(self.win);
    }

    fn choose(&mut self, cx: &mut Cx, menu: usize, n: usize, path: &[usize], id: &str, _targets: &[u32]) {
        let x = cx.x.clone();
        let a = x.atoms;
        // The frontmost NeoOS application's own menus.
        if menu > 0 && menu < n - 1 && self.active_ours && !self.active_menus.is_empty() {
            let mut data = [(menu - 1) as u32, path[0] as u32, 0, 0, 0];
            for (k, &p) in path.iter().skip(1).take(3).enumerate() {
                data[2 + k] = p as u32 + 1;
            }
            let ev = ClientMessageEvent::new(32, self.active, a._NEOOS9_MENU_CMD, data);
            let _ = x.conn.send_event(false, self.active, EventMask::NO_EVENT, ev);
            x.flush();
            return;
        }
        if let Some(rest) = id.strip_prefix("mb.app:") {
            if let Some(e) = self.apps.iter().find(|e| e.id == rest) {
                let _ = e.launch(&[]);
            }
            return;
        }
        if let Some(rest) = id.strip_prefix("mb.builtin:") {
            catalog::launch(rest);
            return;
        }
        if id == "mb.switcher" {
            let w = self.w;
            self.open_switcher(cx, w - 200, self.bar.h + 10);
            return;
        }
        if let Some(url) = id.strip_prefix("mb.server:") {
            crate::servers::open(Some(url));
            return;
        }
        if let Some(rest) = id.strip_prefix("mb.item:") {
            open_item(&PathBuf::from(rest));
            return;
        }
        if let Some(rest) = id.strip_prefix("mb.activate:") {
            if let Ok(w) = rest.parse::<u32>() {
                x.wm_request(w, a._NET_ACTIVE_WINDOW, [2, 0, 0, 0, 0]);
            }
            return;
        }
        match id {
            "mb.about" => catalog::launch("about"),
            "mb.terminal" => xdg::open_terminal(),
            "mb.seeker" => catalog::launch("seeker"),
            "mb.hide" => x.wm_request(self.active, a._NEOOS9_HIDE_APP, [self.active, 0, 0, 0, 0]),
            "mb.hide_others" => x.wm_request(self.active, a._NEOOS9_HIDE_OTHERS, [self.active, 0, 0, 0, 0]),
            "mb.show_all" => x.wm_request(x.root, a._NEOOS9_SHOW_ALL, [0; 5]),
            "mb.win.close" => x.wm_request(self.active, a._NET_CLOSE_WINDOW, [0, 2, 0, 0, 0]),
            "mb.app.quit" => {
                // Close every window of the application.
                let class = x.window_class(self.active).1;
                for w in x.get_prop_u32s(x.root, a._NET_CLIENT_LIST, AtomEnum::WINDOW) {
                    if x.window_class(w).1 == class {
                        x.wm_request(w, a._NET_CLOSE_WINDOW, [0, 2, 0, 0, 0]);
                    }
                }
            }
            "mb.win.collapse" => x.wm_request(self.active, a._NET_WM_STATE, [2, a._NET_WM_STATE_SHADED, 0, 2, 0]),
            "mb.win.zoom" => x.wm_request(self.active, a._NET_WM_STATE, [2, a._NET_WM_STATE_MAXIMIZED_HORZ, a._NET_WM_STATE_MAXIMIZED_VERT, 2, 0]),
            "mb.win.fullscreen" => x.wm_request(self.active, a._NET_WM_STATE, [2, a._NET_WM_STATE_FULLSCREEN, 0, 2, 0]),
            "mb.win.collapse_all" => x.wm_request(x.root, a._NEOOS9_WM_CMD, [2, 0, 0, 0, 0]),
            "mb.win.expand_all" => x.wm_request(x.root, a._NEOOS9_WM_CMD, [3, 0, 0, 0, 0]),
            "power.sleep" => {
                if let Err(e) = catalog::sleep() {
                    cx.alert(None, "err", "stop", "The computer could not go to sleep.", &e, &["OK"]);
                }
            }
            "power.restart" => cx.alert(None, "restart", "caution", "Are you sure you want to restart your computer now?", "Any unsaved work in open applications may be lost.", &["Restart", "Cancel"]),
            "power.shutdown" => cx.alert(None, "shutdown", "caution", "Are you sure you want to shut down your computer now?", "", &["Shut Down", "Cancel", "Sleep", "Restart"]),
            "power.logout" => cx.alert(None, "logout", "caution", "Are you sure you want to log out?", "Your applications will be closed.", &["Log Out", "Cancel"]),
            _ => {}
        }
    }
}

pub fn power_items() -> Vec<MenuItem> {
    vec![
        MenuItem::new("power.sleep", "Sleep"),
        MenuItem::new("power.restart", "Restart…"),
        MenuItem::new("power.shutdown", "Shut Down…"),
        MenuItem::sep(),
        MenuItem::new("power.logout", "Log Out…").key("shift+Q"),
    ]
}

/// Handle the result of a power confirmation alert. Shared with Seeker.
pub fn power_result(cx: &mut Cx, tag: &str, button: usize) {
    let r = match (tag, button) {
        ("shutdown", 0) => catalog::shut_down(),
        ("shutdown", 2) | ("sleep", 0) => catalog::sleep(),
        ("shutdown", 3) | ("restart", 0) => catalog::restart(),
        ("logout", 0) => {
            catalog::log_out(&cx.x);
            Ok(())
        }
        _ => Ok(()),
    };
    if let Err(e) = r {
        cx.alert(None, "err", "stop", "NeoOS could not do that.", &format!("{e}\nYou may need permission to manage power (for example, elogind or polkit)."), &["OK"]);
    }
}

pub fn menu_items_dir() -> PathBuf {
    platinum::theme::config_dir().join("menu-items")
}

/// Open something from the NeoOS menu's own items.
pub fn open_item(p: &std::path::Path) {
    if p.extension().and_then(|e| e.to_str()) == Some("desktop") {
        if let Some(e) = DesktopEntry::parse(p, &p.file_name().unwrap_or_default().to_string_lossy()) {
            let _ = e.launch(&[]);
            return;
        }
    }
    if p.is_dir() {
        if let Ok(exe) = neoui::xdg::current_exe() {
            let _ = xdg::spawn(&[exe.to_string_lossy().to_string(), "open".into(), p.to_string_lossy().to_string()], None);
        }
        return;
    }
    xdg::open_file(p);
}

impl App for MenuBar {
    fn ui(&mut self, ui: &mut Ui) {
        if self.switcher == Some(ui.win) {
            self.switcher_ui(ui);
            return;
        }
        if self.strip.as_ref().map(|s| s.win) == Some(ui.win) {
            self.strip_ui(ui);
            return;
        }
        self.paint(ui.c, ui.cx);
        // Tray icons between the clock and the Application menu.
        let slots = self.bar_slots(ui.cx);
        if !slots.is_empty() {
            let s = ui.cx.scale;
            let nx = self.xembed_count(self.win).min(slots.len());
            let pos: Vec<(i32, i32)> = slots[..nx].iter().map(|&(x, y)| (x * s, y * s)).collect();
            if let Some(t) = self.tray.as_mut().filter(|t| t.host() == self.win) {
                t.place(&ui.cx.x, &pos);
            }
            self.sni_input(ui, &slots[nx..], self.bar.icon);
        }
        if ui.pressed() {
            let (mx, my) = ui.mouse();
            if my < self.bar.h {
                let (titles, clock_r, app_r) = self.layout(ui.cx);
                let kbd = self.kbd_rect(ui.cx);
                if let Some(pr) = self.pods_rect(ui.cx).filter(|p| p.contains(mx, my)) {
                    ui.cancel_press();
                    let items = crate::airpods::menu();
                    let (rx, _) = ui.to_root(pr.x, 0);
                    let ry = self.bar.h * ui.cx.scale;
                    if let Some(id) = ui.popup_menu_at(&items, rx, ry) {
                        if !crate::airpods::command(&id) {
                            if let Some(b) = id.strip_prefix("mb.builtin:") {
                                catalog::launch(b);
                            }
                        }
                    }
                    ui.changed();
                } else if let Some(kr) = kbd.filter(|k| k.contains(mx, my)) {
                    ui.cancel_press();
                    let items = crate::keyboard::menu_items(&ui.cx.settings);
                    let (rx, _) = ui.to_root(kr.x, 0);
                    let ry = self.bar.h * ui.cx.scale;
                    match ui.popup_menu_at(&items, rx, ry).as_deref() {
                        Some(id) if id.starts_with("mb.kbd:") => {
                            let l = id["mb.kbd:".len()..].to_string();
                            crate::keyboard::set(&l);
                            crate::apps::change_settings(ui.cx, |s| s.set("keyboard-layout", &l));
                            self.kbd = l;
                        }
                        Some(id) => {
                            if let Some(b) = id.strip_prefix("mb.builtin:") {
                                catalog::launch(b);
                            }
                        }
                        None => {}
                    }
                    ui.changed();
                } else if mx >= app_r.x - 9 && mx < app_r.x {
                    // Tearing off the Application menu (the dotted grip).
                    ui.cancel_press();
                    let (rx, ry) = ui.root_mouse();
                    let s = ui.cx.scale;
                    let cx = &mut *ui.cx;
                    self.open_switcher(cx, rx / s - 150, ry / s + 10);
                } else if let Some(i) = titles.iter().position(|t| mx >= t.x0 && mx <= t.x1) {
                    ui.cancel_press();
                    self.track_from(ui.cx, i);
                    self.paint(ui.c, ui.cx);
                } else if clock_r.contains(mx, my) {
                    self.show_date = !self.show_date;
                    ui.changed();
                }
            }
        }
    }

    fn tick(&mut self, cx: &mut Cx) {
        self.pods_waker.clear();
        if PODS_CHANGED.swap(false, std::sync::atomic::Ordering::AcqRel) {
            // AirPods came, went or changed: the strip module and the bar.
            self.apply_strip(cx);
        }
        let now = Instant::now();
        if now >= self.clock_due {
            cx.redraw(self.win);
            // Calendar reminders (checked once a minute, off the UI thread).
            std::thread::spawn(crate::apps::calendar::check_reminders);
            let tm = local_tm();
            let ms = if cx.settings.clock_seconds() { 1000 - (now_ms() % 1000) } else { (60 - tm.tm_sec as u64) * 1000 };
            self.clock_due = now + std::time::Duration::from_millis(ms.max(200));
        }
        let mut next = self.clock_due.saturating_duration_since(now).as_millis() as u64;
        // An auto-hiding Control Strip watches the windows and the pointer.
        if let Some(win) = self.strip.as_ref().map(|s| s.win) {
            let n = self.tray_count(win);
            if let Some(st) = self.strip.as_mut().filter(|s| s.layer == strip::Layer::AutoHide) {
                st.autohide_tick(cx, n);
                next = next.min(120);
            }
        }
        cx.set_timer(next.max(20));
    }

    fn alert_result(&mut self, cx: &mut Cx, tag: &str, button: usize) {
        power_result(cx, tag, button);
    }

    fn x_event(&mut self, cx: &mut Cx, ev: &Event) -> bool {
        if let Event::ClientMessage(e) = ev {
            if e.window == self.win && e.type_ == self.tray_atom && self.tray_atom != 0 {
                cx.redraw(self.win);
                if let Some(st) = &self.strip {
                    cx.redraw(st.win);
                }
                return true;
            }
        }
        if let Some(t) = &mut self.tray {
            match t.handle(&cx.x, ev) {
                Some(changed) => {
                    if changed {
                        cx.redraw(self.win);
                        if let Some(st) = &self.strip {
                            cx.redraw(st.win);
                        }
                    }
                    return true;
                }
                None => {}
            }
        }
        let a = cx.x.atoms;
        match ev {
            Event::PropertyNotify(e) => {
                if e.window == cx.x.root {
                    if e.atom == a._NET_ACTIVE_WINDOW {
                        self.refresh_active(cx);
                        if let Some(st) = &self.strip {
                            cx.redraw(st.win);
                        }
                        return true;
                    }
                    if e.atom == a._NET_CLIENT_LIST || e.atom == a._NET_CURRENT_DESKTOP {
                        if let Some(st) = &self.strip {
                            cx.redraw(st.win);
                        }
                        return false;
                    }
                } else if e.window == self.active && (e.atom == a._NEOOS9_MENUS || e.atom == a._NET_WM_NAME || e.atom == a._NEOOS9_APP_NAME) {
                    self.refresh_active(cx);
                    return true;
                }
                false
            }
            Event::ConfigureNotify(e) if e.window == cx.x.root => {
                // Displays added, removed or rearranged: follow the main one.
                self.resize_bar(cx);
                if let Some(st) = &mut self.strip {
                    st.screen_changed();
                    cx.redraw(st.win);
                }
                true
            }
            Event::DestroyNotify(e) if e.window == self.active => {
                self.refresh_active(cx);
                false
            }
            _ => false,
        }
    }

    fn settings_changed(&mut self, cx: &mut Cx) {
        self.kbd = if crate::keyboard::enabled(&cx.settings) { crate::keyboard::current() } else { String::new() };
        self.clock_due = Instant::now();
        cx.set_timer(10);
        let bar = pmenu::bar_dims_for(&cx.settings);
        if bar != self.bar {
            self.bar = bar;
            self.logo = icons::logo(bar.icon);
            self.resize_bar(cx);
        }
        self.apply_strip(cx);
    }

    fn close(&mut self, cx: &mut Cx, win: WinId) {
        if self.switcher == Some(win) {
            self.switcher = None;
            cx.close(win);
        }
    }

    fn persistent(&self) -> bool {
        true
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}
