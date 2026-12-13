//! Calculator: the little desk calculator.

use super::common_menu;
use neoui::{App, Cx, Key, Menu, MenuItem, Ui, WinId, WindowSpec, WinKind};
use platinum::widgets as pw;
use platinum::{font, gray, icons, Rect, BLACK, WHITE};

pub struct Calc {
    entry: String,
    acc: Option<f64>,
    op: Option<char>,
    fresh: bool,
    error: bool,
    flash: Option<(char, std::time::Instant)>,
}

const KEYS: [[&str; 4]; 5] = [["C", "E", "=", "/"], ["7", "8", "9", "*"], ["4", "5", "6", "-"], ["1", "2", "3", "+"], ["0", "", ".", ""]];

pub fn run() {
    neoui::run("Calculator", "NeoOS9-Calculator", icons::icon("app-calculator", 32), |cx| {
        cx.open_window(WindowSpec::new("Calculator", 124, 168).kind(WinKind::Utility).fixed().at(120, 80));
        Calc { entry: "0".into(), acc: None, op: None, fresh: true, error: false, flash: None }
    });
}

fn fmt(v: f64) -> String {
    if !v.is_finite() {
        return "Error".into();
    }
    if v.abs() >= 1e12 || (v != 0.0 && v.abs() < 1e-9) {
        return format!("{v:.6e}");
    }
    let s = format!("{:.10}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    if s == "-0" {
        "0".into()
    } else {
        s
    }
}

impl Calc {
    fn value(&self) -> f64 {
        self.entry.parse().unwrap_or(0.0)
    }

    fn apply(&mut self) {
        let v = self.value();
        let r = match (self.acc, self.op) {
            (Some(a), Some('+')) => a + v,
            (Some(a), Some('-')) => a - v,
            (Some(a), Some('*')) => a * v,
            (Some(a), Some('/')) => {
                if v == 0.0 {
                    self.error = true;
                    f64::NAN
                } else {
                    a / v
                }
            }
            _ => v,
        };
        self.entry = fmt(r);
        self.acc = Some(r);
    }

    fn press(&mut self, k: char) {
        self.flash = Some((k, std::time::Instant::now()));
        if self.error && k != 'C' {
            return;
        }
        match k {
            '0'..='9' => {
                if self.fresh || self.entry == "0" {
                    self.entry.clear();
                }
                if self.entry.len() < 14 {
                    self.entry.push(k);
                }
                self.fresh = false;
            }
            '.' => {
                if self.fresh {
                    self.entry = "0".into();
                    self.fresh = false;
                }
                if !self.entry.contains('.') {
                    self.entry.push('.');
                }
            }
            '+' | '-' | '*' | '/' => {
                if !self.fresh || self.acc.is_none() {
                    if self.op.is_some() && self.acc.is_some() {
                        self.apply();
                    } else {
                        self.acc = Some(self.value());
                    }
                }
                self.op = Some(k);
                self.fresh = true;
            }
            '=' => {
                if self.op.is_some() {
                    self.apply();
                }
                self.op = None;
                self.acc = None;
                self.fresh = true;
            }
            'C' => {
                *self = Calc { entry: "0".into(), acc: None, op: None, fresh: true, error: false, flash: self.flash };
            }
            'E' => {
                self.entry = "0".into();
                self.fresh = true;
            }
            _ => {}
        }
    }
}

impl App for Calc {
    fn ui(&mut self, ui: &mut Ui) {
        let w = ui.w;
        // Display.
        let disp = Rect::new(8, 8, w - 16, 22);
        pw::sunken(ui.c, disp, WHITE);
        let f = font::system();
        let text = if self.error { "Error".to_string() } else { self.entry.clone() };
        let t = f.truncate(&text, disp.w - 8);
        let tw = f.width(&t);
        f.draw(ui.c, disp.right() - 5 - tw, disp.y + 16, &t, BLACK);
        // Keys.
        let (kw, kh, gap) = (24, 21, 3);
        let x0 = 8;
        let y0 = 38;
        let flash = self.flash.filter(|(_, t)| t.elapsed().as_millis() < 120).map(|f| f.0);
        let mut pressed = None;
        for (r, row) in KEYS.iter().enumerate() {
            for (c, &k) in row.iter().enumerate() {
                if k.is_empty() {
                    continue;
                }
                let mut rect = Rect::new(x0 + c as i32 * (kw + gap), y0 + r as i32 * (kh + gap), kw, kh);
                if k == "0" {
                    rect.w = kw * 2 + gap;
                }
                if r == 3 && c == 3 {
                    rect.h = kh * 2 + gap;
                }
                let ch = k.chars().next().unwrap();
                let held = ui.held(rect, 40 + (r * 4 + c) as u64) || flash == Some(ch);
                pw::bevel_button(ui.c, rect, held);
                f.draw_centered(ui.c, rect.x + rect.w / 2, rect.y + rect.h / 2 + 5, k, BLACK);
                if ui.clicked(rect, 40 + (r * 4 + c) as u64) {
                    pressed = Some(ch);
                }
            }
            // The tall + key also covers the empty cell below it.
        }
        let _ = gray(0);
        if let Some(k) = pressed {
            self.press(k);
            ui.changed();
        }
        for k in ui.keys() {
            if k.mods.cmd() {
                continue;
            }
            let ch = match k.key {
                Key::Enter => Some('='),
                Key::Escape => Some('C'),
                Key::Backspace | Key::Delete => Some('E'),
                Key::Char(c) => match c {
                    '0'..='9' | '.' | '+' | '-' | '*' | '/' | '=' => Some(c),
                    ',' => Some('.'),
                    'x' | 'X' => Some('*'),
                    'c' | 'C' => Some('C'),
                    'e' | 'E' => Some('E'),
                    _ => None,
                },
                _ => None,
            };
            if let Some(c) = ch {
                self.press(c);
                ui.frame_in(130);
            }
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![
            super::file_menu_close_quit(),
            Menu::new(
                "Edit",
                vec![MenuItem::new("edit.copy", "Copy").key("C"), MenuItem::new("edit.paste", "Paste").key("V"), MenuItem::new("edit.clear", "Clear")],
            ),
            super::help_menu("Calculator"),
        ]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        match id {
            "edit.copy" => {
                let t = self.entry.clone();
                cx.set_clipboard(&t);
            }
            "edit.paste" => {
                let t = cx.clipboard();
                for c in t.trim().chars() {
                    match c {
                        '0'..='9' | '.' | '+' | '-' | '*' | '/' | '=' => self.press(c),
                        _ => {}
                    }
                }
            }
            "edit.clear" => self.press('C'),
            _ => {
                common_menu(cx, win, id, "Calculator", "Type numbers and operators on the keyboard, or click the keys. Return gives the result, Esc clears.");
            }
        }
        cx.redraw_all();
    }

    fn close(&mut self, cx: &mut Cx, _win: WinId) {
        cx.quit();
    }
}
