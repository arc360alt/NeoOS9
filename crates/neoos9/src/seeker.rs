//! Seeker: the desktop and the file browser (the NeoOS Finder).
//!
//! Spatial windows (one per folder, remembering where they were), icon
//! and list views, the desktop with disks and the Trash, drag and drop,
//! Get Info, Find, and the Special menu.

use crate::catalog;
use platinum::sound::{ui as snd, Ui as Snd};
use crate::fsops::{self, Progress, Volume};
use neoui::xdg::{self, DesktopEntry};
use neoui::{App, Cx, Key, Menu, MenuItem, TextBuf, Ui, WinId, WinKind, WindowSpec};
use platinum::font;
use platinum::widgets as pw;
use platinum::{gray, icons, Image, Rect, BLACK, WHITE};
use std::collections::{HashMap, HashSet};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};
use x11rb::connection::Connection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

const CELL_W: i32 = 84;
const CELL_H: i32 = 64;
const HEADER_H: i32 = 21;
const COLHDR_H: i32 = 18;
/// The folder tabs along a window's top, when it has more than one.
const TAB_H: i32 = 22;
const ROW_H: i32 = 19;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Loc {
    Dir(PathBuf),
    Apps,
    Panels,
    Trash,
    Desktop,
    /// The "External Disks" folder on the desktop.
    Disks,
}

impl Loc {
    fn key(&self) -> String {
        match self {
            Loc::Dir(p) => format!("dir:{}", p.display()),
            Loc::Apps => "apps".into(),
            Loc::Panels => "panels".into(),
            Loc::Trash => "trash".into(),
            Loc::Desktop => "desktop".into(),
            Loc::Disks => "disks".into(),
        }
    }
    fn parse(s: &str) -> Option<Loc> {
        Some(match s {
            "apps" => Loc::Apps,
            "panels" => Loc::Panels,
            "trash" => Loc::Trash,
            "desktop" => Loc::Desktop,
            "disks" => Loc::Disks,
            _ => Loc::Dir(PathBuf::from(s.strip_prefix("dir:")?)),
        })
    }
    /// The real folder items are stored in, if any.
    fn dir(&self) -> Option<PathBuf> {
        match self {
            Loc::Dir(p) => Some(p.clone()),
            Loc::Trash => Some(fsops::trash_files()),
            Loc::Desktop => Some(desktop_dir()),
            _ => None,
        }
    }
    fn title(&self) -> String {
        let t = self.base_title();
        if is_admin() {
            format!("{t} (Admin)")
        } else {
            t
        }
    }
    fn base_title(&self) -> String {
        match self {
            Loc::Dir(p) => {
                if p == Path::new("/") {
                    platinum::Settings::load().str_or("disk-name", "NeoOS HD").to_string()
                } else {
                    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string())
                }
            }
            Loc::Apps => "Applications".into(),
            Loc::Panels => "Control Panels".into(),
            Loc::Trash => "Trash".into(),
            Loc::Desktop => "Desktop".into(),
            Loc::Disks => DISKS_NAME.into(),
        }
    }
}

const DISKS_NAME: &str = "External Disks";

/// Whether external disks go in the External Disks folder instead of loose
/// on the desktop.
fn disks_folder() -> bool {
    platinum::Settings::load().bool_or("desktop-disks-folder", false)
}

/// Where desktop icons start: just below the menu bar.
static DESK_TOP: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(26);

/// Running as root for Open as Administrator (`seeker --admin`).
static ADMIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn is_admin() -> bool {
    ADMIN.load(std::sync::atomic::Ordering::Relaxed)
}

/// "Snap to Grid": icons dropped in icon views settle on the grid.
fn snap_to_grid() -> bool {
    platinum::Settings::load().bool_or("snap-to-grid", false)
}

fn desk_top() -> i32 {
    DESK_TOP.load(std::sync::atomic::Ordering::Relaxed)
}

/// Follow the menu bar's size; true when it changed.
fn set_desk_top(s: &platinum::Settings) -> bool {
    let top = platinum::menu::bar_dims_for(s).h + 6;
    DESK_TOP.swap(top, std::sync::atomic::Ordering::Relaxed) != top
}

fn desktop_dir() -> PathBuf {
    let home = platinum::theme::home();
    // XDG user dirs, if configured.
    if let Ok(t) = std::fs::read_to_string(home.join(".config/user-dirs.dirs")) {
        for l in t.lines() {
            if let Some(v) = l.strip_prefix("XDG_DESKTOP_DIR=") {
                let v = v.trim_matches('"').replace("$HOME", &home.to_string_lossy());
                return PathBuf::from(v);
            }
        }
    }
    home.join("Desktop")
}

#[derive(Clone)]
enum Target {
    Path(PathBuf),
    Loc(Loc),
    App(Box<DesktopEntry>),
    Builtin(&'static str),
    Volume(Volume),
}

#[derive(Clone)]
struct Item {
    key: String,
    name: String,
    target: Target,
    is_dir: bool,
    size: u64,
    mtime: i64,
    kind: String,
    icon32: Image,
    icon16: Image,
    alias: bool,
    /// Its label (0 = none), as on Mac OS 9.
    label: u8,
}

impl Item {
    fn path(&self) -> Option<&Path> {
        match &self.target {
            Target::Path(p) => Some(p),
            Target::Volume(v) if v.mounted => Some(&v.mount),
            _ => None,
        }
    }
    /// Where dropped things go when dropped on this item.
    fn drop_dir(&self) -> Option<PathBuf> {
        match &self.target {
            Target::Path(p) if self.is_dir => Some(p.clone()),
            Target::Volume(v) if v.mounted => Some(v.mount.clone()),
            Target::Loc(Loc::Trash) => Some(fsops::trash_files()),
            Target::Loc(l) => l.dir(),
            _ => None,
        }
    }
    fn movable(&self) -> bool {
        matches!(self.target, Target::Path(_))
    }
}

fn item_for_path(p: &Path, name: &str, apps: &[DesktopEntry]) -> Item {
    let lmd = std::fs::symlink_metadata(p);
    let alias = lmd.as_ref().map(|m| m.file_type().is_symlink()).unwrap_or(false);
    let md = std::fs::metadata(p).ok().or_else(|| lmd.ok());
    let is_dir = md.as_ref().map(|m| m.is_dir()).unwrap_or(false);
    let size = md.as_ref().map(|m| m.len()).unwrap_or(0);
    let mtime = md.as_ref().map(|m| m.mtime()).unwrap_or(0);
    let home = platinum::theme::home();
    let (kind, icon_name): (String, &str) = if is_dir {
        let icon = if p == home {
            "home-folder"
        } else if name == "Applications" {
            "applications-folder"
        } else if p.starts_with(platinum::theme::config_dir()) || name == ".config" {
            "sf-preferences"
        } else {
            "folder"
        };
        ("folder".into(), icon)
    } else {
        let (k, i) = xdg::file_kind(p);
        (k.into(), i)
    };
    let mut icon32 = icons::icon_or_doc(icon_name, 32);
    let mut icon16 = icons::icon_or_doc(icon_name, 16);
    let mut display = name.to_string();
    if name.ends_with(".desktop") {
        if let Some(e) = DesktopEntry::parse(p, name) {
            display = e.name.clone();
            if let Some(i) = e.icon_image(32) {
                icon32 = i;
            }
            if let Some(i) = e.icon_image(16) {
                icon16 = i;
            }
            let _ = apps;
            let label = get_label(p);
            if label > 0 {
                icon32 = tint(&icon32, label);
                icon16 = tint(&icon16, label);
            }
            return Item { key: name.to_string(), name: display, target: Target::Path(p.to_path_buf()), is_dir: false, size, mtime, kind: "application".into(), icon32, icon16, alias, label };
        }
    }
    let exec = md.as_ref().map(|m| m.permissions().mode() & 0o111 != 0 && !is_dir).unwrap_or(false);
    let kind = if exec && kind == "document" {
        icon32 = icons::icon_or_doc("application", 32);
        icon16 = icons::icon_or_doc("application", 16);
        "application program".to_string()
    } else {
        kind
    };
    let kind = if alias { format!("alias") } else { kind };
    let label = get_label(p);
    if label > 0 {
        icon32 = tint(&icon32, label);
        icon16 = tint(&icon16, label);
    }
    Item { key: name.to_string(), name: display, target: Target::Path(p.to_path_buf()), is_dir, size, mtime, kind, icon32, icon16, alias, label }
}

/// Mac OS 9's labels: (name, colour).
pub const LABELS: &[(&str, u32)] = &[
    ("None", 0),
    ("Essential", 0xFF_99_00),
    ("Hot", 0xDD_00_00),
    ("In Progress", 0xCC_00_99),
    ("Cool", 0x00_99_DD),
    ("Personal", 0x33_33_CC),
    ("Project 1", 0x00_88_33),
    ("Project 2", 0x88_55_22),
];
const LABEL_ATTR: &str = "user.neoos9.label";

/// A file's label, kept in an extended attribute so it moves with the file.
fn get_label(p: &Path) -> u8 {
    use std::os::unix::ffi::OsStrExt;
    let (Ok(cp), Ok(cn)) = (std::ffi::CString::new(p.as_os_str().as_bytes()), std::ffi::CString::new(LABEL_ATTR)) else { return 0 };
    let mut buf = [0u8; 4];
    let n = unsafe { libc::getxattr(cp.as_ptr(), cn.as_ptr(), buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
    if n <= 0 {
        return 0;
    }
    std::str::from_utf8(&buf[..n as usize]).ok().and_then(|t| t.trim().parse::<u8>().ok()).filter(|&l| (l as usize) < LABELS.len()).unwrap_or(0)
}

fn set_label(p: &Path, label: u8) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let cp = std::ffi::CString::new(p.as_os_str().as_bytes())?;
    let cn = std::ffi::CString::new(LABEL_ATTR)?;
    let r = if label == 0 {
        let r = unsafe { libc::removexattr(cp.as_ptr(), cn.as_ptr()) };
        if r != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ENODATA) { 0 } else { r }
    } else {
        let v = label.to_string();
        unsafe { libc::setxattr(cp.as_ptr(), cn.as_ptr(), v.as_ptr() as *const libc::c_void, v.len(), 0) }
    };
    if r == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

/// An icon coloured with a label, as Mac OS 9 did: its light parts take the
/// colour, its dark parts stay dark.
fn tint(img: &Image, label: u8) -> Image {
    let c = LABELS.get(label as usize).map(|l| l.1).unwrap_or(0);
    let (cr, cg, cb) = ((c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF);
    let mut out = img.clone();
    for p in out.px.iter_mut() {
        let a = *p >> 24;
        if a == 0 {
            continue;
        }
        let (r, g, b) = ((*p >> 16) & 0xFF, (*p >> 8) & 0xFF, *p & 0xFF);
        *p = (a << 24) | ((r * cr / 255) << 16) | ((g * cg / 255) << 8) | (b * cb / 255);
    }
    out
}

/// Text drawn slanted (aliases' names are in italics, as on Mac OS 9).
fn draw_italic(c: &mut platinum::Canvas, f: &font::Font, x: i32, base: i32, text: &str, color: u32) {
    let w = f.width(text) + 8;
    let (h, b) = (24, 17);
    let mut t = platinum::Canvas::new(w, h);
    f.draw(&mut t, 0, b, text, 0xFF00_0001);
    for y in 0..h {
        let shift = (b - y + 1).div_euclid(4);
        for xx in 0..w {
            if t.px[(y * w + xx) as usize] == 0xFF00_0001 {
                c.put(x + xx + shift, base - b + y, color);
            }
        }
    }
}

fn draw_name(c: &mut platinum::Canvas, f: &font::Font, x: i32, base: i32, text: &str, color: u32, italic: bool) {
    if italic {
        draw_italic(c, f, x, base, text, color);
    } else {
        f.draw(c, x, base, text, color);
    }
}

/// Turn a file's execute permission on (for everyone who can read it) or off.
fn set_executable(p: &Path, on: bool) -> std::io::Result<()> {
    let md = std::fs::metadata(p)?;
    let mut perm = md.permissions();
    let m = perm.mode();
    perm.set_mode(if on { m | ((m & 0o444) >> 2) | 0o100 } else { m & !0o111 });
    std::fs::set_permissions(p, perm)
}

fn special(key: &str, name: &str, target: Target, icon: &str) -> Item {
    let is_dir = matches!(target, Target::Loc(_) | Target::Volume(_));
    Item {
        key: key.into(),
        name: name.into(),
        target,
        is_dir,
        size: 0,
        mtime: 0,
        kind: if is_dir { "folder".into() } else { "application".into() },
        icon32: icons::icon_or_doc(icon, 32),
        icon16: icons::icon_or_doc(icon, 16),
        alias: false,
        label: 0,
    }
}

fn volume_item(v: &Volume) -> Item {
    let icon = if v.optical {
        "optical"
    } else if v.removable {
        "zip"
    } else {
        "disk"
    };
    let key = if v.mounted { format!("::vol:{}", v.mount.display()) } else { format!("::vol:dev:{}", v.device) };
    let mut it = special(&key, &v.name, Target::Volume(v.clone()), icon);
    it.kind = "disk".into();
    if !v.mounted {
        it.kind = "disk (not mounted: open it to mount)".into();
        it.icon32 = it.icon32.faded();
        it.icon16 = it.icon16.faded();
    }
    it
}

fn trash_item() -> Item {
    let full = fsops::trash_count() > 0;
    special("::trash", "Trash", Target::Loc(Loc::Trash), if full { "trash-full" } else { "trash-empty" })
}

fn load_loc(loc: &Loc, show_hidden: bool, apps: &[DesktopEntry]) -> Vec<Item> {
    let mut v = vec![];
    match loc {
        Loc::Apps => {
            for b in catalog::BUILTINS.iter().filter(|b| b.kind != catalog::Kind::Panel && b.id != "about") {
                let mut it = special(&format!("::builtin:{}", b.id), b.name, Target::Builtin(b.id), b.icon);
                it.icon32 = catalog::icon(b, 32);
                it.icon16 = catalog::icon(b, 16);
                it.kind = "application".into();
                v.push(it);
            }
            v.push(special("::panels", "Control Panels", Target::Loc(Loc::Panels), "control-panels"));
            for e in apps {
                let mut it = special(&format!("::app:{}", e.id), &e.name, Target::App(Box::new(e.clone())), "application");
                if let Some(i) = e.icon_image(32) {
                    it.icon32 = i;
                }
                if let Some(i) = e.icon_image(16) {
                    it.icon16 = i;
                }
                it.kind = e.folder().to_lowercase().to_string() + " application";
                v.push(it);
            }
        }
        Loc::Panels => {
            for b in catalog::panels() {
                let mut it = special(&format!("::builtin:{}", b.id), b.name, Target::Builtin(b.id), b.icon);
                it.icon32 = catalog::icon(b, 32);
                it.icon16 = catalog::icon(b, 16);
                it.kind = "control panel".into();
                v.push(it);
            }
        }
        Loc::Disks => {
            for vol in fsops::volumes().iter().filter(|v| v.removable) {
                v.push(volume_item(vol));
            }
        }
        Loc::Desktop => {
            let grouped = disks_folder();
            for vol in fsops::volumes().iter().filter(|v| !(grouped && v.removable)) {
                v.push(volume_item(vol));
            }
            if grouped {
                v.push(special("::disks", DISKS_NAME, Target::Loc(Loc::Disks), "sf-device-drivers"));
            }
            let home = platinum::theme::home();
            let mut h = item_for_path(&home, "Home", apps);
            h.key = "::home".into();
            h.name = std::env::var("USER").map(|u| format!("{u}'s Home")).unwrap_or_else(|_| "Home".into());
            v.push(h);
            v.push(special("::apps", "Applications", Target::Loc(Loc::Apps), "applications-folder"));
            let dd = desktop_dir();
            let _ = std::fs::create_dir_all(&dd);
            v.extend(read_dir_items(&dd, show_hidden, apps));
            v.push(trash_item());
        }
        Loc::Trash => {
            v.extend(read_dir_items(&fsops::trash_files(), true, apps));
        }
        Loc::Dir(p) => v.extend(read_dir_items(p, show_hidden, apps)),
    }
    v
}

fn read_dir_items(p: &Path, show_hidden: bool, apps: &[DesktopEntry]) -> Vec<Item> {
    let mut v = vec![];
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') && !show_hidden {
                continue;
            }
            v.push(item_for_path(&e.path(), &name, apps));
        }
    }
    v
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Icons,
    List,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Name,
    Date,
    Size,
    Kind,
}

struct Press {
    key: Option<String>,
    x: i32,
    y: i32,
    was_selected: bool,
    on_label: bool,
}

struct Folder {
    id: WinId,
    loc: Loc,
    desktop: bool,
    items: Vec<Item>,
    view: View,
    sort: Sort,
    sel: HashSet<String>,
    pos: HashMap<String, (i32, i32)>,
    scroll: (i32, i32),
    rename: Option<(String, TextBuf)>,
    rename_at: Option<(String, Instant)>,
    expanded: HashSet<PathBuf>,
    children: HashMap<PathBuf, Vec<Item>>,
    stamp: Option<SystemTime>,
    free: Option<(u64, u64)>,
    press: Option<Press>,
    marquee: Option<(i32, i32, i32, i32)>,
    type_buf: (String, Instant),
    size: (i32, i32),
    /// The desktop size icon positions were last fitted to (0 = not yet).
    fit_size: (i32, i32),
    /// The desktop: the main display's area (logical), where icons line up.
    desk_area: Option<Rect>,
    /// A tab of a window showing another tab now.
    tab_hidden: bool,
    /// Where the folder's view starts (below the window's tabs).
    top: i32,
}

