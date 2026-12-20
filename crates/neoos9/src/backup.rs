//! Backup: the control panel (in Control Panels) and the progress window
//! (`neoos9 backup`). Your home folder goes to a folder of your choice —
//! usually on another disk — either as a plain copy (rsync: browse it in
//! Seeker) or as dated snapshots (restic: every day kept, little space).

use neoui::{App, Cx, Menu, Ui, WinId, WindowSpec};
use platinum::{font, gray, icons, Rect, Settings, BLACK};
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

pub const TOOLS: &[(&str, &str)] = &[("rsync", "A copy of your files (rsync)"), ("restic", "Dated snapshots (restic)")];

/// Folders never worth backing up (relative to home).
const SKIP: &[&str] = &[".cache", ".local/share/Trash", ".local/share/neoos9/build", ".local/share/neoos9/source", ".local/share/neoos9/update", ".cargo/registry", ".rustup", ".var/app/*/cache", "Downloads/*.part"];

fn home() -> PathBuf {
    platinum::theme::home()
}

fn hostname() -> String {
    std::fs::read_to_string("/etc/hostname").map(|s| s.trim().to_string()).ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "computer".into())
}

pub fn dest(s: &Settings) -> Option<PathBuf> {
    s.get("backup-dest").filter(|d| !d.is_empty()).map(PathBuf::from)
}

pub fn tool(s: &Settings) -> &str {
    if s.str_or("backup-tool", "rsync") == "restic" { "restic" } else { "rsync" }
}

/// Where in the destination this computer's backup goes.
fn target(s: &Settings) -> Option<PathBuf> {
    let d = dest(s)?;
    Some(if tool(s) == "restic" { d.join("NeoOS Backup").join(format!("{}.restic", hostname())) } else { d.join("NeoOS Backup").join(hostname()) })
}

/// The restic repository's password (made up the first time, kept 0600 in
/// the NeoOS settings folder: keep a copy somewhere safe).
pub fn key_path() -> PathBuf {
    platinum::theme::config_dir().join("backup.key")
}

