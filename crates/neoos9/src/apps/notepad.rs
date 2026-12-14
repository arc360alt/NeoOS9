//! Note Pad: eight pages of notes, saved as you type.

use super::{common_menu, read_state, write_state};
use neoui::{App, Cx, Menu, MenuItem, TextBuf, Ui, WinId, WindowSpec};
use platinum::{font, gray, icons, rgb, Rect, BLACK};

const PAGES: usize = 8;
const PAPER: u32 = 0xFFFF_FFCC;

pub struct NotePad {
    pages: Vec<TextBuf>,
    page: usize,
    saved: Vec<u64>,
}

pub fn run() {
    neoui::run("Note Pad", "NeoOS9-NotePad", icons::icon("app-notepad", 32), |cx| {
        let text = read_state("notepad.txt").unwrap_or_default();
        let mut parts: Vec<&str> = text.split('\u{c}').collect();
        parts.resize(PAGES, "");
        let pages: Vec<TextBuf> = parts.iter().take(PAGES).map(|p| TextBuf::multiline(p)).collect();
        let saved = pages.iter().map(|p| p.version).collect();
        let page = read_state("notepad.page").and_then(|p| p.trim().parse().ok()).unwrap_or(0).min(PAGES - 1);
        cx.open_window(WindowSpec::new("Note Pad", 240, 260).min(160, 140).at(140, 90).bg(PAPER));
        NotePad { pages, page, saved }
    });
}

impl NotePad {
    fn save(&mut self) {
        let v: Vec<u64> = self.pages.iter().map(|p| p.version).collect();
        if v != self.saved {
            let all: Vec<&str> = self.pages.iter().map(|p| p.text.as_str()).collect();
            write_state("notepad.txt", &all.join("\u{c}"));
            self.saved = v;
        }
        write_state("notepad.page", &self.page.to_string());
    }
    fn turn(&mut self, d: i32) {
        self.page = ((self.page as i32 + d).rem_euclid(PAGES as i32)) as usize;
        self.save();
    }
}

impl App for NotePad {
    fn ui(&mut self, ui: &mut Ui) {
        let (w, h) = (ui.w, ui.h);
        ui.paper = PAPER;
        ui.fill(Rect::new(0, 0, w, h), PAPER);
        let before = self.pages[self.page].version;
        ui.text_editor(Rect::new(-1, -1, w + 2, h - 22), &mut self.pages[self.page], font::views(), true, true);
        if self.pages[self.page].version != before {
            ui.cx.set_timer(1500);
        }
        // Page curl (bottom left) and page number.
        let y = h - 22;
        ui.c.hline(0, w - 1, y, gray(8));
        let curl = Rect::new(0, y + 1, 20, 21);
        for i in 0..20 {
            ui.c.hline(0, 19 - i, y + 1 + i, if i < 10 { rgb(0xEE, 0xEE, 0xBB) } else { PAPER });
        }
        ui.c.line(0, y + 1, 20, y + 21, gray(6));
        ui.c.line(0, y + 21, 20, y + 1, gray(9));
        ui.c.vline(0, y + 1, y + 21, gray(6));
        let f = font::views();
        f.draw_centered(ui.c, w / 2, h - 7, &format!("{}", self.page + 1), BLACK);
        if ui.clicked(curl, 1) {
            // Upper triangle turns back, lower one forward, like the original.
            let (mx, my) = ui.mouse();
            if mx - curl.x > my - curl.y {
                self.turn(-1);
            } else {
                self.turn(1);
            }
        }
    }

    fn tick(&mut self, _cx: &mut Cx) {
        self.save();
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        let p = &self.pages[self.page];
        let mut edit = neoui::std_menus::edit(p.can_undo(), p.has_selection(), true);
        edit.items.push(MenuItem::sep());
        edit.items.push(MenuItem::new("np.next", "Next Page").key("]"));
        edit.items.push(MenuItem::new("np.prev", "Previous Page").key("["));
        let mut file = super::file_menu_close_quit();
        file.items.insert(0, MenuItem::new("np.print", "Print Page…").key("P"));
        file.items.insert(1, MenuItem::sep());
        vec![file, edit, super::help_menu("Note Pad")]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        match id {
            "np.next" => self.turn(1),
            "np.print" => crate::printing::print_text(&format!("Note Pad, page {}", self.page + 1), &self.pages[self.page].text),
            "np.prev" => self.turn(-1),
            "app.quit" | "file.close" => {
                self.save();
                cx.quit();
            }
            _ => {
                common_menu(cx, win, id, "Note Pad", "Eight pages for jotting down notes. Click the turned-up corner to change pages. Notes are saved automatically.");
            }
        }
        cx.redraw_all();
    }

    fn close(&mut self, cx: &mut Cx, _win: WinId) {
        self.save();
        cx.quit();
    }
}

impl Drop for NotePad {
    fn drop(&mut self) {
        self.save();
    }
}
