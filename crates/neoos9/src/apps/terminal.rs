//! Terminal: your shell in a Platinum window. The emulation (VT100/xterm,
//! colours, scrollback, the pseudo-terminal) is alacritty_terminal's; this
//! draws it with NeoOS's fonts and colours and turns keys into input.
//!
//! Ctrl keys go to the shell, so the menu shortcuts are Ctrl+Shift (or the
//! Super key): ⇧⌘C copies, ⇧⌘V pastes, ⇧⌘N opens a window.

use super::{common_menu, read_state, write_state};
use alacritty_terminal::event::{Event as TEvent, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{Color as TColor, CursorShape, NamedColor, Rgb};
use neoui::{App, Cx, Key, KeyEvent, Menu, MenuItem, Ui, WinId, WindowSpec};
use platinum::font::{self, Face, Font};
use platinum::{icons, rgb, Color, Rect};
use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const PAD: i32 = 4;
const SB: i32 = 15;
const SIZES: &[i32] = &[9, 10, 11, 12, 13, 14, 16, 18, 20, 24];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scheme {
    Platinum,
    Dark,
}

impl Scheme {
    fn id(self) -> &'static str {
        match self {
            Scheme::Platinum => "platinum",
            Scheme::Dark => "dark",
        }
    }
    fn fg(self) -> Rgb {
        match self {
            Scheme::Platinum => Rgb { r: 0, g: 0, b: 0 },
            Scheme::Dark => Rgb { r: 0xDD, g: 0xDD, b: 0xDD },
        }
    }
    fn bg(self) -> Rgb {
        match self {
            Scheme::Platinum => Rgb { r: 0xFF, g: 0xFF, b: 0xFF },
            Scheme::Dark => Rgb { r: 0x22, g: 0x22, b: 0x22 },
        }
    }
    /// The 16 ANSI colours, chosen to read well on this background.
    fn ansi(self, i: usize) -> Rgb {
        const LIGHT: [u32; 16] = [
            0x000000, 0xC0281E, 0x1F8A1F, 0x9A7400, 0x2B3FCC, 0xA626A4, 0x16808A, 0x8C8C8C, //
            0x6E6E6E, 0xE0362B, 0x2EAE2E, 0xB89000, 0x5A6FF0, 0xD041D0, 0x20A0AD, 0xB4B4B4,
        ];
        const DARK: [u32; 16] = [
            0x2E2E2E, 0xE0574A, 0x5BC25B, 0xD9B43C, 0x6C86F0, 0xD070D0, 0x4CC2CC, 0xCCCCCC, //
            0x777777, 0xFF7466, 0x7EE07E, 0xF5D35E, 0x92A6FF, 0xF08CF0, 0x74E2EA, 0xFFFFFF,
        ];
        let v = if self == Scheme::Dark { DARK[i] } else { LIGHT[i] };
        Rgb { r: (v >> 16) as u8, g: (v >> 8) as u8, b: v as u8 }
    }
}

/// What the terminal's thread tells the window.
#[derive(Default)]
struct Shared {
    title: Option<String>,
    exited: bool,
    writes: Vec<String>,
    copy: Option<String>,
}

#[derive(Clone)]
struct Listener {
    waker: neoui::Waker,
    shared: Arc<Mutex<Shared>>,
}

impl EventListener for Listener {
    fn send_event(&self, ev: TEvent) {
        {
            let mut s = self.shared.lock().unwrap();
            match ev {
                TEvent::Title(t) => s.title = Some(t),
                TEvent::ResetTitle => s.title = Some(String::new()),
                TEvent::PtyWrite(t) => s.writes.push(t),
                TEvent::ClipboardStore(_, t) => s.copy = Some(t),
                TEvent::ChildExit(_) | TEvent::Exit => s.exited = true,
                TEvent::Wakeup | TEvent::Bell => {}
                _ => return,
            }
        }
        self.waker.wake();
    }
}

struct Session {
    win: WinId,
    term: Arc<FairMutex<Term<Listener>>>,
    tx: EventLoopSender,
    shared: Arc<Mutex<Shared>>,
    waker: neoui::Waker,
    size: (usize, usize),
    /// Selecting with the mouse.
    selecting: bool,
    /// Mouse buttons reported to the program (mouse mode).
    reported: bool,
}

