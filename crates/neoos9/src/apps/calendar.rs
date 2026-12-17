//! Calendar: a month at a glance, the day's events beside it, and an
//! event editor. Events are kept in a standard iCalendar file
//! (~/.local/share/neoos9/calendar.ics) and can be imported from .ics
//! files. Reminders come as notifications (the menu bar checks them).

use super::{common_menu, help_menu, local_tm};
use neoui::{App, Cx, Key, Menu, MenuItem, TextBuf, Ui, WinId, WinKind, WindowSpec};
use platinum::{font, gray, icons, Rect, BLACK, WHITE};
use std::path::PathBuf;

// ---- dates ------------------------------------------------------------------

/// Days since 1970-01-01 for a civil date (proleptic Gregorian).
pub fn days(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// The civil date for days since 1970-01-01.
pub fn civil(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((if m <= 2 { y + 1 } else { y }) as i32, m, d)
}

/// 0 = Sunday.
fn weekday(day: i64) -> i64 {
    (day + 4).rem_euclid(7)
}

fn days_in_month(y: i32, m: u32) -> u32 {
    let next = if m == 12 { days(y + 1, 1, 1) } else { days(y, m + 1, 1) };
    (next - days(y, m, 1)) as u32
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

// ---- events -----------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub uid: String,
    pub title: String,
    /// Day number (days since 1970).
    pub day: i64,
    /// Minutes after midnight; None = all day.
    pub start: Option<u32>,
    pub end: Option<u32>,
    pub notes: String,
    /// "", DAILY, WEEKLY, MONTHLY, YEARLY.
    pub repeat: String,
    /// Minutes before the start to remind; None = no reminder.
    pub alert: Option<u32>,
}

impl Event {
    /// Whether it happens on `day`.
    pub fn on(&self, day: i64) -> bool {
        if day < self.day {
            return false;
        }
        if day == self.day {
            return true;
        }
        let (y0, m0, d0) = civil(self.day);
        let (_, m, d) = civil(day);
        match self.repeat.as_str() {
            "DAILY" => true,
            "WEEKLY" => (day - self.day) % 7 == 0,
            "MONTHLY" => d == d0,
            "YEARLY" => d == d0 && m == m0 && { let _ = y0; true },
            _ => false,
        }
    }

    fn time_text(&self) -> String {
        match self.start {
            None => "All day".into(),
            Some(s) => {
                let f = |m: u32| format!("{}:{:02}", m / 60, m % 60);
                match self.end { Some(e) => format!("{}–{}", f(s), f(e)), None => f(s) }
            }
        }
    }
}

fn store_path() -> PathBuf {
    platinum::theme::data_dir().join("calendar.ics")
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n").replace(',', "\\,").replace(';', "\\;")
}
fn unesc(s: &str) -> String {
    s.replace("\\n", "\n").replace("\\N", "\n").replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\")
}

/// Parse VEVENTs from iCalendar text (the common subset).
pub fn parse_ics(text: &str) -> Vec<Event> {
    // Unfold continuation lines.
    let mut lines: Vec<String> = vec![];
    for l in text.lines() {
        if (l.starts_with(' ') || l.starts_with('\t')) && !lines.is_empty() {
            lines.last_mut().unwrap().push_str(&l[1..]);
        } else {
            lines.push(l.trim_end_matches('\r').to_string());
        }
    }
    let mut v = vec![];
    let mut cur: Option<Event> = None;
    let mut in_alarm = false;
    let parse_dt = |val: &str| -> Option<(i64, Option<u32>)> {
        let d = val.get(0..8)?;
        let (y, m, dd) = (d[0..4].parse().ok()?, d[4..6].parse().ok()?, d[6..8].parse().ok()?);
        let t = val.get(9..13).and_then(|t| Some(t[0..2].parse::<u32>().ok()? * 60 + t[2..4].parse::<u32>().ok()?));
        Some((days(y, m, dd), t))
    };
    for l in &lines {
        let (key, val) = match l.split_once(':') { Some(kv) => kv, None => continue };
        let name = key.split(';').next().unwrap_or("");
        match (name, val) {
            ("BEGIN", "VEVENT") => cur = Some(Event { uid: String::new(), title: String::new(), day: 0, start: None, end: None, notes: String::new(), repeat: String::new(), alert: None }),
            ("BEGIN", "VALARM") => in_alarm = true,
            ("END", "VALARM") => in_alarm = false,
            ("END", "VEVENT") => {
                if let Some(mut e) = cur.take() {
                    if e.uid.is_empty() {
                        e.uid = new_uid();
                    }
                    if e.day != 0 || !e.title.is_empty() {
                        v.push(e);
                    }
                }
            }
            _ => {
                let Some(e) = cur.as_mut() else { continue };
                match name {
                    "UID" => e.uid = val.to_string(),
                    "SUMMARY" => e.title = unesc(val),
                    "DESCRIPTION" if !in_alarm => e.notes = unesc(val),
                    "DTSTART" => {
                        if let Some((d, t)) = parse_dt(val) {
                            e.day = d;
                            e.start = t;
                        }
                    }
                    "DTEND" => {
                        if let Some((d, t)) = parse_dt(val) {
                            if d == e.day {
                                e.end = t;
                            }
                        }
                    }
                    "RRULE" => {
                        e.repeat = val.split(';').find_map(|p| p.strip_prefix("FREQ=")).unwrap_or("").to_string();
                    }
                    "TRIGGER" if in_alarm => {
                        // -PT15M, -PT1H, PT0S…
                        let t = val.trim_start_matches('-').trim_start_matches("PT").trim_start_matches('P');
                        let num: u32 = t.trim_end_matches(|c: char| c.is_alphabetic()).parse().unwrap_or(0);
                        e.alert = Some(if t.ends_with('H') { num * 60 } else if t.ends_with('D') { num * 1440 } else { num });
                    }
                    _ => {}
                }
            }
        }
    }
    v
}

fn to_ics(events: &[Event]) -> String {
    let mut s = String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//NeoOS 9//Calendar//EN\r\n");
    for e in events {
        let (y, m, d) = civil(e.day);
        let date = format!("{y:04}{m:02}{d:02}");
        s += "BEGIN:VEVENT\r\n";
        s += &format!("UID:{}\r\nSUMMARY:{}\r\n", e.uid, esc(&e.title));
        match e.start {
            None => s += &format!("DTSTART;VALUE=DATE:{date}\r\n"),
            Some(t) => {
                s += &format!("DTSTART:{date}T{:02}{:02}00\r\n", t / 60, t % 60);
                if let Some(en) = e.end {
                    s += &format!("DTEND:{date}T{:02}{:02}00\r\n", en / 60, en % 60);
                }
            }
        }
        if !e.notes.is_empty() {
            s += &format!("DESCRIPTION:{}\r\n", esc(&e.notes));
        }
        if !e.repeat.is_empty() {
            s += &format!("RRULE:FREQ={}\r\n", e.repeat);
        }
        if let Some(a) = e.alert {
            s += &format!("BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:{}\r\nTRIGGER:-PT{a}M\r\nEND:VALARM\r\n", esc(&e.title));
        }
        s += "END:VEVENT\r\n";
    }
    s += "END:VCALENDAR\r\n";
    s
}

pub fn load() -> Vec<Event> {
    std::fs::read_to_string(store_path()).map(|t| parse_ics(&t)).unwrap_or_default()
}

fn save(events: &[Event]) {
    let p = store_path();
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let tmp = p.with_extension("ics.new");
    if std::fs::write(&tmp, to_ics(events)).is_ok() {
        let _ = std::fs::rename(tmp, p);
    }
}

fn new_uid() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{t:x}-{}@neoos9", std::process::id())
}

