//! Alarm Clock: a little clock with an alarm.

use super::{common_menu, local_tm, read_state, write_state};
use neoui::{App, Cx, Menu, MenuItem, TextBuf, Ui, WinId, WinKind, WindowSpec};
use platinum::{font, gray, icons, Rect, BLACK};

pub struct Clock {
    win: WinId,
    open: bool,
    alarm: TextBuf,
    alarm_on: bool,
    last_fired: Option<(i32, i32, i32)>,
}

pub fn run() {
    neoui::run("Alarm Clock", "NeoOS9-Clock", icons::icon("cp-datetime", 32), |cx| {
        let st = read_state("alarm").unwrap_or_default();
        let mut parts = st.split_whitespace();
        let time = parts.next().unwrap_or("7:00").to_string();
        let on = parts.next() == Some("on");
        let win = cx.open_window(WindowSpec::new("Alarm Clock", 200, 34).kind(WinKind::Utility).fixed().at(700, 40));
        cx.set_timer(1000);
        Clock { win, open: false, alarm: TextBuf::new(&time), alarm_on: on, last_fired: None }
    });
}

fn parse_time(s: &str) -> Option<(i32, i32)> {
    let s = s.trim().to_lowercase();
    let pm = s.ends_with("pm") || s.ends_with('p');
    let am = s.ends_with("am") || s.ends_with('a');
    let core = s.trim_end_matches(|c: char| c.is_alphabetic() || c == ' ');
    let (h, m) = core.split_once(':').unwrap_or((core, "0"));
    let mut h: i32 = h.trim().parse().ok()?;
    let m: i32 = m.trim().parse().ok()?;
    if pm && h < 12 {
        h += 12;
    }
    if am && h == 12 {
        h = 0;
    }
    ((0..24).contains(&h) && (0..60).contains(&m)).then_some((h, m))
}

impl Clock {
    fn save(&self) {
        write_state("alarm", &format!("{} {}", self.alarm.text.trim(), if self.alarm_on { "on" } else { "off" }));
    }
}

impl App for Clock {
    fn ui(&mut self, ui: &mut Ui) {
        let w = ui.w;
        let tm = local_tm();
        let s = ui.cx.settings.clone();
        let mut s2 = s.clone();
        s2.set_bool("clock-seconds", true);
        let time = crate::menubar::format_time(&s2, &tm);
        let f = font::system();
        f.draw(ui.c, 10, 22, &time, BLACK);
        if self.alarm_on {
            // A little bell.
            let bx = f.width(&time) + 18;
            ui.c.fill_ellipse(Rect::new(bx, 11, 9, 10), BLACK);
            ui.c.hline(bx - 1, bx + 9, 20, BLACK);
            ui.c.put(bx + 4, 22, BLACK);
        }
        // Disclosure flag.
        let flag = Rect::new(w - 22, 8, 16, 18);
        let ac = ui.accent();
        platinum::widgets::disclosure(ui.c, flag.x + 3, flag.y + 3, self.open, &ac);
        if ui.clicked(flag, 1) {
            self.open = !self.open;
            let h = if self.open { 104 } else { 34 };
            let win = self.win;
            ui.cx.resize(win, 200, h);
            self.save();
        }
        if self.open {
            ui.separator(6, w - 6, 34);
            ui.small(10, 52, &crate::menubar::format_date(&tm, true));
            ui.small(10, 77, "Alarm:");
            let r = ui.text_field(Rect::new(52, 62, 80, 22), &mut self.alarm);
            if r.changed {
                self.save();
            }
            let valid = parse_time(&self.alarm.text).is_some();
            if !valid {
                ui.small_color(138, 77, "e.g. 7:30 pm", gray(6));
            }
            if ui.checkbox(10, 88, "Alarm on", &mut self.alarm_on) {
                self.last_fired = None;
                self.save();
            }
        }
        let _ = s;
    }

    fn tick(&mut self, cx: &mut Cx) {
        let tm = local_tm();
        cx.redraw(self.win);
        if self.alarm_on {
            if let Some((h, m)) = parse_time(&self.alarm.text) {
                let key = (tm.tm_yday, h, m);
                if tm.tm_hour == h && tm.tm_min == m && self.last_fired != Some(key) {
                    self.last_fired = Some(key);
                    cx.beep();
                    cx.activate(self.win);
                    cx.alert(Some(self.win), "alarm", "note", "Alarm", &format!("It is {}.", self.alarm.text.trim()), &["OK", "Snooze"]);
                }
            }
        }
        cx.set_timer(1000 - (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_millis() as u64).unwrap_or(0)).min(999));
    }

    fn alert_result(&mut self, cx: &mut Cx, tag: &str, button: usize) {
        if tag == "alarm" && button == 1 {
            // Snooze for 9 minutes, as alarm clocks do.
            let tm = local_tm();
            let t = tm.tm_hour * 60 + tm.tm_min + 9;
            self.alarm.set(&format!("{}:{:02}", (t / 60) % 24, t % 60));
            self.save();
            cx.redraw_all();
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![super::file_menu_close_quit(), neoui::std_menus::edit(self.alarm.can_undo(), self.alarm.has_selection(), true), super::help_menu("Alarm Clock")]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        common_menu(cx, win, id, "Alarm Clock", "Click the triangle to show the date and set an alarm. The alarm sounds while Alarm Clock is open.");
        let _ = MenuItem::sep();
    }

    fn close(&mut self, cx: &mut Cx, _win: WinId) {
        self.save();
        cx.quit();
    }
}
