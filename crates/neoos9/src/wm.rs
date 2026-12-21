//! The NeoOS 9 window manager: a reparenting X11 window manager that draws
//! Platinum frames and behaves like the Mac OS 8/9 window manager —
//! click-to-front, application layers, WindowShade collapse, zoom, the
//! grow box, and hiding applications.

use neoui::x::{Atoms, Key, X};
use platinum::sound;
use platinum::frame::{self, FrameState, Part, Style};
use platinum::{Canvas, Rect, Settings};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::wrapper::ConnectionExt as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ty {
    Normal,
    Dialog,
    Utility,
    Dock,
    Desktop,
    Splash,
    Notification,
}

struct Client {
    win: Window,
    frame: Window,
    grow: Window,
    /// Frame (or bare client) position, physical root pixels.
    x: i32,
    y: i32,
    /// Client size, physical.
    w: i32,
    h: i32,
    title: String,
    class: String,
    ty: Ty,
    style: Style,
    decorated: bool,
    has_close: bool,
    has_zoom: bool,
    has_collapse: bool,
    has_grow: bool,
    collapsed: bool,
    /// Minimised into the Control Strip (modern minimise, when chosen).
    minimized: bool,
    /// The virtual desktop it's on (STICKY: all of them).
    desk: u32,
    /// Unmapped because its desktop isn't showing.
    desk_hidden: bool,
    zoom_restore: Option<(i32, i32, i32, i32)>,
    fs_restore: Option<(i32, i32, i32, i32)>,
    fullscreen: bool,
    hidden: bool,
    above: bool,
    /// _NET_WM_STATE_BELOW: just above the desktop, under other windows.
    below: bool,
    transient_for: Option<Window>,
    modal: bool,
    delete_proto: bool,
    take_focus: bool,
    input_hint: bool,
    min: (i32, i32),
    max: (i32, i32),
    ignore_unmaps: u32,
    /// _NET_WM_STRUT_PARTIAL: left, right, top, bottom, then each one's start/end.
    strut: [u32; 12],
    /// The frame edges the pointer is over (for its resize cursor).
    hover_edges: u8,
    pressed: Part,
    canvas: Canvas,
}

const EDGE_L: u8 = 1;
const EDGE_R: u8 = 2;
const EDGE_T: u8 = 4;
const EDGE_B: u8 = 8;

/// _NET_WM_MOVERESIZE directions 0–7 (top-left clockwise to left) as edges.
fn moveresize_edges(dir: u32) -> u8 {
    match dir {
        0 => EDGE_T | EDGE_L,
        1 => EDGE_T,
        2 => EDGE_T | EDGE_R,
        3 => EDGE_R,
        4 => EDGE_B | EDGE_R,
        5 => EDGE_B,
        6 => EDGE_B | EDGE_L,
        _ => EDGE_L,
    }
}

fn edge_cursor(edges: u8) -> platinum::cursors::Shape {
    use platinum::cursors::Shape;
    match edges {
        e if e == EDGE_T | EDGE_L || e == EDGE_B | EDGE_R => Shape::Nwse,
        e if e == EDGE_T | EDGE_R || e == EDGE_B | EDGE_L => Shape::Nesw,
        EDGE_L | EDGE_R => Shape::HResize,
        EDGE_T | EDGE_B => Shape::VResize,
        _ => Shape::Arrow,
    }
}

enum Drag {
    None,
    /// `snap`: the half (or whole) of the screen the window will fill when
    /// dropped at a screen edge, shown as an outline.
    Move { win: Window, dx: i32, dy: i32, start: (i32, i32), moved: bool, outline: Option<Rect>, snap: Option<Rect> },
    /// `edges`: which sides move (`EDGE_*`); `g0` the frame position and client size at the start.
    Resize { win: Window, ox: i32, oy: i32, g0: (i32, i32, i32, i32), edges: u8, outline: Option<Rect> },
    Box { win: Window, part: Part },
}

struct Wm {
    x: X,
    s: platinum::Scale,
    settings: Settings,
    clients: HashMap<Window, Client>,
    /// Frame/grow window -> client window.
    frames: HashMap<Window, Window>,
    /// Client windows, bottom to top.
    stack: Vec<Window>,
    focused: Option<Window>,
    history: Vec<Window>,
    drag: Drag,
    last_click: (Instant, Window, i32, i32),
    screen: (i32, i32),
    monitors: Vec<Rect>,
    check_win: Window,
    gc_xor: Gcontext,
    cursor: Cursor,
    tab_keys: Vec<u8>,
    f4_keys: Vec<u8>,
    esc_keys: Vec<u8>,
    /// S, for Super+Shift+S (the screenshot tool).
    s_keys: Vec<u8>,
    /// Space, for Super+Space (Quick Find).
    space_keys: Vec<u8>,
    /// Volume and brightness keys: keycode -> action.
    media_keys: Vec<(u8, &'static str)>,
    hidden_classes: Vec<String>,
    /// The outline shown where a dragged window will snap (0: not made yet).
    snap_win: Window,
    /// Virtual desktops: the one showing and how many there are (1 when
    /// they're switched off).
    desk: u32,
    ndesks: u32,
    /// 1–9 and the Left/Right arrows (for Super+number, Super+Ctrl+arrow).
    digit_keys: Vec<(u8, u32)>,
    arrow_keys: Vec<(u8, i32)>,
}

/// _NET_WM_DESKTOP for windows on every desktop.
const STICKY: u32 = 0xFFFF_FFFF;

fn atoms(wm: &Wm) -> &Atoms {
    &wm.x.atoms
}

/// The classic arrow cursor.
fn arrow_cursor(x: &X) -> Cursor {
    x.cursor(platinum::cursors::Shape::Arrow, platinum::Settings::load().scale())
}

pub fn run() {
    let x = match X::connect() {
        Ok(x) => x,
        Err(e) => {
            eprintln!("neoos9-wm: {e}");
            std::process::exit(1);
        }
    };
    let root = x.root;
    let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY | EventMask::FOCUS_CHANGE;
    // After a restart in place the server may not have let go of the old
    // window manager yet: give it a few seconds before giving up.
    let mut tries = 0;
    loop {
        let res = x.conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(mask)).ok().map(|c| c.check());
        match res {
            Some(Err(_)) if tries < 30 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            Some(Err(_)) => {
                eprintln!("neoos9-wm: another window manager is already running");
                std::process::exit(1);
            }
            _ => break,
        }
    }
    let settings = Settings::load();
    sound::configure(&settings);
    let s = settings.scale();
    let screen = x.screen_size();
    let check_win = x.conn.generate_id().unwrap();
    let _ = x.conn.create_window(0, check_win, root, -1, -1, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new());
    let gc_xor = x.conn.generate_id().unwrap();
    let _ = x.conn.create_gc(
        gc_xor,
        root,
        &CreateGCAux::new().function(GX::XOR).foreground(0x00FF_FFFF).subwindow_mode(SubwindowMode::INCLUDE_INFERIORS).line_width(1).line_style(LineStyle::ON_OFF_DASH).dashes(1),
    );
    let cursor = arrow_cursor(&x);
    let _ = x.conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().cursor(cursor));
    let km = x.keymap.borrow();
    let tab_keys = km.keycodes_for(0xFF09);
    let f4_keys = km.keycodes_for(0xFFC1);
    let esc_keys = km.keycodes_for(0xFF1B);
    let s_keys = km.keycodes_for(0x73);
    let space_keys = km.keycodes_for(0x20);
    let media_keys = media_keys(&km);
    drop(km);
    let mut wm = Wm {
        x,
        s,
        settings,
        clients: HashMap::new(),
        frames: HashMap::new(),
        stack: vec![],
        focused: None,
        history: vec![],
        drag: Drag::None,
        last_click: (Instant::now() - Duration::from_secs(5), 0, 0, 0),
        screen,
        monitors: vec![],
        check_win,
        gc_xor,
        cursor,
        tab_keys,
        f4_keys,
        esc_keys,
        s_keys,
        space_keys,
        media_keys,
        hidden_classes: vec![],
        snap_win: 0,
        desk: 0,
        ndesks: 1,
        digit_keys: vec![],
        arrow_keys: vec![],
    };
    wm.load_desk_keys();
    // Read the desktop that was showing before setup_ewmh resets it.
    wm.start_desktops();
    wm.setup_ewmh();
    wm.publish_desktops();
    wm.grab_keys();
    wm.update_monitors();
    let _ = wm.x.conn.randr_select_input(root, randr::NotifyMask::SCREEN_CHANGE);
    wm.manage_existing();
    wm.x.flush();
    wm.main_loop();
}

impl Wm {
    fn setup_ewmh(&mut self) {
        let a = *atoms(self);
        let root = self.x.root;
        let supported = [
            a._NET_SUPPORTED, a._NET_SUPPORTING_WM_CHECK, a._NET_CLIENT_LIST, a._NET_CLIENT_LIST_STACKING, a._NET_ACTIVE_WINDOW,
            a._NET_CLOSE_WINDOW, a._NET_WM_NAME, a._NET_WM_WINDOW_TYPE, a._NET_WM_WINDOW_TYPE_NORMAL, a._NET_WM_WINDOW_TYPE_DIALOG,
            a._NET_WM_WINDOW_TYPE_UTILITY, a._NET_WM_WINDOW_TYPE_DOCK, a._NET_WM_WINDOW_TYPE_DESKTOP, a._NET_WM_WINDOW_TYPE_SPLASH,
            a._NET_WM_WINDOW_TYPE_NOTIFICATION, a._NET_WM_STATE, a._NET_WM_STATE_FULLSCREEN, a._NET_WM_STATE_MAXIMIZED_VERT,
            a._NET_WM_STATE_MAXIMIZED_HORZ, a._NET_WM_STATE_HIDDEN, a._NET_WM_STATE_SHADED, a._NET_WM_STATE_MODAL, a._NET_WM_STATE_ABOVE, a._NET_WM_STATE_BELOW,
            a._NET_WM_STATE_FOCUSED, a._NET_WM_STRUT, a._NET_WM_STRUT_PARTIAL, a._NET_WORKAREA, a._NET_FRAME_EXTENTS, a._NET_WM_MOVERESIZE,
            a._NET_NUMBER_OF_DESKTOPS, a._NET_CURRENT_DESKTOP, a._NET_DESKTOP_NAMES, a._NET_WM_DESKTOP, a._NET_DESKTOP_GEOMETRY,
            a._NET_DESKTOP_VIEWPORT, a._NET_REQUEST_FRAME_EXTENTS, a._NET_WM_ALLOWED_ACTIONS,
        ];
        self.x.set_atoms(root, a._NET_SUPPORTED, &supported);
        let _ = self.x.conn.change_property32(PropMode::REPLACE, root, a._NET_SUPPORTING_WM_CHECK, AtomEnum::WINDOW, &[self.check_win]);
        let _ = self.x.conn.change_property32(PropMode::REPLACE, self.check_win, a._NET_SUPPORTING_WM_CHECK, AtomEnum::WINDOW, &[self.check_win]);
        self.x.set_string(self.check_win, a._NET_WM_NAME, "NeoOS 9");
        self.x.set_cardinals(root, a._NET_NUMBER_OF_DESKTOPS, &[1]);
        self.x.set_cardinals(root, a._NET_CURRENT_DESKTOP, &[0]);
        self.x.set_string(root, a._NET_DESKTOP_NAMES, "Desktop");
        self.x.set_cardinals(root, a._NET_DESKTOP_VIEWPORT, &[0, 0]);
        self.update_root_geometry();
        let _ = self.x.conn.change_property32(PropMode::REPLACE, root, a._NET_ACTIVE_WINDOW, AtomEnum::WINDOW, &[0]);
    }

    fn update_root_geometry(&mut self) {
        let a = atoms(self);
        let (w, h) = self.screen;
        self.x.set_cardinals(self.x.root, a._NET_DESKTOP_GEOMETRY, &[w as u32, h as u32]);
        let wa = self.workarea();
        self.x.set_cardinals(self.x.root, a._NET_WORKAREA, &[wa.x as u32, wa.y as u32, wa.w as u32, wa.h as u32]);
        // Each display's own work area, for GTK and Firefox (which place and
        // size windows by it).
        let per: Vec<u32> = self.monitors.iter().flat_map(|m| {
            let r = self.workarea_on(*m);
            [r.x as u32, r.y as u32, r.w as u32, r.h as u32]
        }).collect();
        for d in 0..self.ndesks.max(1) {
            if let Some(atom) = self.x.conn.intern_atom(false, format!("_GTK_WORKAREAS_D{d}").as_bytes()).ok().and_then(|c| c.reply().ok()).map(|r| r.atom) {
                self.x.set_cardinals(self.x.root, atom, &per);
            }
        }
    }

    fn update_monitors(&mut self) {
        // A display that was just plugged in starts with tearing allowed.
        if neoui::xdg::which("xrandr").is_some() {
            std::thread::spawn(crate::session::apply_tear_free);
        }
        self.monitors.clear();
        self.monitors = self.x.monitors();
        if self.monitors.is_empty() {
            self.monitors.push(Rect::new(0, 0, self.screen.0, self.screen.1));
        }
    }

