//! Control Panels. Each is its own small window: `neoos9 panel <name>`.

use crate::apps::{change_settings, local_tm, output, run_cmd};
use crate::catalog;
use neoui::xdg::{self, DesktopEntry};
use neoui::{App, Cx, ListRow, ListState, Menu, MenuItem, TextBuf, Ui, WinId, WindowSpec};
use platinum::theme::{self, ACCENTS, HIGHLIGHTS};
use platinum::widgets as pw;
use platinum::canvas::rgb_hex;
use platinum::{font, frame, gray, icons, Canvas, Image, Rect, Settings, BLACK, WHITE};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Appearance,
    DateTime,
    General,
    Keyboard,
    Mouse,
    Monitors,
    Sound,
    Energy,
    Startup,
    Network,
    MenuOptions,
    ControlStrip,
    Backup,
    Keychain,
    DefaultApps,
    SoftwareUpdate,
}

const KINDS: &[(&str, Kind, i32, i32)] = &[
    ("appearance", Kind::Appearance, 480, 424),
    ("datetime", Kind::DateTime, 420, 330),
    ("general", Kind::General, 440, 434),
    ("keyboard", Kind::Keyboard, 380, 330),
    ("mouse", Kind::Mouse, 380, 270),
    ("monitors", Kind::Monitors, 440, 340),
    ("sound", Kind::Sound, 420, 462),
    ("energy", Kind::Energy, 400, 220),
    ("startup", Kind::Startup, 460, 380),
    ("network", Kind::Network, 460, 320),
    ("menu", Kind::MenuOptions, 420, 340),
    ("controlstrip", Kind::ControlStrip, 420, 566),
    ("defaultapps", Kind::DefaultApps, 460, 484),
    ("softwareupdate", Kind::SoftwareUpdate, 440, 372),
    ("backup", Kind::Backup, 440, 320),
    ("keychain", Kind::Keychain, 460, 420),
];

pub(crate) struct XrandrOutput {
    pub name: String,
    pub connected: bool,
    pub current: Option<String>,
    pub current_rate: Option<String>,
    pub modes: Vec<(String, Vec<String>)>,
    pub primary: bool,
}

pub struct Panel {
    kind: Kind,
    name: &'static str,
    win: WinId,
    tab: usize,
    // Appearance
    patterns: Vec<(String, String)>,
    pat_list: ListState,
    pat_preview: Option<(String, Image)>,
    sounds: Vec<String>,
    sound_list: ListState,
    // Date & time
    zones: Vec<String>,
    zone_list: ListState,
    zone_filter: TextBuf,
    date_field: TextBuf,
    time_field: TextBuf,
    // General
    disk_name: TextBuf,
    term_shell: TextBuf,
    layouts: TextBuf,
    // Mouse
    dbl_flash: Option<std::time::Instant>,
    // Monitors
    outputs: Vec<XrandrOutput>,
    /// Some(on) when the display driver can prevent tearing.
    tear_free: Option<bool>,
    out_sel: usize,
    mode_sel: usize,
    rate_sel: usize,
    // Sound
    volume: i32,
    muted: bool,
    sinks: Vec<(String, String)>,
    sink_sel: usize,
    // Startup & menu items
    items: Vec<String>,
    item_list: ListState,
    autostart: Vec<(PathBuf, String, bool)>,
    picker: Option<(WinId, ListState)>,
    apps: Vec<DesktopEntry>,
    app_icons: Vec<Image>,
    // Network
    net_rows: Vec<(String, String)>,
    status: String,
    download: Option<std::sync::Arc<std::sync::Mutex<Option<Result<(), String>>>>>,
    // Default apps: per role, the choices (setting value, label).
    role_opts: Vec<Vec<(String, String)>>,
    /// Terminal fonts: (setting value, label).
    font_opts: Vec<(String, String)>,
    keychain: crate::keychain::Panel,
}

pub fn run(args: Vec<String>) {
    let which = args.first().cloned().unwrap_or_default();
    match which.as_str() {
        "bluetooth" => return crate::bluetooth::run(),
        "network" => return crate::network::run(args[1..].to_vec()),
        "printers" => return crate::printing::run_panel(),
        "extensions" => return crate::extensions::run(),
        _ => {}
    }
    let Some(&(id, kind, w, h)) = KINDS.iter().find(|k| k.0 == which) else {
        eprintln!("usage: neoos9 panel <{}>", KINDS.iter().map(|k| k.0).collect::<Vec<_>>().join("|"));
        std::process::exit(2);
    };
    let b = catalog::find(&format!("panel:{id}")).unwrap();
    let name = b.name;
    let icon = catalog::icon(b, 32);
    neoui::run(name, &format!("NeoOS9-Panel-{id}"), Some(icon.clone()), move |cx| {
        let win = cx.open_window(WindowSpec::new(name, w, h).fixed().at(150, 70).icon(Some(icon)));
        let s = &cx.settings;
        let mut p = Panel {
            kind,
            name,
            win,
            tab: 0,
            patterns: vec![],
            pat_list: ListState::default(),
            pat_preview: None,
            sounds: vec![],
            sound_list: ListState::default(),
            zones: vec![],
            zone_list: ListState::default(),
            zone_filter: TextBuf::new(""),
            date_field: TextBuf::new(""),
            time_field: TextBuf::new(""),
            disk_name: TextBuf::new(s.str_or("disk-name", "NeoOS HD")),
            term_shell: TextBuf::new(s.str_or("terminal-shell", "")),
            layouts: TextBuf::new(s.str_or("keyboard-layouts", "")),
            dbl_flash: None,
            outputs: vec![],
            tear_free: None,
            out_sel: 0,
            mode_sel: 0,
            rate_sel: 0,
            volume: 50,
            muted: false,
            sinks: vec![],
            sink_sel: 0,
            items: vec![],
            item_list: ListState::default(),
            autostart: vec![],
            picker: None,
            apps: vec![],
            app_icons: vec![],
            net_rows: vec![],
            status: String::new(),
            download: None,
            role_opts: vec![],
            font_opts: vec![],
            keychain: Default::default(),
        };
        p.load(cx);
        p
    });
}

// ---- helpers ------------------------------------------------------------------------

fn startup_path() -> PathBuf {
    theme::config_dir().join("startup-items")
}

fn read_lines(p: &Path) -> Vec<String> {
    std::fs::read_to_string(p).unwrap_or_default().lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && !l.starts_with('#')).collect()
}

fn current_zone() -> String {
    if let Ok(t) = std::fs::read_link("/etc/localtime") {
        let s = t.to_string_lossy().to_string();
        if let Some(i) = s.find("zoneinfo/") {
            return s[i + 9..].to_string();
        }
    }
    std::fs::read_to_string("/etc/timezone").map(|s| s.trim().to_string()).unwrap_or_else(|_| "UTC".into())
}

fn list_zones() -> Vec<String> {
    let mut v = vec![];
    let root = Path::new("/usr/share/zoneinfo");
    fn walk(root: &Path, d: &Path, v: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with(|c: char| c.is_lowercase()) || name.contains('.') || ["posix", "right", "Etc", "SystemV", "US", "Brazil", "Canada", "Chile", "Mexico"].contains(&name.as_str()) {
                continue;
            }
            if p.is_dir() {
                walk(root, &p, v);
            } else if let Ok(rel) = p.strip_prefix(root) {
                let r = rel.to_string_lossy().to_string();
                if r.contains('/') || r == "UTC" {
                    v.push(r);
                }
            }
        }
    }
    walk(root, root, &mut v);
    v.sort();
    v
}

pub(crate) fn parse_xrandr() -> Vec<XrandrOutput> {
    let mut v: Vec<XrandrOutput> = vec![];
    for l in output("xrandr", &["--query"]).lines() {
        if !l.starts_with(' ') {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() >= 2 && (f[1] == "connected" || f[1] == "disconnected") {
                v.push(XrandrOutput { name: f[0].into(), connected: f[1] == "connected", current: None, current_rate: None, modes: vec![], primary: f.contains(&"primary") });
            }
        } else if let Some(o) = v.last_mut() {
            let mut f = l.split_whitespace();
            let Some(mode) = f.next() else { continue };
            let mut rates = vec![];
            for r in f {
                let clean = r.trim_end_matches(['*', '+']);
                if r.contains('*') {
                    o.current = Some(mode.to_string());
                    o.current_rate = Some(clean.to_string());
                }
                if !clean.is_empty() {
                    rates.push(clean.to_string());
                }
            }
            o.modes.push((mode.to_string(), rates));
        }
    }
    v.retain(|o| o.connected);
    v
}

pub(crate) fn get_volume() -> Option<(i32, bool)> {
    let v = output("pactl", &["get-sink-volume", "@DEFAULT_SINK@"]);
    if let Some(pct) = v.split('/').nth(1).and_then(|s| s.trim().trim_end_matches('%').parse::<i32>().ok()) {
        let mute = output("pactl", &["get-sink-mute", "@DEFAULT_SINK@"]).contains("yes");
        return Some((pct, mute));
    }
    let a = output("amixer", &["get", "Master"]);
    let pct = a.split('[').find_map(|s| s.split_once("%]").and_then(|(n, _)| n.parse::<i32>().ok()))?;
    Some((pct, a.contains("[off]")))
}

pub(crate) fn set_volume(pct: i32, mute: bool) {
    if xdg::which("pactl").is_some() {
        let _ = run_cmd("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &format!("{pct}%")]);
        let _ = run_cmd("pactl", &["set-sink-mute", "@DEFAULT_SINK@", if mute { "1" } else { "0" }]);
    } else {
        let _ = run_cmd("amixer", &["-q", "set", "Master", &format!("{pct}%"), if mute { "mute" } else { "unmute" }]);
    }
}

fn autostart_entries() -> Vec<(PathBuf, String, bool)> {
    let home = theme::home();
    let user_dir = home.join(".config/autostart");
    let mut seen = std::collections::HashMap::new();
    for dir in [PathBuf::from("/etc/xdg/autostart"), user_dir.clone()] {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.ends_with(".desktop") {
                continue;
            }
            let text = std::fs::read_to_string(e.path()).unwrap_or_default();
            let Some(de) = DesktopEntry::parse(&e.path(), &name) else { continue };
            if !de.only_show_in.is_empty() && !de.only_show_in.iter().any(|d| d == "NeoOS9") {
                continue;
            }
            let enabled = !de.hidden && !text.contains("X-GNOME-Autostart-enabled=false");
            seen.insert(name.clone(), (user_dir.join(&name), de.name.clone(), enabled));
        }
    }
    let mut v: Vec<_> = seen.into_values().collect();
    v.sort_by_key(|e| e.1.to_lowercase());
    v
}

pub(crate) fn autostart_list() -> Vec<(PathBuf, String, bool)> {
    autostart_entries()
}

