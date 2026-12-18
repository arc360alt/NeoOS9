//! Software Catalog: find, install, update and remove applications from
//! Flathub (through Flatpak, installed for you alone, no password).
//! Featured picks, search, what's installed and what can be updated.

use super::{common_menu, file_menu_close_quit, help_menu};
use neoui::{App, Cx, ListRow, ListState, Menu, TextBuf, Ui, WinId, WindowSpec};
use platinum::{font, gray, icons, Image, Rect, BLACK};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

const FLATHUB: &str = "https://dl.flathub.org/repo/flathub.flatpakrepo";

/// Hand-picked favourites: (category, app id, name, blurb).
const FEATURED: &[(&str, &str, &str, &str)] = &[
    ("Internet", "org.mozilla.firefox", "Firefox", "The free, private web browser."),
    ("Internet", "com.google.Chrome", "Google Chrome", "Google's web browser."),
    ("Internet", "org.mozilla.Thunderbird", "Thunderbird", "Email, calendars and news."),
    ("Internet", "com.discordapp.Discord", "Discord", "Voice, video and text chat."),
    ("Internet", "org.telegram.desktop", "Telegram", "Fast, secure messaging."),
    ("Internet", "com.transmissionbt.Transmission", "Transmission", "A simple BitTorrent client."),
    ("Media", "org.videolan.VLC", "VLC", "Plays almost any movie or song."),
    ("Media", "com.spotify.Client", "Spotify", "Music for everyone."),
    ("Media", "com.obsproject.Studio", "OBS Studio", "Record and stream your screen."),
    ("Media", "org.audacityteam.Audacity", "Audacity", "Record and edit sound."),
    ("Media", "org.kde.kdenlive", "Kdenlive", "Edit movies."),
    ("Media", "io.github.celluloid_player.Celluloid", "Celluloid", "A simple movie player."),
    ("Graphics", "org.gimp.GIMP", "GIMP", "Edit photos and pictures."),
    ("Graphics", "org.inkscape.Inkscape", "Inkscape", "Vector drawing and illustration."),
    ("Graphics", "org.kde.krita", "Krita", "Digital painting."),
    ("Graphics", "org.blender.Blender", "Blender", "3D modelling and animation."),
    ("Office", "org.libreoffice.LibreOffice", "LibreOffice", "Documents, spreadsheets and slides."),
    ("Office", "org.onlyoffice.desktopeditors", "ONLYOFFICE", "Office documents, Microsoft-compatible."),
    ("Office", "md.obsidian.Obsidian", "Obsidian", "Notes that link together."),
    ("Office", "org.gnome.Calculator", "Calculator", "A scientific calculator."),
    ("Games", "com.valvesoftware.Steam", "Steam", "Thousands of games."),
    ("Games", "org.prismlauncher.PrismLauncher", "Prism Launcher", "Minecraft, with mods."),
    ("Games", "com.heroicgameslauncher.hgl", "Heroic", "Epic, GOG and Amazon games."),
    ("Games", "net.lutris.Lutris", "Lutris", "Play games from everywhere."),
    ("Utilities", "com.usebottles.bottles", "Bottles", "Run Windows programs."),
    ("Utilities", "com.github.tchx84.Flatseal", "Flatseal", "Manage what apps may access."),
    ("Utilities", "org.gnome.Boxes", "Boxes", "Run other systems in windows."),
    ("Developer", "com.visualstudio.code", "Visual Studio Code", "A code editor."),
    ("Developer", "org.gnome.Builder", "Builder", "An IDE for GNOME apps."),
];

#[derive(Clone, Default)]
struct AppInfo {
    id: String,
    name: String,
    desc: String,
    version: String,
}

#[derive(Default)]
struct St {
    ready: bool,
    installed: Vec<AppInfo>,
    updates: Vec<AppInfo>,
    results: Vec<AppInfo>,
    searching: bool,
    /// The running job (e.g. "Installing GIMP…") and the last outcome.
    job: Option<String>,
    status: String,
}

pub struct Store {
    win: WinId,
    tab: usize,
    st: Arc<Mutex<St>>,
    query: TextBuf,
    list: ListState,
    icon_cache: HashMap<String, Option<Image>>,
    scroll: i32,
    blank: Image,
    search_focused: bool,
}

fn flatpak(args: &[&str]) -> Option<String> {
    let o = Command::new("flatpak").args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).to_string())
}

fn parse_cols(text: &str, cols: usize) -> Vec<Vec<String>> {
    text.lines().map(|l| l.split('\t').map(|s| s.trim().to_string()).collect::<Vec<_>>()).filter(|f: &Vec<String>| f.len() >= cols && !f[0].is_empty()).collect()
}