fn today() -> i64 {
    let tm = local_tm();
    days(tm.tm_year + 1900, tm.tm_mon as u32 + 1, tm.tm_mday as u32)
}

/// Reminders due now (called once a minute by the menu bar): sends a
/// notification for each event whose reminder time is this minute.
pub fn check_reminders() {
    use std::sync::Mutex;
    static LAST: Mutex<i64> = Mutex::new(0);
    let tm = local_tm();
    let now = today() * 1440 + (tm.tm_hour * 60 + tm.tm_min) as i64;
    {
        let mut l = LAST.lock().unwrap();
        if *l == now {
            return;
        }
        *l = now;
    }
    if !store_path().exists() {
        return;
    }
    for e in load() {
        let (Some(a), Some(st)) = (e.alert, e.start) else { continue };
        // The occurrence whose reminder falls in this minute (today or tomorrow).
        for d in [today(), today() + 1] {
            if e.on(d) && d * 1440 + st as i64 - a as i64 == now {
                let when = if a == 0 { "Now".to_string() } else { format!("In {} minutes, at {}", a, e.time_text()) };
                crate::apps::notify("Calendar", "cp-datetime", &e.title, &when);
            }
        }
    }
}

// ---- the app ----------------------------------------------------------------

struct Editor {
    win: WinId,
    uid: Option<String>,
    title: TextBuf,
    date: TextBuf,
    start: TextBuf,
    end: TextBuf,
    notes: TextBuf,
    repeat: usize,
    alert: usize,
    all_day: bool,
    msg: String,
}

