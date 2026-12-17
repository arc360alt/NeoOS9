//! Quick Find (Super+Space): a search box at the top of the screen for
//! applications, control panels, files and sums. Enter opens the
//! highlighted result; Escape (or clicking elsewhere) closes it.

use super::sherlock::{search, small_icon, Query};
use neoui::{App, Cx, Key, Menu, TextBuf, Ui, WinId, WinKind, WindowSpec};
use platinum::{font, icons, Image, Rect, BLACK, WHITE};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const W: i32 = 560;
const ROW: i32 = 22;
const MAX_ROWS: usize = 12;

#[derive(Clone)]
enum Target {
    Builtin(&'static str),
    App(neoui::xdg::DesktopEntry),
    File(PathBuf),
    Copy(String),
    Sherlock(String),
}

#[derive(Clone)]
struct Hit {
    name: String,
    kind: &'static str,
    icon: Option<Image>,
    target: Target,
    score: i32,
}

pub struct QuickFind {
    win: WinId,
    text: TextBuf,
    last: String,
    hits: Vec<Hit>,
    files: Arc<Mutex<Vec<PathBuf>>>,
    stop: Arc<AtomicBool>,
    sel: usize,
    apps: Vec<neoui::xdg::DesktopEntry>,
    had_focus: bool,
    focused: bool,
}

pub fn run() {
    // One at a time: a second Super+Space closes it.
    if let Some(pid) = std::fs::read_to_string(lock_path()).ok().and_then(|s| s.trim().parse::<i32>().ok()) {
        if pid > 0 && unsafe { libc::kill(pid, 0) } == 0 && std::fs::read_to_string(format!("/proc/{pid}/cmdline")).map(|c| c.contains("quickfind")).unwrap_or(false) {
            unsafe { libc::kill(pid, libc::SIGTERM) };
            return;
        }
    }
    let _ = std::fs::write(lock_path(), std::process::id().to_string());
    neoui::run("Quick Find", "NeoOS9-QuickFind", icons::icon("app-bloodhound", 32), |cx| {
        let (m, sc) = (cx.x.primary_monitor(), cx.scale);
        let (mx, my, mw) = (m.x / sc, m.y / sc, m.w / sc);
        let win = cx.open_window(WindowSpec::new("Quick Find", W, 52).kind(WinKind::Dialog).fixed().frameless().at(mx + (mw - W) / 2, my + 80));
        let apps = neoui::xdg::applications().into_iter().filter(|e| !e.no_display && !e.hidden).collect();
        QuickFind { win, text: TextBuf::new(""), last: String::new(), hits: vec![], files: Arc::new(Mutex::new(vec![])), stop: Arc::new(AtomicBool::new(false)), sel: 0, apps, had_focus: false, focused: false }
    });
    let _ = std::fs::remove_file(lock_path());
}

fn lock_path() -> PathBuf {
    std::env::temp_dir().join(format!("neoos9-quickfind-{}", unsafe { libc::getuid() }))
}

/// How well `name` matches `q` (lowercase): 0 = not at all.
fn score(name: &str, q: &str) -> i32 {
    let n = name.to_lowercase();
    if n == q {
        100
    } else if n.starts_with(q) {
        80
    } else if n.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(q)) {
        60
    } else if n.contains(q) {
        40
    } else {
        // Initials: "vlc media" style or "lo" for LibreOffice.
        let initials: String = n.split(|c: char| !c.is_alphanumeric()).filter_map(|w| w.chars().next()).collect();
        if q.len() >= 2 && initials.starts_with(q) { 30 } else { 0 }
    }
}

// ---- a small calculator -----------------------------------------------------

fn calc(s: &str) -> Option<f64> {
    let s: Vec<char> = s.chars().filter(|c| !c.is_whitespace()).map(|c| match c { '×' | 'x' => '*', '÷' => '/', ',' => '.', c => c }).collect();
    if s.is_empty() || !s.iter().any(|c| "+-*/^%(".contains(*c)) || !s.iter().all(|c| c.is_ascii_digit() || "+-*/^%().".contains(*c)) {
        return None;
    }
    let mut i = 0;
    let v = expr(&s, &mut i)?;
    (i == s.len() && v.is_finite()).then_some(v)
}

fn expr(s: &[char], i: &mut usize) -> Option<f64> {
    let mut v = term(s, i)?;
    while *i < s.len() && (s[*i] == '+' || s[*i] == '-') {
        let op = s[*i];
        *i += 1;
        let r = term(s, i)?;
        v = if op == '+' { v + r } else { v - r };
    }
    Some(v)
}