pub(crate) fn set_autostart_pub(user_file: &Path, enabled: bool) {
    set_autostart(user_file, enabled)
}

fn set_autostart(user_file: &Path, enabled: bool) {
    let name = user_file.file_name().unwrap().to_string_lossy().to_string();
    let text = std::fs::read_to_string(user_file).or_else(|_| std::fs::read_to_string(Path::new("/etc/xdg/autostart").join(&name))).unwrap_or_default();
    let mut lines: Vec<String> = text.lines().filter(|l| !l.starts_with("Hidden=")).map(String::from).collect();
    if !enabled {
        // Hidden goes in the [Desktop Entry] group, right after its header.
        let at = lines.iter().position(|l| l.trim() == "[Desktop Entry]").map(|i| i + 1).unwrap_or(0);
        lines.insert(at, "Hidden=true".into());
    }
    let _ = std::fs::create_dir_all(user_file.parent().unwrap());
    let _ = std::fs::write(user_file, lines.join("\n") + "\n");
}

fn wallpaper_modes() -> [(&'static str, &'static str); 5] {
    [("fill", "Fill Screen"), ("fit", "Fit to Screen"), ("stretch", "Stretch"), ("center", "Center"), ("tile", "Tile")]
}

// ---- the panel -------------------------------------------------------------------------