    fn monitor_at(&self, x: i32, y: i32) -> Rect {
        self.monitors.iter().copied().find(|m| m.contains(x, y)).unwrap_or(self.monitors[0])
    }

    fn read_strut(&self, w: Window) -> [u32; 12] {
        let a = atoms(self);
        let p = self.x.get_prop_u32s(w, a._NET_WM_STRUT_PARTIAL, AtomEnum::CARDINAL);
        if p.len() >= 12 {
            let mut st = [0; 12];
            st.copy_from_slice(&p[..12]);
            return st;
        }
        let st = self.x.get_prop_u32s(w, a._NET_WM_STRUT, AtomEnum::CARDINAL);
        if st.len() < 4 {
            return [0; 12];
        }
        // A plain strut reserves the whole length of its edge.
        [st[0], st[1], st[2], st[3], 0, u32::MAX, 0, u32::MAX, 0, u32::MAX, 0, u32::MAX]
    }

    /// Display `m` minus the docks' struts that reach it (the menu bar sits
    /// on one display; the others keep their whole height).
    fn workarea_on(&self, m: Rect) -> Rect {
        let (sw, sh) = self.screen;
        let (mut x0, mut y0, mut x1, mut y1) = (m.x, m.y, m.right(), m.bottom());
        let over = |a: u32, b: u32, lo: i32, hi: i32| (a as i64) < hi as i64 && (b as i64) >= lo as i64;
        for c in self.clients.values() {
            let st = &c.strut;
            if st[0] > 0 && over(st[4], st[5], m.y, m.bottom()) && (st[0] as i32) > m.x {
                x0 = x0.max(st[0] as i32);
            }
            if st[1] > 0 && over(st[6], st[7], m.y, m.bottom()) && sw - (st[1] as i32) < m.right() {
                x1 = x1.min(sw - st[1] as i32);
            }
            if st[2] > 0 && over(st[8], st[9], m.x, m.right()) && (st[2] as i32) > m.y {
                y0 = y0.max(st[2] as i32);
            }
            if st[3] > 0 && over(st[10], st[11], m.x, m.right()) && sh - (st[3] as i32) < m.bottom() {
                y1 = y1.min(sh - st[3] as i32);
            }
        }
        if x1 - x0 < 100 || y1 - y0 < 100 {
            return m;
        }
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    /// The work area of the display holding (x, y).
    fn workarea_at(&self, x: i32, y: i32) -> Rect {
        self.workarea_on(self.monitor_at(x, y))
    }

    /// The screen minus docks' struts.
    fn workarea(&self) -> Rect {
        let (sw, sh) = self.screen;
        let (mut l, mut r, mut t, mut b) = (0u32, 0u32, 0u32, 0u32);
        for c in self.clients.values() {
            l = l.max(c.strut[0]);
            r = r.max(c.strut[1]);
            t = t.max(c.strut[2]);
            b = b.max(c.strut[3]);
        }
        Rect::new(l as i32, t as i32, sw - l as i32 - r as i32, sh - t as i32 - b as i32)
    }

    fn grab_keys(&mut self) {
        let root = self.x.root;
        let c = &self.x.conn;
        // Alt (Mod1) with and without CapsLock/NumLock.
        for extra in [0u16, 2, 0x10, 0x12] {
            for &k in &self.tab_keys {
                let _ = c.grab_key(true, root, ModMask::from(8u16 | extra), k, GrabMode::ASYNC, GrabMode::ASYNC);
                let _ = c.grab_key(true, root, ModMask::from(9u16 | extra), k, GrabMode::ASYNC, GrabMode::ASYNC);
            }
            for &k in &self.f4_keys {
                let _ = c.grab_key(true, root, ModMask::from(8u16 | extra), k, GrabMode::ASYNC, GrabMode::ASYNC);
            }
            for &k in &self.esc_keys {
                // Ctrl+Alt+Escape: force quit the frontmost application.
                let _ = c.grab_key(true, root, ModMask::from(12u16 | extra), k, GrabMode::ASYNC, GrabMode::ASYNC);
            }
            for &(k, _) in &self.media_keys {
                // With or without Shift/Ctrl/Alt too.
                for m in [0u16, 1, 4, 8] {
                    let _ = c.grab_key(true, root, ModMask::from(m | extra), k, GrabMode::ASYNC, GrabMode::ASYNC);
                }
            }
            for &k in &self.s_keys {
                // Super+Shift+S: take a screenshot.
                let _ = c.grab_key(true, root, ModMask::from(0x41u16 | extra), k, GrabMode::ASYNC, GrabMode::ASYNC);
            }
            for &k in &self.space_keys {
                // Super+Space: Quick Find.
                let _ = c.grab_key(true, root, ModMask::from(0x40u16 | extra), k, GrabMode::ASYNC, GrabMode::ASYNC);
            }
            if self.ndesks > 1 {
                // Super+1–9 (with Shift: move the window there),
                // Super+Ctrl+Left/Right.
                for &(k, _) in &self.digit_keys {
                    for m in [0x40u16, 0x41] {
                        let _ = c.grab_key(true, root, ModMask::from(m | extra), k, GrabMode::ASYNC, GrabMode::ASYNC);
                    }
                }
                for &(k, _) in &self.arrow_keys {
                    for m in [0x44u16, 0x45] {
                        let _ = c.grab_key(true, root, ModMask::from(m | extra), k, GrabMode::ASYNC, GrabMode::ASYNC);
                    }
                }
            }
        }
    }

    fn load_desk_keys(&mut self) {
        let km = self.x.keymap.borrow();
        let mut d = vec![];
        for n in 1..=9u32 {
            for k in km.keycodes_for(0x30 + n) {
                d.push((k, n - 1));
            }
        }
        let mut a = vec![];
        for (sym, dir) in [(0xFF51u32, -1), (0xFF53, 1)] {
            for k in km.keycodes_for(sym) {
                a.push((k, dir));
            }
        }
        drop(km);
        self.digit_keys = d;
        self.arrow_keys = a;
    }

    // ---- virtual desktops ----------------------------------------------------------

    /// How many desktops the settings ask for (1: switched off).
    fn wanted_desks(&self) -> u32 {
        if self.settings.bool_or("virtual-desktops", false) {
            self.settings.str_or("desktop-count", "4").parse::<u32>().unwrap_or(4).clamp(2, 9)
        } else {
            1
        }
    }

    /// At start (or a restart): carry on with the desktop that was showing.
    fn start_desktops(&mut self) {
        self.ndesks = self.wanted_desks();
        let a = atoms(self).clone_atoms();
        if self.ndesks > 1 {
            let cur = self.x.get_prop_u32s(self.x.root, a._NET_CURRENT_DESKTOP, AtomEnum::CARDINAL).first().copied().unwrap_or(0);
            self.desk = cur.min(self.ndesks - 1);
        }
    }

    fn publish_desktops(&self) {
        let a = atoms(self);
        let root = self.x.root;
        self.x.set_cardinals(root, a._NET_NUMBER_OF_DESKTOPS, &[self.ndesks]);
        self.x.set_cardinals(root, a._NET_CURRENT_DESKTOP, &[self.desk]);
        let names: Vec<String> = (1..=self.ndesks).map(|n| if self.ndesks == 1 { "Desktop".to_string() } else { format!("Desktop {n}") }).collect();
        let _ = self.x.conn.change_property8(PropMode::REPLACE, root, a._NET_DESKTOP_NAMES, a.UTF8_STRING, (names.join("\0") + "\0").as_bytes());
    }

    /// The settings changed: more or fewer desktops (or none).
    fn apply_desktop_setting(&mut self) {
        let n = self.wanted_desks();
        if n == self.ndesks {
            return;
        }
        if self.desk >= n {
            self.switch_desktop(n - 1);
        }
        self.ndesks = n;
        // Windows on desktops that went away come to the last one.
        let lost: Vec<Window> = self.clients.values().filter(|c| c.desk != STICKY && c.desk >= n).map(|c| c.win).collect();
        for w in lost {
            self.move_to_desktop(w, n - 1);
        }
        self.publish_desktops();
        let _ = self.x.conn.ungrab_key(Grab::ANY, self.x.root, ModMask::ANY);
        self.grab_keys();
    }

    /// Show or hide a window for the desktop showing now.
    fn sync_desk(&mut self, w: Window) {
        let cur = self.desk;
        let Some(c) = self.clients.get_mut(&w) else { return };
        let away = c.desk != STICKY && c.desk != cur && matches!(c.ty, Ty::Normal | Ty::Dialog | Ty::Utility);
        if away == c.desk_hidden {
            return;
        }
        c.desk_hidden = away;
        if c.hidden || c.minimized {
            return;
        }
        if away {
            if c.frame != 0 {
                let _ = self.x.conn.unmap_window(c.frame);
            } else {
                c.ignore_unmaps += 1;
                let _ = self.x.conn.unmap_window(w);
            }
        } else if c.frame != 0 {
            let _ = self.x.conn.map_window(c.frame);
        } else {
            let _ = self.x.conn.map_window(w);
        }
    }

    fn switch_desktop(&mut self, n: u32) {
        if n >= self.ndesks || n == self.desk {
            return;
        }
        self.desk = n;
        let wins: Vec<Window> = self.clients.keys().copied().collect();
        for w in wins {
            self.sync_desk(w);
        }
        self.x.set_cardinals(self.x.root, atoms(self).clone_atoms()._NET_CURRENT_DESKTOP, &[n]);
        // Focus what was last used there.
        let lost = self.focused.and_then(|f| self.clients.get(&f)).map(|c| c.desk_hidden || c.ty == Ty::Desktop).unwrap_or(true);
        if lost {
            self.focused = None;
            self.focus_fallback(None, None);
        }
        self.x.flush();
    }

    fn move_to_desktop(&mut self, w: Window, n: u32) {
        if n >= self.ndesks && n != STICKY {
            return;
        }
        let Some(c) = self.clients.get(&w) else { return };
        if !matches!(c.ty, Ty::Normal | Ty::Dialog | Ty::Utility) {
            return;
        }
        // Its dialogs and palettes go with it.
        let mut wins = vec![w];
        wins.extend(self.clients.values().filter(|c| c.transient_for == Some(w)).map(|c| c.win));
        let a = atoms(self).clone_atoms();
        for x in wins {
            if let Some(c) = self.clients.get_mut(&x) {
                c.desk = n;
            }
            self.x.set_cardinals(x, a._NET_WM_DESKTOP, &[n]);
            self.sync_desk(x);
        }
        if self.focused.and_then(|f| self.clients.get(&f)).map(|c| c.desk_hidden).unwrap_or(false) {
            self.focused = None;
            self.focus_fallback(None, None);
        }
        self.x.flush();
    }

    fn manage_existing(&mut self) {
        let Some(tree) = self.x.conn.query_tree(self.x.root).ok().and_then(|c| c.reply().ok()) else { return };
        for w in tree.children {
            if w == self.check_win {
                continue;
            }
            let Some(attr) = self.x.conn.get_window_attributes(w).ok().and_then(|c| c.reply().ok()) else { continue };
            if attr.override_redirect || attr.map_state != MapState::VIEWABLE {
                continue;
            }
            self.manage(w, true);
        }
        // The frames were drawn before the server had mapped them, and their
        // first Expose can be gone by the time the loop runs (after a restart
        // in place): draw them all again now that they're up.
        let _ = self.x.conn.sync();
        self.redraw_frames();
        // Right after a restart in place the server can still be settling
        // the old window manager's windows, and frames drawn now sometimes
        // don't stay drawn: draw them again a few times over the next moments.
        if !self.clients.is_empty() {
            std::thread::spawn(|| {
                let Ok(x) = neoui::X::connect() else { return };
                for ms in [250, 750, 2000] {
                    std::thread::sleep(Duration::from_millis(ms));
                    x.wm_request(x.root, x.atoms._NEOOS9_WM_CMD, [97, 0, 0, 0, 0]);
                    x.flush();
                }
            });
        }
    }

    fn redraw_frames(&mut self) {
        let wins: Vec<Window> = self.clients.keys().copied().collect();
        for w in wins {
            self.draw_frame(w);
        }
    }

    // ---- window properties ------------------------------------------------

    fn read_type(&self, w: Window) -> Ty {
        let a = atoms(self);
        let types = self.x.get_prop_u32s(w, a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM);
        for t in types {
            if t == a._NET_WM_WINDOW_TYPE_DESKTOP {
                return Ty::Desktop;
            }
            if t == a._NET_WM_WINDOW_TYPE_DOCK {
                return Ty::Dock;
            }
            if t == a._NET_WM_WINDOW_TYPE_DIALOG {
                return Ty::Dialog;
            }
            if t == a._NET_WM_WINDOW_TYPE_UTILITY || t == a._NET_WM_WINDOW_TYPE_TOOLBAR {
                return Ty::Utility;
            }
            if t == a._NET_WM_WINDOW_TYPE_SPLASH {
                return Ty::Splash;
            }
            if t == a._NET_WM_WINDOW_TYPE_NOTIFICATION || t == a._NET_WM_WINDOW_TYPE_TOOLTIP || t == a._NET_WM_WINDOW_TYPE_POPUP_MENU || t == a._NET_WM_WINDOW_TYPE_DROPDOWN_MENU || t == a._NET_WM_WINDOW_TYPE_COMBO || t == a._NET_WM_WINDOW_TYPE_DND || t == a._NET_WM_WINDOW_TYPE_MENU {
                return Ty::Notification;
            }
            if t == a._NET_WM_WINDOW_TYPE_NORMAL {
                return Ty::Normal;
            }
        }
        if self.x.get_window_prop(w, AtomEnum::WM_TRANSIENT_FOR.into()).is_some() {
            Ty::Dialog
        } else {
            Ty::Normal
        }
    }

    fn read_hints(&self, c: &mut Client) {
        let a = atoms(self);
        let w = c.win;
        // WM_NORMAL_HINTS.
        let h = self.x.get_prop_u32s(w, AtomEnum::WM_NORMAL_HINTS.into(), AtomEnum::WM_SIZE_HINTS);
        c.min = (1, 1);
        c.max = (i32::MAX, i32::MAX);
        if h.len() >= 9 {
            let flags = h[0];
            if flags & 0x10 != 0 {
                c.min = (h[5] as i32, h[6] as i32);
            } else if flags & 0x100 != 0 && h.len() >= 17 {
                c.min = (h[15] as i32, h[16] as i32);
            }
            if flags & 0x20 != 0 {
                c.max = ((h[7] as i32).max(1), (h[8] as i32).max(1));
            }
        }
        let fixed = c.max.0 <= c.min.0 && c.max.1 <= c.min.1 && c.max.0 != i32::MAX;
        // WM_PROTOCOLS.
        let protos = self.x.get_prop_u32s(w, a.WM_PROTOCOLS, AtomEnum::ATOM);
        c.delete_proto = protos.contains(&a.WM_DELETE_WINDOW);
        c.take_focus = protos.contains(&a.WM_TAKE_FOCUS);
        // WM_HINTS input.
        let wmh = self.x.get_prop_u32s(w, AtomEnum::WM_HINTS.into(), AtomEnum::WM_HINTS);
        c.input_hint = !(wmh.len() >= 2 && wmh[0] & 1 != 0 && wmh[1] == 0);
        // Motif decorations.
        let motif = self.x.get_prop_u32s(w, a._MOTIF_WM_HINTS, a._MOTIF_WM_HINTS);
        let motif_nodecor = motif.len() >= 3 && motif[0] & 2 != 0 && motif[2] == 0;
        // Our own frame style.
        let style = self.x.get_string(w, a._NEOOS9_FRAME_STYLE).unwrap_or_default();
        c.style = if style.starts_with("alert") {
            Style::Alert
        } else if style.starts_with("dialog") {
            Style::Dialog
        } else if style.starts_with("utility") || c.ty == Ty::Utility {
            Style::Utility
        } else if c.ty == Ty::Dialog && !style.starts_with("document") {
            Style::Dialog
        } else {
            Style::Document
        };
        // Foreign dialogs keep their close box (Mac movable modals had
        // none, but other programs expect one).
        if c.ty == Ty::Dialog && style.is_empty() {
            c.style = Style::Document;
        }
        c.decorated = matches!(c.ty, Ty::Normal | Ty::Dialog | Ty::Utility) && !motif_nodecor;
        c.has_close = !style.contains("noclose") && matches!(c.style, Style::Document | Style::Utility);
        c.has_zoom = !style.contains("nozoom") && !fixed && c.style == Style::Document && c.ty != Ty::Dialog;
        c.has_collapse = c.style == Style::Document;
        c.has_grow = !style.contains("nogrow") && !fixed && matches!(c.style, Style::Document | Style::Utility);
        c.transient_for = self.x.get_window_prop(w, AtomEnum::WM_TRANSIENT_FOR.into()).filter(|&t| t != self.x.root && t != w);
        let states = self.x.get_prop_u32s(w, a._NET_WM_STATE, AtomEnum::ATOM);
        c.modal = states.contains(&a._NET_WM_STATE_MODAL);
        c.above = states.contains(&a._NET_WM_STATE_ABOVE);
        c.below = states.contains(&a._NET_WM_STATE_BELOW);
        c.strut = self.read_strut(w);
    }

    fn read_title(&self, w: Window) -> String {
        let t = self.x.window_title(w);
        if !t.is_empty() {
            return t;
        }
        self.x.get_string(w, self.x.atoms._NEOOS9_APP_NAME).unwrap_or_default()
    }

    fn margins(&self, c: &Client) -> (i32, i32, i32, i32) {
        if !c.decorated || c.fullscreen {
            return (0, 0, 0, 0);
        }
        let m = frame::margins(c.style);
        let s = self.s;
        (m.left * s, m.right * s, m.top * s, m.bottom * s)
    }

    /// Outer frame size (without shadow), physical.
    fn frame_size(&self, c: &Client) -> (i32, i32) {
        let (l, r, t, b) = self.margins(c);
        let h = if c.collapsed && c.decorated {
            frame::frame_height(&FrameState { style: c.style, w: 0, h: 0, active: false, collapsed: true, has_close: false, has_zoom: false, has_collapse: false, has_grow: false, pressed: Part::None, title: "" }) * self.s
        } else {
            c.h + t + b
        };
        (c.w + l + r, h)
    }

    // ---- managing -----------------------------------------------------------

    fn manage(&mut self, w: Window, existing: bool) {
        if self.clients.contains_key(&w) || w == self.check_win {
            return;
        }
        let Some(geo) = self.x.conn.get_geometry(w).ok().and_then(|c| c.reply().ok()) else { return };
        let ty = self.read_type(w);
        let (_, class) = self.x.window_class(w);
        let mut c = Client {
            win: w,
            frame: 0,
            grow: 0,
            x: geo.x as i32,
            y: geo.y as i32,
            w: geo.width as i32,
            h: geo.height as i32,
            title: self.read_title(w),
            class,
            ty,
            style: Style::Document,
            decorated: false,
            has_close: true,
            has_zoom: true,
            has_collapse: true,
            has_grow: true,
            collapsed: false,
            minimized: false,
            desk: 0,
            desk_hidden: false,
            zoom_restore: None,
            fs_restore: None,
            fullscreen: false,
            hidden: false,
            above: false,
            below: false,
            transient_for: None,
            modal: false,
            delete_proto: false,
            take_focus: false,
            input_hint: true,
            min: (1, 1),
            max: (i32::MAX, i32::MAX),
            ignore_unmaps: 0,
            strut: [0; 12],
            hover_edges: 0,
            pressed: Part::None,
            canvas: Canvas::new(1, 1),
        };
        self.read_hints(&mut c);
        let a = atoms(self).clone_atoms();
        let s = self.s;
        let _ = self.x.conn.change_window_attributes(w, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY | EventMask::FOCUS_CHANGE));
        let _ = self.x.conn.change_save_set(SetMode::INSERT, w);

        // Placement.
        let (l, r, t, b) = self.margins(&c);
        let ptr = self.x.query_pointer();
        let mut wa = self.workarea_at(ptr.0, ptr.1);
        match c.ty {
            Ty::Desktop => {
                c.x = 0;
                c.y = 0;
                c.w = self.screen.0;
                c.h = self.screen.1;
            }
            Ty::Dock | Ty::Notification | Ty::Splash => {
                if c.ty == Ty::Splash {
                    let m = self.monitors[0];
                    c.x = m.x + (m.w - c.w) / 2;
                    c.y = m.y + (m.h - c.h) / 2;
                }
            }
            _ => {
                let hints = self.x.get_prop_u32s(w, AtomEnum::WM_NORMAL_HINTS.into(), AtomEnum::WM_SIZE_HINTS);
                let user_pos = hints.first().map(|f| f & 0x5 != 0).unwrap_or(false);
                let (fw, fh) = (c.w + l + r, c.h + t + b);
                if existing {
                    c.x -= l;
                    c.y -= t;
                } else if let Some(p) = c.transient_for.and_then(|p| self.clients.get(&p)) {
                    let (pw, ph) = self.frame_size(p);
                    c.x = p.x + (pw - fw) / 2;
                    c.y = p.y + ((ph - fh) / 3).max(t);
                } else if user_pos && (geo.x != 0 || geo.y != 0) {
                    c.x = geo.x as i32 - l;
                    c.y = geo.y as i32 - t;
                } else if c.ty == Ty::Dialog {
                    let m = self.monitor_at(ptr.0, ptr.1);
                    c.x = m.x + (m.w - fw) / 2;
                    c.y = m.y + ((m.h - fh) / 3).max(wa.y);
                } else {
                    // Cascade from the desktop's icon column.
                    let n = self.clients.values().filter(|o| o.ty == Ty::Normal && !o.hidden).count() as i32;
                    let step = 20 * s;
                    c.x = wa.x + 96 * s + (n % 8) * step;
                    c.y = wa.y + 32 * s + (n % 8) * step;
                }
                // Keep the title bar on its display and below the menu bar.
                wa = self.workarea_at(c.x + fw / 2, c.y + t.max(fh / 2).min(fh));
                let fw2 = fw.min(wa.w);
                if c.w + l + r > wa.w {
                    c.w = (wa.w - l - r).max(c.min.0.min(wa.w));
                }
                if c.h + t + b > wa.h {
                    c.h = (wa.h - t - b).max(1);
                }
                if c.x + fw2 > wa.right() {
                    c.x = wa.right() - fw2;
                }
                c.x = c.x.max(wa.x - fw2 + 60 * s).max(wa.x.min(c.x));
                if c.y < wa.y {
                    c.y = wa.y;
                }
                if c.y + t > wa.bottom() {
                    c.y = wa.bottom() - t;
                }
            }
        }

        let states = self.x.get_prop_u32s(w, a._NET_WM_STATE, AtomEnum::ATOM);
        if c.decorated {
            let (fw, fh) = self.frame_size(&c);
            let frame = self.x.conn.generate_id().unwrap();
            let _ = self.x.conn.create_window(
                self.x.depth,
                frame,
                self.x.root,
                c.x as i16,
                c.y as i16,
                (fw + 1 * s) as u16,
                (fh + 1 * s) as u16,
                0,
                WindowClass::INPUT_OUTPUT,
                self.x.visual,
                &CreateWindowAux::new()
                    .event_mask(EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY | EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::EXPOSURE | EventMask::POINTER_MOTION)
                    .background_pixel(0xCCCCCC)
                    .cursor(self.cursor),
            );
            c.frame = frame;
            self.frames.insert(frame, w);
            if c.has_grow && c.style == Style::Document && self.settings.grow_box() {
                let g = self.x.conn.generate_id().unwrap();
                let _ = self.x.conn.create_window(
                    self.x.depth,
                    g,
                    frame,
                    0,
                    0,
                    (15 * s) as u16,
                    (15 * s) as u16,
                    0,
                    WindowClass::INPUT_OUTPUT,
                    self.x.visual,
                    &CreateWindowAux::new().event_mask(EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::EXPOSURE).background_pixel(0xCCCCCC),
                );
                c.grow = g;
                self.frames.insert(g, w);
            }
            if !existing || true {
                c.ignore_unmaps += if existing { 1 } else { 0 };
            }
            let _ = self.x.conn.reparent_window(w, frame, l as i16, t as i16);
            let _ = self.x.conn.configure_window(w, &ConfigureWindowAux::new().border_width(0).width(c.w as u32).height(c.h as u32));
            self.shape_frame(&c);
            let _ = self.x.conn.map_window(w);
            if c.grow != 0 {
                self.place_grow(&c);
                let _ = self.x.conn.map_window(c.grow);
            }
            let _ = self.x.conn.map_window(frame);
            self.x.set_cardinals(w, a._NET_FRAME_EXTENTS, &[l as u32, r as u32, t as u32, b as u32]);
        } else {
            let _ = self.x.conn.configure_window(w, &ConfigureWindowAux::new().x(c.x).y(c.y).width(c.w as u32).height(c.h as u32).border_width(0));
            let _ = self.x.conn.map_window(w);
            self.x.set_cardinals(w, a._NET_FRAME_EXTENTS, &[0, 0, 0, 0]);
        }
        self.set_wm_state(w, 1);
        let fs = states.contains(&a._NET_WM_STATE_FULLSCREEN);
        let focusable = !matches!(c.ty, Ty::Dock | Ty::Notification | Ty::Splash);
        if focusable {
            self.grab_buttons(w, false);
        }
        self.x.set_atoms(w, a._NET_WM_ALLOWED_ACTIONS, &[a._NET_WM_ACTION_MOVE, a._NET_WM_ACTION_RESIZE, a._NET_WM_ACTION_CLOSE, a._NET_WM_ACTION_SHADE, a._NET_WM_ACTION_FULLSCREEN, a._NET_WM_ACTION_MAXIMIZE_HORZ, a._NET_WM_ACTION_MAXIMIZE_VERT]);
        let strut = c.strut[..4] != [0; 4];
        let ty = c.ty;
        // The desktop showing (a dialog: its window's; after a restart: the
        // one it was on).
        c.desk = if !matches!(c.ty, Ty::Normal | Ty::Dialog | Ty::Utility) {
            STICKY
        } else if let Some(p) = c.transient_for.and_then(|p| self.clients.get(&p)) {
            p.desk
        } else if existing {
            self.x.get_prop_u32s(w, a._NET_WM_DESKTOP, AtomEnum::CARDINAL).first().copied().filter(|&d| d < self.ndesks || d == STICKY).unwrap_or(self.desk)
        } else {
            self.desk
        };
        self.x.set_cardinals(w, a._NET_WM_DESKTOP, &[c.desk]);
        self.clients.insert(w, c);
        self.sync_desk(w);
        self.stack.push(w);
        if strut {
            self.update_root_geometry();
        }
        self.draw_frame(w);
        if fs {
            self.set_fullscreen(w, true);
        }
        self.restack();
        self.update_client_list();
        if focusable && ty != Ty::Desktop || (ty == Ty::Desktop && self.focused.is_none()) {
            self.focus(Some(w), true);
        }
    }

