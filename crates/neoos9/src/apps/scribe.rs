//! Scribe: a text editor in the spirit of SimpleText, with a few modern
//! comforts: any font size (⌘+ and ⌘-), Markdown formatting commands and a
//! live Markdown preview.

use super::markdown::{self as md, Block, Fonts, Images, Layout};
use super::{common_menu, read_state, write_state};
use neoui::{App, Cx, Menu, MenuItem, TextBuf, Ui, WinId, WindowSpec};
use platinum::cursors::Shape;
use platinum::font::{self, Face};
use platinum::{gray, icons, Color, Rect, BLACK, WHITE};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum View {
    Text,
    Split,
    Preview,
}

const FACES: &[(Face, &str, &str)] = &[
    (Face::Views, "views", "Platinum Views"),
    (Face::System, "system", "Platinum System"),
    (Face::Sans, "sans", "Sans Serif"),
    (Face::Serif, "serif", "Serif"),
    (Face::Mono, "mono", "Monospace"),
];

fn face_id(f: Face) -> &'static str {
    FACES.iter().find(|x| x.0 == f).map(|x| x.1).unwrap_or("sans")
}

fn face_label(f: Face) -> String {
    let base = FACES.iter().find(|x| x.0 == f).map(|x| x.2).unwrap_or("Sans Serif");
    match f.file().and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_string())) {
        Some(stem) => format!("{base} ({})", stem.trim_end_matches("-Regular").replace('-', " ")),
        None => base.to_string(),
    }
}

/// The sizes offered for a face: bitmaps only at whole multiples.
fn sizes(f: Face) -> Vec<i32> {
    match f {
        Face::Views | Face::System => (1..=6).map(|n| n * f.native()).collect(),
        _ => vec![9, 10, 11, 12, 13, 14, 16, 18, 20, 24, 28, 32, 36, 48, 64, 72],
    }
}

fn default_size(f: Face) -> i32 {
    if f.is_bitmap() {
        f.native()
    } else {
        14
    }
}

struct Prefs {
    face: Face,
    size: i32,
    md_view: View,
}

fn load_prefs() -> Prefs {
    let st = read_state("scribe").unwrap_or_default();
    let mut it = st.split_whitespace();
    let face = it.next().and_then(|id| FACES.iter().find(|f| f.1 == id)).map(|f| f.0).unwrap_or(Face::Sans);
    let size = it.next().and_then(|s| s.parse().ok()).unwrap_or(default_size(face));
    let md_view = match it.next() {
        Some("text") => View::Text,
        Some("preview") => View::Preview,
        _ => View::Split,
    };
    Prefs { face, size, md_view }
}

fn save_prefs(p: &Prefs) {
    let v = match p.md_view {
        View::Text => "text",
        View::Split => "split",
        View::Preview => "preview",
    };
    write_state("scribe", &format!("{} {} {v}\n", face_id(p.face), p.size));
}

struct Doc {
    id: WinId,
    path: Option<PathBuf>,
    buf: TextBuf,
    saved_version: u64,
    wrap: bool,
    face: Face,
    size: i32,
    view: View,
    /// Colour Markdown syntax in the text.
    markdown: bool,
    read_only: bool,
    /// Close after the pending save finishes.
    closing: bool,
    // Markdown caches, by text version.
    tints: (u64, Vec<(usize, usize, Color)>),
    blocks: (u64, Vec<Block>),
    layout: Layout,
    images: Images,
    pscroll: i32,
    last_escroll: i32,
    split: f32,
    dragging_split: bool,
}

impl Doc {
    fn dirty(&self) -> bool {
        self.buf.version != self.saved_version
    }
    fn title(&self, n: usize) -> String {
        match &self.path {
            Some(p) => p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string()),
            None if n == 0 => "untitled".into(),
            None => format!("untitled {}", n + 1),
        }
    }
}

pub struct Scribe {
    docs: Vec<Doc>,
    untitled: usize,
    quitting: bool,
    prefs: Prefs,
}

