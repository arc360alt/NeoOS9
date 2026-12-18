//! The NeoOS 9 Installer.
//!
//! A Mac OS 9 style window (with its own Platinum frame, so it looks right
//! inside any desktop) that walks you through installing NeoOS 9: what gets
//! installed, an administrator password in a Platinum dialog, then a
//! progress bar while install.sh does the work (its output is under
//! "Show Details"). If NeoOS is already installed it points you to
//! Software Update instead.
//!
//! Run it from a copy of the repository (it uses that copy's install.sh),
//! or on its own: it then downloads NeoOS from GitHub first.

use neoui::{App, Cx, Key, TextBuf, Ui, WinId, WinKind, WindowSpec};
use platinum::frame::{self, FrameState, Part, Style};
use platinum::{font, gray, icons, widgets, Rect, BLACK, WHITE};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

const REPO: &str = "https://github.com/arc360alt/NeoOS9.git";
const TARBALL: &str = "https://github.com/arc360alt/NeoOS9/archive/refs/heads/main.tar.gz";
/// The window, frame included.
const W: i32 = 560;
const H: i32 = 400;
const PW_W: i32 = 400;
const PW_H: i32 = 196;
const PASS_ENV: &str = "NEOOS9_INSTALLER_PASSWORD";

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Installed,
    Welcome,
    Options,
    Installing,
    Done,
}

#[derive(Clone, PartialEq)]
enum PwCheck {
    Idle,
    Busy,
    Wrong,
    Failed(String),
}

#[derive(Default)]
struct Run {
    lines: Vec<String>,
    progress: f32,
    status: String,
    finished: Option<bool>,
    restart_needed: bool,
}

struct Installer {
    win: WinId,
    pw_win: Option<WinId>,
    page: Page,
    who: usize,
    login_screen: bool,
    boot_screen: bool,
    sounds: bool,
    deps: bool,
    pass: TextBuf,
    pw_check: Arc<Mutex<PwCheck>>,
    pw_focused: bool,
    run: Arc<Mutex<Run>>,
    details: bool,
    scroll: i32,
    /// Dragging a window by its title bar: offset from the pointer.
    drag: Option<(WinId, i32, i32)>,
    close_down: bool,
}

fn exe() -> String {
    neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "neoos9-installer".into())
}

fn home() -> PathBuf {
    platinum::theme::home()
}

/// Is NeoOS already installed?
fn installed() -> Option<PathBuf> {
    if let Some(p) = neoui::xdg::which("neoos9") {
        return Some(p);
    }
    [PathBuf::from("/usr/local/bin/neoos9"), PathBuf::from("/usr/bin/neoos9"), home().join(".local/bin/neoos9")].into_iter().find(|p| p.is_file())
}

fn is_source(d: &Path) -> bool {
    d.join("install.sh").is_file() && d.join("crates/neoos9/Cargo.toml").is_file()
}

