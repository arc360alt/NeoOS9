//! Key Caps: a picture of the keyboard showing what each key types.

use super::common_menu;
use neoui::x::keysym_char;
use neoui::{App, Cx, Menu, MenuItem, TextBuf, Ui, WinId, WindowSpec};
use platinum::widgets as pw;
use platinum::{font, gray, icons, Rect, BLACK, WHITE};
use std::collections::HashSet;
use x11rb::protocol::Event;

/// (keycode, width in quarter-keys) per row; keycode 0 is a labelled spacer.
const ROWS: &[&[(u8, i32)]] = &[
    &[(49, 4), (10, 4), (11, 4), (12, 4), (13, 4), (14, 4), (15, 4), (16, 4), (17, 4), (18, 4), (19, 4), (20, 4), (21, 4), (22, 8)],
    &[(23, 6), (24, 4), (25, 4), (26, 4), (27, 4), (28, 4), (29, 4), (30, 4), (31, 4), (32, 4), (33, 4), (34, 4), (35, 4), (51, 6)],
    &[(66, 7), (38, 4), (39, 4), (40, 4), (41, 4), (42, 4), (43, 4), (44, 4), (45, 4), (46, 4), (47, 4), (48, 4), (36, 9)],
    &[(50, 9), (52, 4), (53, 4), (54, 4), (55, 4), (56, 4), (57, 4), (58, 4), (59, 4), (60, 4), (61, 4), (62, 11)],
    &[(37, 6), (133, 5), (64, 5), (65, 28), (108, 5), (134, 5), (105, 6)],
];

fn special_label(code: u8) -> Option<&'static str> {
    Some(match code {
        22 => "delete",
        23 => "tab",
        66 => "caps lock",
        36 => "return",
        50 | 62 => "shift",
        37 | 105 => "control",
        133 | 134 => "⌘",
        64 | 108 => "option",
        65 => "",
        _ => return None,
    })
}

pub struct KeyCaps {
    down: HashSet<u8>,
    shift: bool,
    alt: bool,
    text: TextBuf,
}

pub fn run() {
    neoui::run("Key Caps", "NeoOS9-KeyCaps", icons::icon("app-keytags", 32), |cx| {
        cx.open_window(WindowSpec::new("Key Caps", 468, 214).fixed().at(100, 120));
        KeyCaps { down: HashSet::new(), shift: false, alt: false, text: TextBuf::new("") }
    });
}

impl App for KeyCaps {
    fn x_event(&mut self, cx: &mut Cx, ev: &Event) -> bool {
        match ev {
            Event::KeyPress(e) => {
                self.down.insert(e.detail);
                let st = u16::from(e.state);
                self.shift = st & 1 != 0 || matches!(e.detail, 50 | 62);
                self.alt = st & 8 != 0 || st & 0x80 != 0 || matches!(e.detail, 64 | 108);
                cx.redraw_all();
            }
            Event::KeyRelease(e) => {
                self.down.remove(&e.detail);
                if matches!(e.detail, 50 | 62) {
                    self.shift = false;
                }
                if matches!(e.detail, 64 | 108) {
                    self.alt = false;
                }
                cx.redraw_all();
            }
            Event::FocusOut(_) => {
                self.down.clear();
                self.shift = false;
                self.alt = false;
            }
            _ => {}
        }
        false
    }

    fn ui(&mut self, ui: &mut Ui) {
        let w = ui.w;
        ui.text_field(Rect::new(12, 10, w - 24, 22), &mut self.text);
        let km_cell = ui.cx.x.clone();
        let km = km_cell.keymap.borrow();
        let col = match (self.shift, self.alt) {
            (false, false) => 0,
            (true, false) => 1,
            (false, true) => 4,
            (true, true) => 5,
        };
        let q = 7; // pixels per quarter key
        let f = font::system();
        let small = font::views();
        let mut clicked = None;
        let y0 = 44;
        for (ri, row) in ROWS.iter().enumerate() {
            let mut x = 12;
            for &(code, qw) in row.iter() {
                let r = Rect::new(x, y0 + ri as i32 * 29, qw * q - 2, 27);
                x += qw * q;
                let down = self.down.contains(&code) || ui.held(r, code as u64);
                pw::bevel_button(ui.c, r, down);
                if let Some(l) = special_label(code) {
                    let t = small.truncate(l, r.w - 4);
                    small.draw(ui.c, r.x + 4, r.bottom() - 5, &t, if down { WHITE } else { BLACK });
                    continue;
                }
                let mut sym = km.keysym(code, col);
                if sym == 0 && col >= 4 {
                    sym = km.keysym(code, col - 4);
                }
                let ch = keysym_char(sym);
                if let Some(c) = ch {
                    let s = c.to_string();
                    f.draw_centered(ui.c, r.x + r.w / 2, r.y + 18, &s, if down { WHITE } else { BLACK });
                    if ui.clicked(r, code as u64) {
                        clicked = Some(c);
                    }
                }
            }
        }
        drop(km);
        let _ = gray(0);
        if let Some(c) = clicked {
            self.text.insert(&c.to_string());
            ui.changed();
        }
        small.draw(ui.c, 12, ui.h - 4, "Hold Shift or Option (Alt) to see more characters. Click a key to type it.", gray(5));
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![super::file_menu_close_quit(), neoui::std_menus::edit(self.text.can_undo(), self.text.has_selection(), true), super::help_menu("Key Caps")]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        common_menu(cx, win, id, "Key Caps", "Shows the characters each key types with your keyboard layout. Hold Shift or Option (Alt) to see the other characters, and click keys to type them into the text field.");
        let _ = MenuItem::sep();
    }

    fn close(&mut self, cx: &mut Cx, _win: WinId) {
        cx.quit();
    }
}
