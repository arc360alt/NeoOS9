//! Voyager: a web browser in the style of the late-90s browsers (big
//! toolbar buttons, a Location bar, the animated logo box and a status bar).
//!
//! The window and its controls are NeoOS's own; the page is a WebKitGTK view
//! running in a helper process (`neoos9-webview`, crates/neoweb) that docks
//! into a child window here over XEmbed. Commands go to it on stdin and
//! news comes back on stdout, one line each.

use super::{common_menu, read_state, write_state};
use neoui::{App, Cx, Key, Menu, MenuItem, TextBuf, Ui, WinId, WindowSpec};
use platinum::widgets as pw;
use platinum::{font, gray, icons, rgb, Canvas, Color, Rect, BLACK, WHITE};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

#[path = "browser_ext.rs"]
mod ext;
use ext::ExtRt;

const NAME: &str = "Voyager";
const TB_H: i32 = 50;
const LOC_H: i32 = 30;
const TOP: i32 = TB_H + LOC_H + 2;
const STAT_H: i32 = 18;
const BTN_W: i32 = 52;
const HOME: &str = "https://search.neokit.org/";
/// Search engines: name, query prefix, front page.
const ENGINES: &[(&str, &str, &str)] = &[
    ("NeoKit Search", "https://search.neokit.org/search?q=", "https://search.neokit.org/"),
    ("DuckDuckGo", "https://duckduckgo.com/?q=", "https://duckduckgo.com/"),
    ("Google", "https://www.google.com/search?q=", "https://www.google.com/"),
    ("Bing", "https://www.bing.com/search?q=", "https://www.bing.com/"),
    ("Startpage", "https://www.startpage.com/do/search?q=", "https://www.startpage.com/"),
    ("Ecosia", "https://www.ecosia.org/search?q=", "https://www.ecosia.org/"),
];
static ENGINE: Mutex<usize> = Mutex::new(0);

fn engine() -> (&'static str, &'static str, &'static str) {
    ENGINES[*ENGINE.lock().unwrap() % ENGINES.len()]
}

fn web_dir() -> PathBuf {
    platinum::theme::home().join(".local/share/neoos9/web")
}

fn ext_dir() -> PathBuf {
    web_dir().join("extensions")
}

fn dl_dir(cx: &Cx) -> PathBuf {
    let d = cx.settings.str_or("browser-downloads", "");
    if !d.is_empty() && std::path::Path::new(d).is_dir() {
        return d.into();
    }
    let h = platinum::theme::home();
    let d = h.join("Downloads");
    if d.is_dir() {
        d
    } else {
        h
    }
}

/// Installed extensions: (folder name, display name, version, enabled).
fn extensions() -> Vec<(String, String, String, bool)> {
    let mut v = vec![];
    if let Ok(rd) = std::fs::read_dir(ext_dir()) {
        for e in rd.flatten() {
            let d = e.path();
            let Ok(m) = std::fs::read_to_string(d.join("manifest.json")) else { continue };
            let j: serde_json::Value = serde_json::from_str(m.trim_start_matches('\u{feff}')).unwrap_or_default();
            let folder = e.file_name().to_string_lossy().to_string();
            let name = ext_name(&d, &j, &folder);
            let scripts = j["content_scripts"].as_array().map(|a| !a.is_empty()).unwrap_or(false);
            let _ = scripts;
            let ver = j["version"].as_str().unwrap_or("").to_string();
            v.push((folder, name, ver, !d.join(".disabled").exists()));
        }
    }
    v.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
    v
}

/// An extension's name, with __MSG_x__ looked up in its _locales.
fn ext_name(dir: &std::path::Path, j: &serde_json::Value, folder: &str) -> String {
    let name = j["name"].as_str().unwrap_or(folder).to_string();
    let Some(key) = name.strip_prefix("__MSG_").and_then(|k| k.strip_suffix("__")) else { return name };
    let loc = j["default_locale"].as_str().unwrap_or("en");
    for l in [loc, "en", "en_US"] {
        if let Some(m) = std::fs::read_to_string(dir.join("_locales").join(l).join("messages.json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(t.trim_start_matches('\u{feff}')).ok()) {
            if let Some(obj) = m.as_object() {
                if let Some((_, v)) = obj.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
                    if let Some(t) = v["message"].as_str() {
                        return t.to_string();
                    }
                }
            }
        }
    }
    folder.to_string()
}

/// An enabled extension's toolbar button.
struct ExtButton {
    id: String,
    name: String,
    icon: Option<platinum::Image>,
    popup: Option<PathBuf>,
    options: Option<PathBuf>,
}

fn ext_buttons() -> Vec<ExtButton> {
    let mut v = vec![];
    let Ok(rd) = std::fs::read_dir(ext_dir()) else { return v };
    let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|d| !d.join(".disabled").exists()).collect();
    dirs.sort();
    for d in dirs {
        let Some(j) = std::fs::read_to_string(d.join("manifest.json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(t.trim_start_matches('\u{feff}')).ok()) else { continue };
        let folder = d.file_name().unwrap().to_string_lossy().to_string();
        let action = if j["action"].is_object() { &j["action"] } else if j["browser_action"].is_object() { &j["browser_action"] } else { &j["page_action"] };
        // Icon: the action's, else the extension's; the size nearest 32.
        let mut icon = None;
        for src in [&action["default_icon"], &j["icons"]] {
            let path = if let Some(p) = src.as_str() {
                Some(p.to_string())
            } else if let Some(o) = src.as_object() {
                let mut best: Option<(i32, String)> = None;
                for (k, val) in o {
                    let (Ok(n), Some(p)) = (k.parse::<i32>(), val.as_str()) else { continue };
                    let score = (n - 32).abs();
                    if best.as_ref().map(|b| score < b.0).unwrap_or(true) {
                        best = Some((score, p.to_string()));
                    }
                }
                best.map(|b| b.1)
            } else {
                None
            };
            if let Some(img) = path.and_then(|p| platinum::Image::load_png(&d.join(p.trim_start_matches('/')))) {
                icon = Some(img.resized(16, 16));
                break;
            }
        }
        let page = |p: Option<&str>| p.filter(|s| !s.is_empty()).map(|p| d.join(p.trim_start_matches('/'))).filter(|p| p.is_file());
        v.push(ExtButton {
            id: folder.clone(),
            name: ext_name(&d, &j, &folder),
            icon,
            popup: page(action["default_popup"].as_str()),
            options: page(j["options_ui"]["page"].as_str().or(j["options_page"].as_str())),
        });
    }
    v
}

/// An extension file's chrome-extension:// address.
fn ext_url(p: &std::path::Path) -> String {
    match p.strip_prefix(ext_dir()) {
        Ok(r) => format!("chrome-extension://{}", r.display()),
        Err(_) => format!("file://{}", p.display()),
    }
}

/// The extension ID if this is a Chrome Web Store extension page.
fn webstore_id(url: &str) -> Option<String> {
    let u = url.split(['?', '#']).next()?;
    let rest = u.strip_prefix("https://chromewebstore.google.com/detail/").or_else(|| u.strip_prefix("https://chrome.google.com/webstore/detail/"))?;
    rest.split('/').find(|s| s.len() == 32 && s.chars().all(|c| ('a'..='p').contains(&c))).map(String::from)
}

/// Download a Web Store extension and install it (blocking).
fn install_from_store(id: &str) -> Result<String, String> {
    let tmp = std::env::temp_dir().join(format!("neoos9-crx-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);
    let file = tmp.join(format!("{id}.crx"));
    let url = format!("https://clients2.google.com/service/update2/crx?response=redirect&prodversion=131.0.0.0&acceptformat=crx2,crx3&x=id%3D{id}%26uc");
    let ok = Command::new("curl").args(["-fsSL", "-o"]).arg(&file).arg(&url).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
    let r = if !ok || !file.is_file() {
        Err("The extension couldn't be downloaded from the Chrome Web Store (needs curl and a connection).".into())
    } else {
        install_extension(&file)
    };
    let _ = std::fs::remove_dir_all(&tmp);
    r
}

/// Install an extension from an unpacked folder or a .crx/.zip file.
fn install_extension(src: &std::path::Path) -> Result<String, String> {
    let base = src.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "extension".into());
    let base: String = base.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' }).collect();
    let _ = std::fs::create_dir_all(ext_dir());
    let mut dest = ext_dir().join(&base);
    let mut n = 2;
    while dest.exists() {
        dest = ext_dir().join(format!("{base}-{n}"));
        n += 1;
    }
    if src.is_dir() {
        if !src.join("manifest.json").is_file() {
            return Err("That folder doesn't contain a manifest.json, so it isn't an unpacked extension.".into());
        }
        let ok = Command::new("cp").arg("-r").arg(src).arg(&dest).status().map(|s| s.success()).unwrap_or(false);
        if !ok {
            return Err("The extension couldn't be copied.".into());
        }
    } else {
        // .crx files are zip archives with a header; unzip skips it.
        let _ = std::fs::create_dir_all(&dest);
        let r = Command::new("unzip").arg("-qq").arg("-o").arg(src).arg("-d").arg(&dest).stdout(Stdio::null()).stderr(Stdio::null()).status();
        if r.is_err() {
            let _ = std::fs::remove_dir_all(&dest);
            return Err("Installing needs the unzip command.".into());
        }
        if !dest.join("manifest.json").is_file() {
            let _ = std::fs::remove_dir_all(&dest);
            return Err("That file isn't a Chrome extension (.crx or .zip with a manifest.json).".into());
        }
    }
    Ok(dest.file_name().unwrap().to_string_lossy().to_string())
}

#[derive(Clone, Copy, PartialEq)]
enum DlState {
    Running,
    Done,
    Failed,
    Cancelled,
}

struct Download {
    win: WinId,
    id: u32,
    path: PathBuf,
    url: String,
    frac: f32,
    bytes: u64,
    total: u64,
    state: DlState,
    msg: String,
}

fn size_str(b: u64) -> String {
    let f = b as f64;
    if f >= 1e9 {
        format!("{:.1} GB", f / 1e9)
    } else if f >= 1e6 {
        format!("{:.1} MB", f / 1e6)
    } else if f >= 1e3 {
        format!("{:.0} KB", f / 1e3)
    } else {
        format!("{b} bytes")
    }
}

struct Prefs {
    win: WinId,
    home: TextBuf,
    msg: String,
}

// XEmbed messages.
const XEMBED_EMBEDDED_NOTIFY: u32 = 0;
const XEMBED_WINDOW_ACTIVATE: u32 = 1;
const XEMBED_WINDOW_DEACTIVATE: u32 = 2;
const XEMBED_REQUEST_FOCUS: u32 = 3;
const XEMBED_FOCUS_IN: u32 = 4;
const XEMBED_FOCUS_OUT: u32 = 5;

/// ⌘-keys that stay with the browser while the page has the keyboard (the
/// rest, like ⌘C and ⌘V, go to the page).
const OWN_KEYS: &[char] = &['n', 'l', 'o', 'w', 'p', 'q', 'r', '.', '=', '+', '-', '0', 'u', '[', ']', 'd', 'f', 'g', 'h', ',', 'j'];

#[derive(Default)]
struct Shared {
    lines: Vec<String>,
    exited: bool,
}

struct Page {
    win: WinId,
    socket: u32,
    plug: Option<u32>,
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    shared: Arc<Mutex<Shared>>,
    waker: neoui::Waker,
    url: TextBuf,
    title: String,
    progress: f32,
    loading: bool,
    back: bool,
    fwd: bool,
    hover: String,
    status: String,
    secure: bool,
    /// The page has the keyboard (instead of the Location field).
    web_focus: bool,
    active_sent: Option<bool>,
    focus_sent: Option<bool>,
    sock_rect: Rect,
    zoom: f64,
    anim: u32,
    find: String,
    missing: bool,
    /// Put the keyboard in the Location field on the next draw.
    focus_loc: bool,
    /// The page was clicked: take the focus away from the address field.
    blur_loc: bool,
}

pub struct Browser {
    pages: Vec<Page>,
    history: Vec<(String, String)>,
    xembed: u32,
    prefs: Option<Prefs>,
    dl_win: Option<WinId>,
    downloads: Vec<Download>,
    dl_scroll: i32,
    ext_cache: Option<Vec<ExtButton>>,
    ext: ExtRt,
    /// action.openPopup: show this extension's menu at the next draw.
    want_popup: Option<String>,
    /// A Web Store install in progress: (window, result when done).
    store: Arc<Mutex<Option<(WinId, Option<Result<String, String>>)>>>,
}

fn helper() -> Option<PathBuf> {
    let here = neoui::xdg::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("neoos9-webview")));
    if let Some(h) = here.filter(|p| p.is_file()) {
        return Some(h);
    }
    neoui::xdg::which("neoos9-webview")
}