enum Act {
    Open(Item),
    Info(Item),
    Transfer { paths: Vec<PathBuf>, dest: PathBuf, copy: bool },
    Trash(Vec<PathBuf>),
    Rename(PathBuf, String),
    Dropped { from: WinId, keys: Vec<String>, res: neoui::DragResult, press: (i32, i32) },
    /// Drag the selection (done by Seeker, which knows every window's
    /// folders for spring-loading).
    StartDrag { from: WinId, keys: Vec<String>, img: Image, hot: (i32, i32), press: (i32, i32) },
    Eject(Volume),
    Menu(String),
    SavePositions,
}

struct InfoWin {
    id: WinId,
    item: Item,
    name: TextBuf,
    size: Arc<Mutex<Option<(u64, u64)>>>,
    locked: bool,
    exec: bool,
    /// General Information, Sharing or Memory.
    pane: usize,
    /// Memory use of a program's running copies, and when it was measured.
    mem: Option<(std::time::Instant, String)>,
}

struct FindWin {
    id: WinId,
    query: TextBuf,
    results: Arc<Mutex<(Vec<PathBuf>, bool)>>,
    list: neoui::ListState,
    stop: Arc<AtomicBool>,
    icons: Vec<Image>,
    shown: usize,
}

struct Job {
    id: WinId,
    p: Arc<Mutex<Progress>>,
    refresh: Vec<WinId>,
}

pub struct Seeker {
    folders: Vec<Folder>,
    infos: Vec<InfoWin>,
    finds: Vec<FindWin>,
    jobs: Vec<Job>,
    owner: u32,
    apps: Vec<DesktopEntry>,
    clip_files: Vec<PathBuf>,
    bg: Option<(String, i32, i32, Image)>,
    show_hidden: bool,
    win_state: HashMap<String, (i32, i32, i32, i32, View, Sort)>,
    positions: HashMap<String, HashMap<String, (i32, i32)>>,
    last_scan: Instant,
    mounts_sig: String,
    /// Cheap check for plugged-in or mounted disks (mount table, block devices).
    mounts_key: u64,
    /// Disks being mounted in the background: (name, result) when done.
    mounting: Arc<Mutex<Vec<(String, Option<Result<PathBuf, String>>)>>>,
    trash_full: bool,
    /// A drag paused while a spring-loaded folder opens; resumed in `tick`.
    resume_drag: Option<Drag>,
    /// Windows that sprang open during the current drag (closed after it).
    sprung: Vec<WinId>,
    /// Where the next folder window zooms open from (logical root rect).
    zoom_from: Option<Rect>,
    /// A sprung window that hasn't drawn yet (the drag resumes after).
    spring_wait: Option<(WinId, Instant)>,
    /// Background tabs to reopen at start: (key of their window's shown
    /// folder, the tab's folder).
    restore_tabs: Vec<(String, Loc)>,
}

struct Drag {
    from: WinId,
    keys: Vec<String>,
    img: Image,
    hot: (i32, i32),
    press: (i32, i32),
}

// ---- persistence --------------------------------------------------------------

/// In a folder's saved icon positions: its icons were placed by hand, so it
/// is no longer kept in sort order (choosing a sort order again clears it).
const MOVED: &str = "::moved";

fn state_path() -> PathBuf {
    platinum::theme::config_dir().join("seeker-windows")
}
fn pos_path() -> PathBuf {
    platinum::theme::config_dir().join("seeker-positions")
}

impl Seeker {
    fn load_state(&mut self) -> Vec<Loc> {
        let mut open = vec![];
        if let Ok(t) = std::fs::read_to_string(state_path()) {
            for l in t.lines() {
                let f: Vec<&str> = l.split('\t').collect();
                if f.len() < 8 {
                    continue;
                }
                let n = |i: usize| f[i].parse::<i32>().unwrap_or(0);
                let view = if f[5] == "list" { View::List } else { View::Icons };
                let sort = match f[6] {
                    "date" => Sort::Date,
                    "size" => Sort::Size,
                    "kind" => Sort::Kind,
                    _ => Sort::Name,
                };
                self.win_state.insert(f[0].to_string(), (n(1), n(2), n(3), n(4), view, sort));
                if f[7] == "1" {
                    if let Some(l) = Loc::parse(f[0]) {
                        open.push(l);
                    }
                } else if let Some(main) = f[7].strip_prefix("t:") {
                    if let Some(l) = Loc::parse(f[0]) {
                        self.restore_tabs.push((main.to_string(), l));
                    }
                }
            }
        }
        if let Ok(t) = std::fs::read_to_string(pos_path()) {
            for l in t.lines() {
                let f: Vec<&str> = l.split('\t').collect();
                if f.len() == 4 {
                    let (x, y) = (f[2].parse().unwrap_or(0), f[3].parse().unwrap_or(0));
                    self.positions.entry(f[0].to_string()).or_default().insert(f[1].to_string(), (x, y));
                }
            }
        }
        open
    }

    fn save_state(&mut self, cx: &Cx) {
        if is_admin() {
            return;
        }
        for f in &self.folders {
            if f.desktop {
                continue;
            }
            let (x, y) = cx.window_origin(f.id);
            self.win_state.insert(f.loc.key(), (x, y, f.size.0, f.size.1, f.view, f.sort));
        }
        let open: HashSet<String> = self.folders.iter().filter(|f| !f.desktop && !f.tab_hidden).map(|f| f.loc.key()).collect();
        // Background tabs: "t:" and the key of the tab their window shows.
        let tabs: HashMap<String, String> = self
            .folders
            .iter()
            .filter(|f| f.tab_hidden)
            .filter_map(|f| self.folders.iter().find(|g| g.id == f.id && !g.tab_hidden).map(|g| (f.loc.key(), g.loc.key())))
            .collect();
        let mut out = String::new();
        for (k, (x, y, w, h, v, s)) in &self.win_state {
            let view = if *v == View::List { "list" } else { "icons" };
            let sort = match s {
                Sort::Name => "name",
                Sort::Date => "date",
                Sort::Size => "size",
                Sort::Kind => "kind",
            };
            let o = if open.contains(k) {
                "1".to_string()
            } else if let Some(m) = tabs.get(k) {
                format!("t:{m}")
            } else {
                "0".into()
            };
            out.push_str(&format!("{k}\t{x}\t{y}\t{w}\t{h}\t{view}\t{sort}\t{o}\n"));
        }
        let _ = std::fs::create_dir_all(platinum::theme::config_dir());
        let _ = std::fs::write(state_path(), out);
        for f in &self.folders {
            self.positions.insert(f.loc.key(), f.pos.clone());
        }
        let mut pos = String::new();
        for (loc, m) in &self.positions {
            for (k, (x, y)) in m {
                pos.push_str(&format!("{loc}\t{k}\t{x}\t{y}\n"));
            }
        }
        let _ = std::fs::write(pos_path(), pos);
    }
}

// ---- entry point -------------------------------------------------------------------

/// Hand paths to a running Seeker. Returns false if none is running.
pub fn deliver(paths: &[String]) -> bool {
    let Ok(x) = neoui::X::connect() else { return false };
    let a = x.atoms;
    let owner = x.conn.get_selection_owner(a._NEOOS9_SEEKER).ok().and_then(|c| c.reply().ok()).map(|r| r.owner).unwrap_or(0);
    if owner == 0 {
        return false;
    }
    let msg = if paths.is_empty() { "::activate".to_string() } else { paths.join("\n") };
    let _ = x.conn.change_property8(PropMode::APPEND, owner, a._NEOOS9_OPEN, a.UTF8_STRING, format!("{msg}\n").as_bytes());
    x.flush();
    true
}

pub fn run(args: Vec<String>) {
    let paths: Vec<String> = args.iter().filter(|a| !a.starts_with("--")).map(|a| std::fs::canonicalize(a).map(|p| p.to_string_lossy().to_string()).unwrap_or(a.clone())).collect();
    let admin = args.iter().any(|a| a == "--admin");
    if admin {
        // A separate Seeker for root: just the folders asked for, no desktop,
        // and its own settings folder seeded with the user's (so it looks the
        // same but never writes root-owned files into their home).
        ADMIN.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(user) = std::env::var_os("NEOOS9_USER_CONFIG") {
            let src = PathBuf::from(user).join("neoos9/settings.conf");
            let dst = platinum::theme::config_dir().join("neoos9");
            let _ = std::fs::create_dir_all(&dst);
            let _ = std::fs::copy(src, dst.join("settings.conf"));
        }
    } else if deliver(&paths) {
        return;
    }
    neoui::run("Seeker", "NeoOS9-Seeker", Some(icons::logo(32)), move |cx| {
        let x = cx.x.clone();
        let owner = x.conn.generate_id().unwrap();
        let _ = x.conn.create_window(0, owner, x.root, -10, -10, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE));
        if !admin {
            let _ = x.conn.set_selection_owner(owner, x.atoms._NEOOS9_SEEKER, x11rb::CURRENT_TIME);
            let _ = x.conn.change_window_attributes(x.root, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY));
        }
        let mut s = Seeker {
            folders: vec![],
            infos: vec![],
            finds: vec![],
            jobs: vec![],
            owner,
            apps: vec![],
            clip_files: vec![],
            bg: None,
            show_hidden: { set_desk_top(&cx.settings); cx.settings.bool_or("show-hidden", false) },
            win_state: HashMap::new(),
            positions: HashMap::new(),
            last_scan: Instant::now(),
            mounts_sig: String::new(),
            mounts_key: 0,
            mounting: Arc::new(Mutex::new(vec![])),
            trash_full: fsops::trash_count() > 0,
            resume_drag: None,
            sprung: vec![],
            zoom_from: None,
            spring_wait: None,
            restore_tabs: vec![],
        };
        let reopen = s.load_state();
        s.mounts_sig = mounts_sig();
        let (sw, sh) = x.screen_size();
        let (sw, sh) = (sw / cx.scale, sh / cx.scale);
        if !admin {
            let id = cx.open_window(WindowSpec::new("Desktop", sw, sh).kind(WinKind::Desktop).at(0, 0).bg(gray(6)));
            s.add_folder(cx, id, Loc::Desktop, true);
        }
        if !admin && cx.settings.bool_or("seeker-restore-windows", true) {
            for l in reopen {
                if matches!(&l, Loc::Dir(p) if !p.exists()) {
                    continue;
                }
                s.open_loc(cx, l);
            }
            for (main, l) in std::mem::take(&mut s.restore_tabs) {
                if matches!(&l, Loc::Dir(p) if !p.exists()) {
                    continue;
                }
                if let Some(id) = s.folders.iter().find(|f| !f.desktop && f.loc.key() == main).map(|f| f.id) {
                    s.new_tab(cx, id, l, false, true);
                }
            }
        }
        for p in paths {
            s.open_path(cx, Path::new(&p));
        }
        cx.set_timer(1500);
        s
    });
}

fn mounts_sig() -> String {
    fsops::volumes().iter().map(|v| if v.mounted { v.mount.display().to_string() } else { v.device.clone() }).collect::<Vec<_>>().join("|")
}

/// Changes when something is mounted or a disk is plugged in, without
/// running anything.
fn mounts_key() -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::fs::read_to_string("/proc/self/mounts").unwrap_or_default().hash(&mut h);
    if let Ok(rd) = std::fs::read_dir("/sys/class/block") {
        let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        names.sort();
        names.hash(&mut h);
    }
    h.finish()
}

impl Seeker {
    fn apps(&mut self) -> &[DesktopEntry] {
        if self.apps.is_empty() {
            self.apps = xdg::applications();
        }
        &self.apps
    }

    fn add_folder(&mut self, cx: &mut Cx, id: WinId, loc: Loc, desktop: bool) {
        let state = self.win_state.get(&loc.key()).copied();
        let mut f = Folder {
            id,
            loc: loc.clone(),
            desktop,
            items: vec![],
            view: state.map(|s| s.4).unwrap_or(if matches!(loc, Loc::Apps | Loc::Panels) { View::Icons } else { View::Icons }),
            sort: state.map(|s| s.5).unwrap_or(Sort::Name),
            sel: HashSet::new(),
            pos: self.positions.get(&loc.key()).cloned().unwrap_or_default(),
            scroll: (0, 0),
            rename: None,
            rename_at: None,
            expanded: HashSet::new(),
            children: HashMap::new(),
            stamp: None,
            free: None,
            press: None,
            marquee: None,
            type_buf: (String::new(), Instant::now()),
            size: cx.size(id),
            fit_size: (0, 0),
            desk_area: None,
            tab_hidden: false,
            top: 0,
        };
        if matches!(loc, Loc::Apps) {
            let _ = self.apps();
        }
        f.reload(&self.apps, self.show_hidden);
        self.folders.push(f);
    }

    fn open_loc(&mut self, cx: &mut Cx, loc: Loc) {
        if let Some(i) = self.folders.iter().position(|f| f.loc == loc && !f.desktop) {
            if self.folders[i].tab_hidden {
                self.select_tab(cx, i);
            }
            cx.activate(self.folders[i].id);
            return;
        }
        let title = loc.title();
        let st = self.win_state.get(&loc.key()).copied();
        let n = self.folders.len() as i32;
        let (x, y, w, h) = match st {
            Some((x, y, w, h, _, _)) if w > 100 && h > 80 => (x, y, w, h),
            _ => (110 + (n % 6) * 22, 60 + (n % 6) * 22, 460, 300),
        };
        let icon = match &loc {
            Loc::Trash => icons::icon("trash-empty", 32),
            Loc::Apps => icons::icon("applications-folder", 32),
            _ => icons::icon("folder", 32),
        };
        if let Some(from) = self.zoom_from.take() {
            cx.zoom_rects(from, Rect::new(x, y, w, h));
        }
        let id = cx.open_window(WindowSpec::new(&title, w, h).at(x, y).min(200, 120).icon(icon));
        self.add_folder(cx, id, loc, false);
    }

    fn open_path(&mut self, cx: &mut Cx, p: &Path) {
        if p.as_os_str() == "::activate" {
            if let Some(f) = self.folders.iter().find(|f| !f.desktop) {
                cx.activate(f.id);
            } else {
                self.open_loc(cx, Loc::Dir(platinum::theme::home()));
            }
            return;
        }
        if p.is_dir() {
            self.open_loc(cx, Loc::Dir(p.to_path_buf()));
        } else if p.exists() {
            // Reveal: open the parent with the file selected.
            if let Some(parent) = p.parent() {
                self.open_loc(cx, Loc::Dir(parent.to_path_buf()));
                let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if let Some(f) = self.folders.iter_mut().find(|f| f.loc == Loc::Dir(parent.to_path_buf())) {
                    f.sel = [name].into_iter().collect();
                }
            }
        }
    }

    fn open_item(&mut self, cx: &mut Cx, it: &Item) {
        match &it.target {
            Target::Path(p) => {
                if it.is_dir {
                    let real = std::fs::canonicalize(p).unwrap_or(p.clone());
                    self.open_loc(cx, Loc::Dir(real));
                } else if fsops::trash_files().starts_with(p.parent().unwrap_or(Path::new(""))) && p.starts_with(fsops::trash_files()) {
                    cx.alert(None, "info", "note", &format!("“{}” is in the Trash.", it.name), "To use it, drag it out of the Trash first, or choose Put Away from the File menu.", &["OK"]);
                } else if xdg::is_program(p) && !xdg::is_executable(p) {
                    cx.alert(None, &format!("allowrun:{}", p.display()), "caution", &format!("“{}” is a program, but it isn't allowed to run.", it.name), "Allow it to run only if you trust where it came from. You can change this later in Get Info.", &["Allow and Open", "Cancel"]);
                } else if crate::apps::archive::is_archive(p) && p.extension().and_then(|e| e.to_str()) != Some("iso") {
                    // Archives open in Archive Utility, to look inside or expand.
                    snd(Snd::Launch);
                    let mut a = crate::catalog::argv("archive");
                    a.push(p.to_string_lossy().to_string());
                    let _ = xdg::spawn(&a, None);
                } else {
                    snd(Snd::Launch);
                    xdg::open_file(p);
                }
            }
            Target::Loc(l) => self.open_loc(cx, l.clone()),
            Target::App(e) => {
                snd(Snd::Launch);
                let _ = e.launch(&[]);
            }
            Target::Builtin(id) => {
                snd(Snd::Launch);
                catalog::launch(id)
            }
            Target::Volume(v) if v.mounted => self.open_loc(cx, Loc::Dir(v.mount.clone())),
            Target::Volume(v) => {
                // Mount it in the background, then open it.
                let mut g = self.mounting.lock().unwrap();
                if g.iter().any(|(n, r)| n == &v.name && r.is_none()) {
                    return;
                }
                g.push((v.name.clone(), None));
                drop(g);
                let (list, v) = (self.mounting.clone(), v.clone());
                std::thread::spawn(move || {
                    let r = fsops::mount(&v);
                    if let Some(e) = list.lock().unwrap().iter_mut().find(|(n, r)| n == &v.name && r.is_none()) {
                        e.1 = Some(r);
                    }
                });
                cx.set_timer(150);
            }
        }
    }

    /// The folder a window shows (its selected tab).
    fn folder_idx(&self, id: WinId) -> Option<usize> {
        self.folders.iter().position(|f| f.id == id && !f.tab_hidden)
    }

