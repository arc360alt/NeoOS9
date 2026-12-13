//! Dialogs the runtime draws for applications: alerts, Open/Save and a
//! one-line text prompt.

use crate::text::TextBuf;
use crate::ui::Ui;
use platinum::font;
use platinum::icons;
use platinum::{gray, rgb, Canvas, Image, Rect, BLACK, WHITE};
use std::path::PathBuf;

pub enum Outcome {
    Alert(String, usize),
    File(String, Option<PathBuf>),
    Files(String, Vec<PathBuf>),
    Text(String, Option<String>),
}

pub trait Dialog {
    fn ui(&mut self, ui: &mut Ui) -> Option<Outcome>;
    /// The window's close request (or ⌘W): the cancel outcome, if any.
    fn cancel(&mut self) -> Option<Outcome>;
}

/// The alert icons: note, caution and stop.
pub fn alert_icon(kind: &str) -> Image {
    match kind {
        "caution" => icons::icon("caution", 32).unwrap_or_default(),
        "stop" => {
            let mut c = Canvas::new(32, 32);
            c.clear(0);
            // A red octagon with a white hand-free bar.
            let pts = |r: f32| -> Vec<(f32, f32)> {
                (0..8).map(|i| {
                    let a = std::f32::consts::PI / 8.0 + i as f32 * std::f32::consts::PI / 4.0;
                    (16.0 + r * a.cos(), 16.0 + r * a.sin())
                }).collect()
            };
            let poly = pts(15.0);
            for y in 0..32 {
                for x in 0..32 {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let mut inside = true;
                    for i in 0..8 {
                        let (ax, ay) = poly[i];
                        let (bx, by) = poly[(i + 1) % 8];
                        if (bx - ax) * (py - ay) - (by - ay) * (px - ax) < 0.0 {
                            inside = false;
                        }
                    }
                    if inside {
                        c.put(x, y, rgb(0xDD, 0x22, 0x22));
                    }
                }
            }
            for i in 0..8 {
                let (ax, ay) = poly[i];
                let (bx, by) = poly[(i + 1) % 8];
                c.line(ax as i32, ay as i32, bx as i32, by as i32, BLACK);
            }
            c.fill(Rect::new(8, 14, 16, 4), WHITE);
            Image { w: 32, h: 32, px: c.px }
        }
        _ => icons::logo(32),
    }
}

pub struct AlertDialog {
    tag: String,
    icon: Image,
    message: String,
    detail: String,
    buttons: Vec<String>,
    w: i32,
    h: i32,
}

impl AlertDialog {
    pub fn new(tag: &str, kind: &str, message: &str, detail: &str, buttons: &[&str]) -> AlertDialog {
        let buttons: Vec<String> = if buttons.is_empty() { vec!["OK".into()] } else { buttons.iter().map(|s| s.to_string()).collect() };
        let w = 400;
        let tw = w - 74 - 16;
        let mh = font::system().wrap(message, tw).len() as i32 * 16;
        let dh = if detail.is_empty() { 0 } else { font::views().wrap(detail, tw).len() as i32 * 13 + 8 };
        let h = (14 + mh + dh).max(50) + 20 + 40;
        AlertDialog { tag: tag.into(), icon: alert_icon(kind), message: message.into(), detail: detail.into(), buttons, w, h }
    }
    pub fn size(&self) -> (i32, i32) {
        (self.w, self.h)
    }
}

impl Dialog for AlertDialog {
    fn ui(&mut self, ui: &mut Ui) -> Option<Outcome> {
        let (w, h) = (ui.w, ui.h);
        ui.image(&self.icon.clone(), 22, 14);
        let tw = w - 74 - 16;
        let used = ui.text_box(Rect::new(74, 12, tw, 200), &self.message.clone(), font::system(), BLACK);
        if !self.detail.is_empty() {
            ui.text_box(Rect::new(74, 12 + used + 6, tw, 200), &self.detail.clone(), font::views(), BLACK);
        }
        // Buttons right to left; the first is the default.
        let mut x = w - 20;
        let by = h - 33;
        let n = self.buttons.len();
        for i in 0..n {
            let label = self.buttons[i].clone();
            let bw = platinum::widgets::button_width(&label);
            x -= bw;
            let r = Rect::new(x, by, bw, 20);
            let hit = if i == 0 {
                ui.default_button(r, &label)
            } else if label == "Cancel" || label == "Don't Save" && n == 2 {
                ui.cancel_button(r, &label)
            } else {
                ui.button(r, &label)
            };
            if hit {
                return Some(Outcome::Alert(self.tag.clone(), i));
            }
            x -= if i == 0 { 16 } else { 12 };
            if label == "Don't Save" && n == 3 {
                // Mac layout: Don't Save sits apart at the left.
            }
        }
        None
    }
    fn cancel(&mut self) -> Option<Outcome> {
        let i = self.buttons.iter().position(|b| b == "Cancel").unwrap_or(0);
        Some(Outcome::Alert(self.tag.clone(), i))
    }
}

