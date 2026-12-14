//! The applications and accessories that come with NeoOS 9.

pub mod about;
pub mod calculator;
pub mod clock;
pub mod keycaps;
pub mod launcher;
pub mod markdown;
pub mod browser;
pub mod media;
pub mod notepad;
pub mod puzzle;
pub mod scribe;
pub mod stickies;
pub mod terminal;

use neoui::{Cx, Menu, MenuItem, WinId};
use platinum::Settings;

/// Handle the menu items every small program shares. True if handled.
pub fn common_menu(cx: &mut Cx, win: WinId, id: &str, name: &str, about: &str) -> bool {
    match id {
        "app.quit" => {
            cx.quit();
            true
        }
        "file.close" => {
            cx.close(win);
            true
        }
        "help.about" | "help.help" => {
            cx.alert(Some(win), "about", "note", name, about, &["OK"]);
            true
        }
        _ => false,
    }
}

pub fn file_menu_close_quit() -> Menu {
    neoui::std_menus::file_basic()
}

pub fn help_menu(name: &str) -> Menu {
    Menu::new("Help", vec![MenuItem::new("help.about", &format!("About {name}…"))])
}

/// Change saved settings and tell every NeoOS program to reload them.
pub fn change_settings(cx: &mut Cx, f: impl FnOnce(&mut Settings)) {
    let mut s = Settings::load();
    f(&mut s);
    let _ = s.save();
    cx.settings = s;
    cx.x.broadcast_settings_changed();
}

/// The local time, broken down.
pub fn local_tm() -> libc::tm {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        tm
    }
}

/// Read a small state file from the config folder.
pub fn read_state(name: &str) -> Option<String> {
    std::fs::read_to_string(platinum::theme::config_dir().join(name)).ok()
}

/// Write a small state file atomically.
pub fn write_state(name: &str, text: &str) {
    let dir = platinum::theme::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let tmp = dir.join(format!(".{name}.tmp"));
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, dir.join(name));
    }
}

/// Run a command and return its standard output (empty on failure).
pub fn output(cmd: &str, args: &[&str]) -> String {
    if neoui::xdg::which(cmd).is_none() {
        return String::new();
    }
    std::process::Command::new(cmd)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default()
}

/// Run a command; Err carries its error output.
pub fn run_cmd(cmd: &str, args: &[&str]) -> Result<(), String> {
    if neoui::xdg::which(cmd).is_none() {
        return Err(format!("“{cmd}” is not installed."));
    }
    match std::process::Command::new(cmd).args(args).stdin(std::process::Stdio::null()).output() {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(String::from_utf8_lossy(&o.stderr).trim().to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// Show a plain notification (through the notification server).
pub fn notify(app: &str, icon: &str, summary: &str, body: &str) {
    let Ok(conn) = zbus::blocking::Connection::session() else { return };
    let hints: std::collections::HashMap<&str, zbus::zvariant::Value> = std::collections::HashMap::new();
    let _ = conn.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &(app, 0u32, icon, summary, body, Vec::<&str>::new(), hints, -1i32),
    );
}