/// What was typed into the Location field, as an address.
pub fn to_url(s: &str) -> String {
    let s = s.trim();
    if s.is_empty() {
        return "about:blank".into();
    }
    let lower = s.to_lowercase();
    if ["http://", "https://", "file://", "chrome-extension://", "about:", "view-source:", "data:", "ftp://"].iter().any(|p| lower.starts_with(p)) {
        return s.to_string();
    }
    if s.starts_with('/') || s.starts_with('~') {
        let p = if let Some(r) = s.strip_prefix("~/") { platinum::theme::home().join(r) } else { PathBuf::from(s) };
        return format!("file://{}", p.display());
    }
    let hostish = !s.contains(' ') && (s.contains('.') || s.starts_with("localhost")) && !s.ends_with('.');
    if hostish {
        return format!("https://{s}");
    }
    let q: String = s
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b' ' => "+".into(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    format!("{}{q}", engine().1)
}

fn home_page(cx: &Cx) -> String {
    cx.settings.str_or("browser-home", HOME).to_string()
}

fn set_engine(cx: &Cx) {
    let n = cx.settings.str_or("browser-search", "NeoKit Search");
    *ENGINE.lock().unwrap() = ENGINES.iter().position(|e| e.0 == n).unwrap_or(0);
}

fn bookmarks() -> Vec<(String, String)> {
    read_state("browser-bookmarks")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(t, u)| (t.to_string(), u.to_string()))
        .collect()
}

fn save_bookmarks(b: &[(String, String)]) {
    write_state("browser-bookmarks", &b.iter().map(|(t, u)| format!("{t}\t{u}")).collect::<Vec<_>>().join("\n"));
}

pub fn run(args: Vec<String>) {
    let icon = icons::icon("internet-location", 32).or_else(|| icons::icon("channel-internet", 32));
    neoui::run(NAME, "NeoOS9-Voyager", icon, move |cx| {
        let xembed = cx.x.conn.intern_atom(false, b"_XEMBED").ok().and_then(|c| c.reply().ok()).map(|r| r.atom).unwrap_or(0);
        set_engine(cx);
        let mut b = Browser { pages: vec![], history: vec![], xembed, prefs: None, dl_win: None, downloads: vec![], dl_scroll: 0, ext_cache: None, store: Default::default(), ext: ExtRt::new(), want_popup: None };
        let urls: Vec<String> = args.iter().filter(|a| !a.starts_with("--")).map(|a| if std::path::Path::new(a).exists() { format!("file://{}", std::fs::canonicalize(a).unwrap_or(PathBuf::from(a)).display()) } else { to_url(a) }).collect();
        if urls.is_empty() {
            let h = home_page(cx);
            b.open(cx, &h);
        }
        for u in urls {
            b.open(cx, &u);
        }
        let wk = b.pages.first().map(|p| p.waker.clone());
        b.ext.start_host(wk);
        cx.set_timer(100);
        b
    });
}

// ---- drawing ------------------------------------------------------------------