pub struct PromptDialog {
    tag: String,
    prompt: String,
    buf: TextBuf,
    ok: String,
}

impl PromptDialog {
    pub fn new(tag: &str, prompt: &str, initial: &str, ok: &str) -> PromptDialog {
        let mut buf = TextBuf::new(initial);
        buf.select_all();
        PromptDialog { tag: tag.into(), prompt: prompt.into(), buf, ok: ok.into() }
    }
    pub fn size(&self) -> (i32, i32) {
        (360, 118)
    }
}

impl Dialog for PromptDialog {
    fn ui(&mut self, ui: &mut Ui) -> Option<Outcome> {
        let w = ui.w;
        ui.text_box(Rect::new(16, 12, w - 32, 40), &self.prompt.clone(), font::system(), BLACK);
        ui.text_field(Rect::new(18, 44, w - 36, 22), &mut self.buf);
        let okw = platinum::widgets::button_width(&self.ok);
        if ui.default_button(Rect::new(w - 20 - okw, 84, okw, 20), &self.ok.clone()) {
            return Some(Outcome::Text(self.tag.clone(), Some(self.buf.text.clone())));
        }
        if ui.cancel_button(Rect::new(w - 20 - okw - 16 - 70, 84, 70, 20), "Cancel") {
            return Some(Outcome::Text(self.tag.clone(), None));
        }
        None
    }
    fn cancel(&mut self) -> Option<Outcome> {
        Some(Outcome::Text(self.tag.clone(), None))
    }
}

/// What an Open/Save/Choose dialog asks for.
#[derive(Clone, Default)]
pub struct FileOpts {
    pub title: String,
    pub dir: Option<PathBuf>,
    /// Save: the suggested name.
    pub save: Option<String>,
    pub folder: bool,
    pub multiple: bool,
    /// (name, glob patterns like "*.png"); the first is shown first.
    pub filters: Vec<(String, Vec<String>)>,
}

#[derive(Clone)]
struct Entry {
    name: String,
    dir: bool,
    icon: Image,
    mtime: i64,
    size: u64,
    kind: &'static str,
}

/// The Seeker-style Open/Save dialog: places, a sortable list, and a
/// preview with the whole name (and a picture of images).
pub struct FileDialog {
    tag: String,
    opts: FileOpts,
    dir: PathBuf,
    entries: Vec<Entry>,
    sel: Vec<usize>,
    anchor: Option<usize>,
    top: i32,
    sort: (usize, bool),
    save: Option<TextBuf>,
    show_hidden: bool,
    filter: usize,
    places: Vec<(String, PathBuf, &'static str)>,
    back: Vec<PathBuf>,
    preview: Option<(PathBuf, Option<Image>)>,
    hover: Option<(usize, std::time::Instant)>,
    typed: (String, std::time::Instant),
    new_folder: Option<TextBuf>,
    error: String,
    focus_name: bool,
}

const ROW: i32 = 18;
const SIDE: i32 = 136;
const PREV: i32 = 168;

fn glob_match(pat: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pat.to_lowercase().chars().collect(), name.to_lowercase().chars().collect());
    fn m(p: &[char], n: &[char]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some('*') => (0..=n.len()).any(|i| m(&p[1..], &n[i..])),
            Some('?') => !n.is_empty() && m(&p[1..], &n[1..]),
            Some(c) => n.first() == Some(c) && m(&p[1..], &n[1..]),
        }
    }
    m(&p, &n)
}