/// The copy of NeoOS this installer came with (it lives in the repository).
fn local_source() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("NEOOS9_SOURCE").map(PathBuf::from).filter(|d| is_source(d)) {
        return Some(d);
    }
    let mut starts = vec![];
    if let Ok(e) = neoui::xdg::current_exe() {
        starts.push(e);
    }
    if let Ok(c) = std::env::current_dir() {
        starts.push(c.join("x"));
    }
    for s in starts {
        for d in s.ancestors().skip(1) {
            if is_source(d) {
                return Some(d.to_path_buf());
            }
        }
    }
    None
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Run install.sh (downloading NeoOS first if needed), feeding `run`.
fn install(run: Arc<Mutex<Run>>, waker: neoui::Waker, password: Option<String>, args: Vec<String>) {
    let say = |status: &str, p: f32| {
        let mut r = run.lock().unwrap();
        r.status = status.to_string();
        r.progress = r.progress.max(p);
    };
    let log = |l: String| {
        run.lock().unwrap().lines.push(l);
    };
    let finish = |ok: bool, msg: &str| {
        let mut r = run.lock().unwrap();
        r.finished = Some(ok);
        r.status = msg.to_string();
        if ok {
            r.progress = 1.0;
        }
    };
    let src = match local_source() {
        Some(s) => s,
        None => {
            say("Downloading NeoOS 9...", 0.01);
            waker.wake();
            let dir = home().join(".cache/neoos9-installer/NeoOS9");
            let _ = std::fs::remove_dir_all(&dir);
            let _ = std::fs::create_dir_all(dir.parent().unwrap());
            let ok = if neoui::xdg::which("git").is_some() {
                Command::new("git").args(["clone", "--depth", "1", REPO]).arg(&dir).stdin(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
            } else {
                let _ = std::fs::create_dir_all(&dir);
                Command::new("sh").arg("-c").arg(format!("curl -fsSL {TARBALL} | tar xz -C {} --strip-components=1", shell_quote(&dir.to_string_lossy()))).status().map(|s| s.success()).unwrap_or(false)
            };
            if !ok || !is_source(&dir) {
                log("Could not download NeoOS from GitHub. Check your internet connection.".into());
                finish(false, "NeoOS 9 couldn't be downloaded.");
                waker.wake();
                return;
            }
            dir
        }
    };
    say("Getting ready...", 0.02);
    waker.wake();
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg("exec sh ./install.sh \"$@\" 2>&1").arg("sh").args(&args).current_dir(&src).stdin(Stdio::null()).stdout(Stdio::piped());
    let path = std::env::var("PATH").unwrap_or_default();
    cmd.env("PATH", format!("{}:{path}", home().join(".cargo/bin").display()));
    if let Some(p) = &password {
        // sudo asks this program for the password (it prints it).
        cmd.env("NEOOS9_SUDO", "sudo -A").env("SUDO_ASKPASS", exe()).env(PASS_ENV, p);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            log(format!("Could not run install.sh: {e}"));
            finish(false, "The installation couldn't start.");
            waker.wake();
            return;
        }
    };
    let out = child.stdout.take().unwrap();
    let mut phase = (0.02f32, 0.2f32);
    for line in BufReader::new(out).lines().map_while(Result::ok) {
        let l = line.trim_end().to_string();
        {
            let mut r = run.lock().unwrap();
            let mut set = |status: &str, from: f32, to: f32| {
                r.status = status.into();
                r.progress = r.progress.max(from);
                phase = (from, to);
            };
            if l.starts_with("Installing the programs NeoOS 9 needs") {
                set("Installing the software NeoOS 9 needs...", 0.03, 0.2);
            } else if l.starts_with("Building NeoOS 9") {
                set("Building NeoOS 9 (this takes a few minutes)...", 0.2, 0.72);
            } else if l.starts_with("Building the web view") {
                set("Building the Voyager web browser...", 0.72, 0.86);
            } else if l.starts_with("Installing into") {
                set("Copying NeoOS 9 into place...", 0.87, 0.89);
            } else if l.starts_with("Getting the Mac OS 9 Platinum sound track") {
                set("Downloading the Platinum sounds...", 0.89, 0.92);
            } else if l.starts_with("Installing SDDM") || l.starts_with("Installing the NeoOS login screen") {
                set("Setting up the login screen...", 0.93, 0.95);
            } else if l.starts_with("Installing the NeoOS boot screen") || l.starts_with("Installing Plymouth") {
                set("Setting up the boot screen...", 0.95, 0.99);
            } else {
                // Creep towards the end of the current step.
                let (_, to) = phase;
                let step = if l.trim_start().starts_with("Compiling") { 0.035 } else { 0.01 };
                r.progress += (to - r.progress).max(0.0) * step;
            }
            if l.contains("next time you restart") {
                r.restart_needed = true;
            }
            r.lines.push(l);
            if r.lines.len() > 5000 {
                r.lines.drain(..1000);
            }
        }
        waker.wake();
    }
    let ok = child.wait().map(|s| s.success()).unwrap_or(false);
    if ok {
        finish(true, "NeoOS 9 is installed.");
    } else {
        finish(false, "The installation didn't finish.");
    }
    waker.wake();
}

