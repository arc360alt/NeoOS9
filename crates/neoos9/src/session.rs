//! `neoos9 session`: starts the window manager, the menu bar and Seeker,
//! restarts them if they crash, runs startup items, and ends when the
//! window manager quits (Log Out).

use neoui::xdg::{self, DesktopEntry};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Part {
    name: &'static str,
    child: Option<Child>,
    starts: Vec<Instant>,
}

fn exe() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "neoos9".into())
}

fn start(name: &str) -> Option<Child> {
    Command::new(exe()).arg(name).stdin(Stdio::null()).spawn().map_err(|e| eprintln!("neoos9 session: cannot start {name}: {e}")).ok()
}

/// Apply input and power settings the control panels saved.
pub fn apply_saved_settings() {
    let s = platinum::Settings::load();
    let run = |args: &[&str]| {
        if xdg::which(args[0]).is_some() {
            let _ = Command::new(args[0]).args(&args[1..]).stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
    };
    if let (Some(d), Some(r)) = (s.get("key-repeat-delay"), s.get("key-repeat-rate")) {
        run(&["xset", "r", "rate", d, r]);
    }
    if s.get("key-repeat").map(|v| v == "0").unwrap_or(false) {
        run(&["xset", "r", "off"]);
    }
    if let Some(a) = s.get("mouse-accel") {
        run(&["xset", "m", a, "4"]);
    }
    let sleep = s.int_or("display-sleep-min", 10);
    if sleep > 0 {
        let secs = (sleep * 60).to_string();
        run(&["xset", "s", &secs, &secs]);
        run(&["xset", "dpms", &secs, &secs, &secs]);
    } else {
        run(&["xset", "s", "off"]);
        run(&["xset", "-dpms"]);
    }
    if let Some(mode) = s.get("monitor-mode").filter(|m| !m.is_empty()) {
        if let Some(out) = s.get("monitor-output") {
            run(&["xrandr", "--output", out, "--mode", mode]);
        }
    }
}

fn autostart() {
    let home = platinum::theme::home();
    let mut seen = std::collections::HashSet::new();
    let mut dirs = vec![std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config")).join("autostart")];
    for d in std::env::var("XDG_CONFIG_DIRS").unwrap_or_else(|_| "/etc/xdg".into()).split(':') {
        dirs.push(PathBuf::from(d).join("autostart"));
    }
    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.ends_with(".desktop") || !seen.insert(name.clone()) {
                continue;
            }
            let text = std::fs::read_to_string(e.path()).unwrap_or_default();
            if text.contains("X-GNOME-Autostart-enabled=false") {
                continue;
            }
            if let Some(de) = DesktopEntry::parse(&e.path(), &name) {
                // Autostart entries may be NoDisplay; only Hidden disables.
                if de.hidden || de.exec.is_empty() {
                    continue;
                }
                let de_ok = !(!de.only_show_in.is_empty() && !de.only_show_in.iter().any(|d| d == "NeoOS9")) && !de.not_show_in.iter().any(|d| d == "NeoOS9");
                // Compositors fight the Platinum look; opt-in only.
                let prog = de.exec_program();
                let compositor = ["picom", "compton", "xcompmgr", "fastcompmgr"].iter().any(|c| prog.ends_with(c));
                if compositor && !platinum::Settings::load().bool_or("allow-compositor", false) {
                    continue;
                }
                if de_ok {
                    let _ = xdg::spawn(&de.argv(&[]), None);
                }
            }
        }
    }
    // Startup Items (one command or file per line).
    let items = platinum::theme::config_dir().join("startup-items");
    if let Ok(text) = std::fs::read_to_string(items) {
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            if line.ends_with(".desktop") {
                if let Some(e) = xdg::find_app(line).or_else(|| DesktopEntry::parse(std::path::Path::new(line), line)) {
                    let _ = e.launch(&[]);
                    continue;
                }
            }
            let _ = xdg::spawn_shell(line);
        }
    }
}