/// Fill a polygon (even-odd scanlines).
fn fill_poly(c: &mut Canvas, ox: i32, oy: i32, pts: &[(i32, i32)], col: Color) {
    let (y0, y1) = (pts.iter().map(|p| p.1).min().unwrap_or(0), pts.iter().map(|p| p.1).max().unwrap_or(0));
    for y in y0..=y1 {
        let fy = y as f32 + 0.5;
        let mut xs = vec![];
        for i in 0..pts.len() {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            let (ay, by) = (a.1 as f32, b.1 as f32);
            if (ay <= fy && by > fy) || (by <= fy && ay > fy) {
                xs.push(a.0 as f32 + (fy - ay) / (by - ay) * (b.0 - a.0) as f32);
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        for p in xs.chunks(2) {
            if let [a, b] = p {
                c.hline(ox + a.round() as i32, ox + b.round() as i32 - 1, oy + y, col);
            }
        }
    }
}

fn outline_poly(c: &mut Canvas, ox: i32, oy: i32, pts: &[(i32, i32)], col: Color) {
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        c.line(ox + a.0, oy + a.1, ox + b.0, oy + b.1, col);
    }
}

fn shape(c: &mut Canvas, x: i32, y: i32, pts: &[(i32, i32)], fill: Color, line: Color) {
    fill_poly(c, x, y, pts, fill);
    outline_poly(c, x, y, pts, line);
}

/// The toolbar pictures, 24×24, in colour (grey when disabled).
fn paint_icon(c: &mut Canvas, kind: &str, x: i32, y: i32, on: bool) {
    let k = |col: Color| if on { col } else { gray(0xA) };
    let line = if on { BLACK } else { gray(7) };
    match kind {
        "back" | "forward" => {
            let mut p = vec![(1, 12), (11, 2), (11, 7), (22, 7), (22, 17), (11, 17), (11, 22)];
            if kind == "forward" {
                p = p.into_iter().map(|(px, py)| (23 - px, py)).collect();
            }
            shape(c, x, y, &p, k(rgb(0x3C, 0xA0, 0x46)), line);
            // A highlight along the top.
            let hl = if kind == "back" { (12, 8, 21) } else { (2, 8, 11) };
            c.hline(x + hl.0, x + hl.2, y + hl.1, if on { rgb(0x9C, 0xE0, 0x9C) } else { gray(0xC) });
        }
        "reload" => {
            let blue = k(rgb(0x2E, 0x6C, 0xC8));
            c.fill_ellipse(Rect::new(x + 2, y + 2, 20, 20), line);
            c.fill_ellipse(Rect::new(x + 3, y + 3, 18, 18), blue);
            c.fill_ellipse(Rect::new(x + 7, y + 7, 10, 10), line);
            c.fill_ellipse(Rect::new(x + 8, y + 8, 8, 8), gray(0xD));
            // Gap and arrowhead at the top right.
            c.fill(Rect::new(x + 13, y + 1, 10, 9), gray(0xD));
            shape(c, x, y, &[(11, 0), (18, 5), (11, 10)], blue, line);
        }
        "home" => {
            shape(c, x, y, &[(4, 11), (4, 22), (20, 22), (20, 11)], k(rgb(0xF0, 0xD8, 0x90)), line);
            shape(c, x, y, &[(0, 12), (12, 1), (24, 12)], k(rgb(0xC8, 0x30, 0x30)), line);
            c.fill(Rect::new(x + 10, y + 15, 5, 7), k(rgb(0x80, 0x50, 0x20)));
            c.outline(Rect::new(x + 10, y + 15, 5, 7), line);
            c.fill(Rect::new(x + 16, y + 3, 3, 5), k(rgb(0x80, 0x30, 0x30)));
        }
        "search" => {
            c.fill_ellipse(Rect::new(x + 1, y + 1, 15, 15), line);
            c.fill_ellipse(Rect::new(x + 3, y + 3, 11, 11), k(rgb(0xC8, 0xE4, 0xFF)));
            c.put(x + 6, y + 6, WHITE);
            c.put(x + 7, y + 5, WHITE);
            for d in 0..3 {
                c.line(x + 13 + d, y + 15, x + 21 + d, y + 23, k(rgb(0x70, 0x48, 0x20)));
            }
        }
        "print" => {
            c.fill(Rect::new(x + 6, y + 1, 12, 9), WHITE);
            c.outline(Rect::new(x + 6, y + 1, 12, 9), line);
            c.fill(Rect::new(x + 1, y + 9, 22, 9), k(gray(9)));
            c.outline(Rect::new(x + 1, y + 9, 22, 9), line);
            c.fill(Rect::new(x + 5, y + 15, 14, 8), WHITE);
            c.outline(Rect::new(x + 5, y + 15, 14, 8), line);
            c.hline(x + 7, x + 16, y + 18, gray(8));
            c.hline(x + 7, x + 14, y + 20, gray(8));
            c.put(x + 19, y + 12, k(rgb(0x30, 0xC0, 0x30)));
        }
        "stop" => {
            let p = [(7, 1), (16, 1), (22, 7), (22, 16), (16, 22), (7, 22), (1, 16), (1, 7)];
            shape(c, x, y, &p, k(rgb(0xD0, 0x20, 0x20)), line);
            if on {
                c.hline(x + 6, x + 17, y + 11, WHITE);
                c.hline(x + 6, x + 17, y + 12, WHITE);
            }
        }
        _ => {}
    }
}

/// The animated logo box: stars drifting by while a page loads.
fn paint_throbber(c: &mut Canvas, r: Rect, loading: bool, anim: u32) {
    pw::sunken(c, r, gray(0xD));
    let inner = r.inset(2);
    for yy in 0..inner.h {
        let t = yy * 255 / inner.h.max(1);
        c.hline(inner.x, inner.right() - 1, inner.y + yy, rgb((0x08 + t / 10) as u8, (0x10 + t / 8) as u8, (0x40 + t / 3) as u8));
    }
    // Stars: fixed ones always, moving ones while loading.
    let mut seed = 7u32;
    let mut rnd = || {
        seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
        (seed >> 16) & 0x7FFF
    };
    for i in 0..14 {
        let sx = inner.x + (rnd() as i32 % inner.w);
        let sy = inner.y + (rnd() as i32 % inner.h);
        let tw = loading && (anim + i) % 5 == 0;
        c.put(sx, sy, if tw { WHITE } else { gray(0xA) });
    }
    let logo = icons::logo(32);
    c.image(&logo, inner.x + (inner.w - 32) / 2, inner.y + (inner.h - 32) / 2);
    if loading {
        // A comet across the box.
        let span = inner.w + inner.h + 20;
        let p = (anim as i32 * 4) % span - 10;
        for t in 0..10 {
            let (cx, cy) = (inner.x + p - t, inner.y + inner.h - (p - t) * inner.h / inner.w.max(1) - 4);
            if inner.contains(cx, cy) {
                let v = 255 - t * 22;
                c.put(cx, cy, rgb(v as u8, v as u8, (v / 2 + 120).min(255) as u8));
            }
        }
    }
}

fn paint_lock(c: &mut Canvas, x: i32, y: i32, secure: bool) {
    let body = if secure { rgb(0xE0, 0xB0, 0x30) } else { gray(0xA) };
    let line = if secure { BLACK } else { gray(7) };
    // Shackle (open when not secure).
    let sx = if secure { x + 2 } else { x + 5 };
    c.vline(sx, y + 1, y + 6, line);
    c.vline(sx + 6, if secure { y + 1 } else { y - 1 }, y + 6, line);
    c.hline(sx + 1, sx + 5, if secure { y } else { y - 2 }, line);
    c.fill(Rect::new(x, y + 6, 11, 7), body);
    c.outline(Rect::new(x, y + 6, 11, 7), line);
}

impl Browser {
    fn idx(&self, win: WinId) -> Option<usize> {
        self.pages.iter().position(|p| p.win == win)
    }

    fn open(&mut self, cx: &mut Cx, url: &str) {
        let n = self.pages.len() as i32;
        let (sw, sh) = cx.x.screen_size();
        let (sw, sh) = (sw / cx.scale, sh / cx.scale);
        let (w, h) = ((sw - 120).clamp(600, 1100), (sh - 110).clamp(400, 860));
        let win = cx.open_window(WindowSpec::new(NAME, w, h).min(420, 260).at(40 + n * 24, 34 + n * 24));
        // The socket the page docks into.
        let x = cx.x.clone();
        let s = cx.scale;
        let sock = x.conn.generate_id().unwrap_or(0);
        let r = Rect::new(0, TOP, w, (h - TOP - STAT_H).max(1));
        let _ = x.conn.create_window(
            x.depth,
            sock,
            win,
            (r.x * s) as i16,
            (r.y * s) as i16,
            (r.w * s).max(1) as u16,
            (r.h * s).max(1) as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            x.visual,
            &CreateWindowAux::new().background_pixel(0xFFFFFF).event_mask(EventMask::SUBSTRUCTURE_NOTIFY | EventMask::STRUCTURE_NOTIFY),
        );
        let _ = x.conn.map_window(sock);
        x.flush();

        let shared = Arc::new(Mutex::new(Shared::default()));
        let waker = cx.waker(win);
        let mut page = Page {
            win,
            socket: sock,
            plug: None,
            child: None,
            stdin: None,
            shared: shared.clone(),
            waker: waker.clone(),
            url: TextBuf::new(url),
            title: String::new(),
            progress: 0.0,
            loading: true,
            back: false,
            fwd: false,
            hover: String::new(),
            status: String::new(),
            secure: false,
            web_focus: false,
            active_sent: None,
            focus_sent: None,
            sock_rect: r,
            zoom: 1.0,
            anim: 0,
            find: String::new(),
            missing: false,
            focus_loc: false,
            blur_loc: false,
        };
        match helper() {
            Some(h) => {
                let child = Command::new(h).args([sock.to_string(), url.to_string()]).env("GDK_BACKEND", "x11").env("NEOOS9_DL_DIR", dl_dir(cx)).env("NEOOS9_JS", if cx.settings.bool_or("browser-js", true) { "1" } else { "0" }).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
                match child {
                    Ok(mut c) => {
                        page.stdin = c.stdin.take();
                        if let Some(out) = c.stdout.take() {
                            std::thread::spawn(move || {
                                for line in std::io::BufReader::new(out).lines() {
                                    let Ok(l) = line else { break };
                                    shared.lock().unwrap().lines.push(l);
                                    waker.wake();
                                }
                                shared.lock().unwrap().exited = true;
                                waker.wake();
                            });
                        }
                        page.child = Some(c);
                    }
                    Err(_) => page.missing = true,
                }
            }
            None => page.missing = true,
        }
        if page.missing {
            page.loading = false;
        }
        self.pages.push(page);
        let w = win;
        self.ext_event("tabs.onCreated", serde_json::json!([self.tab_info(w)]));
        self.ext_event("windows.onCreated", serde_json::json!([{"id": w, "focused": true, "type": "normal", "state": "normal", "incognito": false}]));
    }

    fn send(&mut self, win: WinId, cmd: &str) {
        if let Some(i) = self.idx(win) {
            if let Some(s) = self.pages[i].stdin.as_mut() {
                let _ = writeln!(s, "{cmd}");
                let _ = s.flush();
            }
        }
    }

    fn go(&mut self, win: WinId, url: &str) {
        let u = to_url(url);
        if let Some(i) = self.idx(win) {
            self.pages[i].url = TextBuf::new(&u);
            self.pages[i].web_focus = true;
        }
        self.send(win, &format!("load {u}"));
    }

    fn xembed_msg(&self, cx: &Cx, plug: u32, msg: u32, detail: u32) {
        let ev = ClientMessageEvent::new(32, plug, self.xembed, [x11rb::CURRENT_TIME, msg, detail, 0, 0]);
        let _ = cx.x.conn.send_event(false, plug, EventMask::NO_EVENT, ev);
        cx.x.flush();
    }

    fn close_page(&mut self, cx: &mut Cx, win: WinId) {
        if let Some(i) = self.idx(win) {
            let mut p = self.pages.remove(i);
            if let Some(mut s) = p.stdin.take() {
                let _ = writeln!(s, "quit");
            }
            if let Some(mut c) = p.child.take() {
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(400));
                    let _ = c.kill();
                    let _ = c.wait();
                });
            }
        }
        cx.close(win);
        self.ext_tab_closed(win);
        if self.pages.is_empty() {
            self.ext.stop_host();
            cx.quit();
        }
    }

    /// Handle the helper's news for page i.
    fn drain(&mut self, cx: &mut Cx, i: usize) {
        let (lines, exited) = {
            let mut g = self.pages[i].shared.lock().unwrap();
            (std::mem::take(&mut g.lines), g.exited)
        };
        let win = self.pages[i].win;
        let mut newwins = vec![];
        let mut dls = vec![];
        let mut choose: Option<String> = None;
        let mut ext_msgs: Vec<serde_json::Value> = vec![];
        let mut ext_evs: Vec<(&str, serde_json::Value)> = vec![];
        for l in lines {
            let (k, v) = l.split_once(' ').unwrap_or((l.as_str(), ""));
            let p = &mut self.pages[i];
            match k {
                "plug" => {
                    if let Ok(id) = v.trim().parse::<u32>() {
                        p.plug = Some(id);
                        let r = p.sock_rect;
                        let s = cx.scale;
                        let x = &cx.x;
                        let _ = x.conn.reparent_window(id, p.socket, 0, 0);
                        let _ = x.conn.configure_window(id, &ConfigureWindowAux::new().x(0).y(0).width((r.w * s).max(1) as u32).height((r.h * s).max(1) as u32));
                        let _ = x.conn.map_window(id);
                        let ev = ClientMessageEvent::new(32, id, self.xembed, [x11rb::CURRENT_TIME, XEMBED_EMBEDDED_NOTIFY, 0, p.socket, 0]);
                        let _ = x.conn.send_event(false, id, EventMask::NO_EVENT, ev);
                        x.flush();
                        p.active_sent = None;
                        p.focus_sent = None;
                        p.web_focus = true;
                    }
                }
                "title" => {
                    p.title = v.to_string();
                    let t = if v.is_empty() { NAME.to_string() } else { format!("{v} – {NAME}") };
                    cx.set_title(win, &t);
                    ext_evs.push(("tabs.onUpdated", serde_json::json!([win, {"title": v}])));
                }
                "uri" => {
                    if !v.is_empty() {
                        p.url = TextBuf::new(v);
                        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
                        ext_evs.push(("tabs.onUpdated", serde_json::json!([win, {"url": v}])));
                        ext_evs.push(("webNavigation.onCommitted", serde_json::json!([{"tabId": win, "url": v, "frameId": 0, "parentFrameId": -1, "processId": 0, "transitionType": "link", "transitionQualifiers": [], "timeStamp": now, "documentId": "0"}])));
                    }
                }
                "progress" => p.progress = v.parse().unwrap_or(0.0),
                "loading" => {
                    p.loading = v == "1";
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
                    let nav = serde_json::json!([{"tabId": win, "url": p.url.text, "frameId": 0, "parentFrameId": -1, "processId": 0, "timeStamp": now, "documentId": "0"}]);
                    if p.loading {
                        p.status.clear();
                        ext_evs.push(("tabs.onUpdated", serde_json::json!([win, {"status": "loading", "url": p.url.text}])));
                        ext_evs.push(("webNavigation.onBeforeNavigate", nav));
                    } else {
                        ext_evs.push(("tabs.onUpdated", serde_json::json!([win, {"status": "complete"}])));
                        ext_evs.push(("webNavigation.onDOMContentLoaded", nav.clone()));
                        ext_evs.push(("webNavigation.onCompleted", nav));
                    }
                    if !p.loading {
                        let (t, u) = (p.title.clone(), p.url.text.clone());
                        if !u.is_empty() && !u.starts_with("about:") {
                            self.history.retain(|h| h.1 != u);
                            self.history.insert(0, (if t.is_empty() { u.clone() } else { t }, u));
                            self.history.truncate(15);
                        }
                    }
                }
                "nav" => {
                    let mut it = v.split(' ');
                    p.back = it.next() == Some("1");
                    p.fwd = it.next() == Some("1");
                }
                "hover" => p.hover = v.to_string(),
                "secure" => p.secure = v == "1",
                "status" => p.status = v.to_string(),
                "focus" => {
                    p.web_focus = true;
                    p.blur_loc = true;
                    self.ext.close_popups();
                }
                "key" => {
                    // A key the page got that is ours: deliver it to this
                    // window as if typed here.
                    let f: Vec<u32> = v.split(' ').filter_map(|n| n.parse().ok()).collect();
                    if let [press, code, state] = f[..] {
                        let ev = KeyPressEvent {
                            response_type: if press == 1 { KEY_PRESS_EVENT } else { KEY_RELEASE_EVENT },
                            detail: code as u8,
                            sequence: 0,
                            time: x11rb::CURRENT_TIME,
                            root: cx.x.root,
                            event: win,
                            child: x11rb::NONE,
                            root_x: 0,
                            root_y: 0,
                            event_x: 0,
                            event_y: 0,
                            state: KeyButMask::from(state as u16),
                            same_screen: true,
                        };
                        let mask = if press == 1 { EventMask::KEY_PRESS } else { EventMask::KEY_RELEASE };
                        let _ = cx.x.conn.send_event(false, win, mask, ev);
                        cx.x.flush();
                    }
                }
                "newwin" => newwins.push(v.to_string()),
                "dl" => dls.push(v.to_string()),
                "choose" => choose = Some(v.to_string()),
                "ext" => {
                    if let Ok(j) = serde_json::from_str(v) {
                        ext_msgs.push(j);
                    }
                }
                _ if std::env::var_os("NEOOS9_DEBUG").is_some() && !["hover", "progress", "nav", "secure"].contains(&k) => eprintln!("[page] {l}"),
                _ => {}
            }
        }
        if exited && self.pages[i].plug.is_some() {
            self.pages[i].plug = None;
            self.pages[i].loading = false;
            self.pages[i].status = "The page stopped unexpectedly. Choose Reload to try again.".into();
            self.pages[i].child = None;
            self.pages[i].stdin = None;
        }
        for u in newwins {
            self.open(cx, &u);
        }
        for d in dls {
            self.download_news(cx, win, &d);
        }
        for j in ext_msgs {
            self.ext_msg(cx, win, j);
        }
        if self.ext.host_running() {
            for (ev, args) in ext_evs {
                let mut a = args;
                if ev == "tabs.onUpdated" {
                    if let Some(arr) = a.as_array_mut() {
                        arr.push(self.tab_info(win));
                    }
                }
                self.ext_event(ev, a);
            }
        }
        if let Some(c) = choose {
            // A page's file input: NeoOS's Open dialog.
            let (multi, types) = c.split_once(' ').unwrap_or((c.as_str(), ""));
            let mut opts = neoui::FileOpts { title: "Choose a File to Upload".into(), multiple: multi == "1", ..Default::default() };
            let globs: Vec<String> = types.split(',').filter(|t| !t.is_empty()).flat_map(crate::portal::mime_globs).collect();
            if !globs.is_empty() {
                opts.filters = vec![("Accepted Files".into(), globs), ("All Files".into(), vec!["*".into()])];
            }
            opts.dir = Some(platinum::theme::home());
            cx.ask_files(Some(win), &format!("upload:{}", win), opts);
        }
    }

    fn download_news(&mut self, cx: &mut Cx, win: WinId, v: &str) {
        let mut it = v.splitn(3, ' ');
        let (kind, id, rest) = (it.next().unwrap_or(""), it.next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0), it.next().unwrap_or(""));
        if kind == "start" {
            let (path, url) = rest.split_once('\t').unwrap_or((rest, ""));
            self.downloads.insert(0, Download { win, id, path: path.into(), url: url.into(), frac: 0.0, bytes: 0, total: 0, state: DlState::Running, msg: String::new() });
            let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if let Some(i) = self.idx(win) {
                self.pages[i].status = format!("Downloading “{name}”… (Window ▸ Downloads)");
            }
            self.show_downloads(cx);
        } else if let Some(d) = self.downloads.iter_mut().find(|d| d.win == win && d.id == id) {
            match kind {
                "prog" => {
                    let f: Vec<&str> = rest.split(' ').collect();
                    d.frac = f.first().and_then(|x| x.parse().ok()).unwrap_or(d.frac);
                    d.bytes = f.get(1).and_then(|x| x.parse().ok()).unwrap_or(d.bytes);
                    d.total = f.get(2).and_then(|x| x.parse().ok()).unwrap_or(d.total);
                }
                "done" => {
                    if d.state == DlState::Running {
                        let name = d.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        if let Some(p) = self.pages.iter_mut().find(|p| p.win == win) {
                            p.status = format!("Downloaded “{name}”.");
                            cx.redraw(win);
                        }
                        d.state = DlState::Done;
                        d.frac = 1.0;
                        d.bytes = std::fs::metadata(&d.path).map(|m| m.len()).unwrap_or(d.bytes);
                    }
                }
                "fail" => {
                    if d.state == DlState::Running {
                        d.state = DlState::Failed;
                        d.msg = rest.to_string();
                    }
                }
                _ => {}
            }
        }
        if let Some(w) = self.dl_win {
            cx.redraw(w);
        }
    }

    fn show_downloads(&mut self, cx: &mut Cx) {
        if let Some(w) = self.dl_win {
            cx.redraw(w);
            return;
        }
        let (sw, _) = cx.x.screen_size();
        let w = cx.open_window(WindowSpec::new("Downloads", 440, 320).min(320, 160).at(sw / cx.scale - 470, 60));
        self.dl_win = Some(w);
    }

    fn show_prefs(&mut self, cx: &mut Cx) {
        if self.prefs.is_some() {
            return;
        }
        let home = home_page(cx);
        let win = cx.open_window(WindowSpec::new("Voyager Preferences", 480, 470).kind(neoui::WinKind::Dialog).fixed().at(120, 80));
        self.prefs = Some(Prefs { win, home: TextBuf::new(&home), msg: String::new() });
    }

    /// An extension's menu, floating under its button (the helper's
    /// --popup mode); links it opens come to this window.
    fn show_ext_popup(&mut self, cx: &mut Cx, win: WinId, page: &std::path::Path, right: i32, top: i32, page_url: &str) {
        let Some(h) = helper() else { return };
        let Some(i) = self.idx(win) else { return };
        let (sw, sh) = cx.x.screen_size();
        let url = ext_url(page);
        let child = Command::new(h)
            .args(["--popup".to_string(), right.to_string(), (top + 2).to_string(), url, sw.to_string(), sh.to_string()])
            .env("GDK_BACKEND", "x11")
            .env("NEOOS9_PAGE_URL", page_url)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(c) = child {
            let (shared, waker) = (self.pages[i].shared.clone(), self.pages[i].waker.clone());
            self.ext.add_popup(c, shared, waker);
        }
    }

    fn exts_changed(&mut self) {
        self.ext_cache = None;
        self.all("exts");
        let wk = self.pages.first().map(|p| p.waker.clone());
        self.ext.start_host(wk);
    }

    fn all(&mut self, cmd: &str) {
        for w in self.pages.iter().map(|p| p.win).collect::<Vec<_>>() {
            self.send(w, cmd);
        }
    }

    fn prefs_ui(&mut self, ui: &mut Ui) {
        let Some(pr) = self.prefs.as_mut() else { return };
        let w = ui.w;
        // General.
        ui.group(Rect::new(12, 12, w - 24, 150), "General");
        ui.label(24, 44, "Home page:");
        let fr = ui.text_field(Rect::new(108, 30, w - 132, 22), &mut pr.home);
        if fr.changed || fr.enter {
            let h = pr.home.text.trim().to_string();
            super::change_settings(ui.cx, |s| s.set("browser-home", &h));
        }
        let cur = self.pages.iter().find(|p| p.win != pr.win).map(|p| p.url.text.clone());
        if ui.button_ex(Rect::new(108, 58, 140, 20), "Use Current Page", false, cur.is_some()) {
            let u = cur.unwrap_or_default();
            pr.home = TextBuf::new(&u);
            super::change_settings(ui.cx, |s| s.set("browser-home", &u));
        }
        if ui.button(Rect::new(256, 58, 110, 20), "Use Default") {
            pr.home = TextBuf::new(HOME);
            super::change_settings(ui.cx, |s| s.set("browser-home", HOME));
        }
        ui.label(24, 104, "Search with:");
        let names: Vec<&str> = ENGINES.iter().map(|e| e.0).collect();
        let mut sel = *ENGINE.lock().unwrap();
        if ui.popup_str(Rect::new(108, 90, 160, 20), &names, &mut sel) {
            *ENGINE.lock().unwrap() = sel;
            let n = ENGINES[sel].0;
            super::change_settings(ui.cx, |s| s.set("browser-search", n));
        }
        let mut js = ui.cx.settings.bool_or("browser-js", true);
        if ui.checkbox(108, 120, "Enable JavaScript", &mut js) {
            super::change_settings(ui.cx, |s| s.set("browser-js", js));
            self.all(if js { "js 1" } else { "js 0" });
        }
        let pr = self.prefs.as_mut().unwrap();

        // Downloads and privacy.
        ui.group(Rect::new(12, 172, w - 24, 92), "Downloads & Privacy");
        ui.label(24, 202, "Save to:");
        let d = dl_dir(ui.cx);
        let dn = font::system().truncate(&d.display().to_string(), w - 230);
        ui.label(90, 202, &dn);
        if ui.button(Rect::new(w - 120, 188, 96, 20), "Choose…") {
            ui.cx.ask_folder(Some(pr.win), "dldir", Some(d));
        }
        if ui.button(Rect::new(24, 222, 190, 20), "Clear Cookies & Site Data") {
            self.all("cleardata");
            if self.pages.is_empty() {
                let _ = std::fs::remove_dir_all(web_dir().join("data"));
            }
            self.prefs.as_mut().unwrap().msg = "Cookies and site data were cleared.".into();
        }
        if ui.button(Rect::new(222, 222, 110, 20), "Clear History") {
            self.history.clear();
            self.prefs.as_mut().unwrap().msg = "History was cleared.".into();
        }

        // Extensions.
        let er = Rect::new(12, 274, w - 24, ui.h - 274 - 40);
        ui.group(er, "Extensions");
        let exts = extensions();
        let mut y = er.y + 22;
        if exts.is_empty() {
            ui.small(24, y + 10, "No extensions. Add an unpacked Chrome extension folder");
            ui.small(24, y + 24, "or a .crx/.zip file. Only extensions that change pages");
            ui.small(24, y + 38, "(content scripts and styles) can work here.");
        }
        let rows = ((er.h - 56) / 22).max(1) as usize;
        for (folder, name, ver, on) in exts.iter().take(rows) {
            let mut v = *on;
            let label = font::system().truncate(name, w - 210);
            if ui.checkbox(24, y, &label, &mut v) {
                let m = ext_dir().join(folder).join(".disabled");
                if v {
                    let _ = std::fs::remove_file(&m);
                } else {
                    let _ = std::fs::write(&m, "");
                }
                self.exts_changed();
            }
            let vv = font::views().truncate(ver, 140);
            ui.small(w - 180, y + 12, &vv);
            if ui.button(Rect::new(w - 96, y, 70, 18), "Remove") {
                let _ = std::fs::remove_dir_all(ext_dir().join(folder));
                self.exts_changed();
            }
            y += 22;
        }
        let pr = self.prefs.as_mut().unwrap();
        let by = er.bottom() - 28;
        if ui.button(Rect::new(24, by, 130, 20), "Add Folder…") {
            ui.cx.ask_folder(Some(pr.win), "extdir", Some(platinum::theme::home()));
        }
        if ui.button(Rect::new(162, by, 150, 20), "Add .crx or .zip…") {
            ui.cx.ask_open(Some(pr.win), "extfile", Some(platinum::theme::home().join("Downloads")));
        }
        if !pr.msg.is_empty() {
            let m = pr.msg.clone();
            ui.small(16, ui.h - 16, &m);
        }
        if ui.button_ex(Rect::new(w - 90, ui.h - 32, 76, 20), "Done", true, true) || ui.key(Key::Escape) {
            let pw = pr.win;
            self.prefs = None;
            ui.cx.close(pw);
        }
    }

    fn downloads_ui(&mut self, ui: &mut Ui) {
        let (w, h) = (ui.w, ui.h);
        ui.c.fill(Rect::new(0, 0, w, h), WHITE);
        const RH: i32 = 52;
        let list_h = h - 32;
        let max = (self.downloads.len() as i32 * RH - list_h).max(0);
        self.dl_scroll = self.dl_scroll.clamp(0, max);
        if self.downloads.is_empty() {
            ui.label_centered(w / 2, list_h / 2, "No downloads");
        }
        let mut act: Option<(usize, &str)> = None;
        for (n, d) in self.downloads.iter().enumerate() {
            let y = n as i32 * RH - self.dl_scroll;
            if y + RH < 0 || y > list_h {
                continue;
            }
            let name = d.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if let Some(ic) = icons::icon("document", 32).or_else(|| icons::icon("doc-text", 32)) {
                ui.c.image(&ic, 8, y + 10);
            }
            let bw = w - 140;
            ui.label_bold(48, y + 16, &font::system().truncate(&name, bw));
            match d.state {
                DlState::Running => {
                    ui.progress(48, y + 22, bw, d.frac.clamp(0.0, 1.0));
                    let t = if d.total > 0 { format!("{} of {}", size_str(d.bytes), size_str(d.total)) } else { size_str(d.bytes) };
                    ui.small(48, y + 44, &t);
                    if ui.button(Rect::new(w - 84, y + 16, 72, 20), "Cancel") {
                        act = Some((n, "cancel"));
                    }
                }
                st => {
                    let t = match st {
                        DlState::Done => format!("{} — Done", size_str(d.bytes)),
                        DlState::Failed => format!("Failed: {}", d.msg),
                        _ => "Cancelled".into(),
                    };
                    ui.small(48, y + 32, &font::views().truncate(&t, bw));
                    let host = d.url.split('/').nth(2).unwrap_or("");
                    ui.small_color(48, y + 45, host, gray(8));
                    if st == DlState::Done {
                        if ui.button(Rect::new(w - 84, y + 6, 72, 18), "Open") {
                            act = Some((n, "open"));
                        }
                        if ui.button(Rect::new(w - 84, y + 28, 72, 18), "Show") {
                            act = Some((n, "show"));
                        }
                    } else if ui.button(Rect::new(w - 84, y + 16, 72, 20), "Retry") {
                        act = Some((n, "retry"));
                    }
                }
            }
            ui.c.hline(0, w - 1, y + RH - 1, gray(0xD));
        }
        let s = ui.scroll();
        if s != 0 {
            self.dl_scroll += s * 24;
            ui.cx.redraw(ui.win);
        }
        ui.c.fill(Rect::new(0, h - 32, w, 32), gray(0xD));
        ui.c.hline(0, w - 1, h - 32, gray(9));
        let any_done = self.downloads.iter().any(|d| d.state != DlState::Running);
        if ui.button_ex(Rect::new(10, h - 26, 90, 20), "Clear List", false, any_done) {
            self.downloads.retain(|d| d.state == DlState::Running);
        }
        let dir = dl_dir(ui.cx);
        if ui.button(Rect::new(108, h - 26, 130, 20), "Open Folder") {
            neoui::xdg::open_file(&dir);
        }
        if let Some((n, a)) = act {
            let (win, id, path, url) = { let d = &self.downloads[n]; (d.win, d.id, d.path.clone(), d.url.clone()) };
            match a {
                "cancel" => {
                    self.downloads[n].state = DlState::Cancelled;
                    self.send(win, &format!("dlcancel {id}"));
                }
                "open" => neoui::xdg::open_file(&path),
                "show" => {
                    let d = path.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
                    ui.cx.launch_self(&["seeker", &d]);
                }
                _ => {
                    self.downloads.remove(n);
                    let w = if self.idx(win).is_some() { Some(win) } else { self.pages.first().map(|p| p.win) };
                    if let Some(w) = w {
                        self.go(w, &url);
                    }
                }
            }
        }
        if self.downloads.iter().any(|d| d.state == DlState::Running) {
            ui.cx.redraw_in(ui.win, 500);
        }
    }

    fn restart(&mut self, cx: &mut Cx, win: WinId) {
        // Reload after a crash: a fresh helper in the same window.
        let Some(i) = self.idx(win) else { return };
        let url = self.pages[i].url.text.clone();
        let old = self.pages.remove(i);
        cx.close(old.win);
        self.open(cx, &url);
    }
}

