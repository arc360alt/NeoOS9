//! Freedesktop integration: installed applications (.desktop files), icon
//! themes, launching programs and opening files.

use platinum::Image;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

pub fn data_dirs() -> Vec<PathBuf> {
    let mut v = vec![];
    let home = platinum::theme::home();
    v.push(std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share")));
    let sys = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    let sys = if sys.is_empty() { "/usr/local/share:/usr/share".to_string() } else { sys };
    for d in sys.split(':').filter(|s| !s.is_empty()) {
        v.push(PathBuf::from(d));
    }
    for extra in [home.join(".local/share/flatpak/exports/share"), PathBuf::from("/var/lib/flatpak/exports/share"), PathBuf::from("/var/lib/snapd/desktop"), PathBuf::from("/usr/share"), PathBuf::from("/usr/local/share")] {
        if !v.contains(&extra) {
            v.push(extra);
        }
    }
    v
}

#[derive(Clone, Debug, Default)]
pub struct DesktopEntry {
    pub id: String,
    pub path: PathBuf,
    pub name: String,
    pub generic_name: String,
    pub comment: String,
    pub exec: String,
    pub icon: String,
    pub categories: Vec<String>,
    pub terminal: bool,
    pub no_display: bool,
    pub hidden: bool,
    pub only_show_in: Vec<String>,
    pub not_show_in: Vec<String>,
    pub working_dir: Option<String>,
    pub startup_wm_class: Option<String>,
    pub mime_types: Vec<String>,
    pub keywords: Vec<String>,
}

fn locale_keys() -> Vec<String> {
    let lang = std::env::var("LC_ALL").or_else(|_| std::env::var("LC_MESSAGES")).or_else(|_| std::env::var("LANG")).unwrap_or_default();
    let lang = lang.split('.').next().unwrap_or("").to_string();
    let mut v = vec![];
    if !lang.is_empty() && lang != "C" && lang != "POSIX" {
        v.push(lang.clone());
        if let Some((l, _)) = lang.split_once('_') {
            v.push(l.to_string());
        }
    }
    v
}

impl DesktopEntry {
    pub fn parse(path: &Path, id: &str) -> Option<DesktopEntry> {
        let text = std::fs::read_to_string(path).ok()?;
        let mut e = DesktopEntry { id: id.to_string(), path: path.to_path_buf(), ..Default::default() };
        let mut in_main = false;
        let mut is_app = false;
        let locales = locale_keys();
        let mut localized: HashMap<String, (usize, String)> = HashMap::new();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                in_main = line == "[Desktop Entry]";
                continue;
            }
            if !in_main || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            if let Some((base, loc)) = k.split_once('[') {
                let loc = loc.trim_end_matches(']');
                if let Some(rank) = locales.iter().position(|l| l == loc) {
                    let entry = localized.entry(base.to_string()).or_insert((usize::MAX, String::new()));
                    if rank < entry.0 {
                        *entry = (rank, unescape(v));
                    }
                }
                continue;
            }
            let list = |v: &str| v.split(';').filter(|s| !s.is_empty()).map(|s| s.to_string()).collect::<Vec<_>>();
            match k {
                "Type" => is_app = v == "Application",
                "Name" => e.name = unescape(v),
                "GenericName" => e.generic_name = unescape(v),
                "Comment" => e.comment = unescape(v),
                "Exec" => e.exec = v.to_string(),
                "Icon" => e.icon = v.to_string(),
                "Categories" => e.categories = list(v),
                "Terminal" => e.terminal = v == "true",
                "NoDisplay" => e.no_display = v == "true",
                "Hidden" => e.hidden = v == "true",
                "OnlyShowIn" => e.only_show_in = list(v),
                "NotShowIn" => e.not_show_in = list(v),
                "Path" => e.working_dir = Some(v.to_string()).filter(|s| !s.is_empty()),
                "StartupWMClass" => e.startup_wm_class = Some(v.to_string()),
                "MimeType" => e.mime_types = list(v),
                "Keywords" => e.keywords = list(v),
                _ => {}
            }
        }
        for (k, (_, v)) in localized {
            match k.as_str() {
                "Name" => e.name = v,
                "GenericName" => e.generic_name = v,
                "Comment" => e.comment = v,
                _ => {}
            }
        }
        if !is_app || e.name.is_empty() {
            return None;
        }
        Some(e)
    }

    /// Whether this entry belongs in menus.
    pub fn visible(&self) -> bool {
        if self.no_display || self.hidden || self.exec.is_empty() {
            return false;
        }
        let de = ["NeoOS9", "NeoOS", "X-NeoOS9"];
        if !self.only_show_in.is_empty() && !self.only_show_in.iter().any(|d| de.contains(&d.as_str())) {
            return false;
        }
        if self.not_show_in.iter().any(|d| de.contains(&d.as_str())) {
            return false;
        }
        true
    }

    /// A Mac-style folder for this application.
    pub fn folder(&self) -> &'static str {
        let has = |c: &str| self.categories.iter().any(|x| x == c);
        if has("Game") {
            "Games"
        } else if has("Network") || has("WebBrowser") || has("Email") || has("Chat") || has("InstantMessaging") {
            "Internet"
        } else if has("Office") || has("WordProcessor") || has("Spreadsheet") || has("Presentation") {
            "Office"
        } else if has("Graphics") || has("Photography") {
            "Graphics"
        } else if has("AudioVideo") || has("Audio") || has("Video") || has("Music") {
            "Sound & Video"
        } else if has("Development") || has("IDE") {
            "Development"
        } else if has("Education") || has("Science") {
            "Education"
        } else if has("Settings") || has("System") || has("Monitor") || has("PackageManager") || has("TerminalEmulator") {
            "System"
        } else if has("Utility") || has("Accessories") || has("TextEditor") || has("FileManager") {
            "Utilities"
        } else {
            "Other"
        }
    }

    /// The program name of Exec (for matching running windows).
    pub fn exec_program(&self) -> String {
        let argv = split_exec(&self.exec);
        let mut it = argv.iter();
        let mut prog = it.next().cloned().unwrap_or_default();
        if prog == "env" {
            prog = it.find(|a| !a.contains('=')).cloned().unwrap_or_default();
        }
        Path::new(&prog).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or(prog)
    }

    /// Build argv from Exec with field codes expanded.
    pub fn argv(&self, files: &[PathBuf]) -> Vec<String> {
        let mut out = vec![];
        let mut used_files = false;
        for arg in split_exec(&self.exec) {
            match arg.as_str() {
                "%f" | "%u" => {
                    if let Some(f) = files.first() {
                        out.push(f.to_string_lossy().to_string());
                    }
                    used_files = true;
                }
                "%F" | "%U" => {
                    out.extend(files.iter().map(|f| f.to_string_lossy().to_string()));
                    used_files = true;
                }
                "%i" => {
                    if !self.icon.is_empty() {
                        out.push("--icon".into());
                        out.push(self.icon.clone());
                    }
                }
                "%c" => out.push(self.name.clone()),
                "%k" => out.push(self.path.to_string_lossy().to_string()),
                _ => {
                    let mut s = String::new();
                    let mut chars = arg.chars().peekable();
                    while let Some(c) = chars.next() {
                        if c == '%' {
                            match chars.next() {
                                Some('%') => s.push('%'),
                                Some('f') | Some('u') => {
                                    if let Some(f) = files.first() {
                                        s.push_str(&f.to_string_lossy());
                                    }
                                    used_files = true;
                                }
                                Some('c') => s.push_str(&self.name),
                                _ => {}
                            }
                        } else {
                            s.push(c);
                        }
                    }
                    if !s.is_empty() {
                        out.push(s);
                    }
                }
            }
        }
        let _ = used_files;
        out
    }

    pub fn launch(&self, files: &[PathBuf]) -> std::io::Result<()> {
        let mut argv = self.argv(files);
        if argv.is_empty() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "empty Exec"));
        }
        if self.terminal {
            let mut t = terminal_command();
            t.append(&mut argv);
            argv = t;
        }
        record_recent(&self.id);
        spawn(&argv, self.working_dir.as_deref())
    }

    pub fn icon_image(&self, size: i32) -> Option<Image> {
        find_icon(&self.icon, size)
    }
}