const REPEATS: [(&str, &str); 5] = [("Never", ""), ("Every Day", "DAILY"), ("Every Week", "WEEKLY"), ("Every Month", "MONTHLY"), ("Every Year", "YEARLY")];
const ALERTS: [(&str, Option<u32>); 6] = [("None", None), ("At the time", Some(0)), ("5 minutes before", Some(5)), ("15 minutes before", Some(15)), ("1 hour before", Some(60)), ("1 day before", Some(1440))];

pub struct Calendar {
    win: WinId,
    events: Vec<Event>,
    /// The month shown.
    year: i32,
    month: u32,
    sel: i64,
    sel_event: Option<usize>,
    editor: Option<Editor>,
}

pub fn run(args: Vec<String>) {
    let import: Vec<PathBuf> = args.iter().map(PathBuf::from).filter(|p| p.exists()).collect();
    neoui::run("Calendar", "NeoOS9-Calendar", icons::icon("cp-datetime", 32), move |cx| {
        let win = cx.open_window(WindowSpec::new("Calendar", 720, 500).min(560, 400).at(120, 70));
        let t = today();
        let (y, m, _) = civil(t);
        let mut c = Calendar { win, events: load(), year: y, month: m, sel: t, sel_event: None, editor: None };
        for p in import {
            c.import(&p);
        }
        c
    });
}

fn parse_hm(s: &str) -> Option<u32> {
    let s = s.trim().to_lowercase();
    if s.is_empty() {
        return None;
    }
    let pm = s.ends_with("pm") || s.ends_with('p');
    let am = s.ends_with("am") || s.ends_with('a');
    let core = s.trim_end_matches(|c: char| c.is_alphabetic() || c == ' ');
    let (h, m) = core.split_once(':').unwrap_or((core, "0"));
    let mut h: u32 = h.trim().parse().ok()?;
    let m: u32 = m.trim().parse().ok()?;
    if pm && h < 12 {
        h += 12;
    }
    if am && h == 12 {
        h = 0;
    }
    (h < 24 && m < 60).then_some(h * 60 + m)
}

fn parse_date(s: &str) -> Option<i64> {
    let p: Vec<u32> = s.trim().split(|c| c == '-' || c == '/' || c == '.').filter_map(|x| x.trim().parse().ok()).collect();
    if p.len() != 3 {
        return None;
    }
    let (y, m, d) = if p[0] > 31 { (p[0] as i32, p[1], p[2]) } else { (p[2] as i32, p[0], p[1]) };
    (m >= 1 && m <= 12 && d >= 1 && d <= days_in_month(y, m)).then(|| days(y, m, d))
}

