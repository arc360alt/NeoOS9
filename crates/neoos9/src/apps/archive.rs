//! Archive Utility: look inside archives (zip, tar.gz/xz/zst/bz2, 7z, rar,
//! iso…) and expand them, or compress files and folders into one. Uses
//! bsdtar (libarchive), which reads and writes all of these.
//!
//! `neoos9 archive`               a window to open or create archives
//! `neoos9 archive FILE`          show an archive's contents
//! `neoos9 archive --expand F…`   expand next to the archive(s), then quit
//! `neoos9 archive --compress F…` ask for a name and format, then compress

use super::{common_menu, file_menu_close_quit, help_menu};
use neoui::{App, Cx, ListRow, ListState, Menu, TextBuf, Ui, WinId, WinKind, WindowSpec};
use platinum::{font, icons, Rect};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

const EXTS: [&str; 18] = [".zip", ".tar", ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.bz2", ".tbz2", ".tar.zst", ".tzst", ".7z", ".rar", ".gz", ".xz", ".bz2", ".iso", ".cpio", ".jar"];

pub fn is_archive(p: &Path) -> bool {
    let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    p.is_file() && EXTS.iter().any(|e| n.ends_with(e))
}

/// The name without its archive extension ("photos.tar.gz" → "photos").
fn stem(p: &Path) -> String {
    let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let l = n.to_lowercase();
    let cut = EXTS.iter().filter(|e| l.ends_with(*e)).map(|e| e.len()).max().unwrap_or(0);
    n[..n.len() - cut].to_string()
}

fn tool() -> Option<&'static str> {
    neoui::xdg::which("bsdtar").map(|_| "bsdtar")
}

/// A free name in `dir` ("name", "name 2", …).
fn free_name(dir: &Path, base: &str, ext: &str) -> PathBuf {
    let mut p = dir.join(format!("{base}{ext}"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{base} {n}{ext}"));
        n += 1;
    }
    p
}

/// Expand `archive` into a new folder beside it (or `into`). A single
/// top-level folder inside isn't nested in another.
pub fn expand(archive: &Path, into: Option<&Path>) -> Result<PathBuf, String> {
    let t = tool().ok_or("Archive Utility needs bsdtar (the libarchive package).")?;
    let dir = into.map(Path::to_path_buf).or_else(|| archive.parent().map(Path::to_path_buf)).ok_or("No folder")?;
    let tmp = free_name(&dir, &format!(".{}-expanding", stem(archive)), "");
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let out = Command::new(t).arg("-xf").arg(archive).arg("-C").arg(&tmp).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("The archive couldn't be expanded.").replace("bsdtar: ", ""));
    }
    let entries: Vec<PathBuf> = std::fs::read_dir(&tmp).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    let dest = if entries.len() == 1 {
        let only = &entries[0];
        let name = only.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let (base, ext) = if only.is_dir() { (name.clone(), String::new()) } else {
            match name.rfind('.') { Some(i) if i > 0 => (name[..i].to_string(), name[i..].to_string()), _ => (name.clone(), String::new()) }
        };
        let d = free_name(&dir, &base, &ext);
        std::fs::rename(only, &d).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir(&tmp);
        d
    } else {
        let d = free_name(&dir, &stem(archive), "");
        std::fs::rename(&tmp, &d).map_err(|e| e.to_string())?;
        d
    };
    Ok(dest)
}

pub const FORMATS: [(&str, &str); 5] = [("ZIP", ".zip"), ("TAR + gzip", ".tar.gz"), ("TAR + xz (smaller)", ".tar.xz"), ("TAR + zstd (fast)", ".tar.zst"), ("7-Zip", ".7z")];

/// Compress `files` (all in one folder) into `out`; the format follows the
/// extension.
pub fn compress(files: &[PathBuf], out: &Path) -> Result<(), String> {
    let t = tool().ok_or("Archive Utility needs bsdtar (the libarchive package).")?;
    let dir = files.first().and_then(|f| f.parent()).ok_or("Nothing to compress")?;
    let names: Vec<String> = files.iter().filter_map(|f| f.file_name().map(|n| n.to_string_lossy().to_string())).collect();
    let o = Command::new(t).arg("-a").arg("-cf").arg(out).arg("-C").arg(dir).arg("--").args(&names).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(())
    } else {
        let _ = std::fs::remove_file(out);
        Err(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("The archive couldn't be made.").replace("bsdtar: ", ""))
    }
}

struct Entry {
    line: String,
    dir: bool,
}

/// The table of contents: (path, size, is_dir).
fn list(archive: &Path) -> Result<Vec<Entry>, String> {
    let t = tool().ok_or("Archive Utility needs bsdtar (the libarchive package).")?;
    let o = Command::new(t).arg("-tvf").arg(archive).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("Not an archive Archive Utility can read.").replace("bsdtar: ", ""));
    }
    Ok(String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| {
            // "-rw-r--r--  0 user group  1234 Jan  1 12:00 path/name"
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 9 {
                return None;
            }
            let size: u64 = f[4].parse().unwrap_or(0);
            let path = f[8..].join(" ");
            let dir = l.starts_with('d') || path.ends_with('/');
            let depth = path.trim_end_matches('/').matches('/').count();
            let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or(&path).to_string();
            let size_s = if dir { String::new() } else { format!("   {}", human(size)) };
            Some(Entry { line: format!("{}{name}{size_s}", "    ".repeat(depth)), dir })
        })
        .collect())
}