impl App for Browser {
    fn ui(&mut self, ui: &mut Ui) {
        if self.prefs.as_ref().map(|p| p.win) == Some(ui.win) {
            return self.prefs_ui(ui);
        }
        if self.dl_win == Some(ui.win) {
            return self.downloads_ui(ui);
        }
        let Some(i) = self.idx(ui.win) else { return };
        self.pages[i].waker.clear();
        self.drain(ui.cx, i);
        self.ext_pump(ui.cx);
        let Some(i) = self.idx(ui.win) else { return };
        if ui.pressed() {
            self.ext.close_popups();
        }
        if ui.window_focused() && self.ext.last_active != Some(ui.win) {
            self.ext.last_active = Some(ui.win);
            let w = ui.win;
            self.ext_event("tabs.onActivated", serde_json::json!([{"tabId": w, "windowId": w}]));
            self.ext_event("windows.onFocusChanged", serde_json::json!([w]));
        }
        let (w, h) = (ui.w, ui.h);
        let win = ui.win;
        let ac = ui.accent();
        let mut cmd: Option<String> = None;
        let mut go: Option<String> = None;

        // Keep the page the size of its area.
        let content = Rect::new(0, TOP, w, (h - TOP - STAT_H).max(1));
        {
            let p = &mut self.pages[i];
            if content != p.sock_rect {
                p.sock_rect = content;
                let s = ui.cx.scale;
                let x = &ui.cx.x;
                let _ = x.conn.configure_window(p.socket, &ConfigureWindowAux::new().x(content.x * s).y(content.y * s).width((content.w * s).max(1) as u32).height((content.h * s).max(1) as u32));
                if let Some(pl) = p.plug {
                    let _ = x.conn.configure_window(pl, &ConfigureWindowAux::new().width((content.w * s).max(1) as u32).height((content.h * s).max(1) as u32));
                }
                x.flush();
            }
        }

        // Toolbar.
        let c = &mut *ui.c;
        c.fill(Rect::new(0, 0, w, TOP), gray(0xD));
        c.hline(0, w - 1, 0, WHITE);
        // The divider stops short of the logo box (which spans both rows).
        let tw = TOP - 9;
        let throb = Rect::new(w - tw - 4, 4, tw, tw);
        c.hline(0, throb.x - 5, TB_H, gray(9));
        c.hline(0, throb.x - 5, TB_H + 1, WHITE);
        c.hline(0, w - 1, TOP - 2, gray(9));
        c.hline(0, w - 1, TOP - 1, gray(5));
        let p = &self.pages[i];
        let buttons: [(&str, &str, bool); 7] = [
            ("back", "Back", p.back),
            ("forward", "Forward", p.fwd),
            ("reload", "Reload", true),
            ("home", "Home", true),
            ("search", "Search", true),
            ("print", "Print", p.plug.is_some()),
            ("stop", "Stop", p.loading),
        ];
        let views = font::views();
        for (k, (id, label, on)) in buttons.iter().enumerate() {
            let r = Rect::new(6 + k as i32 * BTN_W, 3, BTN_W - 2, TB_H - 5);
            let held = *on && ui.held(r, 40 + k as u64);
            let hov = *on && ui.hover(r);
            if held {
                pw::sunken(ui.c, r, gray(0xB));
            } else if hov {
                pw::raised(ui.c, r, gray(0xD));
            }
            let off = held as i32;
            paint_icon(ui.c, id, r.x + (r.w - 24) / 2 + off, r.y + 3 + off, *on);
            views.draw_centered(ui.c, r.x + r.w / 2 + off, r.bottom() - 5 + off, label, if *on { BLACK } else { gray(8) });
            if ui.clicked(r, 40 + k as u64) && *on {
                cmd = Some(id.to_string());
            }
        }
        paint_throbber(ui.c, throb, self.pages[i].loading, self.pages[i].anim);
        if ui.clicked(throb, 60) {
            go = Some(home_page(ui.cx));
        }

        // Location bar: Bookmarks, the page's proxy icon and the address.
        let ly = TB_H + 5;
        let bm = Rect::new(8, ly, 96, 20);
        let held = ui.held(bm, 70);
        pw::bevel_button(ui.c, bm, held);
        if let Some(ic) = icons::icon("sf-favorites", 16) {
            ui.c.image(&ic, bm.x + 4, bm.y + 2);
        }
        font::system().draw(ui.c, bm.x + 23, bm.y + 14, "Bookmarks", BLACK);
        if ui.clicked(bm, 70) {
            let mut items = vec![MenuItem::new("b.add", "Add Bookmark"), MenuItem::sep()];
            let bms = bookmarks();
            if bms.is_empty() {
                items.push(MenuItem::new("", "No Bookmarks").enabled(false));
            }
            for (n, (t, _)) in bms.iter().enumerate() {
                items.push(MenuItem::new(&format!("b.go:{n}"), &font::system().truncate(t, 300)));
            }
            let (rx, ry) = ui.to_root(bm.x, bm.bottom());
            if let Some(id) = ui.popup_menu_at(&items, rx, ry) {
                self.menu(ui.cx, win, &id);
            }
        }
        let doc = icons::icon("internet-location", 16).unwrap_or_else(|| icons::icon_or_doc("document", 16));
        ui.c.image(&doc, 112, ly + 2);
        let bold = font::system();
        bold.draw(ui.c, 132, ly + 14, "Location:", BLACK);
        let fx = 132 + bold.width("Location:") + 6;
        // Right of the field: the Web Store install button and the
        // extensions' buttons.
        let mut right = throb.x - 8;
        let store_id = webstore_id(&self.pages[i].url.text);
        let store_state = self.store.lock().unwrap().clone();
        if let Some((sw, Some(res))) = &store_state {
            let msg = match res {
                Ok(_) => "Extension installed. It works on pages loaded from now on.".to_string(),
                Err(e) => e.clone(),
            };
            if let Some(j) = self.idx(*sw) {
                self.pages[j].status = msg;
            }
            *self.store.lock().unwrap() = None;
            self.exts_changed();
            ui.cx.redraw(*sw);
        }
        if let Some(id) = &store_id {
            let busy = self.store.lock().unwrap().is_some();
            let have = ext_dir().join(id).exists();
            let label = if busy { "Installing…" } else if have { "Installed" } else { "Install Extension" };
            let bw = pw::button_width(label).max(110);
            right -= bw;
            if ui.button_ex(Rect::new(right, ly, bw, 20), label, !have && !busy, !have && !busy) {
                *self.store.lock().unwrap() = Some((win, None));
                let (st, id, wk) = (self.store.clone(), id.clone(), self.pages[i].waker.clone());
                std::thread::spawn(move || {
                    let r = install_from_store(&id);
                    if let Some(s) = st.lock().unwrap().as_mut() {
                        s.1 = Some(r);
                    }
                    wk.wake();
                });
            }
            right -= 6;
        }
        if self.ext_cache.is_none() {
            self.ext_cache = Some(ext_buttons());
        }
        let n_ext = self.ext_cache.as_ref().map(|v| v.len()).unwrap_or(0) as i32;
        // (button, left click?, root x of its right edge, root y below it)
        let mut ext_click: Option<(usize, bool, i32, i32, i32)> = None;
        if n_ext > 0 {
            right -= n_ext * 24;
            for (k, e) in self.ext_cache.as_ref().unwrap().iter().enumerate() {
                let r = Rect::new(right + k as i32 * 24, ly - 1, 22, 22);
                let held = ui.held(r, 200 + k as u64);
                if held {
                    pw::sunken(ui.c, r, gray(0xB));
                } else if ui.hover(r) {
                    pw::raised(ui.c, r, gray(0xD));
                }
                match &e.icon {
                    Some(img) => ui.c.image(img, r.x + 3 + held as i32, r.y + 3 + held as i32),
                    None => {
                        let ic = icons::icon_or_doc("document", 16);
                        ui.c.image(&ic, r.x + 3, r.y + 3);
                    }
                }
                if let Some(st) = self.ext.action.get(&e.id).filter(|s| !s.badge.is_empty()) {
                    let f = font::views();
                    let t = f.truncate(&st.badge, 28);
                    let bw = (f.width(&t) + 5).max(10);
                    let b = Rect::new(r.right() - bw + 1, r.bottom() - 10, bw, 10);
                    ui.c.fill(b, st.color.unwrap_or(rgb(0xD9, 0x30, 0x25)));
                    f.draw(ui.c, b.x + 3, b.bottom() - 2, &t, WHITE);
                }
                let (rx, ry) = ui.to_root(r.x, r.bottom());
                let (rr, _) = ui.to_root(r.right(), r.bottom());
                if self.want_popup.as_deref() == Some(e.id.as_str()) {
                    self.want_popup = None;
                    ext_click = Some((k, true, rx, rr, ry));
                }
                if ui.clicked(r, 200 + k as u64) {
                    ext_click = Some((k, true, rx, rr, ry));
                } else if ui.right_pressed_in(r) {
                    ext_click = Some((k, false, rx, rr, ry));
                }
            }
            right -= 6;
        }
        if let Some((k, true, _, rr, ry)) = ext_click {
            let e = &self.ext_cache.as_ref().unwrap()[k];
            let id = e.id.clone();
            // setPopup overrides the manifest's menu ("" for none).
            let popup = match self.ext.action.get(&id).and_then(|s| s.popup.clone()) {
                Some(p) if p.is_empty() => None,
                Some(p) => Some(ext_dir().join(&id).join(p.trim_start_matches('/'))),
                None => e.popup.clone(),
            };
            if let Some(p) = popup {
                let page = self.pages[i].url.text.clone();
                self.show_ext_popup(ui.cx, win, &p, rr, ry, &page);
                ext_click = None;
            } else if self.ext.host_running() {
                // No menu: the extension's own click handler.
                let tab = self.tab_info(win);
                ext::send_host_event(self, &id, "action.onClicked", serde_json::json!([tab]));
                ext_click = None;
            }
        }
        if let Some((k, _, rx, rr, ry)) = ext_click {
            let e = &self.ext_cache.as_ref().unwrap()[k];
            let mut items = vec![MenuItem::new("", &e.name).enabled(false), MenuItem::sep()];
            items.push(MenuItem::new("x.popup", "Open Extension Menu").enabled(e.popup.is_some()));
            items.push(MenuItem::new("x.options", "Extension Options").enabled(e.options.is_some()));
            items.push(MenuItem::sep());
            items.push(MenuItem::new("e.prefs", "Manage Extensions…"));
            let (popup, options) = (e.popup.clone(), e.options.clone());
            if let Some(id) = ui.popup_menu_at(&items, rx, ry) {
                match id.as_str() {
                    "x.popup" => {
                        if let Some(p) = popup {
                            let page = self.pages[i].url.text.clone();
                            self.show_ext_popup(ui.cx, win, &p, rr, ry, &page);
                        }
                    }
                    "x.options" => {
                        if let Some(p) = options {
                            let u = ext_url(&p);
                            self.open(ui.cx, &u);
                        }
                    }
                    other => self.menu(ui.cx, win, other),
                }
            }
        }
        let field = Rect::new(fx, ly - 1, (right - fx).max(40), 22);
        let p = &mut self.pages[i];
        if p.blur_loc {
            p.blur_loc = false;
            if !p.focus_loc {
                ui.clear_focus();
            }
        }
        if p.focus_loc {
            p.focus_loc = false;
            ui.focus_field(field);
        }
        let fr = ui.text_field(field, &mut p.url);
        if fr.focused && p.web_focus {
            p.web_focus = false;
        }
        if fr.enter {
            go = Some(p.url.text.clone());
            ui.clear_focus();
        }

        // Status bar.
        let sy = h - STAT_H;
        let c = &mut *ui.c;
        c.fill(Rect::new(0, sy, w, STAT_H), gray(0xD));
        c.hline(0, w - 1, sy, gray(5));
        c.hline(0, w - 1, sy + 1, WHITE);
        paint_lock(c, 6, sy + 3, p.secure);
        c.vline(22, sy + 3, h - 3, gray(9));
        c.vline(23, sy + 3, h - 3, WHITE);
        let meter_w = if p.loading { 110 } else { 0 };
        let text = if !p.hover.is_empty() {
            p.hover.clone()
        } else if p.missing {
            "The web view isn't installed (neoos9-webview).".into()
        } else if !p.status.is_empty() && !p.loading {
            p.status.clone()
        } else if p.loading {
            format!("Document: {}%", (p.progress * 100.0) as i32)
        } else {
            "Document: Done".into()
        };
        let txt = views.truncate(&text, w - 40 - meter_w - 20);
        views.draw(c, 30, h - 5, &txt, BLACK);
        if p.loading {
            pw::progress(c, w - meter_w - 22, sy + 4, meter_w, p.progress.max(0.03), &ac);
        }

        // No web view: say how to get it, where the page would be.
        if p.missing {
            let f = font::system();
            let lines = [
                "Voyager needs its web view to show pages.",
                "It is built with WebKitGTK: install the webkit2gtk 4.1",
                "development package, then run ./install.sh again",
                "(or: cargo build --release -p neoweb).",
            ];
            for (n, l) in lines.iter().enumerate() {
                f.draw(ui.c, 30, TOP + 40 + n as i32 * 18, l, BLACK);
            }
        }

        // Window focus and keyboard focus for the page (XEmbed).
        let active = ui.window_focused();
        let p = &mut self.pages[i];
        if p.web_focus && ui.has_focus() {
            ui.clear_focus();
            ui.cx.redraw(win);
        }
        if let Some(pl) = p.plug {
            let (a_sent, f_sent) = (p.active_sent, p.focus_sent);
            let want_focus = active && p.web_focus;
            if a_sent != Some(active) {
                p.active_sent = Some(active);
                self.xembed_msg(ui.cx, pl, if active { XEMBED_WINDOW_ACTIVATE } else { XEMBED_WINDOW_DEACTIVATE }, 0);
            }
            if f_sent != Some(want_focus) {
                self.pages[i].focus_sent = Some(want_focus);
                self.xembed_msg(ui.cx, pl, if want_focus { XEMBED_FOCUS_IN } else { XEMBED_FOCUS_OUT }, 0);
                let wf = self.pages[i].web_focus;
                self.send(win, if wf { "kbd 1" } else { "kbd 0" });
            }
        }

        // Animate the logo box while loading.
        if self.pages[i].loading {
            self.pages[i].anim = self.pages[i].anim.wrapping_add(1);
            ui.cx.redraw_in(win, 90);
        }

        if let Some(c) = cmd {
            match c.as_str() {
                "back" => self.send(win, "back"),
                "forward" => self.send(win, "forward"),
                "reload" => self.menu(ui.cx, win, "v.reload"),
                "stop" => self.send(win, "stop"),
                "home" => go = Some(home_page(ui.cx)),
                "search" => go = Some(engine().2.into()),
                "print" => self.send(win, "print"),
                _ => {}
            }
        }
        if let Some(u) = go {
            self.go(win, &u);
        }
    }

