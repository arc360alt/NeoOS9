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
    neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "neoos9".into())
}

fn start(name: &str) -> Option<Child> {
    Command::new(exe()).arg(name).stdin(Stdio::null()).spawn().map_err(|e| eprintln!("neoos9 session: cannot start {name}: {e}")).ok()
}

/// Displays whose X driver can sync drawing to the screen refresh (the
/// "TearFree" RandR property of the amdgpu, radeon and newer modesetting
/// drivers), with their current value.
pub fn tear_free_outputs() -> Vec<(String, String)> {
    let Ok(out) = Command::new("xrandr").arg("--prop").stderr(Stdio::null()).output() else { return vec![] };
    let mut v = vec![];
    let mut cur: Option<String> = None;
    for l in String::from_utf8_lossy(&out.stdout).lines() {
        if !l.starts_with(char::is_whitespace) {
            let f: Vec<&str> = l.split_whitespace().collect();
            cur = (f.len() >= 2 && f[1] == "connected").then(|| f[0].to_string());
        } else if let (Some(o), Some(val)) = (&cur, l.trim().strip_prefix("TearFree:")) {
            v.push((o.clone(), val.trim().to_string()));
        }
    }
    v
}

/// TearFree is on by default only with AMD graphics (amdgpu/radeon), where
/// it works well. On Intel (and others) the modesetting driver's TearFree
/// can stutter and glitch on low-power chips, so it's left to the driver
/// unless turned on in Monitors.
fn tear_free_default() -> bool {
    let Ok(rd) = std::fs::read_dir("/sys/class/drm") else { return false };
    rd.flatten().any(|e| {
        std::fs::read_link(e.path().join("device/driver")).ok().and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_string())).map(|d| d == "amdgpu" || d == "radeon").unwrap_or(false)
    })
}

