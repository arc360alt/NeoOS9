//! NeoOS's file chooser for every program.
//!
//! `neoos9 choose` shows the Open/Save dialog by itself and prints the
//! chosen paths. `neoos9 portal` is the xdg-desktop-portal backend
//! (org.freedesktop.impl.portal.FileChooser): GTK, Qt, Firefox, Chromium and
//! Electron programs that ask the portal for a file get that dialog.

use neoui::{App, Cx, FileOpts, WinId};
use std::collections::HashMap;
use std::path::PathBuf;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

pub const BUS_NAME: &str = "org.freedesktop.impl.portal.desktop.neoos9";

struct Choose {
    multiple: bool,
}

impl App for Choose {
    fn ui(&mut self, _ui: &mut neoui::Ui) {}
    fn file_result(&mut self, cx: &mut Cx, _tag: &str, path: Option<PathBuf>) {
        match path {
            Some(p) => {
                println!("{}", p.display());
                cx.quit();
            }
            None => {
                cx.quit();
                std::process::exit(1);
            }
        }
    }
    fn files_result(&mut self, cx: &mut Cx, tag: &str, paths: Vec<PathBuf>) {
        if !self.multiple || paths.is_empty() {
            return self.file_result(cx, tag, paths.into_iter().next());
        }
        for p in paths {
            println!("{}", p.display());
        }
        cx.quit();
    }
    fn close(&mut self, cx: &mut Cx, _win: WinId) {
        cx.quit();
    }
}

/// `neoos9 choose [--save NAME] [--folder] [--multiple] [--title T]
/// [--dir D] [--filter "Name|*.png;*.jpg"]…`: prints the chosen path(s),
/// one per line; exits 1 when cancelled.
pub fn choose(args: Vec<String>) {
    let mut o = FileOpts::default();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--save" => o.save = Some(it.next().unwrap_or_default()),
            "--folder" => o.folder = true,
            "--multiple" => o.multiple = true,
            "--title" => o.title = it.next().unwrap_or_default(),
            "--dir" => o.dir = it.next().map(PathBuf::from),
            "--filter" => {
                let f = it.next().unwrap_or_default();
                let (name, pats) = f.split_once('|').unwrap_or((f.as_str(), f.as_str()));
                o.filters.push((name.to_string(), pats.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()));
            }
            _ => {}
        }
    }
    if !o.filters.is_empty() && !o.filters.iter().any(|f| f.1.iter().any(|p| p == "*")) {
        o.filters.push(("All Files".into(), vec!["*".into()]));
    }
    let multiple = o.multiple;
    neoui::run("Choose", "NeoOS9-Chooser", platinum::icons::icon("folder", 32), move |cx| {
        cx.ask_files(None, "choose", o.clone());
        Choose { multiple }
    });
}

// ---- the portal --------------------------------------------------------------

pub fn mime_globs(m: &str) -> Vec<String> {
    let exts: &[&str] = match m {
        "image/*" => &["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "tif", "tiff", "avif", "heic", "ico"],
        "image/png" => &["png"],
        "image/jpeg" => &["jpg", "jpeg"],
        "image/gif" => &["gif"],
        "image/webp" => &["webp"],
        "image/svg+xml" => &["svg"],
        "audio/*" => &["mp3", "ogg", "oga", "flac", "wav", "m4a", "aac", "opus"],
        "video/*" => &["mp4", "mkv", "webm", "avi", "mov", "ogv"],
        "text/plain" => &["txt", "text", "log", "md"],
        "text/*" => &["txt", "md", "html", "css", "csv", "log", "xml"],
        "text/html" => &["html", "htm"],
        "text/csv" => &["csv"],
        "application/pdf" => &["pdf"],
        "application/json" => &["json"],
        "application/zip" => &["zip"],
        "application/x-tar" => &["tar"],
        _ => return vec![m.rsplit('/').next().map(|e| format!("*.{e}")).unwrap_or_else(|| "*".into())],
    };
    exts.iter().map(|e| format!("*.{e}")).collect()
}

fn bytes_value(v: &Value<'_>) -> Option<PathBuf> {
    let b: Vec<u8> = match v {
        Value::Array(a) => a.iter().filter_map(|x| u8::try_from(x).ok()).collect(),
        Value::Str(s) => s.as_bytes().to_vec(),
        _ => return None,
    };
    let b: Vec<u8> = b.into_iter().take_while(|&c| c != 0).collect();
    (!b.is_empty()).then(|| PathBuf::from(String::from_utf8_lossy(&b).to_string()))
}

/// What a portal request asks for.
#[derive(Default)]
struct Req {
    folder: Option<PathBuf>,
    file: Option<PathBuf>,
    name: String,
    multiple: bool,
    directory: bool,
    filters: Vec<(String, Vec<String>)>,
}

fn req(o: &HashMap<&str, Value<'_>>) -> Req {
    let b = |k: &str| o.get(k).and_then(|v| bool::try_from(v).ok()).unwrap_or(false);
    let mut filters = vec![];
    if let Some(Value::Array(list)) = o.get("filters") {
        for f in list.iter() {
            let Value::Structure(st) = f else { continue };
            let fields = st.fields();
            let name = fields.first().and_then(|v| <&str>::try_from(v).ok()).unwrap_or("Files").to_string();
            let mut globs = vec![];
            if let Some(Value::Array(pats)) = fields.get(1) {
                for p in pats.iter() {
                    let Value::Structure(ps) = p else { continue };
                    let pf = ps.fields();
                    let kind = pf.first().and_then(|v| u32::try_from(v).ok()).unwrap_or(0);
                    let pat = pf.get(1).and_then(|v| <&str>::try_from(v).ok()).unwrap_or("*").to_string();
                    if kind == 0 {
                        globs.push(pat);
                    } else {
                        globs.extend(mime_globs(&pat));
                    }
                }
            }
            filters.push((name, globs));
        }
    }
    Req {
        folder: o.get("current_folder").and_then(bytes_value),
        file: o.get("current_file").and_then(bytes_value),
        name: o.get("current_name").and_then(|v| <&str>::try_from(v).ok()).unwrap_or("").to_string(),
        multiple: b("multiple"),
        directory: b("directory"),
        filters,
    }
}

fn uri(p: &str) -> String {
    let mut s = String::from("file://");
    for b in p.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

async fn run_dialog(title: String, r: Req, save: bool) -> (u32, HashMap<String, OwnedValue>) {
    let mut args: Vec<String> = vec!["choose".into(), "--title".into(), title];
    if let Some(d) = &r.folder {
        args.extend(["--dir".into(), d.display().to_string()]);
    }
    if save {
        let name = r.file.as_ref().map(|f| f.display().to_string()).unwrap_or(r.name.clone());
        args.extend(["--save".into(), name]);
    } else {
        if r.directory {
            args.push("--folder".into());
        }
        if r.multiple {
            args.push("--multiple".into());
        }
    }
    for (n, g) in &r.filters {
        args.extend(["--filter".into(), format!("{n}|{}", g.join(";"))]);
    }
    let exe = neoui::xdg::current_exe().unwrap_or_else(|_| PathBuf::from("neoos9"));
    let child = std::process::Command::new(exe).args(&args).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn();
    let Ok(mut child) = child else { return (2, HashMap::new()) };
    // Wait without blocking the bus.
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => async_io::Timer::after(std::time::Duration::from_millis(100)).await,
            Err(_) => return (2, HashMap::new()),
        };
    };
    let mut out = String::new();
    if let Some(mut o) = child.stdout.take() {
        use std::io::Read;
        let _ = o.read_to_string(&mut out);
    }
    let paths: Vec<String> = out.lines().filter(|l| !l.is_empty()).map(uri).collect();
    if !status.success() || paths.is_empty() {
        return (1, HashMap::new());
    }
    let mut res = HashMap::new();
    if let Ok(v) = OwnedValue::try_from(Value::from(paths)) {
        res.insert("uris".to_string(), v);
    }
    (0, res)
}