pub struct Terminal {
    sessions: Vec<Session>,
    px: i32,
    scheme: Scheme,
    /// The "terminal-font" setting: "" for the NeoOS font, "::mono" for the
    /// system monospace font, or an installed family's name.
    font_name: String,
    /// Wide letters of proportional fonts, squeezed into one cell: alpha
    /// masks by (font, bold, char, cell width).
    squeezed: std::collections::HashMap<(usize, bool, char, i32), platinum::Image>,
}

/// A letter's shape as an alpha mask squeezed to `w` pixels wide.
fn squeeze(f: &Font, bold: bool, c: &str, w: i32, h: i32) -> platinum::Image {
    let (l, r) = f.ink(c).unwrap_or((0, 0));
    let iw = r - l + 1 + bold as i32;
    let mut cv = platinum::Canvas::new(iw.max(1), h);
    cv.clear(platinum::WHITE);
    let st = font::Style { bold, italic: false, underline: false };
    f.draw_styled(&mut cv, -l, f.baseline, c, platinum::BLACK, st);
    let mut img = platinum::Image::new(cv.w, cv.h);
    for (d, p) in img.px.iter_mut().zip(cv.px.iter()) {
        *d = (255 - (p & 0xFF)) << 24 | 0xFFFFFF;
    }
    img.resized(w.max(1), h)
}

/// The NeoOS font: Geneva-style views font when small, the system font when
/// larger (both drawn at whole multiples, as bitmaps are).
fn neoos_font(px: i32) -> &'static Font {
    if px < 12 {
        font::sized(Face::Views, px)
    } else {
        font::sized(Face::System, px)
    }
}

pub fn run(args: Vec<String>) {
    neoui::run("Terminal", "NeoOS9-Terminal", icons::icon("app-terminal", 32).or_else(|| icons::icon("terminal", 32)), |cx| {
        tty::setup_env();
        let st = read_state("terminal").unwrap_or_default();
        let mut parts = st.split_whitespace();
        let px = parts.next().and_then(|v| v.parse().ok()).unwrap_or(13);
        let scheme = if parts.next() == Some("dark") { Scheme::Dark } else { Scheme::Platinum };
        let font_name = cx.settings.str_or("terminal-font", "").to_string();
        let mut t = Terminal { sessions: vec![], px, scheme, font_name, squeezed: Default::default() };
        // neoos9 terminal [folder] [-e command args…]
        let (mut dir, mut cmd) = (None, None);
        let mut it = args.into_iter();
        while let Some(a) = it.next() {
            if a == "-e" || a == "--" {
                let rest: Vec<String> = it.by_ref().collect();
                if let Some((p, r)) = rest.split_first() {
                    // "-e 'prog args'" as one word, as some programs send it.
                    cmd = Some(if r.is_empty() && p.contains(' ') {
                        let v = neoui::xdg::split_exec(p);
                        (v[0].clone(), v[1..].to_vec())
                    } else {
                        (p.clone(), r.to_vec())
                    });
                }
                break;
            } else if std::path::Path::new(&a).is_dir() {
                dir = Some(PathBuf::from(a));
            }
        }
        t.open(cx, dir, cmd);
        t
    });
}