pub fn run(args: Vec<String>) {
    neoui::run("Scribe", "NeoOS9-Scribe", icons::icon("doc-text", 32), move |cx| {
        let mut s = Scribe { docs: vec![], untitled: 0, quitting: false, prefs: load_prefs() };
        let files: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
        if files.is_empty() {
            s.new_doc(cx, None);
        }
        for f in files {
            s.open(cx, Path::new(f));
        }
        s
    });
}

impl Scribe {
    fn new_doc(&mut self, cx: &mut Cx, path: Option<PathBuf>) -> usize {
        let n = self.docs.len() as i32;
        let markdown = path.as_deref().map(md::is_markdown_path).unwrap_or(false);
        let p = &self.prefs;
        let mut d = Doc {
            id: 0,
            path,
            buf: TextBuf::multiline(""),
            saved_version: 0,
            wrap: true,
            face: p.face,
            size: p.size,
            view: if markdown { p.md_view } else { View::Text },
            markdown,
            read_only: false,
            closing: false,
            tints: (u64::MAX, vec![]),
            blocks: (u64::MAX, vec![]),
            layout: Layout::default(),
            images: Images::default(),
            pscroll: 0,
            last_escroll: 0,
            split: 0.5,
            dragging_split: false,
        };
        if d.path.is_none() {
            self.untitled += 1;
        }
        let title = d.title(self.untitled.saturating_sub(1));
        let w = if d.view == View::Split { 900 } else { 560 };
        d.id = cx.open_window(WindowSpec::new(&title, w, 480).at(60 + (n % 8) * 22, 50 + (n % 8) * 22).min(200, 120).bg(WHITE).icon(icons::icon("doc-text", 32)));
        d.saved_version = d.buf.version;
        self.docs.push(d);
        self.docs.len() - 1
    }

    fn open(&mut self, cx: &mut Cx, p: &Path) {
        if let Some(d) = self.docs.iter().find(|d| d.path.as_deref() == Some(p)) {
            cx.activate(d.id);
            return;
        }
        let bytes = match std::fs::read(p) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Opening a new file name creates it on save.
                let i = self.new_doc(cx, Some(p.to_path_buf()));
                cx.set_title(self.docs[i].id, &self.docs[i].title(0));
                return;
            }
            Err(e) => {
                cx.alert(None, "err", "stop", &format!("“{}” could not be opened.", p.display()), &e.to_string(), &["OK"]);
                return;
            }
        };
        if bytes.len() > 16 * 1024 * 1024 {
            cx.alert(None, "err", "stop", "This document is too large for Scribe.", "Scribe opens text files up to 16 MB.", &["OK"]);
            return;
        }
        let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n").replace('\t', "    ");
        // Reuse an empty untitled window.
        let i = match self.docs.iter().position(|d| d.path.is_none() && !d.dirty() && d.buf.text.is_empty()) {
            Some(i) => {
                self.docs[i].path = Some(p.to_path_buf());
                if md::is_markdown_path(p) {
                    self.docs[i].markdown = true;
                    self.docs[i].view = self.prefs.md_view;
                    if self.prefs.md_view == View::Split {
                        cx.resize(self.docs[i].id, 900, 480);
                    }
                }
                i
            }
            None => self.new_doc(cx, Some(p.to_path_buf())),
        };
        let d = &mut self.docs[i];
        d.buf = TextBuf::multiline(&text);
        d.saved_version = d.buf.version;
        d.read_only = std::fs::metadata(p).map(|m| m.permissions().readonly()).unwrap_or(false);
        cx.set_title(d.id, &d.title(0));
        cx.activate(d.id);
    }

    fn idx(&self, win: WinId) -> Option<usize> {
        self.docs.iter().position(|d| d.id == win)
    }

    fn save(&mut self, cx: &mut Cx, i: usize, ask: bool) {
        let d = &self.docs[i];
        match (&d.path, ask) {
            (Some(p), false) => {
                let p = p.clone();
                self.write(cx, i, &p);
            }
            _ => {
                let dir = d.path.as_ref().and_then(|p| p.parent().map(|p| p.to_path_buf())).or_else(|| Some(platinum::theme::home().join("Documents")).filter(|p| p.is_dir()));
                let name = d.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "untitled.txt".into());
                cx.ask_save(Some(d.id), &format!("save:{}", d.id), dir, &name);
            }
        }
    }

    fn write(&mut self, cx: &mut Cx, i: usize, p: &Path) {
        let d = &mut self.docs[i];
        let mut text = d.buf.text.clone();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        match std::fs::write(p, text) {
            Ok(()) => {
                d.path = Some(p.to_path_buf());
                if md::is_markdown_path(p) {
                    d.markdown = true;
                }
                d.saved_version = d.buf.version;
                cx.set_title(d.id, &d.title(0));
                if d.closing {
                    let id = d.id;
                    self.docs.remove(i);
                    cx.close(id);
                    self.continue_quit(cx);
                }
            }
            Err(e) => {
                d.closing = false;
                self.quitting = false;
                cx.alert(Some(d.id), "err", "stop", &format!("“{}” could not be saved.", p.display()), &e.to_string(), &["OK"]);
            }
        }
    }

    fn try_close(&mut self, cx: &mut Cx, i: usize) -> bool {
        let d = &mut self.docs[i];
        if d.dirty() && !(d.path.is_none() && d.buf.text.is_empty()) {
            cx.activate(d.id);
            let name = d.title(0);
            cx.alert(Some(d.id), &format!("close:{}", d.id), "caution", &format!("Save changes to the document “{name}” before closing?"), "", &["Save", "Cancel", "Don't Save"]);
            false
        } else {
            let id = d.id;
            self.docs.remove(i);
            cx.close(id);
            true
        }
    }

    fn continue_quit(&mut self, cx: &mut Cx) {
        if !self.quitting {
            return;
        }
        while !self.docs.is_empty() {
            if !self.try_close(cx, 0) {
                return;
            }
        }
        cx.quit();
    }
}