fn places() -> Vec<(String, PathBuf, &'static str)> {
    let home = platinum::theme::home();
    let mut v = vec![("Desktop".to_string(), home.join("Desktop"), "folder"), ("Home".to_string(), home.clone(), "home-folder")];
    for (n, d) in [("Documents", "Documents"), ("Downloads", "Downloads"), ("Pictures", "Pictures"), ("Music", "Music"), ("Movies", "Videos")] {
        let p = crate::xdg::user_dir(d).unwrap_or_else(|| home.join(d));
        if p.is_dir() {
            v.push((n.to_string(), p, "folder"));
        }
    }
    v.retain(|p| p.1.is_dir());
    v.push(("Computer".to_string(), PathBuf::from("/"), "disk"));
    // Mounted disks.
    if let Ok(m) = std::fs::read_to_string("/proc/self/mounts") {
        for l in m.lines() {
            let mut f = l.split(' ');
            let (dev, at) = (f.next().unwrap_or(""), f.next().unwrap_or("").replace("\\040", " "));
            if dev.starts_with("/dev/") && (at.starts_with("/run/media/") || at.starts_with("/media/") || at.starts_with("/mnt/")) {
                let p = PathBuf::from(&at);
                let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(at.clone());
                let icon = if dev.starts_with("/dev/sr") { "optical" } else { "disk" };
                v.push((n, p, icon));
            }
        }
    }
    v
}

impl FileDialog {
    pub fn new(tag: &str, dir: Option<PathBuf>, save: Option<String>) -> FileDialog {
        FileDialog::with(tag, FileOpts { dir, save, ..Default::default() })
    }
    pub fn new_folder(tag: &str, dir: Option<PathBuf>) -> FileDialog {
        FileDialog::with(tag, FileOpts { dir, folder: true, ..Default::default() })
    }
    pub fn with(tag: &str, opts: FileOpts) -> FileDialog {
        let mut dir = opts.dir.clone().filter(|d| d.is_dir()).unwrap_or_else(platinum::theme::home);
        let mut save_name = opts.save.clone();
        // A full path as the suggested name: its folder and name.
        if let Some(n) = save_name.clone().filter(|n| n.contains('/')) {
            let p = PathBuf::from(&n);
            if let Some(par) = p.parent().filter(|d| d.is_dir()) {
                dir = par.to_path_buf();
            }
            save_name = p.file_name().map(|f| f.to_string_lossy().to_string());
        }
        let mut d = FileDialog {
            tag: tag.into(),
            dir,
            entries: vec![],
            sel: vec![],
            anchor: None,
            top: 0,
            sort: (0, true),
            save: save_name.map(|s| {
                let mut b = TextBuf::new(&s);
                let stem = s.rfind('.').filter(|&i| i > 0).unwrap_or(s.len());
                b.anchor = 0;
                b.cursor = stem;
                b
            }),
            show_hidden: false,
            filter: 0,
            places: places(),
            back: vec![],
            preview: None,
            hover: None,
            typed: (String::new(), std::time::Instant::now()),
            new_folder: None,
            error: String::new(),
            focus_name: true,
            opts,
        };
        d.load();
        d
    }
    pub fn title(&self) -> String {
        if !self.opts.title.is_empty() {
            return self.opts.title.clone();
        }
        if self.save.is_some() {
            "Save".into()
        } else if self.opts.folder {
            "Choose a Folder".into()
        } else {
            "Open".into()
        }
    }
    pub fn size(&self) -> (i32, i32) {
        (700, if self.save.is_some() { 470 } else { 440 })
    }