/// Check the password with sudo (Ok(true) right, Ok(false) wrong).
fn check_password(pass: &str) -> Result<bool, String> {
    use std::io::Write;
    let mut c = Command::new("sudo").args(["-k", "-S", "-p", "", "-v"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| format!("sudo could not be started: {e}"))?;
    if let Some(mut i) = c.stdin.take() {
        let _ = writeln!(i, "{pass}");
    }
    let out = c.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(true);
    }
    let err = String::from_utf8_lossy(&out.stderr).to_lowercase();
    if err.contains("not in the sudoers") || err.contains("not allowed") {
        return Err("Your account isn't an administrator (it isn't in the sudoers file).".into());
    }
    Ok(false)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // sudo's askpass: print the password the installer was given.
    if args.iter().any(|a| a == "--askpass") || std::env::var_os(PASS_ENV).is_some() {
        println!("{}", std::env::var(PASS_ENV).unwrap_or_default());
        return;
    }
    neoui::run("NeoOS 9 Installer", "NeoOS9-Installer", Some(icons::logo(32)), |cx| {
        let (sw, sh) = cx.x.screen_size();
        let (sw, sh) = (sw / cx.scale, sh / cx.scale);
        let win = cx.open_window(WindowSpec::new("NeoOS 9 Installer", W + frame::SHADOW, H + frame::SHADOW).fixed().frameless().at((sw - W) / 2, (sh - H) / 3));
        shape(cx, win, W, H);
        let page = if installed().is_some() && !args.iter().any(|a| a == "--reinstall") { Page::Installed } else { Page::Welcome };
        Installer {
            win,
            pw_win: None,
            page,
            who: 0,
            login_screen: true,
            boot_screen: true,
            sounds: true,
            deps: true,
            pass: TextBuf::new(""),
            pw_check: Arc::new(Mutex::new(PwCheck::Idle)),
            pw_focused: false,
            run: Arc::new(Mutex::new(Run::default())),
            details: false,
            scroll: 0,
            drag: None,
            close_down: false,
        }
    });
}

/// Cut the window to the frame plus its one-pixel drop shadow.
fn shape(cx: &mut Cx, win: WinId, w: i32, h: i32) {
    use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
    use x11rb::protocol::xproto::{ClipOrdering, Rectangle};
    let s = cx.scale;
    let r = |x: i32, y: i32, rw: i32, rh: i32| Rectangle { x: (x * s) as i16, y: (y * s) as i16, width: (rw * s) as u16, height: (rh * s) as u16 };
    let rects = [r(0, 0, w, h), r(w, 2, 1, h - 1), r(2, h, w - 1, 1)];
    let _ = cx.x.conn.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::UNSORTED, win, 0, 0, &rects);
    cx.x.flush();
}

impl Installer {
    /// The Platinum frame; handles dragging and the close box. Returns the
    /// content's top-left and whether the close box was clicked.
    fn chrome(&mut self, ui: &mut Ui, title: &str, style: Style, w: i32, h: i32, closable: bool) -> (i32, i32, bool) {
        ui.want_motion();
        let active = ui.window_focused();
        let (mx, my) = ui.mouse();
        let mut st = FrameState { style, w, h, active, collapsed: false, has_close: closable, has_zoom: false, has_collapse: false, has_grow: false, pressed: Part::None, title };
        let part = frame::hit(&st, mx, my);
        let mut closed = false;
        if ui.pressed() {
            match part {
                Part::Close if closable => self.close_down = true,
                Part::Drag if my < frame::margins(style).top => {
                    let (rx, ry) = ui.root_mouse();
                    let (ox, oy) = ui.cx.window_origin(ui.win);
                    let s = ui.cx.scale;
                    self.drag = Some((ui.win, rx - ox * s, ry - oy * s));
                }
                _ => {}
            }
        }
        if let Some((dw, dx, dy)) = self.drag {
            if dw == ui.win {
                if ui.mouse_down() {
                    let (rx, ry) = ui.root_mouse();
                    let s = ui.cx.scale;
                    ui.cx.move_window(ui.win, (rx - dx) / s, (ry - dy) / s);
                } else {
                    self.drag = None;
                }
            }
        }
        if self.close_down {
            if part == Part::Close && ui.mouse_down() {
                st.pressed = Part::Close;
            }
            if !ui.mouse_down() {
                self.close_down = false;
                closed = part == Part::Close;
            }
        }
        frame::paint(ui.c, &st, gray(0xD));
        let m = frame::margins(style);
        ui.c.fill(Rect::new(m.left, m.top, w - m.left - m.right, h - m.top - m.bottom), gray(0xD));
        (m.left, m.top, closed)
    }

    fn start_install(&mut self, cx: &mut Cx, password: Option<String>) {
        let mut args = vec!["--no-restart".to_string()];
        if self.who == 1 {
            args.push("--user".into());
        }
        if !self.login_screen {
            args.push("--no-login-screen".into());
        }
        args.push(if self.boot_screen { "--boot-screen" } else { "--no-boot-screen" }.into());
        if !self.sounds {
            args.push("--no-sounds".into());
        }
        if !self.deps {
            args.push("--no-deps".into());
        }
        *self.run.lock().unwrap() = Run { status: "Getting ready...".into(), ..Default::default() };
        self.page = Page::Installing;
        let run = self.run.clone();
        let waker = cx.waker(self.win);
        std::thread::spawn(move || install(run, waker, password, args));
    }