    fn unmanage(&mut self, w: Window, destroyed: bool) {
        let Some(c) = self.clients.remove(&w) else { return };
        if c.frame != 0 {
            if !destroyed {
                let (l, _, t, _) = self.margins(&c);
                let _ = self.x.conn.reparent_window(w, self.x.root, (c.x + l) as i16, (c.y + t) as i16);
                let _ = self.x.conn.change_save_set(SetMode::DELETE, w);
            }
            let _ = self.x.conn.destroy_window(c.frame);
            self.frames.remove(&c.frame);
            if c.grow != 0 {
                self.frames.remove(&c.grow);
            }
        }
        if !destroyed {
            self.set_wm_state(w, 0);
        }
        self.stack.retain(|&x| x != w);
        self.history.retain(|&x| x != w);
        if c.strut[..4] != [0; 4] {
            self.update_root_geometry();
        }
        self.update_client_list();
        if self.focused == Some(w) {
            self.focused = None;
            self.focus_fallback(Some(&c.class), c.transient_for);
        }
        self.publish_hidden();
        self.x.flush();
    }

    fn set_wm_state(&self, w: Window, state: u32) {
        let a = atoms(self).WM_STATE;
        let _ = self.x.conn.change_property32(PropMode::REPLACE, w, a, a, &[state, 0]);
    }