fn ensure_key() -> std::io::Result<PathBuf> {
    let p = key_path();
    if !p.exists() {
        let mut b = [0u8; 24];
        std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
        let k: String = b.iter().map(|x| format!("{x:02x}")).collect();
        std::fs::create_dir_all(platinum::theme::config_dir())?;
        std::fs::write(&p, k)?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(p)
}

// ---- last result ----------------------------------------------------------------

fn state_path() -> PathBuf {
    platinum::theme::data_dir().join("backup-state")
}

/// (unix time of the last good backup, last message).
pub fn last() -> (i64, String) {
    let s = std::fs::read_to_string(state_path()).unwrap_or_default();
    let mut l = s.lines();
    (l.next().and_then(|t| t.parse().ok()).unwrap_or(0), l.next().unwrap_or("").to_string())
}

fn set_last(ok: bool, msg: &str) {
    let (t, _) = last();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let _ = std::fs::create_dir_all(platinum::theme::data_dir());
    let _ = std::fs::write(state_path(), format!("{}\n{}\n", if ok { now } else { t }, msg.replace('\n', " ")));
}

/// Daily backups (from the session's background helper): due when it's
/// been a day and the destination is there (its disk plugged in).
pub fn daily_due() -> bool {
    let s = Settings::load();
    if !s.bool_or("backup-daily", false) {
        return false;
    }
    let Some(d) = dest(&s) else { return false };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    d.is_dir() && now - last().0 > 24 * 3600 && !running()
}

fn pid_path() -> PathBuf {
    std::env::var("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir()).join("neoos9-backup.pid")
}

pub fn running() -> bool {
    std::fs::read_to_string(pid_path()).ok().and_then(|p| p.trim().parse::<i32>().ok()).map(|p| unsafe { libc::kill(p, 0) } == 0).unwrap_or(false)
}

// ---- the control panel --------------------------------------------------------------

/// Draw the Backup panel.
pub fn panel(ui: &mut Ui) {
    let w = ui.w;
    let s = ui.cx.settings.clone();
    ui.frame_in(2000);
    ui.group(Rect::new(12, 12, w - 24, 84), "Back Up To");
    let d = dest(&s);
    let f = font::views();
    match &d {
        Some(p) => {
            ui.label(26, 40, &font::system().truncate_middle(&p.display().to_string(), w - 150));
            ui.small(26, 58, if p.is_dir() { "Your home folder is copied into “NeoOS Backup” there." } else { "That folder isn't there now (is its disk plugged in?)." });
        }
        None => {
            ui.label(26, 40, "No backup disk chosen.");
            ui.small(26, 58, "Choose a folder on another disk (or a network server).");
        }
    }
    if ui.button(Rect::new(w - 110, 28, 84, 20), "Choose…") {
        let win = ui.win;
        ui.cx.ask_folder(Some(win), "backup-dest", d.clone().filter(|p| p.is_dir()));
    }
    ui.group(Rect::new(12, 106, w - 24, 80), "How");
    let labels: Vec<&str> = TOOLS.iter().map(|t| t.1).collect();
    let mut sel = TOOLS.iter().position(|t| t.0 == tool(&s)).unwrap_or(0);
    if ui.radio_group(26, 126, 22, &labels, &mut sel) {
        let id = TOOLS[sel].0;
        crate::apps::change_settings(ui.cx, |s| s.set("backup-tool", id));
    }
    let missing = TOOLS.get(sel).map(|t| t.0).filter(|t| neoui::xdg::which(t).is_none());
    if let Some(t) = missing {
        ui.small(26, 178, &format!("“{t}” isn't installed: install it to back up this way."));
    }
    let mut daily = s.bool_or("backup-daily", false);
    if ui.checkbox(16, 196, "Back up every day (when the disk is there)", &mut daily) {
        crate::apps::change_settings(ui.cx, |s| s.set_bool("backup-daily", daily));
    }
    let (t, msg) = last();
    let when = if t > 0 { neoui::xdg::format_timestamp(t, false) } else { "Never".into() };
    ui.small(16, 232, &format!("Last backup: {when}"));
    if !msg.is_empty() {
        ui.small(16, 246, &f.truncate(&msg, w - 32));
    }
    let busy = running();
    let can = d.as_ref().map(|p| p.is_dir()).unwrap_or(false) && missing.is_none() && !busy;
    let h = ui.h;
    if ui.button_ex(Rect::new(w - 126, h - 32, 110, 20), if busy { "Backing Up…" } else { "Back Up Now" }, true, can) {
        crate::catalog::launch("backup");
    }
    let tgt = target(&s).filter(|p| p.exists());
    if ui.button_ex(Rect::new(16, h - 32, 120, 20), "Show Backups", false, tgt.is_some()) {
        if let Some(p) = tgt {
            if tool(&s) == "restic" {
                // A list of the snapshots, in Terminal.
                let key = key_path().display().to_string();
                let cmd = format!("restic -r '{}' --password-file '{key}' snapshots; echo; read -p 'Press Return to close.' x", p.display());
                crate::catalog::launch_args("terminal", &["-e".into(), "sh".into(), "-c".into(), cmd]);
            } else {
                crate::catalog::launch_args("open", &[p.display().to_string()]);
            }
        }
    }
    if tool(&s) == "restic" && key_path().exists() {
        ui.small(16, h - 44, &format!("Snapshot password: {} (keep a copy)", key_path().display()));
    }
}

// ---- the progress window ------------------------------------------------------------

#[derive(Default)]
struct Progress {
    frac: f32,
    file: String,
    done: Option<Result<String, String>>,
    child: Option<u32>,
}

pub struct Backup {
    win: WinId,
    sh: Arc<Mutex<Progress>>,
    title: String,
    waker: neoui::x::Waker,
}

pub fn run() {
    neoui::run("Backup", "NeoOS9-Backup", icons::icon("app-stash", 32), |cx| {
        let s = Settings::load();
        let sh = Arc::new(Mutex::new(Progress::default()));
        let win = cx.open_window(WindowSpec::new("Backup", 380, 130).fixed());
        let title = format!("Backing up “{}”…", home().file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Home".into()));
        let waker = cx.waker(win);
        let w2 = waker.clone();
        let sh2 = sh.clone();
        let _ = std::fs::write(pid_path(), std::process::id().to_string());
        std::thread::spawn(move || {
            let r = back_up(&s, &sh2, &waker);
            set_last(r.is_ok(), &match &r {
                Ok(m) => m.clone(),
                Err(e) => format!("Didn't finish: {e}"),
            });
            sh2.lock().unwrap().done = Some(r);
            waker.wake();
        });
        Backup { win, sh, title, waker: w2 }
    });
}

/// Run the backup, reporting progress into `sh`.
fn back_up(s: &Settings, sh: &Arc<Mutex<Progress>>, waker: &neoui::x::Waker) -> Result<String, String> {
    let tgt = target(s).ok_or("No backup disk is chosen (Backup control panel).")?;
    let d = dest(s).unwrap_or_default();
    if !d.is_dir() {
        return Err(format!("{} isn't there (is its disk plugged in?)", d.display()));
    }
    std::fs::create_dir_all(tgt.parent().unwrap_or(&d)).map_err(|e| e.to_string())?;
    let home = home();
    // Never back the backup up into itself.
    let mut skip: Vec<String> = SKIP.iter().map(|x| x.to_string()).collect();
    if let Ok(r) = d.strip_prefix(&home) {
        skip.push(r.display().to_string());
    }
    let excl = std::env::temp_dir().join(format!("neoos9-backup-skip.{}", std::process::id()));
    let _ = std::fs::write(&excl, skip.iter().map(|x| format!("/{x}\n")).collect::<String>());
    let r = match tool(s) {
        "restic" => restic(&tgt, &home, &excl, sh, waker),
        _ => rsync(&tgt, &home, &excl, sh, waker),
    };
    let _ = std::fs::remove_file(&excl);
    let _ = std::fs::remove_file(pid_path());
    r
}

fn rsync(tgt: &Path, home: &Path, excl: &Path, sh: &Arc<Mutex<Progress>>, waker: &neoui::x::Waker) -> Result<String, String> {
    std::fs::create_dir_all(tgt).map_err(|e| e.to_string())?;
    let mut ch = Command::new("rsync")
        .args(["-a", "--delete", "--delete-excluded", "--info=progress2,name1", "--no-inc-recursive", "--partial"])
        .arg(format!("--exclude-from={}", excl.display()))
        .arg(format!("{}/", home.display()))
        .arg(format!("{}/", tgt.display()))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("rsync: {e}"))?;
    sh.lock().unwrap().child = Some(ch.id());
    let out = ch.stdout.take().unwrap();
    // Progress lines end in \r, names in \n.
    let mut rd = std::io::BufReader::new(out);
    let mut buf = vec![];
    loop {
        buf.clear();
        let mut byte = [0u8; 1];
        loop {
            match rd.read(&mut byte) {
                Ok(1) if byte[0] == b'\r' || byte[0] == b'\n' => break,
                Ok(1) => buf.push(byte[0]),
                _ => break,
            }
        }
        if buf.is_empty() {
            if rd.fill_buf().map(|b| b.is_empty()).unwrap_or(true) {
                break;
            }
            continue;
        }
        let line = String::from_utf8_lossy(&buf).to_string();
        let t = line.trim();
        if let Some(p) = t.split_whitespace().find(|w| w.ends_with('%')).and_then(|p| p.trim_end_matches('%').parse::<f32>().ok()) {
            sh.lock().unwrap().frac = p / 100.0;
        } else if !t.is_empty() && !t.starts_with("sending") {
            sh.lock().unwrap().file = t.to_string();
        }
        waker.wake();
    }
    let mut err = String::new();
    if let Some(mut e) = ch.stderr.take() {
        let _ = e.read_to_string(&mut err);
    }
    let st = ch.wait().map_err(|e| e.to_string())?;
    // 24: files vanished while copying (fine).
    match st.code() {
        Some(0) | Some(24) => Ok("Backed up with rsync.".into()),
        _ => Err(err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("rsync stopped").trim().to_string()),
    }
}

fn restic(tgt: &Path, home: &Path, excl: &Path, sh: &Arc<Mutex<Progress>>, waker: &neoui::x::Waker) -> Result<String, String> {
    let key = ensure_key().map_err(|e| format!("The snapshot password couldn't be made: {e}"))?;
    let base = |c: &mut Command| {
        c.arg("-r").arg(tgt).arg("--password-file").arg(&key).stdin(Stdio::null());
    };
    if !tgt.join("config").exists() {
        sh.lock().unwrap().file = "Preparing the backup disk…".into();
        waker.wake();
        let mut c = Command::new("restic");
        base(&mut c);
        let o = c.arg("init").output().map_err(|e| format!("restic: {e}"))?;
        if !o.status.success() {
            return Err(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("restic init failed").to_string());
        }
    }
    let mut c = Command::new("restic");
    base(&mut c);
    let mut ch = c.arg("backup").arg("--json").arg("--exclude-file").arg(excl).arg(home).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("restic: {e}"))?;
    sh.lock().unwrap().child = Some(ch.id());
    let out = ch.stdout.take().unwrap();
    let mut summary = String::new();
    for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&l) else { continue };
        match v["message_type"].as_str() {
            Some("status") => {
                let mut p = sh.lock().unwrap();
                p.frac = v["percent_done"].as_f64().unwrap_or(0.0) as f32;
                if let Some(f) = v["current_files"].get(0).and_then(|f| f.as_str()) {
                    p.file = f.to_string();
                }
            }
            Some("summary") => {
                let n = v["files_new"].as_u64().unwrap_or(0) + v["files_changed"].as_u64().unwrap_or(0);
                summary = format!("Snapshot saved with restic ({n} new or changed files).");
            }
            _ => {}
        }
        waker.wake();
    }
    let mut err = String::new();
    if let Some(mut e) = ch.stderr.take() {
        let _ = e.read_to_string(&mut err);
    }
    let st = ch.wait().map_err(|e| e.to_string())?;
    // 3: some files couldn't be read (the snapshot is still made).
    match st.code() {
        Some(0) | Some(3) => Ok(if summary.is_empty() { "Snapshot saved with restic.".into() } else { summary }),
        _ => Err(err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("restic stopped").trim().to_string()),
    }
}

