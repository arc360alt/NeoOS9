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
        run(Command::new("git").arg("-C").arg(&src).args(["fetch", "--depth", "1", "origin", BRANCH]), "Downloading")?;
        run(Command::new("git").arg("-C").arg(&src).args(["reset", "--hard", "FETCH_HEAD"]), "Unpacking")?;
    } else {
        set_state(&[("status", "building"), ("detail", "Downloading NeoOS…")]);
        let _ = std::fs::remove_dir_all(&src);
        run(Command::new("git").args(["clone", "--depth", "1", "-b", BRANCH, REPO]).arg(&src), "Downloading")?;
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
    Ok(msg)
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
                            if let Ok(x) = neoui::X::connect() {
                                crate::catalog::log_out(&x);
                            }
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
    std::thread::sleep(Duration::from_secs(90));
    loop {
        let s = platinum::Settings::load();
        if s.bool_or("auto-update", true) {
            if let Ok(Outcome::Updated(_, m)) = check_and_update(false) {
                notify_ready(&m);
            }
        }
        let mins = s.int_or("update-check-min", 30).clamp(5, 24 * 60) as u64;
        std::thread::sleep(Duration::from_secs(mins * 60));
    }
}

pub fn short(c: &str) -> String {
    if c.is_empty() {
        "unknown".into()
    } else {
        c.chars().take(7).collect()
    }
}