fn installed() -> Vec<AppInfo> {
    let t = flatpak(&["list", "--app", "--columns=application,name,version"]).unwrap_or_default();
    let mut v: Vec<AppInfo> = parse_cols(&t, 2).into_iter().map(|f| AppInfo { id: f[0].clone(), name: f[1].clone(), version: f.get(2).cloned().unwrap_or_default(), desc: String::new() }).collect();
    v.sort_by_key(|a| a.name.to_lowercase());
    v.dedup_by(|a, b| a.id == b.id);
    v
}

fn updates() -> Vec<AppInfo> {
    let mut v = vec![];
    for inst in ["--user", "--system"] {
        let t = flatpak(&["remote-ls", inst, "--updates", "--app", "--columns=application,name,version"]).unwrap_or_default();
        v.extend(parse_cols(&t, 2).into_iter().map(|f| AppInfo { id: f[0].clone(), name: f[1].clone(), version: f.get(2).cloned().unwrap_or_default(), desc: String::new() }));
    }
    v.dedup_by(|a, b| a.id == b.id);
    v
}

fn search(q: &str) -> Vec<AppInfo> {
    let t = flatpak(&["search", "--columns=application,name,description,version", q]).unwrap_or_default();
    parse_cols(&t, 3).into_iter().map(|f| AppInfo { id: f[0].clone(), name: f[1].clone(), desc: f[2].clone(), version: f.get(3).cloned().unwrap_or_default() }).take(200).collect()
}

/// Flathub's icon for an app (from the downloaded catalogue).
fn app_icon(id: &str) -> Option<Image> {
    let home = platinum::theme::home();
    let arch = std::env::consts::ARCH;
    for base in [home.join(".local/share/flatpak/appstream/flathub"), PathBuf::from("/var/lib/flatpak/appstream/flathub")] {
        for size in ["64x64", "128x128"] {
            let p = base.join(arch).join("active/icons").join(size).join(format!("{id}.png"));
            if let Some(i) = Image::load_png(&p) {
                return Some(i.resized(32, 32));
            }
        }
    }
    // Installed apps: their own icon.
    neoui::xdg::find_icon(id, 32)
}