impl Terminal {
    fn font(&self) -> &'static Font {
        match self.font_name.as_str() {
            "" => neoos_font(self.px),
            "::mono" => font::sized(Face::Mono, self.px),
            fam => font::family_sized(fam, false, self.px).unwrap_or_else(|| font::sized(Face::Mono, self.px)),
        }
    }
    /// The bold font, or None to embolden the regular one (bitmap fonts).
    fn bold(&self) -> Option<&'static Font> {
        match self.font_name.as_str() {
            "" => None,
            "::mono" => Some(font::sized(Face::MonoBold, self.px)),
            fam => match font::family_sized(fam, false, self.px) {
                Some(_) => font::family_sized(fam, true, self.px),
                None => Some(font::sized(Face::MonoBold, self.px)),
            },
        }
    }
    /// One character cell: wide enough for the widest letter, so that
    /// proportional fonts work too (their letters are centred in the cell).
    fn cell(&self) -> (i32, i32) {
        let f = self.font();
        let w = if f.width("i") == f.width("M") {
            f.width("M")
        } else {
            // Proportional: the most common width of letters and digits (wider
            // letters are squeezed to fit).
            let mut n = std::collections::HashMap::new();
            for c in ('a'..='z').chain('A'..='Z').chain('0'..='9') {
                *n.entry(f.width(c.encode_utf8(&mut [0u8; 4]))).or_insert(0) += 1;
            }
            n.into_iter().max_by_key(|&(w, k)| (k, w)).map(|(w, _)| w).unwrap_or(8)
        };
        (w.max(1), f.height.max(1))
    }

    fn save_prefs(&self) {
        write_state("terminal", &format!("{} {}", self.px, self.scheme.id()));
    }

    fn open(&mut self, cx: &mut Cx, dir: Option<PathBuf>, cmd: Option<(String, Vec<String>)>) {
        let (cw, ch) = self.cell();
        let (cols, rows) = (80usize, 24usize);
        let (w, h) = (cols as i32 * cw + PAD * 2 + SB, rows as i32 * ch + PAD * 2);
        let n = self.sessions.len() as i32;
        let win = cx.open_window(WindowSpec::new("Terminal", w, h).min(cw * 20 + PAD * 2 + SB, ch * 4 + PAD * 2).at(90 + n * 22, 60 + n * 22).raw_ctrl().bg(self.bg_color()));
        let shared = Arc::new(Mutex::new(Shared::default()));
        let waker = cx.waker(win);
        let listener = Listener { waker: waker.clone(), shared: shared.clone() };
        let term = Arc::new(FairMutex::new(Term::new(Config::default(), &TermSize::new(cols, rows), listener.clone())));
        let mut env = std::collections::HashMap::new();
        env.insert("TERM".to_string(), "xterm-256color".to_string());
        env.insert("COLORTERM".to_string(), "truecolor".to_string());
        env.insert("TERM_PROGRAM".to_string(), "NeoOS9-Terminal".to_string());
        // Without -e, the startup command from Default Apps (blank: the login shell).
        let startup = cx.settings.str_or("terminal-shell", "").trim().to_string();
        let custom = cmd.is_none() && !startup.is_empty();
        let cmd = cmd.or_else(|| {
            let v = neoui::xdg::split_exec(&startup);
            v.split_first().map(|(p, a)| (p.clone(), a.to_vec()))
        });
        let mut opts = tty::Options { shell: cmd.map(|(p, a)| tty::Shell::new(p, a)), working_directory: dir.or_else(|| Some(platinum::theme::home())), drain_on_exit: false, env };
        let ws = WindowSize { num_lines: rows as u16, num_cols: cols as u16, cell_width: cw as u16, cell_height: ch as u16 };
        let pty = match tty::new(&opts, ws, win as u64) {
            Ok(p) => p,
            Err(e) if custom => {
                // A mistyped startup command still gets you a shell.
                cx.alert(Some(win), "err", "caution", &format!("The startup command “{startup}” could not be started, so your login shell was used."), &format!("{e}. Change it in the Default Apps control panel."), &["OK"]);
                opts.shell = None;
                match tty::new(&opts, ws, win as u64) {
                    Ok(p) => p,
                    Err(e) => {
                        cx.alert(Some(win), "err", "stop", "The shell could not be started.", &e.to_string(), &["OK"]);
                        return;
                    }
                }
            }
            Err(e) => {
                cx.alert(Some(win), "err", "stop", "The shell could not be started.", &e.to_string(), &["OK"]);
                return;
            }
        };
        let el = match EventLoop::new(term.clone(), listener, pty, false, false) {
            Ok(el) => el,
            Err(e) => {
                cx.alert(Some(win), "err", "stop", "The shell could not be started.", &e.to_string(), &["OK"]);
                return;
            }
        };
        let tx = el.channel();
        el.spawn();
        self.sessions.push(Session { win, term, tx, shared, waker, size: (cols, rows), selecting: false, reported: false });
    }

    fn bg_color(&self) -> Color {
        let b = self.scheme.bg();
        rgb(b.r, b.g, b.b)
    }

    fn idx(&self, win: WinId) -> Option<usize> {
        self.sessions.iter().position(|s| s.win == win)
    }

    fn close_session(&mut self, cx: &mut Cx, win: WinId) {
        if let Some(i) = self.idx(win) {
            let s = self.sessions.remove(i);
            let _ = s.tx.send(Msg::Shutdown);
        }
        cx.close(win);
        if self.sessions.is_empty() {
            cx.quit();
        }
    }

    fn zoom(&mut self, cx: &mut Cx, d: i32) {
        let i = SIZES.iter().position(|&s| s >= self.px).unwrap_or(4) as i32;
        let n = (i + d).clamp(0, SIZES.len() as i32 - 1) as usize;
        self.set_px(cx, if d == 0 { 13 } else { SIZES[n] });
    }

    fn set_px(&mut self, cx: &mut Cx, px: i32) {
        self.px = px;
        self.save_prefs();
        // Keep each window's rows and columns: resize the windows.
        let (cw, ch) = self.cell();
        for s in &self.sessions {
            let (cols, rows) = s.size;
            cx.resize(s.win, cols as i32 * cw + PAD * 2 + SB, rows as i32 * ch + PAD * 2);
        }
        cx.redraw_all();
    }
}

