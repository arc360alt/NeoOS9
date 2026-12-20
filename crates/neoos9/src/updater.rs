//! Software Update: keeps NeoOS up to date with its GitHub repository.
//!
//! `neoos9 updater` (run by the session) checks the repository now and then;
//! when there is a new commit it builds it from source (in its own copy of
//! the repository, ~/.local/share/neoos9/source) and puts the programs in
//! ~/.local/share/neoos9/update. No administrator password is needed: at the
//! next login, `neoos9 session` notices the newer build there and runs it.
//!
//! `neoos9 update` does one check (and build) now, printing what it does.
//! Status for the Software Update control panel is kept in
//! ~/.local/share/neoos9/update-state.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const REPO: &str = "https://github.com/arc360alt/NeoOS9.git";
pub const BRANCH: &str = "main";
/// The commit this program was built from ("" if unknown).
pub const COMMIT: &str = env!("NEOOS9_COMMIT");
/// Recent commits this build came with (newest first), for What's New.
const LOG: &str = env!("NEOOS9_LOG");

/// (commit, message) of the changes in this build, newest first.
pub fn changes() -> Vec<(String, String)> {
    LOG.split('\u{1e}').filter_map(|r| r.trim().split_once('\u{1f}')).map(|(h, s)| (h.to_string(), s.to_string())).collect()
}

fn data() -> PathBuf {
    platinum::theme::data_dir()
}

pub fn update_dir() -> PathBuf {
    data().join("update")
}

fn source_dir() -> PathBuf {
    data().join("source")
}

