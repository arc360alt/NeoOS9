//! What's New: shown once after NeoOS updates, listing the changes since the
//! version you had (from the commit messages built into this version).

use neoui::{App, Cx, Menu, Ui, WinId, WindowSpec};
use platinum::{font, gray, icons, Rect, BLACK, WHITE};

pub struct WhatsNew {
    lines: Vec<String>,
    scroll: i32,
    title: String,
}

pub fn run() {
    neoui::run("What's New", "NeoOS9-WhatsNew", icons::icon("neo-logo", 32), |cx| {
        let prev = crate::updater::previous_commit();
        let all = crate::updater::changes();
        // Everything after the version you had (all of the list if it's
        // older than that, or unknown: then just the latest few).
        let mut news: Vec<String> = vec![];
        for (h, msg) in &all {
            if !prev.is_empty() && h == &prev {
                break;
            }
            news.push(msg.clone());
        }
        if prev.is_empty() || news.len() == all.len() {
            news.truncate(12);
        }
        if news.is_empty() {
            news.push("Small improvements and fixes.".into());
        }
        let f = font::views();
        let mut lines = vec![];
        for n in &news {
            let mut first = true;
            for l in f.wrap(n, 330) {
                lines.push(if first { format!("•  {l}") } else { format!("    {l}") });
                first = false;
            }
        }
        let title = format!("NeoOS 9 ({})", crate::updater::short(crate::updater::COMMIT));
        cx.open_window(WindowSpec::new("What's New", 420, 320).fixed());
        WhatsNew { lines, scroll: 0, title }
    });
}

impl App for WhatsNew {
    fn ui(&mut self, ui: &mut Ui) {
        let (w, h) = (ui.w, ui.h);
        ui.fill(Rect::new(0, 0, w, h), gray(0xD));
        if let Some(i) = icons::icon("neo-logo", 32) {
            ui.image(&i, 16, 14);
        }
        ui.label_bold(60, 28, "What's New in NeoOS");
        ui.small(60, 44, &self.title);
        let r = Rect::new(16, 58, w - 32 - 15, h - 58 - 44);
        ui.c.fill(r, WHITE);
        ui.c.outline(r.inset(-1), BLACK);
        let f = font::views();
        let rows = (r.h - 8) / 14;
        let max = (self.lines.len() as i32 - rows).max(0);
        self.scroll = (self.scroll - ui.take_scroll(r) * 2).clamp(0, max);
        let mut sc = self.scroll;
        if ui.scrollbar(Rect::new(r.right(), r.y - 1, 16, r.h + 2), true, &mut sc, max, rows, 1) {
            self.scroll = sc;
        }
        let mut y = r.y + 16;
        for l in self.lines.iter().skip(self.scroll as usize).take(rows as usize) {
            f.draw(ui.c, r.x + 8, y, l, BLACK);
            y += 14;
        }
        if ui.default_button(Rect::new(w - 96, h - 32, 80, 20), "OK") {
            ui.cx.quit();
        }
        if ui.button(Rect::new(16, h - 32, 140, 20), "Software Update…") {
            crate::catalog::launch("panel:softwareupdate");
            ui.cx.quit();
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![crate::apps::file_menu_close_quit()]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        crate::apps::common_menu(cx, win, id, "What's New", "");
    }

    fn close(&mut self, cx: &mut Cx, _win: WinId) {
        cx.quit();
    }
}
