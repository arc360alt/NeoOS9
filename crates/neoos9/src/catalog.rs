//! The programs NeoOS 9 ships, how to start them, and power actions.

use neoui::xdg;
use platinum::{icons, Image};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    App,
    Accessory,
    Panel,
}

#[derive(Clone, Copy, Debug)]
pub struct Builtin {
    pub id: &'static str,
    pub name: &'static str,
    pub icon: &'static str,
    pub kind: Kind,
    pub about: &'static str,
}

pub const BUILTINS: &[Builtin] = &[
    Builtin { id: "seeker", name: "Seeker", icon: "neo-logo", kind: Kind::App, about: "Browse your disks, folders and files." },
    Builtin { id: "scribe", name: "Scribe", icon: "doc-text", kind: Kind::App, about: "A simple text editor." },
    Builtin { id: "easel", name: "Easel", icon: "app-easel", kind: Kind::App, about: "Paint pictures pixel by pixel: brushes, patterns, shapes and text." },
    Builtin { id: "terminal", name: "Terminal", icon: "app-terminal", kind: Kind::App, about: "Your shell, in a NeoOS window." },
    Builtin { id: "media", name: "Media Player", icon: "app-media", kind: Kind::App, about: "Play movies and sound, and look at pictures." },
    Builtin { id: "browser", name: "Voyager", icon: "internet-location", kind: Kind::App, about: "Browse the web." },
    Builtin { id: "sherlock", name: "Sherlock", icon: "app-bloodhound", kind: Kind::App, about: "Find files by name or contents, or search the Internet." },
    Builtin { id: "archive", name: "Archive Utility", icon: "zip", kind: Kind::App, about: "Expand archives and compress files and folders." },
    Builtin { id: "diskutil", name: "Disk Utility", icon: "app-disksetup", kind: Kind::App, about: "Mount, eject, check and erase disks." },
    Builtin { id: "calendar", name: "Calendar", icon: "cp-datetime", kind: Kind::App, about: "Your events and reminders, a month at a time." },
    Builtin { id: "software", name: "Software Catalog", icon: "channel-shopping", kind: Kind::App, about: "Find and install applications from Flathub." },
    Builtin { id: "calculator", name: "Calculator", icon: "app-calculator", kind: Kind::Accessory, about: "A desk calculator." },
    Builtin { id: "notepad", name: "Note Pad", icon: "app-notepad", kind: Kind::Accessory, about: "Jot down notes on numbered pages." },
    Builtin { id: "stickies", name: "Stickies", icon: "clipping", kind: Kind::Accessory, about: "Sticky notes that stay on your desktop." },
    Builtin { id: "puzzle", name: "Puzzle", icon: "app-jigsaw", kind: Kind::Accessory, about: "The sliding tile puzzle." },
    Builtin { id: "keycaps", name: "Key Caps", icon: "app-keytags", kind: Kind::Accessory, about: "See which keys type which characters." },
    Builtin { id: "clock", name: "Alarm Clock", icon: "cp-datetime", kind: Kind::Accessory, about: "A clock with an alarm." },
    Builtin { id: "clipboard", name: "Clipboard History", icon: "clipping", kind: Kind::Accessory, about: "Everything you've copied recently. Double-click a clipping to copy it again." },
    Builtin { id: "notifications", name: "Notification Center", icon: "sf-system-logs", kind: Kind::Accessory, about: "A log of the notifications you've received, including those held while Do Not Disturb was on." },
    Builtin { id: "launcher", name: "Launcher", icon: "applications-folder", kind: Kind::Accessory, about: "Big buttons for your favourite applications." },
    Builtin { id: "sysinfo", name: "System Profiler", icon: "ext-chip", kind: Kind::App, about: "Details about this computer's hardware and software." },
    Builtin { id: "about", name: "About This Computer", icon: "neo-logo", kind: Kind::App, about: "" },
    Builtin { id: "panel:appearance", name: "Appearance", icon: "cp-appearance", kind: Kind::Panel, about: "Colours, desktop patterns, sounds and window options." },
    Builtin { id: "panel:datetime", name: "Date & Time", icon: "cp-datetime", kind: Kind::Panel, about: "The menu bar clock and the time zone." },
    Builtin { id: "panel:general", name: "General Controls", icon: "cp-general", kind: Kind::Panel, about: "Insertion point, menus and documents." },
    Builtin { id: "panel:keyboard", name: "Keyboard", icon: "cp-keyboard", kind: Kind::Panel, about: "Key repeat rate and delay." },
    Builtin { id: "panel:mouse", name: "Mouse", icon: "cp-mouse", kind: Kind::Panel, about: "Tracking speed and double-click speed." },
    Builtin { id: "panel:monitors", name: "Monitors", icon: "ext-display", kind: Kind::Panel, about: "Resolution and arrangement of displays." },
    Builtin { id: "panel:sound", name: "Sound", icon: "ext-audio", kind: Kind::Panel, about: "Volume and the alert sound." },
    Builtin { id: "panel:energy", name: "Energy Saver", icon: "ext-power", kind: Kind::Panel, about: "When the screen goes to sleep." },
    Builtin { id: "panel:startup", name: "Startup Items", icon: "sf-startup-items", kind: Kind::Panel, about: "Programs to open when you log in." },
    Builtin { id: "panel:network", name: "Network", icon: "ext-ethernet", kind: Kind::Panel, about: "Network interfaces and addresses." },
    Builtin { id: "panel:controlstrip", name: "Control Strip", icon: "control-panels", kind: Kind::Panel, about: "The strip of quick settings and the system tray." },
    Builtin { id: "panel:defaultapps", name: "Default Apps", icon: "sf-application-support", kind: Kind::Panel, about: "The programs that open web pages, folders, text, pictures, movies and music." },
    Builtin { id: "panel:softwareupdate", name: "Software Update", icon: "sf-software-components", kind: Kind::Panel, about: "Keep NeoOS up to date with new versions from GitHub." },
    Builtin { id: "panel:bluetooth", name: "Bluetooth", icon: "ext-bluetooth", kind: Kind::Panel, about: "Pair and connect Bluetooth devices." },
    Builtin { id: "panel:printers", name: "Printers", icon: "printer", kind: Kind::Panel, about: "Choose your default printer and add printers." },
    Builtin { id: "panel:extensions", name: "Extensions Manager", icon: "sf-extensions", kind: Kind::Panel, about: "Turn parts of NeoOS and startup programs on or off." },
    Builtin { id: "panel:backup", name: "Backup", icon: "app-stash", kind: Kind::Panel, about: "Back up your home folder to another disk with rsync or restic, by hand or every day." },
    Builtin { id: "panel:keychain", name: "Keychain", icon: "cp-keychain", kind: Kind::Panel, about: "Your saved Wi-Fi and website passwords, kept in the system's Secret Service." },
    Builtin { id: "panel:menu", name: "NeoOS Menu Options", icon: "cp-zacmenu", kind: Kind::Panel, about: "Items in the NeoOS menu." },
];