impl Scribe {
    /// Draw the Markdown preview in `r`; returns a link that was clicked.
    fn preview(ui: &mut Ui, d: &mut Doc, r: Rect) -> Option<String> {
        let sbw = platinum::widgets::SB;
        if d.blocks.0 != d.buf.version {
            d.blocks = (d.buf.version, md::parse(&d.buf.text));
        }
        let fonts = Fonts::new(d.face, d.size);
        let cw = r.w - sbw;
        let key = (d.buf.version, cw, d.size, d.face as u8);
        if d.layout.key != key {
            let dir = d.path.as_ref().and_then(|p| p.parent().map(|p| p.to_path_buf()));
            d.layout = md::layout(&d.blocks.1, &fonts, cw, dir.as_deref(), &mut d.images);
            d.layout.key = key;
        }
        let max = (d.layout.height - r.h).max(0);
        // Follow the editor's scrolling in split view.
        if d.view == View::Split && d.buf.scroll_y != d.last_escroll {
            d.last_escroll = d.buf.scroll_y;
            let f = font::sized(d.face, d.size);
            let lines = d.buf.text.matches('\n').count().max(1) as f32;
            let frac = (d.buf.scroll_y as f32 / (lines * f.height as f32 - r.h as f32).max(1.0)).clamp(0.0, 1.0);
            d.pscroll = (frac * max as f32) as i32;
        }
        let sc = ui.take_scroll(r);
        if sc != 0 {
            d.pscroll += sc * 40;
        }
        d.pscroll = d.pscroll.clamp(0, max);
        let view = Rect::new(r.x, r.y, cw, r.h);
        ui.fill(view, WHITE);
        ui.c.push_clip(view);
        md::draw(ui.c, &d.layout, r.x, r.y, d.pscroll, r.h, &mut d.images);
        ui.c.pop();
        let mut v = d.pscroll;
        if ui.scrollbar(Rect::new(r.right() - sbw, r.y - 1, sbw + 1, r.h + 2), true, &mut v, max, r.h, 20) {
            d.pscroll = v;
        }
        // Links and task boxes.
        let to_view = |rr: &Rect| rr.offset(r.x, r.y - d.pscroll).intersect(&view);
        for (lr, _) in &d.layout.links {
            let vr = to_view(lr);
            if !vr.is_empty() {
                ui.cursor_rect(vr, Shape::Hand);
            }
        }
        if ui.pressed_in(view) {
            let (mx, my) = ui.mouse();
            if let Some((_, url)) = d.layout.links.iter().find(|(lr, _)| to_view(lr).contains(mx, my)) {
                return Some(url.clone());
            }
            if let Some(&(_, line)) = d.layout.checks.iter().find(|(cr, _)| to_view(cr).contains(mx, my)) {
                if !d.read_only {
                    toggle_task_in(&mut d.buf, line);
                    ui.changed();
                }
            }
        }
        None
    }

