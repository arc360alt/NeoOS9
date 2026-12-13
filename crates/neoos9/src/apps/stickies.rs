//! Stickies: coloured notes that stay on the desktop.

use super::{common_menu, read_state, write_state};
use neoui::{App, Cx, Menu, MenuItem, TextBuf, Ui, WinId, WinKind, WindowSpec};
use platinum::{font, icons, Rect};

const COLORS: &[(&str, u32)] = &[("Yellow", 0xFFFF_FF99), ("Blue", 0xFFCC_E6FF), ("Green", 0xFFCC_FFCC), ("Pink", 0xFFFF_CCE6), ("Purple", 0xFFE6_CCFF), ("Gray", 0xFFE6_E6E6)];

struct Note {
    id: WinId,
    buf: TextBuf,
    color: usize,
    big: bool,
}

pub struct Stickies {
    notes: Vec<Note>,
    dirty: bool,
    sig: String,
}

pub fn run() {
    neoui::run("Stickies", "NeoOS9-Stickies", icons::icon("clipping", 32), |cx| {
        let mut s = Stickies { notes: vec![], dirty: false, sig: String::new() };
        let data = read_state("stickies").unwrap_or_default();
        for rec in data.split('\u{1e}').filter(|r| !r.trim().is_empty()) {
            let (head, text) = rec.split_once('\n').unwrap_or((rec, ""));
            let f: Vec<i32> = head.split('\t').filter_map(|v| v.trim().parse().ok()).collect();
            if f.len() >= 5 {
                s.add(cx, text, Some((f[0], f[1], f[2], f[3])), f[4] as usize, f.get(5).copied().unwrap_or(0) == 1);
            }
        }
        if s.notes.is_empty() {
            s.add(cx, "Welcome to Stickies!\n\nUse Stickies to write short notes. They stay where you put them, and their text is saved automatically.\n\nChoose New Note from the File menu to make another one, and pick a colour from the Color menu.", Some((560, 80, 230, 170)), 0, false);
        }
        cx.set_timer(2000);
        s
    });
}

impl Stickies {
    fn add(&mut self, cx: &mut Cx, text: &str, geo: Option<(i32, i32, i32, i32)>, color: usize, big: bool) {
        let n = self.notes.len() as i32;
        let (x, y, w, h) = geo.unwrap_or((520 + (n % 6) * 18, 90 + (n % 6) * 18, 210, 150));
        let color = color.min(COLORS.len() - 1);
        let id = cx.open_window(WindowSpec::new("", w, h).kind(WinKind::Utility).at(x, y).min(90, 50).bg(COLORS[color].1));
        self.notes.push(Note { id, buf: TextBuf::multiline(text), color, big });
        self.dirty = true;
    }

    fn save(&mut self, cx: &Cx) {
        let mut out = String::new();
        for n in &self.notes {
            let (x, y) = cx.window_origin(n.id);
            let (w, h) = cx.size(n.id);
            out.push_str(&format!("{x}\t{y}\t{w}\t{h}\t{}\t{}\n{}\u{1e}", n.color, n.big as u8, n.buf.text.replace('\u{1e}', "")));
        }
        if out != self.sig {
            write_state("stickies", &out);
            self.sig = out;
        }
        self.dirty = false;
    }

    fn idx(&self, w: WinId) -> Option<usize> {
        self.notes.iter().position(|n| n.id == w)
    }
}

impl App for Stickies {
    fn ui(&mut self, ui: &mut Ui) {
        let Some(i) = self.idx(ui.win) else { return };
        let (w, h) = (ui.w, ui.h);
        let n = &mut self.notes[i];
        ui.paper = COLORS[n.color].1;
        let f = if n.big { font::system() } else { font::views() };
        let v = n.buf.version;
        ui.text_editor(Rect::new(-1, -1, w + 2, h + 2), &mut n.buf, f, true, true);
        if n.buf.version != v {
            self.dirty = true;
        }
    }

    fn tick(&mut self, cx: &mut Cx) {
        self.save(cx);
        cx.set_timer(2000);
    }