fn unescape(s: &str) -> String {
    s.replace("\\s", " ").replace("\\n", "\n").replace("\\t", "\t").replace("\\r", "").replace("\\\\", "\\")
}

/// Split an Exec line into arguments, honouring double quotes.
pub fn split_exec(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut in_q = false;
    let mut has = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                in_q = !in_q;
                has = true;
            }
            '\\' if in_q => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            ' ' | '\t' if !in_q => {
                if has || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            _ => cur.push(c),
        }
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Start a program detached from us (its own session, no zombie).
pub fn spawn(argv: &[String], dir: Option<&str>) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Some(d) = dir {
        cmd.current_dir(d);
    } else {
        cmd.current_dir(platinum::theme::home());
    }
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub fn spawn_shell(cmdline: &str) -> std::io::Result<()> {
    spawn(&["sh".into(), "-c".into(), cmdline.into()], None)
}

pub fn which(prog: &str) -> Option<PathBuf> {
    if prog.contains('/') {
        let p = PathBuf::from(prog);
        return p.exists().then_some(p);
    }
    std::env::var_os("PATH").and_then(|paths| std::env::split_paths(&paths).map(|d| d.join(prog)).find(|p| p.is_file()))
}

/// The user's terminal, for Terminal=true entries.
pub fn terminal_command() -> Vec<String> {
    let s = platinum::Settings::load();
    if let Some(t) = s.get("terminal").filter(|t| !t.is_empty()) {
        let mut v = split_exec(t);
        v.push("-e".into());
        return v;
    }
    for t in ["x-terminal-emulator", "alacritty", "kitty", "foot", "wezterm", "xfce4-terminal", "gnome-terminal", "konsole", "lxterminal", "urxvt", "st", "xterm"] {
        if which(t).is_some() {
            return match t {
                "gnome-terminal" => vec![t.into(), "--".into()],
                "wezterm" => vec![t.into(), "start".into(), "--".into()],
                "kitty" | "foot" => vec![t.into()],
                _ => vec![t.into(), "-e".into()],
            };
        }
    }
    vec!["xterm".into(), "-e".into()]
}