fn human(n: u64) -> String {
    if n < 1024 { format!("{n} B") } else if n < 1 << 20 { format!("{:.1} KB", n as f64 / 1024.0) } else if n < 1 << 30 { format!("{:.1} MB", n as f64 / 1048576.0) } else { format!("{:.2} GB", n as f64 / 1073741824.0) }
}

enum Mode {
    Start,
    View { path: PathBuf, entries: Result<Vec<Entry>, String>, list: ListState },
    Compress { files: Vec<PathBuf>, name: TextBuf, fmt: usize },
}

pub struct Archiver {
    win: WinId,
    mode: Mode,
    /// A background job: (what it's doing, result when done).
    job: Arc<Mutex<Option<(String, Option<Result<PathBuf, String>>)>>>,
    folder_icon: platinum::Image,
    file_icon: platinum::Image,
}

pub fn run(args: Vec<String>) {
    let expand_only = args.first().map(|a| a == "--expand").unwrap_or(false);
    let compress_mode = args.first().map(|a| a == "--compress").unwrap_or(false);
    let files: Vec<PathBuf> = args.iter().filter(|a| !a.starts_with("--")).map(PathBuf::from).collect();
    if expand_only {
        // Expand each, quietly; open the result in Seeker; alert on errors.
        let mut errs = vec![];
        for f in &files {
            match expand(f, None) {
                Ok(d) => crate::apps::sherlock::reveal(&d),
                Err(e) => errs.push(format!("{}: {e}", f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())),
            }
        }
        if errs.is_empty() {
            return;
        }
        neoui::run("Archive Utility", "NeoOS9-Archive", icons::icon("zip", 32), move |cx| {
            let win = cx.open_window(WindowSpec::new("Archive Utility", 10, 10).kind(WinKind::Dialog).at(-100, -100));
            cx.alert(None, "done", "stop", "Some archives couldn't be expanded.", &errs.join("\n"), &["OK"]);
            Archiver { win, mode: Mode::Start, job: Arc::new(Mutex::new(None)), folder_icon: icons::icon_or_doc("folder", 16), file_icon: icons::icon_or_doc("document", 16) }
        });
        return;
    }
    neoui::run("Archive Utility", "NeoOS9-Archive", icons::icon("zip", 32), move |cx| {
        let (mode, w, h) = if compress_mode && !files.is_empty() {
            let base = if files.len() == 1 { files[0].file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default() } else { "Archive".into() };
            (Mode::Compress { files: files.clone(), name: TextBuf::new(&base), fmt: 0 }, 400, 170)
        } else if let Some(f) = files.first() {
            (Mode::View { path: f.clone(), entries: list(f), list: ListState::default() }, 480, 420)
        } else {
            (Mode::Start, 360, 150)
        };
        let title = match &mode {
            Mode::View { path, .. } => path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
            _ => "Archive Utility".into(),
        };
        let win = cx.open_window(WindowSpec::new(&title, w, h).min(320, 140).at(200, 120));
        Archiver { win, mode, job: Arc::new(Mutex::new(None)), folder_icon: icons::icon_or_doc("folder", 16), file_icon: icons::icon_or_doc("document", 16) }
    });
}

impl Archiver {
    fn start(&mut self, cx: &Cx, what: &str, f: impl FnOnce() -> Result<PathBuf, String> + Send + 'static) {
        *self.job.lock().unwrap() = Some((what.to_string(), None));
        let job = self.job.clone();
        let waker = cx.waker(self.win);
        std::thread::spawn(move || {
            let r = f();
            if let Some(j) = job.lock().unwrap().as_mut() {
                j.1 = Some(r);
            }
            waker.wake();
        });
    }
}