    /// A window's tabs, in order (indices into `folders`).
    fn tabs_of(&self, win: WinId) -> Vec<usize> {
        self.folders.iter().enumerate().filter(|(_, f)| f.id == win && !f.desktop).map(|(i, _)| i).collect()
    }

    /// Open `loc` as a new tab of `win` (with `dedupe`, show its tab if it
    /// has one already).
    fn new_tab(&mut self, cx: &mut Cx, win: WinId, loc: Loc, select: bool, dedupe: bool) {
        if let Some(i) = self.tabs_of(win).into_iter().find(|&i| dedupe && self.folders[i].loc == loc) {
            if select {
                self.select_tab(cx, i);
            }
            return;
        }
        let before = self.folder_idx(win);
        self.add_folder(cx, win, loc, false);
        let n = self.folders.len() - 1;
        if select {
            self.select_tab(cx, n);
        } else {
            self.folders[n].tab_hidden = true;
            if let Some(b) = before {
                self.folders[b].tab_hidden = false;
            }
        }
        snd(Snd::NewFolder);
        cx.redraw(win);
    }

    /// Show tab `i` in its window.
    fn select_tab(&mut self, cx: &mut Cx, i: usize) {
        let win = self.folders[i].id;
        for j in self.tabs_of(win) {
            self.folders[j].tab_hidden = j != i;
        }
        let title = self.folders[i].loc.title();
        cx.set_title(win, &title);
        cx.redraw(win);
    }

    /// Close one tab; the last one closes its window.
    fn close_tab(&mut self, cx: &mut Cx, i: usize) {
        let win = self.folders[i].id;
        let tabs = self.tabs_of(win);
        if tabs.len() <= 1 {
            self.close(cx, win);
            return;
        }
        let pos = tabs.iter().position(|&t| t == i).unwrap_or(0);
        let was_shown = !self.folders[i].tab_hidden;
        self.save_state(cx);
        self.folders.remove(i);
        if was_shown {
            let tabs = self.tabs_of(win);
            let next = tabs[pos.min(tabs.len() - 1)];
            self.select_tab(cx, next);
        }
        cx.redraw(win);
    }

    /// The tabs along the top of a window with more than one: Platinum
    /// folder tabs, the selected one joined to the window below it.
    fn tab_bar(&mut self, ui: &mut Ui, win: WinId) {
        let tabs = self.tabs_of(win);
        let shown = tabs.len() >= 2;
        for &i in &tabs {
            self.folders[i].top = if shown { TAB_H } else { 0 };
        }
        if !shown {
            return;
        }
        let w = ui.w;
        let c = &mut *ui.c;
        c.fill(Rect::new(0, 0, w, TAB_H), gray(0xA));
        c.hline(0, w - 1, TAB_H - 1, BLACK);
        let add = Rect::new(w - 24, 3, 18, TAB_H - 4);
        let n = tabs.len() as i32;
        let tw = ((w - 32) / n).clamp(60, 190);
        let f = font::views();
        let mut acts: Vec<(usize, bool)> = vec![];
        let (mx, my) = ui.mouse();
        for (k, &i) in tabs.iter().enumerate() {
            let fo = &self.folders[i];
            let sel = !fo.tab_hidden;
            let x0 = 4 + k as i32 * (tw - 6);
            let r = Rect::new(x0, 3, tw, TAB_H - 3);
            // Slanted sides, like a file folder's tab.
            let body = if sel { gray(0xD) } else { gray(0xB) };
            let c = &mut *ui.c;
            for y in 0..r.h {
                let inset = (r.h - y) / 3;
                c.hline(r.x + inset, r.right() - 1 - inset, r.y + y, body);
                c.put(r.x + inset, r.y + y, BLACK);
                c.put(r.right() - 1 - inset, r.y + y, BLACK);
                if y > 0 && sel {
                    c.put(r.x + inset + 1, r.y + y, WHITE);
                }
            }
            let top_in = r.h / 3;
            c.hline(r.x + top_in, r.right() - 1 - top_in, r.y, BLACK);
            if sel {
                c.hline(r.x + top_in + 1, r.right() - 2 - top_in, r.y + 1, WHITE);
                // Open into the window below.
                c.hline(r.x + 1, r.right() - 2, TAB_H - 1, gray(0xD));
            }
            // A little close box, then the folder's icon and name.
            let cb = Rect::new(r.x + top_in + 5, r.y + 5, 9, 9);
            c.fill(cb, body);
            c.outline(cb, if sel { BLACK } else { gray(6) });
            if let Some(ic) = icons::icon(if fo.loc == Loc::Trash { "trash-empty" } else { "folder" }, 16) {
                c.image(&ic, cb.right() + 4, r.y + 1);
            }
            let tx = cb.right() + 23;
            let label = f.truncate(&fo.loc.title(), r.right() - top_in - 4 - tx);
            f.draw(c, tx, r.y + 13, &label, if sel { BLACK } else { gray(4) });
            if ui.pressed_in(cb.inset(-2)) {
                acts.push((i, true));
            } else if ui.pressed_in(r) && !sel && !(mx >= add.x && my < TAB_H) {
                acts.push((i, false));
            }
        }
        // The new tab button.
        let down = ui.mouse_down() && ui.hover(add);
        ui.c.fill(add, if down { gray(8) } else { gray(0xC) });
        ui.c.outline(add, BLACK);
        let (ax, ay) = (add.x + add.w / 2, add.y + add.h / 2);
        ui.c.hline(ax - 3, ax + 3, ay, BLACK);
        ui.c.vline(ax, ay - 3, ay + 3, BLACK);
        let add_click = ui.clicked(add, 77);
        for (i, close) in acts {
            if close {
                self.close_tab(ui.cx, i);
            } else {
                self.select_tab(ui.cx, i);
            }
            ui.cancel_press();
            return;
        }
        if add_click {
            let loc = self.folder_idx(win).map(|i| self.folders[i].loc.clone()).filter(|l| l.dir().is_some()).unwrap_or(Loc::Dir(platinum::theme::home()));
            self.new_tab(ui.cx, win, loc, true, false);
        }
    }

    fn refresh_all(&mut self) {
        let apps = self.apps.clone();
        for f in self.folders.iter_mut() {
            f.reload(&apps, self.show_hidden);
        }
    }