fn fmt_date(day: i64) -> String {
    let (y, m, d) = civil(day);
    format!("{y:04}-{m:02}-{d:02}")
}

fn fmt_hm(m: u32) -> String {
    format!("{}:{:02}", m / 60, m % 60)
}

impl Calendar {
    fn day_events(&self, day: i64) -> Vec<(usize, &Event)> {
        let mut v: Vec<(usize, &Event)> = self.events.iter().enumerate().filter(|(_, e)| e.on(day)).collect();
        v.sort_by_key(|(_, e)| e.start.map(|s| s as i64).unwrap_or(-1));
        v
    }

    fn open_editor(&mut self, cx: &mut Cx, ev: Option<&Event>) {
        if let Some(e) = &self.editor {
            cx.close(e.win);
        }
        let win = cx.open_window(WindowSpec::new(if ev.is_some() { "Edit Event" } else { "New Event" }, 380, 330).kind(WinKind::Dialog).fixed().transient(self.win).at(220, 120));
        let e = ev.cloned();
        self.editor = Some(Editor {
            win,
            uid: e.as_ref().map(|e| e.uid.clone()),
            title: TextBuf::new(e.as_ref().map(|e| e.title.as_str()).unwrap_or("New Event")),
            date: TextBuf::new(&fmt_date(e.as_ref().map(|e| e.day).unwrap_or(self.sel))),
            start: TextBuf::new(&e.as_ref().and_then(|e| e.start).map(fmt_hm).unwrap_or_else(|| "9:00".into())),
            end: TextBuf::new(&e.as_ref().and_then(|e| e.end).map(fmt_hm).unwrap_or_else(|| "10:00".into())),
            notes: TextBuf::new(e.as_ref().map(|e| e.notes.as_str()).unwrap_or("")),
            repeat: e.as_ref().and_then(|e| REPEATS.iter().position(|r| r.1 == e.repeat)).unwrap_or(0),
            alert: e.as_ref().and_then(|e| ALERTS.iter().position(|a| a.1 == e.alert)).unwrap_or(0),
            all_day: e.as_ref().map(|e| e.start.is_none()).unwrap_or(false),
            msg: String::new(),
        });
    }

    fn import(&mut self, p: &std::path::Path) {
        if let Ok(t) = std::fs::read_to_string(p) {
            for e in parse_ics(&t) {
                if !self.events.iter().any(|x| x.uid == e.uid) {
                    self.events.push(e);
                }
            }
            save(&self.events);
        }
    }