struct Chooser;

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl Chooser {
    async fn open_file(&self, _handle: OwnedObjectPath, _app_id: &str, _parent_window: &str, title: &str, options: HashMap<&str, Value<'_>>) -> (u32, HashMap<String, OwnedValue>) {
        let r = req(&options);
        run_dialog(title.to_string(), r, false).await
    }
    async fn save_file(&self, _handle: OwnedObjectPath, _app_id: &str, _parent_window: &str, title: &str, options: HashMap<&str, Value<'_>>) -> (u32, HashMap<String, OwnedValue>) {
        let r = req(&options);
        run_dialog(title.to_string(), r, true).await
    }
    /// Several files: choose the folder they go in.
    async fn save_files(&self, _handle: OwnedObjectPath, _app_id: &str, _parent_window: &str, title: &str, options: HashMap<&str, Value<'_>>) -> (u32, HashMap<String, OwnedValue>) {
        let mut r = req(&options);
        r.directory = true;
        r.multiple = false;
        run_dialog(title.to_string(), r, false).await
    }
}

/// `neoos9 portal`: serve the FileChooser portal on the session bus.
pub fn serve() {
    let conn = zbus::blocking::connection::Builder::session()
        .and_then(|b| b.name(BUS_NAME))
        .and_then(|b| b.serve_at("/org/freedesktop/portal/desktop", Chooser))
        .and_then(|b| b.build());
    match conn {
        Ok(_c) => loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        },
        Err(e) => {
            eprintln!("neoos9 portal: {e}");
            std::process::exit(1);
        }
    }
}

/// Register the portal for this session: D-Bus activation and the
/// portal preference for the NeoOS9 desktop (left alone if you changed it).
pub fn setup() {
    let home = platinum::theme::home();
    let exe = neoui::xdg::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "neoos9".into());
    let svc = home.join(".local/share/dbus-1/services").join(format!("{BUS_NAME}.service"));
    let _ = std::fs::create_dir_all(svc.parent().unwrap());
    let _ = std::fs::write(&svc, format!("[D-BUS Service]\nName={BUS_NAME}\nExec={exe} portal\n"));
    let conf = home.join(".config/xdg-desktop-portal/neoos9-portals.conf");
    let ours = std::fs::read_to_string(&conf).map(|t| t.contains("# Written by NeoOS 9")).unwrap_or(true);
    if ours {
        let _ = std::fs::create_dir_all(conf.parent().unwrap());
        let _ = std::fs::write(&conf, "# Written by NeoOS 9 (remove this line to keep your changes)\n[preferred]\ndefault=gtk;kde;*\norg.freedesktop.impl.portal.FileChooser=neoos9\n");
    }
    // GTK 3 programs (and Firefox) use the portal only when asked to.
    if std::env::var_os("GTK_USE_PORTAL").is_none() && platinum::Settings::load().bool_or("own-file-chooser", true) {
        std::env::set_var("GTK_USE_PORTAL", "1");
    }
    let _ = std::process::Command::new("dbus-update-activation-environment").args(["DISPLAY", "XAUTHORITY", "XDG_CURRENT_DESKTOP", "GTK_USE_PORTAL", "SSH_AUTH_SOCK"].iter().filter(|v| std::env::var_os(v).is_some())).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
}