pub fn open_terminal() {
    let mut t = terminal_command();
    if t.last().map(|s| s == "-e" || s == "--").unwrap_or(false) {
        t.pop();
    }
    if t.first().map(|s| s == "wezterm").unwrap_or(false) {
        t.truncate(1);
    }
    let _ = spawn(&t, None);
}

// ---- application list ------------------------------------------------------

/// All installed applications, de-duplicated by desktop-file id (earlier
/// data dirs win, as the spec says), sorted by name.
pub fn applications() -> Vec<DesktopEntry> {
    let mut seen: HashMap<String, DesktopEntry> = HashMap::new();
    for dir in data_dirs() {
        let apps = dir.join("applications");
        scan_apps(&apps, &apps, &mut seen);
    }
    let mut v: Vec<DesktopEntry> = seen.into_values().filter(|e| e.visible()).collect();
    v.sort_by_key(|a| a.name.to_lowercase());
    v
}

fn scan_apps(base: &Path, dir: &Path, seen: &mut HashMap<String, DesktopEntry>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            scan_apps(base, &p, seen);
            continue;
        }
        if p.extension().and_then(|e| e.to_str()) != Some("desktop") {
            continue;
        }
        let rel = p.strip_prefix(base).unwrap_or(&p).to_string_lossy().replace('/', "-");
        if seen.contains_key(&rel) {
            continue;
        }
        if let Some(de) = DesktopEntry::parse(&p, &rel) {
            seen.insert(rel, de);
        }
    }
}