fn term(s: &[char], i: &mut usize) -> Option<f64> {
    let mut v = power(s, i)?;
    while *i < s.len() && "*/%".contains(s[*i]) {
        let op = s[*i];
        *i += 1;
        let r = power(s, i)?;
        v = match op {
            '*' => v * r,
            '/' => v / r,
            _ => v % r,
        };
    }
    Some(v)
}

fn power(s: &[char], i: &mut usize) -> Option<f64> {
    let b = unary(s, i)?;
    if *i < s.len() && s[*i] == '^' {
        *i += 1;
        let e = power(s, i)?;
        return Some(b.powf(e));
    }
    Some(b)
}

fn unary(s: &[char], i: &mut usize) -> Option<f64> {
    if *i < s.len() && s[*i] == '-' {
        *i += 1;
        return unary(s, i).map(|v| -v);
    }
    if *i < s.len() && s[*i] == '(' {
        *i += 1;
        let v = expr(s, i)?;
        if *i < s.len() && s[*i] == ')' {
            *i += 1;
        }
        return Some(v);
    }
    let st = *i;
    while *i < s.len() && (s[*i].is_ascii_digit() || s[*i] == '.') {
        *i += 1;
    }
    s[st..*i].iter().collect::<String>().parse().ok()
}

fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.10}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

impl QuickFind {
    fn update(&mut self, cx: &Cx) {
        let q = self.text.text.trim().to_lowercase();
        self.last = self.text.text.clone();
        self.sel = 0;
        self.hits.clear();
        self.stop.store(true, Ordering::Relaxed);
        self.files.lock().unwrap().clear();
        if q.is_empty() {
            return;
        }
        if let Some(v) = calc(&q) {
            let r = fmt_num(v);
            self.hits.push(Hit { name: format!("{} = {r}", self.text.text.trim()), kind: "Calculator (Enter copies)", icon: icons::icon("app-calculator", 16), target: Target::Copy(r), score: 1000 });
        }
        for b in crate::catalog::BUILTINS.iter().filter(|b| !b.name.is_empty()) {
            let sc = score(b.name, &q).max(if b.about.to_lowercase().contains(&q) && q.len() > 3 { 20 } else { 0 });
            if sc > 0 {
                let kind = if b.kind == crate::catalog::Kind::Panel { "Control Panel" } else { "Application" };
                self.hits.push(Hit { name: b.name.into(), kind, icon: Some(crate::catalog::icon(b, 16)), target: Target::Builtin(b.id), score: sc + 5 });
            }
        }
        for e in &self.apps {
            let sc = score(&e.name, &q).max(score(&e.generic_name, &q) / 2).max(if e.keywords.iter().any(|k| k.to_lowercase().starts_with(&q)) { 35 } else { 0 });
            if sc > 0 {
                self.hits.push(Hit { name: e.name.clone(), kind: "Application", icon: neoui::xdg::find_icon(&e.icon, 16), target: Target::App(e.clone()), score: sc });
            }
        }
        // Recent documents first, then a search of the home folder.
        for p in crate::apps::recent_files() {
            let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let sc = score(&n, &q);
            if sc > 0 && p.exists() {
                self.hits.push(Hit { name: n, kind: "Recent Document", icon: Some(small_icon(&p)), target: Target::File(p), score: sc - 10 });
            }
        }
        self.hits.sort_by(|a, b| b.score.cmp(&a.score).then(a.name.len().cmp(&b.name.len())));
        let mut seen = std::collections::HashSet::new();
        self.hits.retain(|h| seen.insert((h.name.to_lowercase(), h.kind)));
        if q.chars().count() >= 2 {
            let stop = Arc::new(AtomicBool::new(false));
            self.stop = stop.clone();
            let files = self.files.clone();
            let waker = cx.waker(self.win);
            let query = Query { text: q.clone(), contents: false, hidden: false, max: 8, max_depth: 6 };
            std::thread::spawn(move || {
                let home = platinum::theme::home();
                search(&[home], &query, &stop, |p| {
                    if !stop.load(Ordering::Relaxed) {
                        files.lock().unwrap().push(p);
                        waker.wake();
                    }
                });
            });
        }
    }

