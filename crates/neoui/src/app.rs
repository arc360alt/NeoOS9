//! The application runtime: windows, the event loop, menus published to
//! the global menu bar, keyboard shortcuts, the clipboard, timers and
//! modal dialogs.

use crate::dialogs::{Dialog, Outcome};
use crate::ui::{Ui, WinState};
use crate::x::{Key, KeyEvent, X};
use platinum::menu::{Menu, MenuItem};
use platinum::{Accent, Canvas, Color, Image, Rect, Settings};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::wrapper::ConnectionExt as _;

pub type WinId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinKind {
    Normal,
    Dialog,
    Alert,
    Utility,
    Desktop,
    /// A panel along the top that reserves its space (the menu bar).
    Dock,
    /// A dock window that floats over others without reserving space.
    Panel,
}

#[derive(Clone, Debug)]
pub struct WindowSpec {
    pub title: String,
    pub w: i32,
    pub h: i32,
    pub kind: WinKind,
    pub resizable: bool,
    pub min: (i32, i32),
    pub pos: Option<(i32, i32)>,
    pub transient_for: Option<WinId>,
    pub closable: bool,
    pub zoomable: bool,
    pub bg: Color,
    pub icon: Option<Image>,
    /// Ctrl keys go to the app (a terminal): menu shortcuts then need
    /// Ctrl+Shift, or the Super key.
    pub raw_ctrl: bool,
    /// No window manager decorations: the app draws its own Platinum
    /// frame (the installer, on other desktops).
    pub frameless: bool,
}

impl WindowSpec {
    pub fn new(title: &str, w: i32, h: i32) -> WindowSpec {
        WindowSpec {
            title: title.into(),
            w,
            h,
            kind: WinKind::Normal,
            resizable: true,
            min: (120, 60),
            pos: None,
            transient_for: None,
            closable: true,
            zoomable: true,
            bg: platinum::gray(0xD),
            icon: None,
            raw_ctrl: false,
            frameless: false,
        }
    }
    pub fn frameless(mut self) -> Self {
        self.frameless = true;
        self
    }
    pub fn raw_ctrl(mut self) -> Self {
        self.raw_ctrl = true;
        self
    }
    pub fn kind(mut self, k: WinKind) -> Self {
        self.kind = k;
        if matches!(k, WinKind::Dialog | WinKind::Alert) {
            self.resizable = false;
            self.zoomable = false;
        }
        self
    }
    pub fn fixed(mut self) -> Self {
        self.resizable = false;
        self.zoomable = false;
        self
    }
    pub fn min(mut self, w: i32, h: i32) -> Self {
        self.min = (w, h);
        self
    }
    pub fn at(mut self, x: i32, y: i32) -> Self {
        self.pos = Some((x, y));
        self
    }
    pub fn bg(mut self, c: Color) -> Self {
        self.bg = c;
        self
    }
    pub fn transient(mut self, w: WinId) -> Self {
        self.transient_for = Some(w);
        self
    }
    pub fn no_close(mut self) -> Self {
        self.closable = false;
        self
    }
    pub fn icon(mut self, i: Option<Image>) -> Self {
        self.icon = i;
        self
    }
}

/// What applications implement.
#[allow(unused_variables)]
pub trait App {
    /// Draw a window and handle its input (immediate mode).
    fn ui(&mut self, ui: &mut Ui);
    /// Menus shown in the menu bar while `win` is frontmost.
    fn menus(&mut self, win: WinId) -> Vec<Menu> {
        vec![]
    }
    /// A menu item (or its keyboard shortcut) was chosen.
    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {}
    /// The close box was clicked (or ⌘W with no File menu item for it).
    fn close(&mut self, cx: &mut Cx, win: WinId) {
        cx.close(win);
    }
    fn tick(&mut self, cx: &mut Cx) {}
    fn alert_result(&mut self, cx: &mut Cx, tag: &str, button: usize) {}
    fn file_result(&mut self, cx: &mut Cx, tag: &str, path: Option<PathBuf>) {}
    /// The result of `Cx::ask_files` with `multiple` (empty when cancelled).
    fn files_result(&mut self, cx: &mut Cx, tag: &str, paths: Vec<PathBuf>) {
        self.file_result(cx, tag, paths.into_iter().next())
    }
    /// The result of `Cx::ask_text` (None when cancelled).
    fn text_result(&mut self, cx: &mut Cx, tag: &str, text: Option<String>) {}
    /// Raw X events not consumed by the runtime (shell programs).
    fn x_event(&mut self, cx: &mut Cx, ev: &Event) -> bool {
        false
    }
    fn settings_changed(&mut self, cx: &mut Cx) {}
    /// Keep running with no windows open (the desktop, the menu bar).
    fn persistent(&self) -> bool {
        false
    }
    /// A window was resized (logical size).
    fn resized(&mut self, cx: &mut Cx, win: WinId, w: i32, h: i32) {}
}

/// What the app can ask of the runtime.
pub struct Cx {
    pub x: Rc<X>,
    pub settings: Settings,
    pub accent: Accent,
    pub highlight: Color,
    pub scale: platinum::Scale,
    pub app_name: String,
    pub app_class: String,
    pub app_icon: Option<Image>,
    pub now: Instant,
    pub(crate) opened: Vec<(WinId, WindowSpec)>,
    pub(crate) closing: Vec<WinId>,
    pub(crate) redraws: HashSet<WinId>,
    pub(crate) redraw_all: bool,
    pub(crate) quit: bool,
    pub(crate) timer: Option<Instant>,
    pub(crate) new_dialogs: Vec<(WinId, Box<dyn Dialog>)>,
    pub(crate) sizes: HashMap<WinId, (i32, i32)>,
    pub(crate) clip_win: Window,
    /// The clipboard holds a password.
    pub(crate) clip_secret: bool,
    pub(crate) clip_text: Option<String>,
    /// A picture on the clipboard (PNG bytes), offered as image/png.
    pub(crate) clip_png: Option<Vec<u8>>,
    pub(crate) modal: Option<WinId>,
    pub(crate) timed: Vec<(Instant, WinId)>,
}

impl Cx {
    /// Redraw a window after `ms` milliseconds.
    pub fn redraw_in(&mut self, win: WinId, ms: u64) {
        let t = Instant::now() + Duration::from_millis(ms);
        if let Some(e) = self.timed.iter_mut().find(|e| e.1 == win) {
            if t < e.0 {
                e.0 = t;
            }
        } else {
            self.timed.push((t, win));
        }
    }

    pub fn atoms(&self) -> &crate::x::Atoms {
        &self.x.atoms
    }