    fn open_info(&mut self, cx: &mut Cx, it: Item) {
        if let Some(i) = self.infos.iter().find(|i| i.item.key == it.key && i.item.path() == it.path()) {
            cx.activate(i.id);
            return;
        }
        let size = Arc::new(Mutex::new(None));
        if let Some(p) = it.path().map(|p| p.to_path_buf()) {
            let s2 = size.clone();
            std::thread::spawn(move || {
                let stop = AtomicBool::new(false);
                let r = fsops::tree_size(&p, &stop);
                *s2.lock().unwrap() = Some(r);
            });
        }
        let locked = it.path().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.permissions().mode() & 0o200 == 0).unwrap_or(false);
        let n = self.infos.len() as i32;
        let id = cx.open_window(WindowSpec::new(&format!("{} Info", it.name), 340, 370).fixed().at(160 + n * 20, 80 + n * 20));
        cx.set_timer(300);
        let exec = it.path().map(xdg::is_executable).unwrap_or(false);
        self.infos.push(InfoWin { id, name: TextBuf::new(&it.name), item: it, size, locked, exec, pane: 0, mem: None });
    }

    #[allow(dead_code)]
    fn open_find(&mut self, cx: &mut Cx) {
        let id = cx.open_window(WindowSpec::new("Find", 480, 360).min(360, 240));
        self.finds.push(FindWin {
            id,
            query: TextBuf::new(""),
            results: Arc::new(Mutex::new((vec![], false))),
            list: neoui::ListState::default(),
            stop: Arc::new(AtomicBool::new(false)),
            icons: vec![],
            shown: 0,
        });
    }

    fn start_transfer(&mut self, cx: &mut Cx, paths: Vec<PathBuf>, dest: PathBuf, copy: bool) {
        let paths: Vec<PathBuf> = paths.into_iter().filter(|p| p.parent() != Some(dest.as_path()) || copy).filter(|p| !dest.starts_with(p)).collect();
        if paths.is_empty() {
            return;
        }
        snd(Snd::Drop);
        // Quick same-disk moves happen right away.
        if !copy && paths.iter().all(|p| fsops::same_device(p, &dest)) {
            let mut err = None;
            for p in &paths {
                let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let target = dest.join(&name);
                if target.exists() {
                    err = Some(format!("An item named “{name}” already exists in this location."));
                    continue;
                }
                if let Err(e) = std::fs::rename(p, &target) {
                    err = Some(format!("“{name}” could not be moved: {e}"));
                }
            }
            if let Some(e) = err {
                cx.alert(None, "err", "caution", &e, "", &["OK"]);
            }
            self.refresh_all();
            cx.redraw_all();
            return;
        }
        let p = fsops::start_transfer(paths, dest, !copy);
        let (sw, _) = cx.x.screen_size();
        let id = cx.open_window(WindowSpec::new("", 380, 110).kind(WinKind::Dialog).fixed().at(sw / cx.scale / 2 - 190, 140).no_close());
        self.jobs.push(Job { id, p, refresh: vec![] });
        cx.set_timer(100);
    }

    fn trash_paths(&mut self, cx: &mut Cx, paths: Vec<PathBuf>) {
        let mut errs = vec![];
        for p in &paths {
            if p.starts_with(fsops::trash_files()) {
                continue;
            }
            if let Err(e) = fsops::trash(p) {
                errs.push(format!("{}: {e}", p.display()));
            }
        }
        if !errs.is_empty() {
            cx.alert(None, "err", "stop", "Some items could not be moved to the Trash.", &errs.join("\n"), &["OK"]);
        } else {
            snd(Snd::Trash);
        }
        self.refresh_all();
        cx.redraw_all();
    }

    fn selected_items(&self, win: WinId) -> Vec<Item> {
        match self.folder_idx(win) {
            Some(i) => {
                let f = &self.folders[i];
                f.all_items().into_iter().filter(|it| f.sel.contains(&it.key)).collect()
            }
            None => vec![],
        }
    }

    fn handle(&mut self, cx: &mut Cx, win: WinId, act: Act) {
        match act {
            Act::Open(it) => {
                self.zoom_from = self.icon_screen_rect(cx, win, &it.key);
                self.open_item(cx, &it);
                self.zoom_from = None;
            }
            Act::Info(it) => self.open_info(cx, it),
            Act::Transfer { paths, dest, copy } => self.start_transfer(cx, paths, dest, copy),
            Act::Trash(paths) => self.trash_paths(cx, paths),
            Act::Eject(v) => {
                snd(Snd::DiskEject);
                if let Err(e) = fsops::eject(&v) {
                    cx.alert(None, "err", "stop", &format!("The disk “{}” could not be ejected.", v.name), &e, &["OK"]);
                }
                self.refresh_all();
            }
            Act::Rename(p, new) => {
                let new = new.trim().replace('/', ":");
                if new.is_empty() {
                    return;
                }
                let dest = p.parent().unwrap_or(Path::new("/")).join(&new);
                if dest == p {
                    return;
                }
                if dest.exists() {
                    cx.alert(None, "err", "caution", &format!("The name “{new}” is already taken."), "Please use a different name.", &["OK"]);
                } else if let Err(e) = std::fs::rename(&p, &dest) {
                    cx.alert(None, "err", "stop", "The item could not be renamed.", &e.to_string(), &["OK"]);
                } else if let Some(i) = self.folder_idx(win) {
                    let f = &mut self.folders[i];
                    let oldk = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    if let Some(pos) = f.pos.remove(&oldk) {
                        f.pos.insert(new.clone(), pos);
                    }
                    f.sel = [new].into_iter().collect();
                }
                self.refresh_all();
            }
            Act::Dropped { from, keys, res, press } => self.dropped(cx, from, keys, res, press),
            Act::StartDrag { from, keys, img, hot, press } => self.drag(cx, Drag { from, keys, img, hot, press }),
            Act::Menu(id) => self.menu(cx, win, &id),
            Act::SavePositions => self.save_state(cx),
        }
        cx.redraw_all();
    }

    /// An icon's rect on screen (logical root coordinates), in icon views.
    fn icon_screen_rect(&self, cx: &Cx, win: WinId, key: &str) -> Option<Rect> {
        let f = &self.folders[self.folder_idx(win)?];
        let r = f.icon_local_rect(key)?;
        let (ox, oy) = cx.window_origin(win);
        Some(r.offset(ox, oy))
    }

    /// Drag icons, springing folders open when the pointer rests on them
    /// (Mac OS 9's spring-loaded folders).
    fn drag(&mut self, cx: &mut Cx, d: Drag) {
        let delay = cx.settings.int_or("spring-delay", 900).max(0) as u64;
        let s = cx.scale;
        let mut targets: Vec<(WinId, Item)> = vec![];
        let mut rects: Vec<(WinId, Rect)> = vec![];
        for f in &self.folders {
            if f.view != View::Icons || f.tab_hidden {
                continue;
            }
            let (ox, oy) = cx.window_origin(f.id);
            for it in &f.items {
                if (f.id == d.from && d.keys.contains(&it.key)) || it.drop_dir().is_none() {
                    continue;
                }
                if !matches!(it.target, Target::Loc(Loc::Dir(_)) | Target::Path(_) | Target::Volume(_)) || matches!(&it.target, Target::Path(_) if !it.is_dir) {
                    continue;
                }
                if let Some(r) = f.icon_local_rect(&it.key) {
                    let r = r.offset(ox, oy);
                    rects.push((f.id, Rect::new(r.x * s, r.y * s, r.w * s, r.h * s)));
                    targets.push((f.id, it.clone()));
                }
            }
        }
        let res = cx.drag_image_spring(&d.img, d.hot.0, d.hot.1, &rects, delay);
        if let Some(i) = res.spring {
            let (win, it) = targets.swap_remove(i);
            let before: Vec<WinId> = self.folders.iter().map(|f| f.id).collect();
            snd(Snd::Launch);
            self.zoom_from = self.icon_screen_rect(cx, win, &it.key);
            self.open_item(cx, &it);
            self.zoom_from = None;
            for f in &self.folders {
                if !before.contains(&f.id) {
                    self.sprung.push(f.id);
                    self.spring_wait = Some((f.id, Instant::now()));
                }
            }
            // Pick the drag up again once the new window has drawn.
            self.resume_drag = Some(d);
            cx.set_timer(60);
            return;
        }
        self.dropped(cx, d.from, d.keys, res, d.press);
        self.close_sprung(cx);
    }

    fn close_sprung(&mut self, cx: &mut Cx) {
        for id in std::mem::take(&mut self.sprung) {
            if self.folder_idx(id).is_some() {
                Seeker::close(self, cx, id);
            }
        }
    }

    fn dropped(&mut self, cx: &mut Cx, from: WinId, keys: Vec<String>, res: neoui::DragResult, press: (i32, i32)) {
        if res.cancelled {
            return;
        }
        let Some(src_i) = self.folder_idx(from) else { return };
        let src_items: Vec<Item> = self.folders[src_i].all_items().into_iter().filter(|i| keys.contains(&i.key)).collect();
        let paths: Vec<PathBuf> = src_items.iter().filter(|i| i.movable()).filter_map(|i| i.path().map(|p| p.to_path_buf())).collect();
        let Some(target) = res.target else { return };
        let Some(ti) = self.folder_idx(target) else {
            // Dropped on another program: nothing to do without XDND.
            return;
        };
        let s = cx.scale;
        let (ox, oy) = cx.window_origin(target);
        let (lx, ly) = (res.root_x / s - ox, res.root_y / s - oy);
        let on = self.folders[ti].item_at(lx, ly).filter(|it| !keys.contains(&it.key) || ti != src_i);
        // Dropped on a disk, folder or the Trash?
        if let Some(it) = on {
            if let Target::Loc(Loc::Trash) = it.target {
                // Dragging a disk to the Trash ejects it.
                for i in &src_items {
                    if let Target::Volume(v) = &i.target {
                        if v.removable {
                            let v = v.clone();
                            self.handle(cx, from, Act::Eject(v));
                        }
                    }
                }
                if !paths.is_empty() {
                    self.trash_paths(cx, paths);
                }
                return;
            }
            if let Some(dir) = it.drop_dir() {
                if !paths.is_empty() {
                    let copy = res.copy || !paths.iter().all(|p| fsops::same_device(p, &dir));
                    self.start_transfer(cx, paths, dir, copy);
                }
                return;
            }
            if let Target::App(e) = &it.target {
                let _ = e.launch(&paths);
                return;
            }
        }
        if ti == src_i {
            // Rearrange icons within the window.
            let f = &mut self.folders[ti];
            if f.view == View::Icons {
                if !f.desktop {
                    f.pos.insert(MOVED.into(), (0, 0));
                }
                let (dx, dy) = (lx - press.0, ly - press.1);
                for k in &keys {
                    if let Some(&(x, y)) = f.layout_pos(k) {
                        f.pos.insert(k.clone(), (x + dx, y + dy));
                    }
                }
                f.fix_overlaps(&keys);
                self.save_state(cx);
            }
            return;
        }
        let Some(dir) = self.folders[ti].loc.dir() else { return };
        if paths.is_empty() {
            return;
        }
        let copy = res.copy || !paths.iter().all(|p| fsops::same_device(p, &dir));
        // Place the items where they were dropped.
        {
            let f = &mut self.folders[ti];
            let (sx, sy) = f.scroll;
            if !f.desktop && f.view == View::Icons {
                f.pos.insert(MOVED.into(), (0, 0));
            }
            for (k, p) in paths.iter().enumerate() {
                let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                f.pos.insert(name, (lx + sx - CELL_W / 2 + k as i32 * 12, ly + sy - 20 + k as i32 * 12));
            }
            if snap_to_grid() && f.view == View::Icons {
                let names: Vec<String> = paths.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).collect();
                f.snap(&names);
            }
        }
        self.start_transfer(cx, paths, dir, copy);
    }

    fn special_menu(&self) -> Menu {
        let mut items = vec![MenuItem::new("s.empty_trash", "Empty Trash…").enabled(self.trash_full), MenuItem::sep(), MenuItem::new("s.eject", "Eject").key("E"), MenuItem::sep()];
        items.extend(crate::menubar::power_items());
        Menu::new("Special", items)
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        let sel = self.selected_items(win);
        let fi = self.folder_idx(win).or_else(|| self.folders.iter().position(|f| f.desktop));
        let cur_dir = fi.and_then(|i| self.folders[i].loc.dir());
        match id {
            "s.new_window" => self.open_loc(cx, Loc::Dir(platinum::theme::home())),
            "s.new_tab" => {
                // A new tab of this window (from the desktop: a new window).
                match self.folder_idx(win).filter(|&i| !self.folders[i].desktop) {
                    Some(i) => {
                        let loc = Some(self.folders[i].loc.clone()).filter(|l| l.dir().is_some()).unwrap_or(Loc::Dir(platinum::theme::home()));
                        self.new_tab(cx, win, loc, true, false);
                    }
                    None => self.open_loc(cx, Loc::Dir(platinum::theme::home())),
                }
            }
            "s.open_tab" => {
                // Folders in the selection, as tabs of this window.
                let dirs: Vec<Loc> = sel.iter().filter_map(|it| it.drop_dir()).map(Loc::Dir).collect();
                let host = self.folder_idx(win).filter(|&i| !self.folders[i].desktop).map(|i| self.folders[i].id);
                for (k, l) in dirs.into_iter().enumerate() {
                    match host {
                        Some(h) => self.new_tab(cx, h, l, k == 0, true),
                        None => self.open_loc(cx, l),
                    }
                }
            }
            "s.next_tab" | "s.prev_tab" => {
                let tabs = self.tabs_of(win);
                if let Some(p) = self.folder_idx(win).and_then(|i| tabs.iter().position(|&t| t == i)) {
                    let n = tabs.len();
                    if n > 1 {
                        let q = if id == "s.next_tab" { (p + 1) % n } else { (p + n - 1) % n };
                        self.select_tab(cx, tabs[q]);
                    }
                }
            }
            "s.new_folder" => {
                if let Some(d) = cur_dir {
                    match fsops::new_folder(&d) {
                        Ok(p) => {
                            snd(Snd::NewFolder);
                            self.refresh_all();
                            if let Some(i) = fi {
                                let f = &mut self.folders[i];
                                let name = p.file_name().unwrap().to_string_lossy().to_string();
                                f.sel = [name.clone()].into_iter().collect();
                                let mut b = TextBuf::new(&name);
                                b.select_all();
                                f.rename = Some((name, b));
                            }
                        }
                        Err(e) => cx.alert(None, "err", "stop", "The folder could not be created.", &e.to_string(), &["OK"]),
                    }
                }
            }
            "s.quicklook" | "s.compress" | "s.expand" => {
                let paths: Vec<String> = sel.iter().filter_map(|i| i.path().map(|p| p.to_string_lossy().to_string())).collect();
                if !paths.is_empty() {
                    let mut a = crate::catalog::argv(if id == "s.quicklook" { "quicklook" } else { "archive" });
                    match id {
                        "s.compress" => a.push("--compress".into()),
                        "s.expand" => a.push("--expand".into()),
                        _ => {}
                    }
                    a.extend(paths);
                    let _ = xdg::spawn(&a, None);
                }
            }
            "s.open" => {
                for it in sel {
                    self.open_item(cx, &it);
                }
            }
            "s.close" => {
                if let Some(i) = self.folder_idx(win) {
                    if self.tabs_of(win).len() > 1 {
                        self.close_tab(cx, i);
                    } else if !self.folders[i].desktop {
                        self.close(cx, win);
                    }
                } else {
                    self.close(cx, win);
                }
            }
            "s.close_all" => {
                let ids: Vec<WinId> = self.folders.iter().filter(|f| !f.desktop).map(|f| f.id).collect();
                for id in ids {
                    self.close(cx, id);
                }
            }
            "s.info" => {
                for it in sel {
                    self.open_info(cx, it);
                }
            }
            "s.connect" => crate::servers::open(None),
            l if l.starts_with("s.label:") => {
                let n: u8 = l["s.label:".len()..].parse().unwrap_or(0);
                for it in sel {
                    if let Some(p) = it.path() {
                        if let Err(e) = set_label(p, n) {
                            cx.alert(None, "err", "stop", &format!("“{}” couldn't be labelled.", it.name), &format!("This disk may not support labels ({e})."), &["OK"]);
                            break;
                        }
                    }
                }
                self.refresh_all();
                cx.redraw_all();
            }
            "s.duplicate" => {
                for it in sel {
                    if let (Target::Path(p), true) = (&it.target, it.movable()) {
                        if let Err(e) = fsops::duplicate(p) {
                            cx.alert(None, "err", "stop", "The item could not be duplicated.", &e.to_string(), &["OK"]);
                        }
                    }
                }
                self.refresh_all();
            }
            "s.alias" => {
                for it in sel {
                    if let Some(p) = it.path() {
                        let _ = fsops::make_alias(p);
                    }
                }
                self.refresh_all();
            }
            "s.trash" => {
                let mut paths = vec![];
                for it in &sel {
                    if let Target::Volume(v) = &it.target {
                        if v.removable {
                            let v = v.clone();
                            self.handle(cx, win, Act::Eject(v));
                        }
                    } else if it.movable() {
                        paths.push(it.path().unwrap().to_path_buf());
                    }
                }
                if !paths.is_empty() {
                    self.trash_paths(cx, paths);
                }
            }
            "s.put_away" => {
                for it in sel {
                    if let Some(p) = it.path() {
                        if p.starts_with(fsops::trash_files()) {
                            if let Err(e) = fsops::put_away(&it.key) {
                                cx.alert(None, "err", "stop", &format!("“{}” could not be put away.", it.name), &e.to_string(), &["OK"]);
                            }
                        } else if let Target::Volume(v) = &it.target {
                            let v = v.clone();
                            self.handle(cx, win, Act::Eject(v));
                        }
                    }
                }
                self.refresh_all();
            }
            // Sherlock does the finding (by name or contents, anywhere).
            "s.find" => {
                let _ = xdg::spawn(&crate::catalog::argv("sherlock"), None);
            }
            "s.empty_trash" => {
                let n = fsops::trash_count();
                cx.alert(None, "empty_trash", "caution", &format!("The Trash contains {n} item{}. Are you sure you want to permanently remove these items?", if n == 1 { "" } else { "s" }), "You cannot undo this action.", &["OK", "Cancel"]);
            }
            "s.eject" => {
                for it in sel {
                    if let Target::Volume(v) = &it.target {
                        if v.removable {
                            let v = v.clone();
                            self.handle(cx, win, Act::Eject(v));
                        }
                    }
                }
            }
            "s.parent" => {
                if let Some(i) = fi {
                    if let Loc::Dir(p) = &self.folders[i].loc {
                        if let Some(par) = p.parent() {
                            let par = par.to_path_buf();
                            self.open_loc(cx, Loc::Dir(par));
                        }
                    }
                }
            }
            "s.home" => self.open_loc(cx, Loc::Dir(platinum::theme::home())),
            "s.apps" => self.open_loc(cx, Loc::Apps),
            "s.disk" => self.open_loc(cx, Loc::Dir(PathBuf::from("/"))),
            "s.desktop_folder" => self.open_loc(cx, Loc::Dir(desktop_dir())),
            "s.trash_window" => self.open_loc(cx, Loc::Trash),
            "s.admin" => {
                // The selected folder, or this window's.
                let dir = sel.iter().find(|i| i.is_dir).and_then(|i| i.path().map(|p| p.to_path_buf())).or(cur_dir);
                if let Some(d) = dir {
                    let exe = neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "neoos9".into());
                    let _ = xdg::spawn(&[exe, "admin".into(), d.to_string_lossy().to_string()], None);
                }
            }
            "s.terminal_here" => {
                let dir = cur_dir.unwrap_or_else(platinum::theme::home);
                xdg::open_terminal_in(Some(&dir));
            }
            "s.view_icons" | "s.view_list" => {
                if let Some(i) = self.folder_idx(win) {
                    self.folders[i].view = if id == "s.view_icons" { View::Icons } else { View::List };
                    self.folders[i].scroll = (0, 0);
                    self.save_state(cx);
                }
            }
            "s.sort_name" | "s.sort_date" | "s.sort_size" | "s.sort_kind" => {
                if let Some(i) = fi {
                    let f = &mut self.folders[i];
                    f.sort = match id {
                        "s.sort_date" => Sort::Date,
                        "s.sort_size" => Sort::Size,
                        "s.sort_kind" => Sort::Kind,
                        _ => Sort::Name,
                    };
                    f.sort_items();
                    if f.view == View::Icons {
                        f.pos.clear();
                    }
                    self.save_state(cx);
                }
            }
            "s.snap" => {
                let on = !snap_to_grid();
                crate::apps::change_settings(cx, |s| s.set_bool("snap-to-grid", on));
                if on {
                    // Line everything up now, as Clean Up would.
                    for f in self.folders.iter_mut().filter(|f| f.view == View::Icons) {
                        let keys: Vec<String> = f.items.iter().filter(|i| !(f.desktop && i.key == "::trash")).map(|i| i.key.clone()).collect();
                        f.snap(&keys);
                    }
                    self.save_state(cx);
                    cx.redraw_all();
                }
            }
            "s.clean_up" => {
                if let Some(i) = fi {
                    let f = &mut self.folders[i];
                    f.clean_up();
                    self.save_state(cx);
                }
            }
            "s.hidden" => {
                self.show_hidden = !self.show_hidden;
                let mut s = platinum::Settings::load();
                s.set_bool("show-hidden", self.show_hidden);
                let _ = s.save();
                self.refresh_all();
            }
            "s.refresh" => {
                // Newly installed apps (and their icons) show up.
                xdg::reload_icons();
                self.apps.clear();
                let _ = self.apps();
                self.refresh_all();
            }
            "s.copy_paths" | "edit.copy" => {
                let paths: Vec<PathBuf> = sel.iter().filter_map(|i| i.path().map(|p| p.to_path_buf())).collect();
                if !paths.is_empty() {
                    let text = paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n");
                    cx.set_clipboard(&text);
                    self.clip_files = paths;
                }
            }
            "edit.paste" => {
                if let Some(d) = cur_dir {
                    let files = self.clip_files.clone();
                    if !files.is_empty() {
                        self.start_transfer(cx, files, d, true);
                    }
                }
            }
            "edit.select_all" => {
                if let Some(i) = self.folder_idx(win) {
                    let f = &mut self.folders[i];
                    f.sel = f.items.iter().map(|i| i.key.clone()).collect();
                }
            }
            "s.about" => catalog::launch("about"),
            "s.help" => cx.alert(Some(win), "help", "note", "Seeker Help", "Double-click a disk or folder to open it in its own window. Drag icons to move them; hold Alt (Option) while dropping to copy. Drag items to the Trash to delete them, and choose Empty Trash from the Special menu to remove them for good. Choose as List from the View menu to see details and expand folders with the triangles.", &["OK"]),
            id if id.starts_with("power.") => {
                let tag = &id[6..];
                match tag {
                    "sleep" => {
                        if let Err(e) = catalog::sleep() {
                            cx.alert(None, "err", "stop", "The computer could not go to sleep.", &e, &["OK"]);
                        }
                    }
                    "restart" => cx.alert(None, "restart", "caution", "Are you sure you want to restart your computer now?", "", &["Restart", "Cancel"]),
                    "shutdown" => cx.alert(None, "shutdown", "caution", "Are you sure you want to shut down your computer now?", "", &["Shut Down", "Cancel", "Sleep", "Restart"]),
                    "logout" => cx.alert(None, "logout", "caution", "Are you sure you want to log out?", "Your applications will be closed.", &["Log Out", "Cancel"]),
                    _ => {}
                }
            }
            _ => {}
        }
        cx.redraw_all();
    }

    fn context_items(&self, f: &Folder, on_item: bool) -> Vec<MenuItem> {
        if on_item {
            let sel: Vec<&Item> = f.items.iter().filter(|i| f.sel.contains(&i.key)).collect();
            let movable = sel.iter().any(|i| i.movable());
            let in_trash = sel.iter().any(|i| i.path().map(|p| p.starts_with(fsops::trash_files())).unwrap_or(false));
            let vol = sel.iter().any(|i| matches!(&i.target, Target::Volume(v) if v.removable));
            let files: Vec<&Item> = sel.iter().copied().filter(|i| i.path().is_some()).collect();
            let dirs = sel.iter().any(|i| i.drop_dir().is_some());
            let mut v = vec![MenuItem::new("s.open", "Open"), MenuItem::new("s.open_tab", "Open in New Tab").enabled(dirs && !f.desktop), MenuItem::new("s.info", "Get Info"), MenuItem::new("s.quicklook", "Quick Look").enabled(!files.is_empty()), MenuItem::sep()];
            if in_trash {
                v.push(MenuItem::new("s.put_away", "Put Away"));
            } else {
                v.push(MenuItem::new("s.trash", "Move to Trash").enabled(movable));
            }
            v.push(MenuItem::new("s.duplicate", "Duplicate").enabled(movable && !in_trash));
            v.push(MenuItem::new("s.alias", "Make Alias").enabled(movable && !in_trash));
            if !files.is_empty() && !in_trash {
                let what = if files.len() == 1 { format!("Compress “{}”", files[0].name) } else { format!("Compress {} Items", files.len()) };
                v.push(MenuItem::new("s.compress", &what));
                if files.iter().all(|i| i.path().map(crate::apps::archive::is_archive).unwrap_or(false)) {
                    v.push(MenuItem::new("s.expand", "Expand"));
                }
            }
            v.push(MenuItem::new("s.copy_paths", "Copy"));
            if movable {
                v.push(MenuItem::new("", "Label").sub(label_items(sel.iter().find_map(|i| i.path().map(|_| i.label)))));
            }
            if !is_admin() && sel.len() == 1 && sel[0].is_dir && sel[0].path().is_some() {
                v.push(MenuItem::sep());
                v.push(MenuItem::new("s.admin", "Open as Administrator…"));
            }
            if vol {
                v.push(MenuItem::sep());
                v.push(MenuItem::new("s.eject", "Eject"));
            }
            if sel.iter().any(|i| matches!(i.target, Target::Loc(Loc::Trash))) {
                v.push(MenuItem::sep());
                v.push(MenuItem::new("s.empty_trash", "Empty Trash…").enabled(self.trash_full));
            }
            v
        } else {
            let mut v = vec![
                MenuItem::new("s.new_folder", "New Folder").enabled(f.loc.dir().is_some() && f.loc != Loc::Trash),
                MenuItem::new("edit.paste", "Paste").enabled(!self.clip_files.is_empty() && f.loc.dir().is_some()),
                MenuItem::sep(),
                MenuItem::new("s.clean_up", "Clean Up"),
                MenuItem::new("s.snap", "Snap to Grid").checked(snap_to_grid()),
                MenuItem::new("", "Arrange").sub(vec![
                    MenuItem::new("s.sort_name", "by Name").checked(f.sort == Sort::Name),
                    MenuItem::new("s.sort_date", "by Date Modified").checked(f.sort == Sort::Date),
                    MenuItem::new("s.sort_size", "by Size").checked(f.sort == Sort::Size),
                    MenuItem::new("s.sort_kind", "by Kind").checked(f.sort == Sort::Kind),
                ]),
                MenuItem::new("s.refresh", "Refresh"),
                MenuItem::sep(),
                MenuItem::new("s.terminal_here", "Open Terminal Here").enabled(f.loc.dir().is_some()),
            ];
            if !is_admin() && !f.desktop && f.loc.dir().is_some() {
                v.push(MenuItem::new("s.admin", "Open as Administrator…"));
            }
            if f.desktop {
                v.push(MenuItem::sep());
                v.push(MenuItem::new("s.change_desktop", "Change Desktop Background…"));
            } else {
                v.insert(3, MenuItem::new("", "View").sub(vec![MenuItem::new("s.view_icons", "as Icons").checked(f.view == View::Icons), MenuItem::new("s.view_list", "as List").checked(f.view == View::List)]));
            }
            v
        }
    }

    fn close(&mut self, cx: &mut Cx, win: WinId) {
        if let Some(i) = self.folder_idx(win) {
            if self.folders[i].desktop {
                return;
            }
            self.save_state(cx);
            // The window and all its tabs.
            self.folders.retain(|f| f.id != win || f.desktop);
            self.save_state(cx);
        }
        self.infos.retain(|i| i.id != win);
        if let Some(f) = self.finds.iter().find(|f| f.id == win) {
            f.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.finds.retain(|f| f.id != win);
        cx.close(win);
    }

    fn check_changes(&mut self, cx: &mut Cx) {
        let key = mounts_key();
        let sig = if key != self.mounts_key {
            self.mounts_key = key;
            mounts_sig()
        } else {
            self.mounts_sig.clone()
        };
        let tf = fsops::trash_count() > 0;
        let mut desk_dirty = false;
        if sig != self.mounts_sig || tf != self.trash_full {
            if sig.matches('|').count() > self.mounts_sig.matches('|').count() {
                snd(Snd::DiskInsert);
            }
            self.mounts_sig = sig;
            self.trash_full = tf;
            desk_dirty = true;
        }
        let apps = self.apps.clone();
        for f in self.folders.iter_mut() {
            let stamp = f.loc.dir().and_then(|d| std::fs::metadata(d).ok()).and_then(|m| m.modified().ok());
            let dirty = stamp != f.stamp || (f.desktop && desk_dirty) || (matches!(f.loc, Loc::Trash | Loc::Disks) && desk_dirty);
            let child_dirty = f.expanded.iter().any(|p| std::fs::metadata(p).ok().and_then(|m| m.modified().ok()).map(|_| false).unwrap_or(true));
            if dirty || child_dirty {
                if f.rename.is_none() {
                    f.reload(&apps, self.show_hidden);
                    cx.redraw(f.id);
                }
            }
        }
    }

    fn desktop_bg(&mut self, cx: &Cx, w: i32, h: i32) {
        let s = &cx.settings;
        let key = format!("{}|{}|{}", s.pattern_id(), s.wallpaper().map(|p| p.display().to_string()).unwrap_or_default(), s.wallpaper_mode());
        // Each display gets the picture to itself.
        let sc = s.scale();
        let mons: Vec<Rect> = cx.x.monitors().iter().map(|m| Rect::new(m.x / sc, m.y / sc, m.w / sc, m.h / sc)).collect();
        let layout = mons.iter().map(|m| format!("{},{},{},{}", m.x, m.y, m.w, m.h)).collect::<Vec<_>>().join(";");
        let full_key = format!("{key}|{layout}");
        let stale = match &self.bg {
            Some((k, bw, bh, _)) => *k != full_key || *bw != w || *bh != h,
            None => true,
        };
        if stale {
            let changed = self.bg.as_ref().map(|b| !b.0.starts_with(&format!("{key}|"))).unwrap_or(true);
            self.bg = Some((full_key, w, h, crate::login::desktop_screens(s, w, h, &mons)));
            // The login screen shows the same desktop.
            if changed {
                std::thread::spawn(crate::login::sync_desktop_now);
            }
        }
    }
}