fn state_path() -> PathBuf {
    data().join("update-state")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The update status: status (idle, checking, building, ready, error,
/// current), detail, checked (unix time), commit, message.
pub fn state() -> HashMap<String, String> {
    std::fs::read_to_string(state_path())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
        .collect()
}

fn set_state(pairs: &[(&str, &str)]) {
    let mut st = state();
    for (k, v) in pairs {
        st.insert(k.to_string(), v.replace('\n', " "));
    }
    let mut out = String::new();
    for (k, v) in &st {
        out.push_str(&format!("{k}={v}\n"));
    }
    let _ = std::fs::create_dir_all(data());
    let tmp = state_path().with_extension("tmp");
    if std::fs::write(&tmp, out).is_ok() {
        let _ = std::fs::rename(tmp, state_path());
    }
}

/// The commit of a build waiting in the update folder.
pub fn pending_commit() -> Option<String> {
    std::fs::read_to_string(update_dir().join("commit")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// The newest commit we have (built and waiting, or running).
pub fn have_commit() -> String {
    pending_commit().unwrap_or_else(|| COMMIT.to_string())
}

/// At login: run the newer build from the update folder instead of this
/// one, if there is one. Returns only if not.
pub fn exec_newer(args: &[String]) {
    use std::os::unix::process::CommandExt;
    let new = update_dir().join("neoos9");
    let Ok(me) = neoui::xdg::current_exe() else { return };
    if me == new || !new.is_file() {
        return;
    }
    let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let (Some(a), Some(b)) = (mtime(&new), mtime(&me)) else { return };
    if a <= b {
        // Installed since (./install.sh): that one wins.
        return;
    }
    let err = Command::new(&new).args(args).exec();
    eprintln!("neoos9: cannot run the update {}: {err}", new.display());
}

fn log(msg: &str) {
    eprintln!("neoos9 update: {msg}");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(data().join("update.log")) {
        let _ = writeln!(f, "[{}] {msg}", now());
    }
}

/// The newest commit on GitHub.
fn remote_head() -> Result<String, String> {
    let o = Command::new("git").args(["ls-remote", REPO, &format!("refs/heads/{BRANCH}")]).stdin(Stdio::null()).output().map_err(|e| format!("git is needed for updates ({e})"))?;
    if !o.status.success() {
        return Err(format!("Couldn't reach GitHub: {}", String::from_utf8_lossy(&o.stderr).trim()));
    }
    String::from_utf8_lossy(&o.stdout).split_whitespace().next().map(str::to_string).ok_or_else(|| "GitHub sent no commit".into())
}

fn run(cmd: &mut Command, what: &str) -> Result<(), String> {
    let logf = std::fs::OpenOptions::new().create(true).append(true).open(data().join("update.log")).ok();
    if let Some(f) = logf {
        if let Ok(f2) = f.try_clone() {
            cmd.stdout(f).stderr(f2);
        }
    }
    let st = cmd.stdin(Stdio::null()).status().map_err(|e| format!("{what}: {e}"))?;
    if st.success() {
        Ok(())
    } else {
        Err(format!("{what} failed (see ~/.local/share/neoos9/update.log)"))
    }
}

fn cargo() -> Option<PathBuf> {
    neoui::xdg::which("cargo").or_else(|| {
        let p = platinum::theme::home().join(".cargo/bin/cargo");
        p.is_file().then_some(p)
    })
}

/// Fetch, build and stage `commit`. Ok(commit message).
fn build(commit: &str) -> Result<String, String> {
    let src = source_dir();
    if src.join(".git").is_dir() {
        set_state(&[("status", "building"), ("detail", "Downloading the new version…")]);
        // Some history, for What's New.
        run(Command::new("git").arg("-C").arg(&src).args(["fetch", "--depth", "40", "origin", BRANCH]), "Downloading")?;
        run(Command::new("git").arg("-C").arg(&src).args(["reset", "--hard", "FETCH_HEAD"]), "Unpacking")?;
    } else {
        set_state(&[("status", "building"), ("detail", "Downloading NeoOS…")]);
        let _ = std::fs::remove_dir_all(&src);
        run(Command::new("git").args(["clone", "--depth", "40", "-b", BRANCH, REPO]).arg(&src), "Downloading")?;
    }
    let msg = Command::new("git").arg("-C").arg(&src).args(["log", "-1", "--format=%s"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let cargo = cargo().ok_or("Rust (cargo) is needed to build updates: https://rustup.rs")?;
    let target = data().join("build");
    set_state(&[("status", "building"), ("detail", "Building the new version (this takes a few minutes)…")]);
    run(Command::new(&cargo).current_dir(&src).env("CARGO_TARGET_DIR", &target).args(["build", "--release", "-p", "neoos9"]), "Building")?;
    // The web view needs WebKitGTK's development files; keep the old one if
    // it can't be built.
    let web = run(Command::new(&cargo).current_dir(&src).env("CARGO_TARGET_DIR", &target).args(["build", "--release", "-p", "neoweb"]), "Building the web view").is_ok();
    // Stage: copy then rename, so a half-written program is never run.
    let dir = update_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut names = vec!["neoos9"];
    if web {
        names.push("neoos9-webview");
    } else if !dir.join("neoos9-webview").exists() {
        // Keep Voyager working: the installed web view sits next to the
        // installed neoos9.
        if let Some(w) = neoui::xdg::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("neoos9-webview"))).filter(|p| p.is_file()) {
            let _ = std::fs::copy(&w, dir.join("neoos9-webview"));
        }
    }
    // The web view first: the session picks the update by neoos9's date.
    names.reverse();
    for n in names {
        let tmp = dir.join(format!(".{n}.new"));
        std::fs::copy(target.join("release").join(n), &tmp).map_err(|e| format!("Installing {n}: {e}"))?;
        std::fs::rename(&tmp, dir.join(n)).map_err(|e| format!("Installing {n}: {e}"))?;
    }
    let _ = std::fs::write(dir.join("commit"), commit);
    update_login_theme();
    update_boot_screen(&update_dir().join("neoos9"), true);
    Ok(msg)
}

/// Where install.sh puts the NeoOS login screen (an SDDM theme).
pub const THEME_DIR: &str = "/usr/share/sddm/themes/neoos9";

fn new_theme() -> PathBuf {
    data().join("login-theme")
}

/// True when any file of the freshly written theme differs from the
/// installed one.
fn theme_differs(new: &Path, installed: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(new) else { return false };
    rd.flatten().any(|e| {
        let p = e.path();
        if p.is_dir() {
            return theme_differs(&p, &installed.join(e.file_name()));
        }
        std::fs::read(&p).ok() != std::fs::read(installed.join(e.file_name())).ok()
    })
}

/// The login screen lives in /usr/share, so updates can't just replace it:
/// the new version writes it to our data folder, then it's copied over
/// as root — quietly when sudo needs no password, otherwise the new
/// version asks for the password (`neoos9 login-theme-update`).
fn update_login_theme() {
    // Only when the NeoOS login screen was installed.
    if !Path::new(THEME_DIR).join("Main.qml").exists() {
        return;
    }
    let new = new_theme();
    let _ = std::fs::remove_dir_all(&new);
    let exe = update_dir().join("neoos9");
    let written = Command::new(&exe).arg("login-theme").arg(&new).stdin(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
    if !written || !theme_differs(&new, Path::new(THEME_DIR)) {
        return;
    }
    if copy_login_theme(None).is_err() {
        let _ = neoui::xdg::spawn(&[exe.to_string_lossy().to_string(), "login-theme-update".into()], None);
    }
}

/// Copy the new login screen into place with sudo (`password` None: only
/// if sudo needs none).
pub fn copy_login_theme(password: Option<&str>) -> Result<(), String> {
    let (src, dst) = (new_theme().to_string_lossy().to_string(), THEME_DIR.to_string());
    // Plus a folder of the user's own in it, so the login screen can show
    // their desktop pattern and picture as they change them.
    let user = unsafe {
        let pw = libc::getpwuid(libc::getuid());
        (!pw.is_null()).then(|| std::ffi::CStr::from_ptr((*pw).pw_name).to_string_lossy().to_string())
    };
    let r = match user.filter(|u| u != "root") {
        Some(u) => sudo(password, &["sh", "-c", "cp -rT \"$1\" \"$2\" && mkdir -p \"$2/desktop\" && chown \"$3\" \"$2/desktop\"", "sh", &src, &dst, &u], None),
        None => sudo(password, &["cp", "-rT", &src, &dst], None),
    };
    if r.is_ok() {
        crate::login::sync_desktop_now();
    }
    r
}

/// The Intel X driver's tear-free setting (read when X starts).
pub const INTEL_CONF: &str = "/etc/X11/xorg.conf.d/20-intel.conf";

pub fn write_intel_conf(password: Option<&str>) -> Result<(), String> {
    let conf = "Section \"Device\"\n    Identifier \"Intel Graphics\"\n    Driver \"intel\"\n    Option \"TearFree\" \"true\"\nEndSection\n";
    sudo(password, &["sh", "-c", &format!("mkdir -p /etc/X11/xorg.conf.d && cat > {INTEL_CONF}")], Some(conf))
}

/// Run a command as root with sudo (`password` None: only if sudo needs
/// none); `input` goes to its standard input.
pub(crate) fn sudo(password: Option<&str>, args: &[&str], input: Option<&str>) -> Result<(), String> {
    let mut c = Command::new("sudo");
    match password {
        None => c.arg("-n"),
        Some(_) => c.args(["-k", "-S", "-p", ""]),
    };
    c.args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut ch = c.spawn().map_err(|e| e.to_string())?;
    if let Some(mut i) = ch.stdin.take() {
        if let Some(p) = password {
            let _ = writeln!(i, "{p}");
        }
        if let Some(t) = input {
            let _ = i.write_all(t.as_bytes());
        }
    }
    let o = ch.wait_with_output().map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(())
    } else {
        let e = String::from_utf8_lossy(&o.stderr);
        Err(if e.contains("incorrect password") || e.contains("Sorry") || e.trim().is_empty() { "Sorry, that password isn't right.".into() } else { e.lines().last().unwrap_or("").to_string() })
    }
}

/// The NeoOS boot screen's setup script (session/boot-screen.sh), run as root.
const BOOT_SCRIPT: &str = include_str!("../../../session/boot-screen.sh");
/// Where the boot screen's Plymouth theme is installed.
pub const BOOT_THEME_DIR: &str = "/usr/share/plymouth/themes/neoos9";

fn boot_offered() -> PathBuf {
    platinum::theme::config_dir().join("boot-screen-offered")
}

/// Offer the boot screen once (it needs the password, to install Plymouth
/// and rebuild the initramfs), or — after an update (`refresh`) — bring it
/// up to date if `exe` draws it differently. Also checked when the desktop
/// starts, since the update that brought this was made by an older version.
fn update_boot_screen(exe: &Path, refresh: bool) {
    let installed = Path::new(BOOT_THEME_DIR).join("neoos9.plymouth").exists();
    // Set up by an older version, without its own initramfs hook (so the
    // theme may never have reached the initramfs): set it up again.
    let incomplete = installed && neoui::xdg::which("mkinitcpio").is_some() && !Path::new("/etc/initcpio/install/neoos9-plymouth").exists();
    let asked = platinum::theme::config_dir().join("boot-screen-hook-offered");
    if incomplete && !asked.exists() {
        let _ = std::fs::write(&asked, "");
        let _ = neoui::xdg::spawn(&[exe.to_string_lossy().to_string(), "boot-screen-setup".into()], None);
        return;
    }
    if installed && !refresh {
        return;
    }
    let mode = if installed {
        let new = data().join("boot-theme");
        let _ = std::fs::remove_dir_all(&new);
        let written = Command::new(exe).arg("plymouth-theme").arg(&new).stdin(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
        if !written || !theme_differs(&new, Path::new(BOOT_THEME_DIR)) {
            return;
        }
        "boot-screen-update"
    } else {
        if boot_offered().exists() {
            return;
        }
        let _ = std::fs::create_dir_all(platinum::theme::config_dir());
        let _ = std::fs::write(boot_offered(), "");
        "boot-screen-setup"
    };
    let _ = neoui::xdg::spawn(&[exe.to_string_lossy().to_string(), mode.into()], None);
}

/// Run the boot screen script as root with `password`.
fn setup_boot_screen(password: &str) -> Result<(), String> {
    let exe = neoui::xdg::current_exe().map_err(|e| e.to_string())?;
    let script = std::env::temp_dir().join(format!("neoos9-boot-screen-{}.sh", std::process::id()));
    std::fs::write(&script, BOOT_SCRIPT).map_err(|e| e.to_string())?;
    let cfg = platinum::theme::config_dir().parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    let r = sudo(Some(password), &["sh", &script.to_string_lossy(), &exe.to_string_lossy(), &cfg], None);
    let _ = std::fs::remove_file(&script);
    r
}

#[derive(Clone, Copy, PartialEq)]
pub enum RootDialog {
    LoginTheme,
    IntelTearFree,
    BootSetup,
    BootUpdate,
}

/// A small password dialog for the jobs that need root: updating the login
/// screen (`neoos9 login-theme-update`), Intel tear-free drawing, and setting
/// up or refreshing the boot screen (`boot-screen-setup` / `-update`).
pub fn run_theme_dialog(mode: RootDialog) {
    use neoui::{App, Cx, Key, Menu, TextBuf, Ui, WinId, WinKind, WindowSpec};
    use platinum::{font, icons, BLACK};
    use std::sync::{Arc, Mutex};
    struct Dlg {
        mode: RootDialog,
        pass: TextBuf,
        msg: String,
        focused: bool,
        /// A long job running: None while running, then its result.
        job: Option<Arc<Mutex<Option<Result<(), String>>>>>,
        phase: i32,
    }
    impl App for Dlg {
        fn ui(&mut self, ui: &mut Ui) {
            let w = ui.w;
            ui.image(&icons::logo(32), 16, 14);
            let (title, l1, l2, go) = match self.mode {
                RootDialog::IntelTearFree => ("Turn on tear-free drawing?", "Enter your password to set the Intel driver to draw", "without tearing. It takes effect after a restart.", "Update"),
                RootDialog::LoginTheme => ("Update the login screen?", "Enter your password to bring the login screen up to", "date with this version of NeoOS and your settings.", "Update"),
                RootDialog::BootSetup => ("Use the NeoOS boot screen?", "NeoOS can show its welcome box as the computer starts.", "This installs Plymouth and adds \"splash\" to the boot options.", "Set Up"),
                RootDialog::BootUpdate => ("Update the boot screen?", "Enter your password to bring the boot screen up to", "date with this version of NeoOS and your settings.", "Update"),
            };
            font::system().draw(ui.c, 62, 26, title, BLACK);
            ui.small(62, 44, l1);
            ui.small(62, 57, l2);
            if let Some(job) = &self.job {
                let done = job.lock().unwrap().take();
                match done {
                    None => {
                        ui.small(62, 92, "Setting up the boot screen (this can take a minute)...");
                        let ac = ui.cx.settings.accent();
                        platinum::widgets::progress_indeterminate(ui.c, 62, 104, w - 78, self.phase, &ac);
                        self.phase += 1;
                        ui.cx.redraw_in(ui.win, 60);
                        return;
                    }
                    Some(Ok(())) => {
                        ui.cx.quit();
                        return;
                    }
                    Some(Err(e)) => {
                        self.job = None;
                        self.msg = e;
                        self.pass.set("");
                    }
                }
            }
            ui.label(62, 92, "Password:");
            let r = platinum::Rect::new(136, 76, w - 152, 22);
            if !self.focused {
                ui.focus_field(r);
                self.focused = true;
            }
            let enter = ui.password_field(r, &mut self.pass).enter;
            ui.small(62, 116, &self.msg);
            if ui.button(platinum::Rect::new(w - 196, ui.h - 30, 84, 20), "Not Now") || ui.key(Key::Escape) {
                ui.cx.quit();
                return;
            }
            if ui.button_ex(platinum::Rect::new(w - 102, ui.h - 30, 86, 20), go, true, true) || enter {
                // Written now, so it has the latest settings (interface size).
                let r = match self.mode {
                    RootDialog::IntelTearFree => write_intel_conf(Some(&self.pass.text)),
                    RootDialog::LoginTheme => {
                        let new = new_theme();
                        let _ = std::fs::remove_dir_all(&new);
                        let _ = crate::login::write_theme(&new);
                        copy_login_theme(Some(&self.pass.text))
                    }
                    RootDialog::BootSetup | RootDialog::BootUpdate => {
                        // Installing packages and rebuilding the initramfs
                        // takes a while: in the background.
                        let job = Arc::new(Mutex::new(None));
                        let (j, pass) = (job.clone(), self.pass.text.clone());
                        std::thread::spawn(move || {
                            let r = setup_boot_screen(&pass);
                            *j.lock().unwrap() = Some(r);
                        });
                        self.job = Some(job);
                        self.msg.clear();
                        ui.cx.redraw_in(ui.win, 60);
                        return;
                    }
                };
                match r {
                    Ok(()) => ui.cx.quit(),
                    Err(e) => {
                        self.msg = e;
                        self.pass.set("");
                    }
                }
            }
        }
        fn menus(&mut self, _win: WinId) -> Vec<Menu> {
            vec![crate::apps::file_menu_close_quit(), neoui::std_menus::edit(false, false, true)]
        }
        fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
            crate::apps::common_menu(cx, win, id, "Software Update", "Keeps NeoOS up to date.");
        }
    }
    neoui::run("Software Update", "NeoOS9-Update", Some(icons::logo(32)), move |cx| {
        let (sw, sh) = cx.x.screen_size();
        let (sw, sh) = (sw / cx.scale, sh / cx.scale);
        cx.open_window(WindowSpec::new("Software Update", 420, 170).kind(WinKind::Dialog).fixed().at((sw - 420) / 2, (sh - 170) / 3));
        Dlg { mode, pass: TextBuf::new(""), msg: String::new(), focused: false, job: None, phase: 0 }
    });
}

/// Only one updater at a time.
struct Lock(PathBuf);

impl Lock {
    fn take() -> Option<Lock> {
        let p = data().join("update.lock");
        let _ = std::fs::create_dir_all(data());
        for _ in 0..2 {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&p) {
                Ok(mut f) => {
                    let _ = write!(f, "{}", std::process::id());
                    return Some(Lock(p));
                }
                Err(_) => {
                    // A lock left by a program that's gone?
                    let pid: i32 = std::fs::read_to_string(&p).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
                    if pid > 0 && unsafe { libc::kill(pid, 0) } == 0 {
                        return None;
                    }
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
        None
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub enum Outcome {
    Current,
    Updated(String, String),
    Busy,
}

/// Check GitHub and build what's new.
pub fn check_and_update(force: bool) -> Result<Outcome, String> {
    let Some(_lock) = Lock::take() else { return Ok(Outcome::Busy) };
    set_state(&[("status", "checking"), ("detail", "Checking for updates…")]);
    let r = (|| -> Result<Outcome, String> {
        let remote = remote_head()?;
        let t = now().to_string();
        set_state(&[("checked", &t), ("latest", &remote)]);
        if !force && (remote == COMMIT || Some(&remote) == pending_commit().as_ref()) {
            return Ok(Outcome::Current);
        }
        log(&format!("new version {remote} (have {})", have_commit()));
        let msg = build(&remote)?;
        log(&format!("built {remote}: {msg}"));
        Ok(Outcome::Updated(remote, msg))
    })();
    match &r {
        Ok(Outcome::Current) => {
            let ready = pending_commit().is_some_and(|p| p != COMMIT);
            set_state(&[("status", if ready { "ready" } else { "current" }), ("detail", "")]);
        }
        Ok(Outcome::Updated(c, m)) => set_state(&[("status", "ready"), ("detail", ""), ("commit", c), ("message", m)]),
        Ok(Outcome::Busy) => {}
        Err(e) => {
            log(e);
            set_state(&[("status", "error"), ("detail", e)]);
        }
    }
    r
}

/// Tell the user a new version is ready; "Log Out" ends the session.
fn notify_ready(msg: &str) -> Option<std::thread::JoinHandle<()>> {
    let conn = zbus::blocking::Connection::session().ok()?;
    let body = if msg.is_empty() { "A new version of NeoOS is ready. Log out and back in to start using it.".to_string() } else { format!("“{msg}” is ready. Log out and back in to start using it.") };
    let mut hints = HashMap::new();
    hints.insert("desktop-entry", zbus::zvariant::Value::from("neoos9"));
    let r = conn.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &("Software Update", 0u32, "neo-logo", "NeoOS Was Updated", body.as_str(), vec!["logout", "Log Out Now", "later", "Later"], hints, 0i32),
    );
    let id = r.ok().and_then(|m| m.body().deserialize::<u32>().ok())?;
    let rule = zbus::MatchRule::try_from("type='signal',interface='org.freedesktop.Notifications'").ok()?;
    let it = zbus::blocking::MessageIterator::for_match_rule(rule, &conn, Some(8)).ok()?;
    Some(std::thread::spawn(move || {
        for m in it.flatten() {
            let member = m.header().member().map(|m| m.to_string()).unwrap_or_default();
            if member == "ActionInvoked" {
                if let Ok((i, key)) = m.body().deserialize::<(u32, String)>() {
                    if i == id {
                        if key == "logout" {
                            log_out_now();
                        }
                        break;
                    }
                }
            } else if member == "NotificationClosed" {
                if let Ok((i, _)) = m.body().deserialize::<(u32, u32)>() {
                    if i == id {
                        break;
                    }
                }
            }
        }
    }))
}

/// "Log Out Now". NeoOS's own notification server logs out by itself when
/// the button is clicked, so then there's nothing to do here: logging out a
/// second time (worse, ending the login session through logind while the
/// session is already closing) can leave the display manager stuck on a
/// frozen screen. Only under another desktop's notification server do we
/// ask the window manager ourselves, and only if no NeoOS window manager is
/// running at all is logind asked to end the session.
fn log_out_now() {
    let parts = crate::session::running_parts();
    if parts.iter().any(|p| p.1 == "notifyd") {
        return;
    }
    if parts.iter().any(|p| p.1 == "wm") {
        if let Ok(x) = neoui::X::connect() {
            crate::catalog::log_out(&x);
        }
        return;
    }
    let id = std::env::var("XDG_SESSION_ID").unwrap_or_else(|_| "self".into());
    let _ = Command::new("loginctl").args(["terminate-session", &id]).stdin(Stdio::null()).status();
}

/// `neoos9 update`: check and build now.
pub fn update_now(args: Vec<String>) {
    match check_and_update(args.iter().any(|a| a == "--force")) {
        Ok(Outcome::Current) => println!("NeoOS is up to date ({}).", short(&have_commit())),
        Ok(Outcome::Updated(c, m)) => {
            println!("Built {} ({m}). Log out and back in to use it.", short(&c));
            // Wait for the answer (Log Out Now / Later).
            if let Some(h) = notify_ready(&m) {
                let _ = h.join();
            }
        }
        Ok(Outcome::Busy) => println!("An update is already in progress."),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}

/// `neoos9 updater`: the session's background checker.
pub fn run_daemon() {
    // Let the desktop settle first.
    std::thread::sleep(Duration::from_secs(20));
    if let Ok(exe) = neoui::xdg::current_exe() {
        update_boot_screen(&exe, false);
        // Updated since last time: say what's new (once per version).
        let seen = state().get("seen").cloned().unwrap_or_default();
        if !COMMIT.is_empty() && seen != COMMIT {
            set_state(&[("seen-before", &seen), ("seen", COMMIT)]);
            if !seen.is_empty() && platinum::Settings::load().bool_or("whats-new", true) {
                let _ = neoui::xdg::spawn(&[exe.to_string_lossy().to_string(), "whatsnew".into()], None);
            }
        }
    }
    std::thread::sleep(Duration::from_secs(70));
    loop {
        let s = platinum::Settings::load();
        if s.bool_or("auto-update", true) && (!s.bool_or("update-at-night", false) || night_now()) {
            if let Ok(Outcome::Updated(_, m)) = check_and_update(false) {
                notify_ready(&m);
            }
        }
        // Daily backups, when their disk is there.
        if crate::backup::daily_due() {
            crate::catalog::launch("backup");
        }
        let mins = s.int_or("update-check-min", 30).clamp(5, 24 * 60) as u64;
        std::thread::sleep(Duration::from_secs(mins * 60));
    }
}

/// Between 1 and 5 in the morning, when night-time updates run.
pub fn night_now() -> bool {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::localtime_r(&t, &mut tm);
    }
    (1..5).contains(&tm.tm_hour)
}

/// The commit the user had before this one (for What's New).
pub fn previous_commit() -> String {
    state().get("seen-before").cloned().unwrap_or_default()
}

pub fn short(c: &str) -> String {
    if c.is_empty() {
        "unknown".into()
    } else {
        c.chars().take(7).collect()
    }
}