    fn follow_link(&mut self, cx: &mut Cx, i: usize, url: &str) {
        if url.starts_with('#') {
            return;
        }
        if url.contains("://") || url.starts_with("mailto:") {
            neoui::xdg::open_url(url);
            return;
        }
        let rel = url.split('#').next().unwrap_or(url);
        let p = match self.docs[i].path.as_ref().and_then(|p| p.parent()) {
            Some(dir) if !rel.starts_with('/') => dir.join(rel),
            _ => PathBuf::from(rel),
        };
        if md::is_markdown_path(&p) || p.extension().map(|e| e == "txt").unwrap_or(false) {
            self.open(cx, &p);
        } else if p.exists() {
            neoui::xdg::open_file(&p);
        } else {
            cx.beep();
        }
    }

    fn zoom(&mut self, i: usize, dir: i32) {
        let d = &mut self.docs[i];
        let list = sizes(d.face);
        let cur = d.size;
        d.size = match dir {
            0 => default_size(d.face),
            1 => list.iter().copied().find(|&s| s > cur).unwrap_or(cur),
            _ => list.iter().rev().copied().find(|&s| s < cur).unwrap_or(cur),
        };
        self.prefs.size = d.size;
        save_prefs(&self.prefs);
    }

    fn set_face(&mut self, i: usize, face: Face) {
        let d = &mut self.docs[i];
        let list = sizes(face);
        // Keep about the same size.
        let cur = d.size;
        d.size = list.iter().copied().min_by_key(|s| (s - cur).abs()).unwrap_or(default_size(face));
        d.face = face;
        self.prefs.face = face;
        self.prefs.size = d.size;
        save_prefs(&self.prefs);
    }
}

/// Wrap the selection in a Markdown marker, or unwrap it.
fn wrap_sel(buf: &mut TextBuf, open: &str, close: &str) {
    let (a, b) = buf.sel_range();
    let t = &buf.text;
    if a >= open.len() && t[..a].ends_with(open) && t[b..].starts_with(close) {
        let inner = t[a..b].to_string();
        buf.anchor = a - open.len();
        buf.cursor = b + close.len();
        buf.insert(&inner);
        buf.anchor = a - open.len();
        buf.cursor = buf.anchor + inner.len();
        return;
    }
    let inner = t[a..b].to_string();
    buf.insert(&format!("{open}{inner}{close}"));
    buf.anchor = a + open.len();
    buf.cursor = buf.anchor + inner.len();
}

/// Rewrite each line touched by the selection.
fn map_lines(buf: &mut TextBuf, f: impl Fn(usize, &str) -> String) {
    let (a, b) = buf.sel_range();
    let (ls, le) = md::line_span(&buf.text, a, b);
    let new: Vec<String> = buf.text[ls..le].split('\n').enumerate().map(|(k, l)| f(k, l)).collect();
    let new = new.join("\n");
    buf.anchor = ls;
    buf.cursor = le;
    buf.insert(&new);
    buf.anchor = ls;
    buf.cursor = ls + new.len();
}

/// Toggle a line prefix (list, quote, heading) on the selected lines.
fn toggle_prefix(buf: &mut TextBuf, prefix: impl Fn(usize) -> String, is: impl Fn(&str) -> bool) {
    let (a, b) = buf.sel_range();
    let (ls, le) = md::line_span(&buf.text, a, b);
    let all = buf.text[ls..le].split('\n').filter(|l| !l.trim().is_empty()).all(|l| is(l.trim_start()));
    map_lines(buf, |k, l| {
        if l.trim().is_empty() && le > ls {
            return l.to_string();
        }
        let ind = &l[..l.len() - l.trim_start().len()];
        let body = md::strip_prefix(l);
        if all {
            format!("{ind}{body}")
        } else {
            format!("{ind}{}{body}", prefix(k))
        }
    });
}