    fn update_client_list(&self) {
        let a = atoms(self);
        let mut order: Vec<Window> = self.clients.keys().copied().collect();
        order.sort();
        let _ = self.x.conn.change_property32(PropMode::REPLACE, self.x.root, a._NET_CLIENT_LIST, AtomEnum::WINDOW, &order);
        let _ = self.x.conn.change_property32(PropMode::REPLACE, self.x.root, a._NET_CLIENT_LIST_STACKING, AtomEnum::WINDOW, &self.stack);
    }

    fn shape_frame(&self, c: &Client) {
        if c.frame == 0 {
            return;
        }
        let s = self.s;
        let (fw, fh) = self.frame_size(c);
        let rects = if c.fullscreen {
            vec![Rectangle { x: 0, y: 0, width: fw as u16, height: fh as u16 }]
        } else {
            vec![
                Rectangle { x: 0, y: 0, width: fw as u16, height: fh as u16 },
                Rectangle { x: fw as i16, y: (2 * s) as i16, width: (1 * s) as u16, height: (fh - 1 * s) as u16 },
                Rectangle { x: (2 * s) as i16, y: fh as i16, width: (fw - 1 * s) as u16, height: (1 * s) as u16 },
            ]
        };
        let _ = self.x.conn.shape_rectangles(shape::SO::SET, shape::SK::BOUNDING, ClipOrdering::UNSORTED, c.frame, 0, 0, &rects);
    }

    fn place_grow(&self, c: &Client) {
        if c.grow == 0 {
            return;
        }
        let s = self.s;
        let (fw, fh) = self.frame_size(c);
        let show = !c.collapsed && !c.fullscreen && c.has_grow;
        if show {
            let _ = self.x.conn.configure_window(c.grow, &ConfigureWindowAux::new().x(fw - 21 * s).y(fh - 21 * s).stack_mode(StackMode::ABOVE));
            let _ = self.x.conn.map_window(c.grow);
        } else {
            let _ = self.x.conn.unmap_window(c.grow);
        }
    }

    /// Move/resize a client's frame and client to its stored geometry.
    fn apply_geometry(&mut self, w: Window) {
        let Some(c) = self.clients.get(&w) else { return };
        let (l, _, t, _) = self.margins(c);
        let s = self.s;
        if c.frame != 0 {
            let (fw, fh) = self.frame_size(c);
            let shadow = if c.fullscreen { 0 } else { 1 * s };
            let _ = self.x.conn.configure_window(c.frame, &ConfigureWindowAux::new().x(c.x).y(c.y).width((fw + shadow) as u32).height((fh + shadow) as u32));
            let _ = self.x.conn.configure_window(w, &ConfigureWindowAux::new().x(l).y(t).width(c.w.max(1) as u32).height(c.h.max(1) as u32));
            self.shape_frame(c);
            self.place_grow(c);
        } else {
            let _ = self.x.conn.configure_window(w, &ConfigureWindowAux::new().x(c.x).y(c.y).width(c.w.max(1) as u32).height(c.h.max(1) as u32));
        }
        self.send_configure(w);
        self.draw_frame(w);
    }

    /// Tell the client where it really is (ICCCM synthetic ConfigureNotify).
    fn send_configure(&self, w: Window) {
        let Some(c) = self.clients.get(&w) else { return };
        let (l, _, t, _) = self.margins(c);
        let ev = ConfigureNotifyEvent {
            response_type: CONFIGURE_NOTIFY_EVENT,
            sequence: 0,
            event: w,
            window: w,
            above_sibling: x11rb::NONE,
            x: (c.x + l) as i16,
            y: (c.y + t) as i16,
            width: c.w.max(1) as u16,
            height: c.h.max(1) as u16,
            border_width: 0,
            override_redirect: false,
        };
        let _ = self.x.conn.send_event(false, w, EventMask::STRUCTURE_NOTIFY, ev);
    }

    // ---- drawing --------------------------------------------------------------

    fn draw_frame(&mut self, w: Window) {
        let s = self.s;
        let focused = self.focused;
        let Some(c) = self.clients.get_mut(&w) else { return };
        if c.frame == 0 || c.fullscreen {
            return;
        }
        let m = frame::margins(c.style);
        let lw = s.div_up(c.w) + m.left + m.right;
        let lh = s.div_up(c.h) + m.top + m.bottom;
        let active = focused == Some(w) || c.transient_for.is_some() && false;
        let title = c.title.clone();
        let st = FrameState {
            style: c.style,
            w: lw,
            h: lh,
            active,
            collapsed: c.collapsed,
            has_close: c.has_close,
            has_zoom: c.has_zoom,
            has_collapse: c.has_collapse,
            has_grow: c.has_grow,
            pressed: c.pressed,
            title: &title,
        };
        let fh = frame::frame_height(&st);
        c.canvas.resize(lw + 1, fh + 1);
        frame::paint(&mut c.canvas, &st, platinum::gray(0xC));
        self.x.put_canvas(c.frame, &c.canvas, Rect::new(0, 0, lw + 1, fh + 1), s);
        if c.grow != 0 && !c.collapsed {
            let mut g = Canvas::new(16, 16);
            platinum::frame::paint_grow_box(&mut g, 0, 0, active);
            self.x.put_canvas(c.grow, &g, Rect::new(0, 0, 15, 15), s);
        }
    }

    // ---- stacking and focus ------------------------------------------------------

    fn layer(&self, c: &Client) -> i32 {
        // Dialogs and alerts never sit below the window they belong to
        // (an alert from a floating sticky note floats too).
        let own = self.own_layer(c);
        let mut parent = c.transient_for;
        let mut depth = 0;
        let mut l = own;
        while let Some(p) = parent.and_then(|p| self.clients.get(&p)) {
            l = l.max(self.own_layer(p));
            parent = p.transient_for;
            depth += 1;
            if depth > 8 {
                break;
            }
        }
        // A dialog of the frontmost application stays above its floating windows.
        if c.ty == Ty::Dialog && l < 3 {
            let front = self.focused.and_then(|f| self.clients.get(&f)).map(|f| f.class.as_str());
            if front == Some(c.class.as_str()) && self.clients.values().any(|o| o.ty == Ty::Utility && o.class == c.class) {
                l = 3;
            }
        }
        l
    }

    fn own_layer(&self, c: &Client) -> i32 {
        match c.ty {
            Ty::Desktop => 0,
            _ if c.below && !(c.fullscreen && self.focused == Some(c.win)) => 1,
            Ty::Dock => 4,
            Ty::Notification | Ty::Splash => 6,
            _ => {
                if c.fullscreen && self.focused == Some(c.win) {
                    5
                } else if c.above || (c.style == Style::Alert && c.transient_for.is_none()) {
                    // Alerts of no window (Restart, Shut Down…) float over
                    // every window, as system alerts did.
                    3
                } else if c.ty == Ty::Utility {
                    // Floating windows float only over their own application.
                    let front = self.focused.and_then(|f| self.clients.get(&f)).map(|f| f.class.as_str());
                    if front == Some(c.class.as_str()) {
                        3
                    } else {
                        2
                    }
                } else {
                    2
                }
            }
        }
    }

    fn restack(&mut self) {
        // Transients sit directly above their parents.
        let mut order: Vec<Window> = vec![];
        let base: Vec<Window> = self.stack.iter().copied().filter(|w| self.clients.get(w).map(|c| c.transient_for.map(|p| !self.clients.contains_key(&p)).unwrap_or(true)).unwrap_or(false)).collect();
        fn push_with_transients(wm: &Wm, w: Window, order: &mut Vec<Window>, depth: u32) {
            if order.contains(&w) || depth > 8 {
                return;
            }
            order.push(w);
            for &t in &wm.stack {
                if wm.clients.get(&t).and_then(|c| c.transient_for) == Some(w) {
                    push_with_transients(wm, t, order, depth + 1);
                }
            }
        }
        for w in base {
            push_with_transients(self, w, &mut order, 0);
        }
        for &w in &self.stack {
            if !order.contains(&w) {
                order.push(w);
            }
        }
        let mut keyed: Vec<(i32, usize, Window)> = order.iter().enumerate().map(|(i, &w)| (self.clients.get(&w).map(|c| self.layer(c)).unwrap_or(2), i, w)).collect();
        keyed.sort();
        self.stack = keyed.iter().map(|k| k.2).collect();
        let mut prev: Option<Window> = None;
        for &w in &self.stack {
            let Some(c) = self.clients.get(&w) else { continue };
            let top = if c.frame != 0 { c.frame } else { w };
            let aux = match prev {
                Some(p) => ConfigureWindowAux::new().sibling(p).stack_mode(StackMode::ABOVE),
                None => ConfigureWindowAux::new().stack_mode(StackMode::BELOW),
            };
            let _ = self.x.conn.configure_window(top, &aux);
            prev = Some(top);
        }
        self.update_client_list();
    }

    fn raise(&mut self, w: Window) {
        self.stack.retain(|&x| x != w);
        self.stack.push(w);
    }

    /// Bring every window of `class` forward (application layers), keeping
    /// their order, then `w` on top.
    fn raise_app(&mut self, w: Window) {
        let class = self.clients.get(&w).map(|c| c.class.clone()).unwrap_or_default();
        if self.settings.app_layers() && !class.is_empty() {
            let same: Vec<Window> = self.stack.iter().copied().filter(|x| *x != w && self.clients.get(x).map(|c| c.class == class && matches!(c.ty, Ty::Normal | Ty::Dialog | Ty::Utility)).unwrap_or(false)).collect();
            for s in same {
                self.raise(s);
            }
        }
        self.raise(w);
        self.restack();
    }

    fn grab_buttons(&self, w: Window, focused: bool) {
        let c = &self.x.conn;
        let _ = c.ungrab_button(ButtonIndex::ANY, w, ModMask::ANY);
        if !focused {
            let _ = c.grab_button(false, w, EventMask::BUTTON_PRESS, GrabMode::SYNC, GrabMode::ASYNC, x11rb::NONE, x11rb::NONE, ButtonIndex::ANY, ModMask::ANY);
        } else {
            for extra in [0u16, 2, 0x10, 0x12] {
                for b in [ButtonIndex::M1, ButtonIndex::M3] {
                    let _ = c.grab_button(false, w, EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION, GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, x11rb::NONE, b, ModMask::from(8u16 | extra));
                }
            }
        }
    }

