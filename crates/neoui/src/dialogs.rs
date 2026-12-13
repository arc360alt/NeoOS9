//! Dialogs the runtime draws for applications: alerts, Open/Save and a
//! one-line text prompt.

use crate::text::TextBuf;
use crate::ui::{ListRow, ListState, Ui};
use platinum::font;
use platinum::icons;
use platinum::{gray, rgb, Canvas, Image, Rect, BLACK, WHITE};
use std::path::PathBuf;

pub enum Outcome {
    Alert(String, usize),
    File(String, Option<PathBuf>),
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

#[derive(Clone)]
struct Entry {
    name: String,
    dir: bool,
    icon: Image,
}

pub struct FileDialog {
    tag: String,
    dir: PathBuf,
    entries: Vec<Entry>,
    list: ListState,
    save: Option<TextBuf>,
    folder_mode: bool,
    path_choice: usize,
    show_hidden: bool,
}

impl FileDialog {
    pub fn new(tag: &str, dir: Option<PathBuf>, save: Option<String>) -> FileDialog {
        let dir = dir.filter(|d| d.is_dir()).unwrap_or_else(platinum::theme::home);
        let mut d = FileDialog {
            tag: tag.into(),
            dir,
            entries: vec![],
            list: ListState::default(),
            save: save.map(|s| {
                let mut b = TextBuf::new(&s);
                // Select the name without its extension.
                let stem = s.rfind('.').filter(|&i| i > 0).unwrap_or(s.len());
                b.anchor = 0;
                b.cursor = stem;
                b
            }),
            folder_mode: false,
            path_choice: 0,
            show_hidden: false,
        };
        d.load();
        d
    }
    pub fn new_folder(tag: &str, dir: Option<PathBuf>) -> FileDialog {
        let mut d = FileDialog::new(tag, dir, None);
        d.folder_mode = true;
        d.load();
        d
    }
    pub fn size(&self) -> (i32, i32) {
        (440, if self.save.is_some() { 360 } else { 330 })
    }

    fn load(&mut self) {
        self.entries.clear();
        let fold = icons::icon("folder", 16).unwrap_or_default();
        if let Ok(rd) = std::fs::read_dir(&self.dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with('.') && !self.show_hidden {
                    continue;
                }
                let dir = e.path().is_dir();
                if self.folder_mode && !dir {
                    continue;
                }
                let icon = if dir { fold.clone() } else { icons::icon_or_doc(crate::xdg::file_kind(&e.path()).1, 16) };
                self.entries.push(Entry { name, dir, icon });
            }
        }
        self.entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        self.list = ListState::default();
        self.path_choice = 0;
    }

    fn go(&mut self, p: PathBuf) {
        if p.is_dir() {
            self.dir = p;
            self.load();
        }
    }
}

impl Dialog for FileDialog {
    fn ui(&mut self, ui: &mut Ui) -> Option<Outcome> {
        let w = ui.w;
        let h = ui.h;
        // Path pop-up: this folder and its parents.
        let mut chain: Vec<PathBuf> = vec![];
        let mut p = Some(self.dir.as_path());
        while let Some(d) = p {
            chain.push(d.to_path_buf());
            p = d.parent();
        }
        let names: Vec<String> = chain.iter().map(|d| d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Hard Disk".into())).collect();
        let mut choice = self.path_choice;
        if ui.popup(Rect::new(16, 12, 220, 20), &names, &mut choice) {
            let target = chain[choice].clone();
            self.go(target);
        }
        // Shortcut buttons.
        let home = platinum::theme::home();
        if ui.button(Rect::new(w - 96, 12, 80, 20), "Home") {
            self.go(home.clone());
        }
        if ui.button(Rect::new(w - 96, 40, 80, 20), "Desktop") {
            self.go(home.join("Desktop"));
        }
        if ui.button(Rect::new(w - 96, 68, 80, 20), "Disk") {
            self.go(PathBuf::from("/"));
        }
        let mut hidden = self.show_hidden;
        if ui.checkbox(w - 96, 100, "Hidden", &mut hidden) {
            self.show_hidden = hidden;
            self.load();
        }
        let list_h = if self.save.is_some() { h - 160 } else { h - 100 };
        let rows: Vec<ListRow> = self.entries.iter().map(|e| ListRow { text: &e.name, icon: Some(&e.icon), enabled: true }).collect();
        let resp = ui.list(Rect::new(16, 42, w - 128, list_h), &rows, &mut self.list);
        drop(rows);
        let selected = self.list.selected.and_then(|i| self.entries.get(i)).cloned();
        if let (Some(e), Some(buf)) = (&selected, self.save.as_mut()) {
            if resp.changed && !e.dir {
                buf.set(&e.name);
                buf.select_all();
            }
        }
        if let Some(i) = resp.activated {
            let e = self.entries[i].clone();
            let path = self.dir.join(&e.name);
            if e.dir {
                self.go(path);
                return None;
            } else if self.save.is_none() && !self.folder_mode {
                return Some(Outcome::File(self.tag.clone(), Some(path)));
            }
        }
        // Save name.
        let mut field_enter = false;
        if let Some(buf) = self.save.as_mut() {
            let y = 42 + list_h + 14;
            ui.label(16, y + 15, "Save as:");
            let r = ui.text_field(Rect::new(80, y, w - 200, 22), buf);
            field_enter = r.enter;
        }
        // Buttons.
        let by = h - 34;
        let label = if self.save.is_some() {
            "Save"
        } else if self.folder_mode {
            "Choose"
        } else if selected.as_ref().map(|e| e.dir).unwrap_or(false) {
            "Open"
        } else {
            "Open"
        };
        let can = if let Some(b) = &self.save { !b.text.trim().is_empty() } else { self.folder_mode || selected.is_some() };
        let ok = ui.button_ex(Rect::new(w - 96, by, 80, 20), label, true, can) || (can && field_enter);
        if ui.cancel_button(Rect::new(w - 192, by, 80, 20), "Cancel") {
            return Some(Outcome::File(self.tag.clone(), None));
        }
        if self.save.is_none() && ui.key(crate::x::Key::Enter) && can {
            // Return opens the selection.
            return self.choose(selected);
        }
        if ok {
            return self.choose(selected);
        }
        let _ = gray(0);
        None
    }
    fn cancel(&mut self) -> Option<Outcome> {
        Some(Outcome::File(self.tag.clone(), None))
    }
}

impl FileDialog {
    fn choose(&mut self, selected: Option<Entry>) -> Option<Outcome> {
        if let Some(buf) = &self.save {
            let name = buf.text.trim().to_string();
            return Some(Outcome::File(self.tag.clone(), Some(self.dir.join(name))));
        }
        if self.folder_mode {
            let p = match selected {
                Some(e) if e.dir => self.dir.join(e.name),
                _ => self.dir.clone(),
            };
            return Some(Outcome::File(self.tag.clone(), Some(p)));
        }
        let e = selected?;
        let p = self.dir.join(&e.name);
        if e.dir {
            self.go(p);
            None
        } else {
            Some(Outcome::File(self.tag.clone(), Some(p)))
        }
    }
}