    fn editor_ui(&mut self, ui: &mut Ui) {
        let Some(ed) = self.editor.as_mut() else { return };
        let (w, h) = (ui.w, ui.h);
        let lx = 16;
        let fx = 96;
        ui.label(lx, 28, "Title:");
        ui.text_field(Rect::new(fx, 12, w - fx - 16, 22), &mut ed.title);
        ui.label(lx, 60, "Date:");
        ui.text_field(Rect::new(fx, 44, 110, 22), &mut ed.date);
        ui.checkbox(fx + 124, 47, "All day", &mut ed.all_day);
        if !ed.all_day {
            ui.label(lx, 92, "From:");
            ui.text_field(Rect::new(fx, 76, 70, 22), &mut ed.start);
            ui.label(fx + 84, 92, "to");
            ui.text_field(Rect::new(fx + 106, 76, 70, 22), &mut ed.end);
        }
        ui.label(lx, 122, "Repeat:");
        let reps: Vec<String> = REPEATS.iter().map(|r| r.0.to_string()).collect();
        ui.popup(Rect::new(fx, 107, 180, 20), &reps, &mut ed.repeat);
        ui.label(lx, 150, "Reminder:");
        let als: Vec<String> = ALERTS.iter().map(|a| a.0.to_string()).collect();
        ui.popup(Rect::new(fx, 135, 180, 20), &als, &mut ed.alert);
        ui.label(lx, 180, "Notes:");
        ui.text_editor(Rect::new(fx, 166, w - fx - 16, 100), &mut ed.notes, font::views(), true, true);
        ui.small(lx, h - 14, &ed.msg.clone());
        let mut done: Option<bool> = None;
        if ui.button(Rect::new(w - 196, h - 32, 84, 20), "Cancel") || ui.key(Key::Escape) {
            done = Some(false);
        }
        if ui.button_ex(Rect::new(w - 102, h - 32, 86, 20), "Save", true, true) {
            done = Some(true);
        }
        match done {
            Some(true) => {
                let Some(day) = parse_date(&ed.date.text) else {
                    ed.msg = "The date should look like 2026-12-25.".into();
                    return;
                };
                let (start, end) = if ed.all_day { (None, None) } else {
                    let Some(s) = parse_hm(&ed.start.text) else {
                        ed.msg = "The start time should look like 9:30 or 2:15pm.".into();
                        return;
                    };
                    (Some(s), parse_hm(&ed.end.text).filter(|e| *e > s))
                };
                let ev = Event { uid: ed.uid.clone().unwrap_or_else(new_uid), title: ed.title.text.trim().to_string(), day, start, end, notes: ed.notes.text.clone(), repeat: REPEATS[ed.repeat].1.into(), alert: ALERTS[ed.alert].1 };
                let win = ed.win;
                match self.events.iter_mut().find(|e| e.uid == ev.uid) {
                    Some(e) => *e = ev,
                    None => self.events.push(ev),
                }
                save(&self.events);
                self.sel = day;
                let (y, m, _) = civil(day);
                self.year = y;
                self.month = m;
                ui.cx.close(win);
                self.editor = None;
                ui.cx.redraw(self.win);
            }
            Some(false) => {
                let win = ed.win;
                ui.cx.close(win);
                self.editor = None;
            }
            None => {}
        }
    }

    fn delete_selected(&mut self) {
        let evs = self.day_events(self.sel);
        if let Some(&(i, _)) = self.sel_event.and_then(|s| evs.get(s)) {
            self.events.remove(i);
            save(&self.events);
            self.sel_event = None;
        }
    }
}

