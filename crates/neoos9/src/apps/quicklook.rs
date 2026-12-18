//! Quick Look (Space in Seeker): a fast preview of files without opening
//! them — pictures, movies (a frame), PDFs (the first page), text, folders,
//! and a big icon with the details for everything else. Left/Right step
//! through several files; Space or Escape closes it.

use neoui::{App, Cx, Key, Menu, Ui, WinId, WindowSpec};
use platinum::{font, icons, Image, Rect, BLACK};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

enum Preview {
    Picture(Image),
    Text(String),
    Folder(usize, u64),
    Other,
}

pub struct QuickLook {
    win: WinId,
    files: Vec<PathBuf>,
    at: usize,
    preview: Option<Preview>,
    big_icon: Image,
    scroll: i32,
}

pub fn run(args: Vec<String>) {
    let files: Vec<PathBuf> = args.iter().map(PathBuf::from).filter(|p| p.exists()).collect();
    if files.is_empty() {
        eprintln!("usage: neoos9 quicklook FILE...");
        return;
    }
    neoui::run("Quick Look", "NeoOS9-QuickLook", icons::icon("app-media", 32), move |cx| {
        let (m, sc) = (cx.x.primary_monitor(), cx.scale);
        let (w, h) = (680.min(m.w / sc - 40), 520.min(m.h / sc - 80));
        let title = name(&files[0]);
        let win = cx.open_window(WindowSpec::new(&title, w, h).min(320, 240).at(m.x / sc + (m.w / sc - w) / 2, m.y / sc + (m.h / sc - h) / 3));
        let mut q = QuickLook { win, files, at: 0, preview: None, big_icon: icons::icon_or_doc("document", 32), scroll: 0 };
        q.load(cx);
        q
    });
}

fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string())
}