pub fn find_app(id: &str) -> Option<DesktopEntry> {
    for dir in data_dirs() {
        let p = dir.join("applications").join(id);
        if p.exists() {
            return DesktopEntry::parse(&p, id);
        }
    }
    None
}

// ---- recent applications ---------------------------------------------------

fn recent_path() -> PathBuf {
    platinum::theme::config_dir().join("recent-apps")
}

pub fn record_recent(id: &str) {
    let mut v = recent_apps();
    v.retain(|x| x != id);
    v.insert(0, id.to_string());
    v.truncate(10);
    let _ = std::fs::create_dir_all(platinum::theme::config_dir());
    let _ = std::fs::write(recent_path(), v.join("\n"));
}

pub fn recent_apps() -> Vec<String> {
    std::fs::read_to_string(recent_path()).map(|s| s.lines().filter(|l| !l.is_empty()).map(String::from).collect()).unwrap_or_default()
}

// ---- icons -----------------------------------------------------------------

struct IconIndex {
    /// name -> candidate files (size, path); size 0 = scalable.
    map: HashMap<String, Vec<(i32, PathBuf)>>,
}

fn icon_themes() -> Vec<String> {
    let s = platinum::Settings::load();
    let mut v = vec![];
    if let Some(t) = s.get("icon-theme").filter(|t| !t.is_empty()) {
        v.push(t.to_string());
    }
    // The GTK icon theme the user picked elsewhere.
    let gtk = platinum::theme::home().join(".config/gtk-3.0/settings.ini");
    if let Ok(text) = std::fs::read_to_string(gtk) {
        for l in text.lines() {
            if let Some(t) = l.strip_prefix("gtk-icon-theme-name") {
                let t = t.trim_start_matches([' ', '=']).trim().trim_matches('"');
                if !t.is_empty() {
                    v.push(t.to_string());
                }
            }
        }
    }
    for t in ["hicolor", "Adwaita", "breeze", "Papirus", "elementary", "gnome", "oxygen", "Tango", "HighContrast"] {
        if !v.iter().any(|x| x == t) {
            v.push(t.to_string());
        }
    }
    v
}

fn index() -> &'static IconIndex {
    static IDX: OnceLock<IconIndex> = OnceLock::new();
    IDX.get_or_init(|| {
        let mut map: HashMap<String, Vec<(i32, PathBuf)>> = HashMap::new();
        let mut bases = vec![platinum::theme::home().join(".icons")];
        bases.extend(data_dirs().into_iter().map(|d| d.join("icons")));
        let themes = icon_themes();
        for (rank, theme) in themes.iter().enumerate() {
            for base in &bases {
                let tdir = base.join(theme);
                let Ok(rd) = std::fs::read_dir(&tdir) else { continue };
                for size_dir in rd.flatten() {
                    let sname = size_dir.file_name().to_string_lossy().to_string();
                    let size = if sname.contains("scalable") || sname.contains("symbolic") {
                        if sname.contains("symbolic") {
                            continue;
                        }
                        0
                    } else {
                        sname.split(['x', '@']).next().and_then(|s| s.parse::<i32>().ok()).unwrap_or(-1)
                    };
                    if size < 0 {
                        continue;
                    }
                    for ctx in ["apps", "places", "devices", "mimetypes", "categories", "status", "actions", "legacy"] {
                        for sub in [size_dir.path().join(ctx), size_dir.path().join(ctx).join(&sname)] {
                            let Ok(files) = std::fs::read_dir(&sub) else { continue };
                            for f in files.flatten() {
                                let p = f.path();
                                let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                                if ext != "png" && ext != "svg" {
                                    continue;
                                }
                                if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                                    // Theme rank breaks ties: later themes add
                                    // only names earlier ones lack.
                                    let e = map.entry(stem.to_string()).or_default();
                                    if rank == 0 || e.iter().all(|(_, q)| !q.starts_with(base.join(&themes[0]))) {
                                        e.push((size, p));
                                    }
                                }
                            }
                        }
                    }
                    // Flat theme layouts (e.g. <theme>/apps/48/name.svg).
                    let _ = rank;
                }
            }
        }
        for d in data_dirs() {
            if let Ok(rd) = std::fs::read_dir(d.join("pixmaps")) {
                for f in rd.flatten() {
                    let p = f.path();
                    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                    if ext == "png" || ext == "svg" {
                        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                            map.entry(stem.to_string()).or_default().push((if ext == "svg" { 0 } else { 48 }, p));
                        }
                    }
                }
            }
        }
        IconIndex { map }
    })
}