    fn focus(&mut self, w: Option<Window>, raise: bool) {
        // A modal dialog keeps the focus from its parent.
        let mut w = w;
        if let Some(t) = w {
            if let Some(m) = self.stack.iter().rev().copied().find(|&m| self.clients.get(&m).map(|c| c.modal && c.transient_for == Some(t) && !c.hidden).unwrap_or(false)) {
                w = Some(m);
            }
        }
        let old = self.focused;
        let a = atoms(self).clone_atoms();
        if let Some(w) = w {
            let Some(c) = self.clients.get(&w) else { return };
            if matches!(c.ty, Ty::Dock | Ty::Notification | Ty::Splash) {
                return;
            }
            if c.desk_hidden {
                let d = c.desk;
                self.switch_desktop(d);
            }
            let c = &self.clients[&w];
            if c.hidden {
                let class = c.class.clone();
                self.show_class(&class);
            }
            if self.clients[&w].minimized {
                self.unminimize(w);
            }
            let c = &self.clients[&w];
            if c.input_hint || !c.take_focus {
                let _ = self.x.conn.set_input_focus(InputFocus::POINTER_ROOT, w, x11rb::CURRENT_TIME);
            }
            if c.take_focus {
                self.x.send_client_message(w, w, a.WM_PROTOCOLS, [a.WM_TAKE_FOCUS, x11rb::CURRENT_TIME, 0, 0, 0]);
                let ev = ClientMessageEvent::new(32, w, a.WM_PROTOCOLS, [a.WM_TAKE_FOCUS, x11rb::CURRENT_TIME, 0, 0, 0]);
                let _ = self.x.conn.send_event(false, w, EventMask::NO_EVENT, ev);
            }
            self.focused = Some(w);
            self.history.retain(|&x| x != w);
            self.history.push(w);
            let _ = self.x.conn.change_property32(PropMode::REPLACE, self.x.root, a._NET_ACTIVE_WINDOW, AtomEnum::WINDOW, &[w]);
            if old != Some(w) {
                self.grab_buttons(w, true);
            }
            if raise {
                self.raise_app(w);
            } else {
                // Floating windows follow their application's focus.
                self.restack();
            }
        } else {
            self.focused = None;
            let _ = self.x.conn.set_input_focus(InputFocus::POINTER_ROOT, self.x.root, x11rb::CURRENT_TIME);
            let _ = self.x.conn.change_property32(PropMode::REPLACE, self.x.root, a._NET_ACTIVE_WINDOW, AtomEnum::WINDOW, &[0]);
        }
        if let Some(o) = old {
            if Some(o) != self.focused && self.clients.contains_key(&o) {
                self.grab_buttons(o, false);
                self.draw_frame(o);
                self.update_net_state(o);
            }
        }
        if let Some(n) = self.focused {
            self.draw_frame(n);
            self.update_net_state(n);
            // A fullscreen window rises above the menu bar only while focused.
            if self.clients.get(&n).map(|c| c.fullscreen).unwrap_or(false) || old.and_then(|o| self.clients.get(&o)).map(|c| c.fullscreen).unwrap_or(false) {
                self.restack();
            }
        }
        self.x.flush();
    }

    /// Focus something sensible after the focused window went away.
    fn focus_fallback(&mut self, class: Option<&str>, parent: Option<Window>) {
        if let Some(p) = parent.filter(|p| self.clients.get(p).map(|c| !c.hidden).unwrap_or(false)) {
            self.focus(Some(p), false);
            return;
        }
        let candidates: Vec<Window> = self.stack.iter().rev().copied().filter(|w| self.clients.get(w).map(|c| matches!(c.ty, Ty::Normal | Ty::Dialog | Ty::Utility) && !c.hidden && !c.minimized && !c.desk_hidden).unwrap_or(false)).collect();
        let same = class.and_then(|cl| candidates.iter().copied().find(|w| self.clients[w].class == cl));
        let target = same.or_else(|| self.history.iter().rev().copied().find(|w| candidates.contains(w))).or_else(|| candidates.first().copied());
        let target = target.or_else(|| self.clients.values().find(|c| c.ty == Ty::Desktop).map(|c| c.win));
        self.focus(target, false);
    }

    fn update_net_state(&self, w: Window) {
        let Some(c) = self.clients.get(&w) else { return };
        let a = atoms(self);
        let mut v = vec![];
        if c.fullscreen {
            v.push(a._NET_WM_STATE_FULLSCREEN);
        }
        if c.zoom_restore.is_some() {
            v.push(a._NET_WM_STATE_MAXIMIZED_HORZ);
            v.push(a._NET_WM_STATE_MAXIMIZED_VERT);
        }
        if c.hidden || c.minimized {
            v.push(a._NET_WM_STATE_HIDDEN);
        }
        if c.collapsed {
            v.push(a._NET_WM_STATE_SHADED);
        }
        if c.modal {
            v.push(a._NET_WM_STATE_MODAL);
        }
        if c.above {
            v.push(a._NET_WM_STATE_ABOVE);
        }
        if c.below {
            v.push(a._NET_WM_STATE_BELOW);
        }
        if self.focused == Some(w) {
            v.push(a._NET_WM_STATE_FOCUSED);
        }
        self.x.set_atoms(w, a._NET_WM_STATE, &v);
    }

    // ---- window actions ------------------------------------------------------

    fn close(&mut self, w: Window) {
        let Some(c) = self.clients.get(&w) else { return };
        let a = atoms(self);
        if c.delete_proto {
            let ev = ClientMessageEvent::new(32, w, a.WM_PROTOCOLS, [a.WM_DELETE_WINDOW, x11rb::CURRENT_TIME, 0, 0, 0]);
            let _ = self.x.conn.send_event(false, w, EventMask::NO_EVENT, ev);
        } else {
            let _ = self.x.conn.kill_client(w);
        }
        self.x.flush();
    }

    fn toggle_collapse(&mut self, w: Window) {
        let Some(c) = self.clients.get_mut(&w) else { return };
        if !c.decorated || c.fullscreen {
            return;
        }
        c.collapsed = !c.collapsed;
        let collapsed = c.collapsed;
        sound::ui(if collapsed { sound::Ui::WindowCollapse } else { sound::Ui::WindowExpand });
        self.apply_geometry(w);
        self.update_net_state(w);
    }

    fn toggle_zoom(&mut self, w: Window) {
        let mon = match self.clients.get(&w) {
            Some(c) => self.monitor_at(c.x + c.w / 2, c.y + c.h / 2),
            None => return,
        };
        let wa = self.workarea_on(mon);
        let margins = self.clients.get(&w).map(|c| self.margins(c));
        let Some(c) = self.clients.get_mut(&w) else { return };
        let (l, r, t, b) = margins.unwrap();
        if c.zoom_restore.is_some() {
            sound::ui(sound::Ui::ZoomIn);
        } else {
            sound::ui(sound::Ui::ZoomOut);
        }
        if let Some((x, y, cw, ch)) = c.zoom_restore.take() {
            c.x = x;
            c.y = y;
            c.w = cw;
            c.h = ch;
        } else {
            c.zoom_restore = Some((c.x, c.y, c.w, c.h));
            // Fill the work area of the window's monitor.
            let area = mon.intersect(&wa);
            let area = if area.is_empty() { wa } else { area };
            c.x = area.x;
            c.y = area.y;
            c.w = (area.w - l - r).min(c.max.0).max(c.min.0);
            c.h = (area.h - t - b).min(c.max.1).max(c.min.1);
        }
        c.collapsed = false;
        self.apply_geometry(w);
        self.update_net_state(w);
    }

    fn set_fullscreen(&mut self, w: Window, on: bool) {
        let Some(c) = self.clients.get(&w) else { return };
        if c.fullscreen == on {
            return;
        }
        let m = self.monitor_at(c.x + c.w / 2, c.y + c.h / 2);
        let c = self.clients.get_mut(&w).unwrap();
        if on {
            c.fs_restore = Some((c.x, c.y, c.w, c.h));
            c.fullscreen = true;
            c.collapsed = false;
            c.x = m.x;
            c.y = m.y;
            c.w = m.w;
            c.h = m.h;
        } else {
            c.fullscreen = false;
            if let Some((x, y, cw, ch)) = c.fs_restore.take() {
                c.x = x;
                c.y = y;
                c.w = cw;
                c.h = ch;
            }
        }
        self.apply_geometry(w);
        self.update_net_state(w);
        self.restack();
    }

    /// Whether the collapse box minimises into the Control Strip (modern
    /// minimise): chosen in Appearance, and only with the strip showing its
    /// open windows.
    fn minimize_to_strip(&self) -> bool {
        let s = &self.settings;
        s.bool_or("minimize-to-strip", false) && s.bool_or("control-strip-apps", false) && s.bool_or("control-strip", true)
    }

    /// Minimise one window into the Control Strip.
    fn minimize(&mut self, w: Window) {
        let Some(c) = self.clients.get_mut(&w) else { return };
        if c.minimized || !matches!(c.ty, Ty::Normal | Ty::Dialog | Ty::Utility) || c.fullscreen {
            return;
        }
        c.minimized = true;
        if c.desk_hidden {
        } else if c.frame != 0 {
            let _ = self.x.conn.unmap_window(c.frame);
        } else {
            c.ignore_unmaps += 1;
            let _ = self.x.conn.unmap_window(w);
        }
        sound::ui(sound::Ui::WindowCollapse);
        self.set_wm_state(w, 3);
        self.update_net_state(w);
        if self.focused == Some(w) {
            self.focused = None;
            self.focus_fallback(None, None);
        }
        self.x.flush();
    }

    fn unminimize(&mut self, w: Window) {
        let Some(c) = self.clients.get_mut(&w) else { return };
        if !c.minimized {
            return;
        }
        c.minimized = false;
        if c.desk_hidden {
        } else if c.frame != 0 {
            let _ = self.x.conn.map_window(c.frame);
        } else {
            let _ = self.x.conn.map_window(w);
        }
        sound::ui(sound::Ui::WindowExpand);
        self.set_wm_state(w, 1);
        self.update_net_state(w);
        self.x.flush();
    }

    /// Where a window dragged to (rx, ry) snaps: the left or right half of
    /// the display at a side edge, all of it at the top edge.
    fn snap_target(&self, w: Window, rx: i32, ry: i32) -> Option<Rect> {
        if !self.settings.bool_or("window-snapping", true) {
            return None;
        }
        let c = self.clients.get(&w)?;
        if !c.decorated || c.fullscreen || !matches!(c.ty, Ty::Normal) || c.max.0 < 200 * self.s {
            return None;
        }
        let mon = self.monitor_at(rx, ry);
        let wa = self.workarea_on(mon);
        let area = mon.intersect(&wa);
        let area = if area.is_empty() { mon } else { area };
        let edge = 2 * self.s;
        if rx <= mon.x + edge - 1 {
            Some(Rect::new(area.x, area.y, area.w / 2, area.h))
        } else if rx >= mon.right() - edge {
            Some(Rect::new(area.x + area.w / 2, area.y, area.w - area.w / 2, area.h))
        } else if ry <= mon.y + edge - 1 {
            Some(area)
        } else {
            None
        }
    }

    /// Show (or hide, None) the snap outline: a gray band, in a window of its own above everything (so a
    /// live drag can move windows under it).
    fn show_snap(&mut self, r: Option<Rect>) {
        let Some(r) = r else {
            if self.snap_win != 0 {
                let _ = self.x.conn.unmap_window(self.snap_win);
            }
            return;
        };
        if self.snap_win == 0 {
            let Ok(id) = self.x.conn.generate_id() else { return };
            let aux = CreateWindowAux::new().override_redirect(1).background_pixel(0x0088_8888).border_pixel(0);
            if self.x.conn.create_window(x11rb::COPY_DEPTH_FROM_PARENT, id, self.x.root, 0, 0, 1, 1, 0, WindowClass::INPUT_OUTPUT, x11rb::COPY_FROM_PARENT, &aux).is_err() {
                return;
            }
            self.snap_win = id;
        }
        let id = self.snap_win;
        let t = 4 * self.s;
        let _ = self.x.conn.configure_window(id, &ConfigureWindowAux::new().x(r.x).y(r.y).width(r.w.max(1) as u32).height(r.h.max(1) as u32).stack_mode(StackMode::ABOVE));
        // Just the band: four sides, `t` thick.
        let (w, h) = (r.w as i16, r.h as i16);
        let band = |x: i16, y: i16, bw: i16, bh: i16| Rectangle { x, y, width: bw.max(0) as u16, height: bh.max(0) as u16 };
        let t16 = t as i16;
        let rects = [band(0, 0, w, t16), band(0, h - t16, w, t16), band(0, t16, t16, h - 2 * t16), band(w - t16, t16, t16, h - 2 * t16)];
        let _ = self.x.conn.shape_rectangles(shape::SO::SET, shape::SK::BOUNDING, ClipOrdering::UNSORTED, id, 0, 0, &rects);
        let _ = self.x.conn.shape_rectangles(shape::SO::SET, shape::SK::INPUT, ClipOrdering::UNSORTED, id, 0, 0, &[]);
        let _ = self.x.conn.map_window(id);
        self.x.flush();
    }

    /// Fill `r` (frame rectangle) with the window; the zoom box puts it back.
    fn snap_to(&mut self, w: Window, r: Rect) {
        let Some(c) = self.clients.get(&w) else { return };
        let (l, rr, t, b) = self.margins(c);
        let c = self.clients.get_mut(&w).unwrap();
        if c.zoom_restore.is_none() {
            c.zoom_restore = Some((c.x, c.y, c.w, c.h));
        }
        c.collapsed = false;
        c.x = r.x;
        c.y = r.y;
        c.w = (r.w - l - rr).min(c.max.0).max(c.min.0);
        c.h = (r.h - t - b).min(c.max.1).max(c.min.1);
        sound::ui(sound::Ui::ZoomOut);
        self.apply_geometry(w);
        self.update_net_state(w);
        self.send_configure(w);
    }