    fn load(&mut self) {
        self.entries.clear();
        let fold = icons::icon("folder", 16).unwrap_or_default();
        let pats = self.opts.filters.get(self.filter).map(|f| f.1.clone()).unwrap_or_default();
        if let Ok(rd) = std::fs::read_dir(&self.dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with('.') && !self.show_hidden {
                    continue;
                }
                let path = e.path();
                let md = std::fs::metadata(&path).ok();
                let dir = md.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                if self.opts.folder && !dir {
                    continue;
                }
                if !dir && !pats.is_empty() && !pats.iter().any(|p| glob_match(p, &name)) {
                    continue;
                }
                let (kind, ic) = if dir { ("folder", "folder") } else { crate::xdg::file_kind(&path) };
                let icon = if dir { fold.clone() } else { icons::icon_or_doc(ic, 16) };
                let mtime = md.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
                let size = if dir { 0 } else { md.as_ref().map(|m| m.len()).unwrap_or(0) };
                self.entries.push(Entry { name, dir, icon, mtime, size, kind });
            }
        }
        self.sort_entries();
        self.sel.clear();
        self.anchor = None;
        self.top = 0;
        self.preview = None;
    }

    fn sort_entries(&mut self) {
        let (col, asc) = self.sort;
        self.entries.sort_by(|a, b| {
            let o = match col {
                1 => a.mtime.cmp(&b.mtime),
                2 => (a.dir, a.size).cmp(&(b.dir, b.size)),
                _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            };
            if asc { o } else { o.reverse() }
        });
    }

    fn go(&mut self, p: PathBuf) {
        if p.is_dir() && p != self.dir {
            self.back.push(std::mem::replace(&mut self.dir, p));
            self.load();
        }
    }

    fn selected(&self) -> Vec<Entry> {
        self.sel.iter().filter_map(|&i| self.entries.get(i).cloned()).collect()
    }

    fn select_one(&mut self, i: usize) {
        self.sel = vec![i];
        self.anchor = Some(i);
        if let (Some(buf), Some(e)) = (self.save.as_mut(), self.entries.get(i)) {
            if !e.dir {
                buf.set(&e.name);
                buf.select_all();
            }
        }
    }
}

/// A small arrow: 0 left, 1 up, 2 down (8 px), top-left at x, y.
fn tri(c: &mut Canvas, x: i32, y: i32, dir: u8, col: platinum::Color) {
    for i in 0..5 {
        match dir {
            0 => c.vline(x + i, y + 4 - i, y + 4 + i, col),
            1 => c.hline(x + 4 - i, x + 4 + i, y + i + 1, col),
            _ => c.hline(x + i, x + 8 - i, y + i + 1, col),
        }
    }
}

/// Mac-style help balloon with `text` near (x, y), kept inside w×h.
fn balloon(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, text: &str) {
    let f = font::views();
    let lines = f.wrap(text, (w - 30).min(520));
    let bw = lines.iter().map(|l| f.width(l)).max().unwrap_or(0) + 14;
    let bh = lines.len() as i32 * 13 + 8;
    let bx = (x + 12).min(w - bw - 4).max(2);
    let by = if y + 20 + bh < h { y + 20 } else { (y - bh - 6).max(2) };
    let r = Rect::new(bx, by, bw, bh);
    c.fill(Rect::new(r.x + 2, r.y + 2, r.w, r.h), rgb(0x60, 0x60, 0x60));
    c.fill(r, rgb(0xFF, 0xFF, 0xCC));
    c.outline(r, BLACK);
    for (n, l) in lines.iter().enumerate() {
        f.draw(c, r.x + 7, r.y + 13 + n as i32 * 13, l, BLACK);
    }
}