/// Load a PNG or SVG file at the requested size.
pub fn load_icon_file(p: &Path, size: i32) -> Option<Image> {
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let img = if ext == "svg" || ext == "svgz" {
        render_svg(p, size)?
    } else {
        Image::load_png(p)?
    };
    if img.w == size && img.h == size {
        return Some(img);
    }
    // Keep aspect ratio inside a square.
    let scale = size as f32 / img.w.max(img.h) as f32;
    let (nw, nh) = (((img.w as f32 * scale).round() as i32).max(1), ((img.h as f32 * scale).round() as i32).max(1));
    let r = img.resized(nw, nh);
    let mut out = Image::new(size, size);
    let (ox, oy) = ((size - nw) / 2, (size - nh) / 2);
    for y in 0..nh {
        for x in 0..nw {
            out.px[((y + oy) * size + x + ox) as usize] = r.px[(y * nw + x) as usize];
        }
    }
    Some(out)
}

pub fn render_svg(p: &Path, size: i32) -> Option<Image> {
    let data = std::fs::read(p).ok()?;
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(&data, &opt).ok()?;
    let ts = tree.size();
    let scale = size as f32 / ts.width().max(ts.height());
    let mut pm = resvg::tiny_skia::Pixmap::new(size as u32, size as u32)?;
    let dx = (size as f32 - ts.width() * scale) / 2.0;
    let dy = (size as f32 - ts.height() * scale) / 2.0;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, dx, dy), &mut pm.as_mut());
    let mut img = Image::new(size, size);
    for (i, px) in pm.pixels().iter().enumerate() {
        let c = px.demultiply();
        img.px[i] = (c.alpha() as u32) << 24 | (c.red() as u32) << 16 | (c.green() as u32) << 8 | c.blue() as u32;
    }
    Some(img)
}

/// Find an icon by theme name or absolute path at a given size (cached).
pub fn find_icon(name: &str, size: i32) -> Option<Image> {
    if name.is_empty() {
        return None;
    }
    static CACHE: OnceLock<Mutex<HashMap<(String, i32), Option<Image>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (name.to_string(), size);
    if let Some(v) = cache.lock().unwrap().get(&key) {
        return v.clone();
    }
    let result = if name.starts_with('/') {
        load_icon_file(Path::new(name), size)
    } else {
        let stem = name.trim_end_matches(".png").trim_end_matches(".svg");
        index().map.get(stem).and_then(|cands| {
            // Prefer the smallest bitmap >= size, then scalable, then the
            // largest smaller one.
            let mut best: Option<&(i32, PathBuf)> = None;
            let score = |s: i32| -> i32 {
                if s == 0 {
                    1000
                } else if s >= size {
                    s - size
                } else {
                    2000 + (size - s)
                }
            };
            for c in cands {
                if best.map(|b| score(c.0) < score(b.0)).unwrap_or(true) {
                    best = Some(c);
                }
            }
            best.and_then(|(_, p)| load_icon_file(p, size))
        })
    };
    cache.lock().unwrap().insert(key, result.clone());
    result
}

// ---- opening files -----------------------------------------------------------