fn toggle_task_in(buf: &mut TextBuf, line: usize) {
    let start: usize = buf.text.split('\n').take(line).map(|l| l.len() + 1).sum();
    let l = buf.text[start..].split('\n').next().unwrap_or("");
    let t = l.trim_start();
    let at = start + (l.len() - t.len()) + t.find('[').unwrap_or(0);
    let Some(cur) = buf.text.get(at..at + 3) else { return };
    let new = if cur == "[ ]" { "[x]" } else { "[ ]" };
    let (ca, cc) = (buf.anchor, buf.cursor);
    buf.anchor = at;
    buf.cursor = at + 3;
    buf.insert(new);
    buf.anchor = ca;
    buf.cursor = cc;
}

impl App for Scribe {
    fn ui(&mut self, ui: &mut Ui) {
        let Some(i) = self.idx(ui.win) else { return };
        let (w, h) = (ui.w, ui.h);
        // ⌘-scroll zooms, as in modern editors.
        if ui.mods().cmd() && ui.scroll() != 0 {
            let s = ui.take_scroll(Rect::new(0, 0, w, h));
            self.zoom(i, if s < 0 { 1 } else { -1 });
            ui.changed();
        }
        let d = &mut self.docs[i];
        let f = font::sized(d.face, d.size);
        let before = d.buf.version;
        let (er, pr) = match d.view {
            View::Text => (Some(Rect::new(-1, -1, w + 2, h + 2)), None),
            View::Preview => (None, Some(Rect::new(0, 0, w, h))),
            View::Split => {
                let sx = ((w as f32 * d.split) as i32).clamp(120, (w - 120).max(120));
                let div = Rect::new(sx - 3, 0, 7, h);
                ui.cursor_rect(div, Shape::HResize);
                if ui.pressed_in(div) {
                    d.dragging_split = true;
                    ui.cancel_press();
                }
                if d.dragging_split {
                    if ui.mouse_down() {
                        d.split = (ui.mouse().0 as f32 / w.max(1) as f32).clamp(0.15, 0.85);
                        ui.changed();
                    } else {
                        d.dragging_split = false;
                    }
                }
                ui.fill(Rect::new(sx, 0, 2, h), gray(0xD));
                ui.c.vline(sx + 2, 0, h, BLACK);
                (Some(Rect::new(-1, -1, sx + 1, h + 2)), Some(Rect::new(sx + 3, 0, w - sx - 3, h)))
            }
        };
        if let Some(er) = er {
            if d.markdown && d.tints.0 != d.buf.version {
                d.tints = (d.buf.version, md::tints(&d.buf.text));
            }
            let tints: &[(usize, usize, Color)] = if d.markdown { &d.tints.1 } else { &[] };
            ui.text_editor_tinted(er, &mut d.buf, f, !d.read_only, d.wrap, tints);
        }
        if d.buf.version != before && before == d.saved_version {
            // First change: menus (Save) need refreshing.
            ui.changed();
        }
        if let Some(pr) = pr {
            if let Some(open) = Self::preview(ui, d, pr) {
                self.follow_link(ui.cx, i, &open);
            }
        }
    }