impl Panel {
    fn load(&mut self, cx: &mut Cx) {
        match self.kind {
            Kind::DefaultApps => {
                self.font_opts = vec![(String::new(), "NeoOS (default)".into()), ("::mono".into(), "Monospace (system default)".into())];
                self.font_opts.extend(font::families().into_iter().map(|f| (f.clone(), f)));
                self.role_opts = xdg::ROLES
                    .iter()
                    .map(|r| {
                        let mut v = vec![];
                        if let Some((_, name)) = r.builtin {
                            v.push(("builtin".to_string(), format!("{name} (NeoOS)")));
                        }
                        v.push(("system".to_string(), "System Default".to_string()));
                        for e in xdg::role_candidates(r) {
                            v.push((e.id.clone(), e.name.clone()));
                        }
                        v
                    })
                    .collect();
                let _ = cx;
            }
            Kind::Appearance => {
                self.patterns = theme::all_patterns();
                let cur = cx.settings.pattern_id().to_string();
                self.pat_list.selected = self.patterns.iter().position(|p| p.0 == cur);
                self.sounds = theme::sound_names();
                let cur = cx.settings.alert_sound().to_string();
                self.sound_list.selected = self.sounds.iter().position(|s| *s == cur);
            }
            Kind::Sound => {
                self.sounds = theme::sound_names();
                let cur = cx.settings.alert_sound().to_string();
                self.sound_list.selected = self.sounds.iter().position(|s| *s == cur);
                if let Some((v, m)) = get_volume() {
                    self.volume = v;
                    self.muted = m;
                }
                let def = output("pactl", &["get-default-sink"]).trim().to_string();
                for l in output("pactl", &["list", "short", "sinks"]).lines() {
                    let f: Vec<&str> = l.split('\t').collect();
                    if f.len() > 1 {
                        self.sinks.push((f[1].to_string(), f[1].replace("alsa_output.", "").replace('_', " ").replace('.', " ")));
                    }
                }
                self.sink_sel = self.sinks.iter().position(|s| s.0 == def).unwrap_or(0);
            }
            Kind::DateTime => {
                self.zones = list_zones();
                let cur = current_zone();
                self.zone_list.selected = self.zones.iter().position(|z| *z == cur);
                if let Some(i) = self.zone_list.selected {
                    self.zone_list.top = (i as i32 - 3).max(0) * pw::LIST_ROW_H;
                }
                let tm = local_tm();
                self.date_field.set(&format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday));
                self.time_field.set(&format!("{:02}:{:02}", tm.tm_hour, tm.tm_min));
                cx.set_timer(1000);
            }
            Kind::Monitors => {
                self.outputs = parse_xrandr();
                let tf = crate::session::tear_free_outputs();
                self.tear_free = (!tf.is_empty()).then(|| tf.iter().all(|(_, v)| v == "on"));
                self.select_output(0);
            }
            Kind::Startup => {
                self.items = read_lines(&startup_path());
                self.autostart = autostart_entries();
            }
            Kind::MenuOptions => self.load_menu_items(),
            Kind::Network => self.load_net(),
            _ => {}
        }
    }

    fn load_menu_items(&mut self) {
        let dir = crate::menubar::menu_items_dir();
        let mut v: Vec<String> = std::fs::read_dir(&dir).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default();
        v.sort_by_key(|s| s.to_lowercase());
        self.items = v;
    }

    fn load_net(&mut self) {
        self.net_rows.clear();
        let addrs = output("ip", &["-brief", "address"]);
        if let Ok(rd) = std::fs::read_dir("/sys/class/net") {
            let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
            names.sort();
            for n in names {
                let state = std::fs::read_to_string(format!("/sys/class/net/{n}/operstate")).unwrap_or_default().trim().to_string();
                let wifi = Path::new(&format!("/sys/class/net/{n}/wireless")).exists();
                let ip = addrs.lines().find(|l| l.split_whitespace().next() == Some(&n)).map(|l| l.split_whitespace().skip(2).collect::<Vec<_>>().join("  ")).unwrap_or_default();
                let kind = if n == "lo" { "Loopback" } else if wifi { "Wi-Fi" } else { "Ethernet" };
                self.net_rows.push((format!("{n} ({kind})"), format!("{}{}", if state == "up" { "Connected" } else if state == "unknown" { "Active" } else { "Not connected" }, if ip.is_empty() { String::new() } else { format!(" — {ip}") })));
            }
        }
        let ssid = output("iwgetid", &["-r"]).trim().to_string();
        if !ssid.is_empty() {
            self.net_rows.push(("Wi-Fi network".into(), ssid));
        }
        self.net_rows.push(("Computer name".into(), std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default().trim().to_string()));
    }

    fn select_output(&mut self, i: usize) {
        self.out_sel = i;
        if let Some(o) = self.outputs.get(i) {
            // The line holding the current rate, as a mode can be listed twice.
            let cur = o.modes.iter().position(|m| Some(&m.0) == o.current.as_ref() && m.1.iter().any(|r| Some(r) == o.current_rate.as_ref()));
            self.mode_sel = cur.or_else(|| o.current.as_ref().and_then(|c| o.modes.iter().position(|m| &m.0 == c))).unwrap_or(0);
            self.rate_sel = o.modes.get(self.mode_sel).and_then(|m| m.1.iter().position(|r| Some(r) == o.current_rate.as_ref())).unwrap_or(0);
        }
    }

    fn ensure_apps(&mut self) {
        if self.apps.is_empty() {
            self.apps = xdg::applications();
            self.app_icons = self.apps.iter().map(|e| e.icon_image(16).unwrap_or_else(|| icons::icon_or_doc("application", 16))).collect();
        }
    }

    fn open_picker(&mut self, cx: &mut Cx) {
        self.ensure_apps();
        if let Some((w, _)) = &self.picker {
            cx.activate(*w);
            return;
        }
        let (x, y) = cx.centered(Some(self.win), 320, 360);
        let w = cx.open_window(WindowSpec::new("Choose an Application", 320, 360).at(x, y).fixed().transient(self.win));
        self.picker = Some((w, ListState::default()));
    }

    fn picker_ui(&mut self, ui: &mut Ui) {
        let (w, h) = (ui.w, ui.h);
        ui.label(14, 22, "Choose an application:");
        let rows: Vec<ListRow> = self.apps.iter().zip(self.app_icons.iter()).map(|(e, i)| ListRow { text: &e.name, icon: Some(i), enabled: true }).collect();
        let Some((_, st)) = self.picker.as_mut() else { return };
        let r = ui.list(Rect::new(14, 32, w - 28, h - 76), &rows, st);
        let sel = st.selected;
        let ok = ui.default_button(Rect::new(w - 90, h - 34, 76, 20), "Add") || r.activated.is_some();
        let cancel = ui.cancel_button(Rect::new(w - 176, h - 34, 76, 20), "Cancel");
        if ok {
            if let Some(e) = sel.and_then(|i| self.apps.get(i)).cloned() {
                self.add_app(&e);
                ui.cx.redraw(self.win);
            }
        }
        if ok || cancel {
            let (pw, _) = self.picker.take().unwrap();
            ui.cx.close(pw);
        }
    }

    fn add_app(&mut self, e: &DesktopEntry) {
        match self.kind {
            Kind::Startup => {
                self.items.push(e.path.display().to_string());
                self.save_startup();
            }
            Kind::MenuOptions => {
                let dir = crate::menubar::menu_items_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::os::unix::fs::symlink(&e.path, dir.join(&e.id));
                self.load_menu_items();
            }
            _ => {}
        }
    }

    fn save_startup(&self) {
        let _ = std::fs::create_dir_all(theme::config_dir());
        let _ = std::fs::write(startup_path(), self.items.join("\n") + "\n");
    }

    // ---- individual panels ----------------------------------------------------------------

    fn appearance(&mut self, ui: &mut Ui) {
        let (w, h) = (ui.w, ui.h);
        let mut tab = self.tab;
        let pane = ui.tabs(Rect::new(10, 10, w - 20, h - 20), &["Appearance", "Fonts", "Desktop", "Sound", "Options"], &mut tab);
        self.tab = tab;
        let (px, py) = (pane.x + 14, pane.y + 14);
        let s = ui.cx.settings.clone();
        match self.tab {
            0 => {
                ui.label(px, py + 14, "Accent Color:");
                let names: Vec<String> = ACCENTS.iter().map(|a| a.1.to_string()).collect();
                let mut sel = ACCENTS.iter().position(|a| a.0 == s.accent_id()).unwrap_or(0);
                if ui.popup(Rect::new(px + 110, py, 150, 20), &names, &mut sel) {
                    let id = ACCENTS[sel].0;
                    change_settings(ui.cx, |s| s.set("accent", id));
                }
                // Swatch.
                let ac = s.accent();
                for (i, c) in [ac.light, ac.body, ac.dark, ac.shadow].iter().enumerate() {
                    ui.c.fill(Rect::new(px + 272 + i as i32 * 14, py + 3, 12, 14), *c);
                    ui.c.outline(Rect::new(px + 272 + i as i32 * 14, py + 3, 12, 14), BLACK);
                }
                ui.label(px, py + 44, "Highlight Color:");
                let hnames: Vec<String> = HIGHLIGHTS.iter().map(|h| h.0.to_string()).collect();
                let cur = s.highlight() & 0xFF_FFFF;
                let mut hsel = HIGHLIGHTS.iter().position(|h| h.1 == cur).unwrap_or(0);
                if ui.popup(Rect::new(px + 110, py + 30, 150, 20), &hnames, &mut hsel) {
                    let v = format!("#{:06X}", HIGHLIGHTS[hsel].1);
                    change_settings(ui.cx, |s| s.set("highlight", &v));
                }
                ui.c.fill(Rect::new(px + 272, py + 33, 54, 14), rgb_hex(HIGHLIGHTS[hsel].1));
                ui.c.outline(Rect::new(px + 272, py + 33, 54, 14), BLACK);
                let mut dark = s.bool_or("dark-mode", false);
                if ui.checkbox(px, py + 66, "Dark mode (Graphite Night)", &mut dark) {
                    change_settings(ui.cx, |s| s.set_bool("dark-mode", dark));
                }
                // A preview window.
                let pr = Rect::new(px, py + 92, pane.w - 28, pane.h - 122);
                let mut c = Canvas::new(pr.w, pr.h);
                c.clear(gray(0xE));
                let st = frame::FrameState { style: frame::Style::Document, w: pr.w - 20, h: pr.h - 14, active: true, collapsed: false, has_close: true, has_zoom: true, has_collapse: true, has_grow: true, pressed: frame::Part::None, title: "Preview" };
                c.push(Rect::new(10, 6, pr.w, pr.h));
                frame::paint(&mut c, &st, gray(0xC));
                let inner = Rect::new(frame::LEFT, frame::TOP, st.w - frame::LEFT - frame::RIGHT, st.h - frame::TOP - frame::BOTTOM);
                c.fill(inner, WHITE);
                let f = font::views();
                f.draw(&mut c, inner.x + 8, inner.y + 18, "Selected text looks like this.", BLACK);
                let sel_r = Rect::new(inner.x + 6, inner.y + 26, f.width("Highlighted words") + 4, 13);
                c.fill(sel_r, s.highlight());
                f.draw(&mut c, inner.x + 8, inner.y + 36, "Highlighted words", BLACK);
                let g = pw::scroll_geom(inner.h - 15, 30, 100, 40, true);
                pw::scrollbar(&mut c, Rect::new(inner.right() - 16, inner.y - 1, 16, inner.h - 14), true, &g, pw::SbPart::None, true, &ac);
                pw::progress(&mut c, inner.x + 8, inner.y + 52, inner.w - 40, 0.6, &ac);
                pw::slider(&mut c, inner.x + 8, inner.y + 66, inner.w - 40, 5, 2, true, &ac, true);
                c.pop();
                ui.image(&Image { w: c.w, h: c.h, px: c.px }, pr.x, pr.y);
            }
            1 => {
                // Mac OS 9's Fonts tab: the system fonts are the Platinum
                // bitmaps; outline fonts are smoothed only at or above a size.
                ui.label(px, py + 14, "Large System Font:");
                ui.label_bold(px + 150, py + 14, "Charcoal (Platinum System, 12)");
                ui.label(px, py + 38, "Small System Font:");
                ui.label(px + 150, py + 38, "Geneva (Platinum Views, 9)");
                ui.label(px, py + 62, "Views Font:");
                ui.label(px + 150, py + 62, "Geneva (Platinum Views, 9)");
                ui.separator(px, pane.right() - 14, py + 80);
                let mut smooth = s.bool_or("smooth-fonts", true);
                if ui.checkbox(px, py + 92, "Smooth all fonts on screen", &mut smooth) {
                    change_settings(ui.cx, |s| s.set_bool("smooth-fonts", smooth));
                }
                ui.label(px + 22, py + 132, "Smooth fonts of size");
                let sizes = ["9", "10", "12", "14", "18", "24"];
                let opts: Vec<String> = sizes.iter().map(|v| format!("{v} and above")).collect();
                let cur = s.int_or("smooth-min", 12).to_string();
                let mut sel = sizes.iter().position(|v| *v == cur.as_str()).unwrap_or(2);
                if smooth && ui.popup(Rect::new(px + 160, py + 118, 140, 20), &opts, &mut sel) {
                    let v = sizes[sel];
                    change_settings(ui.cx, |s| s.set("smooth-min", v));
                } else if !smooth {
                    ui.small(px + 164, py + 132, "(off: all text is crisp, as on a 1999 screen)");
                }
                // A sample of outline text at a few sizes.
                let sr = Rect::new(px, py + 152, pane.w - 28, pane.bottom() - py - 166);
                if sr.h > 30 {
                    ui.c.fill(sr, WHITE);
                    ui.c.outline(sr, BLACK);
                    ui.c.push_clip(sr.inset(1));
                    let mut y = sr.y + 4;
                    for px_ in [10, 12, 14, 18, 24] {
                        let f = font::sized(font::Face::Serif, px_);
                        y += f.height;
                        if y > sr.bottom() - 4 {
                            break;
                        }
                        f.draw(ui.c, sr.x + 8, y - 3, &format!("{px_} px: The quick brown fox jumps over the lazy dog."), BLACK);
                    }
                    ui.c.pop();
                }
            }
            2 => {
                ui.label(px, py + 10, "Patterns:");
                let names: Vec<String> = self.patterns.iter().map(|p| p.1.clone()).collect();
                let rows: Vec<ListRow> = names.iter().map(|n| ListRow { text: n, icon: None, enabled: true }).collect();
                let lr = ui.list(Rect::new(px, py + 18, 160, pane.h - 120), &rows, &mut self.pat_list);
                let sel_id = self.pat_list.selected.and_then(|i| self.patterns.get(i)).map(|p| p.0.clone());
                // Preview.
                let prv = Rect::new(px + 176, py + 18, pane.w - 204, 130);
                if let Some(id) = &sel_id {
                    if self.pat_preview.as_ref().map(|p| &p.0) != Some(id) {
                        self.pat_preview = Some((id.clone(), theme::pattern(id)));
                    }
                }
                if let Some(wall) = s.wallpaper().filter(|_| sel_id.as_deref() == Some(s.pattern_id())) {
                    if let Some(img) = xdg::load_image(&wall, 256) {
                        ui.c.image_scaled(&img, prv);
                    }
                } else if let Some((_, img)) = &self.pat_preview {
                    ui.c.push_clip(prv);
                    ui.c.tile(img, prv, prv.x, prv.y);
                    ui.c.pop();
                }
                ui.c.outline(prv.inset(-1), BLACK);
                if lr.changed || lr.activated.is_some() {
                    if let Some(id) = sel_id.clone() {
                        change_settings(ui.cx, |s| {
                            s.set("pattern", &id);
                            s.set("wallpaper", "");
                        });
                    }
                }
                let by = py + 160;
                ui.label(px + 176, by + 4, "Picture:");
                let wall = s.wallpaper().map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()).unwrap_or_else(|| "None".into());
                ui.small(px + 236, by + 4, &font::views().truncate(&wall, pane.w - 270));
                if ui.button(Rect::new(px + 176, by + 14, 110, 20), "Choose Picture…") {
                    let dir = [theme::home().join("Pictures"), PathBuf::from("/usr/share/backgrounds"), PathBuf::from("/usr/share/wallpapers")].into_iter().find(|p| p.is_dir());
                    let opts = neoui::FileOpts {
                        title: "Choose a Desktop Picture".into(),
                        dir,
                        filters: vec![("Pictures".into(), ["*.png", "*.jpg", "*.jpeg", "*.svg", "*.gif", "*.webp", "*.bmp"].iter().map(|s| s.to_string()).collect()), ("All Files".into(), vec!["*".into()])],
                        ..Default::default()
                    };
                    ui.cx.ask_files(Some(self.win), "wallpaper", opts);
                }
                if ui.button_ex(Rect::new(px + 294, by + 14, 80, 20), "Remove", false, s.wallpaper().is_some()) {
                    change_settings(ui.cx, |s| s.set("wallpaper", ""));
                }
                let modes = wallpaper_modes();
                let mnames: Vec<String> = modes.iter().map(|m| m.1.to_string()).collect();
                let mut msel = modes.iter().position(|m| m.0 == s.wallpaper_mode()).unwrap_or(0);
                ui.label(px + 176, by + 58, "Position:");
                if ui.popup(Rect::new(px + 236, by + 44, 120, 20), &mnames, &mut msel) {
                    let m = modes[msel].0;
                    change_settings(ui.cx, |s| s.set("wallpaper-mode", m));
                }
                // The boot screen is in the startup image, so it's only
                // brought up to date when asked (it needs the password).
                if std::path::Path::new(crate::updater::BOOT_THEME_DIR).join("neoos9.plymouth").exists() && ui.button(Rect::new(px + 176, by + 74, 170, 20), "Use on Boot Screen…") {
                    let _ = xdg::spawn(&crate::catalog::argv("boot-screen-update"), None);
                }
                ui.small(px, pane.bottom() - 30, "Add your own patterns (PNG) to:");
                ui.small(px, pane.bottom() - 16, &format!("{}", theme::data_dir().join("patterns").display()));
            }
            3 => {
                ui.label(px, py + 10, "Alert Sound:");
                let rows: Vec<ListRow> = self.sounds.iter().map(|n| ListRow { text: n, icon: None, enabled: true }).collect();
                let lr = ui.list(Rect::new(px, py + 18, 180, pane.h - 70), &rows, &mut self.sound_list);
                if lr.changed || lr.clicked.is_some() {
                    if let Some(n) = self.sound_list.selected.and_then(|i| self.sounds.get(i)).cloned() {
                        theme::play_sound(&n);
                        change_settings(ui.cx, |s| s.set("alert-sound", &n));
                    }
                }
                let tw = pane.right() - px - 214;
                self.track_ui(ui, px + 196, py, tw);
            }
            _ => {
                let opts: [(&str, &str, bool); 12] = [
                    ("collapse-double-click", "Double-click title bar to collapse windows", true),
                    ("window-snapping", "Snap windows to half the screen at its edges", true),
                    ("minimize-to-strip", "Minimize windows into the Control Strip", false),
                    ("smart-scrolling", "Smart scrolling (proportional scroll boxes)", true),
                    ("live-drag", "Show window contents while dragging", true),
                    ("zoom-rects", "Zoom windows open from their icons", true),
                    ("::spring", "Spring-loaded folders (open while dragging onto them)", true),
                    ("grow-box", "Show grow box on windows", true),
                    ("app-layers", "Bring all of an application's windows forward", true),
                    ("desktop-icons", "Show disks and folders on the desktop", true),
                    ("theme-gtk", "Use the NeoOS theme for GTK applications", true),
                    ("::cursors", "Use Platinum pointer cursors in all applications", true),
                ];
                for (i, (k, label, def)) in opts.iter().enumerate() {
                    let mut v = if *k == "::cursors" {
                        s.str_or("cursor-theme", "NeoOS9") == "NeoOS9"
                    } else if *k == "::spring" {
                        s.int_or("spring-delay", 900) > 0
                    } else {
                        s.bool_or(k, *def)
                    };
                    // Minimising into the strip needs the strip to show
                    // open windows (Control Strip settings).
                    let enabled = *k != "minimize-to-strip" || (s.bool_or("control-strip-apps", false) && s.bool_or("control-strip", true));
                    if !enabled {
                        v = false;
                    }
                    if ui.checkbox_ex(px, py + 6 + i as i32 * 22, label, &mut v, enabled) {
                        let k = k.to_string();
                        if k == "::spring" {
                            change_settings(ui.cx, |s| s.set("spring-delay", if v { "900" } else { "0" }));
                        } else if k == "::cursors" {
                            change_settings(ui.cx, |s| s.set("cursor-theme", if v { "NeoOS9" } else { "default" }));
                            self.status = "Log out and back in to change the pointer in other applications.".into();
                        } else {
                            change_settings(ui.cx, |s| s.set_bool(&k, v));
                        }
                    }
                }
                let y = py + 6 + opts.len() as i32 * 22 + 6;
                ui.label(px, y + 14, "Interface size:");
                let steps = platinum::scale::STEPS;
                let cur = s.scale();
                let mut sc = steps.iter().enumerate().min_by_key(|(_, &v)| (v as i32 - cur.0 as i32).abs()).map(|(i, _)| i).unwrap_or(0) as i32;
                let sw = 170;
                if ui.slider(px + 110, y + 2, sw, steps.len() as i32, &mut sc) {
                    let v = platinum::Scale(steps[sc as usize]).setting();
                    change_settings(ui.cx, |s| s.set("scale", &v));
                    self.status = "Log out and back in for the new size to take full effect.".into();
                    // Offer to use the size on the login screen too (once).
                    static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                    if std::path::Path::new(crate::updater::THEME_DIR).join("Main.qml").exists() && !ASKED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        let _ = xdg::spawn(&crate::catalog::argv("login-theme-update"), None);
                    }
                }
                let shown = platinum::Scale(steps[sc as usize]).label();
                ui.label_bold(px + 110 + sw + 12, y + 14, &shown);
                // How long the startup screen shows (1–15 seconds).
                ui.label(px, y + 44, "Startup screen:");
                let mut secs = crate::extensions::splash_secs(&s) as i32 - 1;
                if ui.slider(px + 110, y + 32, sw, 15, &mut secs) {
                    change_settings(ui.cx, |s| s.set("splash-seconds", secs + 1));
                }
                ui.label_bold(px + 110 + sw + 12, y + 44, &format!("{} sec", secs + 1));
                if !self.status.is_empty() {
                    ui.small(px, y + 70, &self.status);
                }
            }
        }
    }

    fn datetime(&mut self, ui: &mut Ui) {
        let w = ui.w;
        let s = ui.cx.settings.clone();
        let tm = local_tm();
        ui.group(Rect::new(12, 12, 190, 128), "Current Date & Time");
        let mut s2 = s.clone();
        s2.set_bool("clock-seconds", true);
        ui.label(26, 44, &crate::menubar::format_time(&s2, &tm));
        ui.small(26, 60, &crate::menubar::format_date(&tm, true));
        ui.small(26, 84, "Date:");
        ui.text_field(Rect::new(60, 70, 90, 22), &mut self.date_field);
        ui.small(26, 110, "Time:");
        ui.text_field(Rect::new(60, 96, 60, 22), &mut self.time_field);
        if ui.button(Rect::new(128, 97, 62, 20), "Set") {
            let when = format!("{} {}:00", self.date_field.text.trim(), self.time_field.text.trim());
            self.status = match run_cmd("timedatectl", &["set-time", &when]).or_else(|_| run_cmd("sudo", &["-n", "date", "-s", &when])) {
                Ok(()) => "The clock was set.".into(),
                Err(e) => format!("Could not set the clock: {e}"),
            };
        }
        ui.group(Rect::new(214, 12, w - 226, 128), "Menu Bar Clock");
        let opts = [("clock-visible", "Show the clock", true), ("clock-24h", "24-hour time", false), ("clock-seconds", "Show seconds", false), ("clock-date", "Show the date", false)];
        for (i, (k, label, def)) in opts.iter().enumerate() {
            let mut v = s.bool_or(k, *def);
            if ui.checkbox(228, 32 + i as i32 * 24, label, &mut v) {
                let k = k.to_string();
                change_settings(ui.cx, |s| s.set_bool(&k, v));
            }
        }
        ui.group(Rect::new(12, 152, w - 24, ui.h - 164), "Time Zone");
        let f = self.zone_filter.text.to_lowercase();
        let shown: Vec<usize> = (0..self.zones.len()).filter(|&i| f.is_empty() || self.zones[i].to_lowercase().contains(&f)).collect();
        let labels: Vec<String> = shown.iter().map(|&i| self.zones[i].replace('_', " ")).collect();
        let rows: Vec<ListRow> = labels.iter().map(|l| ListRow { text: l, icon: None, enabled: true }).collect();
        let cur = current_zone();
        ui.small(26, 178, &format!("Current: {}", cur.replace('_', " ")));
        ui.small(220, 178, "Find:");
        let fr = ui.text_field(Rect::new(250, 164, w - 276, 22), &mut self.zone_filter);
        if fr.changed {
            self.zone_list = ListState::default();
        }
        let lr = ui.list(Rect::new(26, 190, w - 160, ui.h - 214), &rows, &mut self.zone_list);
        let sel = self.zone_list.selected.and_then(|i| shown.get(i)).map(|&i| self.zones[i].clone());
        if ui.button_ex(Rect::new(w - 124, 190, 96, 20), "Set Zone", false, sel.is_some()) || lr.activated.is_some() {
            if let Some(z) = sel {
                self.status = match run_cmd("timedatectl", &["set-timezone", &z]).or_else(|_| run_cmd("sudo", &["-n", "ln", "-sf", &format!("/usr/share/zoneinfo/{z}"), "/etc/localtime"])) {
                    Ok(()) => format!("Time zone set to {}.", z.replace('_', " ")),
                    Err(e) => format!("Could not set the time zone: {e}"),
                };
            }
        }
        if !self.status.is_empty() {
            let lines = font::views().wrap(&self.status, 100);
            for (i, l) in lines.iter().enumerate().take(5) {
                ui.small(w - 124, 230 + i as i32 * 13, l);
            }
        }
    }

    fn general(&mut self, ui: &mut Ui) {
        let w = ui.w;
        let s = ui.cx.settings.clone();
        ui.group(Rect::new(12, 12, w - 24, 98), "Desktop");
        let opts = [("desktop-icons", "Show disks and folders on the desktop", true), ("seeker-restore-windows", "Reopen Seeker windows when you log in", true), ("desktop-disks-folder", "Keep external disks in an “External Disks” folder", false)];
        for (i, (k, label, def)) in opts.iter().enumerate() {
            let mut v = s.bool_or(k, *def);
            if ui.checkbox(26, 32 + i as i32 * 22, label, &mut v) {
                let k = k.to_string();
                change_settings(ui.cx, |s| s.set_bool(&k, v));
            }
        }
        ui.group(Rect::new(12, 114, 200, 92), "Insertion Point Blinking");
        let rates = [800i64, 530, 300];
        let cur = s.caret_blink_ms();
        let mut sel = rates.iter().position(|&r| r == cur).unwrap_or(1);
        if ui.radio_group(26, 134, 22, &["Slow", "Medium", "Fast"], &mut sel) {
            let v = rates[sel].to_string();
            change_settings(ui.cx, |s| s.set("caret-blink-ms", &v));
        }
        ui.group(Rect::new(224, 114, w - 236, 92), "Menu Blinking");
        let mut sel_mb = match s.menu_blinks() {
            0 => 0,
            1 => 1,
            _ => 2,
        };
        if ui.radio_group(238, 134, 22, &["Off", "1 time", "3 times"], &mut sel_mb) {
            let v = [0, 1, 3][sel_mb];
            change_settings(ui.cx, |s| s.set("menu-blinks", &v.to_string()));
        }
        ui.group(Rect::new(12, 216, w - 24, 52), "Menu Bar");
        ui.label(26, 250, "Size:");
        let sizes: Vec<&str> = platinum::menu::BAR_SIZES.iter().map(|x| x.1).collect();
        let mut bs = platinum::menu::BAR_SIZES.iter().position(|x| x.0 == s.str_or("menubar-size", "small")).unwrap_or(0);
        if ui.popup_str(Rect::new(70, 236, 120, 20), &sizes, &mut bs) {
            let id = platinum::menu::BAR_SIZES[bs].0;
            change_settings(ui.cx, |s| s.set("menubar-size", id));
        }
        ui.small(206, 250, "The height of the menu bar and its icons.");
        let y = 62;
        ui.group(Rect::new(12, 216 + y, w - 24, 80), "Names & Programs");
        ui.small(26, 246 + y, "Startup disk name:");
        let r = ui.text_field(Rect::new(140, 232 + y, w - 166, 22), &mut self.disk_name);
        if r.changed {
            let v = self.disk_name.text.clone();
            change_settings(ui.cx, |s| s.set("disk-name", &v));
        }
        ui.small(26, 276 + y, "Web browser, terminal, editor and media player:");
        if ui.button(Rect::new(w - 146, 262 + y, 120, 20), "Default Apps…") {
            catalog::launch("panel:defaultapps");
        }
        // Screenshots (Super+Shift+S).
        let gy = 216 + y + 88;
        ui.group(Rect::new(12, gy, w - 24, ui.h - gy - 12), "Screenshots");
        ui.small(26, gy + 30, "Save in:");
        let dir = crate::screenshot::folder();
        let home = platinum::theme::home();
        let shown = match dir.strip_prefix(&home) {
            Ok(r) => format!("~/{}", r.display()),
            Err(_) => dir.display().to_string(),
        };
        let f = platinum::font::views();
        let mut t = shown;
        while f.width(&t) > w - 250 && t.chars().count() > 4 {
            t = format!("…{}", t.chars().skip(2).collect::<String>());
        }
        ui.small(80, gy + 30, &t);
        if ui.button(Rect::new(w - 158, gy + 16, 66, 20), "Choose…") {
            let opts = neoui::FileOpts { title: "Choose a Folder for Screenshots".into(), dir: Some(dir.clone()), folder: true, ..Default::default() };
            ui.cx.ask_files(Some(ui.win), "screenshot-folder", opts);
        }
        if ui.button(Rect::new(w - 86, gy + 16, 60, 20), "Default") {
            change_settings(ui.cx, |s| s.set("screenshot-folder", ""));
        }
        ui.small(26, gy + 50, "Press Super+Shift+S, then drag across what you want (or click a window).");
    }

    fn keyboard(&mut self, ui: &mut Ui) {
        let w = ui.w;
        let s = ui.cx.settings.clone();
        let delays = [800, 600, 450, 300, 200];
        let rates = [8, 15, 25, 35, 45, 60];
        let d = s.int_or("key-repeat-delay", 450);
        let r = s.int_or("key-repeat-rate", 25);
        let mut di = delays.iter().position(|&x| x == d).unwrap_or(2) as i32;
        let mut ri = rates.iter().position(|&x| x == r).unwrap_or(2) as i32;
        ui.group(Rect::new(12, 12, w - 24, 76), "Key Repeat Rate");
        ui.slider(30, 36, w - 60, rates.len() as i32, &mut ri);
        ui.small(30, 76, "Slow");
        ui.label_right(w - 30, 76, "Fast");
        ui.group(Rect::new(12, 98, w - 24, 76), "Delay Until Repeat");
        ui.slider(30, 122, w - 60, delays.len() as i32, &mut di);
        ui.small(30, 162, "Long");
        ui.label_right(w - 30, 162, "Short");
        let (nd, nr) = (delays[di as usize], rates[ri as usize]);
        if nd != d || nr != r {
            change_settings(ui.cx, |s| {
                s.set("key-repeat-delay", &nd.to_string());
                s.set("key-repeat-rate", &nr.to_string());
            });
            crate::session::apply_saved_settings();
        }
        let mut on = s.get("key-repeat").map(|v| v != "0").unwrap_or(true);
        if ui.checkbox(16, 192, "Repeat keys when held down", &mut on) {
            change_settings(ui.cx, |s| s.set_bool("key-repeat", on));
            if on {
                let _ = run_cmd("xset", &["r", "on"]);
            }
            crate::session::apply_saved_settings();
        }
        ui.small(16, 230, "Try it:");
        ui.text_field(Rect::new(60, 216, w - 76, 22), &mut self.time_field);
        ui.group(Rect::new(12, 246, w - 24, 74), "Keyboard Layouts");
        ui.small(26, 268, "Layout codes, separated by commas (us, de, fr…):");
        let r = ui.text_field(Rect::new(26, 276, w - 130, 22), &mut self.layouts);
        if ui.button(Rect::new(w - 96, 277, 70, 20), "Set") || r.enter {
            let v: Vec<String> = self.layouts.text.split(',').map(|l| l.trim().to_lowercase()).filter(|l| !l.is_empty()).collect();
            let joined = v.join(",");
            self.layouts.set(&joined.replace(',', ", "));
            change_settings(ui.cx, |s| s.set("keyboard-layouts", &joined));
            if let Some(first) = v.first() {
                if !v.contains(&crate::keyboard::current()) {
                    crate::keyboard::set(first);
                }
            }
        }
        ui.small(26, 312, "With two or more, a Keyboard menu appears in the menu bar.");
    }

    fn mouse(&mut self, ui: &mut Ui) {
        let w = ui.w;
        let s = ui.cx.settings.clone();
        let mut acc = (s.int_or("mouse-accel", 2) - 1).clamp(0, 6) as i32;
        ui.group(Rect::new(12, 12, w - 24, 76), "Mouse Tracking");
        if ui.slider(30, 36, w - 60, 7, &mut acc) {
            change_settings(ui.cx, |s| s.set("mouse-accel", &(acc + 1).to_string()));
            crate::session::apply_saved_settings();
        }
        ui.small(30, 76, "Slow");
        ui.label_right(w - 30, 76, "Fast");
        let speeds = [600i64, 400, 250];
        let cur = s.double_click_ms();
        let mut di = speeds.iter().position(|&x| x == cur).unwrap_or(1) as i32;
        ui.group(Rect::new(12, 98, w - 24, 100), "Double-Click Speed");
        if ui.slider(30, 122, w - 60, 3, &mut di) {
            let v = speeds[di as usize];
            change_settings(ui.cx, |s| s.set("double-click-ms", &v.to_string()));
        }
        ui.small(30, 162, "Slow");
        ui.label_right(w - 30, 162, "Fast");
        let target = Rect::new(w / 2 - 16, 160, 32, 32);
        let lit = self.dbl_flash.map(|t| t.elapsed().as_millis() < 600).unwrap_or(false);
        let img = icons::icon_or_doc("folder", 32);
        ui.image(&if lit { img.darkened() } else { img }, target.x, target.y);
        if ui.double_clicked_in(target) {
            self.dbl_flash = Some(std::time::Instant::now());
            ui.frame_in(650);
        }
        ui.small(16, 222, "Double-click the folder to test the speed.");
        ui.small(16, 244, "Right-click or Control-click shows contextual menus.");
    }

    fn monitors(&mut self, ui: &mut Ui) {
        let w = ui.w;
        if self.outputs.is_empty() {
            ui.label(16, 30, "No display information is available.");
            ui.small(16, 50, "The xrandr program is needed to change displays.");
            return;
        }
        ui.label(16, 28, "Display:");
        let names: Vec<String> = self.outputs.iter().map(|o| format!("{}{}", o.name, if o.primary { " (main)" } else { "" })).collect();
        let mut os = self.out_sel;
        if ui.popup(Rect::new(110, 14, 200, 20), &names, &mut os) {
            self.select_output(os);
        }
        let o = &self.outputs[self.out_sel];
        ui.label(16, 60, "Resolution:");
        let modes: Vec<String> = o.modes.iter().map(|m| m.0.replace('x', " × ")).collect();
        let mut ms = self.mode_sel;
        if ui.popup(Rect::new(110, 46, 200, 20), &modes, &mut ms) {
            self.mode_sel = ms;
            self.rate_sel = 0;
        }
        let rates: Vec<String> = o.modes.get(self.mode_sel).map(|m| m.1.iter().map(|r| format!("{r} Hz")).collect()).unwrap_or_default();
        ui.label(16, 92, "Refresh rate:");
        let mut rs = self.rate_sel;
        if !rates.is_empty() && ui.popup(Rect::new(110, 78, 200, 20), &rates, &mut rs) {
            self.rate_sel = rs;
        }
        let cur = o.current.clone().unwrap_or_default();
        let hz = o.current_rate.as_ref().map(|r| format!(", {r} Hz")).unwrap_or_default();
        ui.small(16, 124, &format!("Currently: {}{hz}", cur.replace('x', " × ")));
        let mut primary = o.primary;
        if ui.checkbox(16, 136, "Show the menu bar on this display (main display)", &mut primary) && primary {
            let name = o.name.clone();
            if let Err(e) = run_cmd("xrandr", &["--output", &name, "--primary"]) {
                self.status = e;
            }
            self.outputs = parse_xrandr();
        }
        if ui.default_button(Rect::new(w - 100, 170, 84, 20), "Apply") {
            let o = &self.outputs[self.out_sel];
            if let Some((mode, rates)) = o.modes.get(self.mode_sel) {
                let mut args = vec!["--output".to_string(), o.name.clone(), "--mode".into(), mode.clone()];
                if let Some(r) = rates.get(self.rate_sel) {
                    args.push("--rate".into());
                    args.push(r.clone());
                }
                let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
                match run_cmd("xrandr", &a) {
                    Ok(()) => {
                        let (out, m) = (o.name.clone(), mode.clone());
                        let v = set_saved_mode(&ui.cx.settings, &out, &m, rates.get(self.rate_sel).map(|r| r.as_str()));
                        change_settings(ui.cx, |s| s.set("monitor-modes", &v));
                        self.status = "The display was changed. NeoOS will use it again next time you log in.".into();
                    }
                    Err(e) => self.status = format!("The display could not be changed: {e}"),
                }
                self.outputs = parse_xrandr();
                self.select_output(self.out_sel.min(self.outputs.len().saturating_sub(1)));
            }
        }
        if ui.button(Rect::new(w - 196, 170, 88, 20), "Refresh") {
            self.outputs = parse_xrandr();
            self.select_output(self.out_sel.min(self.outputs.len().saturating_sub(1)));
        }
        match self.tear_free {
            Some(mut on) => {
                if ui.checkbox(16, 204, "Prevent screen tearing when windows move", &mut on) {
                    self.tear_free = Some(on);
                    change_settings(ui.cx, |s| s.set("tear-free", if on { "1" } else { "0" }));
                    std::thread::spawn(crate::session::apply_tear_free);
                }
            }
            None => {
                // The Intel X driver sets it in its config file instead.
                let conf = std::fs::read_to_string(crate::updater::INTEL_CONF).map(|c| c.contains("TearFree")).unwrap_or(false);
                let intel_gpu = std::fs::read_dir("/sys/class/drm").map(|rd| rd.flatten().any(|e| std::fs::read_link(e.path().join("device/driver")).map(|p| p.ends_with("i915")).unwrap_or(false))).unwrap_or(false);
                let driver_installed = ["/usr/lib/xorg/modules/drivers/intel_drv.so", "/usr/lib64/xorg/modules/drivers/intel_drv.so"].iter().any(|p| std::path::Path::new(p).exists());
                if conf {
                    ui.small(16, 214, "Tear-free drawing is set in the Intel driver (after a restart).");
                } else if intel_gpu && driver_installed {
                    ui.small(16, 214, "Use the Intel driver's tear-free drawing (needs a restart).");
                    if ui.button(Rect::new(w - 126, 200, 110, 20), "Turn On…") {
                        let _ = xdg::spawn(&crate::catalog::argv("intel-tear-free"), None);
                    }
                } else if intel_gpu {
                    ui.small(16, 214, "Install the Intel X driver (xf86-video-intel) for tear-free drawing.");
                } else {
                    ui.small(16, 214, "Tear-free drawing isn't available with this display driver.");
                }
            }
        }
        // Other displays: where they sit next to the main one.
        let o = &self.outputs[self.out_sel];
        let main = self.outputs.iter().find(|x| x.primary && x.connected).or_else(|| self.outputs.iter().find(|x| x.connected)).map(|x| x.name.clone());
        if let Some(main) = main.filter(|m| *m != o.name && o.connected) {
            ui.label(16, 248, "Position:");
            let opts = ARRANGE.iter().map(|a| a.1).collect::<Vec<_>>();
            let cur = arrangement(&ui.cx.settings, &o.name);
            let mut k = ARRANGE.iter().position(|a| a.0 == cur).unwrap_or(0);
            if ui.popup_str(Rect::new(110, 234, 200, 20), &opts, &mut k) {
                let name = o.name.clone();
                match arrange(&name, &main, ARRANGE[k].0, saved_mode(&ui.cx.settings, &name)) {
                    Ok(()) => {
                        let v = set_arrangement(&ui.cx.settings, &name, ARRANGE[k].0);
                        change_settings(ui.cx, |s| s.set("monitor-arrange", &v));
                        self.status = "The displays were rearranged.".into();
                    }
                    Err(e) => self.status = format!("The displays could not be arranged: {e}"),
                }
                self.outputs = parse_xrandr();
            }
        }
        let lines = font::views().wrap(&self.status, w - 32);
        for (i, l) in lines.iter().enumerate().take(3) {
            ui.small(16, 276 + i as i32 * 13, l);
        }
        ui.small(16, ui.h - 12, "Interface size is in Appearance ▸ Options.");
    }

    fn sound(&mut self, ui: &mut Ui) {
        let w = ui.w;
        ui.group(Rect::new(12, 12, w - 24, 100), "Output");
        let mut v = (self.volume / 10).clamp(0, 10);
        if ui.slider(30, 34, w - 60, 11, &mut v) {
            self.volume = v * 10;
            set_volume(self.volume, self.muted);
            theme::play_sound(ui.cx.settings.alert_sound());
        }
        ui.small(30, 72, "Quiet");
        ui.label_right(w - 30, 72, "Loud");
        if ui.checkbox(26, 84, "Mute", &mut self.muted) {
            set_volume(self.volume, self.muted);
        }
        if !self.sinks.is_empty() {
            let names: Vec<String> = self.sinks.iter().map(|s| s.1.clone()).collect();
            let mut si = self.sink_sel;
            if ui.popup(Rect::new(110, 82, w - 138, 20), &names, &mut si) {
                self.sink_sel = si;
                let _ = run_cmd("pactl", &["set-default-sink", &self.sinks[si].0]);
            }
        }
        ui.group(Rect::new(12, 124, w - 24, 148), "Alert Sound");
        let rows: Vec<ListRow> = self.sounds.iter().map(|n| ListRow { text: n, icon: None, enabled: true }).collect();
        let lr = ui.list(Rect::new(26, 144, 160, 114), &rows, &mut self.sound_list);
        if lr.changed || lr.clicked.is_some() {
            if let Some(n) = self.sound_list.selected.and_then(|i| self.sounds.get(i)).cloned() {
                theme::play_sound(&n);
                change_settings(ui.cx, |s| s.set("alert-sound", &n));
            }
        }
        ui.small(200, 156, "Click a sound to hear it.");
        ui.small(200, 184, "Add your own .wav files to:");
        for (i, l) in font::views().wrap(&theme::data_dir().join("sounds").display().to_string(), w - 226).iter().enumerate().take(3) {
            ui.small(200, 198 + i as i32 * 13, l);
        }
        ui.group(Rect::new(12, 284, w - 24, ui.h - 296), "Interface Sounds");
        self.track_ui(ui, 26, 302, w - 52);
    }

    /// The theme sound track: on/off, categories, and getting the sounds.
    fn track_ui(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32) {
        let s = ui.cx.settings.clone();
        ui.label(x, y + 14, "Sound set:");
        let mut on = if s.str_or("sound-track", "platinum") == "none" { 1 } else { 0 };
        if ui.popup_str(Rect::new(x + 76, y, (w - 76).min(160), 20), &["Platinum Sounds", "None"], &mut on) {
            change_settings(ui.cx, |s| s.set("sound-track", if on == 0 { "platinum" } else { "none" }));
            platinum::sound::configure(&ui.cx.settings);
            platinum::sound::ui(platinum::sound::Ui::MenuSelect);
        }
        let cats = [("sounds-menus", "Menus"), ("sounds-windows", "Windows"), ("sounds-controls", "Controls"), ("sounds-finder", "Seeker")];
        for (i, (k, label)) in cats.iter().enumerate() {
            let mut v = s.bool_or(k, true);
            let r = (i % 2, i / 2);
            let cx0 = x + if w > 300 { r.0 as i32 * (w / 2) } else { 0 };
            let cy0 = y + 32 + if w > 300 { r.1 as i32 * 22 } else { i as i32 * 22 };
            if ui.checkbox_ex(cx0, cy0, label, &mut v, on == 0) {
                let k = k.to_string();
                change_settings(ui.cx, |s| s.set_bool(&k, v));
                platinum::sound::configure(&ui.cx.settings);
            }
        }
        // How loud the sounds play, apart from the system volume.
        let sy = y + 32 + if w > 300 { 2 * 22 } else { 4 * 22 };
        ui.label(x, sy + 14, "Volume:");
        let mut lv = (s.int_or("sound-effects-volume", 100) / 10).clamp(0, 10) as i32;
        if ui.slider(x + 64, sy, w - 64, 11, &mut lv) {
            change_settings(ui.cx, |s| s.set("sound-effects-volume", lv * 10));
            platinum::sound::configure(&ui.cx.settings);
        }
        // Play a sample at the new level when the thumb is let go.
        if ui.released() && Rect::new(x + 64, sy, w - 64, 24).contains(ui.mouse().0, ui.mouse().1) {
            platinum::sound::ui(platinum::sound::Ui::MenuSelect);
        }
        let by = sy + 40;
        let installed = platinum::sound::track_dir().is_some();
        let busy = self.download.as_ref().map(|d| d.lock().unwrap().is_none()).unwrap_or(false);
        if let Some(d) = &self.download {
            if let Some(r) = d.lock().unwrap().clone() {
                self.status = match r {
                    Ok(()) => "The Platinum sounds are installed.".into(),
                    Err(e) => format!("Could not get the sounds: {e}"),
                };
            }
        }
        if busy {
            ui.small(x, by + 14, "Downloading the Platinum sounds…");
            ui.frame_in(300);
        } else if !installed {
            ui.small(x, by + 14, "The Platinum sounds are not installed.");
            if ui.button(Rect::new(x, by + 22, 160, 20), "Get Platinum Sounds") {
                let slot = std::sync::Arc::new(std::sync::Mutex::new(None));
                self.download = Some(slot.clone());
                std::thread::spawn(move || {
                    let r = platinum::sound::download(&theme::data_dir().join("sounds/platinum"));
                    *slot.lock().unwrap() = Some(r);
                });
            }
        }
        if self.download.is_some() && !busy {
            // Beside the button when it shows, so the text stays in the window.
            let (tx, ty) = if installed { (x, by + 14) } else { (x + 170, by + 30) };
            let lines = font::views().wrap(&self.status, w - (tx - x));
            for (i, l) in lines.iter().enumerate().take(2) {
                ui.small(tx, ty + i as i32 * 13, l);
            }
        }
    }

    fn software_update(&mut self, ui: &mut Ui) {
        use crate::updater;
        let w = ui.w;
        let s = ui.cx.settings.clone();
        let st = updater::state();
        let get = |k: &str| st.get(k).cloned().unwrap_or_default();
        ui.frame_in(1000);
        ui.group(Rect::new(12, 12, w - 24, 96), "This Computer");
        ui.small(26, 38, "Running version:");
        ui.label_bold(150, 38, &updater::short(updater::COMMIT));
        ui.small(26, 58, "Ready for next login:");
        let pending = updater::pending_commit().filter(|p| p != updater::COMMIT);
        ui.label(150, 58, &match &pending {
            Some(p) => updater::short(p),
            None => "—".into(),
        });
        ui.small(26, 78, "Source:");
        ui.small(150, 78, updater::REPO.trim_end_matches(".git"));
        ui.small(26, 96, "Last checked:");
        let checked: i64 = get("checked").parse().unwrap_or(0);
        let fmt = if checked > 0 { xdg::format_timestamp(checked, false) } else { "Never".into() };
        ui.small(150, 96, &fmt);

        ui.group(Rect::new(12, 118, w - 24, 112), "Status");
        let status = get("status");
        let detail = get("detail");
        let text = match status.as_str() {
            "checking" | "building" => if detail.is_empty() { "Working…".to_string() } else { detail.clone() },
            "ready" => {
                let m = get("message");
                if m.is_empty() { "A new version is ready. Log out and back in to use it.".to_string() } else { format!("“{m}” is ready. Log out and back in to use it.") }
            }
            "error" => format!("The last update didn't work: {detail}"),
            "current" => "NeoOS is up to date.".to_string(),
            _ => "NeoOS checks GitHub for new versions while you're logged in.".to_string(),
        };
        let f = font::views();
        let mut y = 140;
        for l in f.wrap(&text, w - 52).iter().take(4) {
            ui.small(26, y, l);
            y += 14;
        }
        let busy = matches!(status.as_str(), "checking" | "building");
        if busy {
            // A barber-pole style hint that it's working.
            let t = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) / 1000 % 10) as f32 / 10.0;
            ui.progress(26, 198, w - 52, t);
        }
        let mut auto = s.bool_or("auto-update", true);
        if ui.checkbox(16, 246, "Check for updates and build them automatically", &mut auto) {
            change_settings(ui.cx, |s| s.set_bool("auto-update", auto));
        }
        let mut night = s.bool_or("update-at-night", false);
        if ui.checkbox_ex(36, 268, "Only at night (between 1 and 5 AM)", &mut night, auto) {
            change_settings(ui.cx, |s| s.set_bool("update-at-night", night));
        }
        let mut news = s.bool_or("whats-new", true);
        if ui.checkbox(16, 290, "Show what's new after an update", &mut news) {
            change_settings(ui.cx, |s| s.set_bool("whats-new", news));
        }
        if ui.button(Rect::new(16, ui.h - 58, 110, 20), "What's New…") {
            let _ = xdg::spawn(&crate::catalog::argv("whatsnew"), None);
        }
        if ui.button_ex(Rect::new(w - 126, ui.h - 32, 110, 20), "Update Now", true, !busy) {
            let _ = xdg::spawn(&crate::catalog::argv("update"), None);
            ui.frame_in(300);
        }
        ui.small(16, ui.h - 18, "Updates need git and Rust (cargo).");
    }

    fn energy(&mut self, ui: &mut Ui) {
        let w = ui.w;
        let s = ui.cx.settings.clone();
        let steps = [0i64, 1, 2, 5, 10, 15, 30, 60];
        let cur = s.int_or("display-sleep-min", 10);
        let mut i = steps.iter().position(|&x| x == cur).unwrap_or(4) as i32;
        ui.group(Rect::new(12, 12, w - 24, 100), "Put the display to sleep after");
        if ui.slider(30, 36, w - 60, steps.len() as i32, &mut i) {
            let v = steps[i as usize];
            change_settings(ui.cx, |s| s.set("display-sleep-min", &v.to_string()));
            crate::session::apply_saved_settings();
        }
        let v = steps[i as usize];
        ui.small(30, 76, "Never");
        ui.label_right(w - 30, 76, "1 hour");
        ui.label_centered(w / 2, 100, &if v == 0 { "Never".to_string() } else { format!("{v} minute{}", if v == 1 { "" } else { "s" }) });
        if ui.button(Rect::new(16, 128, 120, 20), "Sleep Now") {
            if let Err(e) = catalog::sleep() {
                ui.cx.alert(Some(self.win), "err", "stop", "The computer could not go to sleep.", &e, &["OK"]);
            }
        }
        if ui.button(Rect::new(146, 128, 150, 20), "Turn Off Display Now") {
            let _ = run_cmd("xset", &["dpms", "force", "off"]);
        }
        if let Ok(rd) = std::fs::read_dir("/sys/class/power_supply") {
            let mut y = 172;
            for e in rd.flatten() {
                if let Ok(cap) = std::fs::read_to_string(e.path().join("capacity")) {
                    let st = std::fs::read_to_string(e.path().join("status")).unwrap_or_default();
                    ui.small(16, y, &format!("Battery: {}% ({})", cap.trim(), st.trim()));
                    let frac = cap.trim().parse::<f32>().unwrap_or(0.0) / 100.0;
                    ui.progress(160, y - 10, w - 180, frac);
                    y += 20;
                }
            }
        }
    }

    fn default_apps(&mut self, ui: &mut Ui) {
        let w = ui.w;
        let s = ui.cx.settings.clone();
        ui.group(Rect::new(12, 12, w - 24, 316), "Open With");
        ui.small(26, 40, "The programs NeoOS uses for each kind of thing. Other programs");
        ui.small(26, 53, "follow these choices too while you're using NeoOS.");
        let f = font::system();
        let mut changed = None;
        for (k, r) in xdg::ROLES.iter().enumerate() {
            let y = 68 + k as i32 * 32;
            let opts = &self.role_opts[k];
            let cur = xdg::role_setting(&s, r);
            let mut sel = opts.iter().position(|o| o.0 == cur).unwrap_or(0);
            let lw = f.width(&format!("{}:", r.label));
            ui.label(150 - lw, y + 14, &format!("{}:", r.label));
            let labels: Vec<&str> = opts.iter().map(|o| o.1.as_str()).collect();
            if ui.popup_str(Rect::new(158, y, w - 184, 20), &labels, &mut sel) {
                changed = Some((r.key, opts[sel].0.clone()));
            }
        }
        if let Some((key, v)) = changed {
            change_settings(ui.cx, |s| s.set(key, &v));
            xdg::write_default_apps();
        }
        ui.group(Rect::new(12, 340, w - 24, ui.h - 352), "Terminal");
        let lw = f.width("Startup command:");
        ui.label(150 - lw, 374, "Startup command:");
        if ui.text_field(Rect::new(158, 360, w - 184, 22), &mut self.term_shell).changed {
            let v = self.term_shell.text.trim().to_string();
            change_settings(ui.cx, |s| s.set("terminal-shell", &v));
        }
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        ui.small(158, 398, &format!("Leave blank for your login shell ({shell})."));
        ui.small(158, 411, "Examples: zsh, fish, bash --login, tmux new -A");
        let lw = f.width("Font:");
        ui.label(150 - lw, 444, "Font:");
        let cur = s.str_or("terminal-font", "");
        let mut sel = self.font_opts.iter().position(|o| o.0 == cur).unwrap_or(0);
        let labels: Vec<&str> = self.font_opts.iter().map(|o| o.1.as_str()).collect();
        if ui.popup_str(Rect::new(158, 430, w - 184, 20), &labels, &mut sel) {
            let v = self.font_opts[sel].0.clone();
            change_settings(ui.cx, |s| s.set("terminal-font", &v));
        }
        ui.small(158, 466, "Change the size in the Terminal's View menu.");
    }

    fn control_strip(&mut self, ui: &mut Ui) {
        let w = ui.w;
        let s = ui.cx.settings.clone();
        let shown = s.bool_or("control-strip", true);
        ui.group(Rect::new(12, 12, w - 24, 184), "Control Strip");
        let mut sel = if shown { 0 } else { 1 };
        if ui.radio_group(26, 32, 22, &["Show Control Strip", "Hide Control Strip"], &mut sel) {
            change_settings(ui.cx, |s| s.set_bool("control-strip", sel == 0));
        }
        let mut side = if s.str_or("control-strip-side", "left") == "right" { 1 } else { 0 };
        ui.label(210, 46, "Side:");
        if ui.popup_str(Rect::new(250, 32, w - 280, 20), &["Left", "Right"], &mut side) {
            change_settings(ui.cx, |s| s.set("control-strip-side", if side == 1 { "right" } else { "left" }));
        }
        let sizes: Vec<&str> = crate::strip::SIZES.iter().map(|x| x.1).collect();
        let mut sz = crate::strip::SIZES.iter().position(|x| x.0 == s.str_or("control-strip-size", "small")).unwrap_or(0);
        ui.label(210, 72, "Size:");
        if ui.popup_str(Rect::new(250, 58, w - 280, 20), &sizes, &mut sz) {
            let id = crate::strip::SIZES[sz].0;
            change_settings(ui.cx, |s| s.set("control-strip-size", id));
        }
        let layers: Vec<&str> = crate::strip::LAYERS.iter().map(|x| x.1).collect();
        let mut ly = crate::strip::LAYERS.iter().position(|x| x.0 == s.str_or("control-strip-layer", "above")).unwrap_or(0);
        ui.label(26, 98, "Position:");
        if ui.popup_str(Rect::new(96, 84, w - 126, 20), &layers, &mut ly) {
            let id = crate::strip::LAYERS[ly].0;
            change_settings(ui.cx, |s| s.set("control-strip-layer", id));
        }
        ui.small(26, 124, "Click the strip's tab to tuck it away; drag the tab to move");
        ui.small(26, 137, "it up, down or to the other side. A hidden strip comes back");
        ui.small(26, 150, "when the pointer touches the screen's edge beside it.");
        let mut apps = s.bool_or("control-strip-apps", false);
        if ui.checkbox_ex(26, 162, "Show open windows in the strip", &mut apps, shown) {
            change_settings(ui.cx, |s| s.set_bool("control-strip-apps", apps));
        }
        let y = 80;
        let rows = (crate::strip::ALL.len() as i32 + 1) / 2;
        ui.group(Rect::new(12, 128 + y, w - 24, 16 + rows * 24), "Modules");
        let off: Vec<String> = s.str_or("control-strip-off", "").split(',').filter(|x| !x.is_empty()).map(String::from).collect();
        for (i, (m, id, label)) in crate::strip::ALL.iter().enumerate() {
            let (col, row) = (i as i32 % 2, i as i32 / 2);
            let avail = m.available();
            let mut v = avail && !off.iter().any(|o| o == id);
            // The desktops button only means something with them on.
            let usable = *m != crate::strip::Module::Desktops || s.bool_or("virtual-desktops", false);
            if ui.checkbox_ex(26 + col * 190, 148 + y + row * 24, label, &mut v, avail && shown && usable) {
                let mut off = off.clone();
                off.retain(|o| o != id);
                if !v {
                    off.push(id.to_string());
                }
                let joined = off.join(",");
                change_settings(ui.cx, |s| s.set("control-strip-off", &joined));
            }
        }
        let y = y + rows * 24 - 96;
        ui.group(Rect::new(12, 252 + y, w - 24, 80), "System Tray");
        ui.small(26, 274 + y, "Status icons from your applications appear in:");
        let mut loc = if s.str_or("tray-location", "auto") == "menubar" || !shown { 1 } else { 0 };
        if ui.radio_group(26, 284 + y, 22, &["The Control Strip", "The menu bar, beside the clock"], &mut loc) {
            if loc == 0 && !shown {
                change_settings(ui.cx, |s| {
                    s.set("tray-location", "auto");
                    s.set_bool("control-strip", true);
                });
            } else {
                change_settings(ui.cx, |s| s.set("tray-location", if loc == 1 { "menubar" } else { "auto" }));
            }
        }
        // Virtual desktops (off unless chosen here).
        let dy = 344 + y;
        ui.group(Rect::new(12, dy, w - 24, 92), "Virtual Desktops");
        let mut on = s.bool_or("virtual-desktops", false);
        if ui.checkbox(26, dy + 20, "Use virtual desktops", &mut on) {
            change_settings(ui.cx, |s| s.set_bool("virtual-desktops", on));
        }
        let counts: Vec<String> = (2..=9).map(|n| n.to_string()).collect();
        let mut n = (s.str_or("desktop-count", "4").parse::<usize>().unwrap_or(4).clamp(2, 9)) - 2;
        ui.label(236, dy + 34, "Desktops:");
        let pr = Rect::new(306, dy + 20, w - 336, 20);
        if on {
            if ui.popup(pr, &counts, &mut n) {
                let v = (n + 2).to_string();
                change_settings(ui.cx, |s| s.set("desktop-count", &v));
            }
        } else {
            platinum::widgets::popup_button(ui.c, pr, &counts[n], false, false);
        }
        ui.small(26, dy + 58, "Super+1–9 switches desktops; add Shift to take the front");
        ui.small(26, dy + 71, "window along. One small strip button shows where you are.");
    }

    fn startup(&mut self, ui: &mut Ui) {
        let w = ui.w;
        ui.label(14, 22, "NeoOS opens these when you log in:");
        let labels: Vec<String> = self
            .items
            .iter()
            .map(|l| if l.ends_with(".desktop") { DesktopEntry::parse(Path::new(l), l).map(|e| e.name).unwrap_or_else(|| l.clone()) } else { l.clone() })
            .collect();
        let rows: Vec<ListRow> = labels.iter().map(|l| ListRow { text: l, icon: None, enabled: true }).collect();
        ui.list(Rect::new(14, 30, w - 28, 130), &rows, &mut self.item_list);
        if ui.button(Rect::new(14, 168, 120, 20), "Add Application…") {
            self.open_picker(ui.cx);
        }
        if ui.button(Rect::new(142, 168, 120, 20), "Add Command…") {
            ui.cx.ask_text(Some(self.win), "cmd", "Command to run when you log in:", "", "Add");
        }
        let sel = self.item_list.selected.filter(|&i| i < self.items.len());
        if ui.button_ex(Rect::new(w - 94, 168, 80, 20), "Remove", false, sel.is_some()) {
            if let Some(i) = sel {
                self.items.remove(i);
                self.item_list.selected = None;
                self.save_startup();
            }
        }
        ui.separator(14, w - 14, 200);
        ui.label(14, 222, "Other programs that start automatically:");
        let top = 232;
        let rows_h = ui.h - top - 10;
        let per = (rows_h / 20).max(1) as usize;
        let mut toggled = None;
        let mut scroll = self.item_list.top.max(0) as usize;
        scroll = scroll.min(self.autostart.len().saturating_sub(per));
        for (i, (path, name, enabled)) in self.autostart.iter().enumerate().skip(scroll).take(per) {
            let mut v = *enabled;
            if ui.checkbox(18, top + 2 + (i - scroll) as i32 * 20, &font::system().truncate(name, w - 70), &mut v) {
                toggled = Some((i, path.clone(), v));
            }
        }
        if let Some((i, p, v)) = toggled {
            set_autostart(&p, v);
            self.autostart[i].2 = v;
        }
        let mut sv = scroll as i32;
        if self.autostart.len() > per && ui.scrollbar(Rect::new(w - 26, top, 16, rows_h), true, &mut sv, (self.autostart.len() - per) as i32, per as i32, 1) {
            self.item_list.top = sv;
        }
    }

    fn network(&mut self, ui: &mut Ui) {
        let w = ui.w;
        let f = font::views();
        let mut y = 26;
        for (k, v) in &self.net_rows {
            f.draw(ui.c, 16, y, k, BLACK);
            for (i, l) in f.wrap(v, w - 190).iter().enumerate().take(2) {
                f.draw(ui.c, 176, y + i as i32 * 13, l, gray(3));
            }
            y += 30;
            if y > ui.h - 50 {
                break;
            }
        }
        let editors: [(&str, &[&str]); 4] = [("nm-connection-editor", &[]), ("cmst", &[]), ("connman-gtk", &[]), ("nmtui", &[])];
        let avail = editors.iter().find(|e| xdg::which(e.0).is_some()).map(|e| e.0);
        if ui.button_ex(Rect::new(w - 196, ui.h - 32, 180, 20), "Network Connections…", true, avail.is_some()) {
            if let Some(cmd) = avail {
                if cmd == "nmtui" {
                    let mut t = xdg::terminal_command();
                    if t.last().map(|l| l != "-e" && l != "--").unwrap_or(true) {
                        t.push("-e".into());
                    }
                    t.push(cmd.to_string());
                    let _ = xdg::spawn(&t, None);
                } else {
                    let _ = xdg::spawn(&[cmd.to_string()], None);
                }
            }
        }
        if ui.button(Rect::new(16, ui.h - 32, 90, 20), "Refresh") {
            self.load_net();
        }
    }

    fn menu_options(&mut self, ui: &mut Ui) {
        let w = ui.w;
        ui.label(14, 22, "Extra items in the NeoOS menu:");
        let rows: Vec<ListRow> = self.items.iter().map(|l| ListRow { text: l.trim_end_matches(".desktop"), icon: None, enabled: true }).collect();
        ui.list(Rect::new(14, 30, w - 28, ui.h - 120), &rows, &mut self.item_list);
        let y = ui.h - 82;
        if ui.button(Rect::new(14, y, 120, 20), "Add Application…") {
            self.open_picker(ui.cx);
        }
        if ui.button(Rect::new(142, y, 100, 20), "Add File…") {
            ui.cx.ask_open(Some(self.win), "menuitem", Some(theme::home()));
        }
        let sel = self.item_list.selected.filter(|&i| i < self.items.len());
        if ui.button_ex(Rect::new(w - 94, y, 80, 20), "Remove", false, sel.is_some()) {
            if let Some(i) = sel {
                let _ = std::fs::remove_file(crate::menubar::menu_items_dir().join(&self.items[i]));
                self.item_list.selected = None;
                self.load_menu_items();
            }
        }
        if ui.button(Rect::new(14, y + 30, 160, 20), "Show Folder in Seeker") {
            let d = crate::menubar::menu_items_dir();
            let _ = std::fs::create_dir_all(&d);
            let exe = neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or("neoos9".into());
            let _ = xdg::spawn(&[exe, "seeker".into(), d.to_string_lossy().to_string()], None);
        }
        ui.small(14, ui.h - 10, "Items appear between Seeker and the Control Panels.");
    }
}

