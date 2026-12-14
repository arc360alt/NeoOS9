//! Open as Administrator: asks for your password, checks it with sudo, and
//! opens the folder in a Seeker running as root.
//!
//! The root Seeker (`seeker --admin`) is a separate process with its own
//! settings folder (a copy of yours, so it looks the same): nothing it does
//! can leave root-owned files in your home.

use neoui::{App, Cx, Key, TextBuf, Ui, WinId, WinKind, WindowSpec};
use platinum::{font, Rect, BLACK};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

const W: i32 = 400;
const H: i32 = 216;

#[derive(Clone, PartialEq)]
enum Check {
    Idle,
    Busy,
    Wrong,
    Failed(String),
    Ok,
}

pub struct Admin {
    win: WinId,
    dir: PathBuf,
    /// Restart / shut down / sleep as administrator instead of Seeker.
    power: Option<String>,
    pass: TextBuf,
    check: Arc<Mutex<Check>>,
    focused: bool,
}

fn exe() -> String {
    neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "neoos9".into())
}

/// The X authority file the root process needs to reach this display.
fn xauthority() -> Option<String> {
    if let Ok(a) = std::env::var("XAUTHORITY") {
        if !a.is_empty() {
            return Some(a);
        }
    }
    let p = platinum::theme::home().join(".Xauthority");
    p.is_file().then(|| p.to_string_lossy().to_string())
}