impl App for Calendar {
    fn ui(&mut self, ui: &mut Ui) {
        if self.editor.as_ref().map(|e| e.win == ui.win).unwrap_or(false) {
            self.editor_ui(ui);
            return;
        }
        let (w, h) = (ui.w, ui.h);
        let ac = ui.accent();
        // Header: ◀ Month Year ▶  [Today]
        let big = font::sized(font::Face::SansBold, 18);
        let title = format!("{} {}", MONTHS[self.month as usize - 1], self.year);
        big.draw(ui.c, 54, 30, &title, BLACK);
        if ui.button(Rect::new(14, 12, 30, 20), "<") || ui.key(Key::PageUp) {
            if self.month == 1 { self.month = 12; self.year -= 1; } else { self.month -= 1; }
        }
        let tw = big.width(&title);
        if ui.button(Rect::new(64 + tw, 12, 30, 20), ">") || ui.key(Key::PageDown) {
            if self.month == 12 { self.month = 1; self.year += 1; } else { self.month += 1; }
        }
        if ui.button(Rect::new(104 + tw, 12, 64, 20), "Today") {
            let t = today();
            let (y, m, _) = civil(t);
            self.year = y;
            self.month = m;
            self.sel = t;
        }
        // The month grid.
        let side = 220;
        let grid = Rect::new(14, 44, w - side - 34, h - 58);
        let cw = grid.w / 7;
        ui.c.fill(Rect::new(grid.x, grid.y, cw * 7, 18), gray(0xC));
        for (i, d) in WEEKDAYS.iter().enumerate() {
            let x = grid.x + i as i32 * cw;
            font::views().draw(ui.c, x + (cw - font::views().width(d)) / 2, grid.y + 13, d, BLACK);
        }
        let first = days(self.year, self.month, 1);
        let start = first - weekday(first);
        let rows = ((weekday(first) + days_in_month(self.year, self.month) as i64 + 6) / 7) as i32;
        let ch = (grid.h - 18) / rows.max(1);
        let t = today();
        for r in 0..rows {
            for c in 0..7 {
                let day = start + (r * 7 + c) as i64;
                let cell = Rect::new(grid.x + c * cw, grid.y + 18 + r * ch, cw, ch);
                let (_, m, d) = civil(day);
                let inside = m == self.month;
                ui.c.fill(cell, if inside { WHITE } else { gray(0xE) });
                ui.c.outline(Rect::new(cell.x, cell.y, cell.w + 1, cell.h + 1), gray(0xA));
                if day == self.sel {
                    ui.c.outline(cell.inset(1), ac.dark);
                    ui.c.outline(cell.inset(2), ac.dark);
                }
                let num = d.to_string();
                if day == t {
                    ui.c.fill_ellipse(Rect::new(cell.right() - 24, cell.y + 3, 20, 16), ac.dark);
                    font::views().draw(ui.c, cell.right() - 14 - font::views().width(&num) / 2, cell.y + 15, &num, WHITE);
                } else {
                    font::views().draw(ui.c, cell.right() - 6 - font::views().width(&num), cell.y + 14, &num, if inside { BLACK } else { gray(8) });
                }
                // Event titles that fit.
                let evs = self.day_events(day);
                let fit = ((ch - 22) / 12).max(0) as usize;
                for (k, (_, e)) in evs.iter().take(fit).enumerate() {
                    let y = cell.y + 20 + k as i32 * 12;
                    ui.c.fill(Rect::new(cell.x + 3, y, cw - 6, 11), ac.light);
                    let t = font::views().truncate(&e.title, cw - 10);
                    font::views().draw(ui.c, cell.x + 5, y + 9, &t, BLACK);
                }
                if evs.len() > fit && fit > 0 {
                    font::views().draw(ui.c, cell.x + 4, cell.bottom() - 3, &format!("+{} more", evs.len() - fit), gray(6));
                }
                if ui.clicked(cell, day as u64 + 7) {
                    if self.sel != day {
                        self.sel_event = None;
                    }
                    self.sel = day;
                    if ui.clicks() >= 2 {
                        let cx = &mut *ui.cx;
                        self.open_editor(cx, None);
                        return;
                    }
                }
            }
        }
        // The selected day.
        let sx = w - side - 14;
        let (y, m, d) = civil(self.sel);
        let wd = WEEKDAYS[weekday(self.sel) as usize];
        ui.label_bold(sx, 60, &format!("{wd}, {} {d}, {y}", MONTHS[m as usize - 1]));
        let evs: Vec<Event> = self.day_events(self.sel).into_iter().map(|(_, e)| e.clone()).collect();
        let lr = Rect::new(sx, 70, side, h - 150);
        ui.c.fill(lr, WHITE);
        ui.c.outline(lr, BLACK);
        let mut yy = lr.y + 4;
        if evs.is_empty() {
            ui.small(lr.x + 8, lr.y + 20, "No events.");
        }
        for (i, e) in evs.iter().enumerate() {
            let notes_lines = font::views().wrap(&e.notes, side - 20).into_iter().take(2).collect::<Vec<_>>();
            let rh = 34 + notes_lines.len() as i32 * 12;
            let r = Rect::new(lr.x + 2, yy, lr.w - 4, rh);
            if r.bottom() > lr.bottom() {
                break;
            }
            let selected = self.sel_event == Some(i);
            if selected {
                ui.c.fill(r, ac.light);
            }
            ui.c.fill(Rect::new(r.x + 2, r.y + 2, 4, rh - 4), ac.dark);
            font::system().draw(ui.c, r.x + 12, r.y + 15, &font::system().truncate(&e.title, r.w - 16), BLACK);
            let mut sub = e.time_text();
            if !e.repeat.is_empty() {
                sub += "  (repeats)";
            }
            if e.alert.is_some() {
                sub += "  (reminder)";
            }
            font::views().draw(ui.c, r.x + 12, r.y + 29, &sub, gray(5));
            for (k, l) in notes_lines.iter().enumerate() {
                font::views().draw(ui.c, r.x + 12, r.y + 41 + k as i32 * 12, l, gray(4));
            }
            if ui.clicked(r, 100_000 + i as u64) {
                self.sel_event = Some(i);
                if ui.clicks() >= 2 {
                    let cx = &mut *ui.cx;
                    self.open_editor(cx, Some(&e.clone()));
                    return;
                }
            }
            yy += rh + 2;
        }
        let by = h - 72;
        if ui.button_ex(Rect::new(sx, by, side, 20), "New Event…", true, self.editor.is_none()) {
            let cx = &mut *ui.cx;
            self.open_editor(cx, None);
            return;
        }
        let has = self.sel_event.map(|i| i < evs.len()).unwrap_or(false);
        if ui.button_ex(Rect::new(sx, by + 28, side / 2 - 4, 20), "Edit…", false, has && self.editor.is_none()) {
            if let Some(e) = self.sel_event.and_then(|i| evs.get(i)).cloned() {
                let cx = &mut *ui.cx;
                self.open_editor(cx, Some(&e));
                return;
            }
        }
        if ui.button_ex(Rect::new(sx + side / 2 + 4, by + 28, side / 2 - 4, 20), "Delete", false, has) || (has && ui.key(Key::Delete)) {
            self.delete_selected();
        }
        // Arrow keys move the selected day.
        for (k, dd) in [(Key::Left, -1), (Key::Right, 1), (Key::Up, -7), (Key::Down, 7)] {
            if ui.key(k) {
                self.sel += dd;
                self.sel_event = None;
                let (y, m, _) = civil(self.sel);
                self.year = y;
                self.month = m;
            }
        }
    }