/// Turn tear-free drawing on (or back to the driver's default) on every
/// display that supports it; only outputs that need changing are touched.
/// The "tear-free" setting, on unless turned off in Monitors.
pub fn apply_tear_free() {
    static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one_at_a_time = BUSY.lock();
    let want = if platinum::Settings::load().bool_or("tear-free", tear_free_default()) { "on" } else { "auto" };
    for (o, val) in tear_free_outputs() {
        if val != want {
            let _ = Command::new("xrandr").args(["--output", &o, "--set", "TearFree", want]).stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
    }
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
    if xdg::which("xrandr").is_some() {
        // Each display's resolution and refresh rate, then where the extra ones sit.
        let outs = crate::panels::parse_xrandr();
        let main = outs.iter().find(|o| o.primary && o.connected).or_else(|| outs.iter().find(|o| o.connected)).map(|o| o.name.clone());
        if let Some(main) = &main {
            crate::panels::apply_saved_mode(&s, main);
        }
        let arranged = !s.str_or("monitor-arrange", "").is_empty();
        for o in outs.iter().filter(|o| o.connected && Some(&o.name) != main.as_ref()) {
            let mode = crate::panels::saved_mode(&s, &o.name);
            if arranged {
                let how = crate::panels::arrangement(&s, &o.name);
                let _ = crate::panels::arrange(&o.name, main.as_deref().unwrap_or_default(), &how, mode);
            } else if mode.is_some() {
                crate::panels::apply_saved_mode(&s, &o.name);
            }
        }
        apply_tear_free();
    }
    if let Some(l) = s.get("keyboard-layout").filter(|l| !l.is_empty()) {
        run(&["setxkbmap", "-layout", l]);
    }
}

/// This user's processes as (pid, command name).
fn own_processes() -> Vec<(u32, String)> {
    use std::os::unix::fs::MetadataExt;
    let uid = unsafe { libc::getuid() };
    let Ok(rd) = std::fs::read_dir("/proc") else { return vec![] };
    rd.flatten()
        .filter_map(|e| {
            let pid: u32 = e.file_name().to_str()?.parse().ok()?;
            if e.metadata().ok()?.uid() != uid {
                return None;
            }
            let comm = std::fs::read_to_string(e.path().join("comm")).ok()?;
            Some((pid, comm.trim().to_string()))
        })
        .collect()
}

fn proc_env(pid: u32, key: &str) -> Option<String> {
    let env = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    let pre = format!("{key}=");
    env.split(|b| *b == 0).find_map(|v| std::str::from_utf8(v).ok()?.strip_prefix(&pre).map(String::from))
}

/// Whether anything still answers on a D-Bus address.
fn bus_alive(addr: &str) -> bool {
    match zbus::blocking::connection::Builder::address(addr) {
        Ok(b) => b.method_timeout(Duration::from_secs(2)).build().is_ok(),
        Err(_) => false,
    }
}

/// Whether PipeWire's own config starts `prog` (Void links these in by hand).
fn pipewire_config_runs(prog: &str) -> bool {
    let home = platinum::theme::home();
    let user = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config")).join("pipewire/pipewire.conf.d");
    [PathBuf::from("/usr/share/pipewire/pipewire.conf.d"), PathBuf::from("/etc/pipewire/pipewire.conf.d"), user].iter().any(|d| {
        std::fs::read_dir(d).map(|rd| rd.flatten().any(|e| std::fs::read_to_string(e.path()).map(|t| t.lines().any(|l| !l.trim_start().starts_with('#') && l.contains("context.exec") && l.contains(prog))).unwrap_or(false))).unwrap_or(false)
    })
}

/// Started by `start_keyring`; their autostart entries are skipped.
const KEYRING: [&str; 1] = ["gnome-keyring-daemon"];
const AUDIO: [&str; 3] = ["pipewire", "pipewire-pulse", "wireplumber"];
/// Authentication agents, by command name (cut to 15 characters) and path.
const POLKIT_AGENTS: [(&str, &[&str]); 6] = [
    ("polkit-kde-auth", &["/usr/libexec/polkit-kde-authentication-agent-1", "/usr/lib/polkit-kde-authentication-agent-1", "/usr/lib/x86_64-linux-gnu/libexec/polkit-kde-authentication-agent-1"]),
    ("polkit-gnome-au", &["/usr/libexec/polkit-gnome-authentication-agent-1", "/usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1", "/usr/lib/polkit-gnome-authentication-agent-1"]),
    ("polkit-mate-aut", &["/usr/libexec/polkit-mate-authentication-agent-1", "/usr/lib/mate-polkit/polkit-mate-authentication-agent-1"]),
    ("lxpolkit", &["/usr/bin/lxpolkit"]),
    ("xfce-polkit", &["/usr/libexec/xfce-polkit", "/usr/lib/xfce-polkit/xfce-polkit"]),
    ("lxqt-policykit", &["/usr/bin/lxqt-policykit-agent"]),
];

/// Start PipeWire and a password (polkit) agent for this login, unless they
/// already run. Returns the programs it took care of, so autostart entries
/// for them are skipped.
fn start_services() -> Vec<&'static str> {
    let s = platinum::Settings::load();
    let procs = own_processes();
    let mut handled: Vec<&'static str> = vec![];
    if s.bool_or("start-keyring", true) && xdg::which("gnome-keyring-daemon").is_some() {
        handled.extend(KEYRING);
    }
    // PipeWire. One left over from an earlier login still talks to that
    // login's (gone) session bus, so apps here get no sound: restart it.
    if s.bool_or("start-pipewire", true) && xdg::which("pipewire").is_some() && !procs.iter().any(|p| p.1 == "pulseaudio") {
        handled.extend(AUDIO);
        let ours = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
        let running: Vec<u32> = procs.iter().filter(|p| p.1 == "pipewire").map(|p| p.0).collect();
        let current = running.iter().any(|pid| proc_env(*pid, "DBUS_SESSION_BUS_ADDRESS").unwrap_or_default() == ours);
        let stale = !running.is_empty() && !current && running.iter().all(|pid| proc_env(*pid, "DBUS_SESSION_BUS_ADDRESS").map(|a| !bus_alive(&a)).unwrap_or(false));
        if running.is_empty() || stale {
            std::thread::spawn(move || {
                if stale {
                    for p in own_processes().iter().filter(|p| AUDIO.contains(&p.1.as_str())) {
                        unsafe { libc::kill(p.0 as i32, libc::SIGTERM) };
                    }
                    for _ in 0..20 {
                        std::thread::sleep(Duration::from_millis(100));
                        if !own_processes().iter().any(|p| AUDIO.contains(&p.1.as_str())) {
                            break;
                        }
                    }
                }
                let _ = xdg::spawn(&["pipewire".into()], None);
                // Without PipeWire starting them itself, start the session
                // manager and the PulseAudio server too.
                std::thread::sleep(Duration::from_millis(500));
                for prog in ["wireplumber", "pipewire-pulse"] {
                    if xdg::which(prog).is_some() && !pipewire_config_runs(prog) && !own_processes().iter().any(|p| p.1 == prog) {
                        let _ = xdg::spawn(&[prog.into()], None);
                    }
                }
            });
        }
    }
    // Password agent, so apps can ask for an administrator's password.
    if s.bool_or("start-polkit-agent", true) {
        if !procs.iter().any(|p| POLKIT_AGENTS.iter().any(|a| a.0 == p.1)) {
            if let Some(path) = POLKIT_AGENTS.iter().flat_map(|a| a.1.iter()).find(|p| std::path::Path::new(p).exists()) {
                let _ = xdg::spawn(&[path.to_string()], None);
            }
        }
        handled.extend(POLKIT_AGENTS.iter().flat_map(|a| a.1.iter().copied()));
    }
    handled
}