    fn hide_class(&mut self, class: &str) {
        let wins: Vec<Window> = self.clients.values().filter(|c| c.class == class && matches!(c.ty, Ty::Normal | Ty::Dialog | Ty::Utility)).map(|c| c.win).collect();
        for w in &wins {
            let c = self.clients.get_mut(w).unwrap();
            c.hidden = true;
            if c.desk_hidden || c.minimized {
            } else if c.frame != 0 {
                let _ = self.x.conn.unmap_window(c.frame);
            } else {
                c.ignore_unmaps += 1;
                let _ = self.x.conn.unmap_window(*w);
            }
            self.set_wm_state(*w, 3);
            self.update_net_state(*w);
        }
        if !self.hidden_classes.iter().any(|c| c == class) {
            self.hidden_classes.push(class.to_string());
        }
        self.publish_hidden();
        if self.focused.map(|f| wins.contains(&f)).unwrap_or(false) {
            self.focused = None;
            self.focus_fallback(None, None);
        }
    }

    fn show_class(&mut self, class: &str) {
        let wins: Vec<Window> = self.clients.values().filter(|c| c.class == class && c.hidden).map(|c| c.win).collect();
        for w in wins {
            let c = self.clients.get_mut(&w).unwrap();
            c.hidden = false;
            if c.desk_hidden || c.minimized {
            } else if c.frame != 0 {
                let _ = self.x.conn.map_window(c.frame);
            } else {
                let _ = self.x.conn.map_window(w);
            }
            self.set_wm_state(w, 1);
            self.update_net_state(w);
        }
        self.hidden_classes.retain(|c| c != class);
        self.publish_hidden();
    }

    fn publish_hidden(&self) {
        let s = self.hidden_classes.join("\n");
        self.x.set_string(self.x.root, self.x.atoms._NEOOS9_HIDDEN_APPS, &s);
    }

    fn collapse_all(&mut self, collapse: bool) {
        let wins: Vec<Window> = self.clients.values().filter(|c| c.decorated && c.has_collapse && !c.hidden && c.collapsed != collapse).map(|c| c.win).collect();
        for w in wins {
            if let Some(c) = self.clients.get_mut(&w) {
                c.collapsed = collapse;
            }
            self.apply_geometry(w);
        }
    }

    fn cycle_apps(&mut self, backwards: bool) {
        // Distinct applications in most-recently-used order.
        let mut classes: Vec<(String, Window)> = vec![];
        for &w in self.history.iter().rev() {
            if let Some(c) = self.clients.get(&w) {
                if matches!(c.ty, Ty::Normal | Ty::Desktop) && !classes.iter().any(|(cl, _)| *cl == c.class) {
                    classes.push((c.class.clone(), w));
                }
            }
        }
        for &w in self.stack.iter().rev() {
            if let Some(c) = self.clients.get(&w) {
                if matches!(c.ty, Ty::Normal) && !classes.iter().any(|(cl, _)| *cl == c.class) {
                    classes.push((c.class.clone(), w));
                }
            }
        }
        if classes.len() < 2 {
            return;
        }
        let target = if backwards { classes.last().unwrap().1 } else { classes[1].1 };
        self.focus(Some(target), true);
    }

    // ---- pointer -----------------------------------------------------------------