impl App for Backup {
    fn ui(&mut self, ui: &mut Ui) {
        self.waker.clear();
        let (w, h) = (ui.w, ui.h);
        ui.fill(Rect::new(0, 0, w, h), gray(0xD));
        if let Some(i) = icons::icon("app-stash", 32) {
            ui.image(&i, 16, 16);
        }
        let (frac, file, done, child) = {
            let p = self.sh.lock().unwrap();
            (p.frac, p.file.clone(), p.done.clone(), p.child)
        };
        let f = font::views();
        match &done {
            None => {
                ui.label_bold(60, 28, &self.title);
                ui.progress(60, 44, w - 76, frac);
                ui.small(60, 76, &f.truncate_middle(&file, w - 76));
                if ui.button(Rect::new(w - 96, h - 32, 80, 20), "Stop") {
                    if let Some(pid) = child {
                        unsafe { libc::kill(pid as i32, libc::SIGINT) };
                    }
                }
            }
            Some(Ok(m)) => {
                ui.label_bold(60, 28, "Backup complete.");
                ui.progress(60, 44, w - 76, 1.0);
                ui.small(60, 76, m);
                if ui.default_button(Rect::new(w - 96, h - 32, 80, 20), "OK") {
                    ui.cx.quit();
                }
            }
            Some(Err(e)) => {
                ui.label_bold(60, 28, "The backup didn't finish.");
                let mut y = 48;
                for l in f.wrap(e, w - 76).iter().take(3) {
                    ui.small_color(60, y, l, BLACK);
                    y += 13;
                }
                if ui.default_button(Rect::new(w - 96, h - 32, 80, 20), "OK") {
                    ui.cx.quit();
                }
            }
        }
    }

    fn tick(&mut self, cx: &mut Cx) {
        cx.redraw(self.win);
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![crate::apps::file_menu_close_quit()]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        crate::apps::common_menu(cx, win, id, "Backup", "Backs up your home folder. Choose where and how in the Backup control panel.");
    }

    fn close(&mut self, cx: &mut Cx, _win: WinId) {
        // Closing stops a backup that's still going.
        let p = self.sh.lock().unwrap();
        if p.done.is_none() {
            if let Some(pid) = p.child {
                unsafe { libc::kill(pid as i32, libc::SIGINT) };
            }
        }
        cx.quit();
    }
}