impl App for Panel {
    fn ui(&mut self, ui: &mut Ui) {
        if self.picker.as_ref().map(|p| p.0) == Some(ui.win) {
            self.picker_ui(ui);
            return;
        }
        match self.kind {
            Kind::Appearance => self.appearance(ui),
            Kind::DateTime => self.datetime(ui),
            Kind::General => self.general(ui),
            Kind::Keyboard => self.keyboard(ui),
            Kind::Mouse => self.mouse(ui),
            Kind::Monitors => self.monitors(ui),
            Kind::Sound => self.sound(ui),
            Kind::Energy => self.energy(ui),
            Kind::Startup => self.startup(ui),
            Kind::Network => self.network(ui),
            Kind::MenuOptions => self.menu_options(ui),
            Kind::ControlStrip => self.control_strip(ui),
            Kind::Backup => crate::backup::panel(ui),
            Kind::Keychain => self.keychain.ui(ui),
            Kind::DefaultApps => self.default_apps(ui),
            Kind::SoftwareUpdate => self.software_update(ui),
        }
    }


    fn tick(&mut self, cx: &mut Cx) {
        if self.kind == Kind::DateTime {
            cx.redraw(self.win);
            cx.set_timer(1000);
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![
            Menu::new("File", vec![MenuItem::new("file.close", "Close Window").key("W"), MenuItem::sep(), MenuItem::new("app.quit", "Quit").key("Q")]),
            neoui::std_menus::edit(false, false, true),
            Menu::new("Help", vec![MenuItem::new("help.about", &format!("About {}…", self.name))]),
        ]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        let about = catalog::BUILTINS.iter().find(|b| b.name == self.name).map(|b| b.about).unwrap_or("");
        if id == "file.close" {
            self.close(cx, win);
            return;
        }
        crate::apps::common_menu(cx, win, id, self.name, about);
    }

    fn close(&mut self, cx: &mut Cx, win: WinId) {
        if self.picker.as_ref().map(|p| p.0) == Some(win) {
            self.picker = None;
            cx.close(win);
        } else {
            cx.quit();
        }
    }

    fn file_result(&mut self, cx: &mut Cx, tag: &str, path: Option<PathBuf>) {
        let Some(p) = path else { return };
        match tag {
            "wallpaper" => {
                let v = p.display().to_string();
                change_settings(cx, |s| s.set("wallpaper", &v));
            }
            "screenshot-folder" => {
                let v = p.display().to_string();
                change_settings(cx, |s| s.set("screenshot-folder", &v));
            }
            "backup-dest" => {
                let v = p.display().to_string();
                change_settings(cx, |s| s.set("backup-dest", &v));
            }
            "menuitem" => {
                let dir = crate::menubar::menu_items_dir();
                let _ = std::fs::create_dir_all(&dir);
                if let Some(n) = p.file_name() {
                    let _ = std::os::unix::fs::symlink(&p, dir.join(n));
                }
                self.load_menu_items();
            }
            _ => {}
        }
        cx.redraw_all();
    }

    fn text_result(&mut self, cx: &mut Cx, tag: &str, text: Option<String>) {
        if let (Some(t), "cmd") = (text, tag) {
            if !t.trim().is_empty() {
                self.items.push(t.trim().to_string());
                self.save_startup();
            }
        }
        cx.redraw_all();
    }

    fn settings_changed(&mut self, cx: &mut Cx) {
        cx.redraw_all();
        let _ = Settings::load;
    }
}

/// Where another display sits relative to the main one: (setting, label).
pub const ARRANGE: &[(&str, &str)] = &[
    ("right", "Right of the Main Display"),
    ("left", "Left of the Main Display"),
    ("above", "Above the Main Display"),
    ("below", "Below the Main Display"),
    ("mirror", "Same as the Main Display"),
    ("off", "Off"),
];

/// The saved arrangement for an output ("monitor-arrange" = "OUT:how,…").
pub fn arrangement(s: &Settings, out: &str) -> String {
    s.str_or("monitor-arrange", "").split(',').find_map(|p| p.split_once(':').filter(|(o, _)| *o == out).map(|(_, a)| a.to_string())).unwrap_or_else(|| "right".into())
}

fn set_arrangement(s: &Settings, out: &str, how: &str) -> String {
    let mut v: Vec<String> = s.str_or("monitor-arrange", "").split(',').filter(|p| !p.is_empty() && !p.starts_with(&format!("{out}:"))).map(String::from).collect();
    v.push(format!("{out}:{how}"));
    v.join(",")
}

/// The mode and refresh rate chosen for display `out` in Monitors
/// (`monitor-modes` = `OUT:WxH@RATE,…`). Older settings kept one display's
/// mode in `monitor-output`/`monitor-mode`, without a rate.
pub fn saved_mode(s: &Settings, out: &str) -> Option<(String, Option<String>)> {
    let found = s.str_or("monitor-modes", "").split(',').find_map(|p| p.split_once(':').filter(|(o, _)| *o == out).map(|(_, m)| m.to_string()));
    if let Some(m) = found {
        return match m.split_once('@') {
            Some((mode, rate)) => Some((mode.into(), Some(rate.into()).filter(|r: &String| !r.is_empty()))),
            None => Some((m, None)),
        };
    }
    (s.get("monitor-output") == Some(out)).then(|| s.get("monitor-mode").filter(|m| !m.is_empty()).map(|m| (m.to_string(), None))).flatten()
}

pub fn set_saved_mode(s: &Settings, out: &str, mode: &str, rate: Option<&str>) -> String {
    let mut v: Vec<String> = s.str_or("monitor-modes", "").split(',').filter(|p| !p.is_empty() && !p.starts_with(&format!("{out}:"))).map(String::from).collect();
    v.push(match rate {
        Some(r) => format!("{out}:{mode}@{r}"),
        None => format!("{out}:{mode}"),
    });
    v.join(",")
}

/// xrandr arguments that set display `out` to a saved mode, or to its preferred one.
fn mode_args(mode: &Option<(String, Option<String>)>) -> Vec<String> {
    match mode {
        Some((m, r)) => {
            let mut a = vec!["--mode".to_string(), m.clone()];
            if let Some(r) = r {
                a.push("--rate".into());
                a.push(r.clone());
            }
            a
        }
        None => vec!["--auto".into()],
    }
}

/// Set display `out` to its saved mode and rate.
pub fn apply_saved_mode(s: &Settings, out: &str) -> bool {
    let Some(m) = saved_mode(s, out) else { return false };
    let mut args = vec!["--output".to_string(), out.to_string()];
    args.extend(mode_args(&Some(m)));
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    run_cmd("xrandr", &a).is_ok()
}

/// Place display `out` relative to `main` with xrandr, at `mode` (or its preferred mode).
pub fn arrange(out: &str, main: &str, how: &str, mode: Option<(String, Option<String>)>) -> Result<(), String> {
    let rel = match how {
        "left" => "--left-of",
        "above" => "--above",
        "below" => "--below",
        "mirror" => "--same-as",
        "off" => return run_cmd("xrandr", &["--output", out, "--off"]),
        _ => "--right-of",
    };
    let mut args = vec!["--output".to_string(), out.to_string()];
    args.extend(mode_args(&mode));
    args.push(rel.into());
    args.push(main.into());
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    match run_cmd("xrandr", &a) {
        // A saved mode the display no longer offers: fall back to its preferred one.
        Err(_) if mode.is_some() => run_cmd("xrandr", &["--output", out, "--auto", rel, main]),
        r => r,
    }
}