pub fn run() {
    neoui::run("Software Catalog", "NeoOS9-Software", icons::icon("channel-shopping", 32), |cx| {
        let win = cx.open_window(WindowSpec::new("Software Catalog", 700, 520).min(560, 400).at(130, 70));
        let s = Store { win, tab: 0, st: Arc::new(Mutex::new(St::default())), query: TextBuf::new(""), list: ListState::default(), icon_cache: HashMap::new(), scroll: 0, blank: icons::icon_or_doc("application", 32), search_focused: false };
        if neoui::xdg::which("flatpak").is_some() {
            let st = s.st.clone();
            let waker = cx.waker(win);
            std::thread::spawn(move || {
                // Flathub for this user, and its catalogue (names, icons).
                let _ = Command::new("flatpak").args(["remote-add", "--user", "--if-not-exists", "flathub", FLATHUB]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
                let i = installed();
                {
                    let mut s = st.lock().unwrap();
                    s.installed = i;
                    s.ready = true;
                }
                waker.wake();
                let _ = Command::new("flatpak").args(["update", "--user", "--appstream", "flathub"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
                let u = updates();
                st.lock().unwrap().updates = u;
                waker.wake();
            });
        }
        s
    });
}

impl Store {
    fn icon(&mut self, id: &str) -> Image {
        self.icon_cache.entry(id.to_string()).or_insert_with(|| app_icon(id)).clone().unwrap_or_else(|| self.blank.clone())
    }

    /// Run a flatpak job in the background, then refresh the lists.
    fn job(&self, cx: &Cx, what: String, args: Vec<String>) {
        {
            let mut s = self.st.lock().unwrap();
            if s.job.is_some() {
                return;
            }
            s.job = Some(what.clone());
            s.status.clear();
        }
        let st = self.st.clone();
        let waker = cx.waker(self.win);
        std::thread::spawn(move || {
            let o = Command::new("flatpak").args(&args).stdin(Stdio::null()).output();
            let status = match o {
                Ok(o) if o.status.success() => format!("{} — done.", what.trim_end_matches('…')),
                Ok(o) => {
                    let e = String::from_utf8_lossy(&o.stderr).to_string();
                    format!("{} — failed: {}", what.trim_end_matches('…'), e.lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("unknown error"))
                }
                Err(e) => e.to_string(),
            };
            let (i, u) = (installed(), updates());
            let mut s = st.lock().unwrap();
            s.installed = i;
            s.updates = u;
            s.job = None;
            s.status = status;
            drop(s);
            waker.wake();
        });
    }

    fn install(&self, cx: &Cx, id: &str, name: &str) {
        self.job(cx, format!("Installing {name}…"), vec!["install".into(), "-y".into(), "--user".into(), "--noninteractive".into(), "flathub".into(), id.into()]);
    }

    fn remove(&self, cx: &Cx, id: &str, name: &str) {
        self.job(cx, format!("Removing {name}…"), vec!["uninstall".into(), "-y".into(), "--noninteractive".into(), id.into()]);
    }

    fn open(id: &str) {
        let _ = neoui::xdg::spawn(&["flatpak".into(), "run".into(), id.into()], None);
    }

    /// Install / Open / Remove buttons for one app at (x, y).
    fn actions(&mut self, ui: &mut Ui, x: i32, y: i32, id: &str, name: &str, with_remove: bool) {
        let (is_inst, busy) = {
            let s = self.st.lock().unwrap();
            (s.installed.iter().any(|a| a.id == id), s.job.clone())
        };
        let idle = busy.is_none();
        if is_inst {
            if ui.button_ex(Rect::new(x, y, 70, 20), "Open", true, true) {
                Store::open(id);
            }
            if with_remove && ui.button_ex(Rect::new(x + 78, y, 76, 20), "Remove", false, idle) {
                let cx = &*ui.cx;
                self.remove(cx, id, name);
            }
        } else {
            let working = busy.as_deref().map(|b| b.contains(name)).unwrap_or(false);
            if ui.button_ex(Rect::new(x, y, 70, 20), if working { "Working…" } else { "Install" }, false, idle) {
                let cx = &*ui.cx;
                self.install(cx, id, name);
            }
        }
    }

    fn featured(&mut self, ui: &mut Ui, area: Rect) {
        let cols = ((area.w - 10) / 210).max(1);
        let cw = (area.w - 10) / cols;
        let card_h = 64;
        // Lay out by category.
        let mut items: Vec<(i32, i32, Option<&str>, Option<usize>)> = vec![];
        let (mut y, mut col) = (0, 0);
        let mut last_cat = "";
        for (i, f) in FEATURED.iter().enumerate() {
            if f.0 != last_cat {
                if col != 0 {
                    y += card_h;
                    col = 0;
                }
                items.push((0, y, Some(f.0), None));
                y += 24;
                last_cat = f.0;
            }
            items.push((col * cw, y, None, Some(i)));
            col += 1;
            if col == cols {
                col = 0;
                y += card_h;
            }
        }
        let total = y + if col > 0 { card_h } else { 0 };
        let max = (total - area.h).max(0);
        self.scroll = (self.scroll + ui.take_scroll(area) * 24).clamp(0, max);
        ui.c.push_clip(area);
        for (x, yy, cat, idx) in items {
            let (x, yy) = (area.x + 6 + x, area.y + yy - self.scroll);
            if yy > area.bottom() || yy + card_h < area.y {
                continue;
            }
            if let Some(c) = cat {
                font::sized(font::Face::SansBold, 14).draw(ui.c, x, yy + 18, c, BLACK);
                ui.c.hline(x, area.right() - 10, yy + 22, gray(0xA));
                continue;
            }
            let Some(i) = idx else { continue };
            let (_, id, name, blurb) = FEATURED[i];
            let ic = self.icon(id);
            ui.c.image(&ic, x + 4, yy + 6);
            font::system().draw(ui.c, x + 44, yy + 18, &font::system().truncate(name, cw - 50), BLACK);
            font::views().draw(ui.c, x + 44, yy + 32, &font::views().truncate(blurb, cw - 50), gray(4));
            self.actions(ui, x + 44, yy + 38, id, name, false);
        }
        ui.c.pop();
        if max > 0 {
            let mut v = self.scroll;
            if ui.scrollbar(Rect::new(area.right() - 16, area.y, 16, area.h), true, &mut v, max, area.h, 24) {
                self.scroll = v;
            }
        }
    }

    /// A list of apps with a detail panel for the selected one.
    fn app_list(&mut self, ui: &mut Ui, area: Rect, apps: &[AppInfo], empty: &str) {
        let lw = area.w * 3 / 5;
        let texts: Vec<String> = apps.iter().map(|a| if a.version.is_empty() { a.name.clone() } else { format!("{}  ({})", a.name, a.version) }).collect();
        let ics: Vec<Image> = apps.iter().take(400).map(|a| self.icon(&a.id).resized(16, 16)).collect();
        let rows: Vec<ListRow> = texts.iter().zip(&ics).map(|(t, i)| ListRow { text: t, icon: Some(i), enabled: true }).collect();
        ui.list(Rect::new(area.x, area.y, lw, area.h), &rows, &mut self.list);
        if apps.is_empty() {
            ui.small(area.x + 12, area.y + 22, empty);
        }
        let Some(a) = self.list.selected.and_then(|i| apps.get(i)).cloned() else { return };
        let x = area.x + lw + 14;
        let ic = self.icon(&a.id);
        ui.c.image_scaled(&ic, Rect::new(x, area.y, 64, 64));
        let tw = area.right() - x;
        font::sized(font::Face::SansBold, 16).draw(ui.c, x, area.y + 86, &font::system().truncate(&a.name, tw), BLACK);
        let mut y = area.y + 104;
        for l in font::views().wrap(&a.desc, tw).into_iter().take(6) {
            ui.small(x, y, &l);
            y += 13;
        }
        ui.small(x, y + 6, &font::views().truncate(&a.id, tw));
        if !a.version.is_empty() {
            ui.small(x, y + 20, &format!("Version {}", a.version));
        }
        self.actions(ui, x, y + 34, &a.id, &a.name, true);
    }
}

impl App for Store {
    fn ui(&mut self, ui: &mut Ui) {
        let (w, h) = (ui.w, ui.h);
        if neoui::xdg::which("flatpak").is_none() {
            if let Some(i) = icons::icon("channel-shopping", 32) {
                ui.image(&i, 16, 16);
            }
            ui.label_bold(60, 30, "Software Catalog needs Flatpak");
            ui.small(60, 48, "Install the flatpak package (or run ./install.sh again),");
            ui.small(60, 61, "then open Software Catalog to browse thousands of apps.");
            return;
        }
        let (n_upd, job, status, ready, searching) = {
            let s = self.st.lock().unwrap();
            (s.updates.len(), s.job.clone(), s.status.clone(), s.ready, s.searching)
        };
        let upd_label = if n_upd > 0 { format!("Updates ({n_upd})") } else { "Updates".into() };
        let before = self.tab;
        let pane = ui.tabs(Rect::new(10, 10, w - 20, h - 46), &["Featured", "Search", "Installed", &upd_label], &mut self.tab);
        if self.tab != before {
            self.list = ListState::default();
            self.search_focused = false;
        }
        let inner = pane.inset(10);
        match self.tab {
            0 => self.featured(ui, inner),
            1 => {
                let fr = Rect::new(inner.x, inner.y, inner.w - 100, 22);
                if !self.search_focused && !ui.mouse_down() {
                    ui.focus_field(fr);
                    self.search_focused = true;
                }
                let enter = ui.text_field(fr, &mut self.query).enter;
                if (ui.button_ex(Rect::new(inner.right() - 90, inner.y + 1, 90, 20), "Search", true, !searching) || enter) && !self.query.text.trim().is_empty() {
                    let q = self.query.text.trim().to_string();
                    self.st.lock().unwrap().searching = true;
                    self.list = ListState::default();
                    let st = self.st.clone();
                    let waker = ui.cx.waker(self.win);
                    std::thread::spawn(move || {
                        let r = search(&q);
                        let mut s = st.lock().unwrap();
                        s.results = r;
                        s.searching = false;
                        drop(s);
                        waker.wake();
                    });
                }
                let results = self.st.lock().unwrap().results.clone();
                let empty = if searching { "Searching Flathub…" } else { "Type what you're looking for, then click Search." };
                self.app_list(ui, Rect::new(inner.x, inner.y + 32, inner.w, inner.h - 32), &results, empty);
            }
            2 => {
                let apps = self.st.lock().unwrap().installed.clone();
                self.app_list(ui, inner, &apps, if ready { "No Flatpak apps are installed yet." } else { "Loading…" });
            }
            _ => {
                let apps = self.st.lock().unwrap().updates.clone();
                let busy = job.is_some();
                if ui.button_ex(Rect::new(inner.right() - 110, inner.y, 110, 20), "Update All", true, !busy && !apps.is_empty()) {
                    let cx = &*ui.cx;
                    self.job(cx, "Updating all apps…".into(), vec!["update".into(), "-y".into(), "--noninteractive".into()]);
                }
                ui.label_bold(inner.x, inner.y + 15, if apps.is_empty() { "Everything is up to date." } else { "Updates are available:" });
                self.app_list(ui, Rect::new(inner.x, inner.y + 30, inner.w, inner.h - 30), &apps, "");
            }
        }
        // The status line.
        let sy = h - 24;
        if let Some(j) = &job {
            let t = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) / 120 % 20) as f32 / 20.0;
            ui.progress(w - 180, sy - 4, 164, t);
            ui.small(14, sy + 8, j);
            ui.cx.redraw_in(self.win, 120);
        } else {
            ui.small(14, sy + 8, &font::views().truncate(&status, w - 30));
        }
        if searching || !ready {
            ui.cx.redraw_in(self.win, 300);
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![file_menu_close_quit(), neoui::std_menus::edit(false, false, true), help_menu("Software Catalog")]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        common_menu(cx, win, id, "Software Catalog", "Install apps from Flathub. Apps are installed just for you, without a password.");
    }
}