pub fn find(id: &str) -> Option<&'static Builtin> {
    BUILTINS.iter().find(|b| b.id == id)
}

pub fn icon(b: &Builtin, size: i32) -> Image {
    icons::icon(b.icon, size).unwrap_or_else(|| icons::icon_or_doc("application", size))
}

/// Command line for a built-in program.
pub fn argv(id: &str) -> Vec<String> {
    let exe = neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "neoos9".into());
    match id.strip_prefix("panel:") {
        Some(p) => vec![exe, "panel".into(), p.into()],
        None => vec![exe, id.into()],
    }
}

pub fn launch(id: &str) {
    let _ = xdg::spawn(&argv(id), None);
}

/// Run a built-in program with arguments.
pub fn launch_args(id: &str, args: &[String]) {
    let mut v = argv(id);
    v.extend(args.iter().cloned());
    let _ = xdg::spawn(&v, None);
}

pub fn panels() -> impl Iterator<Item = &'static Builtin> {
    BUILTINS.iter().filter(|b| b.kind == Kind::Panel)
}

pub fn accessories() -> impl Iterator<Item = &'static Builtin> {
    BUILTINS.iter().filter(|b| b.kind == Kind::Accessory)
}

// ---- power -------------------------------------------------------------------

fn try_cmds(cmds: &[&[&str]]) -> Result<(), String> {
    let mut last = String::from("no power command is available");
    for c in cmds {
        if xdg::which(c[0]).is_none() {
            continue;
        }
        match std::process::Command::new(c[0]).args(&c[1..]).stdin(std::process::Stdio::null()).output() {
            Ok(o) if o.status.success() => return Ok(()),
            Ok(o) => last = String::from_utf8_lossy(&o.stderr).trim().to_string(),
            Err(e) => last = e.to_string(),
        }
    }
    Err(last)
}