    fn ask_password(&mut self, cx: &mut Cx) {
        if unsafe { libc::geteuid() } == 0 {
            self.start_install(cx, None);
            return;
        }
        if self.pw_win.is_some() {
            return;
        }
        let (ox, oy) = cx.window_origin(self.win);
        let pw = cx.open_window(WindowSpec::new("Authenticate", PW_W + frame::SHADOW, PW_H + frame::SHADOW).kind(WinKind::Dialog).fixed().frameless().transient(self.win).at(ox + (W - PW_W) / 2, oy + 60));
        shape(cx, pw, PW_W, PW_H);
        self.pw_win = Some(pw);
        self.pass = TextBuf::new("");
        self.pw_focused = false;
        *self.pw_check.lock().unwrap() = if neoui::xdg::which("sudo").is_some() { PwCheck::Idle } else { PwCheck::Failed("This needs the sudo command, which isn't installed.".into()) };
    }

    fn password_ui(&mut self, ui: &mut Ui) {
        let (ox, oy, _) = self.chrome(ui, "Authenticate", Style::Dialog, PW_W, PW_H, false);
        let state = self.pw_check.lock().unwrap().clone();
        if let Some(k) = icons::icon("cp-keychain", 32) {
            ui.image(&k, ox + 16, oy + 14);
        }
        let f = font::system();
        let mut y = oy + 26;
        for l in f.wrap("The installer needs an administrator password to install NeoOS 9.", PW_W - ox - 80).iter().take(2) {
            f.draw(ui.c, ox + 62, y, l, BLACK);
            y += 16;
        }
        let user = std::env::var("USER").unwrap_or_default();
        let fy = oy + 70;
        ui.label(ox + 62, fy + 4, "Name:");
        ui.label(ox + 140, fy + 4, &user);
        ui.label(ox + 62, fy + 30, "Password:");
        let field = Rect::new(ox + 140, fy + 15, PW_W - ox - 160, 22);
        if !self.pw_focused {
            ui.focus_field(field);
            self.pw_focused = true;
        }
        let r = ui.password_field(field, &mut self.pass);
        match &state {
            PwCheck::Wrong => ui.small(ox + 140, fy + 52, "Sorry, that password is incorrect. Try again."),
            PwCheck::Failed(e) => {
                let mut yy = fy + 52;
                for l in font::views().wrap(e, PW_W - ox - 160).iter().take(2) {
                    ui.small(ox + 140, yy, l);
                    yy += 12;
                }
            }
            PwCheck::Busy => ui.small(ox + 140, fy + 52, "Checking..."),
            PwCheck::Idle => {}
        }
        let busy = state == PwCheck::Busy;
        let can = !busy && !self.pass.text.is_empty() && !matches!(state, PwCheck::Failed(_));
        let by = PW_H - 34;
        if ui.button_ex(Rect::new(PW_W - 190, by, 76, 20), "Cancel", false, !busy) || ui.key(Key::Escape) {
            let w = ui.win;
            ui.cx.close(w);
            self.pw_win = None;
            return;
        }
        if ui.button_ex(Rect::new(PW_W - 100, by, 76, 20), "OK", true, can) || (r.enter && can) {
            *self.pw_check.lock().unwrap() = PwCheck::Busy;
            let pass = self.pass.text.clone();
            let check = self.pw_check.clone();
            let waker = ui.cx.waker(self.win);
            let wake2 = ui.cx.waker(ui.win);
            std::thread::spawn(move || {
                let r = match check_password(&pass) {
                    Ok(true) => PwCheck::Idle,
                    Ok(false) => PwCheck::Wrong,
                    Err(e) => PwCheck::Failed(e),
                };
                let ok = r == PwCheck::Idle;
                *check.lock().unwrap() = if ok { PwCheck::Failed(format!("\u{1}{pass}")) } else { r };
                waker.wake();
                wake2.wake();
            });
        }
    }