    fn menus(&mut self, win: WinId) -> Vec<Menu> {
        let n = self.idx(win).map(|i| &self.notes[i]);
        let color = n.map(|n| n.color).unwrap_or(0);
        let big = n.map(|n| n.big).unwrap_or(false);
        let p = n.map(|n| (n.buf.can_undo(), n.buf.has_selection())).unwrap_or((false, false));
        vec![
            Menu::new(
                "File",
                vec![
                    MenuItem::new("st.new", "New Note").key("N"),
                    MenuItem::new("st.close", "Close Note…").key("W"),
                    MenuItem::sep(),
                    MenuItem::new("st.export", "Export Text…"),
                    MenuItem::sep(),
                    MenuItem::new("app.quit", "Quit").key("Q"),
                ],
            ),
            neoui::std_menus::edit(p.0, p.1, true),
            Menu::new("Note", vec![MenuItem::new("st.small", "Small Text").checked(!big), MenuItem::new("st.big", "Large Text").checked(big)]),
            Menu::new("Color", COLORS.iter().enumerate().map(|(i, (name, _))| MenuItem::new(&format!("st.color.{i}"), name).checked(i == color)).collect()),
            super::help_menu("Stickies"),
        ]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        let i = self.idx(win);
        match id {
            "st.new" => {
                let color = i.map(|i| self.notes[i].color).unwrap_or(0);
                self.add(cx, "", None, color, false);
            }
            "st.close" => self.close(cx, win),
            "st.small" | "st.big" => {
                if let Some(i) = i {
                    self.notes[i].big = id == "st.big";
                }
            }
            "st.export" => {
                if i.is_some() {
                    cx.ask_save(Some(win), &format!("export:{win}"), None, "Sticky Note.txt");
                }
            }
            "app.quit" => {
                self.save(cx);
                cx.quit();
            }
            _ => {
                if let (Some(i), Some(c)) = (i, id.strip_prefix("st.color.").and_then(|c| c.parse::<usize>().ok())) {
                    // The window background is fixed when it opens, so reopen in place.
                    let (x, y) = cx.window_origin(win);
                    let (w, h) = cx.size(win);
                    let text = self.notes[i].buf.text.clone();
                    let big = self.notes[i].big;
                    self.notes.remove(i);
                    cx.close(win);
                    self.add(cx, &text, Some((x, y, w, h)), c, big);
                } else {
                    common_menu(cx, win, id, "Stickies", "Notes that stay on your desktop. Their text, colour and position are saved automatically.");
                }
            }
        }
        self.dirty = true;
        self.save(cx);
        cx.redraw_all();
    }

    fn close(&mut self, cx: &mut Cx, win: WinId) {
        let Some(i) = self.idx(win) else { return };
        if self.notes[i].buf.text.trim().is_empty() {
            self.notes.remove(i);
            cx.close(win);
            self.save(cx);
            if self.notes.is_empty() {
                cx.quit();
            }
        } else {
            cx.alert(Some(win), &format!("del:{win}"), "caution", "Delete this note?", "Its text will be lost. To keep it, export it first.", &["Delete", "Cancel"]);
        }
    }

    fn alert_result(&mut self, cx: &mut Cx, tag: &str, button: usize) {
        if let Some(w) = tag.strip_prefix("del:").and_then(|w| w.parse::<WinId>().ok()) {
            if button == 0 {
                if let Some(i) = self.idx(w) {
                    self.notes.remove(i);
                    cx.close(w);
                    self.save(cx);
                    if self.notes.is_empty() {
                        cx.quit();
                    }
                }
            }
        }
    }

    fn file_result(&mut self, cx: &mut Cx, tag: &str, path: Option<std::path::PathBuf>) {
        if let (Some(w), Some(p)) = (tag.strip_prefix("export:").and_then(|w| w.parse::<WinId>().ok()), path) {
            if let Some(i) = self.idx(w) {
                if let Err(e) = std::fs::write(&p, &self.notes[i].buf.text) {
                    cx.alert(Some(w), "err", "stop", "The note could not be exported.", &e.to_string(), &["OK"]);
                }
            }
        }
    }

    fn resized(&mut self, _cx: &mut Cx, _win: WinId, _w: i32, _h: i32) {
        self.dirty = true;
    }
}
