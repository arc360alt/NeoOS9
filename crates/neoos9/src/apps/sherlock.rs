//! Sherlock: find files by name or by what's in them, anywhere on the
//! computer, or hand the search to the Internet. Also the file search
//! engine Quick Find uses.

use super::{common_menu, file_menu_close_quit, help_menu};
use neoui::{App, Cx, Key, ListRow, ListState, Menu, TextBuf, Ui, WinId, WindowSpec};
use platinum::{font, icons, Image, Rect, BLACK};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Folders never worth searching.
fn skip_dir(p: &Path) -> bool {
    let s = p.to_string_lossy();
    ["/proc", "/sys", "/dev", "/run", "/tmp", "/var/cache", "/var/tmp", "/lost+found"].iter().any(|d| s == *d)
        || p.file_name().map(|n| {
            let n = n.to_string_lossy();
            n == "node_modules" || n == ".cache" || n == ".git" || n == "target" || n == ".cargo" || n == ".rustup"
        }).unwrap_or(false)
}

/// What to look for.
#[derive(Clone)]
pub struct Query {
    pub text: String,
    pub contents: bool,
    pub hidden: bool,
    pub max: usize,
    pub max_depth: usize,
}

/// True when a (small, text) file contains `needle` (lowercase).
fn file_contains(p: &Path, needle: &str) -> bool {
    let Ok(meta) = std::fs::metadata(p) else { return false };
    if meta.len() > 8 * 1024 * 1024 {
        return false;
    }
    let Ok(bytes) = std::fs::read(p) else { return false };
    if bytes.iter().take(2048).any(|&b| b == 0) {
        return false;
    }
    String::from_utf8_lossy(&bytes).to_lowercase().contains(needle)
}

/// Walk `roots` breadth-first, calling `found` for each match. Stops when
/// `stop` is set or `max` matches were found.
pub fn search(roots: &[PathBuf], q: &Query, stop: &AtomicBool, mut found: impl FnMut(PathBuf)) {
    let needle = q.text.to_lowercase();
    if needle.is_empty() {
        return;
    }
    let words: Vec<&str> = needle.split_whitespace().collect();
    let mut n = 0;
    let mut queue: std::collections::VecDeque<(PathBuf, usize)> = roots.iter().map(|r| (r.clone(), 0)).collect();
    let mut seen = std::collections::HashSet::new();
    while let Some((dir, depth)) = queue.pop_front() {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') && !q.hidden {
                continue;
            }
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            let lname = name.to_lowercase();
            let hit = if q.contents { ft.is_file() && file_contains(&p, &needle) } else { words.iter().all(|w| lname.contains(w)) };
            if hit {
                found(p.clone());
                n += 1;
                if n >= q.max {
                    return;
                }
            }
            if ft.is_dir() && !ft.is_symlink() && depth < q.max_depth && !skip_dir(&p) {
                // Bind mounts and the like: each real folder once.
                if let Ok(m) = std::fs::metadata(&p) {
                    use std::os::unix::fs::MetadataExt;
                    if !seen.insert((m.dev(), m.ino())) {
                        continue;
                    }
                }
                queue.push_back((p, depth + 1));
            }
        }
    }
}

/// A file's small icon, by kind.
pub fn small_icon(p: &Path) -> Image {
    if p.is_dir() {
        return icons::icon_or_doc("folder", 16);
    }
    if p.extension().and_then(|e| e.to_str()) == Some("desktop") {
        if let Some(e) = neoui::xdg::DesktopEntry::parse(p, &p.file_name().unwrap_or_default().to_string_lossy()) {
            if let Some(i) = neoui::xdg::find_icon(&e.icon, 16) {
                return i;
            }
        }
    }
    icons::icon_or_doc(neoui::xdg::file_kind(p).1, 16)
}

/// Open the parent folder in Seeker.
pub fn reveal(p: &Path) {
    let exe = neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "neoos9".into());
    if let Some(d) = p.parent() {
        let _ = neoui::xdg::spawn(&[exe, "seeker".into(), d.to_string_lossy().to_string()], None);
    }
}

const PLACES: [&str; 5] = ["Home", "This Computer", "Desktop", "Documents", "Other Folder…"];

struct Shared {
    results: Vec<PathBuf>,
    busy: bool,
}

pub struct Sherlock {
    win: WinId,
    text: TextBuf,
    mode: usize,
    place: usize,
    other: Option<PathBuf>,
    list: ListState,
    sh: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    gen: Arc<AtomicU64>,
    focused: bool,
    icon_cache: Vec<Image>,
    icon_n: usize,
}

pub fn run(args: Vec<String>) {
    let q = args.join(" ");
    neoui::run("Sherlock", "NeoOS9-Sherlock", icons::icon("app-bloodhound", 32), move |cx| {
        let win = cx.open_window(WindowSpec::new("Sherlock", 560, 440).min(420, 300).at(160, 90));
        let mut s = Sherlock {
            win,
            text: TextBuf::new(&q),
            mode: 0,
            place: 0,
            other: None,
            list: ListState::default(),
            sh: Arc::new(Mutex::new(Shared { results: vec![], busy: false })),
            stop: Arc::new(AtomicBool::new(false)),
            gen: Arc::new(AtomicU64::new(0)),
            focused: false,
            icon_cache: vec![],
            icon_n: 0,
        };
        if !q.is_empty() {
            s.find(cx);
        }
        s
    });
}

impl Sherlock {
    fn roots(&self) -> Vec<PathBuf> {
        let home = platinum::theme::home();
        match self.place {
            0 => vec![home],
            1 => vec![PathBuf::from("/")],
            2 => vec![home.join("Desktop")],
            3 => vec![home.join("Documents")],
            _ => self.other.clone().into_iter().collect(),
        }
    }