/// Power actions run in their own process (`neoos9 power …`) so a slow or
/// password-asking command never holds up the menu bar or Seeker.
pub fn spawn_power(action: &str) -> Result<(), String> {
    let exe = neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "neoos9".into());
    xdg::spawn(&[exe, "power".into(), action.into()], None).map_err(|e| e.to_string())
}

pub fn shut_down() -> Result<(), String> {
    spawn_power("poweroff")
}

pub fn restart() -> Result<(), String> {
    spawn_power("reboot")
}

pub fn sleep() -> Result<(), String> {
    spawn_power("suspend")
}

/// The commands for a power action without a password, then the ones to
/// run as administrator if those are refused.
pub fn power_cmds(action: &str) -> (Vec<Vec<&'static str>>, Vec<Vec<&'static str>>) {
    match action {
        "reboot" => (vec![vec!["loginctl", "--no-ask-password", "reboot"], vec!["systemctl", "--no-ask-password", "reboot"], vec!["sudo", "-n", "reboot"]], vec![vec!["reboot"], vec!["shutdown", "-r", "now"]]),
        "poweroff" => (vec![vec!["loginctl", "--no-ask-password", "poweroff"], vec!["systemctl", "--no-ask-password", "poweroff"], vec!["sudo", "-n", "poweroff"]], vec![vec!["poweroff"], vec!["shutdown", "-h", "now"]]),
        _ => (vec![vec!["loginctl", "--no-ask-password", "suspend"], vec!["systemctl", "--no-ask-password", "suspend"], vec!["sudo", "-n", "zzz"]], vec![vec!["zzz"], vec!["loginctl", "suspend"]]),
    }
}

/// `neoos9 power reboot|poweroff|suspend`.
pub fn power_main(args: Vec<String>) {
    let action = args.first().map(String::as_str).unwrap_or("");
    if !["reboot", "poweroff", "suspend"].contains(&action) {
        eprintln!("usage: neoos9 power reboot|poweroff|suspend");
        std::process::exit(2);
    }
    let (plain, _) = power_cmds(action);
    let cmds: Vec<&[&str]> = plain.iter().map(|v| v.as_slice()).collect();
    match try_cmds(&cmds) {
        Ok(()) => {}
        Err(e) => {
            eprintln!("neoos9 power: {e}; asking for an administrator password");
            crate::admin::run_power(action);
        }
    }
}

/// End the session: ask the window manager to quit.
pub fn log_out(x: &neoui::X) {
    // Run shutdown items first.
    let dir = platinum::theme::config_dir().join("shutdown-items");
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let _ = std::process::Command::new(e.path()).status();
        }
    }
    x.wm_request(x.root, x.atoms._NEOOS9_WM_CMD, [99, 0, 0, 0, 0]);
}

/// Information about a running application, for the menu bar.
#[derive(Clone)]
pub struct AppInfo {
    pub name: String,
    pub icon: Option<Image>,
}

/// Name and icon for a window's application.
pub fn app_info(x: &neoui::X, win: u32, apps: &[xdg::DesktopEntry]) -> AppInfo {
    if let Some(name) = x.get_string(win, x.atoms._NEOOS9_APP_NAME) {
        return AppInfo { name, icon: x.window_icon(win, 16) };
    }
    let (inst, class) = x.window_class(win);
    let lc = class.to_lowercase();
    let li = inst.to_lowercase();
    let entry = apps.iter().find(|e| e.startup_wm_class.as_deref().map(|s| s.eq_ignore_ascii_case(&class) || s.eq_ignore_ascii_case(&inst)).unwrap_or(false)).or_else(|| {
        apps.iter().find(|e| {
            let id = e.id.trim_end_matches(".desktop").to_lowercase();
            let last = id.rsplit('.').next().unwrap_or(&id).to_string();
            id == lc || id == li || last == lc || last == li || e.exec_program().to_lowercase() == li || e.name.to_lowercase() == lc
        })
    });
    let icon = x.window_icon(win, 16).or_else(|| entry.and_then(|e| e.icon_image(16)));
    let name = entry.map(|e| e.name.clone()).unwrap_or_else(|| {
        let t = if class.is_empty() { x.window_title(win) } else { class.clone() };
        let mut c = t.chars();
        match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            None => "Application".into(),
        }
    });
    AppInfo { name, icon }
}