fn autostart(handled: &[&str]) {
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
                // PipeWire and the password agent are started above.
                let base = prog.rsplit('/').next().unwrap_or(&prog);
                if handled.iter().any(|h| *h == prog || *h == base) {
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

/// Run the session on a D-Bus session bus of its own. Display managers'
/// Xsession scripts don't always start one; without it the first app to need
/// D-Bus autolaunches a stray bus, and services on it (the keyring) are not
/// the ones login started.
fn ensure_session_bus() {
    let addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    if (!addr.is_empty() && bus_alive(&addr)) || std::env::var_os("NEOOS9_BUS_STARTED").is_some() {
        return;
    }
    if xdg::which("dbus-run-session").is_none() {
        return;
    }
    use std::os::unix::process::CommandExt;
    let err = Command::new("dbus-run-session").arg("--").arg(exe()).arg("session").env("NEOOS9_BUS_STARTED", "1").env_remove("DBUS_SESSION_BUS_ADDRESS").exec();
    eprintln!("neoos9: could not start a session bus: {err}");
}

/// Join the keyring that login (PAM) started and unlocked with the user's
/// password, so apps find their saved logins on this session's bus instead
/// of D-Bus starting a second, locked keyring.
fn start_keyring() {
    if !platinum::Settings::load().bool_or("start-keyring", true) || xdg::which("gnome-keyring-daemon").is_none() {
        return;
    }
    let Ok(out) = Command::new("gnome-keyring-daemon").args(["--start", "--components=pkcs11,secrets"]).stdin(Stdio::null()).stderr(Stdio::null()).output() else { return };
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if let Some((k, v)) = line.split_once('=') {
            if !k.is_empty() && k.chars().all(|c| c.is_ascii_uppercase() || c == '_') {
                std::env::set_var(k, v);
            }
        }
    }
}

pub fn run() {
    ensure_session_bus();
    std::env::set_var("XDG_CURRENT_DESKTOP", "NeoOS9");
    std::env::set_var("XDG_SESSION_DESKTOP", "neoos9");
    std::env::set_var("DESKTOP_SESSION", "neoos9");
    std::env::set_var("XDG_SESSION_TYPE", "x11");
    // NeoOS's own programs as the default apps (unless the user chose others).
    neoui::xdg::write_default_apps();
    // Before anything can D-Bus-activate a keyring of its own.
    start_keyring();
    crate::portal::setup();
    if gtk_theme_installed() && std::env::var_os("GTK_THEME").is_none() && platinum::Settings::load().bool_or("theme-gtk", true) {
        std::env::set_var("GTK_THEME", "NeoOS9");
    }
    setup_cursors();
    apply_saved_settings();
    if crate::extensions::splash_enabled() {
        crate::extensions::clear_started();
        start("splash");
    }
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
    let st = platinum::Settings::load();
    let mut parts: Vec<Part> = ["menubar", "seeker", "notifyd", "updater"].into_iter().filter(|n| *n == "menubar" || crate::extensions::part_enabled(&st, n)).map(|name| Part { name, child: None, starts: vec![] }).collect();
    for p in parts.iter_mut() {
        p.child = start(p.name);
        p.starts.push(Instant::now());
    }
    std::thread::sleep(Duration::from_millis(300));
    let services = start_services();
    autostart(&services);
    crate::extensions::signal_started();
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

/// Our running NeoOS parts on this display: (pid, part).
pub(crate) fn running_parts() -> Vec<(i32, String)> {
    let me = std::process::id() as i32;
    let display = std::env::var("DISPLAY").unwrap_or_default();
    let uid = unsafe { libc::getuid() };
    let mut v = vec![];
    let Ok(rd) = std::fs::read_dir("/proc") else { return v };
    for e in rd.flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<i32>() else { continue };
        if pid == me {
            continue;
        }
        let p = e.path();
        let owner = std::fs::metadata(&p).map(|m| std::os::unix::fs::MetadataExt::uid(&m)).unwrap_or(u32::MAX);
        if owner != uid {
            continue;
        }
        let cmd: Vec<String> = std::fs::read(p.join("cmdline")).unwrap_or_default().split(|&b| b == 0).map(|s| String::from_utf8_lossy(s).to_string()).collect();
        let prog = cmd.first().and_then(|c| std::path::Path::new(c).file_name().map(|f| f.to_string_lossy().to_string())).unwrap_or_default();
        if prog != "neoos9" {
            continue;
        }
        let env = std::fs::read(p.join("environ")).unwrap_or_default();
        let same_display = env.split(|&b| b == 0).any(|kv| kv == format!("DISPLAY={display}").as_bytes());
        if !same_display {
            continue;
        }
        if let Some(part) = cmd.get(1) {
            v.push((pid, part.clone()));
        }
    }
    v
}

/// `neoos9 restart-desktop`: after an update, run the new version without
/// logging out. The window manager restarts in place (windows stay); the
/// menu bar, Seeker, notifications and updater are restarted.
pub fn restart_desktop() {
    let Ok(x) = neoui::X::connect() else {
        eprintln!("neoos9 restart-desktop: no NeoOS desktop is running here (DISPLAY is not set)");
        std::process::exit(1);
    };
    if x.get_window_prop(x.root, x.atoms._NET_SUPPORTING_WM_CHECK).is_none() {
        eprintln!("neoos9 restart-desktop: no NeoOS window manager is running");
        std::process::exit(1);
    }
    x.wm_request(x.root, x.atoms._NEOOS9_WM_CMD, [98, 0, 0, 0, 0]);
    x.flush();
    std::thread::sleep(Duration::from_millis(800));
    const PARTS: [&str; 4] = ["menubar", "seeker", "notifyd", "updater"];
    for (pid, part) in running_parts() {
        if PARTS.contains(&part.as_str()) {
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
    }
    // The session starts them again; if it can't (an old session), we do.
    std::thread::sleep(Duration::from_millis(2500));
    let now: Vec<String> = running_parts().into_iter().map(|p| p.1).collect();
    for part in PARTS {
        if !now.iter().any(|p| p == part) && (part == "menubar" || crate::extensions::part_enabled(&platinum::Settings::load(), part)) {
            let _ = xdg::spawn(&[exe(), part.to_string()], None);
        }
    }
    println!("NeoOS restarted with the new version.");
}