    fn find(&mut self, cx: &Cx) {
        let text = self.text.text.trim().to_string();
        if text.is_empty() {
            return;
        }
        if self.mode == 2 {
            // The Internet channel: the web browser does the searching.
            let q: String = text.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
            let _ = neoui::xdg::spawn(&crate::catalog::argv("browser").into_iter().chain([format!("https://duckduckgo.com/?q={q}")]).collect::<Vec<_>>(), None);
            return;
        }
        self.stop.store(true, Ordering::Relaxed);
        let stop = Arc::new(AtomicBool::new(false));
        self.stop = stop.clone();
        {
            let mut s = self.sh.lock().unwrap();
            s.results.clear();
            s.busy = true;
        }
        self.list = ListState::default();
        self.icon_cache.clear();
        self.icon_n = 0;
        let g = self.gen.fetch_add(1, Ordering::Relaxed) + 1;
        let gen = self.gen.clone();
        let q = Query { text, contents: self.mode == 1, hidden: false, max: 5000, max_depth: 64 };
        let roots = self.roots();
        let sh = self.sh.clone();
        let waker = cx.waker(self.win);
        std::thread::spawn(move || {
            let mut last = std::time::Instant::now();
            search(&roots, &q, &stop, |p| {
                if gen.load(Ordering::Relaxed) != g {
                    return;
                }
                sh.lock().unwrap().results.push(p);
                if last.elapsed().as_millis() > 150 {
                    last = std::time::Instant::now();
                    waker.wake();
                }
            });
            if gen.load(Ordering::Relaxed) == g {
                sh.lock().unwrap().busy = false;
            }
            waker.wake();
        });
    }
}

impl App for Sherlock {
    fn ui(&mut self, ui: &mut Ui) {
        let w = ui.w;
        let h = ui.h;
        if let Some(i) = icons::icon("app-bloodhound", 32) {
            ui.image(&i, 14, 12);
        }
        let modes = ["names contain", "contents contain", "the Internet has"].map(String::from);
        ui.label(56, 26, "Find items whose");
        ui.popup(Rect::new(180, 11, 150, 20), &modes, &mut self.mode);
        let fr = Rect::new(340, 10, w - 356, 22);
        if !self.focused {
            ui.focus_field(fr);
            self.focused = true;
        }
        let mut go = ui.text_field(fr, &mut self.text).enter;
        if self.mode != 2 {
            ui.label(56, 56, "Search in:");
            let places: Vec<String> = PLACES.iter().map(|p| {
                if *p == "Other Folder…" {
                    self.other.as_ref().and_then(|o| o.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string())
                } else {
                    p.to_string()
                }
            }).collect();
            let before = self.place;
            if ui.popup(Rect::new(140, 41, 180, 20), &places, &mut self.place) && self.place == 4 {
                self.place = before;
                let win = self.win;
                ui.cx.ask_folder(Some(win), "place", None);
            }
        }
        let busy = self.sh.lock().unwrap().busy;
        if ui.button_ex(Rect::new(w - 100, 40, 84, 20), if busy { "Stop" } else { "Find" }, true, !self.text.text.trim().is_empty()) || ui.key(Key::Enter) {
            if busy {
                self.stop.store(true, Ordering::Relaxed);
                self.sh.lock().unwrap().busy = false;
            } else {
                go = true;
            }
        }
        if go && !busy {
            let cx = &*ui.cx;
            self.find(cx);
        }
        // Results.
        let results = self.sh.lock().unwrap().results.clone();
        while self.icon_n < results.len() {
            self.icon_cache.push(small_icon(&results[self.icon_n]));
            self.icon_n += 1;
        }
        let names: Vec<String> = results.iter().map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string())).collect();
        let rows: Vec<ListRow> = names.iter().zip(&self.icon_cache).map(|(t, i)| ListRow { text: t, icon: Some(i), enabled: true }).collect();
        let lr = Rect::new(14, 72, w - 28, h - 142);
        let resp = ui.list(lr, &rows, &mut self.list);
        if let Some(i) = resp.activated {
            if let Some(p) = results.get(i) {
                neoui::xdg::open_file(p);
            }
        }
        let sel = self.list.selected.and_then(|i| results.get(i)).cloned();
        // Where the selected item is.
        let by = h - 30;
        if let Some(p) = &sel {
            ui.small(14, h - 50, &font::views().truncate_middle(&p.display().to_string(), w - 28));
        }
        let status = if busy { format!("Searching… {} found", results.len()) } else if results.is_empty() { String::new() } else { format!("{} item{} found", results.len(), if results.len() == 1 { "" } else { "s" }) };
        ui.small(14, h - 14, &status);
        if busy {
            ui.cx.redraw_in(self.win, 300);
        }
        if ui.button_ex(Rect::new(w - 206, by, 90, 20), "Open", false, sel.is_some()) {
            if let Some(p) = &sel {
                neoui::xdg::open_file(p);
            }
        }
        if ui.button_ex(Rect::new(w - 108, by, 94, 20), "Show Folder", false, sel.is_some()) {
            if let Some(p) = &sel {
                reveal(p);
            }
        }
        let _ = BLACK;
    }

    fn file_result(&mut self, _cx: &mut Cx, tag: &str, path: Option<PathBuf>) {
        if tag == "place" {
            if let Some(p) = path {
                self.other = Some(p);
                self.place = 4;
            }
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![file_menu_close_quit(), neoui::std_menus::edit(false, false, true), help_menu("Sherlock")]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        common_menu(cx, win, id, "Sherlock", "Find files on your computer by name or contents, or search the Internet.");
    }

    fn close(&mut self, cx: &mut Cx, _win: WinId) {
        self.stop.store(true, Ordering::Relaxed);
        cx.quit();
    }
}