    fn x_event(&mut self, cx: &mut Cx, ev: &Event) -> bool {
        match ev {
            // Keys for the page while it has the keyboard.
            Event::KeyPress(e) | Event::KeyRelease(e) => {
                let Some(i) = self.idx(e.event) else { return false };
                let p = &self.pages[i];
                let Some(pl) = p.plug else { return false };
                if !p.web_focus {
                    return false;
                }
                let ke = cx.x.keymap.borrow().translate(e.detail, u16::from(e.state));
                if ke.mods.cmd() {
                    if let Key::Char(c) = ke.key {
                        if OWN_KEYS.contains(&c.to_ascii_lowercase()) {
                            return false;
                        }
                    }
                }
                let mut fwd = *e;
                fwd.event = pl;
                fwd.child = x11rb::NONE;
                let mask = if fwd.response_type & 0x7F == KEY_PRESS_EVENT { EventMask::KEY_PRESS } else { EventMask::KEY_RELEASE };
                let _ = cx.x.conn.send_event(false, pl, mask, fwd);
                cx.x.flush();
                true
            }
            // The page asks for the keyboard (it was clicked).
            Event::ClientMessage(e) if e.type_ == self.xembed => {
                let d = e.data.as_data32();
                if let Some(i) = self.pages.iter().position(|p| p.socket == e.window || p.plug == Some(e.window)) {
                    if d[1] == XEMBED_REQUEST_FOCUS {
                        self.pages[i].web_focus = true;
                        cx.redraw(self.pages[i].win);
                    }
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    fn tick(&mut self, cx: &mut Cx) {
        self.ext_pump(cx);
        // Notice helpers that went away without saying so.
        for p in &mut self.pages {
            if let Some(c) = p.child.as_mut() {
                if let Ok(Some(_)) = c.try_wait() {
                    p.shared.lock().unwrap().exited = true;
                    cx.redraw(p.win);
                }
            }
        }
    }

    fn menus(&mut self, win: WinId) -> Vec<Menu> {
        let p = self.idx(win).map(|i| &self.pages[i]);
        let (back, fwd, loading) = p.map(|p| (p.back, p.fwd, p.loading)).unwrap_or_default();
        let mut go = vec![
            MenuItem::new("g.back", "Back").key("["),
            MenuItem::new("g.forward", "Forward").key("]"),
            MenuItem::new("g.home", "Home").key("shift+H"),
            MenuItem::sep(),
        ];
        go[0] = go[0].clone().enabled(back);
        go[1] = go[1].clone().enabled(fwd);
        if self.history.is_empty() {
            go.push(MenuItem::new("", "No History").enabled(false));
        }
        for (n, (t, _)) in self.history.iter().enumerate() {
            go.push(MenuItem::new(&format!("g.hist:{n}"), &font::system().truncate(t, 320)));
        }
        let mut bm = vec![MenuItem::new("b.add", "Add Bookmark").key("D"), MenuItem::new("b.remove", "Remove This Page from Bookmarks"), MenuItem::sep()];
        for (n, (t, _)) in bookmarks().iter().enumerate() {
            bm.push(MenuItem::new(&format!("b.go:{n}"), &font::system().truncate(t, 320)));
        }
        vec![
            Menu::new(
                "File",
                vec![
                    MenuItem::new("f.new", "New Window").key("N"),
                    MenuItem::new("f.location", "Open Location…").key("L"),
                    MenuItem::new("f.open", "Open File…").key("O"),
                    MenuItem::sep(),
                    MenuItem::new("f.close", "Close").key("W"),
                    MenuItem::sep(),
                    MenuItem::new("f.print", "Print…").key("P"),
                    MenuItem::sep(),
                    MenuItem::new("app.quit", "Quit").key("Q"),
                ],
            ),
            Menu::new(
                "Edit",
                vec![
                    MenuItem::new("edit.undo", "Undo").key("Z"),
                    MenuItem::sep(),
                    MenuItem::new("edit.cut", "Cut").key("X"),
                    MenuItem::new("edit.copy", "Copy").key("C"),
                    MenuItem::new("edit.paste", "Paste").key("V"),
                    MenuItem::new("edit.select_all", "Select All").key("A"),
                    MenuItem::sep(),
                    MenuItem::new("e.find", "Find in Page…").key("F"),
                    MenuItem::new("e.findnext", "Find Again").key("G"),
                    MenuItem::sep(),
                    MenuItem::new("e.home", "Set Home Page to This Page"),
                    MenuItem::sep(),
                    MenuItem::new("e.prefs", "Preferences…").key(","),
                ],
            ),
            Menu::new(
                "View",
                vec![
                    MenuItem::new("v.reload", "Reload").key("R"),
                    MenuItem::new("v.stop", "Stop Loading").key(".").enabled(loading),
                    MenuItem::sep(),
                    MenuItem::new("v.bigger", "Bigger Text").key("="),
                    MenuItem::new("v.smaller", "Smaller Text").key("-"),
                    MenuItem::new("v.actual", "Actual Size").key("0"),
                    MenuItem::sep(),
                    MenuItem::new("v.source", "Page Source").key("U"),
                ],
            ),
            Menu::new("Go", go),
            Menu::new("Bookmarks", bm),
            Menu::new(
                "Window",
                vec![
                    MenuItem::new("w.downloads", "Downloads").key("J"),
                    MenuItem::new("e.prefs", "Preferences…"),
                ],
            ),
            super::help_menu(NAME),
        ]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        if common_menu(cx, win, id, NAME, "A web browser for NeoOS.\n\nPages are shown by WebKit. Bookmarks and history stay on this computer; cookies are kept in ~/.local/share/neoos9/web.") {
            return;
        }
        match id {
            "e.prefs" => return self.show_prefs(cx),
            "w.downloads" => return self.show_downloads(cx),
            _ => {}
        }
        let Some(i) = self.idx(win) else {
            if id == "f.new" {
                let h = home_page(cx);
                self.open(cx, &h);
            }
            return;
        };
        match id {
            "f.new" => {
                let h = home_page(cx);
                self.open(cx, &h);
            }
            "f.location" => {
                self.pages[i].web_focus = false;
                self.pages[i].focus_loc = true;
                self.pages[i].url.select_all();
                cx.redraw(win);
            }
            "f.open" => cx.ask_open(Some(win), "open", Some(platinum::theme::home())),
            "f.close" => self.close_page(cx, win),
            "f.print" => self.send(win, "print"),
            "app.quit" => {
                for w in self.pages.iter().map(|p| p.win).collect::<Vec<_>>() {
                    self.close_page(cx, w);
                }
                self.ext.stop_host();
                cx.quit();
            }
            "edit.undo" | "edit.cut" | "edit.copy" | "edit.paste" | "edit.select_all" => {
                let name = match id {
                    "edit.undo" => "Undo",
                    "edit.cut" => "Cut",
                    "edit.copy" => "Copy",
                    "edit.paste" => "Paste",
                    _ => "SelectAll",
                };
                self.send(win, &format!("edit {name}"));
            }
            "e.find" => {
                let cur = self.pages[i].find.clone();
                cx.ask_text(Some(win), "find", "Find in this page:", &cur, "Find");
            }
            "e.findnext" => self.send(win, "findnext"),
            "e.home" => {
                let u = self.pages[i].url.text.clone();
                super::change_settings(cx, |s| s.set("browser-home", &u));
            }
            "v.reload" => {
                if self.pages[i].child.is_none() && !self.pages[i].missing {
                    self.restart(cx, win);
                } else {
                    self.send(win, "reload");
                }
            }
            "v.stop" => self.send(win, "stop"),
            "v.bigger" | "v.smaller" | "v.actual" => {
                let z = &mut self.pages[i].zoom;
                *z = match id {
                    "v.bigger" => (*z * 1.1).min(3.0),
                    "v.smaller" => (*z / 1.1).max(0.3),
                    _ => 1.0,
                };
                let z = *z;
                self.send(win, &format!("zoom {z:.3}"));
            }
            "v.source" => self.send(win, "source"),
            "g.back" => self.send(win, "back"),
            "g.forward" => self.send(win, "forward"),
            "g.home" => {
                let h = home_page(cx);
                self.go(win, &h);
            }
            "b.add" => {
                let p = &self.pages[i];
                let mut b = bookmarks();
                if !b.iter().any(|x| x.1 == p.url.text) {
                    b.push((if p.title.is_empty() { p.url.text.clone() } else { p.title.clone() }, p.url.text.clone()));
                    save_bookmarks(&b);
                }
                self.pages[i].status = "Bookmark added.".into();
                cx.redraw(win);
            }
            "b.remove" => {
                let u = self.pages[i].url.text.clone();
                let mut b = bookmarks();
                b.retain(|x| x.1 != u);
                save_bookmarks(&b);
            }
            _ => {
                if let Some(n) = id.strip_prefix("b.go:").and_then(|n| n.parse::<usize>().ok()) {
                    if let Some((_, u)) = bookmarks().get(n).cloned() {
                        self.go(win, &u);
                    }
                } else if let Some(n) = id.strip_prefix("g.hist:").and_then(|n| n.parse::<usize>().ok()) {
                    if let Some((_, u)) = self.history.get(n).cloned() {
                        self.go(win, &u);
                    }
                }
            }
        }
    }

    fn text_result(&mut self, _cx: &mut Cx, tag: &str, text: Option<String>) {
        if tag == "find" {
            if let Some(t) = text {
                // The last window asked; find there.
                if let Some(p) = self.pages.last_mut() {
                    p.find = t.clone();
                    let w = p.win;
                    self.send(w, &format!("find {t}"));
                }
            }
        }
    }

    fn files_result(&mut self, cx: &mut Cx, tag: &str, paths: Vec<PathBuf>) {
        if let Some(w) = tag.strip_prefix("upload:").and_then(|w| w.parse::<WinId>().ok()) {
            let list: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
            self.send(w, &format!("chosen {}", list.join("\t")));
            return;
        }
        self.file_result(cx, tag, paths.into_iter().next())
    }

    fn file_result(&mut self, cx: &mut Cx, tag: &str, path: Option<PathBuf>) {
        if tag.starts_with("upload:") {
            return self.files_result(cx, tag, path.into_iter().collect());
        }
        let pw = self.prefs.as_ref().map(|p| p.win);
        match (tag, &path) {
            ("dldir", Some(p)) => {
                let d = p.to_string_lossy().to_string();
                super::change_settings(cx, |s| s.set("browser-downloads", &d));
                self.all(&format!("dldir {d}"));
            }
            ("extdir" | "extfile", Some(p)) => {
                let r = install_extension(p);
                if r.is_ok() {
                    self.exts_changed();
                }
                if let Some(pr) = self.prefs.as_mut() {
                    pr.msg = match r {
                        Ok(_) => "Extension added. It works on pages loaded from now on.".into(),
                        Err(e) => e,
                    };
                }
            }
            _ => {}
        }
        if let Some(w) = pw {
            cx.redraw(w);
        }
        if tag == "open" {
            if let Some(p) = path {
                let u = format!("file://{}", p.display());
                if let Some(w) = self.pages.last().map(|p| p.win) {
                    self.go(w, &u);
                } else {
                    self.open(cx, &u);
                }
            }
        }
    }

    fn close(&mut self, cx: &mut Cx, win: WinId) {
        if self.prefs.as_ref().map(|p| p.win) == Some(win) {
            self.prefs = None;
            cx.close(win);
            return;
        }
        if self.dl_win == Some(win) {
            self.dl_win = None;
            cx.close(win);
            return;
        }
        self.close_page(cx, win);
    }

    fn settings_changed(&mut self, cx: &mut Cx) {
        set_engine(cx);
    }
}