// ---- a folder window (or the desktop) --------------------------------------------

impl Folder {
    fn reload(&mut self, apps: &[DesktopEntry], show_hidden: bool) {
        self.items = load_loc(&self.loc, show_hidden, apps);
        self.sort_items();
        self.stamp = self.loc.dir().and_then(|d| std::fs::metadata(d).ok()).and_then(|m| m.modified().ok());
        self.free = self.loc.dir().and_then(|d| fsops::disk_space(&d));
        let keys: HashSet<String> = self.items.iter().map(|i| i.key.clone()).collect();
        self.sel.retain(|k| keys.contains(k) || k.contains('/'));
        self.children.clear();
        let exp: Vec<PathBuf> = self.expanded.iter().cloned().collect();
        for p in exp {
            if p.is_dir() {
                let mut v = read_dir_items(&p, show_hidden, apps);
                sort_vec(&mut v, self.sort);
                self.children.insert(p, v);
            } else {
                self.expanded.remove(&p);
            }
        }
    }

    fn sort_items(&mut self) {
        if self.desktop {
            return;
        }
        sort_vec(&mut self.items, self.sort);
    }

    /// Items plus expanded children (list view).
    fn all_items(&self) -> Vec<Item> {
        let mut v = self.items.clone();
        for c in self.children.values() {
            for it in c {
                let mut it = it.clone();
                it.key = it.path().map(|p| p.display().to_string()).unwrap_or(it.key);
                v.push(it);
            }
        }
        v
    }

    fn content_rect(&self, w: i32, h: i32) -> Rect {
        if self.desktop {
            return Rect::new(0, 0, w, h);
        }
        let top = self.top + HEADER_H + if self.view == View::List { COLHDR_H } else { 0 };
        Rect::new(0, top, w - 15, h - top - 15)
    }

    /// Grid slots: desktop fills columns from the right, windows rows.
    fn slot(&self, n: i32, cw: i32, ch: i32) -> (i32, i32) {
        if self.desktop {
            let a = self.desk_area.unwrap_or(Rect::new(0, 0, cw, ch));
            let rows = ((a.h - desk_top() - 4 - 70) / CELL_H).max(1);
            let col = n / rows;
            let row = n % rows;
            (a.right() - CELL_W - 6 - col * CELL_W, a.y + desk_top() + row * CELL_H)
        } else {
            let cols = ((cw - 8) / CELL_W).max(1);
            (6 + (n % cols) * CELL_W, 6 + (n / cols) * CELL_H)
        }
    }

    fn layout(&mut self, cw: i32, ch: i32) {
        // A folder window keeps its icons in sort order (Keep Arranged)
        // until one is moved by hand: new items don't just go at the end.
        if !self.desktop && !self.pos.contains_key(MOVED) {
            let want: HashMap<String, (i32, i32)> = self.items.iter().enumerate().map(|(n, it)| (it.key.clone(), self.slot(n as i32, cw, ch))).collect();
            if want != self.pos {
                self.pos = want;
            }
            return;
        }
        // Assign positions to items without one, in the first free slots.
        let mut used: Vec<(i32, i32)> = self.items.iter().filter_map(|i| self.pos.get(&i.key).copied()).collect();
        let mut n = 0;
        let keys: Vec<String> = self.items.iter().map(|i| i.key.clone()).collect();
        for k in keys {
            if self.pos.contains_key(&k) {
                continue;
            }
            if self.desktop && k == "::trash" {
                let a = self.desk_area.unwrap_or(Rect::new(0, 0, cw, ch));
                let p = (a.right() - CELL_W - 6, a.bottom() - CELL_H - 4);
                self.pos.insert(k, p);
                continue;
            }
            loop {
                let s = self.slot(n, cw, ch);
                n += 1;
                if !used.iter().any(|u| (u.0 - s.0).abs() < CELL_W - 10 && (u.1 - s.1).abs() < CELL_H - 10) {
                    used.push(s);
                    self.pos.insert(k.clone(), s);
                    break;
                }
                if n > 5000 {
                    break;
                }
            }
        }
    }

    fn layout_pos(&self, k: &str) -> Option<&(i32, i32)> {
        self.pos.get(k)
    }

    /// After a drag: with Snap to Grid on, moved icons settle into the
    /// nearest free grid cells.
    fn fix_overlaps(&mut self, moved: &[String]) {
        if snap_to_grid() {
            self.snap(moved);
        }
    }

    /// Put each of `keys` in the free grid cell nearest to where it is.
    fn snap(&mut self, keys: &[String]) {
        let (w, h) = self.size;
        let cr = self.content_rect(w, h);
        let near = |a: (i32, i32), b: (i32, i32)| (a.0 - b.0).abs() < CELL_W - 10 && (a.1 - b.1).abs() < CELL_H - 10;
        let mut taken: Vec<(i32, i32)> = self.items.iter().filter(|i| !keys.contains(&i.key)).filter_map(|i| self.pos.get(&i.key).copied()).collect();
        // A fixed order (top-right first, column by column), so icons never
        // swap or bump each other differently from one run to the next.
        let mut keys: Vec<&String> = keys.iter().collect();
        keys.sort_by_key(|k| self.pos.get(*k).map(|p| (-p.0, p.1)).unwrap_or((i32::MAX, i32::MAX)));
        for k in keys {
            let Some(&p) = self.pos.get(k) else { continue };
            let mut best: Option<(i32, (i32, i32))> = None;
            for n in 0..3000 {
                let sl = self.slot(n, cr.w, cr.h);
                // Desktop columns run on leftwards past the screen's edge.
                if sl.0 < 0 || taken.iter().any(|&t| near(t, sl)) {
                    continue;
                }
                let d = (sl.0 - p.0).abs() + (sl.1 - p.1).abs();
                if best.map(|(bd, _)| d < bd).unwrap_or(true) {
                    best = Some((d, sl));
                }
            }
            if let Some((_, sl)) = best {
                taken.push(sl);
                self.pos.insert(k.clone(), sl);
            }
        }
    }

    /// The desktop changed size (a resolution change): icons keep their
    /// distance from the right edge, the Trash its corner, and icons left
    /// off screen come back into the nearest free cells.
    fn fit_desktop(&mut self, w: i32, h: i32) {
        // Fitted from the size they were last placed for; the first time
        // (positions saved on another screen) just rescue stray icons.
        let (ow, oh) = if self.fit_size == (0, 0) { (w, h) } else { self.fit_size };
        self.fit_size = (w, h);
        if (ow, oh) == (w, h) && self.pos.values().all(|p| p.0 >= 0 && p.1 >= desk_top() && p.0 <= w - CELL_W && p.1 <= h - CELL_H) {
            self.size = (w, h);
            return;
        }
        let dx = w - ow;
        let trash_corner = (ow - CELL_W - 6, oh - CELL_H - 4);
        for (k, p) in self.pos.iter_mut() {
            if k == "::trash" && *p == trash_corner {
                *p = (w - CELL_W - 6, h - CELL_H - 4);
            } else {
                p.0 += dx;
            }
        }
        self.size = (w, h);
        // Icons keep their place against the right edge (the grid is
        // anchored there too, so they stay on it); only icons now off screen
        // move, into the nearest free cells. Nothing else is re-snapped, so a
        // passing size change (display settings applied at login) can't
        // shuffle them.
        let off: Vec<String> = self
            .pos
            .iter()
            .filter(|(_, p)| p.0 < 0 || p.1 < desk_top() || p.0 > w - CELL_W || p.1 > h - CELL_H)
            .map(|(k, _)| k.clone())
            .collect();
        self.snap(&off);
    }

    fn clean_up(&mut self) {
        let (w, h) = self.size;
        let cr = self.content_rect(w, h);
        // Snap every icon to the nearest grid slot without collisions.
        let mut taken: Vec<(i32, i32)> = vec![];
        let mut keys: Vec<(String, (i32, i32))> = self.items.iter().filter_map(|i| self.pos.get(&i.key).map(|p| (i.key.clone(), *p))).collect();
        keys.sort_by_key(|(_, p)| (p.1, p.0));
        for (k, p) in keys {
            let mut best = None;
            for n in 0..2000 {
                let s = self.slot(n, cr.w, cr.h);
                if taken.contains(&s) {
                    continue;
                }
                let d = (s.0 - p.0).abs() + (s.1 - p.1).abs();
                if best.map(|(bd, _)| d < bd).unwrap_or(true) {
                    best = Some((d, s));
                }
                if d < 20 {
                    break;
                }
            }
            if let Some((_, s)) = best {
                taken.push(s);
                self.pos.insert(k, s);
            }
        }
    }

    /// Icon and label rectangles of an item at cell position (x, y).
    /// An icon's 32×32 rect in window coordinates, if it's in view (icon
    /// views only).
    fn icon_local_rect(&self, key: &str) -> Option<Rect> {
        if self.view != View::Icons {
            return None;
        }
        let it = self.items.iter().find(|i| i.key == key)?;
        let &(x, y) = self.pos.get(key)?;
        let cr = self.content_rect(self.size.0, self.size.1);
        let r = Folder::icon_rects(it, x, y, false).0.offset(cr.x - self.scroll.0, cr.y - self.scroll.1);
        r.intersects(&cr).then_some(r)
    }

    fn icon_rects(it: &Item, x: i32, y: i32, wide: bool) -> (Rect, Rect) {
        let f = font::views();
        let label = if wide { it.name.clone() } else { f.truncate_middle(&it.name, CELL_W - 6) };
        let lw = f.width(&label) + 4;
        let cx = x + CELL_W / 2;
        (Rect::new(cx - 16, y + 3, 32, 32), Rect::new(cx - lw / 2, y + 37, lw, 13))
    }

    fn item_at(&self, x: i32, y: i32) -> Option<Item> {
        let (sx, sy) = self.scroll;
        if self.view == View::List && !self.desktop {
            let (w, h) = self.size;
            let cr = self.content_rect(w, h);
            if !cr.contains(x, y) {
                return None;
            }
            let rows = self.list_rows();
            let i = (y - cr.y + sy) / ROW_H;
            return rows.get(i as usize).map(|r| r.1.clone());
        }
        let (px, py) = (x + sx, y + sy - if self.desktop { 0 } else { self.top + HEADER_H });
        for it in self.items.iter().rev() {
            if let Some(&(ix, iy)) = self.pos.get(&it.key) {
                let (ir, lr) = Folder::icon_rects(it, ix, iy, self.sel.contains(&it.key));
                if ir.contains(px, py) || lr.contains(px, py) {
                    return Some(it.clone());
                }
            }
        }
        None
    }

    fn list_rows(&self) -> Vec<(i32, Item)> {
        let mut out = vec![];
        fn add(f: &Folder, items: &[Item], depth: i32, out: &mut Vec<(i32, Item)>) {
            for it in items {
                let mut it2 = it.clone();
                if depth > 0 {
                    it2.key = it.path().map(|p| p.display().to_string()).unwrap_or(it.key.clone());
                }
                out.push((depth, it2));
                if let Some(p) = it.path() {
                    if it.is_dir && f.expanded.contains(p) {
                        if let Some(ch) = f.children.get(p) {
                            add(f, ch, depth + 1, out);
                        }
                    }
                }
            }
        }
        add(self, &self.items, 0, &mut out);
        out
    }

    fn header_text(&self) -> String {
        let n = self.items.len();
        let mut s = format!("{n} item{}", if n == 1 { "" } else { "s" });
        if let Some((free, _)) = self.free {
            s.push_str(&format!(", {} available", xdg::format_size(free)));
        }
        s
    }

