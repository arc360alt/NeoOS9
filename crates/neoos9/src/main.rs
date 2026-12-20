//! NeoOS 9: one program, many parts. `neoos9 <part> [args]`.

mod admin;
mod airpods;
mod backup;
mod bluetooth;
mod network;
mod printing;
mod extensions;
mod servers;
mod keyboard;
mod keychain;
mod notifyd;
mod portal;
mod login;
mod osd;
mod plymouth;
mod screenshot;
mod updater;
mod apps;
mod catalog;
mod clipboard;
mod fsops;
mod menubar;
mod panels;
mod seeker;
mod session;
mod sni;
mod strip;
mod tray;
mod wm;

fn usage() {
    eprintln!(
        "NeoOS 9 {}\n\nusage: neoos9 <command> [args]\n\n  session       start the whole desktop (for display managers)\n  wm            the window manager\n  menubar       the menu bar\n  seeker [dir]  the desktop and file browser\n  open <path>   open a file or folder\n  admin <dir>   open a folder as administrator (asks for your password)\n  screenshot [--full]  take a screenshot (Super+Shift+S)\n  notifyd       the notification server\n  update        check for and build a new version now (Software Update)\n  restart-desktop  run a newly installed version without logging out\n\n  apps: scribe easel [files] browser [url] terminal [dir] [-e cmd] media [files] calculator notepad stickies puzzle keycaps clock launcher sysinfo about\n  panel <appearance|datetime|general|keyboard|mouse|monitors|sound|energy|startup|network|menu|controlstrip|defaultapps>\n",
        env!("CARGO_PKG_VERSION")
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // Also allow being called as neoos9-<part> through a symlink.
    let prog = std::path::Path::new(&args[0]).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let (cmd, rest): (String, Vec<String>) = match prog.strip_prefix("neoos9-") {
        Some(p) => (p.to_string(), args[1..].to_vec()),
        None => (args.get(1).cloned().unwrap_or_default(), args.get(2..).map(|a| a.to_vec()).unwrap_or_default()),
    };
    match cmd.as_str() {
        "session" => {
            // A newer build from Software Update, if there is one.
            updater::exec_newer(&["session".to_string()]);
            session::run()
        }
        "wm" => wm::run(),
        "menubar" => menubar::run(),
        "seeker" | "finder" => seeker::run(rest),
        "admin" => admin::run(rest),
        "choose" => portal::choose(rest),
        "portal" => portal::serve(),
        "notifyd" => notifyd::run(),
        "power" => catalog::power_main(rest),
        "update" => updater::update_now(rest),
        "login-theme" => login::run(rest),
        "plymouth-theme" => plymouth::run(rest),
        "login-theme-update" => updater::run_theme_dialog(updater::RootDialog::LoginTheme),
        "intel-tear-free" => updater::run_theme_dialog(updater::RootDialog::IntelTearFree),
        "boot-screen-setup" => updater::run_theme_dialog(updater::RootDialog::BootSetup),
        "boot-screen-update" => updater::run_theme_dialog(updater::RootDialog::BootUpdate),
        "export-art" => login::export_art(rest),
        "print" => printing::run_dialog(rest),
        "splash" => extensions::run_splash(),
        "connect" => servers::run(rest),
        "osd" => osd::run(rest),
        "restart-desktop" => session::restart_desktop(),
        "updater" => updater::run_daemon(),
        "screenshot" => screenshot::run(rest),
        "screenrec" => screenshot::run_record(rest),
        "scribe" => apps::scribe::run(rest),
        "easel" | "paint" => apps::easel::run(rest),
        "calculator" => apps::calculator::run(),
        "sherlock" => apps::sherlock::run(rest),
        "archive" => apps::archive::run(rest),
        "diskutil" => apps::diskutil::run(),
        "calendar" => apps::calendar::run(rest),
        "software" => apps::appstore::run(),
        "quickfind" => apps::quickfind::run(),
        "quicklook" => apps::quicklook::run(rest),
        "notepad" => apps::notepad::run(),
        "notifications" => apps::notecenter::run(),
        "clipboard" => clipboard::run(),
        "whatsnew" => apps::whatsnew::run(),
        "backup" => backup::run(),
        "stickies" => apps::stickies::run(),
        "terminal" => apps::terminal::run(rest),
        "media" | "player" => apps::media::run(rest),
        "browser" | "voyager" => apps::browser::run(rest),
        "puzzle" => apps::puzzle::run(),
        "keycaps" => apps::keycaps::run(),
        "clock" => apps::clock::run(),
        "launcher" => apps::launcher::run(),
        "sysinfo" => apps::about::run(true),
        "about" => apps::about::run(false),
        "panel" => panels::run(rest),
        "get-sounds" => {
            let dir = rest.first().map(std::path::PathBuf::from).unwrap_or_else(|| platinum::theme::data_dir().join("sounds/platinum"));
            match platinum::sound::download(&dir) {
                Ok(()) => println!("Platinum sounds installed in {}", dir.display()),
                Err(e) => {
                    eprintln!("neoos9: {e}");
                    std::process::exit(1);
                }
            }
        }
        "cursor-theme" => {
            let dir = rest.first().map(std::path::PathBuf::from).unwrap_or_else(|| platinum::theme::home().join(".local/share/icons/NeoOS9"));
            if let Err(e) = platinum::cursors::write_theme(&dir) {
                eprintln!("neoos9: {e}");
                std::process::exit(1);
            }
        }
        "open" => {
            for a in &rest {
                let p = std::path::Path::new(a);
                if p.is_dir() {
                    if !seeker::deliver(&[std::fs::canonicalize(p).unwrap_or(p.to_path_buf()).to_string_lossy().to_string()]) {
                        { let exe = neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or("neoos9".into()); let _ = neoui::xdg::spawn(&[exe, "seeker".into(), a.clone()], None); }
                    }
                } else {
                    neoui::xdg::open_file(p);
                }
            }
        }
        _ => usage(),
    }
}