fn human_size(n: u64) -> String {
    let units = ["bytes", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < units.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 { format!("{n} bytes") } else { format!("{v:.1} {}", units[u]) }
}

/// The first page of a PDF, through poppler's pdftoppm if it's installed.
fn pdf_page(p: &Path) -> Option<Image> {
    neoui::xdg::which("pdftoppm")?;
    let out = std::env::temp_dir().join(format!("neoos9-ql-{}", std::process::id()));
    let ok = Command::new("pdftoppm").args(["-png", "-r", "72", "-f", "1", "-l", "1", "-singlefile"]).arg(p).arg(&out).stdin(Stdio::null()).stderr(Stdio::null()).status().ok()?.success();
    let png = out.with_extension("png");
    let img = if ok { Image::load_png(&png) } else { None };
    let _ = std::fs::remove_file(&png);
    img
}

fn text_preview(p: &Path) -> Option<String> {
    let meta = std::fs::metadata(p).ok()?;
    let mut f = std::fs::File::open(p).ok()?;
    let mut buf = vec![0u8; (meta.len() as usize).min(256 * 1024)];
    use std::io::Read;
    let n = f.read(&mut buf).ok()?;
    buf.truncate(n);
    if buf.iter().take(4096).any(|&b| b == 0) {
        return None;
    }
    let s = String::from_utf8(buf).ok()?;
    Some(s.replace('\t', "    "))
}

impl QuickLook {
    fn load(&mut self, cx: &mut Cx) {
        let p = self.files[self.at].clone();
        self.scroll = 0;
        cx.set_title(self.win, &name(&p));
        self.big_icon = if p.is_dir() { icons::icon_or_doc("folder", 32) } else { icons::icon_or_doc(neoui::xdg::file_kind(&p).1, 32) };
        let kind = neoui::xdg::file_kind(&p).0;
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        self.preview = Some(if p.is_dir() {
            let (mut n, mut size) = (0usize, 0u64);
            if let Ok(rd) = std::fs::read_dir(&p) {
                for e in rd.flatten() {
                    n += 1;
                    size += e.metadata().map(|m| m.len()).unwrap_or(0);
                }
            }
            Preview::Folder(n, size)
        } else if kind == "picture" || kind == "movie" {
            crate::apps::media::load_picture(&p).map(Preview::Picture).unwrap_or(Preview::Other)
        } else if ext == "pdf" {
            pdf_page(&p).map(Preview::Picture).unwrap_or(Preview::Other)
        } else if let Some(t) = (kind != "sound" && kind != "archive").then(|| text_preview(&p)).flatten() {
            Preview::Text(t)
        } else {
            Preview::Other
        });
    }

    fn step(&mut self, cx: &mut Cx, d: i32) {
        let n = self.files.len() as i32;
        if n > 1 {
            self.at = ((self.at as i32 + d).rem_euclid(n)) as usize;
            self.load(cx);
        }
    }
}

impl App for QuickLook {
    fn ui(&mut self, ui: &mut Ui) {
        let (w, h) = (ui.w, ui.h);
        if ui.key(Key::Escape) || ui.key(Key::Char(' ')) {
            ui.cx.quit();
            return;
        }
        if ui.key(Key::Right) || ui.key(Key::Down) {
            self.step(ui.cx, 1);
        }
        if ui.key(Key::Left) || ui.key(Key::Up) {
            self.step(ui.cx, -1);
        }
        let p = self.files[self.at].clone();
        let area = Rect::new(0, 0, w, h - 40);
        let meta = std::fs::metadata(&p).ok();
        match &self.preview {
            Some(Preview::Picture(img)) => {
                ui.c.fill(area, platinum::gray(0x3));
                let s = ((area.w - 20) as f32 / img.w as f32).min((area.h - 20) as f32 / img.h as f32).min(1.0);
                let (iw, ih) = (((img.w as f32 * s) as i32).max(1), ((img.h as f32 * s) as i32).max(1));
                ui.c.image_scaled(img, Rect::new((area.w - iw) / 2, (area.h - ih) / 2, iw, ih));
            }
            Some(Preview::Text(t)) => {
                ui.c.fill(area, platinum::WHITE);
                let f = font::sized(font::Face::Mono, 12);
                let lh = 15;
                let lines: Vec<&str> = t.lines().collect();
                let vis = (area.h - 16) / lh;
                let max = (lines.len() as i32 - vis).max(0);
                self.scroll = (self.scroll + ui.take_scroll(area) * 3).clamp(0, max);
                if ui.key(Key::PageDown) {
                    self.scroll = (self.scroll + vis).min(max);
                }
                if ui.key(Key::PageUp) {
                    self.scroll = (self.scroll - vis).max(0);
                }
                ui.c.push_clip(area.inset(1));
                for (i, l) in lines.iter().skip(self.scroll as usize).take(vis as usize + 1).enumerate() {
                    f.draw(ui.c, 12, 20 + i as i32 * lh, l, BLACK);
                }
                ui.c.pop();
                if max > 0 {
                    let mut v = self.scroll;
                    if ui.scrollbar(Rect::new(w - 16, 0, 16, area.h), true, &mut v, max, vis, 3) {
                        self.scroll = v;
                    }
                }
            }
            _ => {
                ui.c.fill(area, platinum::gray(0xE));
                // A big icon (the 32-pixel art, scaled up crisply) and details.
                let big = 128;
                ui.c.image_scaled(&self.big_icon, Rect::new(40, (area.h - big) / 2 - 10, big, big));
                let x = 200;
                let mut y = area.h / 2 - 40;
                font::system().draw(ui.c, x, y, &font::system().truncate(&name(&p), w - x - 20), BLACK);
                y += 24;
                let kind = if p.is_dir() { "folder" } else { neoui::xdg::file_kind(&p).0 };
                let mut lines = vec![format!("Kind: {kind}")];
                match &self.preview {
                    Some(Preview::Folder(n, s)) => lines.push(format!("{n} item{}, {}", if *n == 1 { "" } else { "s" }, human_size(*s))),
                    _ => {
                        if let Some(m) = &meta {
                            lines.push(format!("Size: {}", human_size(m.len())));
                        }
                    }
                }
                if let Some(t) = meta.as_ref().and_then(|m| m.modified().ok()) {
                    let secs = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
                    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
                    unsafe { libc::localtime_r(&secs, &mut tm) };
                    lines.push(format!("Modified: {}", crate::menubar::format_date(&tm, false)));
                }
                for l in lines {
                    ui.small(x, y, &l);
                    y += 16;
                }
            }
        }
        // The bottom bar.
        ui.separator(0, w, h - 40);
        let n = self.files.len();
        if n > 1 {
            ui.small(12, h - 15, &format!("{} of {n}  (arrow keys for the others)", self.at + 1));
        }
        let app = neoui::xdg::role_for_path(&p).and_then(|r| match neoui::xdg::role_choice(&ui.cx.settings, r) {
            neoui::xdg::Choice::Builtin => r.builtin.map(|b| b.1.to_string()),
            neoui::xdg::Choice::App(e) => Some(e.name),
            neoui::xdg::Choice::System => None,
        });
        let label = app.map(|a| format!("Open with {a}")).unwrap_or_else(|| "Open".into());
        let bw = font::system().width(&label) + 30;
        if ui.button_ex(Rect::new(w - bw - 12, h - 30, bw, 20), &label, true, true) || ui.key(Key::Enter) {
            neoui::xdg::open_file(&p);
            ui.cx.quit();
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![crate::apps::file_menu_close_quit()]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        crate::apps::common_menu(cx, win, id, "Quick Look", "Preview files without opening them.");
    }
}