    fn all_hits(&self) -> Vec<Hit> {
        let mut v = self.hits.clone();
        let have: std::collections::HashSet<PathBuf> = v.iter().filter_map(|h| if let Target::File(p) = &h.target { Some(p.clone()) } else { None }).collect();
        for p in self.files.lock().unwrap().iter().filter(|p| !have.contains(*p)) {
            let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let kind = if p.is_dir() { "Folder" } else { "Document" };
            v.push(Hit { name: n, kind, icon: Some(small_icon(p)), target: Target::File(p.clone()), score: 0 });
        }
        v.truncate(MAX_ROWS - 1);
        let t = self.text.text.trim();
        if !t.is_empty() {
            v.push(Hit { name: format!("Search for “{t}” with Sherlock"), kind: "", icon: icons::icon("app-bloodhound", 16), target: Target::Sherlock(t.to_string()), score: 0 });
        }
        v
    }

    fn open(&self, cx: &mut Cx, h: &Hit) {
        match &h.target {
            Target::Builtin(id) => crate::catalog::launch(id),
            Target::App(e) => {
                let _ = e.launch(&[]);
            }
            Target::File(p) => neoui::xdg::open_file(p),
            Target::Copy(s) => {
                // Hand the answer to the clipboard (xclip/xsel if present).
                for (cmd, args) in [("xclip", vec!["-selection", "clipboard"]), ("xsel", vec!["-b", "-i"])] {
                    if neoui::xdg::which(cmd).is_some() {
                        if let Ok(mut c) = std::process::Command::new(cmd).args(&args).stdin(std::process::Stdio::piped()).spawn() {
                            use std::io::Write;
                            if let Some(mut i) = c.stdin.take() {
                                let _ = i.write_all(s.as_bytes());
                            }
                            let _ = c.wait();
                        }
                        break;
                    }
                }
            }
            Target::Sherlock(q) => {
                let mut a = crate::catalog::argv("sherlock");
                a.push(q.clone());
                let _ = neoui::xdg::spawn(&a, None);
            }
        }
        cx.quit();
    }
}

impl App for QuickFind {
    fn ui(&mut self, ui: &mut Ui) {
        let w = ui.w;
        if ui.window_focused() {
            self.had_focus = true;
        } else if self.had_focus {
            // Clicked somewhere else: go away.
            ui.cx.quit();
            return;
        }
        if self.text.text != self.last {
            let cx = &*ui.cx;
            self.update(cx);
        }
        let hits = self.all_hits();
        // Size to the results.
        let want_h = 52 + if hits.is_empty() { 0 } else { hits.len() as i32 * ROW + 8 };
        if want_h != ui.h {
            let win = self.win;
            ui.cx.resize(win, W, want_h);
        }
        let h = ui.h;
        let all = Rect::new(0, 0, w, h);
        ui.c.fill(all, platinum::gray(0xD));
        ui.c.outline(all, BLACK);
        ui.c.bevel(all.inset(1), WHITE, platinum::gray(9));
        if let Some(i) = icons::icon("app-bloodhound", 32) {
            ui.image(&i, 10, 10);
        }
        let fr = Rect::new(50, 14, w - 64, 24);
        if !self.focused {
            ui.focus_field(fr);
            self.focused = true;
        }
        let enter = ui.text_field(fr, &mut self.text).enter;
        if ui.key(Key::Escape) {
            ui.cx.quit();
            return;
        }
        if !hits.is_empty() {
            if ui.key(Key::Down) {
                self.sel = (self.sel + 1).min(hits.len() - 1);
            }
            if ui.key(Key::Up) {
                self.sel = self.sel.saturating_sub(1);
            }
        }
        self.sel = self.sel.min(hits.len().saturating_sub(1));
        let ac = ui.accent();
        let small = font::views();
        let mut chosen = None;
        for (i, hit) in hits.iter().enumerate() {
            let r = Rect::new(6, 52 + i as i32 * ROW, w - 12, ROW);
            if ui.clicked(r, i as u64 + 1) {
                chosen = Some(i);
            }
            let selected = i == self.sel;
            if selected {
                ui.c.fill(r, ac.dark);
            }
            let ink = if selected { WHITE } else { BLACK };
            if let Some(ic) = &hit.icon {
                ui.c.image(ic, r.x + 6, r.y + 3);
            }
            let kw = small.width(hit.kind);
            font::system().draw(ui.c, r.x + 30, r.y + 15, &font::system().truncate(&hit.name, r.w - kw - 50), ink);
            small.draw(ui.c, r.right() - kw - 8, r.y + 14, hit.kind, if selected { WHITE } else { platinum::gray(6) });
        }
        ui.want_motion();
        if enter {
            chosen = Some(self.sel);
        }
        if let Some(i) = chosen {
            if let Some(h) = hits.get(i) {
                self.open(ui.cx, h);
            }
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![]
    }

    fn menu(&mut self, _cx: &mut Cx, _win: WinId, _id: &str) {}
}