fn send(s: &Session, bytes: Vec<u8>) {
    let _ = s.tx.send(Msg::Input(Cow::Owned(bytes)));
}

/// The bytes a key sends, if any.
fn key_bytes(k: &KeyEvent, mode: TermMode) -> Option<Vec<u8>> {
    let m = k.mods;
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    let modcode = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.ctrl as u8;
    let csi = |end: &str| -> Vec<u8> {
        if modcode > 1 {
            format!("\x1b[1;{modcode}{end}").into_bytes()
        } else if app_cursor {
            format!("\x1bO{end}").into_bytes()
        } else {
            format!("\x1b[{end}").into_bytes()
        }
    };
    let tilde = |n: u8| -> Vec<u8> {
        if modcode > 1 {
            format!("\x1b[{n};{modcode}~").into_bytes()
        } else {
            format!("\x1b[{n}~").into_bytes()
        }
    };
    let mut out = match k.key {
        Key::Enter => vec![b'\r'],
        Key::Escape => vec![0x1b],
        Key::Backspace => vec![if m.ctrl { 0x08 } else { 0x7f }],
        Key::Tab => {
            if m.shift {
                b"\x1b[Z".to_vec()
            } else {
                vec![b'\t']
            }
        }
        Key::Up => csi("A"),
        Key::Down => csi("B"),
        Key::Right => csi("C"),
        Key::Left => csi("D"),
        Key::Home => csi("H"),
        Key::End => csi("F"),
        Key::Insert => tilde(2),
        Key::Delete => tilde(3),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        Key::F(n @ 1..=4) => {
            let c = [b'P', b'Q', b'R', b'S'][n as usize - 1];
            if modcode > 1 {
                format!("\x1b[1;{modcode}{}", c as char).into_bytes()
            } else {
                vec![0x1b, b'O', c]
            }
        }
        Key::F(n @ 5..=12) => tilde([15, 17, 18, 19, 20, 21, 23, 24][n as usize - 5]),
        Key::Char(c) if m.ctrl => {
            let b = match c.to_ascii_lowercase() {
                l @ 'a'..='z' => l as u8 - b'a' + 1,
                '@' | ' ' | '2' => 0,
                '[' | '3' => 0x1b,
                '\\' | '4' => 0x1c,
                ']' | '5' => 0x1d,
                '^' | '6' => 0x1e,
                '_' | '/' | '7' => 0x1f,
                '?' | '8' => 0x7f,
                _ => return None,
            };
            vec![b]
        }
        Key::Char(c) => {
            let c = k.text.unwrap_or(c);
            let mut b = [0u8; 4];
            c.encode_utf8(&mut b).as_bytes().to_vec()
        }
        _ => return None,
    };
    // Alt (Meta) sends Escape first.
    if m.alt && matches!(k.key, Key::Char(_) | Key::Backspace | Key::Enter) {
        out.insert(0, 0x1b);
    }
    Some(out)
}