    fn close(&mut self, cx: &mut Cx, win: WinId) {
        if self.editor.as_ref().map(|e| e.win == win).unwrap_or(false) {
            cx.close(win);
            self.editor = None;
        } else {
            cx.quit();
        }
    }

    fn file_result(&mut self, _cx: &mut Cx, tag: &str, path: Option<PathBuf>) {
        if tag == "import" {
            if let Some(p) = path {
                self.import(&p);
            }
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![
            Menu::new("File", vec![
                MenuItem::new("cal.new", "New Event…").key("N"),
                MenuItem::new("cal.import", "Import…").key("I"),
                MenuItem::sep(),
                MenuItem::new("file.close", "Close Window").key("W"),
                MenuItem::new("app.quit", "Quit").key("Q"),
            ]),
            neoui::std_menus::edit(false, false, true),
            Menu::new("View", vec![MenuItem::new("cal.today", "Go to Today").key("T"), MenuItem::new("cal.prev", "Previous Month").key("["), MenuItem::new("cal.next", "Next Month").key("]")]),
            help_menu("Calendar"),
        ]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        match id {
            "cal.new" => self.open_editor(cx, None),
            "cal.import" => cx.ask_open(Some(self.win), "import", None),
            "cal.today" => {
                let t = today();
                let (y, m, _) = civil(t);
                self.year = y;
                self.month = m;
                self.sel = t;
            }
            "cal.prev" => if self.month == 1 { self.month = 12; self.year -= 1; } else { self.month -= 1; },
            "cal.next" => if self.month == 12 { self.month = 1; self.year += 1; } else { self.month += 1; },
            _ => {
                common_menu(cx, win, id, "Calendar", "Your events, a month at a time.");
            }
        }
        cx.redraw(self.win);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn date_round_trip() {
        for d in [-1000, 0, 1, 19000, 20437, 30000] {
            let (y, m, dd) = civil(d);
            assert_eq!(days(y, m, dd), d);
        }
        assert_eq!(weekday(days(2026, 12, 17)), 4); // a Thursday
    }
}
