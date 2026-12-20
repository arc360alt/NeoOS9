//! Notification Center: the notifications you've had, as a plain log in a
//! Platinum window (the way a 1999 system log looked), with the Do Not
//! Disturb switch.

use super::common_menu;
use crate::notifyd::{log_path, read_log, Logged};
use neoui::{App, Cx, Menu, MenuItem, Ui, WinId, WindowSpec};
use platinum::font::{self, Face};
use platinum::{gray, icons, rgb, Rect, BLACK, WHITE};
use std::time::SystemTime;

const ROW: i32 = 15;

pub struct NoteCenter {
    log: Vec<Logged>,
    stamp: Option<SystemTime>,
    scroll: i32,
    win: WinId,
}

fn stamp() -> Option<SystemTime> {
    std::fs::metadata(log_path()).and_then(|m| m.modified()).ok()
}

pub fn run() {
    neoui::run("Notification Center", "NeoOS9-NotificationCenter", icons::icon("sf-system-logs", 32), |cx| {
        let win = cx.open_window(WindowSpec::new("Notification Center", 520, 340).min(360, 200).at(120, 80));
        cx.set_timer(1500);
        NoteCenter { log: read_log(), stamp: stamp(), scroll: i32::MAX, win }
    });
}

/// "12/18/26 11:15 AM", the way logs printed dates then.
fn when(t: i64) -> String {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let tt = t as libc::time_t;
    unsafe {
        libc::localtime_r(&tt, &mut tm);
    }
    let h = tm.tm_hour % 12;
    format!("{:02}/{:02}/{:02} {:2}:{:02} {}", tm.tm_mon + 1, tm.tm_mday, tm.tm_year % 100, if h == 0 { 12 } else { h }, tm.tm_min, if tm.tm_hour < 12 { "AM" } else { "PM" })
}

impl App for NoteCenter {
    fn ui(&mut self, ui: &mut Ui) {
        let (w, h) = (ui.w, ui.h);
        let s = ui.cx.settings.clone();
        ui.fill(Rect::new(0, 0, w, h), gray(0xD));
        // The Do Not Disturb switch and the log's buttons, along the top.
        let mut dnd = s.bool_or("do-not-disturb", false);
        if ui.checkbox(10, 9, "Do Not Disturb", &mut dnd) {
            super::change_settings(ui.cx, |s| s.set_bool("do-not-disturb", dnd));
        }
        let held = self.log.iter().filter(|l| l.held).count();
        let info = match (self.log.len(), dnd) {
            (0, _) => "No notifications.".to_string(),
            (n, true) => format!("{n} logged · notifications are being held"),
            (n, false) => format!("{n} logged{}", if held > 0 { format!(", {held} held") } else { String::new() }),
        };
        ui.small(150, 22, &info);
        if ui.button_ex(Rect::new(w - 96, 8, 84, 20), "Clear Log", false, !self.log.is_empty()) {
            let _ = std::fs::remove_file(log_path());
            self.log.clear();
            self.stamp = stamp();
        }

        // The log: a monospaced printout on white, newest at the bottom.
        let r = Rect::new(10, 36, w - 20 - 15, h - 46);
        ui.c.fill(r, WHITE);
        ui.c.outline(r.inset(-1), BLACK);
        ui.c.bevel(r.inset(-2), gray(8), WHITE);
        let f = font::sized(Face::Mono, 11);
        let lines: Vec<(String, bool, bool, usize)> = self
            .log
            .iter()
            .enumerate()
            .flat_map(|(n, l)| {
                let app = if l.app.is_empty() { "System".to_string() } else { l.app.clone() };
                let mut v = vec![(format!("{}  {}{}", when(l.time), app, if l.held { "  [held]" } else { "" }), true, l.held, n)];
                let text = if l.body.is_empty() { l.summary.clone() } else { format!("{}: {}", l.summary, l.body) };
                for t in f.wrap(&text, r.w - 40) {
                    v.push((format!("    {t}"), false, l.held, n));
                }
                v
            })
            .collect();
        let rows = (r.h - 6) / ROW;
        let max = (lines.len() as i32 - rows).max(0);
        self.scroll = self.scroll.min(max).max(0);
        self.scroll -= ui.take_scroll(r) * 3;
        self.scroll = self.scroll.clamp(0, max);
        let sb = Rect::new(r.right(), r.y - 1, 16, r.h + 2);
        let mut sc = self.scroll;
        if ui.scrollbar(sb, true, &mut sc, max, rows, 1) {
            self.scroll = sc;
        }
        let mut y = r.y + 3;
        for (t, head, held, n) in lines.iter().skip(self.scroll as usize).take(rows as usize) {
            // Every other entry on faint green-bar paper.
            if n % 2 == 0 {
                ui.c.fill(Rect::new(r.x, y, r.w, ROW), rgb(0xF2, 0xF7, 0xF2));
            }
            let col = if *held { gray(6) } else { BLACK };
            let line = f.truncate(t, r.w - 12);
            if *head {
                font::sized(Face::MonoBold, 11).draw(ui.c, r.x + 6, y + 11, &line, col);
            } else {
                f.draw(ui.c, r.x + 6, y + 11, &line, col);
            }
            y += ROW;
        }
    }

    fn tick(&mut self, cx: &mut Cx) {
        let st = stamp();
        if st != self.stamp {
            self.log = read_log();
            self.stamp = st;
            self.scroll = i32::MAX;
            cx.redraw(self.win);
        }
        cx.set_timer(1500);
    }

    fn settings_changed(&mut self, cx: &mut Cx) {
        cx.redraw(self.win);
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        let mut file = super::file_menu_close_quit();
        file.items.insert(0, MenuItem::new("nc.clear", "Clear Log"));
        file.items.insert(1, MenuItem::sep());
        vec![file, neoui::std_menus::edit(false, false, false), super::help_menu("Notification Center")]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        if id == "nc.clear" {
            let _ = std::fs::remove_file(log_path());
            self.log.clear();
            self.stamp = stamp();
            cx.redraw(win);
            return;
        }
        common_menu(cx, win, id, "Notification Center", "A log of your notifications, newest at the bottom. Turn on Do Not Disturb to hold notifications here instead of showing them; urgent ones still appear.");
    }

    fn close(&mut self, cx: &mut Cx, _win: WinId) {
        cx.quit();
    }
}