    /// Draw the window and handle its input. Returns actions for Seeker.
    fn ui(&mut self, ui: &mut Ui, bg: Option<&Image>) -> Vec<Act> {
        let mut acts = vec![];
        let (w, h) = (ui.w, ui.h);
        if self.desktop {
            let (m, sc) = (ui.cx.x.primary_monitor(), ui.cx.scale);
            self.desk_area = Some(Rect::new(m.x / sc, m.y / sc, m.w / sc, m.h / sc));
        }
        if self.desktop && self.fit_size != (w, h) {
            self.fit_desktop(w, h);
        }
        self.size = (w, h);
        let cr = self.content_rect(w, h);
        let active = ui.window_focused();
        if self.view == View::Icons || self.desktop {
            self.layout(cr.w, cr.h);
        }
        // Background.
        if let Some(bg) = bg {
            ui.c.image(bg, 0, 0);
        } else {
            ui.fill(cr, WHITE);
        }
        if !self.desktop {
            ui.placard(Rect::new(0, self.top, w, HEADER_H), &self.header_text());
        }
        // Scroll extents.
        let (content_w, content_h) = if self.view == View::List && !self.desktop {
            (cr.w, self.list_rows().len() as i32 * ROW_H)
        } else {
            let mut mw = 0;
            let mut mh = 0;
            for it in &self.items {
                if let Some(&(x, y)) = self.pos.get(&it.key) {
                    mw = mw.max(x + CELL_W);
                    mh = mh.max(y + CELL_H);
                }
            }
            (mw, mh)
        };
        let max_x = (content_w - cr.w).max(0);
        let max_y = (content_h - cr.h).max(0);
        if !self.desktop {
            let sc = ui.take_scroll(cr);
            self.scroll.1 = (self.scroll.1 + sc * 3 * ROW_H).clamp(0, max_y);
            self.scroll.0 = self.scroll.0.clamp(0, max_x);
        } else {
            self.scroll = (0, 0);
        }

        // Keyboard.
        if ui.window_focused() && self.rename.is_none() {
            for k in ui.keys() {
                if k.mods.cmd() {
                    match k.key {
                        Key::Down | Key::Char('o') => acts.extend(self.selected().into_iter().map(Act::Open)),
                        Key::Up => acts.push(Act::Menu("s.parent".into())),
                        Key::Backspace | Key::Delete => acts.push(Act::Menu("s.trash".into())),
                        _ => {}
                    }
                    continue;
                }
                match k.key {
                    Key::Enter => {
                        if let Some(it) = self.single_selected().filter(|i| i.movable()) {
                            let mut b = TextBuf::new(&it.name);
                            b.select_all();
                            self.rename = Some((it.key.clone(), b));
                        }
                    }
                    Key::Left | Key::Right | Key::Up | Key::Down | Key::Tab => self.move_selection(k.key, k.mods.shift),
                    Key::Delete => acts.push(Act::Menu("s.trash".into())),
                    // Space: Quick Look at the selection.
                    Key::Char(' ') if !self.sel.is_empty() => acts.push(Act::Menu("s.quicklook".into())),
                    Key::Char(c) if !k.mods.alt => {
                        let now = Instant::now();
                        if now.duration_since(self.type_buf.1).as_millis() > 1000 {
                            self.type_buf.0.clear();
                        }
                        self.type_buf.0.push(c.to_ascii_lowercase());
                        self.type_buf.1 = now;
                        let mut names: Vec<&Item> = self.items.iter().collect();
                        names.sort_by_key(|i| i.name.to_lowercase());
                        if let Some(it) = names.iter().find(|i| i.name.to_lowercase() >= self.type_buf.0) {
                            self.sel = [it.key.clone()].into_iter().collect();
                            self.reveal(&it.key.clone());
                        }
                    }
                    _ => {}
                }
            }
        }

        // Mouse.
        let (mx, my) = ui.mouse();
        if ui.input().right_pressed && cr.contains(mx, my) {
            let hit = self.item_at(mx, my);
            if let Some(it) = &hit {
                if !self.sel.contains(&it.key) {
                    self.sel = [it.key.clone()].into_iter().collect();
                }
            } else {
                self.sel.clear();
            }
            acts.push(Act::Menu(format!("::context:{}", hit.is_some() as u8)));
        }
        if ui.pressed() && cr.contains(mx, my) {
            // Commit a rename in progress.
            if let Some((k, b)) = self.rename.take() {
                if let Some(it) = self.items.iter().find(|i| i.key == k) {
                    if let Some(p) = it.path() {
                        acts.push(Act::Rename(p.to_path_buf(), b.text.clone()));
                    }
                }
            }
            self.rename_at = None;
            // Disclosure triangles in list view.
            let mut handled = false;
            if self.view == View::List && !self.desktop {
                let rows = self.list_rows();
                let ri = (my - cr.y + self.scroll.1) / ROW_H;
                if let Some((depth, it)) = rows.get(ri as usize) {
                    let tx = 6 + depth * 16;
                    if it.is_dir && mx >= tx - 2 && mx < tx + 14 {
                        if let Some(p) = it.path() {
                            let p = p.to_path_buf();
                            snd(Snd::DisclosurePress);
                            snd(Snd::DisclosureRelease);
                            if self.expanded.contains(&p) {
                                self.expanded.remove(&p);
                                self.children.remove(&p);
                            } else {
                                let mut v = read_dir_items(&p, false, &[]);
                                sort_vec(&mut v, self.sort);
                                self.children.insert(p.clone(), v);
                                self.expanded.insert(p);
                            }
                        }
                        handled = true;
                        ui.changed();
                    }
                }
            }
            if !handled {
                let hit = self.item_at(mx, my);
                let m = ui.mods();
                match &hit {
                    Some(it) => {
                        let was = self.sel.contains(&it.key);
                        if m.shift || m.ctrl {
                            if was {
                                self.sel.remove(&it.key);
                            } else {
                                self.sel.insert(it.key.clone());
                            }
                        } else if !was {
                            self.sel = [it.key.clone()].into_iter().collect();
                        }
                        let on_label = self.label_hit(it, mx, my);
                        self.press = Some(Press { key: Some(it.key.clone()), x: mx, y: my, was_selected: was, on_label });
                        if ui.clicks() >= 2 {
                            acts.extend(self.selected().into_iter().map(Act::Open));
                            self.press = None;
                        }
                    }
                    None => {
                        if !m.shift {
                            self.sel.clear();
                        }
                        self.press = Some(Press { key: None, x: mx, y: my, was_selected: false, on_label: false });
                        self.marquee = Some((mx, my, mx, my));
                    }
                }
                ui.changed();
            }
        }
        if ui.mouse_down() {
            if let Some(p) = &self.press {
                if let Some(k) = &p.key {
                    if (mx - p.x).abs() > 3 || (my - p.y).abs() > 3 {
                        // Start dragging the selection.
                        let keys: Vec<String> = self.sel.iter().cloned().collect();
                        if !keys.contains(k) {
                            self.sel = [k.clone()].into_iter().collect();
                        }
                        let keys: Vec<String> = self.sel.iter().cloned().collect();
                        let (img, hx, hy) = self.drag_image(&keys, p.x, p.y);
                        let press = (p.x, p.y);
                        self.press = None;
                        ui.cancel_press();
                        acts.push(Act::StartDrag { from: ui.win, keys, img, hot: (hx, hy), press });
                    }
                } else if let Some(m) = self.marquee.as_mut() {
                    m.2 = mx;
                    m.3 = my;
                    let r = Rect::new(m.0.min(m.2), m.1.min(m.3), (m.2 - m.0).abs(), (m.3 - m.1).abs());
                    self.select_in(r);
                }
            }
        }
        if ui.released() {
            if let Some(p) = self.press.take() {
                if let (Some(k), true, true) = (&p.key, p.was_selected, p.on_label) {
                    if ui.clicks() == 1 && self.sel.len() == 1 && (mx - p.x).abs() <= 3 && (my - p.y).abs() <= 3 {
                        self.rename_at = Some((k.clone(), Instant::now()));
                        ui.cx.set_timer(600);
                    }
                }
            }
            self.marquee = None;
        }
        if let Some((k, t)) = &self.rename_at {
            if t.elapsed().as_millis() >= 550 {
                if let Some(it) = self.items.iter().find(|i| &i.key == k && i.movable()) {
                    let mut b = TextBuf::new(&it.name);
                    b.select_all();
                    self.rename = Some((it.key.clone(), b));
                }
                self.rename_at = None;
            }
        }

        // Draw the items.
        ui.c.push_clip(cr);
        if self.view == View::List && !self.desktop {
            self.draw_list(ui, cr, active);
        } else {
            self.draw_icons(ui, cr, active);
        }
        if let Some(m) = self.marquee {
            let r = Rect::new(m.0.min(m.2), m.1.min(m.3), (m.2 - m.0).abs() + 1, (m.3 - m.1).abs() + 1);
            ui.c.dotted_outline(r, BLACK);
        }
        ui.c.pop();
        // Rename field.
        if let Some((k, mut b)) = self.rename.take() {
            let r = self.label_rect(&k, cr);
            if let Some(r) = r {
                let f = font::views();
                let fw = (f.width(&b.text) + 12).clamp(60, 220);
                let fr = Rect::new(r.x + r.w / 2 - fw / 2, r.y - 2, fw, 17);
                ui.c.fill(fr, WHITE);
                ui.c.outline(fr, BLACK);
                // A small field in the views font.
                let resp = ui.text_field(Rect::new(fr.x, fr.y - 3, fr.w, 22), &mut b);
                let esc = ui.key(Key::Escape);
                if resp.enter || ui.key(Key::Enter) {
                    if let Some(it) = self.items.iter().find(|i| i.key == k) {
                        if let Some(p) = it.path() {
                            acts.push(Act::Rename(p.to_path_buf(), b.text.clone()));
                        }
                    }
                    ui.clear_focus();
                } else if !esc {
                    self.rename = Some((k, b));
                } else {
                    ui.clear_focus();
                }
            }
        }

        // Column headers and scroll bars.
        if !self.desktop {
            if self.view == View::List {
                self.draw_columns(ui, w);
            }
            let mut sy = self.scroll.1;
            if ui.scrollbar(Rect::new(w - 16, self.top + HEADER_H - 1, 16, h - self.top - HEADER_H - 14), true, &mut sy, max_y, cr.h, ROW_H) {
                self.scroll.1 = sy;
            }
            let mut sx = self.scroll.0;
            if ui.scrollbar(Rect::new(-1, h - 16, w - 14, 16), false, &mut sx, max_x, cr.w, 16) {
                self.scroll.0 = sx;
            }
        }
        acts
    }

    fn selected(&self) -> Vec<Item> {
        self.all_items().into_iter().filter(|i| self.sel.contains(&i.key)).collect()
    }
    fn single_selected(&self) -> Option<Item> {
        if self.sel.len() == 1 {
            self.selected().into_iter().next()
        } else {
            None
        }
    }

    fn label_hit(&self, it: &Item, x: i32, y: i32) -> bool {
        if self.view == View::List && !self.desktop {
            return x > 40;
        }
        let (sx, sy) = self.scroll;
        let top = if self.desktop { 0 } else { self.top + HEADER_H };
        if let Some(&(ix, iy)) = self.pos.get(&it.key) {
            let (_, lr) = Folder::icon_rects(it, ix, iy, true);
            return lr.contains(x + sx, y + sy - top);
        }
        false
    }

    fn label_rect(&self, key: &str, cr: Rect) -> Option<Rect> {
        let (sx, sy) = self.scroll;
        if self.view == View::List && !self.desktop {
            let rows = self.list_rows();
            let i = rows.iter().position(|r| r.1.key == key)? as i32;
            let (depth, _) = rows[i as usize];
            return Some(Rect::new(cr.x + 26 + depth * 16 + 60, cr.y + i * ROW_H - sy + 3, 120, 13));
        }
        let it = self.items.iter().find(|i| i.key == key)?;
        let &(ix, iy) = self.pos.get(key)?;
        let (_, lr) = Folder::icon_rects(it, ix, iy, true);
        Some(lr.offset(cr.x - sx, cr.y - sy))
    }

    fn reveal(&mut self, key: &str) {
        let (w, h) = self.size;
        let cr = self.content_rect(w, h);
        if self.view == View::List {
            if let Some(i) = self.list_rows().iter().position(|r| r.1.key == key) {
                let y = i as i32 * ROW_H;
                if y < self.scroll.1 {
                    self.scroll.1 = y;
                } else if y + ROW_H > self.scroll.1 + cr.h {
                    self.scroll.1 = y + ROW_H - cr.h;
                }
            }
        } else if let Some(&(_, y)) = self.pos.get(key) {
            if y < self.scroll.1 {
                self.scroll.1 = y;
            } else if y + CELL_H > self.scroll.1 + cr.h {
                self.scroll.1 = y + CELL_H - cr.h;
            }
        }
    }

    fn move_selection(&mut self, k: Key, _extend: bool) {
        let order: Vec<String> = if self.view == View::List {
            self.list_rows().into_iter().map(|r| r.1.key).collect()
        } else {
            let mut v: Vec<(i32, i32, String)> = self.items.iter().filter_map(|i| self.pos.get(&i.key).map(|p| (p.1 / CELL_H, p.0, i.key.clone()))).collect();
            v.sort();
            v.into_iter().map(|x| x.2).collect()
        };
        if order.is_empty() {
            return;
        }
        let cur = self.sel.iter().next().and_then(|k| order.iter().position(|o| o == k));
        let next = if k == Key::Tab {
            let mut by_name: Vec<&Item> = self.items.iter().collect();
            by_name.sort_by_key(|i| i.name.to_lowercase());
            let ci = self.sel.iter().next().and_then(|k| by_name.iter().position(|i| &i.key == k));
            let ni = ci.map(|i| (i + 1) % by_name.len()).unwrap_or(0);
            by_name[ni].key.clone()
        } else if self.view == View::Icons && matches!(k, Key::Up | Key::Down) {
            let Some(c) = cur.and_then(|i| self.pos.get(&order[i]).copied()) else {
                self.sel = [order[0].clone()].into_iter().collect();
                return;
            };
            let dir = if k == Key::Down { 1 } else { -1 };
            let best = self
                .items
                .iter()
                .filter_map(|i| self.pos.get(&i.key).map(|p| (i.key.clone(), *p)))
                .filter(|(_, p)| (p.1 - c.1) * dir > CELL_H / 2)
                .min_by_key(|(_, p)| (p.1 - c.1).abs() * 4 + (p.0 - c.0).abs());
            match best {
                Some(b) => b.0,
                None => return,
            }
        } else {
            let i = match (cur, k) {
                (None, _) => 0,
                (Some(i), Key::Left | Key::Up) => i.saturating_sub(1),
                (Some(i), _) => (i + 1).min(order.len() - 1),
            };
            order[i].clone()
        };
        self.sel = [next.clone()].into_iter().collect();
        self.reveal(&next);
    }

    fn select_in(&mut self, r: Rect) {
        let (sx, sy) = self.scroll;
        let top = if self.desktop { 0 } else { self.top + HEADER_H };
        if self.view == View::List && !self.desktop {
            let (w, h) = self.size;
            let cr = self.content_rect(w, h);
            let rows = self.list_rows();
            self.sel.clear();
            for (i, (_, it)) in rows.iter().enumerate() {
                let rr = Rect::new(0, cr.y + i as i32 * ROW_H - sy, cr.w, ROW_H);
                if rr.intersects(&r) {
                    self.sel.insert(it.key.clone());
                }
            }
            return;
        }
        let rr = r.offset(sx, sy - top);
        self.sel.clear();
        for it in &self.items {
            if let Some(&(x, y)) = self.pos.get(&it.key) {
                let (ir, lr) = Folder::icon_rects(it, x, y, false);
                if ir.intersects(&rr) || lr.intersects(&rr) {
                    self.sel.insert(it.key.clone());
                }
            }
        }
    }

    fn drag_image(&self, keys: &[String], px: i32, py: i32) -> (Image, i32, i32) {
        let (sx, sy) = self.scroll;
        let top = if self.desktop { 0 } else { self.top + HEADER_H };
        if self.view == View::Icons || self.desktop {
            let mut bb: Option<Rect> = None;
            let mut parts = vec![];
            for it in &self.items {
                if !keys.contains(&it.key) {
                    continue;
                }
                if let Some(&(x, y)) = self.pos.get(&it.key) {
                    let (ir, _) = Folder::icon_rects(it, x, y, false);
                    let ir = ir.offset(-sx, top - sy);
                    bb = Some(bb.map(|b| b.union(&ir)).unwrap_or(ir));
                    parts.push((ir, it.icon32.darkened()));
                }
            }
            if let Some(b) = bb {
                let b = Rect::new(b.x, b.y, b.w.min(600), b.h.min(500));
                let mut img = Image::new(b.w, b.h);
                for (r, i) in parts {
                    for y in 0..i.h {
                        for x in 0..i.w {
                            let (tx, ty) = (r.x - b.x + x, r.y - b.y + y);
                            if tx >= 0 && ty >= 0 && tx < b.w && ty < b.h {
                                // 50% dither, like Mac drag outlines.
                                let p = i.px[(y * i.w + x) as usize];
                                if p >> 24 > 100 && (x + y) % 2 == 0 || p >> 24 > 100 && (x == 0 || y == 0) {
                                    img.px[(ty * b.w + tx) as usize] = p | 0xFF00_0000;
                                } else if p >> 24 > 100 {
                                    img.px[(ty * b.w + tx) as usize] = p | 0xFF00_0000;
                                }
                            }
                        }
                    }
                }
                return (img, px - b.x, py - b.y);
            }
        }
        let it = self.items.iter().find(|i| keys.contains(&i.key)).cloned();
        let img = it.map(|i| i.icon32.darkened()).unwrap_or_else(|| icons::icon_or_doc("document", 32));
        (img, 16, 16)
    }

    fn draw_icons(&mut self, ui: &mut Ui, cr: Rect, active: bool) {
        let (sx, sy) = self.scroll;
        let f = font::views();
        let renaming = self.rename.as_ref().map(|r| r.0.clone());
        let ox = cr.x - sx;
        let oy = cr.y - sy;
        let open_locs: Vec<Loc> = vec![];
        let _ = open_locs;
        for it in &self.items {
            let Some(&(x, y)) = self.pos.get(&it.key) else { continue };
            let sel = self.sel.contains(&it.key);
            let (ir, lr) = Folder::icon_rects(it, x, y, sel);
            let ir = ir.offset(ox, oy);
            if !ir.intersects(&cr.inset(-40)) {
                continue;
            }
            let img = if sel && active || sel && self.desktop { it.icon32.darkened() } else { it.icon32.clone() };
            ui.c.image(&img, ir.x, ir.y);
            if it.alias {
                // Alias arrow badge.
                ui.c.fill(Rect::new(ir.x, ir.bottom() - 8, 8, 8), WHITE);
                ui.c.outline(Rect::new(ir.x, ir.bottom() - 8, 8, 8), BLACK);
                ui.c.line(ir.x + 2, ir.bottom() - 2, ir.x + 5, ir.bottom() - 5, BLACK);
                ui.c.hline(ir.x + 3, ir.x + 5, ir.bottom() - 5, BLACK);
                ui.c.vline(ir.x + 5, ir.bottom() - 5, ir.bottom() - 3, BLACK);
            }
            if renaming.as_deref() == Some(&it.key) {
                continue;
            }
            let lr = lr.offset(ox, oy);
            let label = if sel { it.name.clone() } else { f.truncate_middle(&it.name, CELL_W - 6) };
            let lx = lr.x + (lr.w - f.width(&label)) / 2;
            if sel {
                ui.c.fill(lr, BLACK);
                draw_name(ui.c, f, lx, lr.y + 10, &label, WHITE, it.alias);
            } else if self.desktop {
                // Labels on the desktop sit on a white strip, as on Mac OS 9.
                let ghost = matches!(&it.target, Target::Volume(v) if !v.mounted);
                ui.c.fill(lr, WHITE);
                draw_name(ui.c, f, lx, lr.y + 10, &label, if ghost { gray(8) } else { BLACK }, it.alias);
            } else {
                draw_name(ui.c, f, lx, lr.y + 10, &label, BLACK, it.alias);
            }
        }
    }