impl App for Terminal {
    fn ui(&mut self, ui: &mut Ui) {
        let Some(si) = self.idx(ui.win) else { return };
        let (w, h) = (ui.w, ui.h);
        let (cw, ch) = self.cell();
        let scheme = self.scheme;
        let (f, fb) = (self.font(), self.bold());
        let mono = f.width("i") == f.width("M");
        let self_px = self.px;
        let fkey = f as *const Font as usize;
        let mut squeezed = std::mem::take(&mut self.squeezed);
        let s = &mut self.sessions[si];
        s.waker.clear();

        // News from the shell.
        let (title, exited, writes, copy) = {
            let mut g = s.shared.lock().unwrap();
            (g.title.take(), g.exited, std::mem::take(&mut g.writes), g.copy.take())
        };
        for wr in writes {
            send(s, wr.into_bytes());
        }
        if let Some(t) = copy {
            ui.cx.set_clipboard(&t);
        }
        if let Some(t) = title {
            let t = if t.trim().is_empty() { "Terminal".to_string() } else { t };
            ui.cx.set_title(s.win, &t);
        }
        if exited {
            let win = s.win;
            self.close_session(ui.cx, win);
            return;
        }

        // Fit the grid to the window.
        let cols = ((w - PAD * 2 - SB) / cw).max(2) as usize;
        let rows = ((h - PAD * 2) / ch).max(1) as usize;
        if (cols, rows) != s.size {
            s.size = (cols, rows);
            s.term.lock().resize(TermSize::new(cols, rows));
            let _ = s.tx.send(Msg::Resize(WindowSize { num_lines: rows as u16, num_cols: cols as u16, cell_width: cw as u16, cell_height: ch as u16 }));
        }

        let area = Rect::new(0, 0, w - SB, h);
        let to_cell = |mx: i32, my: i32| -> (usize, usize, Side) {
            let cx = ((mx - PAD).max(0) / cw).min(cols as i32 - 1);
            let cy = ((my - PAD).max(0) / ch).min(rows as i32 - 1);
            let side = if (mx - PAD) % cw < cw / 2 { Side::Left } else { Side::Right };
            (cx as usize, cy as usize, side)
        };

        // Keys.
        let mut zoom = None;
        let keys = ui.keys();
        {
            let mut term = s.term.lock();
            let mode = *term.mode();
            for k in &keys {
                if k.mods.sup {
                    continue;
                }
                // Text size: Ctrl = / + / - / 0.
                if k.mods.ctrl {
                    match k.key {
                        Key::Char('=') | Key::Char('+') => {
                            zoom = Some(1);
                            continue;
                        }
                        Key::Char('-') if !k.mods.shift => {
                            zoom = Some(-1);
                            continue;
                        }
                        Key::Char('0') => {
                            zoom = Some(0);
                            continue;
                        }
                        _ => {}
                    }
                }
                // Shift+PageUp/PageDown scroll back.
                if k.mods.shift && !mode.contains(TermMode::ALT_SCREEN) && matches!(k.key, Key::PageUp | Key::PageDown) {
                    term.scroll_display(if k.key == Key::PageUp { Scroll::PageUp } else { Scroll::PageDown });
                    continue;
                }
                if let Some(b) = key_bytes(k, mode) {
                    term.scroll_display(Scroll::Bottom);
                    term.selection = None;
                    let _ = s.tx.send(Msg::Input(Cow::Owned(b)));
                }
            }
        }

        // The mouse: wheel, selection, or reports to programs that ask.
        let (mx, my) = ui.mouse();
        let sc = ui.take_scroll(area);
        {
            let mut term = s.term.lock();
            let mode = *term.mode();
            let mouse_mode = mode.intersects(TermMode::MOUSE_MODE) && !ui.mods().shift;
            let sgr = mode.contains(TermMode::SGR_MOUSE);
            let (cx_, cy_, side) = to_cell(mx, my);
            let report = |b: u32, press: bool, tx: &EventLoopSender| {
                let seq = if sgr {
                    format!("\x1b[<{};{};{}{}", b, cx_ + 1, cy_ + 1, if press { 'M' } else { 'm' })
                } else {
                    let bb = if press { b } else { 3 };
                    let enc = |v: usize| char::from_u32((v as u32 + 33).min(255)).unwrap_or(' ');
                    format!("\x1b[M{}{}{}", char::from_u32(bb + 32).unwrap_or(' '), enc(cx_), enc(cy_))
                };
                let _ = tx.send(Msg::Input(Cow::Owned(seq.into_bytes())));
            };
            if sc != 0 {
                if mouse_mode {
                    for _ in 0..sc.abs() {
                        report(if sc < 0 { 64 } else { 65 }, true, &s.tx);
                    }
                } else if mode.contains(TermMode::ALT_SCREEN) && mode.contains(TermMode::ALTERNATE_SCROLL) {
                    let seq: &[u8] = if sc < 0 { if mode.contains(TermMode::APP_CURSOR) { b"\x1bOA" } else { b"\x1b[A" } } else if mode.contains(TermMode::APP_CURSOR) { b"\x1bOB" } else { b"\x1b[B" };
                    let mut v = vec![];
                    for _ in 0..sc.abs() * 3 {
                        v.extend_from_slice(seq);
                    }
                    let _ = s.tx.send(Msg::Input(Cow::Owned(v)));
                } else {
                    term.scroll_display(Scroll::Delta(-sc * 3));
                }
            }
            let off = term.grid().display_offset();
            let point = Point::new(Line(cy_ as i32) - off as i32, Column(cx_));
            if ui.pressed_in(area) {
                if mouse_mode {
                    report(0, true, &s.tx);
                    s.reported = true;
                } else {
                    let ty = match ui.clicks() {
                        2 => SelectionType::Semantic,
                        n if n >= 3 => SelectionType::Lines,
                        _ => SelectionType::Simple,
                    };
                    term.selection = Some(Selection::new(ty, point, side));
                    s.selecting = true;
                }
            } else if ui.mouse_down() {
                if s.reported {
                    if mode.contains(TermMode::MOUSE_DRAG) || mode.contains(TermMode::MOUSE_MOTION) {
                        report(32, true, &s.tx);
                    }
                } else if s.selecting {
                    if let Some(sel) = term.selection.as_mut() {
                        sel.update(point, side);
                    }
                    // Past the top or bottom: scroll while selecting.
                    if my < 0 {
                        term.scroll_display(Scroll::Delta(1));
                    } else if my > h {
                        term.scroll_display(Scroll::Delta(-1));
                    }
                    ui.frame_in(50);
                }
            }
            if ui.released() {
                if s.reported {
                    report(0, false, &s.tx);
                    s.reported = false;
                }
                if s.selecting {
                    s.selecting = false;
                    if term.selection.as_ref().map(|x| x.is_empty()).unwrap_or(false) {
                        term.selection = None;
                    }
                }
            }
        }
        ui.cursor_rect(area, platinum::cursors::Shape::IBeam);

        // Draw.
        let fg_def = scheme.fg();
        let bg_def = scheme.bg();
        let sel_col = ui.cx.settings.highlight();
        let focused = ui.window_focused();
        let to_color = |c: Rgb| rgb(c.r, c.g, c.b);
        let term = s.term.lock();
        let content = term.renderable_content();
        let colors = content.colors;
        let resolve = |c: TColor, fg: bool, _bold: bool| -> Rgb {
            match c {
                TColor::Spec(rgb) => rgb,
                TColor::Indexed(i) => {
                    if let Some(c) = colors[i as usize] {
                        return c;
                    }
                    match i {
                        0..=15 => scheme.ansi(i as usize),
                        16..=231 => {
                            let n = i - 16;
                            let v = |x: u8| if x == 0 { 0 } else { 55 + x * 40 };
                            Rgb { r: v(n / 36), g: v((n / 6) % 6), b: v(n % 6) }
                        }
                        _ => {
                            let g = 8 + (i - 232) * 10;
                            Rgb { r: g, g, b: g }
                        }
                    }
                }
                TColor::Named(n) => {
                    if let Some(c) = colors[n] {
                        return c;
                    }
                    match n {
                        NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::Cursor => fg_def,
                        NamedColor::DimForeground => {
                            Rgb { r: ((fg_def.r as u16 + bg_def.r as u16) / 2) as u8, g: ((fg_def.g as u16 + bg_def.g as u16) / 2) as u8, b: ((fg_def.b as u16 + bg_def.b as u16) / 2) as u8 }
                        }
                        NamedColor::Background => bg_def,
                        _ => {
                            let k = n as usize;
                            if k < 16 {
                                scheme.ansi(k)
                            } else if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&k) {
                                scheme.ansi(k - NamedColor::DimBlack as usize)
                            } else if fg {
                                fg_def
                            } else {
                                bg_def
                            }
                        }
                    }
                }
            }
        };
        let bg_fill = to_color(bg_def);
        ui.c.fill(Rect::new(0, 0, w - SB, h), bg_fill);
        let sel = content.selection;
        let off = content.display_offset as i32;
        let mut buf = [0u8; 4];
        for cell in content.display_iter {
            let row = cell.point.line.0 + off;
            let col = cell.point.column.0 as i32;
            if row < 0 || row as usize >= rows {
                continue;
            }
            let flags = cell.flags;
            if flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let x = PAD + col * cw;
            let y = PAD + row * ch;
            let wide = flags.contains(Flags::WIDE_CHAR);
            let cwid = if wide { cw * 2 } else { cw };
            let bold = flags.contains(Flags::BOLD);
            let mut fg = resolve(cell.fg, true, bold);
            let mut bg = resolve(cell.bg, false, false);
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if flags.contains(Flags::DIM) {
                fg = Rgb { r: ((fg.r as u16 + bg.r as u16) / 2) as u8, g: ((fg.g as u16 + bg.g as u16) / 2) as u8, b: ((fg.b as u16 + bg.b as u16) / 2) as u8 };
            }
            let selected = sel.map(|r| r.contains(cell.point)).unwrap_or(false);
            let mut bgc = to_color(bg);
            let mut fgc = to_color(fg);
            if selected {
                bgc = sel_col;
                if scheme == Scheme::Dark {
                    fgc = rgb(0, 0, 0);
                }
            }
            if bgc != bg_fill {
                ui.c.fill(Rect::new(x, y, cwid, ch), bgc);
            }
            let is_cursor = cell.point == content.cursor.point && content.cursor.shape != CursorShape::Hidden && term.mode().contains(TermMode::SHOW_CURSOR);
            if is_cursor && focused && content.cursor.shape == CursorShape::Block {
                ui.c.fill(Rect::new(x, y, cwid, ch), to_color(resolve(TColor::Named(NamedColor::Cursor), true, false)));
                fgc = to_color(bg_def);
            }
            if cell.c != ' ' && cell.c != '\0' && !flags.contains(Flags::HIDDEN) {
                let ch_s = cell.c.encode_utf8(&mut buf);
                let mut face = if bold { fb.unwrap_or(f) } else { f };
                let mut synth = bold && fb.is_none();
                if !face.has(cell.c) {
                    // Icons (Nerd Font symbols), CJK and other characters the
                    // font lacks come from the scalable fallbacks.
                    face = font::sized(if bold { Face::MonoBold } else { Face::Mono }, self_px);
                    synth = false;
                }
                let st = font::Style { bold: synth, italic: false, underline: false };
                if mono {
                    face.draw_styled(ui.c, x, y + face.baseline, ch_s, fgc, st);
                } else {
                    // Proportional fonts: centre each letter in its cell, and
                    // squeeze the few that are too wide.
                    let iw = face.ink_width(ch_s) + synth as i32;
                    if iw <= cwid - 1 {
                        let ix = face.ink(ch_s).map(|(l, _)| l).unwrap_or(0);
                        face.draw_styled(ui.c, x + (cwid - iw) / 2 - ix, y + face.baseline, ch_s, fgc, st);
                    } else {
                        let key = (fkey, bold, cell.c, cwid);
                        let m = squeezed.entry(key).or_insert_with(|| squeeze(face, synth, ch_s, cwid - 1, ch));
                        let mut img = m.clone();
                        for p in img.px.iter_mut() {
                            *p = (*p & 0xFF00_0000) | (fgc & 0xFF_FFFF);
                        }
                        ui.c.image(&img, x, y);
                    }
                }
            }
            if flags.intersects(Flags::ALL_UNDERLINES) {
                ui.c.hline(x, x + cwid - 1, y + f.baseline + 1, fgc);
            }
            if flags.contains(Flags::STRIKEOUT) {
                ui.c.hline(x, x + cwid - 1, y + ch / 2, fgc);
            }
            if is_cursor {
                let cc = to_color(resolve(TColor::Named(NamedColor::Cursor), true, false));
                match content.cursor.shape {
                    CursorShape::Beam => ui.c.fill(Rect::new(x, y, 2, ch), cc),
                    CursorShape::Underline => ui.c.fill(Rect::new(x, y + ch - 2, cwid, 2), cc),
                    CursorShape::Block if focused => {}
                    _ => ui.c.outline(Rect::new(x, y, cwid, ch), cc),
                }
            }
        }
        self.squeezed = squeezed;
        // Scroll back with the scroll bar.
        let history = term.grid().history_size() as i32;
        let mut v = history - off;
        drop(term);
        if ui.scrollbar(Rect::new(w - SB, -1, SB + 1, h + 2), true, &mut v, history, rows as i32, 1) {
            let new_off = history - v;
            s.term.lock().scroll_display(Scroll::Delta(new_off - off));
        }
        if let Some(d) = zoom {
            self.zoom(ui.cx, d);
        }
    }

    fn menus(&mut self, win: WinId) -> Vec<Menu> {
        let has_sel = self.idx(win).map(|i| self.sessions[i].term.lock().selection.as_ref().map(|s| !s.is_empty()).unwrap_or(false)).unwrap_or(false);
        vec![
            Menu::new(
                "File",
                vec![
                    MenuItem::new("file.new", "New Window").key("shift+N"),
                    MenuItem::sep(),
                    MenuItem::new("file.close", "Close Window").key("shift+W"),
                    MenuItem::new("app.quit", "Quit").key("shift+Q"),
                ],
            ),
            Menu::new(
                "Edit",
                vec![
                    MenuItem::new("edit.copy", "Copy").key("shift+C").enabled(has_sel),
                    MenuItem::new("edit.paste", "Paste").key("shift+V"),
                    MenuItem::new("edit.select_all", "Select All").key("shift+A"),
                    MenuItem::sep(),
                    MenuItem::new("t.clear", "Clear Scrollback").key("shift+K"),
                    MenuItem::new("t.reset", "Reset Terminal"),
                ],
            ),
            Menu::new(
                "View",
                vec![
                    MenuItem::new("t.bigger", "Bigger Text").key("="),
                    MenuItem::new("t.smaller", "Smaller Text").key("-"),
                    MenuItem::new("t.actual", "Actual Size").key("0"),
                    MenuItem::new("", "Text Size").sub(SIZES.iter().map(|&p| MenuItem::new(&format!("t.px:{p}"), &format!("{p} point")).checked(p == self.px)).collect()),
                    MenuItem::sep(),
                    MenuItem::new("t.scheme:platinum", "Platinum Colours").checked(self.scheme == Scheme::Platinum),
                    MenuItem::new("t.scheme:dark", "Dark Colours").checked(self.scheme == Scheme::Dark),
                    MenuItem::sep(),
                    MenuItem::new("t.startup", "Startup Command & Font…"),
                ],
            ),
            super::help_menu("Terminal"),
        ]
    }

    fn settings_changed(&mut self, cx: &mut Cx) {
        let f = cx.settings.str_or("terminal-font", "").to_string();
        if f != self.font_name {
            // Same rows and columns in the new font.
            self.font_name = f;
            self.set_px(cx, self.px);
        }
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        let si = self.idx(win);
        match id {
            "file.new" => self.open(cx, None, None),
            "file.close" => self.close_session(cx, win),
            "app.quit" => {
                for s in &self.sessions {
                    let _ = s.tx.send(Msg::Shutdown);
                }
                cx.quit();
            }
            "edit.copy" => {
                if let Some(t) = si.and_then(|i| self.sessions[i].term.lock().selection_to_string()) {
                    cx.set_clipboard(&t);
                }
            }
            "edit.paste" => {
                let text = cx.clipboard();
                if let Some(i) = si {
                    let s = &self.sessions[i];
                    let bracketed = s.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
                    let body = if bracketed { text.replace('\x1b', "") } else { text.replace("\r\n", "\r").replace('\n', "\r") };
                    let mut b = vec![];
                    if bracketed {
                        b.extend_from_slice(b"\x1b[200~");
                    }
                    b.extend_from_slice(body.as_bytes());
                    if bracketed {
                        b.extend_from_slice(b"\x1b[201~");
                    }
                    s.term.lock().scroll_display(Scroll::Bottom);
                    send(s, b);
                }
            }
            "edit.select_all" => {
                if let Some(i) = si {
                    let mut t = self.sessions[i].term.lock();
                    let top = Point::new(t.grid().topmost_line(), Column(0));
                    let bottom = Point::new(t.grid().bottommost_line(), t.grid().last_column());
                    let mut sel = Selection::new(SelectionType::Simple, top, Side::Left);
                    sel.update(bottom, Side::Right);
                    t.selection = Some(sel);
                }
            }
            "t.clear" => {
                if let Some(i) = si {
                    self.sessions[i].term.lock().grid_mut().clear_history();
                }
            }
            "t.startup" => crate::catalog::launch("panel:defaultapps"),
            "t.reset" => {
                if let Some(i) = si {
                    send(&self.sessions[i], b"\x1bc".to_vec());
                }
            }
            "t.bigger" => self.zoom(cx, 1),
            "t.smaller" => self.zoom(cx, -1),
            "t.actual" => self.zoom(cx, 0),
            _ => {
                if let Some(p) = id.strip_prefix("t.px:").and_then(|p| p.parse().ok()) {
                    self.set_px(cx, p);
                } else if let Some(sc) = id.strip_prefix("t.scheme:") {
                    self.scheme = if sc == "dark" { Scheme::Dark } else { Scheme::Platinum };
                    self.save_prefs();
                    cx.redraw_all();
                } else {
                    common_menu(cx, win, id, "Terminal", "Your shell, in a NeoOS window.\n\nCtrl keys go to the shell, so menu shortcuts use Ctrl+Shift: ⇧⌘C copies, ⇧⌘V pastes, ⇧⌘N opens a new window. Ctrl+= and Ctrl+- change the text size; Shift+Page Up scrolls back.");
                }
            }
        }
        cx.redraw(win);
    }

    fn close(&mut self, cx: &mut Cx, win: WinId) {
        self.close_session(cx, win);
    }
}