    fn menus(&mut self, win: WinId) -> Vec<Menu> {
        let d = self.idx(win).map(|i| &self.docs[i]);
        let dirty = d.map(|d| d.dirty()).unwrap_or(false);
        let has_sel = d.map(|d| d.buf.has_selection()).unwrap_or(false);
        let can_undo = d.map(|d| d.buf.can_undo()).unwrap_or(false);
        let editable = d.map(|d| !d.read_only).unwrap_or(false);
        let wrap = d.map(|d| d.wrap).unwrap_or(true);
        let face = d.map(|d| d.face).unwrap_or(Face::Sans);
        let size = d.map(|d| d.size).unwrap_or(14);
        let view = d.map(|d| d.view).unwrap_or(View::Text);
        let mdown = d.map(|d| d.markdown).unwrap_or(false);
        let has_path = d.map(|d| d.path.is_some()).unwrap_or(false);
        let mut edit = neoui::std_menus::edit(can_undo, has_sel, editable);
        edit.items.insert(1, MenuItem::new("edit.redo", "Redo").key("shift+Z"));
        vec![
            Menu::new(
                "File",
                vec![
                    MenuItem::new("f.new", "New").key("N"),
                    MenuItem::new("f.open", "Open…").key("O"),
                    MenuItem::sep(),
                    MenuItem::new("f.close", "Close").key("W"),
                    MenuItem::new("f.save", "Save").key("S").enabled(dirty || !has_path),
                    MenuItem::new("f.save_as", "Save As…").key("shift+S"),
                    MenuItem::new("f.revert", "Revert").enabled(dirty && has_path),
                    MenuItem::sep(),
                    MenuItem::new("f.reveal", "Show in Seeker").enabled(has_path),
                    MenuItem::sep(),
                    MenuItem::new("f.print", "Print…").key("P"),
                    MenuItem::sep(),
                    MenuItem::new("f.quit", "Quit").key("Q"),
                ],
            ),
            edit,
            Menu::new(
                "Format",
                vec![
                    MenuItem::new("", "Font").sub(FACES.iter().map(|f| MenuItem::new(&format!("fmt.face:{}", f.1), &face_label(f.0)).checked(f.0 == face)).collect()),
                    MenuItem::new("", "Size").sub(sizes(face).iter().map(|&s| MenuItem::new(&format!("fmt.size:{s}"), &format!("{s} Point")).checked(s == size)).collect()),
                    MenuItem::sep(),
                    MenuItem::new("fmt.bigger", "Bigger Text").key("=").enabled(sizes(face).last().map(|&m| size < m).unwrap_or(false)),
                    MenuItem::new("fmt.smaller", "Smaller Text").key("-").enabled(sizes(face).first().map(|&m| size > m).unwrap_or(false)),
                    MenuItem::new("fmt.actual", "Actual Size").key("0"),
                    MenuItem::sep(),
                    MenuItem::new("fmt.wrap", "Wrap to Window").checked(wrap),
                ],
            ),
            Menu::new(
                "Markdown",
                vec![
                    MenuItem::new("md.bold", "Bold").key("B").enabled(editable),
                    MenuItem::new("md.italic", "Italic").key("I").enabled(editable),
                    MenuItem::new("md.strike", "Strikethrough").enabled(editable),
                    MenuItem::new("md.code", "Code").key("E").enabled(editable),
                    MenuItem::new("md.link", "Link").key("K").enabled(editable),
                    MenuItem::sep(),
                    MenuItem::new("md.h1", "Heading 1").key("1").enabled(editable),
                    MenuItem::new("md.h2", "Heading 2").key("2").enabled(editable),
                    MenuItem::new("md.h3", "Heading 3").key("3").enabled(editable),
                    MenuItem::new("md.bullets", "Bulleted List").enabled(editable),
                    MenuItem::new("md.numbers", "Numbered List").enabled(editable),
                    MenuItem::new("md.tasks", "Task List").enabled(editable),
                    MenuItem::new("md.quote", "Quote").enabled(editable),
                    MenuItem::new("md.codeblock", "Code Block").enabled(editable),
                    MenuItem::new("md.rule", "Horizontal Rule").enabled(editable),
                    MenuItem::new("md.table", "Table").enabled(editable),
                    MenuItem::sep(),
                    MenuItem::new("md.view.text", "Text Only").checked(view == View::Text),
                    MenuItem::new("md.view.split", "Text and Preview").key("P").checked(view == View::Split),
                    MenuItem::new("md.view.preview", "Preview Only").key("shift+P").checked(view == View::Preview),
                    MenuItem::sep(),
                    MenuItem::new("md.syntax", "Colour Markdown Syntax").checked(mdown),
                ],
            ),
            Menu::new("Help", vec![MenuItem::new("help.about", "About Scribe…")]),
        ]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        let i = self.idx(win);
        match id {
            "f.new" => {
                self.new_doc(cx, None);
            }
            "f.print" => {
                if let Some(i) = i {
                    crate::printing::print_text(&self.docs[i].title(i), &self.docs[i].buf.text);
                }
            }
            "f.open" => {
                let dir = i.and_then(|i| self.docs[i].path.as_ref().and_then(|p| p.parent().map(|p| p.to_path_buf())));
                cx.ask_open(i.map(|i| self.docs[i].id), "open", dir);
            }
            "f.close" | "file.close" => {
                if let Some(i) = i {
                    self.try_close(cx, i);
                }
            }
            "f.save" => {
                if let Some(i) = i {
                    self.save(cx, i, false);
                }
            }
            "f.save_as" => {
                if let Some(i) = i {
                    self.save(cx, i, true);
                }
            }
            "f.revert" => {
                if let Some(i) = i {
                    cx.alert(Some(win), &format!("revert:{win}"), "caution", "Revert to the last saved version of this document?", "Your changes since then will be lost.", &["Revert", "Cancel"]);
                    let _ = i;
                }
            }
            "f.reveal" => {
                if let Some(p) = i.and_then(|i| self.docs[i].path.clone()) {
                    let exe = neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or("neoos9".into());
                    let _ = neoui::xdg::spawn(&[exe, "seeker".into(), p.to_string_lossy().to_string()], None);
                }
            }
            "f.quit" | "app.quit" => {
                self.quitting = true;
                self.continue_quit(cx);
            }
            "fmt.wrap" => {
                if let Some(i) = i {
                    let d = &mut self.docs[i];
                    d.wrap = !d.wrap;
                    d.buf.scroll_x = 0;
                }
            }
            "fmt.bigger" | "fmt.smaller" | "fmt.actual" => {
                if let Some(i) = i {
                    self.zoom(i, match id {
                        "fmt.bigger" => 1,
                        "fmt.smaller" => -1,
                        _ => 0,
                    });
                }
            }
            _ if id.starts_with("fmt.face:") || id.starts_with("fmt.size:") => {
                if let Some(i) = i {
                    if let Some(f) = id.strip_prefix("fmt.face:").and_then(|f| FACES.iter().find(|x| x.1 == f)) {
                        self.set_face(i, f.0);
                    }
                    if let Some(sz) = id.strip_prefix("fmt.size:").and_then(|s| s.parse().ok()) {
                        self.docs[i].size = sz;
                        self.prefs.size = sz;
                        save_prefs(&self.prefs);
                    }
                }
            }
            _ if id.starts_with("md.view.") || id == "md.syntax" => {
                if let Some(i) = i {
                    let d = &mut self.docs[i];
                    let old = d.view;
                    d.view = match id {
                        "md.view.text" => View::Text,
                        "md.view.split" => {
                            if d.view == View::Split {
                                View::Text
                            } else {
                                View::Split
                            }
                        }
                        "md.view.preview" => {
                            if d.view == View::Preview {
                                View::Text
                            } else {
                                View::Preview
                            }
                        }
                        _ => d.view,
                    };
                    if id == "md.syntax" {
                        d.markdown = !d.markdown;
                    } else {
                        d.markdown = true;
                        self.prefs.md_view = d.view;
                        save_prefs(&self.prefs);
                    }
                    // Make room for the preview.
                    let (w, h) = cx.size(win);
                    if d.view == View::Split && old != View::Split && w < 760 {
                        cx.resize(win, 900.max(w), h);
                    }
                }
            }
            _ if id.starts_with("md.") => {
                if let Some(i) = i {
                    let d = &mut self.docs[i];
                    if d.read_only {
                        cx.beep();
                        return;
                    }
                    d.markdown = true;
                    let b = &mut d.buf;
                    match id {
                        "md.bold" => wrap_sel(b, "**", "**"),
                        "md.italic" => wrap_sel(b, "*", "*"),
                        "md.strike" => wrap_sel(b, "~~", "~~"),
                        "md.code" => wrap_sel(b, "`", "`"),
                        "md.link" => {
                            let (a, e) = b.sel_range();
                            let text = b.text[a..e].to_string();
                            if text.starts_with("http://") || text.starts_with("https://") {
                                b.insert(&format!("[]({text})"));
                                b.anchor = a + 1;
                                b.cursor = a + 1;
                            } else {
                                b.insert(&format!("[{text}](https://)"));
                                b.anchor = a + text.len() + 3;
                                b.cursor = b.anchor + 8;
                            }
                        }
                        "md.h1" | "md.h2" | "md.h3" => {
                            let n = (id.as_bytes()[4] - b'0') as usize;
                            let marks = format!("{} ", "#".repeat(n));
                            toggle_prefix(b, |_| marks.clone(), |l| l.starts_with(&marks) && !l[n..].starts_with('#'));
                        }
                        "md.bullets" => toggle_prefix(b, |_| "- ".into(), |l| (l.starts_with("- ") || l.starts_with("* ")) && !l[2..].starts_with("[")),
                        "md.numbers" => toggle_prefix(b, |k| format!("{}. ", k + 1), |l| l.split_once(". ").map(|(n, _)| n.parse::<u32>().is_ok()).unwrap_or(false)),
                        "md.tasks" => toggle_prefix(b, |_| "- [ ] ".into(), |l| l.starts_with("- [ ] ") || l.starts_with("- [x] ")),
                        "md.quote" => toggle_prefix(b, |_| "> ".into(), |l| l.starts_with('>')),
                        "md.codeblock" => {
                            let (a, e) = b.sel_range();
                            let (ls, le) = md::line_span(&b.text, a, e);
                            let inner = b.text[ls..le].to_string();
                            b.anchor = ls;
                            b.cursor = le;
                            b.insert(&format!("```\n{inner}\n```"));
                            b.anchor = ls + 4;
                            b.cursor = ls + 4 + inner.len();
                        }
                        "md.rule" | "md.table" => {
                            let (_, e) = b.sel_range();
                            let (_, le) = md::line_span(&b.text, e, e);
                            b.anchor = le;
                            b.cursor = le;
                            b.insert(if id == "md.rule" { "\n\n---\n" } else { "\n\n| Column | Column |\n| ------ | ------ |\n| Cell   | Cell   |\n" });
                        }
                        _ => {}
                    }
                    b.reveal = true;
                }
            }
            "edit.redo" => {
                if let Some(i) = i {
                    self.docs[i].buf.redo();
                }
            }
            _ => {
                common_menu(cx, win, id, "Scribe", "A text editor for NeoOS 9.\n\nScribe edits plain text files of any kind: notes, configuration files and source code. Use ⌘+ and ⌘- (or ⌘ and the scroll wheel) to change the text size, and the Markdown menu to format text and show a live preview.");
            }
        }
        cx.redraw_all();
    }