    fn columns(&self, w: i32) -> [(i32, i32, &'static str, Sort); 4] {
        let size_w = 70;
        let kind_w = 120;
        let date_w = 140;
        let name_w = (w - 15 - size_w - kind_w - date_w).max(140);
        [(0, name_w, "Name", Sort::Name), (name_w, date_w, "Date Modified", Sort::Date), (name_w + date_w, size_w, "Size", Sort::Size), (name_w + date_w + size_w, kind_w, "Kind", Sort::Kind)]
    }

    fn draw_columns(&mut self, ui: &mut Ui, w: i32) {
        let y = self.top + HEADER_H;
        let f = font::views();
        let cols = self.columns(w);
        ui.c.hline(0, w - 1, y, gray(1));
        for (x, cw, label, sort) in cols {
            let r = Rect::new(x, y + 1, cw, COLHDR_H - 3);
            let sorted = self.sort == sort;
            ui.c.fill(r, if sorted { gray(8) } else { gray(0xD) });
            ui.c.hline(r.x, r.right() - 1, r.y, if sorted { gray(5) } else { WHITE });
            ui.c.vline(r.right() - 1, r.y, r.bottom() - 1, gray(0xA));
            f.draw(ui.c, x + 6, y + 12, label, if sorted { WHITE } else { BLACK });
            if ui.pressed_in(r) {
                self.sort = sort;
                sort_vec(&mut self.items, sort);
                for c in self.children.values_mut() {
                    sort_vec(c, sort);
                }
                ui.changed();
            }
        }
        ui.c.hline(0, w - 1, y + COLHDR_H - 2, gray(7));
        ui.c.hline(0, w - 1, y + COLHDR_H - 1, gray(2));
    }

    fn draw_list(&mut self, ui: &mut Ui, cr: Rect, active: bool) {
        let f = font::views();
        let rows = self.list_rows();
        let cols = self.columns(cr.w + 15);
        let sorted_col = cols.iter().find(|c| c.3 == self.sort).copied();
        let ac = ui.accent();
        let renaming = self.rename.as_ref().map(|r| r.0.clone());
        let twenty_four = ui.cx.settings.clock_24h();
        // Column backgrounds.
        ui.c.fill(cr, gray(0xE));
        if let Some((x, w, _, _)) = sorted_col {
            ui.c.fill(Rect::new(cr.x + x - self.scroll.0, cr.y, w, cr.h), gray(0xD));
        }
        let first = (self.scroll.1 / ROW_H).max(0) as usize;
        for (i, (depth, it)) in rows.iter().enumerate().skip(first) {
            let y = cr.y + i as i32 * ROW_H - self.scroll.1;
            if y > cr.bottom() {
                break;
            }
            ui.c.hline(cr.x, cr.right() - 1, y + ROW_H - 1, WHITE);
            let x0 = cr.x - self.scroll.0;
            let ix = x0 + 22 + depth * 16;
            if it.is_dir && matches!(it.target, Target::Path(_)) {
                let open = it.path().map(|p| self.expanded.contains(p)).unwrap_or(false);
                pw::disclosure(ui.c, x0 + 6 + depth * 16, y + 4, open, &ac);
            }
            let sel = self.sel.contains(&it.key);
            let img = if sel && active { it.icon16.darkened() } else { it.icon16.clone() };
            ui.c.image(&img, ix, y + 1);
            let name_x = ix + 20;
            if renaming.as_deref() != Some(&it.key) {
                let nw = cols[0].1 - (name_x - x0) - 4;
                let label = f.truncate_middle(&it.name, nw);
                if sel {
                    let lw = f.width(&label) + 4 + if it.alias { 3 } else { 0 };
                    ui.c.fill(Rect::new(name_x - 2, y + 3, lw, 13), BLACK);
                    draw_name(ui.c, f, name_x, y + 13, &label, WHITE, it.alias);
                } else {
                    draw_name(ui.c, f, name_x, y + 13, &label, BLACK, it.alias);
                }
            }
            let date = if it.mtime > 0 { xdg::format_short_date(it.mtime, twenty_four) } else { "—".into() };
            f.draw(ui.c, x0 + cols[1].0 + 6, y + 13, &f.truncate(&date, cols[1].1 - 8), BLACK);
            let size = if it.is_dir { "—".to_string() } else { xdg::format_size(it.size) };
            let sw = f.width(&size);
            f.draw(ui.c, x0 + cols[2].0 + cols[2].1 - sw - 8, y + 13, &size, BLACK);
            f.draw(ui.c, x0 + cols[3].0 + 6, y + 13, &f.truncate(&it.kind, cols[3].1 - 8), BLACK);
        }
    }
}

fn sort_vec(v: &mut [Item], sort: Sort) {
    match sort {
        Sort::Name => v.sort_by_key(|a| a.name.to_lowercase()),
        Sort::Date => v.sort_by(|a, b| b.mtime.cmp(&a.mtime)),
        Sort::Size => v.sort_by(|a, b| b.size.cmp(&a.size).then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))),
        Sort::Kind => v.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))),
    }
}

// ---- App ---------------------------------------------------------------------------

impl App for Seeker {
    fn ui(&mut self, ui: &mut Ui) {
        if self.spring_wait.is_some_and(|w| w.0 == ui.win) && self.resume_drag.is_some() {
            // Drawn now (this pass): carry on dragging right after it.
            self.spring_wait = None;
            ui.cx.set_timer(20);
        }
        let win = ui.win;
        if self.folder_idx(win).is_some() {
            self.tab_bar(ui, win);
        }
        if let Some(i) = self.folder_idx(win) {
            let desktop = self.folders[i].desktop;
            if desktop {
                let (w, h) = (ui.w, ui.h);
                self.desktop_bg(ui.cx, w, h);
            }
            let bg = if desktop { self.bg.take() } else { None };
            let acts = self.folders[i].ui(ui, bg.as_ref().map(|b| &b.3));
            if bg.is_some() {
                self.bg = bg;
            }
            for a in acts {
                if let Act::Menu(m) = &a {
                    if let Some(on) = m.strip_prefix("::context:") {
                        let items = self.context_items(&self.folders[i], on == "1");
                        let (rx, ry) = ui.root_mouse();
                        if let Some(id) = ui.popup_menu_at(&items, rx, ry) {
                            if id == "s.change_desktop" {
                                catalog::launch("panel:appearance");
                            } else {
                                self.menu(ui.cx, win, &id);
                            }
                        }
                        continue;
                    }
                }
                self.handle(ui.cx, win, a);
            }
            return;
        }
        if let Some(i) = self.infos.iter().position(|x| x.id == win) {
            self.info_ui(ui, i);
            return;
        }
        if let Some(i) = self.finds.iter().position(|x| x.id == win) {
            self.find_ui(ui, i);
            return;
        }
        if let Some(i) = self.jobs.iter().position(|x| x.id == win) {
            let job = &self.jobs[i];
            let g = job.p.lock().unwrap();
            let w = ui.w;
            ui.image(&icons::icon_or_doc("folder", 32), 16, 14);
            ui.label(60, 26, &format!("{} “{}”…", g.verb, font::system().truncate(&g.current, 220)));
            ui.small(60, 44, &format!("Items remaining to be {}: {}", if g.verb == "Moving" { "moved" } else { "copied" }, g.items_left));
            let frac = if g.total > 0 { g.done as f32 / g.total as f32 } else { 0.0 };
            ui.progress(60, 56, w - 160, frac);
            drop(g);
            if ui.cancel_button(Rect::new(w - 86, 72, 70, 20), "Stop") {
                self.jobs[i].p.lock().unwrap().stop = true;
            }
        }
    }

    fn menus(&mut self, win: WinId) -> Vec<Menu> {
        let sel = self.selected_items(win);
        let has_sel = !sel.is_empty();
        let movable = sel.iter().any(|i| i.movable());
        let in_trash = sel.iter().any(|i| i.path().map(|p| p.starts_with(fsops::trash_files())).unwrap_or(false));
        let f = self.folder_idx(win).map(|i| &self.folders[i]);
        let can_new = f.map(|f| f.loc.dir().is_some() && f.loc != Loc::Trash).unwrap_or(false);
        let is_list = f.map(|f| f.view == View::List).unwrap_or(false);
        let sort = f.map(|f| f.sort).unwrap_or(Sort::Name);
        let is_folder = f.map(|f| !f.desktop).unwrap_or(false);
        let ntabs = self.tabs_of(win).len();
        vec![
            Menu::new(
                "File",
                vec![
                    MenuItem::new("s.new_window", "New Seeker Window"),
                    MenuItem::new("s.new_tab", "New Tab").key("T"),
                    MenuItem::new("s.new_folder", "New Folder").key("N").enabled(can_new),
                    MenuItem::new("s.open", "Open").key("O").enabled(has_sel),
                    MenuItem::new("s.close", if ntabs > 1 { "Close Tab" } else { "Close Window" }).key("W").enabled(is_folder || f.is_none()),
                    MenuItem::new("s.close_all", "Close All Windows").key("alt+W"),
                    MenuItem::sep(),
                    MenuItem::new("s.info", "Get Info").key("I").enabled(has_sel),
                    MenuItem::new("s.duplicate", "Duplicate").key("D").enabled(movable && !in_trash),
                    MenuItem::new("s.alias", "Make Alias").key("M").enabled(movable && !in_trash),
                    MenuItem::new("", "Label").sub(label_items(sel.iter().find_map(|i| i.path().map(|_| i.label)))).enabled(movable),
                    MenuItem::new("s.put_away", "Put Away").key("Y").enabled(in_trash || sel.iter().any(|i| matches!(&i.target, Target::Volume(v) if v.removable))),
                    MenuItem::new("s.trash", "Move to Trash").key("Del").enabled(movable && !in_trash),
                    MenuItem::sep(),
                    MenuItem::new("s.find", "Find…").key("F"),
                ],
            ),
            Menu::new(
                "Edit",
                vec![
                    MenuItem::new("edit.undo", "Undo").key("Z").enabled(false),
                    MenuItem::sep(),
                    MenuItem::new("edit.cut", "Cut").key("X").enabled(false),
                    MenuItem::new("edit.copy", "Copy").key("C").enabled(has_sel),
                    MenuItem::new("edit.paste", "Paste").key("V").enabled(!self.clip_files.is_empty() && can_new),
                    MenuItem::new("edit.select_all", "Select All").key("A"),
                    MenuItem::sep(),
                    MenuItem::new("s.hidden", "Show Hidden Files").checked(self.show_hidden),
                ],
            ),
            Menu::new(
                "View",
                vec![
                    MenuItem::new("s.view_icons", "as Icons").checked(!is_list).enabled(is_folder),
                    MenuItem::new("s.view_list", "as List").checked(is_list).enabled(is_folder),
                    MenuItem::sep(),
                    MenuItem::new("s.clean_up", "Clean Up"),
                    MenuItem::new("s.snap", "Snap to Grid").checked(snap_to_grid()),
                    MenuItem::new("", "Arrange").sub(vec![
                        MenuItem::new("s.sort_name", "by Name").checked(sort == Sort::Name),
                        MenuItem::new("s.sort_date", "by Date Modified").checked(sort == Sort::Date),
                        MenuItem::new("s.sort_size", "by Size").checked(sort == Sort::Size),
                        MenuItem::new("s.sort_kind", "by Kind").checked(sort == Sort::Kind),
                    ]),
                    MenuItem::sep(),
                    MenuItem::new("s.refresh", "Refresh").key("R"),
                    MenuItem::sep(),
                    MenuItem::new("s.next_tab", "Next Tab").key("shift+]").enabled(ntabs > 1),
                    MenuItem::new("s.prev_tab", "Previous Tab").key("shift+[").enabled(ntabs > 1),
                ],
            ),
            Menu::new(
                "Go",
                vec![
                    MenuItem::new("s.parent", "Enclosing Folder").key("Up").enabled(is_folder),
                    MenuItem::sep(),
                    MenuItem::new("s.home", "Home").key("shift+H").icon(icons::icon("home-folder", 16)),
                    MenuItem::new("s.desktop_folder", "Desktop Folder").key("shift+D"),
                    MenuItem::new("s.apps", "Applications").key("shift+A"),
                    MenuItem::new("s.disk", "Startup Disk").key("shift+C"),
                    MenuItem::new("s.trash_window", "Trash"),
                    MenuItem::sep(),
                    MenuItem::new("s.connect", "Connect to Server…").key("K"),
                    MenuItem::new("s.terminal_here", "Open Terminal Here").key("shift+T").enabled(can_new || f.map(|f| f.desktop).unwrap_or(false)),
                ],
            ),
            self.special_menu(),
            Menu::new("Help", vec![MenuItem::new("s.about", "About This Computer"), MenuItem::new("s.help", "Seeker Help").key("?")]),
        ]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        Seeker::menu(self, cx, win, id);
    }

    fn close(&mut self, cx: &mut Cx, win: WinId) {
        Seeker::close(self, cx, win);
    }

    fn tick(&mut self, cx: &mut Cx) {
        if let Some((_, t)) = self.spring_wait {
            if self.resume_drag.is_some() && t.elapsed().as_millis() < 1500 {
                cx.set_timer(30);
                return;
            }
            self.spring_wait = None;
        }
        if let Some(d) = self.resume_drag.take() {
            let (rx, ry, mask) = cx.x.query_pointer();
            if mask & 0x100 != 0 {
                self.drag(cx, d);
            } else {
                // Let go while the folder was opening: drop there.
                let target = neoui::drag::client_at(&cx.x, rx, ry, &[]);
                let res = neoui::DragResult { root_x: rx, root_y: ry, target, cancelled: false, copy: false, spring: None };
                self.dropped(cx, d.from, d.keys, res, d.press);
                self.close_sprung(cx);
            }
        }
        // Copy jobs.
        let mut done = vec![];
        for j in &self.jobs {
            let g = j.p.lock().unwrap();
            if g.finished {
                done.push((j.id, g.error.clone()));
            }
            cx.redraw(j.id);
        }
        for (id, err) in done {
            self.jobs.retain(|j| j.id != id);
            cx.close(id);
            if let Some(e) = err {
                cx.alert(None, "err", "stop", &e, "", &["OK"]);
            } else {
                snd(Snd::CopyDone);
            }
            self.refresh_all();
            cx.redraw_all();
        }
        // Info windows and finds update while their threads work.
        for i in &self.infos {
            cx.redraw(i.id);
        }
        for f in &self.finds {
            cx.redraw(f.id);
        }
        // Disks finished mounting.
        let done: Vec<(String, Result<PathBuf, String>)> = {
            let mut g = self.mounting.lock().unwrap();
            let d = g.iter().filter_map(|(n, r)| r.clone().map(|r| (n.clone(), r))).collect();
            g.retain(|(_, r)| r.is_none());
            d
        };
        for (name, r) in done {
            match r {
                Ok(p) => {
                    self.mounts_key = 0;
                    self.check_changes(cx);
                    self.open_loc(cx, Loc::Dir(p));
                }
                Err(e) => cx.alert(None, "err", "stop", &format!("The disk “{name}” could not be opened."), &e, &["OK"]),
            }
        }
        let mounting = !self.mounting.lock().unwrap().is_empty();
        if self.last_scan.elapsed().as_millis() > 1400 {
            self.last_scan = Instant::now();
            self.check_changes(cx);
        }
        for f in &self.folders {
            if f.rename_at.is_some() {
                cx.redraw(f.id);
            }
        }
        cx.set_timer(if !self.jobs.is_empty() || mounting { 100 } else { 700 });
    }

    fn alert_result(&mut self, cx: &mut Cx, tag: &str, button: usize) {
        match (tag, button) {
            ("empty_trash", 0) => {
                if let Err(e) = fsops::empty_trash() {
                    cx.alert(None, "err", "stop", "The Trash could not be emptied.", &e.to_string(), &["OK"]);
                } else {
                    snd(Snd::Trash);
                }
                self.trash_full = false;
                self.refresh_all();
                cx.redraw_all();
            }
            (t, 0) if t.starts_with("allowrun:") => {
                let p = PathBuf::from(&t["allowrun:".len()..]);
                match set_executable(&p, true) {
                    Ok(()) => {
                        snd(Snd::Launch);
                        xdg::open_file(&p);
                    }
                    Err(e) => cx.alert(None, "err", "stop", "The program could not be allowed to run.", &e.to_string(), &["OK"]),
                }
                self.refresh_all();
                cx.redraw_all();
            }
            _ => crate::menubar::power_result(cx, tag, button),
        }
    }