    /// Open a window; it appears after the current event is handled.
    pub fn open_window(&mut self, spec: WindowSpec) -> WinId {
        let x = &self.x;
        let s = self.scale;
        let win = x.conn.generate_id().unwrap();
        let mask = EventMask::EXPOSURE
            | EventMask::STRUCTURE_NOTIFY
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::KEY_PRESS
            | EventMask::KEY_RELEASE
            | EventMask::FOCUS_CHANGE
            | EventMask::ENTER_WINDOW
            | EventMask::LEAVE_WINDOW
            | EventMask::PROPERTY_CHANGE;
        let (px, py) = spec.pos.unwrap_or((0, 0));
        let _ = x.conn.create_window(
            x.depth,
            win,
            x.root,
            (px * s) as i16,
            (py * s) as i16,
            (spec.w * s).max(1) as u16,
            (spec.h * s).max(1) as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            x.visual,
            &CreateWindowAux::new().event_mask(mask).background_pixel(platinum::canvas::luma(spec.bg) * 0x010101).bit_gravity(Gravity::NORTH_WEST),
        );
        let a = &x.atoms;
        x.set_string(win, a._NET_WM_NAME, &spec.title);
        let _ = x.conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, spec.title.as_bytes());
        let class = format!("{}\0{}\0", self.app_class.to_lowercase(), self.app_class);
        let _ = x.conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, class.as_bytes());
        x.set_string(win, a._NEOOS9_APP_NAME, &self.app_name);
        x.set_cardinals(win, a._NET_WM_PID, &[std::process::id()]);
        let _ = x.conn.change_property32(PropMode::REPLACE, win, a.WM_PROTOCOLS, AtomEnum::ATOM, &[a.WM_DELETE_WINDOW]);
        let ty = match spec.kind {
            WinKind::Normal => a._NET_WM_WINDOW_TYPE_NORMAL,
            WinKind::Dialog | WinKind::Alert => a._NET_WM_WINDOW_TYPE_DIALOG,
            WinKind::Utility => a._NET_WM_WINDOW_TYPE_UTILITY,
            WinKind::Desktop => a._NET_WM_WINDOW_TYPE_DESKTOP,
            WinKind::Dock | WinKind::Panel => a._NET_WM_WINDOW_TYPE_DOCK,
        };
        x.set_atoms(win, a._NET_WM_WINDOW_TYPE, &[ty]);
        let mut style = match spec.kind {
            WinKind::Dialog => "dialog".to_string(),
            WinKind::Alert => "alert".to_string(),
            WinKind::Utility => "utility".to_string(),
            _ => "document".to_string(),
        };
        if !spec.closable {
            style.push_str(" noclose");
        }
        if !spec.zoomable {
            style.push_str(" nozoom");
        }
        if !spec.resizable {
            style.push_str(" nogrow");
        }
        x.set_string(win, a._NEOOS9_FRAME_STYLE, &style);
        // WM_NORMAL_HINTS: flags, pad*4, min, max, inc, aspect*2, base, gravity
        let mut hints = [0u32; 18];
        let mut flags = 0x10; // PMinSize
        hints[5] = (spec.min.0 * s) as u32;
        hints[6] = (spec.min.1 * s) as u32;
        if !spec.resizable {
            flags |= 0x20; // PMaxSize
            hints[5] = (spec.w * s) as u32;
            hints[6] = (spec.h * s) as u32;
            hints[7] = (spec.w * s) as u32;
            hints[8] = (spec.h * s) as u32;
        }
        if spec.pos.is_some() {
            flags |= 0x1 | 0x4; // USPosition | PPosition
            hints[1] = (px * s) as u32;
            hints[2] = (py * s) as u32;
        }
        hints[0] = flags;
        let _ = x.conn.change_property32(PropMode::REPLACE, win, AtomEnum::WM_NORMAL_HINTS, AtomEnum::WM_SIZE_HINTS, &hints);
        if let Some(t) = spec.transient_for {
            let _ = x.conn.change_property32(PropMode::REPLACE, win, AtomEnum::WM_TRANSIENT_FOR, AtomEnum::WINDOW, &[t]);
        }
        if matches!(spec.kind, WinKind::Alert | WinKind::Dialog) && spec.transient_for.is_some() {
            x.set_atoms(win, a._NET_WM_STATE, &[a._NET_WM_STATE_MODAL]);
        }
        let icons: Vec<Image> = match spec.icon.clone().or_else(|| self.app_icon.clone()) {
            Some(i) => vec![i.resized(16, 16), i.resized(32, 32)],
            None => vec![],
        };
        if !icons.is_empty() {
            x.set_window_icon(win, &icons);
        }
        if spec.frameless {
            // _MOTIF_WM_HINTS: flags = decorations, decorations = none.
            let _ = x.conn.change_property32(PropMode::REPLACE, win, a._MOTIF_WM_HINTS, a._MOTIF_WM_HINTS, &[2, 0, 0, 0, 0]);
        }
        if spec.kind == WinKind::Dock {
            // Reserve the top strip.
            let h = (spec.h * s) as u32;
            x.set_cardinals(win, a._NET_WM_STRUT, &[0, 0, h, 0]);
            x.set_cardinals(win, a._NET_WM_STRUT_PARTIAL, &[0, 0, h, 0, 0, 0, 0, 0, 0, (spec.w * s) as u32, 0, 0]);
        }
        let _ = x.conn.map_window(win);
        x.flush();
        self.sizes.insert(win, (spec.w, spec.h));
        self.opened.push((win, spec));
        win
    }

    pub fn close(&mut self, win: WinId) {
        if !self.closing.contains(&win) {
            self.closing.push(win);
        }
    }
    pub fn quit(&mut self) {
        self.quit = true;
    }
    pub fn redraw(&mut self, win: WinId) {
        self.redraws.insert(win);
    }
    pub fn redraw_all(&mut self) {
        self.redraw_all = true;
    }
    pub fn is_open(&self, win: WinId) -> bool {
        self.sizes.contains_key(&win) && !self.closing.contains(&win)
    }
    pub fn windows(&self) -> Vec<WinId> {
        self.sizes.keys().copied().collect()
    }
    pub fn size(&self, win: WinId) -> (i32, i32) {
        self.sizes.get(&win).copied().unwrap_or((0, 0))
    }

    /// Call `App::tick` after `ms` milliseconds (earliest request wins).
    pub fn set_timer(&mut self, ms: u64) {
        let t = Instant::now() + Duration::from_millis(ms);
        self.timer = Some(match self.timer {
            Some(old) if old < t => old,
            _ => t,
        });
    }

    pub fn set_title(&mut self, win: WinId, title: &str) {
        self.x.set_string(win, self.x.atoms._NET_WM_NAME, title);
        let _ = self.x.conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes());
        self.x.flush();
    }

    pub fn resize(&mut self, win: WinId, w: i32, h: i32) {
        let s = self.scale;
        let _ = self.x.conn.configure_window(win, &ConfigureWindowAux::new().width((w * s) as u32).height((h * s) as u32));
        self.x.flush();
    }

    /// Move a window (logical root coordinates).
    pub fn move_window(&mut self, win: WinId, x: i32, y: i32) {
        let s = self.scale;
        let _ = self.x.conn.configure_window(win, &ConfigureWindowAux::new().x(x * s).y(y * s));
        self.x.flush();
    }

    /// Bring a window to the front and give it the keyboard.
    pub fn activate(&mut self, win: WinId) {
        let a = self.x.atoms._NET_ACTIVE_WINDOW;
        self.x.wm_request(win, a, [2, x11rb::CURRENT_TIME, 0, 0, 0]);
    }

    /// Where a window sits on screen (logical root coordinates).
    pub fn window_origin(&self, win: WinId) -> (i32, i32) {
        let (x, y) = self.x.root_origin(win);
        (x / self.scale, y / self.scale)
    }

    pub fn beep(&self) {
        if self.settings.get("alert-sound").map(|s| s == "none").unwrap_or(false) {
            return;
        }
        if platinum::theme::find_sound(self.settings.alert_sound()).is_some() {
            platinum::theme::play_sound(self.settings.alert_sound());
        } else {
            self.x.bell();
        }
    }

    // ---- dialogs ------------------------------------------------------------

    /// Show a modal alert. `kind`: "note", "caution" or "stop". The first
    /// button is the default; the result goes to `App::alert_result`.
    pub fn alert(&mut self, parent: Option<WinId>, tag: &str, kind: &str, message: &str, detail: &str, buttons: &[&str]) {
        let d = crate::dialogs::AlertDialog::new(tag, kind, message, detail, buttons);
        let (w, h) = d.size();
        let mut spec = WindowSpec::new("", w, h).kind(WinKind::Alert).no_close();
        spec.transient_for = parent;
        spec.pos = Some(self.centered(parent, w, h));
        if kind == "caution" || kind == "stop" {
            self.beep();
        }
        let win = self.open_window(spec);
        self.modal = Some(win);
        self.new_dialogs.push((win, Box::new(d)));
    }

    /// Ask for a file to open; the result goes to `App::file_result`.
    pub fn ask_open(&mut self, parent: Option<WinId>, tag: &str, dir: Option<PathBuf>) {
        self.file_dialog(parent, tag, dir, None);
    }
    /// Ask where to save; the result goes to `App::file_result`.
    pub fn ask_save(&mut self, parent: Option<WinId>, tag: &str, dir: Option<PathBuf>, name: &str) {
        self.file_dialog(parent, tag, dir, Some(name.to_string()));
    }
    /// Ask for a folder.
    pub fn ask_folder(&mut self, parent: Option<WinId>, tag: &str, dir: Option<PathBuf>) {
        self.ask_files(parent, tag, crate::dialogs::FileOpts { dir, folder: true, ..Default::default() });
    }

    fn file_dialog(&mut self, parent: Option<WinId>, tag: &str, dir: Option<PathBuf>, save: Option<String>) {
        self.ask_files(parent, tag, crate::dialogs::FileOpts { dir, save, ..Default::default() });
    }

    /// The general Open/Save/Choose dialog; the result goes to
    /// `App::file_result` (or `files_result` with `multiple`).
    pub fn ask_files(&mut self, parent: Option<WinId>, tag: &str, opts: crate::dialogs::FileOpts) {
        let d = crate::dialogs::FileDialog::with(tag, opts);
        let title = d.title();
        let (w, h) = d.size();
        let mut spec = WindowSpec::new(&title, w, h).kind(WinKind::Dialog).min(560, 340);
        spec.transient_for = parent;
        spec.pos = Some(self.centered(parent, w, h));
        let win = self.open_window(spec);
        self.modal = Some(win);
        self.new_dialogs.push((win, Box::new(d)));
    }

    /// Ask for a line of text ("Rename", "New Folder" and the like).
    pub fn ask_text(&mut self, parent: Option<WinId>, tag: &str, prompt: &str, initial: &str, ok: &str) {
        let d = crate::dialogs::PromptDialog::new(tag, prompt, initial, ok);
        let (w, h) = d.size();
        let mut spec = WindowSpec::new("", w, h).kind(WinKind::Alert).no_close();
        spec.transient_for = parent;
        spec.pos = Some(self.centered(parent, w, h));
        let win = self.open_window(spec);
        self.modal = Some(win);
        self.new_dialogs.push((win, Box::new(d)));
    }

    /// Top-left for a w×h window centred over `parent` (or the screen),
    /// a third of the way down as Mac alerts were.
    pub fn centered(&self, parent: Option<WinId>, w: i32, h: i32) -> (i32, i32) {
        let (sw, sh) = self.x.screen_size();
        let (sw, sh) = (sw / self.scale, sh / self.scale);
        if let Some(p) = parent {
            if let Some(&(pw, ph)) = self.sizes.get(&p) {
                let (px, py) = self.window_origin(p);
                return ((px + (pw - w) / 2).max(0), (py + (ph - h) / 3).max(40));
            }
        }
        ((sw - w) / 2, ((sh - h) / 3).max(40))
    }

    // ---- clipboard --------------------------------------------------------

    pub fn set_clipboard(&mut self, text: &str) {
        self.clip_secret = false;
        self.take_clipboard(text);
    }

    /// Copy a password: marked so clipboard managers (NeoOS's clipboard
    /// history too) don't keep it.
    pub fn set_secret_clipboard(&mut self, text: &str) {
        self.clip_secret = true;
        self.take_clipboard(text);
    }

    fn take_clipboard(&mut self, text: &str) {
        self.clip_text = Some(text.to_string());
        self.clip_png = None;
        self.own_clipboard();
    }

    /// Copy a picture (PNG bytes), offered to other programs as image/png.
    pub fn set_clipboard_image(&mut self, png: Vec<u8>) {
        self.clip_secret = false;
        self.clip_text = None;
        self.clip_png = Some(png);
        self.own_clipboard();
    }

    fn own_clipboard(&mut self) {
        let a = self.x.atoms.CLIPBOARD;
        let _ = self.x.conn.set_selection_owner(self.clip_win, a, x11rb::CURRENT_TIME);
        let _ = self.x.conn.set_selection_owner(self.clip_win, AtomEnum::PRIMARY.into(), x11rb::CURRENT_TIME);
        self.x.flush();
    }

    /// Whether this program holds the clipboard now.
    pub fn owns_clipboard(&self) -> bool {
        let owner = self.x.conn.get_selection_owner(self.x.atoms.CLIPBOARD).ok().and_then(|c| c.reply().ok()).map(|r| r.owner).unwrap_or(0);
        owner == self.clip_win && self.clip_win != 0
    }

    pub fn clipboard(&mut self) -> String {
        let a = &self.x.atoms;
        let owner = self.x.conn.get_selection_owner(a.CLIPBOARD).ok().and_then(|c| c.reply().ok()).map(|r| r.owner).unwrap_or(0);
        if owner == self.clip_win {
            return self.clip_text.clone().unwrap_or_default();
        }
        if owner == 0 {
            return String::new();
        }
        let _ = self.x.conn.delete_property(self.clip_win, a._NEOOS9_CLIP);
        let _ = self.x.conn.convert_selection(self.clip_win, a.CLIPBOARD, a.UTF8_STRING, a._NEOOS9_CLIP, x11rb::CURRENT_TIME);
        self.x.flush();
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            self.x.wait(20);
            while let Ok(Some(ev)) = self.x.conn.poll_for_event() {
                if let Event::SelectionNotify(e) = &ev {
                    if e.requestor == self.clip_win {
                        if e.property == x11rb::NONE {
                            return String::new();
                        }
                        return self.x.get_prop_bytes(self.clip_win, a._NEOOS9_CLIP, AtomEnum::ANY).map(|v| String::from_utf8_lossy(&v).to_string()).unwrap_or_default();
                    }
                }
                self.x.pending.borrow_mut().push_back(ev);
            }
        }
        String::new()
    }

    /// The picture on the clipboard as PNG bytes, if there is one.
    pub fn clipboard_image(&mut self) -> Option<Vec<u8>> {
        let a = self.x.atoms.clone();
        let owner = self.x.conn.get_selection_owner(a.CLIPBOARD).ok().and_then(|c| c.reply().ok()).map(|r| r.owner).unwrap_or(0);
        if owner == self.clip_win {
            return self.clip_png.clone();
        }
        if owner == 0 {
            return None;
        }
        let png = self.x.conn.intern_atom(false, b"image/png").ok()?.reply().ok()?.atom;
        let _ = self.x.conn.delete_property(self.clip_win, a._NEOOS9_CLIP);
        let _ = self.x.conn.convert_selection(self.clip_win, a.CLIPBOARD, png, a._NEOOS9_CLIP, x11rb::CURRENT_TIME);
        self.x.flush();
        let mut deadline = Instant::now() + Duration::from_millis(1500);
        // Large pictures come in pieces (the INCR protocol): each piece is
        // a new value of the property, and an empty one ends it.
        let mut incr: Option<Vec<u8>> = None;
        while Instant::now() < deadline {
            self.x.wait(20);
            while let Ok(Some(ev)) = self.x.conn.poll_for_event() {
                match &ev {
                    Event::SelectionNotify(e) if e.requestor == self.clip_win && incr.is_none() => {
                        if e.property == x11rb::NONE {
                            return None;
                        }
                        let r = self.x.conn.get_property(true, self.clip_win, a._NEOOS9_CLIP, AtomEnum::ANY, 0, u32::MAX / 4).ok()?.reply().ok()?;
                        if r.type_ == a.INCR {
                            incr = Some(vec![]);
                            self.x.flush();
                            continue;
                        }
                        return (!r.value.is_empty()).then_some(r.value);
                    }
                    Event::PropertyNotify(e) if incr.is_some() && e.window == self.clip_win && e.atom == a._NEOOS9_CLIP && e.state == Property::NEW_VALUE => {
                        let r = self.x.conn.get_property(true, self.clip_win, a._NEOOS9_CLIP, AtomEnum::ANY, 0, u32::MAX / 4).ok()?.reply().ok()?;
                        self.x.flush();
                        if r.value.is_empty() {
                            return incr.filter(|v| !v.is_empty());
                        }
                        incr.as_mut().unwrap().extend_from_slice(&r.value);
                        deadline = Instant::now() + Duration::from_millis(1500);
                        continue;
                    }
                    _ => {}
                }
                self.x.pending.borrow_mut().push_back(ev);
            }
        }
        None
    }

    // ---- menus and drags --------------------------------------------------

    /// Show a contextual menu at a root point (physical pixels).
    pub fn popup_menu(&mut self, items: &[MenuItem], rx: i32, ry: i32) -> Option<String> {
        crate::menutrack::popup(&self.x, items, rx, ry, self.accent, self.scale, true)
    }

    /// Drag an image (e.g. file icons) until the button is released.
    /// Returns the root point of the drop and the top-level window there.
    pub fn drag_image(&mut self, img: &Image, hot_x: i32, hot_y: i32) -> DragResult {
        crate::drag::run(self, img, hot_x, hot_y, &[], 0)
    }

    /// A drag with spring-loaded folders: resting `delay_ms` on one of
    /// `springs` (window, root rect in physical pixels) ends it early with
    /// `spring: Some(index)`; the button is still held, so drag again.
    pub fn drag_image_spring(&mut self, img: &Image, hot_x: i32, hot_y: i32, springs: &[(Window, platinum::Rect)], delay_ms: u64) -> DragResult {
        crate::drag::run(self, img, hot_x, hot_y, springs, delay_ms)
    }

    /// The Mac OS "zoom rects": outlines growing from `from` to `to`
    /// (logical root coordinates), as a window opens from an icon.
    pub fn zoom_rects(&self, from: platinum::Rect, to: platinum::Rect) {
        if self.settings.get("zoom-rects").map(|v| v == "0" || v == "false").unwrap_or(false) {
            return;
        }
        let s = self.scale;
        let phys = |r: platinum::Rect| platinum::Rect::new(r.x * s, r.y * s, r.w * s, r.h * s);
        self.x.zoom_rects(phys(from), phys(to));
    }

    pub fn play_sound(&self, name: &str) {
        platinum::theme::play_sound(name);
    }

    /// A waker for `win`, to redraw it from another thread.
    pub fn waker(&self, win: WinId) -> crate::x::Waker {
        // The window must exist on the server before another connection sends to it.
        self.x.flush();
        crate::x::Waker::new(win, self.x.atoms._NEOOS9_WAKE)
    }

    /// A waker for the app itself (no window needed): waking it calls
    /// `App::tick`. For background programs with no windows open.
    pub fn app_waker(&self) -> crate::x::Waker {
        let x = &self.x;
        let win = x.conn.generate_id().unwrap();
        let _ = x.conn.create_window(0, win, x.root, -1, -1, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new());
        x.flush();
        crate::x::Waker::new(win, x.atoms._NEOOS9_WAKE)
    }

    pub fn launch_self(&self, args: &[&str]) {
        if let Ok(exe) = crate::xdg::current_exe() {
            let mut argv = vec![exe.to_string_lossy().to_string()];
            argv.extend(args.iter().map(|s| s.to_string()));
            let _ = crate::xdg::spawn(&argv, None);
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DragResult {
    /// Root coordinates (physical) where the button was released.
    pub root_x: i32,
    pub root_y: i32,
    /// The client window there (ours or another program's), if any.
    pub target: Option<Window>,
    /// The drag was cancelled (Escape).
    pub cancelled: bool,
    /// Option/Alt held at drop: copy instead of move.
    pub copy: bool,
    /// The drag rested on this spring-loaded folder (an index into the
    /// springs given): the button is still down.
    pub spring: Option<usize>,
}

struct Win {
    spec: WindowSpec,
    w: i32,
    h: i32,
    canvas: Canvas,
    state: WinState,
    menus: Vec<Menu>,
    menus_sig: String,
    drawn: bool,
}

/// Serialise menus for the _NEOOS9_MENUS property the menu bar reads.
/// Lines: "M\ttitle", "I\tid\tlabel\tshortcut\tflags", "S", "B" (submenu
/// begin after an item) and "E" (submenu end). Flags: d disabled, c
/// checked, b bold.
pub fn serialize_menus(menus: &[Menu]) -> String {
    fn items(out: &mut String, its: &[MenuItem]) {
        for it in its {
            if it.separator {
                out.push_str("S\n");
                continue;
            }
            let mut flags = String::new();
            if !it.enabled {
                flags.push('d');
            }
            if it.checked {
                flags.push('c');
            }
            if it.bold {
                flags.push('b');
            }
            out.push_str(&format!("I\t{}\t{}\t{}\t{}\n", it.id.replace(['\t', '\n'], " "), it.label.replace(['\t', '\n'], " "), it.shortcut, flags));
            if let Some(sub) = &it.submenu {
                out.push_str("B\n");
                items(out, sub);
                out.push_str("E\n");
            }
        }
    }
    let mut out = String::new();
    for m in menus {
        out.push_str(&format!("M\t{}\t{}\n", m.title.replace(['\t', '\n'], " "), if m.enabled { "" } else { "d" }));
        items(&mut out, &m.items);
    }
    out
}

pub fn parse_menus(s: &str) -> Vec<Menu> {
    let mut menus: Vec<Menu> = vec![];
    // Stack of item lists being filled (for submenus).
    let mut stack: Vec<Vec<MenuItem>> = vec![];
    for line in s.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f.first().copied() {
            Some("M") => {
                if let Some(m) = menus.last_mut() {
                    if let Some(items) = stack.pop() {
                        m.items = items;
                    }
                }
                stack.clear();
                stack.push(vec![]);
                let mut m = Menu::new(f.get(1).unwrap_or(&""), vec![]);
                m.enabled = !f.get(2).map(|s| s.contains('d')).unwrap_or(false);
                menus.push(m);
            }
            Some("I") => {
                let flags = f.get(4).copied().unwrap_or("");
                let it = MenuItem {
                    id: f.get(1).unwrap_or(&"").to_string(),
                    label: f.get(2).unwrap_or(&"").to_string(),
                    shortcut: f.get(3).unwrap_or(&"").to_string(),
                    enabled: !flags.contains('d'),
                    checked: flags.contains('c'),
                    bold: flags.contains('b'),
                    ..Default::default()
                };
                if let Some(top) = stack.last_mut() {
                    top.push(it);
                }
            }
            Some("S") => {
                if let Some(top) = stack.last_mut() {
                    top.push(MenuItem::sep());
                }
            }
            Some("B") => stack.push(vec![]),
            Some("E") => {
                if stack.len() > 1 {
                    let sub = stack.pop().unwrap();
                    if let Some(parent) = stack.last_mut().and_then(|t| t.last_mut()) {
                        parent.submenu = Some(sub);
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(m) = menus.last_mut() {
        if let Some(items) = stack.into_iter().next() {
            m.items = items;
        }
    }
    menus
}

/// Find a menu item by index path [menu, item, sub, ...].
fn menu_item_by_path<'a>(menus: &'a [Menu], path: &[usize]) -> Option<&'a MenuItem> {
    let (&m, rest) = path.split_first()?;
    crate::menutrack::item_at_path(&menus.get(m)?.items, rest)
}

fn find_shortcut(items: &[MenuItem], key: char, shift: bool, alt: bool) -> Option<String> {
    for it in items {
        if let Some(sub) = &it.submenu {
            if let Some(id) = find_shortcut(sub, key, shift, alt) {
                return Some(id);
            }
        }
        if it.shortcut.is_empty() || !it.enabled {
            continue;
        }
        let (s, a, k) = platinum::menu::parse_shortcut(&it.shortcut);
        let kc = k.chars().next().map(|c| c.to_ascii_lowercase());
        if k.chars().count() == 1 && kc == Some(key.to_ascii_lowercase()) && s == shift && a == alt {
            return Some(it.id.clone());
        }
    }
    None
}

pub struct Runtime<A: App> {
    app: A,
    cx: Cx,
    wins: HashMap<WinId, Win>,
    dialogs: HashMap<WinId, Box<dyn Dialog>>,
    last_click: (Instant, i32, i32, u32, WinId),
}

/// Start an application: connect, build it with `init`, run until it quits.
pub fn run<A: App>(name: &str, class: &str, icon: Option<Image>, init: impl FnOnce(&mut Cx) -> A) {
    let x = match X::connect() {
        Ok(x) => Rc::new(x),
        Err(e) => {
            eprintln!("{name}: {e}");
            std::process::exit(1);
        }
    };
    let settings = Settings::load();
    platinum::sound::configure(&settings);
    // A hidden window that owns our clipboard selection.
    let clip_win = x.conn.generate_id().unwrap();
    let _ = x.conn.create_window(0, clip_win, x.root, -10, -10, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE));
    // Watch the root for settings changes.
    let _ = x.conn.change_window_attributes(x.root, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE));
    x.flush();
    let mut cx = Cx {
        x: x.clone(),
        accent: settings.accent(),
        highlight: settings.highlight(),
        scale: settings.scale(),
        settings,
        app_name: name.to_string(),
        app_class: class.to_string(),
        app_icon: icon,
        now: Instant::now(),
        opened: vec![],
        closing: vec![],
        redraws: HashSet::new(),
        redraw_all: false,
        quit: false,
        timer: None,
        new_dialogs: vec![],
        sizes: HashMap::new(),
        clip_win,
        clip_secret: false,
        clip_text: None,
        clip_png: None,
        modal: None,
        timed: vec![],
    };
    let app = init(&mut cx);
    let mut rt = Runtime { app, cx, wins: HashMap::new(), dialogs: HashMap::new(), last_click: (Instant::now(), 0, 0, 0, 0) };
    rt.main_loop();
}

impl<A: App> Runtime<A> {
    fn apply(&mut self) {
        for (id, spec) in std::mem::take(&mut self.cx.opened) {
            let (w, h) = (spec.w, spec.h);
            self.wins.insert(
                id,
                Win { spec, w, h, canvas: Canvas::new(w, h), state: WinState::default(), menus: vec![], menus_sig: String::new(), drawn: false },
            );
            self.cx.redraws.insert(id);
        }
        for (id, d) in std::mem::take(&mut self.cx.new_dialogs) {
            self.dialogs.insert(id, d);
        }
        for id in std::mem::take(&mut self.cx.closing) {
            if self.wins.remove(&id).is_some() {
                let _ = self.cx.x.conn.destroy_window(id);
                self.cx.x.backing.borrow_mut().remove(&id);
            }
            self.dialogs.remove(&id);
            self.cx.sizes.remove(&id);
            if self.cx.modal == Some(id) {
                self.cx.modal = self.dialogs.keys().next().copied();
            }
        }
        self.cx.x.flush();
    }

    fn main_loop(&mut self) {
        loop {
            self.apply();
            if self.cx.quit || (self.wins.is_empty() && !self.app.persistent()) {
                break;
            }
            // Redraws.
            let mut todo: Vec<WinId> = if self.cx.redraw_all { self.wins.keys().copied().collect() } else { self.cx.redraws.iter().copied().collect() };
            self.cx.redraw_all = false;
            self.cx.redraws.clear();
            todo.sort_unstable();
            todo.dedup();
            for w in todo {
                self.frame(w);
            }
            self.apply();
            self.cx.x.flush();

            // Sleep until an event, the app timer or a caret blink.
            let now = Instant::now();
            let mut deadline = self.cx.timer;
            let blink = Duration::from_millis(self.cx.settings.caret_blink_ms().max(100) as u64);
            for &(t, _) in &self.cx.timed {
                deadline = Some(deadline.map_or(t, |d| d.min(t)));
            }
            for w in self.wins.values() {
                if w.state.caret_visible_needed {
                    let t = w.state.caret_since + blink;
                    deadline = Some(deadline.map_or(t, |d| d.min(t)));
                }
            }
            let timeout = match deadline {
                Some(d) if d > now => (d - now).as_millis().min(i32::MAX as u128) as i32,
                Some(_) => 0,
                None => -1,
            };
            if self.cx.x.pending.borrow().is_empty() {
                self.cx.x.wait(timeout);
            }
            self.cx.now = Instant::now();
            // Drain events.
            let mut n = 0;
            while let Some(ev) = self.cx.x.next_event() {
                self.event(ev);
                n += 1;
                if n > 500 {
                    break;
                }
            }
            // Connection still alive? (Keep any event this picks up: losing
            // an Expose left gray boxes where windows had covered others.)
            match self.cx.x.conn.poll_for_event() {
                Err(_) => break,
                Ok(Some(ev)) => self.cx.x.pending.borrow_mut().push_back(ev),
                Ok(None) => {}
            }
            let now = Instant::now();
            if let Some(t) = self.cx.timer {
                if now >= t {
                    self.cx.timer = None;
                    self.cx.now = now;
                    self.app.tick(&mut self.cx);
                }
            }
            let due: Vec<WinId> = self.cx.timed.iter().filter(|e| now >= e.0).map(|e| e.1).collect();
            self.cx.timed.retain(|e| now < e.0);
            self.cx.redraws.extend(due);
            for (id, w) in self.wins.iter_mut() {
                if w.state.caret_visible_needed && now >= w.state.caret_since + blink {
                    w.state.caret_on = !w.state.caret_on;
                    w.state.caret_since = now;
                    self.cx.redraws.insert(*id);
                }
            }
        }
    }

    fn frame(&mut self, id: WinId) {
        let scale = self.cx.scale;
        for pass in 0..4 {
            let Runtime { app, cx, wins, dialogs, .. } = self;
            let Some(win) = wins.get_mut(&id) else { return };
            win.canvas.resize(win.w, win.h);
            win.canvas.clear(win.spec.bg);
            let mut outcome = None;
            let again;
            {
                let mut ui = Ui::new(&mut win.canvas, cx, &mut win.state, id, win.w, win.h);
                if let Some(d) = dialogs.get_mut(&id) {
                    outcome = d.ui(&mut ui);
                } else {
                    app.ui(&mut ui);
                }
                again = ui.finish();
            }
            win.state.input.clear_transient();
            if let Some(o) = outcome {
                self.cx.close(id);
                self.dialogs.remove(&id);
                if self.cx.modal == Some(id) {
                    self.cx.modal = None;
                }
                match o {
                    Outcome::Alert(tag, b) => self.app.alert_result(&mut self.cx, &tag, b),
                    Outcome::File(tag, p) => self.app.file_result(&mut self.cx, &tag, p),
                    Outcome::Files(tag, p) => self.app.files_result(&mut self.cx, &tag, p),
                    Outcome::Text(tag, t) => self.app.text_result(&mut self.cx, &tag, t),
                }
                return;
            }
            if !again || pass == 3 {
                break;
            }
        }
        // Upload what changed.
        let Some(win) = self.wins.get_mut(&id) else { return };
        let x = &self.cx.x;
        let (w, h) = (win.canvas.w, win.canvas.h);
        let mut backing = x.backing.borrow_mut();
        let bk = backing.entry(id).or_insert_with(|| crate::x::Backing { px: vec![], w: 0, h: 0, scale });
        let region = if (bk.w, bk.h) != (w, h) || bk.px.len() != win.canvas.px.len() || !win.drawn || bk.scale != scale {
            Some(Rect::new(0, 0, w, h))
        } else {
            diff_rect(&bk.px, &win.canvas.px, w, h)
        };
        if std::env::var_os("NEOUI_DEBUG").is_some() { eprintln!("frame {id} {w}x{h} region {:?}", region); }
        if let Some(r) = region {
            x.put_canvas(id, &win.canvas, r, scale);
            bk.px.clear();
            bk.px.extend_from_slice(&win.canvas.px);
            bk.w = w;
            bk.h = h;
            bk.scale = scale;
        }
        drop(backing);
        win.drawn = true;
        // Publish menus when they change.
        if !self.dialogs.contains_key(&id) && matches!(win.spec.kind, WinKind::Normal | WinKind::Utility | WinKind::Desktop | WinKind::Dialog) {
            let menus = self.app.menus(id);
            let sig = serialize_menus(&menus);
            if sig != win.menus_sig {
                x.set_string(id, x.atoms._NEOOS9_MENUS, &sig);
                win.menus_sig = sig;
            }
            win.menus = menus;
        }
    }

    fn dispatch_menu(&mut self, win: WinId, id: &str) {
        // Edit commands go to a focused text field first.
        if let Some(w) = self.wins.get_mut(&win) {
            if w.state.focus.is_some() && id.starts_with("edit.") {
                w.state.pending_edit = Some(id.to_string());
                self.cx.redraws.insert(win);
                return;
            }
        }
        if self.dialogs.contains_key(&win) {
            return;
        }
        self.app.menu(&mut self.cx, win, id);
        self.cx.redraw_all = true;
    }

    fn event(&mut self, ev: Event) {
        if std::env::var_os("NEOUI_DEBUG").is_some() && !matches!(ev, Event::MotionNotify(_)) { eprintln!("ev {:?}", ev); }
        if self.app.x_event(&mut self.cx, &ev) {
            return;
        }
        let scale = self.cx.scale;
        match ev {
            Event::Expose(e) => {
                if std::env::var_os("NEOUI_DEBUG").is_some() { eprintln!("expose {} {:?}", e.window, (e.x,e.y,e.width,e.height,e.count)); }
                if let Some(w) = self.wins.get_mut(&e.window) {
                    if !(w.drawn && self.cx.x.replay(e.window, e.x as i32, e.y as i32, e.width as i32, e.height as i32)) {
                        self.cx.redraws.insert(e.window);
                    }
                }
            }
            Event::ConfigureNotify(e) => {
                if let Some(w) = self.wins.get_mut(&e.window) {
                    let (nw, nh) = (scale.div_round(e.width as i32), scale.div_round(e.height as i32));
                    if nw != w.w || nh != w.h {
                        w.w = nw.max(1);
                        w.h = nh.max(1);
                        self.cx.sizes.insert(e.window, (w.w, w.h));
                        self.app.resized(&mut self.cx, e.window, w.w, w.h);
                        self.cx.redraws.insert(e.window);
                    }
                }
            }
            Event::ButtonPress(e) => {
                if let Some(m) = self.cx.modal {
                    if m != e.event && self.wins.contains_key(&e.event) && self.wins.contains_key(&m) {
                        self.cx.beep();
                        self.cx.activate(m);
                        return;
                    }
                }
                let now = Instant::now();
                let (mx, my) = (e.event_x as i32 / scale, e.event_y as i32 / scale);
                let Some(w) = self.wins.get_mut(&e.event) else { return };
                let inp = &mut w.state.input;
                inp.mx = mx;
                inp.my = my;
                inp.root_x = e.root_x as i32;
                inp.root_y = e.root_y as i32;
                inp.mods = crate::x::Mods::from_state(u16::from(e.state));
                match e.detail {
                    1 => {
                        let dc = Duration::from_millis(self.cx.settings.double_click_ms() as u64);
                        let (t, lx, ly, n, lw) = self.last_click;
                        let count = if lw == e.event && now - t < dc && (lx - mx).abs() < 5 && (ly - my).abs() < 5 { n + 1 } else { 1 };
                        self.last_click = (now, mx, my, count, e.event);
                        inp.pressed = true;
                        inp.down = true;
                        inp.clicks = count;
                        inp.press_x = mx;
                        inp.press_y = my;
                        if inp.mods.ctrl && !inp.mods.shift {
                            // Control-click is the contextual-menu click.
                            inp.right_pressed = true;
                            inp.pressed = false;
                            inp.down = false;
                        }
                    }
                    2 => inp.middle_pressed = true,
                    3 => inp.right_pressed = true,
                    4 => inp.scroll -= 1,
                    5 => inp.scroll += 1,
                    6 => inp.scroll_x -= 1,
                    7 => inp.scroll_x += 1,
                    _ => {}
                }
                w.state.caret_on = true;
                w.state.caret_since = now;
                if (4..=7).contains(&e.detail) {
                    // Wheel/trackpad scrolling comes in bursts: add them
                    // up and draw once after the queued events.
                    self.cx.redraws.insert(e.event);
                } else {
                    self.frame(e.event);
                }
            }
            Event::ButtonRelease(e) => {
                let (mx, my) = (e.event_x as i32 / scale, e.event_y as i32 / scale);
                let Some(w) = self.wins.get_mut(&e.event) else { return };
                if e.detail == 1 {
                    let inp = &mut w.state.input;
                    inp.mx = mx;
                    inp.my = my;
                    inp.released = true;
                    inp.down = false;
                    self.frame(e.event);
                }
            }
            Event::MotionNotify(mut e) => {
                // Coalesce motion.
                while let Ok(Some(next)) = self.cx.x.conn.poll_for_event() {
                    match next {
                        Event::MotionNotify(n) if n.event == e.event => e = n,
                        other => {
                            self.cx.x.pending.borrow_mut().push_back(other);
                            break;
                        }
                    }
                }
                let Some(w) = self.wins.get_mut(&e.event) else { return };
                let inp = &mut w.state.input;
                inp.mx = e.event_x as i32 / scale;
                inp.my = e.event_y as i32 / scale;
                inp.root_x = e.root_x as i32;
                inp.root_y = e.root_y as i32;
                inp.mods = crate::x::Mods::from_state(u16::from(e.state));
                inp.down = u16::from(e.state) & 0x100 != 0;
                let (mx, my) = (inp.mx, inp.my);
                let want = w.state.cursor_rects.iter().rev().find(|(r, _)| r.contains(mx, my)).map(|c| c.1).unwrap_or(platinum::cursors::Shape::Arrow);
                if w.state.cur_shape != Some(want) {
                    w.state.cur_shape = Some(want);
                    let cur = self.cx.x.cursor(want, scale);
                    let _ = self.cx.x.conn.change_window_attributes(e.event, &ChangeWindowAttributesAux::new().cursor(cur));
                }
                if inp.down || w.state.wants_motion {
                    self.frame(e.event);
                }
            }
            Event::LeaveNotify(e) => {
                if let Some(w) = self.wins.get_mut(&e.event) {
                    if !w.state.input.down {
                        w.state.input.mx = -10000;
                        w.state.input.my = -10000;
                        if w.state.wants_motion {
                            self.cx.redraws.insert(e.event);
                        }
                    }
                }
            }
            Event::KeyPress(e) => {
                let ke = self.cx.x.keymap.borrow().translate(e.detail, u16::from(e.state));
                self.key(e.event, ke);
            }
            Event::FocusIn(e) => {
                if let Some(w) = self.wins.get_mut(&e.event) {
                    w.state.focused = true;
                    self.cx.redraws.insert(e.event);
                }
            }
            Event::FocusOut(e) => {
                if let Some(w) = self.wins.get_mut(&e.event) {
                    if e.mode != NotifyMode::GRAB && e.mode != NotifyMode::UNGRAB {
                        w.state.focused = false;
                        self.cx.redraws.insert(e.event);
                    }
                }
            }
            Event::ClientMessage(e) => {
                let a = &self.cx.x.atoms;
                let data = e.data.as_data32();
                if e.type_ == a.WM_PROTOCOLS && data[0] == a.WM_DELETE_WINDOW {
                    if let Some(d) = self.dialogs.get_mut(&e.window) {
                        if let Some(o) = d.cancel() {
                            self.cx.close(e.window);
                            self.dialogs.remove(&e.window);
                            match o {
                                Outcome::Alert(t, b) => self.app.alert_result(&mut self.cx, &t, b),
                                Outcome::File(t, p) => self.app.file_result(&mut self.cx, &t, p),
                                Outcome::Files(t, _) => self.app.files_result(&mut self.cx, &t, vec![]),
                                Outcome::Text(t, _) => self.app.text_result(&mut self.cx, &t, None),
                            }
                        }
                    } else if self.wins.contains_key(&e.window) {
                        self.app.close(&mut self.cx, e.window);
                        self.cx.redraw_all = true;
                    }
                } else if e.type_ == a._NEOOS9_WAKE {
                    if self.wins.contains_key(&e.window) {
                        self.cx.redraws.insert(e.window);
                    } else {
                        // An app waker: run tick now.
                        self.cx.timer = Some(Instant::now());
                    }
                } else if e.type_ == a._NEOOS9_MENU_CMD {
                    if let Some(w) = self.wins.get(&e.window) {
                        let mut path = vec![data[0] as usize, data[1] as usize];
                        for &d in &data[2..5] {
                            if d == 0 {
                                break;
                            }
                            path.push(d as usize - 1);
                        }
                        if let Some(it) = menu_item_by_path(&w.menus, &path) {
                            let id = it.id.clone();
                            self.dispatch_menu(e.window, &id);
                        }
                    }
                }
            }
            Event::PropertyNotify(e) => {
                if e.window == self.cx.x.root && e.atom == self.cx.x.atoms._NEOOS9_SETTINGS {
                    self.cx.settings = Settings::load();
                    platinum::sound::configure(&self.cx.settings);
                    self.cx.accent = self.cx.settings.accent();
                    self.cx.highlight = self.cx.settings.highlight();
                    self.app.settings_changed(&mut self.cx);
                    self.cx.redraw_all = true;
                }
            }
            Event::SelectionRequest(e) => self.selection_request(e),
            Event::SelectionClear(e) => {
                if e.owner == self.cx.clip_win && e.selection == self.cx.x.atoms.CLIPBOARD {
                    self.cx.clip_text = None;
                    self.cx.clip_png = None;
                }
            }
            Event::MappingNotify(_) => {
                *self.cx.x.keymap.borrow_mut() = crate::x::Keymap::load(&self.cx.x.conn);
            }
            _ => {}
        }
    }

    fn key(&mut self, win: WinId, ke: KeyEvent) {
        if !self.wins.contains_key(&win) {
            return;
        }
        // ⌘-shortcuts go to the menus (in a terminal, only Ctrl+Shift or Super).
        let raw = self.wins.get(&win).map(|w| w.spec.raw_ctrl).unwrap_or(false);
        let shortcut = if raw { ke.mods.sup || (ke.mods.ctrl && ke.mods.shift) } else { ke.mods.cmd() };
        if shortcut && !self.dialogs.contains_key(&win) {
            if let Key::Char(c) = ke.key {
                let menus = self.wins.get(&win).map(|w| w.menus.clone()).unwrap_or_default();
                // ⌘+ (shifted =, or the keypad) is ⌘= in menus, as on the Mac.
                let (c, shift) = if c == '+' { ('=', false) } else { (c, ke.mods.shift) };
                let found = menus.iter().filter(|m| m.enabled).find_map(|m| find_shortcut(&m.items, c, shift, ke.mods.alt));
                if let Some(id) = found {
                    self.dispatch_menu(win, &id);
                    return;
                }
                // Unclaimed in a terminal: the terminal gets it.
                if !raw {
                // Standard editing keys for text fields even without menus.
                let std_edit = match c {
                    'x' => Some("edit.cut"),
                    'c' => Some("edit.copy"),
                    'v' => Some("edit.paste"),
                    'a' => Some("edit.select_all"),
                    'z' => Some("edit.undo"),
                    _ => None,
                };
                if let Some(id) = std_edit {
                    if self.wins.get(&win).map(|w| w.state.focus.is_some()).unwrap_or(false) {
                        self.dispatch_menu(win, id);
                        return;
                    }
                }
                if c == 'w' {
                    if self.dialogs.contains_key(&win) {
                        return;
                    }
                    if self.wins.get(&win).map(|w| w.spec.closable).unwrap_or(false) {
                        self.app.close(&mut self.cx, win);
                        self.cx.redraw_all = true;
                    }
                    return;
                }
                }
            }
        }
        let now = Instant::now();
        if let Some(w) = self.wins.get_mut(&win) {
            w.state.caret_on = true;
            w.state.caret_since = now;
            w.state.input.keys.push((ke, false));
            w.state.input.mods = w.state.input.keys.last().map(|k| k.0.mods).unwrap_or_default();
        }
        self.frame(win);
    }

    fn selection_request(&mut self, e: SelectionRequestEvent) {
        let x = &self.cx.x;
        let a = &x.atoms;
        let mut prop = e.property;
        if prop == x11rb::NONE {
            prop = e.target;
        }
        let text = self.cx.clip_text.clone();
        let png = self.cx.clip_png.clone();
        let png_atom = if png.is_some() { x.conn.intern_atom(false, b"image/png").ok().and_then(|c| c.reply().ok()).map(|r| r.atom).unwrap_or(0) } else { 0 };
        if let Some(bytes) = png.filter(|_| png_atom != 0) {
            let ok = if e.target == a.TARGETS {
                let _ = x.conn.change_property32(PropMode::REPLACE, e.requestor, prop, AtomEnum::ATOM, &[a.TARGETS, png_atom]);
                true
            } else if e.target == png_atom {
                // Too big for one request: refuse rather than fail midway.
                bytes.len() + 64 < { use x11rb::connection::RequestConnection; x.conn.maximum_request_bytes() } && x.conn.change_property8(PropMode::REPLACE, e.requestor, prop, png_atom, &bytes).is_ok()
            } else {
                false
            };
            let ev = SelectionNotifyEvent {
                response_type: SELECTION_NOTIFY_EVENT,
                sequence: 0,
                time: e.time,
                requestor: e.requestor,
                selection: e.selection,
                target: e.target,
                property: if ok { prop } else { x11rb::NONE },
            };
            let _ = x.conn.send_event(false, e.requestor, EventMask::NO_EVENT, ev);
            x.flush();
            return;
        }
        // A password: say so (the KDE convention clipboard managers follow).
        let hint = if self.cx.clip_secret { x.conn.intern_atom(false, b"x-kde-passwordManagerHint").ok().and_then(|c| c.reply().ok()).map(|r| r.atom).unwrap_or(0) } else { 0 };
        let ok = match text {
            Some(_) if e.target == a.TARGETS => {
                let mut t = vec![a.TARGETS, a.UTF8_STRING, AtomEnum::STRING.into(), a.TEXT];
                if hint != 0 {
                    t.push(hint);
                }
                let _ = x.conn.change_property32(PropMode::REPLACE, e.requestor, prop, AtomEnum::ATOM, &t);
                true
            }
            Some(_) if hint != 0 && e.target == hint => {
                let _ = x.conn.change_property8(PropMode::REPLACE, e.requestor, prop, a.UTF8_STRING, b"secret");
                true
            }
            Some(t) if e.target == a.UTF8_STRING || e.target == a.TEXT || e.target == u32::from(AtomEnum::STRING) => {
                let ty = if e.target == u32::from(AtomEnum::STRING) { AtomEnum::STRING.into() } else { a.UTF8_STRING };
                let _ = x.conn.change_property8(PropMode::REPLACE, e.requestor, prop, ty, t.as_bytes());
                true
            }
            _ => false,
        };
        let ev = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: e.time,
            requestor: e.requestor,
            selection: e.selection,
            target: e.target,
            property: if ok { prop } else { x11rb::NONE },
        };
        let _ = x.conn.send_event(false, e.requestor, EventMask::NO_EVENT, ev);
        x.flush();
    }
}

/// Bounding box of pixels that differ.
fn diff_rect(a: &[u32], b: &[u32], w: i32, h: i32) -> Option<Rect> {
    let mut y0 = -1;
    let mut y1 = -1;
    for y in 0..h {
        let r = (y * w) as usize..((y + 1) * w) as usize;
        if a[r.clone()] != b[r] {
            if y0 < 0 {
                y0 = y;
            }
            y1 = y;
        }
    }
    if y0 < 0 {
        return None;
    }
    let mut x0 = w;
    let mut x1 = -1;
    for y in y0..=y1 {
        let row = (y * w) as usize;
        for x in 0..w {
            if a[row + x as usize] != b[row + x as usize] {
                x0 = x0.min(x);
                x1 = x1.max(x);
                break;
            }
        }
        for x in (0..w).rev() {
            if a[row + x as usize] != b[row + x as usize] {
                x1 = x1.max(x);
                break;
            }
        }
    }
    Some(Rect::new(x0, y0, x1 - x0 + 1, y1 - y0 + 1))
}

/// Standard menus most applications share.
pub mod std_menus {
    use platinum::menu::{Menu, MenuItem};

    pub fn edit(can_undo: bool, has_sel: bool, editable: bool) -> Menu {
        Menu::new(
            "Edit",
            vec![
                MenuItem::new("edit.undo", "Undo").key("Z").enabled(can_undo),
                MenuItem::sep(),
                MenuItem::new("edit.cut", "Cut").key("X").enabled(has_sel && editable),
                MenuItem::new("edit.copy", "Copy").key("C").enabled(has_sel),
                MenuItem::new("edit.paste", "Paste").key("V").enabled(editable),
                MenuItem::new("edit.clear", "Clear").enabled(has_sel && editable),
                MenuItem::new("edit.select_all", "Select All").key("A"),
            ],
        )
    }

    pub fn edit_disabled() -> Menu {
        let mut m = edit(false, false, false);
        for it in m.items.iter_mut() {
            it.enabled = false;
        }
        m
    }

    /// A "File" menu with only Close and Quit.
    pub fn file_basic() -> Menu {
        Menu::new("File", vec![MenuItem::new("file.close", "Close Window").key("W"), MenuItem::sep(), MenuItem::new("app.quit", "Quit").key("Q")])
    }

    pub fn help(app: &str) -> Menu {
        Menu::new("Help", vec![MenuItem::new("help.about", &format!("About {app}…")), MenuItem::new("help.help", &format!("{app} Help")).key("?")])
    }
}