    fn frame_state<'a>(&self, c: &'a Client) -> FrameState<'a> {
        let s = self.s;
        let m = frame::margins(c.style);
        FrameState {
            style: c.style,
            w: s.div_up(c.w) + m.left + m.right,
            h: s.div_up(c.h) + m.top + m.bottom,
            active: self.focused == Some(c.win),
            collapsed: c.collapsed,
            has_close: c.has_close,
            has_zoom: c.has_zoom,
            has_collapse: c.has_collapse,
            has_grow: c.has_grow,
            pressed: Part::None,
            title: &c.title,
        }
    }

    fn grab_pointer(&self) {
        self.grab_pointer_with(self.cursor);
    }

    fn grab_pointer_with(&self, cursor: Cursor) {
        let mask = EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION | EventMask::BUTTON_PRESS;
        let _ = self.x.conn.grab_pointer(false, self.x.root, mask, GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, cursor, x11rb::CURRENT_TIME);
    }

    fn resizable(c: &Client) -> bool {
        !c.fullscreen && !c.collapsed && matches!(c.ty, Ty::Normal | Ty::Dialog | Ty::Utility) && (c.max.0 > c.min.0 || c.max.1 > c.min.1)
    }

    /// The frame edges at frame point (lx, ly) (unscaled), for resizing by
    /// any side or corner.
    fn frame_edges(&self, c: &Client, lx: i32, ly: i32) -> u8 {
        if !c.decorated || !Self::resizable(c) || c.style == Style::Alert {
            return 0;
        }
        let st = self.frame_state(c);
        let (w, h) = (st.w, frame::frame_height(&st));
        let m = frame::margins(c.style);
        let corner = 16;
        let mut e = 0;
        if ly >= m.top || ly >= h - corner {
            if lx < m.left {
                e |= EDGE_L;
            }
            if lx >= w - m.right {
                e |= EDGE_R;
            }
        }
        if ly >= h - m.bottom {
            e |= EDGE_B;
        }
        if ly < 3 {
            e |= EDGE_T;
        }
        if e & (EDGE_B | EDGE_T) != 0 && e & (EDGE_L | EDGE_R) == 0 {
            if lx < corner {
                e |= EDGE_L;
            } else if lx >= w - corner {
                e |= EDGE_R;
            }
        }
        if e & (EDGE_L | EDGE_R) != 0 && e & (EDGE_B | EDGE_T) == 0 {
            if ly >= h - corner {
                e |= EDGE_B;
            } else if ly < corner.min(m.top) {
                e |= EDGE_T;
            }
        }
        e
    }

    /// The pointer moved over a frame: show a resize cursor on its edges.
    fn hover_frame(&mut self, frame: Window, ex: i32, ey: i32) {
        let Some(&w) = self.frames.get(&frame) else { return };
        let Some(c) = self.clients.get(&w) else { return };
        if c.frame != frame {
            return;
        }
        let e = self.frame_edges(c, ex / self.s, ey / self.s);
        if e != c.hover_edges {
            let cur = if e == 0 { self.cursor } else { self.x.cursor(edge_cursor(e), self.settings.scale()) };
            let _ = self.x.conn.change_window_attributes(frame, &ChangeWindowAttributesAux::new().cursor(cur));
            self.clients.get_mut(&w).unwrap().hover_edges = e;
            self.x.flush();
        }
    }

    fn xor_outline(&self, r: Rect) {
        let rr = Rectangle { x: r.x as i16, y: r.y as i16, width: r.w.max(1) as u16, height: r.h.max(1) as u16 };
        let _ = self.x.conn.poly_rectangle(self.x.root, self.gc_xor, &[rr]);
    }

    fn start_move(&mut self, w: Window, rx: i32, ry: i32) {
        let Some(c) = self.clients.get(&w) else { return };
        self.drag = Drag::Move { win: w, dx: rx - c.x, dy: ry - c.y, start: (rx, ry), moved: false, outline: None, snap: None };
        self.grab_pointer();
    }

    fn start_resize(&mut self, w: Window, rx: i32, ry: i32, edges: u8) {
        let Some(c) = self.clients.get(&w) else { return };
        if c.fullscreen || edges == 0 {
            return;
        }
        self.drag = Drag::Resize { win: w, ox: rx, oy: ry, g0: (c.x, c.y, c.w, c.h), edges, outline: None };
        self.grab_pointer_with(self.x.cursor(edge_cursor(edges), self.settings.scale()));
    }

    /// Alt-right-drag: resize from the corner (or side) nearest the pointer.
    fn nearest_edges(&self, w: Window, rx: i32, ry: i32) -> u8 {
        let Some(c) = self.clients.get(&w) else { return 0 };
        let (fw, fh) = self.frame_size(c);
        let (px, py) = (rx - c.x, ry - c.y);
        let mut e = 0;
        if px < fw / 3 {
            e |= EDGE_L;
        } else if px >= fw * 2 / 3 {
            e |= EDGE_R;
        }
        if py < fh / 3 {
            e |= EDGE_T;
        } else if py >= fh * 2 / 3 {
            e |= EDGE_B;
        }
        if e == 0 {
            EDGE_B | EDGE_R
        } else {
            e
        }
    }

    fn button_press(&mut self, e: ButtonPressEvent) {
        let s = self.s;
        // Presses on a client window arrive through our passive grab.
        if let Some(c) = self.clients.get(&e.event) {
            let w = c.win;
            let alt = u16::from(e.state) & 8 != 0;
            if alt && (e.detail == 1 || e.detail == 3) && c.ty != Ty::Desktop && !c.fullscreen {
                // Alt-drag moves, Alt-right-drag resizes, focused or not.
                if self.focused != Some(w) {
                    let _ = self.x.conn.allow_events(Allow::ASYNC_POINTER, x11rb::CURRENT_TIME);
                    self.focus(Some(w), true);
                }
                let (rx, ry) = (e.root_x as i32, e.root_y as i32);
                if e.detail == 1 {
                    self.start_move(w, rx, ry);
                } else {
                    let edges = self.nearest_edges(w, rx, ry);
                    self.start_resize(w, rx, ry, edges);
                }
                return;
            }
            let _ = self.x.conn.allow_events(Allow::REPLAY_POINTER, x11rb::CURRENT_TIME);
            if self.focused != Some(w) {
                self.focus(Some(w), true);
            } else {
                self.raise_app(w);
            }
            return;
        }
        let Some(&w) = self.frames.get(&e.event) else {
            let _ = self.x.conn.allow_events(Allow::REPLAY_POINTER, x11rb::CURRENT_TIME);
            return;
        };
        let is_grow = self.clients.get(&w).map(|c| c.grow == e.event).unwrap_or(false);
        let (lx, ly) = (e.event_x as i32 / s, e.event_y as i32 / s);
        let part = if is_grow {
            Part::Grow
        } else {
            let c = &self.clients[&w];
            let st = self.frame_state(c);
            frame::hit(&st, lx, ly)
        };
        let edges = if is_grow { 0 } else { self.frame_edges(&self.clients[&w], lx, ly) };
        if e.detail != 1 {
            if e.detail == 3 && part == Part::Drag {
                // Right-click the title bar: send it behind (Mac: ⌘-drag).
                self.stack.retain(|&x| x != w);
                let pos = self.stack.iter().position(|x| self.clients.get(x).map(|c| c.ty != Ty::Desktop).unwrap_or(false)).unwrap_or(0);
                self.stack.insert(pos, w);
                self.restack();
            }
            return;
        }
        // Clicking the frame brings the window (and its application) forward.
        if self.focused != Some(w) {
            self.focus(Some(w), true);
        } else if part != Part::Drag || u16::from(e.state) & 4 == 0 {
            self.raise_app(w);
        }
        let now = Instant::now();
        let double = self.last_click.1 == w && now - self.last_click.0 < Duration::from_millis(self.settings.double_click_ms() as u64) && (self.last_click.2 - e.root_x as i32).abs() < 4 && (self.last_click.3 - e.root_y as i32).abs() < 4;
        self.last_click = (now, w, e.root_x as i32, e.root_y as i32);
        match part {
            Part::Drag | Part::Corner if edges != 0 => self.start_resize(w, e.root_x as i32, e.root_y as i32, edges),
            Part::Drag => {
                let title_bar = ly < frame::margins(self.clients[&w].style).top;
                if double && title_bar && self.settings.collapse_on_double_click() && self.clients[&w].has_collapse {
                    self.last_click.1 = 0;
                    self.toggle_collapse(w);
                    return;
                }
                self.start_move(w, e.root_x as i32, e.root_y as i32);
            }
            Part::Close | Part::Zoom | Part::Collapse => {
                if part == Part::Collapse && u16::from(e.state) & 8 != 0 {
                    let collapse = !self.clients[&w].collapsed;
                    self.collapse_all(collapse);
                    return;
                }
                self.clients.get_mut(&w).unwrap().pressed = part;
                if part == Part::Close {
                    sound::ui(sound::Ui::ClosePress);
                }
                self.draw_frame(w);
                self.drag = Drag::Box { win: w, part };
                self.grab_pointer();
            }
            Part::Grow | Part::Corner => self.start_resize(w, e.root_x as i32, e.root_y as i32, EDGE_B | EDGE_R),
            _ => {}
        }
        self.x.flush();
    }

    fn motion(&mut self, e: MotionNotifyEvent) {
        let (rx, ry) = (e.root_x as i32, e.root_y as i32);
        let s = self.s;
        let live = self.settings.live_drag();
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Move { win, dx, dy, start, mut moved, mut outline, mut snap } => {
                if !moved && (rx - start.0).abs() < 3 && (ry - start.1).abs() < 3 {
                    self.drag = Drag::Move { win, dx, dy, start, moved, outline, snap };
                    return;
                }
                moved = true;
                let (fw, fh) = match self.clients.get(&win) {
                    Some(c) => self.frame_size(c),
                    None => return,
                };
                let nx = rx - dx;
                // Keep the title bar reachable below the menu bar.
                let ny = (ry - dy).max(self.workarea_at(rx, ry).y).min(self.screen.1 - 10 * s);
                if live {
                    if let Some(c) = self.clients.get_mut(&win) {
                        c.x = nx;
                        c.y = ny;
                        let target = if c.frame != 0 { c.frame } else { win };
                        let _ = self.x.conn.configure_window(target, &ConfigureWindowAux::new().x(nx).y(ny));
                    }
                } else {
                    if let Some(o) = outline {
                        self.xor_outline(o);
                    }
                    let r = Rect::new(nx, ny, fw, fh);
                    self.xor_outline(r);
                    outline = Some(r);
                }
                // Snapping: an outline of the half the window will fill.
                let want = self.snap_target(win, rx, ry);
                if want != snap {
                    self.show_snap(want);
                    snap = want;
                }
                self.drag = Drag::Move { win, dx, dy, start, moved, outline, snap };
            }
            Drag::Resize { win, ox, oy, g0, edges, mut outline } => {
                let Some(c) = self.clients.get(&win) else { return };
                let (x0, y0, w0, h0) = g0;
                let (minw, minh) = (c.min.0.max(80 * s), c.min.1.max(40 * s));
                let (dx, dy) = (rx - ox, ry - oy);
                let mut nw = w0;
                if edges & EDGE_R != 0 {
                    nw = w0 + dx;
                } else if edges & EDGE_L != 0 {
                    nw = w0 - dx;
                }
                let mut nh = h0;
                if edges & EDGE_B != 0 {
                    nh = h0 + dy;
                } else if edges & EDGE_T != 0 {
                    // Not above the work area's top (the menu bar).
                    let top = self.workarea_at(rx, ry).y;
                    nh = h0 - dy.max(top - y0);
                }
                let nw = nw.clamp(minw.min(c.max.0), c.max.0);
                let nh = nh.clamp(minh.min(c.max.1), c.max.1);
                // The left and top edges move the window; the others stay put.
                let nx = if edges & EDGE_L != 0 { x0 + w0 - nw } else { x0 };
                let ny = if edges & EDGE_T != 0 { y0 + h0 - nh } else { y0 };
                if live {
                    let c = self.clients.get_mut(&win).unwrap();
                    if c.w != nw || c.h != nh || c.x != nx || c.y != ny {
                        c.x = nx;
                        c.y = ny;
                        c.w = nw;
                        c.h = nh;
                        c.zoom_restore = None;
                        self.apply_geometry(win);
                        self.update_net_state(win);
                    }
                } else {
                    if let Some(o) = outline {
                        self.xor_outline(o);
                    }
                    let (l, r, t, b) = self.margins(c);
                    let o = Rect::new(nx, ny, nw + l + r, nh + t + b);
                    self.xor_outline(o);
                    outline = Some(o);
                }
                self.drag = Drag::Resize { win, ox, oy, g0, edges, outline };
            }
            Drag::Box { win, part } => {
                // Show the box pressed only while the pointer is over it.
                if let Some(c) = self.clients.get(&win) {
                    let st = self.frame_state(c);
                    let (lx, ly) = ((rx - c.x) / s, (ry - c.y) / s);
                    let over = frame::hit(&st, lx, ly) == part;
                    let want = if over { part } else { Part::None };
                    if c.pressed != want {
                        self.clients.get_mut(&win).unwrap().pressed = want;
                        self.draw_frame(win);
                    }
                }
                self.drag = Drag::Box { win, part };
            }
            Drag::None => self.hover_frame(e.event, e.event_x as i32, e.event_y as i32),
        }
        self.x.flush();
    }

    fn button_release(&mut self, e: ButtonReleaseEvent) {
        let (rx, ry) = (e.root_x as i32, e.root_y as i32);
        let s = self.s;
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Move { win, dx, dy, outline, moved, snap, .. } => {
                if let Some(o) = outline {
                    self.xor_outline(o);
                }
                if let Some(o) = snap {
                    self.show_snap(None);
                    self.snap_to(win, o);
                    let _ = self.x.conn.ungrab_pointer(x11rb::CURRENT_TIME);
                    self.x.flush();
                    return;
                }
                if moved && !self.settings.live_drag() {
                    let wa = self.workarea_at(rx, ry);
                    if let Some(c) = self.clients.get_mut(&win) {
                        c.x = rx - dx;
                        c.y = (ry - dy).max(wa.y);
                    }
                    self.apply_geometry(win);
                }
                if moved {
                    if let Some(c) = self.clients.get_mut(&win) {
                        c.zoom_restore = None;
                    }
                    self.send_configure(win);
                }
            }
            Drag::Resize { win, outline, .. } => {
                if let Some(o) = outline {
                    self.xor_outline(o);
                    if let Some(c) = self.clients.get(&win) {
                        let (l, r, t, b) = self.margins(c);
                        let (nw, nh) = (o.w - l - r, o.h - t - b);
                        let c = self.clients.get_mut(&win).unwrap();
                        c.x = o.x;
                        c.y = o.y;
                        c.w = nw;
                        c.h = nh;
                        c.zoom_restore = None;
                    }
                }
                self.apply_geometry(win);
            }
            Drag::Box { win, part } => {
                let over = self.clients.get(&win).map(|c| {
                    let st = self.frame_state(c);
                    frame::hit(&st, (rx - c.x) / s, (ry - c.y) / s) == part
                });
                if let Some(c) = self.clients.get_mut(&win) {
                    c.pressed = Part::None;
                }
                self.draw_frame(win);
                if over == Some(true) {
                    match part {
                        Part::Close => {
                            sound::ui(sound::Ui::CloseRelease);
                            self.close(win)
                        }
                        Part::Zoom => self.toggle_zoom(win),
                        Part::Collapse if self.minimize_to_strip() => self.minimize(win),
                        Part::Collapse => self.toggle_collapse(win),
                        _ => {}
                    }
                }
            }
            Drag::None => return,
        }
        let _ = self.x.conn.ungrab_pointer(x11rb::CURRENT_TIME);
        self.x.flush();
    }

    // ---- requests ------------------------------------------------------------------

    fn configure_request(&mut self, e: ConfigureRequestEvent) {
        let m = u16::from(e.value_mask);
        if let Some(c) = self.clients.get(&e.window) {
            if c.fullscreen || c.ty == Ty::Desktop {
                self.send_configure(e.window);
                return;
            }
            let (l, _, t, _) = self.margins(c);
            let c = self.clients.get_mut(&e.window).unwrap();
            if m & u16::from(ConfigWindow::WIDTH) != 0 {
                c.w = e.width as i32;
            }
            if m & u16::from(ConfigWindow::HEIGHT) != 0 {
                c.h = e.height as i32;
            }
            if m & u16::from(ConfigWindow::X) != 0 {
                c.x = e.x as i32 - l;
            }
            if m & u16::from(ConfigWindow::Y) != 0 {
                c.y = e.y as i32 - t;
            }
            let restack = m & u16::from(ConfigWindow::STACK_MODE) != 0;
            let w = e.window;
            if c.ty != Ty::Dock && c.ty != Ty::Notification {
                let wa = match self.clients.get(&w) {
                    Some(c) => self.workarea_at(c.x + c.w / 2, c.y.max(0) + 1),
                    None => self.workarea(),
                };
                let c = self.clients.get_mut(&w).unwrap();
                if c.y < wa.y && c.decorated {
                    c.y = wa.y;
                }
            }
            self.apply_geometry(w);
            if restack && e.stack_mode == StackMode::ABOVE {
                self.raise(w);
                self.restack();
            }
        } else {
            let mut aux = ConfigureWindowAux::from_configure_request(&e);
            aux.sibling = None;
            if m & u16::from(ConfigWindow::SIBLING) == 0 {
                aux.stack_mode = aux.stack_mode.filter(|_| true);
            }
            let _ = self.x.conn.configure_window(e.window, &aux);
        }
        self.x.flush();
    }

    fn client_message(&mut self, e: ClientMessageEvent) {
        let a = atoms(self).clone_atoms();
        let d = e.data.as_data32();
        let w = e.window;
        if e.type_ == a._NET_ACTIVE_WINDOW {
            if let Some(c) = self.clients.get(&w) {
                if c.hidden {
                    let class = c.class.clone();
                    self.show_class(&class);
                }
                if self.clients[&w].collapsed && d[0] == 2 {
                    // Activation from a pager opens a collapsed window.
                }
                self.focus(Some(w), true);
            }
        } else if e.type_ == a._NET_CLOSE_WINDOW {
            self.close(w);
        } else if e.type_ == a._NET_WM_STATE {
            let action = d[0];
            for prop in [d[1], d[2]] {
                if prop == 0 {
                    continue;
                }
                let Some(c) = self.clients.get(&w) else { return };
                let cur = if prop == a._NET_WM_STATE_FULLSCREEN {
                    c.fullscreen
                } else if prop == a._NET_WM_STATE_MAXIMIZED_HORZ || prop == a._NET_WM_STATE_MAXIMIZED_VERT {
                    c.zoom_restore.is_some()
                } else if prop == a._NET_WM_STATE_SHADED {
                    c.collapsed
                } else if prop == a._NET_WM_STATE_ABOVE {
                    c.above
                } else if prop == a._NET_WM_STATE_BELOW {
                    c.below
                } else if prop == a._NET_WM_STATE_HIDDEN {
                    c.hidden || c.minimized
                } else {
                    continue;
                };
                let want = match action {
                    0 => false,
                    1 => true,
                    _ => !cur,
                };
                if want == cur {
                    continue;
                }
                if prop == a._NET_WM_STATE_FULLSCREEN {
                    self.set_fullscreen(w, want);
                } else if prop == a._NET_WM_STATE_MAXIMIZED_HORZ || prop == a._NET_WM_STATE_MAXIMIZED_VERT {
                    self.toggle_zoom(w);
                    break;
                } else if prop == a._NET_WM_STATE_SHADED {
                    self.toggle_collapse(w);
                } else if prop == a._NET_WM_STATE_ABOVE {
                    let c = self.clients.get_mut(&w).unwrap();
                    c.above = want;
                    c.below &= !want;
                    self.restack();
                } else if prop == a._NET_WM_STATE_BELOW {
                    let c = self.clients.get_mut(&w).unwrap();
                    c.below = want;
                    c.above &= !want;
                    self.restack();
                } else if prop == a._NET_WM_STATE_HIDDEN && (self.clients[&w].minimized || (want && self.minimize_to_strip())) {
                    if want {
                        self.minimize(w);
                    } else {
                        self.unminimize(w);
                    }
                } else if prop == a._NET_WM_STATE_HIDDEN {
                    let class = self.clients[&w].class.clone();
                    if want {
                        self.hide_class(&class);
                    } else {
                        self.show_class(&class);
                    }
                }
            }
            self.update_net_state(w);
        } else if e.type_ == a.WM_CHANGE_STATE && d[0] == 3 {
            // Iconify: into the Control Strip when chosen; otherwise (Mac OS
            // had no minimise) collapse the window.
            if self.minimize_to_strip() {
                self.minimize(w);
            } else if self.clients.get(&w).map(|c| !c.collapsed && c.decorated).unwrap_or(false) {
                self.toggle_collapse(w);
            }
        } else if e.type_ == a._NET_WM_MOVERESIZE {
            let (rx, ry) = (d[0] as i32, d[1] as i32);
            match d[2] {
                8 => self.start_move(w, rx, ry),
                0..=7 => {
                    // The client grabbed the pointer for its own edge; let go.
                    let _ = self.x.conn.ungrab_pointer(x11rb::CURRENT_TIME);
                    self.start_resize(w, rx, ry, moveresize_edges(d[2]))
                }
                9 => {
                    let (rx, ry, _) = self.x.query_pointer();
                    self.start_resize(w, rx, ry, EDGE_B | EDGE_R)
                }
                11 => {
                    self.drag = Drag::None;
                    let _ = self.x.conn.ungrab_pointer(x11rb::CURRENT_TIME);
                }
                _ => {}
            }
        } else if e.type_ == a._NET_REQUEST_FRAME_EXTENTS {
            let (l, r, t, b) = (6 * self.s, 6 * self.s, 22 * self.s, 6 * self.s);
            self.x.set_cardinals(w, a._NET_FRAME_EXTENTS, &[l as u32, r as u32, t as u32, b as u32]);
        } else if e.type_ == a._NEOOS9_HIDE_APP {
            let target = if d[0] != 0 { d[0] } else { w };
            if let Some(c) = self.clients.get(&target) {
                let class = c.class.clone();
                if c.ty != Ty::Desktop {
                    self.hide_class(&class);
                }
            }
        } else if e.type_ == a._NEOOS9_HIDE_OTHERS {
            let keep = self.clients.get(&(if d[0] != 0 { d[0] } else { w })).map(|c| c.class.clone()).unwrap_or_default();
            let classes: Vec<String> = self.clients.values().filter(|c| c.class != keep && matches!(c.ty, Ty::Normal | Ty::Dialog | Ty::Utility)).map(|c| c.class.clone()).collect();
            for cl in classes {
                self.hide_class(&cl);
            }
        } else if e.type_ == a._NEOOS9_SHOW_ALL {
            let classes = self.hidden_classes.clone();
            for cl in classes {
                self.show_class(&cl);
            }
        } else if e.type_ == a._NET_CURRENT_DESKTOP {
            self.switch_desktop(d[0]);
        } else if e.type_ == a._NET_WM_DESKTOP {
            self.move_to_desktop(w, d[0]);
        } else if e.type_ == a._NEOOS9_WM_CMD {
            match d[0] {
                1 => self.reload_settings(),
                2 => self.collapse_all(true),
                3 => self.collapse_all(false),
                4 => {
                    // Close every window, politely.
                    let wins: Vec<Window> = self.clients.values().filter(|c| matches!(c.ty, Ty::Normal | Ty::Dialog | Ty::Utility)).map(|c| c.win).collect();
                    for w in wins {
                        self.close(w);
                    }
                }
                // Minimise one window into the Control Strip (its menu there).
                5 => self.minimize(d[1]),
                97 => self.redraw_frames(),
                98 => self.restart_in_place(),
                99 => std::process::exit(0),
                _ => {}
            }
        }
        self.x.flush();
    }

    /// Run the (updated) window manager again without closing anything:
    /// hand every window back to the root where it is, then exec. The new
    /// one picks them all up again (it manages existing windows at start).
    fn restart_in_place(&mut self) {
        use std::os::unix::process::CommandExt;
        // Find the new version before letting go of anything: where we were
        // started from, or else on the PATH.
        let exe = neoui::xdg::current_exe().ok().filter(|p| p.is_file()).or_else(|| neoui::xdg::which("neoos9"));
        let Some(exe) = exe else {
            eprintln!("neoos9 wm: cannot restart: the neoos9 program isn't there");
            return;
        };
        let wins: Vec<Window> = self.clients.keys().copied().collect();
        for w in wins {
            let Some(c) = self.clients.get(&w) else { continue };
            if c.frame != 0 {
                let (l, _, t, _) = self.margins(c);
                let (x, y) = (c.x + l, c.y + t);
                let frame = c.frame;
                let _ = self.x.conn.reparent_window(w, self.x.root, x as i16, y as i16);
                let _ = self.x.conn.destroy_window(frame);
            }
            // Hidden windows too, or the new one wouldn't see them.
            let _ = self.x.conn.map_window(w);
        }
        let _ = self.x.conn.set_input_focus(InputFocus::POINTER_ROOT, self.x.root, x11rb::CURRENT_TIME);
        let _ = self.x.conn.sync();
        let err = std::process::Command::new(&exe).arg("wm").exec();
        eprintln!("neoos9 wm: cannot restart: {err}");
        // Carry on as we are: take every window back, with fresh frames.
        // First drop the events from handing them back (their unmaps would
        // count against the new frames).
        let _ = self.x.conn.sync();
        self.x.pending.borrow_mut().clear();
        while let Ok(Some(_)) = self.x.conn.poll_for_event() {}
        self.clients.clear();
        self.frames.clear();
        self.stack.clear();
        self.history.clear();
        self.focused = None;
        self.manage_existing();
        self.update_client_list();
    }

    fn reload_settings(&mut self) {
        self.settings = Settings::load();
        sound::configure(&self.settings);
        self.apply_desktop_setting();
        let wins: Vec<Window> = self.clients.keys().copied().collect();
        for w in wins {
            self.draw_frame(w);
        }
    }

    fn property(&mut self, e: PropertyNotifyEvent) {
        let a = atoms(self).clone_atoms();
        if e.window == self.x.root {
            if e.atom == a._NEOOS9_SETTINGS {
                self.reload_settings();
            }
            return;
        }
        if !self.clients.contains_key(&e.window) {
            return;
        }
        if e.atom == a._NET_WM_NAME || e.atom == u32::from(AtomEnum::WM_NAME) {
            let t = self.read_title(e.window);
            if let Some(c) = self.clients.get_mut(&e.window) {
                if c.title != t {
                    c.title = t;
                    self.draw_frame(e.window);
                }
            }
        } else if e.atom == a._NET_WM_STRUT_PARTIAL || e.atom == a._NET_WM_STRUT {
            let mut c = self.clients.remove(&e.window).unwrap();
            c.strut = self.read_strut(e.window);
            self.clients.insert(e.window, c);
            self.update_root_geometry();
        } else if e.atom == u32::from(AtomEnum::WM_NORMAL_HINTS) || e.atom == a._NEOOS9_FRAME_STYLE || e.atom == a._MOTIF_WM_HINTS {
            let mut c = self.clients.remove(&e.window).unwrap();
            let decorated = c.decorated;
            self.read_hints(&mut c);
            c.decorated = decorated; // changing decoration needs a remap
            self.clients.insert(e.window, c);
            self.draw_frame(e.window);
        } else if e.atom == u32::from(AtomEnum::WM_CLASS) {
            let (_, class) = self.x.window_class(e.window);
            if let Some(c) = self.clients.get_mut(&e.window) {
                c.class = class;
            }
        }
        self.x.flush();
    }

    fn key_press(&mut self, e: KeyPressEvent) {
        if let Some(&(_, action)) = self.media_keys.iter().find(|m| m.0 == e.detail) {
            let exe = neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "neoos9".into());
            let _ = neoui::xdg::spawn(&[exe, "osd".into(), action.into()], None);
            return;
        }
        let st = u16::from(e.state);
        if self.s_keys.contains(&e.detail) && st & 0x41 == 0x41 {
            let exe = neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "neoos9".into());
            let _ = neoui::xdg::spawn(&[exe, "screenshot".into()], None);
            return;
        }
        if self.space_keys.contains(&e.detail) && st & 0x40 != 0 {
            let exe = neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "neoos9".into());
            let _ = neoui::xdg::spawn(&[exe, "quickfind".into()], None);
            return;
        }
        if self.ndesks > 1 && st & 0x40 != 0 {
            if let Some(&(_, n)) = self.digit_keys.iter().find(|k| k.0 == e.detail) {
                if st & 1 != 0 {
                    if let Some(f) = self.focused {
                        self.move_to_desktop(f, n);
                    }
                } else {
                    self.switch_desktop(n);
                }
                return;
            }
            if let Some(&(_, dir)) = self.arrow_keys.iter().find(|k| k.0 == e.detail) {
                if st & 4 != 0 {
                    let n = (self.desk as i32 + dir).rem_euclid(self.ndesks as i32) as u32;
                    // Super+Ctrl+Shift+arrow: take the window along.
                    let take = self.focused.filter(|_| st & 1 != 0);
                    if let Some(f) = take {
                        self.move_to_desktop(f, n);
                    }
                    self.switch_desktop(n);
                    if let Some(f) = take {
                        self.focus(Some(f), true);
                    }
                    return;
                }
            }
        }
        let ke = self.x.keymap.borrow().translate(e.detail, u16::from(e.state));
        let m = ke.mods;
        match ke.key {
            Key::Tab if m.alt => self.cycle_apps(m.shift),
            Key::F(4) if m.alt => {
                if let Some(f) = self.focused {
                    if self.clients.get(&f).map(|c| c.ty != Ty::Desktop).unwrap_or(false) {
                        self.close(f);
                    }
                }
            }
            Key::Escape if m.alt && m.ctrl => {
                // Force Quit the frontmost application.
                if let Some(f) = self.focused {
                    if self.clients.get(&f).map(|c| c.ty == Ty::Normal || c.ty == Ty::Dialog).unwrap_or(false) {
                        let _ = self.x.conn.kill_client(f);
                    }
                }
            }
            _ => {}
        }
        self.x.flush();
    }

    fn screen_changed(&mut self) {
        let Some(g) = self.x.conn.get_geometry(self.x.root).ok().and_then(|c| c.reply().ok()) else { return };
        self.screen = (g.width as i32, g.height as i32);
        self.update_monitors();
        self.update_root_geometry();
        let desk: Vec<Window> = self.clients.values().filter(|c| c.ty == Ty::Desktop).map(|c| c.win).collect();
        for w in desk {
            let (sw, sh) = self.screen;
            if let Some(c) = self.clients.get_mut(&w) {
                c.w = sw;
                c.h = sh;
            }
            self.apply_geometry(w);
        }
        // Pull windows back on screen.
        let wa = self.workarea();
        let wins: Vec<Window> = self.clients.values().filter(|c| c.decorated).map(|c| c.win).collect();
        for w in wins {
            let c = self.clients.get_mut(&w).unwrap();
            if c.x > wa.right() - 60 || c.y > wa.bottom() - 30 {
                c.x = c.x.min(wa.right() - 100).max(wa.x);
                c.y = c.y.min(wa.bottom() - 60).max(wa.y);
                self.apply_geometry(w);
            }
        }
    }

    fn main_loop(&mut self) {
        loop {
            self.x.flush();
            let queued = self.x.pending.borrow_mut().pop_front();
            let ev = match queued.map(Ok).unwrap_or_else(|| self.x.conn.wait_for_event()) {
                Ok(e) => e,
                Err(e) => {
                    eprintln!("neoos9-wm: connection lost: {e}");
                    return;
                }
            };
            match ev {
                Event::MapRequest(e) => {
                    if let Some(c) = self.clients.get(&e.window) {
                        if c.minimized {
                            self.unminimize(e.window);
                        } else if c.hidden {
                            let class = c.class.clone();
                            self.show_class(&class);
                        } else {
                            let _ = self.x.conn.map_window(e.window);
                        }
                        self.focus(Some(e.window), true);
                    } else {
                        let attr = self.x.conn.get_window_attributes(e.window).ok().and_then(|c| c.reply().ok());
                        if attr.map(|a| a.override_redirect).unwrap_or(false) {
                            let _ = self.x.conn.map_window(e.window);
                        } else {
                            self.manage(e.window, false);
                        }
                    }
                }
                Event::ConfigureRequest(e) => self.configure_request(e),
                Event::UnmapNotify(e) => {
                    // Only the client's own StructureNotify copy counts.
                    if e.event != e.window {
                        continue;
                    }
                    if let Some(c) = self.clients.get_mut(&e.window) {
                        if c.ignore_unmaps > 0 {
                            c.ignore_unmaps -= 1;
                        } else {
                            self.unmanage(e.window, false);
                        }
                    }
                }
                Event::DestroyNotify(e) => {
                    if self.clients.contains_key(&e.window) {
                        self.unmanage(e.window, true);
                    }
                }
                Event::ButtonPress(e) => self.button_press(e),
                Event::ButtonRelease(e) => self.button_release(e),
                Event::MotionNotify(mut e) => {
                    while let Ok(Some(n)) = self.x.conn.poll_for_event() {
                        match n {
                            Event::MotionNotify(m) => e = m,
                            other => {
                                self.x.pending.borrow_mut().push_back(other);
                                break;
                            }
                        }
                    }
                    self.motion(e);
                }
                Event::Expose(e) => {
                    if e.count == 0 {
                        if let Some(&w) = self.frames.get(&e.window) {
                            self.draw_frame(w);
                        }
                    }
                }
                Event::ClientMessage(e) => self.client_message(e),
                Event::PropertyNotify(e) => self.property(e),
                Event::KeyPress(e) => self.key_press(e),
                Event::FocusIn(e) => {
                    // Keep the focus on the active client when something
                    // else (the root) grabs it back.
                    if e.event == self.x.root && e.detail == NotifyDetail::POINTER_ROOT {
                        if let Some(f) = self.focused {
                            if let Some(c) = self.clients.get(&f) {
                                if c.input_hint {
                                    let _ = self.x.conn.set_input_focus(InputFocus::POINTER_ROOT, f, x11rb::CURRENT_TIME);
                                }
                            }
                        }
                    }
                }
                Event::RandrScreenChangeNotify(_) | Event::ConfigureNotify(_) => {
                    if let Event::ConfigureNotify(c) = &ev {
                        if c.window != self.x.root {
                            continue;
                        }
                    }
                    self.screen_changed();
                }
                Event::MappingNotify(_) => {
                    *self.x.keymap.borrow_mut() = neoui::x::Keymap::load(&self.x.conn);
                    let _ = self.x.conn.ungrab_key(Grab::ANY, self.x.root, ModMask::ANY);
                    let km = self.x.keymap.borrow();
                    self.tab_keys = km.keycodes_for(0xFF09);
                    self.f4_keys = km.keycodes_for(0xFFC1);
                    self.esc_keys = km.keycodes_for(0xFF1B);
                    self.s_keys = km.keycodes_for(0x73);
                    self.space_keys = km.keycodes_for(0x20);
                    self.media_keys = media_keys(&km);
                    drop(km);
                    self.load_desk_keys();
                    self.grab_keys();
                }
                Event::Error(err) => {
                    // Windows vanish between requests all the time.
                    let _ = err;
                }
                _ => {}
            }
        }
    }
}

/// Atoms is Copy-like data; clone it to avoid borrowing `self` while
/// mutating.
trait CloneAtoms {
    fn clone_atoms(&self) -> Atoms;
}
impl CloneAtoms for Atoms {
    fn clone_atoms(&self) -> Atoms {
        *self
    }
}

/// Keycodes of the volume and brightness keys on this keyboard.
fn media_keys(km: &neoui::x::Keymap) -> Vec<(u8, &'static str)> {
    let mut v = vec![];
    for &(action, sym) in crate::osd::ACTIONS {
        for k in km.keycodes_for(sym) {
            v.push((k, action));
        }
    }
    v
}