    fn x_event(&mut self, cx: &mut Cx, ev: &Event) -> bool {
        match ev {
            Event::PropertyNotify(e) if e.window == self.owner && e.atom == cx.x.atoms._NEOOS9_OPEN => {
                let data = cx.x.get_prop_bytes(self.owner, cx.x.atoms._NEOOS9_OPEN, AtomEnum::ANY);
                if let Some(d) = data {
                    let _ = cx.x.conn.delete_property(self.owner, cx.x.atoms._NEOOS9_OPEN);
                    for line in String::from_utf8_lossy(&d).lines().filter(|l| !l.is_empty()) {
                        self.open_path(cx, Path::new(line));
                    }
                }
                true
            }
            Event::ConfigureNotify(e) if e.window == cx.x.root => {
                if let Some(d) = self.folders.iter().find(|f| f.desktop) {
                    let (w, h) = (e.width as i32 / cx.scale, e.height as i32 / cx.scale);
                    let id = d.id;
                    if d.size != (w, h) {
                        cx.resize(id, w, h);
                        // The monitors changed too: not last moment's sizes.
                        cx.x.forget_geometry();
                        let (m, sc) = (cx.x.primary_monitor(), cx.scale);
                        if let Some(f) = self.folders.iter_mut().find(|f| f.id == id) {
                            f.desk_area = Some(Rect::new(m.x / sc, m.y / sc, m.w / sc, m.h / sc));
                            f.fit_desktop(w, h);
                        }
                        self.save_state(cx);
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn settings_changed(&mut self, cx: &mut Cx) {
        self.bg = None;
        let old_top = desk_top();
        if set_desk_top(&cx.settings) {
            // The menu bar changed height: move desktop icons with it (the
            // Trash keeps its corner).
            let top = desk_top();
            let dy = top - old_top;
            for f in self.folders.iter_mut().filter(|f| f.desktop) {
                for (k, p) in f.pos.iter_mut() {
                    if k != "::trash" {
                        p.1 = (p.1 + dy).max(top);
                    }
                }
            }
        }
        let hidden = cx.settings.bool_or("show-hidden", false);
        if hidden != self.show_hidden {
            self.show_hidden = hidden;
        }
        self.refresh_all();
    }

    fn resized(&mut self, _cx: &mut Cx, win: WinId, w: i32, h: i32) {
        if let Some(i) = self.folder_idx(win) {
            self.folders[i].size = (w, h);
        }
    }

    fn persistent(&self) -> bool {
        // The admin Seeker quits with its last window.
        !is_admin()
    }
}

impl Seeker {
    fn info_ui(&mut self, ui: &mut Ui, i: usize) {
        let w = ui.w;
        let twenty_four = ui.cx.settings.clock_24h();
        let info = &mut self.infos[i];
        let it = info.item.clone();
        ui.image(&it.icon32, 16, 12);
        let editable = it.movable();
        // Show: General Information / Sharing / Memory.
        ui.label(16, 66, "Show:");
        let mut pane = info.pane;
        if ui.popup_str(Rect::new(60, 52, 180, 20), &["General Information", "Sharing", "Memory"], &mut pane) {
            info.pane = pane;
        }
        if info.pane != 0 {
            ui.label_bold(58, 32, &it.name);
            ui.separator(12, w - 12, 82);
            if info.pane == 1 {
                sharing_pane(ui, info);
            } else {
                memory_pane(ui, info);
            }
            return;
        }
        let resp = if editable { ui.text_field(Rect::new(58, 16, w - 74, 22), &mut info.name) } else {
            ui.label_bold(58, 32, &it.name);
            Default::default()
        };
        let mut rename = None;
        if resp.enter && info.name.text != it.name {
            if let Some(p) = it.path() {
                rename = Some((p.to_path_buf(), info.name.text.clone()));
            }
        }
        ui.separator(12, w - 12, 82);
        let mut y = 102;
        let row = |ui: &mut Ui, y: i32, k: &str, v: &str| {
            let f = font::views();
            let kw = f.width(k);
            f.draw(ui.c, 96 - kw, y, k, BLACK);
            let lines = f.wrap(v, w - 120);
            for (n, l) in lines.iter().enumerate().take(3) {
                f.draw(ui.c, 104, y + n as i32 * 13, l, BLACK);
            }
            lines.len().clamp(1, 3) as i32 * 13 + 5
        };
        // A program that isn't allowed to run yet still looks like a document.
        let kind = match it.path() {
            Some(p) if it.kind == "document" && !info.exec && neoui::xdg::is_program(p) => "program (not yet allowed to run)".to_string(),
            _ => it.kind.clone(),
        };
        y += row(ui, y, "Kind:", &kind);
        let size = match *info.size.lock().unwrap() {
            Some((b, n)) => {
                if it.is_dir {
                    format!("{} on disk ({} bytes), for {} item{}", xdg::format_size(b), b, n, if n == 1 { "" } else { "s" })
                } else {
                    format!("{} on disk ({} bytes)", xdg::format_size(b), b)
                }
            }
            None if it.path().is_some() => "calculating…".into(),
            None => "—".into(),
        };
        y += row(ui, y, "Size:", &size);
        let wher = it.path().and_then(|p| p.parent()).map(|p| p.display().to_string()).unwrap_or_else(|| "—".into());
        y += row(ui, y, "Where:", &wher);
        if editable {
            if let Some(p) = it.path().map(|p| p.to_path_buf()) {
                font::views().draw(ui.c, 96 - font::views().width("Label:"), y, "Label:", BLACK);
                let names: Vec<&str> = LABELS.iter().map(|l| l.0).collect();
                let mut l = info.item.label as usize;
                if ui.popup_str(Rect::new(102, y - 14, 130, 20), &names, &mut l) {
                    if set_label(&p, l as u8).is_ok() {
                        let mut fresh = item_for_path(&p, &info.item.key, &[]);
                        fresh.name = info.item.name.clone();
                        info.item = fresh;
                        self.refresh_all();
                        ui.cx.redraw_all();
                        return;
                    }
                }
                y += 24;
            }
        }
        if let Some(p) = it.path() {
            if let Ok(md) = std::fs::symlink_metadata(p) {
                y += row(ui, y, "Created:", &xdg::format_timestamp(md.ctime(), twenty_four));
                y += row(ui, y, "Modified:", &xdg::format_timestamp(md.mtime(), twenty_four));
                y += row(ui, y, "Permissions:", &fsops::mode_string(md.mode(), md.is_dir()));
                if it.alias {
                    if let Ok(t) = std::fs::read_link(p) {
                        y += row(ui, y, "Original:", &t.display().to_string());
                    }
                }
            }
            if let Some(origin) = p.strip_prefix(fsops::trash_files()).ok().and_then(|_| fsops::trash_origin(&it.key)) {
                y += row(ui, y, "Came from:", &origin.display().to_string());
            }
        }
        if let Target::App(e) = &it.target {
            y += row(ui, y, "Command:", &e.exec);
            if !e.comment.is_empty() {
                y += row(ui, y, "About:", &e.comment);
            }
        }
        if let Target::Builtin(b) = &it.target {
            if let Some(b) = catalog::find(b) {
                y += row(ui, y, "About:", b.about);
            }
        }
        let _ = y;
        ui.separator(12, w - 12, ui.h - 40);
        let mut locked = info.locked;
        if editable && ui.checkbox(16, ui.h - 28, "Locked", &mut locked) {
            if let Some(p) = it.path() {
                if let Ok(md) = std::fs::metadata(p) {
                    let mut perm = md.permissions();
                    let m = perm.mode();
                    perm.set_mode(if locked { m & !0o222 } else { m | 0o200 });
                    if std::fs::set_permissions(p, perm).is_ok() {
                        info.locked = locked;
                    }
                }
            }
        }
        // Programs (AppImages, binaries, scripts) need permission to run.
        let mut exec = info.exec;
        let file = editable && !it.is_dir && !it.alias && it.path().is_some();
        let mut exec_changed = false;
        if file && ui.checkbox(100, ui.h - 28, "Allow running as a program", &mut exec) {
            if let Some(p) = it.path() {
                match set_executable(p, exec) {
                    Ok(()) => {
                        info.exec = exec;
                        exec_changed = true;
                    }
                    Err(e) => ui.cx.alert(Some(ui.win), "err", "stop", "The permissions could not be changed.", &e.to_string(), &["OK"]),
                }
            }
        }
        if exec_changed {
            // The kind and icon follow the permission (document <-> program).
            let info = &mut self.infos[i];
            if let Some(p) = info.item.path().map(|p| p.to_path_buf()) {
                let mut fresh = item_for_path(&p, &info.item.key, &[]);
                fresh.name = info.item.name.clone();
                info.item = fresh;
            }
            self.refresh_all();
            ui.cx.redraw_all();
        }
        if let Some((p, n)) = rename {
            let win = self.folders.iter().find(|f| f.loc.dir().as_deref() == p.parent()).map(|f| f.id).unwrap_or(ui.win);
            let newp = p.parent().unwrap_or(Path::new("/")).join(&n);
            self.handle(ui.cx, win, Act::Rename(p, n.clone()));
            let info = &mut self.infos[i];
            if newp.exists() {
                info.item.target = Target::Path(newp);
                info.item.name = n.clone();
                info.item.key = n.clone();
                ui.cx.set_title(info.id, &format!("{n} Info"));
            }
        }
    }

    fn find_ui(&mut self, ui: &mut Ui, i: usize) {
        let (w, h) = (ui.w, ui.h);
        let f = &mut self.finds[i];
        ui.label(16, 26, "Find items whose name contains:");
        let resp = ui.text_field(Rect::new(16, 36, w - 120, 22), &mut f.query);
        let go = ui.default_button(Rect::new(w - 88, 37, 72, 20), "Find") || resp.enter;
        if go && !f.query.text.trim().is_empty() {
            f.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            let stop = Arc::new(AtomicBool::new(false));
            f.stop = stop.clone();
            let res = Arc::new(Mutex::new((vec![], false)));
            f.results = res.clone();
            f.list = neoui::ListState::default();
            f.icons.clear();
            f.shown = 0;
            let q = f.query.text.trim().to_lowercase();
            std::thread::spawn(move || {
                let mut stack = vec![platinum::theme::home()];
                let mut found = 0;
                while let Some(d) = stack.pop() {
                    if stop.load(std::sync::atomic::Ordering::Relaxed) || found > 2000 {
                        break;
                    }
                    let Ok(rd) = std::fs::read_dir(&d) else { continue };
                    for e in rd.flatten() {
                        let name = e.file_name().to_string_lossy().to_string();
                        if name.starts_with('.') {
                            continue;
                        }
                        let p = e.path();
                        if name.to_lowercase().contains(&q) {
                            res.lock().unwrap().0.push(p.clone());
                            found += 1;
                        }
                        if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                            stack.push(p);
                        }
                    }
                }
                res.lock().unwrap().1 = true;
            });
            ui.cx.set_timer(200);
        }
        let (paths, done) = f.results.lock().unwrap().clone();
        while f.icons.len() < paths.len() {
            let p = &paths[f.icons.len()];
            let icon = if p.is_dir() { icons::icon_or_doc("folder", 16) } else { icons::icon_or_doc(xdg::file_kind(p).1, 16) };
            f.icons.push(icon);
        }
        let names: Vec<String> = paths.iter().map(|p| format!("{}   —   {}", p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), p.parent().map(|q| q.display().to_string()).unwrap_or_default())).collect();
        let rows: Vec<neoui::ListRow> = names.iter().zip(f.icons.iter()).map(|(n, i)| neoui::ListRow { text: n, icon: Some(i), enabled: true }).collect();
        let r = ui.list(Rect::new(16, 72, w - 32, h - 110), &rows, &mut f.list);
        let status = if paths.is_empty() && !done && f.query.text.is_empty() {
            "Type part of a name and click Find.".to_string()
        } else {
            format!("{} item{} found{}", paths.len(), if paths.len() == 1 { "" } else { "s" }, if done { "" } else { " so far…" })
        };
        ui.small(16, h - 22, &status);
        let sel = f.list.selected.and_then(|s| paths.get(s).cloned());
        if ui.button_ex(Rect::new(w - 180, h - 32, 76, 20), "Reveal", false, sel.is_some()) {
            if let Some(p) = sel.clone() {
                self.open_path(ui.cx, &p);
            }
        }
        let open = ui.button_ex(Rect::new(w - 92, h - 32, 76, 20), "Open", false, sel.is_some());
        if let (Some(a), true) = (r.activated.and_then(|a| paths.get(a).cloned()), true) {
            if a.is_dir() {
                self.open_loc(ui.cx, Loc::Dir(a));
            } else {
                xdg::open_file(&a);
            }
        } else if open {
            if let Some(p) = sel {
                if p.is_dir() {
                    self.open_loc(ui.cx, Loc::Dir(p));
                } else {
                    xdg::open_file(&p);
                }
            }
        }
        if !done {
            ui.frame_in(250);
        }
    }
}

fn label_items(cur: Option<u8>) -> Vec<MenuItem> {
    LABELS
        .iter()
        .enumerate()
        .map(|(i, (name, col))| {
            let mut m = MenuItem::new(&format!("s.label:{i}"), name).checked(cur == Some(i as u8));
            if *col != 0 {
                let mut img = Image::new(12, 12);
                for y in 1..11 {
                    for x in 1..11 {
                        img.px[y * 12 + x] = 0xFF00_0000 | if x == 1 || y == 1 || x == 10 || y == 10 { 0 } else { *col };
                    }
                }
                m.icon = Some(img);
            }
            m
        })
        .collect()
}

fn user_name(uid: u32) -> String {
    unsafe {
        let pw = libc::getpwuid(uid);
        if pw.is_null() { uid.to_string() } else { std::ffi::CStr::from_ptr((*pw).pw_name).to_string_lossy().to_string() }
    }
}

fn group_name(gid: u32) -> String {
    unsafe {
        let gr = libc::getgrgid(gid);
        if gr.is_null() { gid.to_string() } else { std::ffi::CStr::from_ptr((*gr).gr_name).to_string_lossy().to_string() }
    }
}

/// Get Info's Sharing pane: owner, group and who may read, change or run it.
fn sharing_pane(ui: &mut Ui, info: &mut InfoWin) {
    let Some(p) = info.item.path().map(|p| p.to_path_buf()) else {
        ui.small(16, 110, "Sharing settings aren't available for this item.");
        return;
    };
    let Ok(md) = std::fs::metadata(&p) else { return };
    let mine = md.uid() == unsafe { libc::getuid() };
    let f = font::views();
    f.draw(ui.c, 16, 108, &format!("Owner: {}", user_name(md.uid())), BLACK);
    f.draw(ui.c, 16, 124, &format!("Group: {}", group_name(md.gid())), BLACK);
    let run = if info.item.is_dir { "Open" } else { "Run" };
    let cols = [("Read", 4u32), ("Change", 2), (run, 1)];
    let (x0, y0) = (110, 150);
    for (k, (name, _)) in cols.iter().enumerate() {
        f.draw(ui.c, x0 + k as i32 * 64, y0, name, BLACK);
    }
    let mode = md.mode();
    let mut new_mode = mode;
    for (r, (who, shift)) in [("Owner", 6u32), ("Group", 3), ("Everyone", 0)].iter().enumerate() {
        let y = y0 + 10 + r as i32 * 24;
        f.draw(ui.c, 16, y + 13, who, BLACK);
        for (k, (_, bit)) in cols.iter().enumerate() {
            let b = bit << shift;
            let mut on = mode & b != 0;
            if ui.checkbox_ex(x0 + 6 + k as i32 * 64, y, "", &mut on, mine) {
                new_mode = if on { new_mode | b } else { new_mode & !b };
            }
        }
    }
    if new_mode != mode {
        let mut perm = md.permissions();
        perm.set_mode(new_mode & 0o7777);
        if let Err(e) = std::fs::set_permissions(&p, perm) {
            ui.cx.alert(Some(ui.win), "err", "stop", "The sharing settings could not be changed.", &e.to_string(), &["OK"]);
        }
        info.locked = new_mode & 0o200 == 0;
        info.exec = new_mode & 0o111 != 0 && !info.item.is_dir;
    }
    if !mine {
        ui.small(16, 250, "Only the owner can change these settings.");
    }
    ui.small(16, ui.h - 14, &fsops::mode_string(new_mode, info.item.is_dir));
}

/// The program an item starts, for the Memory pane.
fn program_of(it: &Item) -> Option<String> {
    match &it.target {
        Target::App(e) => Some(e.exec_program()),
        Target::Builtin(_) => Some("neoos9".into()),
        Target::Path(p) if it.key.ends_with(".desktop") => DesktopEntry::parse(p, &it.key).map(|e| e.exec_program()),
        Target::Path(p) if !it.is_dir && xdg::is_executable(p) => Some(p.to_string_lossy().to_string()),
        _ => None,
    }
}

/// Running copies of a program and the memory they use.
fn program_memory(prog: &str) -> (usize, u64) {
    let base = Path::new(prog).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    let (mut n, mut kb) = (0, 0u64);
    let Ok(rd) = std::fs::read_dir("/proc") else { return (0, 0) };
    for e in rd.flatten() {
        if !e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let exe = std::fs::read_link(e.path().join("exe")).ok().and_then(|x| x.file_name().map(|f| f.to_string_lossy().to_string())).unwrap_or_default();
        let comm = std::fs::read_to_string(e.path().join("comm")).unwrap_or_default();
        if exe != base && comm.trim() != base {
            continue;
        }
        let status = std::fs::read_to_string(e.path().join("status")).unwrap_or_default();
        if let Some(l) = status.lines().find(|l| l.starts_with("VmRSS:")) {
            kb += l.split_whitespace().nth(1).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            n += 1;
        }
    }
    (n, kb)
}

/// Get Info's Memory pane: what the program uses while it runs.
fn memory_pane(ui: &mut Ui, info: &mut InfoWin) {
    let Some(prog) = program_of(&info.item) else {
        ui.small(16, 110, "Memory information is only available for programs.");
        return;
    };
    let fresh = info.mem.as_ref().map(|(t, _)| t.elapsed().as_millis() < 2000).unwrap_or(false);
    if !fresh {
        let (n, kb) = program_memory(&prog);
        let text = if n == 0 { "Not running".to_string() } else { format!("{} in use by {} running cop{}", xdg::format_size(kb * 1024), n, if n == 1 { "y" } else { "ies" }) };
        info.mem = Some((std::time::Instant::now(), text));
    }
    let f = font::views();
    f.draw(ui.c, 16, 108, "Memory Requirements", BLACK);
    ui.c.hline(16, ui.w - 16, 112, gray(9));
    let rows = [
        ("Program:", f.truncate(&prog, ui.w - 120)),
        ("Currently:", info.mem.as_ref().map(|m| m.1.clone()).unwrap_or_default()),
        ("Suggested:", "Linux gives programs memory as they need it,".into()),
        ("", "so there's nothing to set here.".into()),
    ];
    for (k, (a, b)) in rows.iter().enumerate() {
        let y = 132 + k as i32 * 18;
        f.draw(ui.c, 96 - f.width(a), y, a, BLACK);
        f.draw(ui.c, 104, y, b, BLACK);
    }
    ui.frame_in(2000);
}