/// A coarse kind for a file, from its extension: (kind label, icon name).
pub fn file_kind(path: &Path) -> (&'static str, &'static str) {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "txt" | "md" | "rtf" | "log" | "ini" | "conf" | "cfg" | "csv" | "nfo" | "readme" => ("text document", "doc-text"),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tif" | "tiff" | "svg" | "ico" | "xcf" | "psd" | "heic" | "avif" => ("picture", "doc-image"),
        "mp3" | "wav" | "ogg" | "flac" | "aac" | "m4a" | "opus" | "aiff" | "mid" | "midi" => ("sound", "doc-audio"),
        "mp4" | "mkv" | "webm" | "avi" | "mov" | "wmv" | "m4v" | "mpg" | "mpeg" => ("movie", "doc-video"),
        "zip" | "tar" | "gz" | "bz2" | "xz" | "zst" | "7z" | "rar" | "tgz" | "deb" | "rpm" | "xbps" | "sit" | "hqx" => ("archive", "doc-archive"),
        "pdf" | "ps" | "epub" | "djvu" => ("PDF document", "doc-pdf"),
        "rs" | "c" | "h" | "cpp" | "hpp" | "py" | "js" | "ts" | "go" | "java" | "sh" | "html" | "css" | "json" | "toml" | "yaml" | "yml" | "xml" | "lua" | "rb" | "php" => ("source code", "doc-code"),
        "iso" | "img" | "dmg" => ("disk image", "disk-image"),
        "ttf" | "otf" | "pfont" => ("font", "font"),
        "desktop" => ("application", "application"),
        "appimage" => ("application", "application"),
        "doc" | "docx" | "odt" | "xls" | "xlsx" | "ods" | "ppt" | "pptx" | "odp" => ("office document", "doc-text"),
        _ => ("document", "document"),
    }
}

/// Open a file with the user's preferred application.
pub fn open_file(path: &Path) {
    if path.extension().and_then(|e| e.to_str()) == Some("desktop") {
        if let Some(e) = DesktopEntry::parse(path, &path.file_name().unwrap_or_default().to_string_lossy()) {
            let _ = e.launch(&[]);
            return;
        }
    }
    // Executables and AppImages run directly.
    if let Ok(md) = std::fs::metadata(path) {
        use std::os::unix::fs::PermissionsExt;
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if md.is_file() && md.permissions().mode() & 0o111 != 0 && (ext == "appimage" || ext.is_empty()) && is_binary(path) {
            let _ = spawn(&[path.to_string_lossy().to_string()], path.parent().and_then(|p| p.to_str()));
            return;
        }
    }
    // Text files open in Scribe, NeoOS's own editor, unless set otherwise.
    let (kind, _) = file_kind(path);
    let s = platinum::Settings::load();
    if (kind == "text document" || kind == "source code") && s.bool_or("open-text-in-scribe", true) {
        if let Ok(exe) = std::env::current_exe() {
            let _ = spawn(&[exe.to_string_lossy().to_string(), "scribe".into(), path.to_string_lossy().to_string()], None);
            return;
        }
    }
    for opener in ["xdg-open", "gio", "exo-open"] {
        if which(opener).is_some() {
            let mut argv = vec![opener.to_string()];
            if opener == "gio" {
                argv.push("open".into());
            }
            argv.push(path.to_string_lossy().to_string());
            let _ = spawn(&argv, None);
            return;
        }
    }
}

fn is_binary(p: &Path) -> bool {
    use std::io::Read;
    let mut buf = [0u8; 4];
    std::fs::File::open(p).and_then(|mut f| f.read_exact(&mut buf)).map(|_| &buf == b"\x7fELF" || &buf[..2] == b"#!").unwrap_or(false)
}

/// Open a URL in the default browser.
pub fn open_url(url: &str) {
    for opener in ["xdg-open", "gio"] {
        if which(opener).is_some() {
            let mut argv = vec![opener.to_string()];
            if opener == "gio" {
                argv.push("open".into());
            }
            argv.push(url.into());
            let _ = spawn(&argv, None);
            return;
        }
    }
}