impl Dialog for FileDialog {
    fn ui(&mut self, ui: &mut Ui) -> Option<Outcome> {
        let (w, h) = (ui.w, ui.h);
        let hl = ui.highlight();
        let sysf = font::system();
        let small = font::views();
        let preview_on = !self.opts.folder;
        let bottom = if self.save.is_some() { 96 } else { 66 };
        let top_y = 40;
        let area_h = h - top_y - bottom;

        // ---- top row: back, enclosing folder, path pop-up, new folder ----
        let bk = Rect::new(10, 10, 26, 20);
        let back_on = !self.back.is_empty();
        let back_click = ui.button_ex(bk, "", false, back_on);
        tri(ui.c, bk.x + 9, bk.y + 6, 0, if back_on { BLACK } else { gray(8) });
        if back_click {
            if let Some(p) = self.back.pop() {
                self.dir = p;
                self.load();
            }
        }
        let up = Rect::new(40, 10, 26, 20);
        let parent = self.dir.parent().map(|p| p.to_path_buf());
        let up_click = ui.button_ex(up, "", false, parent.is_some());
        tri(ui.c, up.x + 8, up.y + 6, 1, if parent.is_some() { BLACK } else { gray(8) });
        if up_click || (ui.mods().cmd() && ui.key(crate::x::Key::Up)) {
            if let Some(p) = parent.clone() {
                let from = self.dir.file_name().map(|n| n.to_string_lossy().to_string());
                self.go(p);
                if let Some(i) = from.and_then(|f| self.entries.iter().position(|e| e.name == f)) {
                    self.sel = vec![i];
                }
            }
        }
        let mut chain: Vec<PathBuf> = vec![];
        let mut p = Some(self.dir.as_path());
        while let Some(d) = p {
            chain.push(d.to_path_buf());
            p = d.parent();
        }
        let names: Vec<String> = chain.iter().map(|d| d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Computer".into())).collect();
        let mut choice = 0;
        if ui.popup(Rect::new(SIDE + 14, 10, 240, 20), &names, &mut choice) && choice > 0 {
            let t = chain[choice].clone();
            self.go(t);
        }
        let can_new = std::fs::metadata(&self.dir).map(|m| !m.permissions().readonly()).unwrap_or(false);
        if ui.button_ex(Rect::new(w - 110, 10, 100, 20), "New Folder", false, can_new && self.new_folder.is_none()) {
            self.new_folder = Some(TextBuf::new("untitled folder"));
            if let Some(b) = self.new_folder.as_mut() {
                b.select_all();
            }
        }

        // ---- places ----
        let side = Rect::new(10, top_y, SIDE, area_h);
        ui.c.fill(side, rgb(0xEE, 0xEE, 0xF4));
        platinum::widgets::edit_frame(ui.c, side);
        small.draw(ui.c, side.x + 8, side.y + 14, "PLACES", gray(7));
        let mut go_to = None;
        for (n, (label, path, icon)) in self.places.iter().enumerate() {
            let r = Rect::new(side.x + 2, side.y + 20 + n as i32 * 20, side.w - 4, 20);
            if r.bottom() > side.bottom() {
                break;
            }
            let here = *path == self.dir;
            if here {
                ui.c.fill(r, hl);
            }
            if let Some(ic) = icons::icon(icon, 16) {
                ui.c.image(&ic, r.x + 4, r.y + 2);
            }
            sysf.draw(ui.c, r.x + 24, r.y + 14, &sysf.truncate(label, r.w - 28), BLACK);
            if ui.clicked(r, 500 + n as u64) {
                go_to = Some(path.clone());
            }
        }
        if let Some(p) = go_to {
            self.go(p);
        }

        // ---- list ----
        let lx = SIDE + 14;
        let lw = w - lx - 10 - if preview_on { PREV + 6 } else { 0 };
        let list = Rect::new(lx, top_y, lw, area_h);
        ui.c.fill(list, WHITE);
        platinum::widgets::edit_frame(ui.c, list);
        let sbw = platinum::widgets::SB;
        let inner = Rect::new(list.x + 1, list.y + 1, list.w - 2 - sbw, list.h - 2);
        // Column headers.
        let date_w = 132.min(inner.w / 3);
        let size_w = 70;
        let name_w = inner.w - date_w - size_w;
        let cols = [(0usize, "Name", inner.x, name_w), (1, "Date Modified", inner.x + name_w, date_w), (2, "Size", inner.x + name_w + date_w, size_w)];
        for (n, label, x, cw) in cols {
            let r = Rect::new(x, inner.y, cw, ROW);
            let on = self.sort.0 == n;
            ui.c.fill(r, if on { gray(0xB) } else { gray(0xD) });
            ui.c.hline(r.x, r.right() - 1, r.bottom() - 1, gray(8));
            ui.c.vline(r.right() - 1, r.y, r.bottom() - 1, gray(9));
            small.draw(ui.c, r.x + 6, r.y + 13, label, BLACK);
            if on {
                tri(ui.c, r.right() - 14, r.y + 6, if self.sort.1 { 1 } else { 2 }, BLACK);
            }
            if ui.clicked(r, 600 + n as u64) {
                self.sort = if on { (n, !self.sort.1) } else { (n, n == 0) };
                let names: Vec<String> = self.selected().iter().map(|e| e.name.clone()).collect();
                self.sort_entries();
                self.sel = self.entries.iter().enumerate().filter(|(_, e)| names.contains(&e.name)).map(|(i, _)| i).collect();
            }
        }
        let rows = Rect::new(inner.x, inner.y + ROW, inner.w, inner.h - ROW);
        let visible = (rows.h / ROW).max(1);
        let n = self.entries.len() as i32;
        let max_top = (n - visible).max(0);
        let sc = ui.take_scroll(list);
        self.top = (self.top + sc * 3).clamp(0, max_top);
        let mut sb_val = self.top;
        if ui.scrollbar(Rect::new(list.right() - 1 - sbw, list.y + 1, sbw, list.h - 2), true, &mut sb_val, max_top, visible, 1) {
            self.top = sb_val;
        }
        let tf = ui.cx.settings.bool_or("clock-24h", false);
        let mut hovering = None;
        let (mx, my) = ui.mouse();
        for row in 0..visible {
            let i = (self.top + row) as usize;
            let Some(e) = self.entries.get(i) else { break };
            let r = Rect::new(rows.x, rows.y + row * ROW, rows.w, ROW);
            let on = self.sel.contains(&i);
            if on {
                ui.c.fill(r, hl);
            } else if row % 2 == 1 {
                ui.c.fill(r, rgb(0xF4, 0xF4, 0xF8));
            }
            let col = BLACK;
            ui.c.image(&e.icon, r.x + 4, r.y + 1);
            let shown = sysf.truncate(&e.name, name_w - 30);
            sysf.draw(ui.c, r.x + 24, r.y + 13, &shown, col);
            let date = if e.mtime > 0 { crate::xdg::format_short_date(e.mtime, tf) } else { "—".into() };
            small.draw(ui.c, r.x + name_w + 6, r.y + 13, &small.truncate(&date, date_w - 8), col);
            let sz = if e.dir { "—".to_string() } else { crate::xdg::format_size(e.size) };
            small.draw(ui.c, r.x + name_w + date_w + 6, r.y + 13, &sz, col);
            if r.contains(mx, my) && ui.hover(rows) {
                hovering = Some(i);
            }
        }
        if self.entries.is_empty() {
            small.draw_centered(ui.c, rows.x + rows.w / 2, rows.y + 30, if self.opts.folder { "No folders here" } else { "This folder is empty" }, gray(8));
        }
        // Clicks in the list.
        let mut activate = None;
        if ui.pressed_in(rows) {
            let i = self.top + (my - rows.y) / ROW;
            if i >= 0 && i < n {
                let i = i as usize;
                let m = ui.mods();
                if self.opts.multiple && m.cmd() {
                    if let Some(k) = self.sel.iter().position(|&s| s == i) {
                        self.sel.remove(k);
                    } else {
                        self.sel.push(i);
                    }
                    self.anchor = Some(i);
                } else if self.opts.multiple && m.shift && self.anchor.is_some() {
                    let a = self.anchor.unwrap();
                    self.sel = (a.min(i)..=a.max(i)).collect();
                } else {
                    self.select_one(i);
                }
                if ui.clicks() >= 2 {
                    activate = Some(i);
                }
            } else {
                self.sel.clear();
            }
            ui.cx.redraw(ui.win);
        }
        // Hover: the whole name in a balloon after a moment.
        match (hovering, self.hover) {
            (Some(i), Some((j, _))) if i == j => {}
            (Some(i), _) => {
                self.hover = Some((i, std::time::Instant::now()));
                ui.want_motion();
            }
            (None, _) => self.hover = None,
        }
        ui.want_motion();
        let mut show_balloon = None;
        if let Some((i, t)) = self.hover {
            if t.elapsed().as_millis() >= 450 && !ui.mouse_down() {
                show_balloon = Some(i);
            } else {
                ui.frame_in(460);
            }
        }

        // Keyboard: arrows, type-to-select, Return.
        let keys = ui.keys();
        if self.new_folder.is_none() && !(self.save.is_some() && ui.has_focus()) {
            for k in &keys {
                match k.key {
                    crate::x::Key::Down | crate::x::Key::Up if !k.mods.cmd() => {
                        let cur = self.sel.last().copied().map(|c| c as i32).unwrap_or(-1);
                        let nx = if k.key == crate::x::Key::Down { cur + 1 } else { (cur - 1).max(0) };
                        if nx >= 0 && nx < n {
                            self.select_one(nx as usize);
                            if nx < self.top {
                                self.top = nx;
                            } else if nx >= self.top + visible {
                                self.top = nx - visible + 1;
                            }
                        }
                    }
                    _ => {}
                }
            }
            let t = ui.typed();
            if !t.is_empty() && !t.chars().any(|c| c.is_control()) {
                if self.typed.1.elapsed().as_millis() > 900 {
                    self.typed.0.clear();
                }
                self.typed.0.push_str(&t.to_lowercase());
                self.typed.1 = std::time::Instant::now();
                let pre = self.typed.0.clone();
                if let Some(i) = self.entries.iter().position(|e| e.name.to_lowercase().starts_with(&pre)) {
                    self.select_one(i);
                    self.top = (i as i32 - visible / 2).clamp(0, max_top);
                }
            }
        }

        // ---- preview ----
        let sel = self.selected();
        if preview_on {
            let pr = Rect::new(w - 10 - PREV, top_y, PREV, area_h);
            ui.c.fill(pr, gray(0xE));
            platinum::widgets::edit_frame(ui.c, pr);
            if let [e] = &sel[..] {
                let path = self.dir.join(&e.name);
                if self.preview.as_ref().map(|p| p.0 != path).unwrap_or(true) {
                    let img = if e.kind == "picture" && e.size < 80_000_000 {
                        crate::xdg::load_image(&path, 140).map(|im| {
                            let (iw, ih) = (im.w.max(1), im.h.max(1));
                            let s = (140.0 / iw as f32).min(110.0 / ih as f32).min(1.0);
                            im.resized(((iw as f32 * s) as i32).max(1), ((ih as f32 * s) as i32).max(1))
                        })
                    } else {
                        None
                    };
                    self.preview = Some((path, img));
                }
                let mut y = pr.y + 10;
                match self.preview.as_ref().and_then(|p| p.1.as_ref()) {
                    Some(img) => {
                        let ix = pr.x + (pr.w - img.w) / 2;
                        ui.c.fill(Rect::new(ix - 1, y - 1, img.w + 2, img.h + 2), gray(8));
                        ui.c.image(img, ix, y);
                        y += img.h + 10;
                    }
                    None => {
                        let big = if e.dir { icons::icon_or_doc("folder", 32) } else { icons::icon_or_doc(crate::xdg::file_kind(&self.dir.join(&e.name)).1, 32) };
                        ui.c.image(&big, pr.x + (pr.w - 32) / 2, y + 6);
                        y += 50;
                    }
                }
                let bold = font::system();
                for l in bold.wrap(&e.name, pr.w - 16).iter().take(6) {
                    bold.draw_centered(ui.c, pr.x + pr.w / 2, y + 10, l, BLACK);
                    y += 14;
                }
                y += 6;
                let mut info = vec![format!("Kind: {}", e.kind)];
                if !e.dir {
                    info.push(format!("Size: {}", crate::xdg::format_size(e.size)));
                    if let Some(img) = self.preview.as_ref().and_then(|p| p.1.as_ref()) {
                        let _ = img;
                    }
                }
                if e.mtime > 0 {
                    info.push(format!("Modified: {}", crate::xdg::format_short_date(e.mtime, tf)));
                }
                for l in info {
                    for ll in small.wrap(&l, pr.w - 14) {
                        small.draw(ui.c, pr.x + 8, y + 10, &ll, gray(3));
                        y += 13;
                    }
                }
            } else if sel.len() > 1 {
                let bold = font::system();
                bold.draw_centered(ui.c, pr.x + pr.w / 2, pr.y + 60, &format!("{} items", sel.len()), BLACK);
                let total: u64 = sel.iter().map(|e| e.size).sum();
                small.draw_centered(ui.c, pr.x + pr.w / 2, pr.y + 78, &crate::xdg::format_size(total), gray(4));
            } else {
                small.draw_centered(ui.c, pr.x + pr.w / 2, pr.y + 60, "No selection", gray(8));
            }
        }

        // ---- bottom ----
        let mut by = top_y + area_h + 10;
        let mut field_enter = false;
        if let Some(buf) = self.save.as_mut() {
            ui.label(lx, by + 15, "Save As:");
            let fr = Rect::new(lx + 64, by, 280, 22);
            if self.focus_name {
                self.focus_name = false;
                ui.focus_field(fr);
            }
            field_enter = ui.text_field(fr, buf).enter;
            by += 30;
        }
        if !self.opts.filters.is_empty() {
            ui.label(lx, by + 14, "Show:");
            let names: Vec<String> = self.opts.filters.iter().map(|f| f.0.clone()).collect();
            let mut f = self.filter;
            if ui.popup(Rect::new(lx + 46, by, 220, 20), &names, &mut f) {
                self.filter = f;
                self.load();
            }
        }
        let mut hidden = self.show_hidden;
        if ui.checkbox(10, by + 2, "Show hidden", &mut hidden) {
            self.show_hidden = hidden;
            self.load();
        }
        if !self.error.is_empty() {
            let e = self.error.clone();
            ui.small_color(10, h - 40, &e, rgb(0xB0, 0, 0));
        }

        // New folder prompt (inline, over the bottom row).
        if let Some(buf) = self.new_folder.as_mut() {
            let r = Rect::new(lx, h - 34, 240, 22);
            ui.label(10, h - 19, "Folder name:");
            ui.focus_field(r);
            let fr = ui.text_field(r, buf);
            let name = buf.text.trim().to_string();
            let ok = ui.button_ex(Rect::new(lx + 248, h - 33, 70, 20), "Create", true, !name.is_empty()) || (fr.enter && !name.is_empty());
            if ui.button(Rect::new(lx + 324, h - 33, 70, 20), "Cancel") || ui.key(crate::x::Key::Escape) {
                self.new_folder = None;
                ui.clear_focus();
            } else if ok {
                let p = self.dir.join(&name);
                match std::fs::create_dir(&p) {
                    Ok(_) => {
                        self.new_folder = None;
                        ui.clear_focus();
                        self.load();
                        if let Some(i) = self.entries.iter().position(|e| e.name == name) {
                            self.select_one(i);
                        }
                        self.error.clear();
                    }
                    Err(e) => self.error = format!("Couldn't make the folder: {e}"),
                }
            }
            if let Some(i) = show_balloon {
                if let Some(e) = self.entries.get(i) {
                    let t = e.name.clone();
                    balloon(ui.c, mx, my, w, h, &t);
                }
            }
            return None;
        }

        // ---- buttons ----
        let label = if self.save.is_some() {
            "Save"
        } else if self.opts.folder {
            "Choose"
        } else {
            "Open"
        };
        let dir_sel = matches!(&sel[..], [e] if e.dir);
        let can = if let Some(b) = &self.save { !b.text.trim().is_empty() } else { self.opts.folder || !sel.is_empty() };
        let ok = ui.button_ex(Rect::new(w - 96, h - 32, 86, 20), if dir_sel && !self.opts.folder && self.save.is_none() { "Open" } else { label }, true, can) || (can && field_enter);
        if ui.cancel_button(Rect::new(w - 190, h - 32, 86, 20), "Cancel") {
            return Some(Outcome::File(self.tag.clone(), None));
        }
        if let Some(i) = show_balloon {
            if let Some(e) = self.entries.get(i) {
                let t = e.name.clone();
                balloon(ui.c, mx, my, w, h, &t);
            }
        }
        if let Some(i) = activate {
            let e = self.entries[i].clone();
            if e.dir {
                self.go(self.dir.join(&e.name));
                return None;
            }
            if self.save.is_none() && !self.opts.folder {
                return self.finish(vec![self.dir.join(&e.name)]);
            }
        }
        let enter = self.save.is_none() && ui.key(crate::x::Key::Enter) && can;
        if ok || enter {
            return self.choose(sel);
        }
        None
    }
    fn cancel(&mut self) -> Option<Outcome> {
        Some(Outcome::File(self.tag.clone(), None))
    }
}

impl FileDialog {
    fn finish(&self, paths: Vec<PathBuf>) -> Option<Outcome> {
        if self.opts.multiple {
            Some(Outcome::Files(self.tag.clone(), paths))
        } else {
            Some(Outcome::File(self.tag.clone(), paths.into_iter().next()))
        }
    }

    fn choose(&mut self, sel: Vec<Entry>) -> Option<Outcome> {
        if let Some(buf) = &self.save {
            let name = buf.text.trim().to_string();
            let p = self.dir.join(&name);
            if p.is_dir() {
                self.go(p);
                return None;
            }
            return Some(Outcome::File(self.tag.clone(), Some(p)));
        }
        if self.opts.folder {
            let p = match &sel[..] {
                [e] if e.dir => self.dir.join(&e.name),
                _ => self.dir.clone(),
            };
            return self.finish(vec![p]);
        }
        if let [e] = &sel[..] {
            if e.dir {
                self.go(self.dir.join(&e.name));
                return None;
            }
        }
        let files: Vec<PathBuf> = sel.iter().filter(|e| !e.dir).map(|e| self.dir.join(&e.name)).collect();
        if files.is_empty() {
            return None;
        }
        self.finish(files)
    }
}