    fn close(&mut self, cx: &mut Cx, win: WinId) {
        if let Some(i) = self.idx(win) {
            self.try_close(cx, i);
        } else {
            cx.close(win);
        }
    }

    fn alert_result(&mut self, cx: &mut Cx, tag: &str, button: usize) {
        if let Some(w) = tag.strip_prefix("close:").and_then(|w| w.parse::<WinId>().ok()) {
            let Some(i) = self.idx(w) else { return };
            match button {
                0 => {
                    self.docs[i].closing = true;
                    self.save(cx, i, false);
                }
                2 => {
                    self.docs.remove(i);
                    cx.close(w);
                    self.continue_quit(cx);
                }
                _ => self.quitting = false,
            }
        } else if let Some(w) = tag.strip_prefix("revert:").and_then(|w| w.parse::<WinId>().ok()) {
            if button == 0 {
                if let Some(i) = self.idx(w) {
                    if let Some(p) = self.docs[i].path.clone() {
                        if let Ok(t) = std::fs::read_to_string(&p) {
                            let d = &mut self.docs[i];
                            d.buf = TextBuf::multiline(&t);
                            d.saved_version = d.buf.version;
                        }
                    }
                }
            }
        }
        cx.redraw_all();
    }

    fn file_result(&mut self, cx: &mut Cx, tag: &str, path: Option<PathBuf>) {
        if tag == "open" {
            if let Some(p) = path {
                self.open(cx, &p);
            }
            return;
        }
        if let Some(w) = tag.strip_prefix("save:").and_then(|w| w.parse::<WinId>().ok()) {
            let Some(i) = self.idx(w) else { return };
            match path {
                Some(p) => self.write(cx, i, &p),
                None => {
                    self.docs[i].closing = false;
                    self.quitting = false;
                }
            }
        }
        cx.redraw_all();
    }
}