    fn para(ui: &mut Ui, x: i32, y: i32, w: i32, text: &str) -> i32 {
        let f = font::views();
        let mut y = y;
        for para in text.split('\n') {
            for l in f.wrap(para, w) {
                f.draw(ui.c, x, y, &l, BLACK);
                y += 14;
            }
            y += 6;
        }
        y
    }

    fn header(ui: &mut Ui, x: i32, y: i32, title: &str) {
        ui.image(&icons::logo(64), x, y);
        let big = font::sized(font::Face::SansBold, 18);
        big.draw(ui.c, x + 80, y + 30, title, BLACK);
        ui.c.hline(x, W - x - 1, y + 74, gray(9));
        ui.c.hline(x, W - x - 1, y + 75, WHITE);
    }

    fn main_ui(&mut self, ui: &mut Ui) {
        let (ox, oy, closed) = self.chrome(ui, "NeoOS 9 Installer", Style::Document, W, H, self.page != Page::Installing);
        if closed {
            ui.cx.quit();
            return;
        }
        // The password dialog's answer.
        let st = self.pw_check.lock().unwrap().clone();
        if let PwCheck::Failed(m) = &st {
            if let Some(pass) = m.strip_prefix('\u{1}') {
                let pass = pass.to_string();
                *self.pw_check.lock().unwrap() = PwCheck::Idle;
                if let Some(w) = self.pw_win.take() {
                    ui.cx.close(w);
                }
                let cx = &mut *ui.cx;
                self.start_install(cx, Some(pass));
            }
        }
        let x = ox + 20;
        let cw = W - 2 * x;
        let by = H - 40;
        match self.page {
            Page::Installed => {
                Self::header(ui, x, oy + 14, "NeoOS 9 is already installed");
                let y = Self::para(
                    ui,
                    x,
                    oy + 112,
                    cw,
                    "There's nothing to install: NeoOS 9 is already on this computer.\nTo get new versions, use Software Update. It checks GitHub for new versions while you're logged in to NeoOS and builds them for you automatically. You can open it from the NeoOS menu ▸ Control Panels ▸ Software Update, or with the button below.\nTo install again anyway, run the installer with --reinstall.",
                );
                let _ = y;
                if ui.button_ex(Rect::new(W - x - 90, by, 90, 20), "Quit", false, true) {
                    ui.cx.quit();
                }
                let label = "Open Software Update";
                let bw = widgets::button_width(label);
                if ui.button_ex(Rect::new(W - x - 100 - bw - 4, by, bw, 20), label, true, true) || ui.key(Key::Enter) {
                    if let Some(p) = installed() {
                        let _ = neoui::xdg::spawn(&[p.to_string_lossy().to_string(), "panel".into(), "softwareupdate".into()], None);
                    }
                    ui.cx.quit();
                }
            }
            Page::Welcome => {
                Self::header(ui, x, oy + 14, "Welcome to NeoOS 9");
                Self::para(
                    ui,
                    x,
                    oy + 112,
                    cw,
                    "This installer puts NeoOS 9, a Mac OS 9 style desktop, on your computer. It brings its own window manager, menu bar, Seeker file browser, control panels, the Voyager web browser and more.\nYour current desktop stays installed. After installing, choose NeoOS 9 on the login screen to use it.\nInstalling takes a few minutes, because NeoOS is built for your computer as it installs. You'll need an internet connection and an administrator password.",
                );
                if ui.button_ex(Rect::new(W - x - 90, by, 90, 20), "Continue", true, true) || ui.key(Key::Enter) {
                    self.page = Page::Options;
                }
                if ui.button_ex(Rect::new(W - x - 190, by, 90, 20), "Quit", false, true) {
                    ui.cx.quit();
                }
            }
            Page::Options => {
                Self::header(ui, x, oy + 14, "Installation Options");
                let y = oy + 106;
                ui.group(Rect::new(x, y, cw, 70), "Install For");
                ui.radio_group(x + 14, y + 22, 22, &["All users of this computer (recommended)", "Just me (in my home folder)"], &mut self.who);
                let y = y + 82;
                ui.group(Rect::new(x, y, cw, 114), "Also");
                ui.checkbox(x + 14, y + 22, "Install the software NeoOS needs (recommended)", &mut self.deps);
                ui.checkbox(x + 14, y + 44, "Use the NeoOS login screen", &mut self.login_screen);
                ui.checkbox(x + 14, y + 66, "Use the NeoOS boot screen (installs Plymouth)", &mut self.boot_screen);
                ui.checkbox(x + 14, y + 88, "Download the Mac OS 9 Platinum sound track", &mut self.sounds);
                if ui.button_ex(Rect::new(W - x - 90, by, 90, 20), "Install", true, true) || ui.key(Key::Enter) {
                    let cx = &mut *ui.cx;
                    self.ask_password(cx);
                }
                if ui.button_ex(Rect::new(W - x - 190, by, 90, 20), "Go Back", false, true) {
                    self.page = Page::Welcome;
                }
            }
            Page::Installing | Page::Done => {
                let (status, progress, finished, restart, lines) = {
                    let r = self.run.lock().unwrap();
                    (r.status.clone(), r.progress, r.finished, r.restart_needed, r.lines.clone())
                };
                if let Some(ok) = finished {
                    if self.page == Page::Installing {
                        self.page = Page::Done;
                        if !ok {
                            self.details = true;
                        }
                    }
                }
                let title = match finished {
                    Some(true) => "Installation Complete",
                    Some(false) => "Installation Problem",
                    None => "Installing NeoOS 9",
                };
                Self::header(ui, x, oy + 14, title);
                let mut y = oy + 112;
                ui.label_bold(x, y, &status);
                y += 12;
                if finished.is_none() {
                    ui.progress(x, y, cw, progress);
                    ui.frame_in(500);
                    y += 26;
                } else if finished == Some(true) {
                    let msg = if restart {
                        "Restart your computer to see the NeoOS login screen, then choose NeoOS 9 under Session and log in."
                    } else {
                        "Log out, then choose NeoOS 9 on the login screen (under Session) and log in."
                    };
                    y = Self::para(ui, x, y + 8, cw, msg);
                } else {
                    y = Self::para(ui, x, y + 8, cw, "Something went wrong. The details below say what; you can try again once it's fixed.");
                }
                // Show Details.
                let ac = ui.accent();
                let dr = Rect::new(x, y, 140, 16);
                widgets::disclosure(ui.c, x, y + 2, self.details, &ac);
                ui.small(x + 18, y + 12, if self.details { "Hide Details" } else { "Show Details" });
                if ui.clicked(dr, 7) {
                    self.details = !self.details;
                }
                y += 22;
                if self.details {
                    let box_r = Rect::new(x, y, cw, by - y - 12);
                    widgets::edit_frame(ui.c, box_r);
                    let f = font::views();
                    let lh = 12;
                    let rows = ((box_r.h - 6) / lh).max(1);
                    let total = lines.len() as i32;
                    let max_scroll = (total - rows).max(0);
                    let d = ui.take_scroll(box_r);
                    if d != 0 {
                        self.scroll = (self.scroll - d * 3).clamp(0, max_scroll);
                    }
                    // 0 = following the end.
                    let first = (max_scroll - self.scroll).max(0);
                    ui.c.push_clip(box_r.inset(2));
                    for (i, l) in lines.iter().skip(first as usize).take(rows as usize).enumerate() {
                        f.draw(ui.c, box_r.x + 4, box_r.y + 12 + i as i32 * lh, l, BLACK);
                    }
                    ui.c.pop();
                }
                match finished {
                    None => {}
                    Some(true) => {
                        if ui.button_ex(Rect::new(W - x - 90, by, 90, 20), "Quit", !restart, true) {
                            ui.cx.quit();
                        }
                        if restart && ui.button_ex(Rect::new(W - x - 200, by, 100, 20), "Restart", true, true) {
                            let _ = Command::new("sh").arg("-c").arg("loginctl reboot || systemctl reboot").spawn();
                            ui.cx.quit();
                        }
                    }
                    Some(false) => {
                        if ui.button_ex(Rect::new(W - x - 90, by, 90, 20), "Quit", false, true) {
                            ui.cx.quit();
                        }
                        if ui.button_ex(Rect::new(W - x - 200, by, 100, 20), "Try Again", true, true) {
                            self.page = Page::Options;
                        }
                    }
                }
            }
        }
    }
}

impl App for Installer {
    fn ui(&mut self, ui: &mut Ui) {
        if Some(ui.win) == self.pw_win {
            self.password_ui(ui);
        } else {
            self.main_ui(ui);
        }
    }

    fn close(&mut self, cx: &mut Cx, win: WinId) {
        if Some(win) == self.pw_win {
            cx.close(win);
            self.pw_win = None;
        } else if self.page != Page::Installing {
            cx.quit();
        }
    }
}