/// The root Seeker's command line (run through `sudo`).
fn admin_command(dir: &str) -> Vec<String> {
    // Through sh so the root Seeker's stdin isn't sudo's (which may still
    // hold the password line).
    let mut v: Vec<String> = ["sh", "-c", "exec \"$@\" </dev/null", "sh", "env"].iter().map(|s| s.to_string()).collect();
    for k in ["DISPLAY", "LANG", "LC_ALL", "XDG_CURRENT_DESKTOP", "XDG_SESSION_TYPE", "NEOOS9_SCALE"] {
        if let Ok(val) = std::env::var(k) {
            v.push(format!("{k}={val}"));
        }
    }
    if let Some(a) = xauthority() {
        v.push(format!("XAUTHORITY={a}"));
    }
    v.push("HOME=/root".into());
    v.push("XDG_CONFIG_HOME=/root/.config".into());
    v.push(format!("NEOOS9_USER_CONFIG={}", platinum::theme::config_dir().display()));
    v.push(format!("PATH={}", std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".into())));
    v.extend([exe(), "seeker".into(), "--admin".into(), dir.to_string()]);
    v
}

/// Run `sudo` with the password on stdin; Ok(status).
fn sudo(pass: &str, args: &[String], wait: bool) -> Result<bool, String> {
    let mut c = Command::new("sudo");
    c.args(["-S", "-p", ""]).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("sudo could not be started: {e}"))?;
    if let Some(mut i) = child.stdin.take() {
        let _ = writeln!(i, "{pass}");
    }
    if !wait {
        // The root Seeker keeps running after this window closes.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        return Ok(true);
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(true);
    }
    let err = String::from_utf8_lossy(&out.stderr).to_lowercase();
    if err.contains("not in the sudoers") || err.contains("not allowed") {
        return Err("Your account isn't allowed to act as administrator (it isn't in the sudoers file).".into());
    }
    Ok(false)
}

pub fn run(args: Vec<String>) {
    let dir = args.iter().find(|a| !a.starts_with("--")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
    let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
    // Already root (or sudo needs no password): straight in.
    if unsafe { libc::geteuid() } == 0 {
        let _ = Command::new(exe()).args(["seeker", "--admin", &dir.to_string_lossy()]).spawn();
        return;
    }
    if neoui::xdg::which("sudo").is_none() {
        eprintln!("neoos9: Open as Administrator needs sudo");
    }
    neoui::run("Seeker", "NeoOS9-Admin", platinum::icons::icon("cp-keychain", 32), move |cx| {
        let (sw, sh) = cx.x.screen_size();
        let (sw, sh) = (sw / cx.scale, sh / cx.scale);
        let win = cx.open_window(WindowSpec::new("Administrator Password", W, H).kind(WinKind::Dialog).fixed().at((sw - W) / 2, (sh - H) / 3));
        let check = Arc::new(Mutex::new(if neoui::xdg::which("sudo").is_none() { Check::Failed("This needs the sudo command, which isn't installed.".into()) } else { Check::Idle }));
        Admin { win, dir, power: None, pass: TextBuf::new(""), check, focused: false }
    });
}

/// Ask for a password to restart, shut down or sleep (when the system
/// wouldn't do it without one).
pub fn run_power(action: &str) {
    let action = action.to_string();
    neoui::run("Seeker", "NeoOS9-Admin", platinum::icons::icon("cp-keychain", 32), move |cx| {
        let (sw, sh) = cx.x.screen_size();
        let (sw, sh) = (sw / cx.scale, sh / cx.scale);
        let win = cx.open_window(WindowSpec::new("Administrator Password", W, H).kind(WinKind::Dialog).fixed().at((sw - W) / 2, (sh - H) / 3));
        let check = Arc::new(Mutex::new(if neoui::xdg::which("sudo").is_none() { Check::Failed("This computer only lets an administrator do that, and the sudo command isn't installed.".into()) } else { Check::Idle }));
        Admin { win, dir: PathBuf::from("/"), power: Some(action), pass: TextBuf::new(""), check, focused: false }
    });
}

impl Admin {
    fn submit(&mut self, cx: &mut Cx) {
        if *self.check.lock().unwrap() == Check::Busy {
            return;
        }
        *self.check.lock().unwrap() = Check::Busy;
        let pass = std::mem::take(&mut self.pass.text);
        self.pass = TextBuf::new("");
        let check = self.check.clone();
        let dir = self.dir.to_string_lossy().to_string();
        let power = self.power.clone();
        let waker = cx.waker(self.win);
        std::thread::spawn(move || {
            // Check the password first (sudo -v), then start the root Seeker
            // (or do the power action).
            let cmd: Vec<String> = match &power {
                Some(a) => {
                    let (_, admin) = crate::catalog::power_cmds(a);
                    let c = admin.into_iter().find(|c| neoui::xdg::which(c[0]).is_some()).unwrap_or_else(|| vec!["reboot"]);
                    c.into_iter().map(String::from).collect()
                }
                None => admin_command(&dir),
            };
            let r = match sudo(&pass, &["-k".into(), "-v".into()], true) {
                Ok(true) => match sudo(&pass, &cmd, power.is_some()) {
                    Ok(_) => Check::Ok,
                    Err(e) => Check::Failed(e),
                },
                Ok(false) => Check::Wrong,
                Err(e) => Check::Failed(e),
            };
            *check.lock().unwrap() = r;
            waker.wake();
        });
    }
}

impl App for Admin {
    fn ui(&mut self, ui: &mut Ui) {
        let state = self.check.lock().unwrap().clone();
        if state == Check::Ok {
            ui.cx.quit();
            return;
        }
        let f = font::system();
        if let Some(icon) = platinum::icons::icon("cp-keychain", 32) {
            ui.image(&icon, 20, 18);
        }
        let name = self.dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "/".into());
        let (msg, detail) = match self.power.as_deref() {
            Some("reboot") => ("To restart, enter an administrator password.".to_string(), "This computer only lets an administrator restart it. Any unsaved work in open applications may be lost."),
            Some("poweroff") => ("To shut down, enter an administrator password.".to_string(), "This computer only lets an administrator shut it down. Any unsaved work in open applications may be lost."),
            Some(_) => ("To put the computer to sleep, enter an administrator password.".to_string(), "This computer only lets an administrator put it to sleep."),
            None => (format!("Seeker needs an administrator password to open “{name}”."), "You'll be able to read and change everything in it. Be careful: changing system files can stop your computer from working."),
        };
        let mut y = 30;
        for l in f.wrap(&msg, W - 86).iter().take(2) {
            f.draw(ui.c, 66, y, l, BLACK);
            y += 16;
        }
        let small = font::views();
        let mut y2 = y + 2;
        for l in small.wrap(detail, W - 86).iter().take(3) {
            small.draw(ui.c, 66, y2, l, BLACK);
            y2 += 12;
        }
        let user = std::env::var("USER").unwrap_or_default();
        let fy = 116;
        ui.label(66, fy - 4, "Name:");
        ui.label(140, fy - 4, &user);
        ui.label(66, fy + 22, "Password:");
        let field = Rect::new(140, fy + 8, W - 160, 22);
        if !self.focused {
            ui.focus_field(field);
            self.focused = true;
        }
        let busy = state == Check::Busy;
        let r = ui.password_field(field, &mut self.pass);
        match &state {
            Check::Wrong => ui.small(140, fy + 44, "Sorry, that password is incorrect. Try again."),
            Check::Failed(e) => {
                let mut yy = fy + 44;
                for l in small.wrap(e, W - 160).iter().take(2) {
                    ui.small(140, yy, l);
                    yy += 12;
                }
            }
            Check::Busy => ui.small(140, fy + 44, "Checking…"),
            _ => {}
        }
        let can = !busy && !self.pass.text.is_empty() && !matches!(state, Check::Failed(_));
        if ui.button_ex(Rect::new(W - 186, H - 34, 76, 20), "Cancel", false, !busy) || ui.key(Key::Escape) {
            ui.cx.quit();
            return;
        }
        if ui.button_ex(Rect::new(W - 98, H - 34, 76, 20), "OK", true, can) || (r.enter && can) {
            let cx = &mut *ui.cx;
            self.submit(cx);
        }
    }

    fn close(&mut self, cx: &mut Cx, _win: WinId) {
        cx.quit();
    }
}