impl App for Archiver {
    fn ui(&mut self, ui: &mut Ui) {
        let (w, h) = (ui.w, ui.h);
        // A finished job.
        let done = {
            let mut j = self.job.lock().unwrap();
            if j.as_ref().map(|j| j.1.is_some()).unwrap_or(false) { j.take().and_then(|j| j.1) } else { None }
        };
        if let Some(r) = done {
            match r {
                Ok(p) => {
                    crate::apps::sherlock::reveal(&p);
                    if matches!(self.mode, Mode::Compress { .. }) {
                        ui.cx.quit();
                        return;
                    }
                }
                Err(e) => {
                    let win = self.win;
                    ui.cx.alert(Some(win), "err", "stop", "Archive Utility couldn't finish.", &e, &["OK"]);
                }
            }
        }
        let busy = self.job.lock().unwrap().as_ref().map(|j| j.0.clone());
        if let Some(i) = icons::icon("zip", 32) {
            ui.image(&i, 14, 12);
        }
        if tool().is_none() {
            ui.label_bold(56, 26, "bsdtar is missing");
            ui.small(56, 44, "Install libarchive (bsdtar) to use Archive Utility.");
            return;
        }
        let idle = busy.is_none();
        let win = self.win;
        type Job = Box<dyn FnOnce() -> Result<PathBuf, String> + Send>;
        let mut job: Option<(&str, Job)> = None;
        match &mut self.mode {
            Mode::Start => {
                ui.label_bold(56, 26, "Archive Utility");
                ui.small(56, 44, "Open an archive to look inside or expand it, or");
                ui.small(56, 57, "choose files to compress into a new archive.");
                if ui.button(Rect::new(w - 260, h - 34, 120, 20), "Open Archive…") {
                    ui.cx.ask_open(Some(win), "open", None);
                }
                if ui.button_ex(Rect::new(w - 132, h - 34, 116, 20), "Compress…", true, true) {
                    ui.cx.ask_open(Some(win), "compress", None);
                }
            }
            Mode::View { path, entries, list } => {
                let p = path.clone();
                ui.label_bold(56, 24, &font::system().truncate(&p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), w - 70));
                match entries {
                    Err(e) => {
                        ui.small(56, 42, &e.clone());
                    }
                    Ok(es) => {
                        let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                        ui.small(56, 42, &format!("{} items, {}", es.len(), human(size)));
                        let (fi, di) = (&self.file_icon, &self.folder_icon);
                        let rows: Vec<ListRow> = es.iter().map(|e| ListRow { text: &e.line, icon: Some(if e.dir { di } else { fi }), enabled: true }).collect();
                        ui.list(Rect::new(14, 56, w - 28, h - 100), &rows, list);
                    }
                }
                let ok = entries.is_ok();
                if ui.button_ex(Rect::new(w - 256, h - 34, 116, 20), "Expand To…", false, idle && ok) {
                    ui.cx.ask_folder(Some(win), "expand-to", p.parent().map(Path::to_path_buf));
                }
                if ui.button_ex(Rect::new(w - 132, h - 34, 116, 20), "Expand", true, idle && ok) {
                    job = Some(("Expanding…", Box::new(move || expand(&p, None))));
                }
            }
            Mode::Compress { files, name, fmt } => {
                let what = if files.len() == 1 { "Compress 1 item into:".to_string() } else { format!("Compress {} items into:", files.len()) };
                ui.label_bold(56, 24, &what);
                ui.label(56, 54, "Name:");
                ui.text_field(Rect::new(110, 38, w - 126, 22), name);
                ui.label(56, 84, "Format:");
                let opts: Vec<String> = FORMATS.iter().map(|f| f.0.to_string()).collect();
                ui.popup(Rect::new(110, 69, 180, 20), &opts, fmt);
                let enter = ui.key(neoui::Key::Enter);
                if ui.button(Rect::new(w - 196, h - 34, 84, 20), "Cancel") || ui.key(neoui::Key::Escape) {
                    ui.cx.quit();
                    return;
                }
                if (ui.button_ex(Rect::new(w - 102, h - 34, 86, 20), "Compress", true, idle && !name.text.trim().is_empty()) || enter) && idle {
                    let dir = files[0].parent().map(Path::to_path_buf).unwrap_or_default();
                    let out = free_name(&dir, name.text.trim(), FORMATS[*fmt].1);
                    let files = files.clone();
                    job = Some(("Compressing…", Box::new(move || compress(&files, &out).map(|_| out))));
                }
            }
        }
        if let Some((what, f)) = job {
            let cx = &*ui.cx;
            self.start(cx, what, f);
        }
        if let Some(what) = busy {
            ui.small(14, h - 10, &what);
            ui.cx.redraw_in(self.win, 250);
        }
    }

    fn file_result(&mut self, cx: &mut Cx, tag: &str, path: Option<PathBuf>) {
        let Some(p) = path else { return };
        match tag {
            "open" => {
                cx.set_title(self.win, &p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                cx.resize(self.win, 480, 420);
                self.mode = Mode::View { entries: list(&p), path: p, list: ListState::default() };
            }
            "compress" => {
                let base = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                cx.resize(self.win, 400, 170);
                self.mode = Mode::Compress { files: vec![p], name: TextBuf::new(&base), fmt: 0 };
            }
            "expand-to" => {
                let a = if let Mode::View { path, .. } = &self.mode { Some(path.clone()) } else { None };
                if let Some(a) = a {
                    self.start(cx, "Expanding…", move || expand(&a, Some(&p)));
                }
            }
            _ => {}
        }
    }

    fn alert_result(&mut self, cx: &mut Cx, tag: &str, _button: usize) {
        if tag == "done" {
            cx.quit();
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![file_menu_close_quit(), neoui::std_menus::edit(false, false, true), help_menu("Archive Utility")]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        common_menu(cx, win, id, "Archive Utility", "Expand archives and compress files.");
    }
}