/// Install the Platinum cursor theme for this user and make every program
/// (GTK, Qt, xterm…) use it, unless another theme was chosen.
fn setup_cursors() {
    let s = platinum::Settings::load();
    let theme = s.str_or("cursor-theme", "NeoOS9").to_string();
    let home = platinum::theme::home();
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
    let icons = data.join("icons");
    if theme == "NeoOS9" {
        if let Err(e) = platinum::cursors::write_theme(&icons.join("NeoOS9")) {
            eprintln!("neoos9 session: cannot write the cursor theme: {e}");
        }
    }
    // libXcursor's search path, with the user's data folder included.
    if std::env::var_os("XCURSOR_PATH").is_none() {
        let p = format!("{}:{}:/usr/local/share/icons:/usr/share/icons:/usr/share/pixmaps", icons.display(), home.join(".icons").display());
        std::env::set_var("XCURSOR_PATH", p);
    }
    let size: i32 = 16 * s.scale();
    std::env::set_var("XCURSOR_THEME", &theme);
    std::env::set_var("XCURSOR_SIZE", size.to_string());
    if xdg::which("xrdb").is_some() {
        if let Ok(mut c) = Command::new("xrdb").args(["-merge", "-nocpp"]).stdin(Stdio::piped()).spawn() {
            use std::io::Write;
            if let Some(mut i) = c.stdin.take() {
                let _ = writeln!(i, "Xcursor.theme: {theme}\nXcursor.size: {size}");
            }
            let _ = c.wait();
        }
    }
}

fn gtk_theme_installed() -> bool {
    let home = platinum::theme::home();
    [home.join(".themes/NeoOS9"), home.join(".local/share/themes/NeoOS9"), PathBuf::from("/usr/share/themes/NeoOS9"), PathBuf::from("/usr/local/share/themes/NeoOS9")].iter().any(|p| p.exists())
}

pub fn run() {
    std::env::set_var("XDG_CURRENT_DESKTOP", "NeoOS9");
    std::env::set_var("XDG_SESSION_DESKTOP", "neoos9");
    std::env::set_var("DESKTOP_SESSION", "neoos9");
    std::env::set_var("XDG_SESSION_TYPE", "x11");
    // NeoOS's own programs as the default apps (unless the user chose others).
    neoui::xdg::write_default_apps();
    crate::portal::setup();
    if gtk_theme_installed() && std::env::var_os("GTK_THEME").is_none() && platinum::Settings::load().bool_or("theme-gtk", true) {
        std::env::set_var("GTK_THEME", "NeoOS9");
    }
    setup_cursors();
    apply_saved_settings();
    let mut wm = match start("wm") {
        Some(c) => c,
        None => std::process::exit(1),
    };
    // Wait for the window manager to take over the screen.
    if let Ok(x) = neoui::X::connect() {
        for _ in 0..60 {
            if x.get_window_prop(x.root, x.atoms._NET_SUPPORTING_WM_CHECK).is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let mut parts = vec![Part { name: "menubar", child: None, starts: vec![] }, Part { name: "seeker", child: None, starts: vec![] }, Part { name: "notifyd", child: None, starts: vec![] }, Part { name: "updater", child: None, starts: vec![] }];
    for p in parts.iter_mut() {
        p.child = start(p.name);
        p.starts.push(Instant::now());
    }
    std::thread::sleep(Duration::from_millis(300));
    autostart();
    loop {
        std::thread::sleep(Duration::from_millis(500));
        if let Ok(Some(_)) = wm.try_wait() {
            break;
        }
        for p in parts.iter_mut() {
            let exited = match p.child.as_mut() {
                Some(c) => c.try_wait().ok().flatten(),
                None => None,
            };
            if let Some(status) = exited {
                p.child = None;
                if status.success() && p.name == "notifyd" {
                    // Another notification server already runs.
                    continue;
                }
                p.starts.retain(|t| t.elapsed() < Duration::from_secs(60));
                if p.starts.len() < 5 {
                    eprintln!("neoos9 session: {} exited ({status}); restarting", p.name);
                    p.child = start(p.name);
                    p.starts.push(Instant::now());
                }
            }
        }
    }
    for p in parts.iter_mut() {
        if let Some(c) = p.child.as_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