/// Load a picture (PNG, JPEG or SVG) at its own size (SVGs at `svg_size`).
pub fn load_image(p: &Path, svg_size: i32) -> Option<Image> {
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" => Image::load_png(p),
        "jpg" | "jpeg" | "jpe" => {
            let f = std::fs::File::open(p).ok()?;
            let mut dec = jpeg_decoder::Decoder::new(std::io::BufReader::new(f));
            let px = dec.decode().ok()?;
            let info = dec.info()?;
            let (w, h) = (info.width as i32, info.height as i32);
            let mut img = Image::new(w, h);
            match info.pixel_format {
                jpeg_decoder::PixelFormat::RGB24 => {
                    for (i, c) in px.chunks_exact(3).enumerate().take((w * h) as usize) {
                        img.px[i] = platinum::rgb(c[0], c[1], c[2]);
                    }
                }
                jpeg_decoder::PixelFormat::L8 => {
                    for (i, &g) in px.iter().enumerate().take((w * h) as usize) {
                        img.px[i] = platinum::rgb(g, g, g);
                    }
                }
                jpeg_decoder::PixelFormat::L16 => {
                    for (i, c) in px.chunks_exact(2).enumerate().take((w * h) as usize) {
                        img.px[i] = platinum::rgb(c[0], c[0], c[0]);
                    }
                }
                jpeg_decoder::PixelFormat::CMYK32 => {
                    for (i, c) in px.chunks_exact(4).enumerate().take((w * h) as usize) {
                        let k = 255 - c[3] as u32;
                        let f = |v: u8| ((255 - v as u32) * k / 255) as u8;
                        img.px[i] = platinum::rgb(f(c[0]), f(c[1]), f(c[2]));
                    }
                }
            }
            Some(img)
        }
        "svg" | "svgz" => render_svg(p, svg_size),
        _ => Image::load_png(p),
    }
}

/// Local date and time for a Unix timestamp: "Sun, Dec 13, 2026, 4:05 PM".
pub fn format_timestamp(t: i64, twenty_four: bool) -> String {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let tt = t as libc::time_t;
    unsafe {
        libc::localtime_r(&tt, &mut tm);
    }
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let time = if twenty_four {
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    } else {
        let h = if tm.tm_hour % 12 == 0 { 12 } else { tm.tm_hour % 12 };
        format!("{}:{:02} {}", h, tm.tm_min, if tm.tm_hour < 12 { "AM" } else { "PM" })
    };
    format!("{}, {} {}, {}, {}", DAYS[(tm.tm_wday as usize) % 7], MONTHS[(tm.tm_mon as usize) % 12], tm.tm_mday, tm.tm_year + 1900, time)
}

/// Short date for list views: "12/13/26, 4:05 PM".
pub fn format_short_date(t: i64, twenty_four: bool) -> String {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let tt = t as libc::time_t;
    unsafe {
        libc::localtime_r(&tt, &mut tm);
    }
    let time = if twenty_four {
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    } else {
        let h = if tm.tm_hour % 12 == 0 { 12 } else { tm.tm_hour % 12 };
        format!("{}:{:02} {}", h, tm.tm_min, if tm.tm_hour < 12 { "AM" } else { "PM" })
    };
    format!("{}/{}/{:02}, {}", tm.tm_mon + 1, tm.tm_mday, (tm.tm_year + 1900) % 100, time)
}

/// "1.2 MB", Finder style ("zero K" for empty files).
pub fn format_size(b: u64) -> String {
    if b == 0 {
        return "zero K".into();
    }
    let k = b as f64 / 1024.0;
    if k < 1000.0 {
        return format!("{} K", k.ceil() as u64);
    }
    let m = k / 1024.0;
    if m < 1000.0 {
        return format!("{:.1} MB", m);
    }
    let g = m / 1024.0;
    if g < 1000.0 {
        return format!("{:.1} GB", g);
    }
    format!("{:.2} TB", g / 1024.0)
}
