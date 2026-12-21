//! The X11 connection shared by NeoOS programs: atoms, image upload,
//! keyboard translation and property helpers.

use platinum::{Canvas, Image};
use std::cell::RefCell;
use std::collections::VecDeque;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

x11rb::atom_manager! {
    pub Atoms: AtomsCookie {
        WM_PROTOCOLS, WM_DELETE_WINDOW, WM_TAKE_FOCUS, WM_STATE, WM_CHANGE_STATE, WM_CLASS, WM_NAME,
        WM_TRANSIENT_FOR, WM_NORMAL_HINTS, WM_HINTS,
        UTF8_STRING, STRING, TEXT, CLIPBOARD, TARGETS, PRIMARY, INCR,
        _NET_SUPPORTED, _NET_SUPPORTING_WM_CHECK, _NET_CLIENT_LIST, _NET_CLIENT_LIST_STACKING,
        _NET_ACTIVE_WINDOW, _NET_CLOSE_WINDOW, _NET_WM_NAME, _NET_WM_VISIBLE_NAME, _NET_WM_PID, _NET_WM_ICON,
        _NET_WORKAREA, _NET_WM_STRUT, _NET_WM_STRUT_PARTIAL, _NET_FRAME_EXTENTS, _NET_WM_MOVERESIZE,
        _NET_NUMBER_OF_DESKTOPS, _NET_CURRENT_DESKTOP, _NET_DESKTOP_NAMES, _NET_WM_DESKTOP, _NET_DESKTOP_GEOMETRY, _NET_DESKTOP_VIEWPORT,
        _NET_WM_WINDOW_TYPE, _NET_WM_WINDOW_TYPE_NORMAL, _NET_WM_WINDOW_TYPE_DIALOG, _NET_WM_WINDOW_TYPE_UTILITY,
        _NET_WM_WINDOW_TYPE_DOCK, _NET_WM_WINDOW_TYPE_DESKTOP, _NET_WM_WINDOW_TYPE_SPLASH, _NET_WM_WINDOW_TYPE_TOOLBAR,
        _NET_WM_WINDOW_TYPE_MENU, _NET_WM_WINDOW_TYPE_DROPDOWN_MENU, _NET_WM_WINDOW_TYPE_POPUP_MENU,
        _NET_WM_WINDOW_TYPE_TOOLTIP, _NET_WM_WINDOW_TYPE_NOTIFICATION, _NET_WM_WINDOW_TYPE_COMBO, _NET_WM_WINDOW_TYPE_DND,
        _NET_WM_STATE, _NET_WM_STATE_FULLSCREEN, _NET_WM_STATE_MAXIMIZED_VERT, _NET_WM_STATE_MAXIMIZED_HORZ,
        _NET_WM_STATE_HIDDEN, _NET_WM_STATE_SHADED, _NET_WM_STATE_MODAL, _NET_WM_STATE_ABOVE, _NET_WM_STATE_BELOW,
        _NET_WM_STATE_SKIP_TASKBAR, _NET_WM_STATE_SKIP_PAGER, _NET_WM_STATE_DEMANDS_ATTENTION, _NET_WM_STATE_FOCUSED,
        _NET_WM_ALLOWED_ACTIONS, _NET_WM_ACTION_MOVE, _NET_WM_ACTION_RESIZE, _NET_WM_ACTION_CLOSE, _NET_WM_ACTION_SHADE,
        _NET_WM_ACTION_MAXIMIZE_HORZ, _NET_WM_ACTION_MAXIMIZE_VERT, _NET_WM_ACTION_FULLSCREEN,
        _NET_REQUEST_FRAME_EXTENTS, _NET_WM_USER_TIME, _NET_WM_SYNC_REQUEST,
        _MOTIF_WM_HINTS,
        _NEOOS9_MENUS, _NEOOS9_MENU_CMD, _NEOOS9_SETTINGS, _NEOOS9_FRAME_STYLE, _NEOOS9_APP_NAME, _NEOOS9_APP_ICON,
        _NEOOS9_HIDE_APP, _NEOOS9_HIDE_OTHERS, _NEOOS9_SHOW_ALL, _NEOOS9_SEEKER, _NEOOS9_OPEN, _NEOOS9_COMMAND,
        _NEOOS9_HIDDEN_APPS, _NEOOS9_WM_CMD, _NEOOS9_MENUBAR, _NEOOS9_WAKE,
        _NEOOS9_CLIP,
    }
}

/// One connection, its default screen and a queue of events that a nested
/// loop (menu tracking, drags) set aside for the main loop.
pub struct X {
    pub conn: RustConnection,
    pub screen_num: usize,
    pub root: Window,
    pub atoms: Atoms,
    pub depth: u8,
    pub visual: Visualid,
    pub pending: RefCell<VecDeque<Event>>,
    pub keymap: RefCell<Keymap>,
    pub max_req: usize,
    gc: RefCell<Option<Gcontext>>,
    cursors: RefCell<std::collections::HashMap<(platinum::cursors::Shape, platinum::Scale), Cursor>>,
    /// The last image uploaded to each window (logical pixels), so exposed
    /// areas can be repainted even while a nested loop (menus, drags) runs.
    pub backing: RefCell<std::collections::HashMap<Window, Backing>>,
    /// The root window's size and when it was learned (the connection
    /// setup's size goes stale when the resolution changes).
    root_size: std::cell::Cell<Option<(std::time::Instant, (i32, i32))>>,
    /// The main display's area (physical), cached like `root_size`.
    primary: std::cell::Cell<Option<(std::time::Instant, platinum::Rect)>>,
}

pub struct Backing {
    pub px: Vec<u32>,
    pub w: i32,
    pub h: i32,
    pub scale: platinum::Scale,
}

impl X {
    pub fn connect() -> Result<X, String> {
        let (conn, screen_num) = x11rb::connect(None).map_err(|e| format!("cannot open the X display: {e}"))?;
        let atoms = Atoms::new(&conn).map_err(|e| e.to_string())?.reply().map_err(|e| e.to_string())?;
        let screen = &conn.setup().roots[screen_num];
        let root = screen.root;
        let depth = screen.root_depth;
        let visual = screen.root_visual;
        let max_req = conn.maximum_request_bytes();
        let keymap = Keymap::load(&conn);
        Ok(X { conn, screen_num, root, atoms, depth, visual, pending: RefCell::new(VecDeque::new()), keymap: RefCell::new(keymap), max_req, gc: RefCell::new(None), cursors: RefCell::new(Default::default()), backing: RefCell::new(Default::default()), root_size: Default::default(), primary: Default::default() })
    }

    pub fn screen(&self) -> &Screen {
        &self.conn.setup().roots[self.screen_num]
    }

    /// The main (primary) display's area in physical pixels: where the menu
    /// bar, the Control Strip and the desktop icons go.
    /// Drop the cached screen and monitor sizes (after a resolution change).
    pub fn forget_geometry(&self) {
        self.primary.set(None);
        self.root_size.set(None);
    }

    /// Every display, in physical pixels (the whole screen if RandR has none).
    pub fn monitors(&self) -> Vec<platinum::Rect> {
        use x11rb::protocol::randr::ConnectionExt as _;
        // For testing nested sessions: "x,y,w,h;x,y,w,h" (the first is the main one).
        if let Ok(f) = std::env::var("NEOOS9_MONITORS") {
            let v: Vec<platinum::Rect> = f.split(';').filter_map(|m| {
                let n: Vec<i32> = m.split(',').filter_map(|n| n.trim().parse().ok()).collect();
                (n.len() == 4).then(|| platinum::Rect::new(n[0], n[1], n[2], n[3]))
            }).collect();
            if !v.is_empty() {
                return v;
            }
        }
        // The main display first.
        let mut ms = self.conn.randr_get_monitors(self.root, true).ok().and_then(|c| c.reply().ok()).map(|m| m.monitors).unwrap_or_default();
        ms.sort_by_key(|m| !m.primary);
        let mut v: Vec<platinum::Rect> = ms.iter().map(|p| platinum::Rect::new(p.x as i32, p.y as i32, p.width as i32, p.height as i32)).collect();
        if v.is_empty() {
            let (sw, sh) = self.screen_size();
            v.push(platinum::Rect::new(0, 0, sw, sh));
        }
        v
    }

    pub fn primary_monitor(&self) -> platinum::Rect {
        use x11rb::protocol::randr::ConnectionExt as _;
        if let Some((t, r)) = self.primary.get() {
            if t.elapsed() < std::time::Duration::from_millis(500) {
                return r;
            }
        }
        let (sw, sh) = self.screen_size();
        let mut r = platinum::Rect::new(0, 0, sw, sh);
        if std::env::var_os("NEOOS9_MONITORS").is_some() {
            r = self.monitors()[0];
        } else if let Some(m) = self.conn.randr_get_monitors(self.root, true).ok().and_then(|c| c.reply().ok()) {
            if let Some(p) = m.monitors.iter().find(|m| m.primary).or_else(|| m.monitors.first()) {
                r = platinum::Rect::new(p.x as i32, p.y as i32, p.width as i32, p.height as i32);
            }
        }
        self.primary.set(Some((std::time::Instant::now(), r)));
        r
    }

    /// The screen's current size in physical pixels.
    pub fn screen_size(&self) -> (i32, i32) {
        if let Some((t, sz)) = self.root_size.get() {
            if t.elapsed() < std::time::Duration::from_millis(500) {
                return sz;
            }
        }
        let sz = match self.conn.get_geometry(self.root).ok().and_then(|c| c.reply().ok()) {
            Some(g) => (g.width as i32, g.height as i32),
            None => {
                let s = self.screen();
                (s.width_in_pixels as i32, s.height_in_pixels as i32)
            }
        };
        self.root_size.set(Some((std::time::Instant::now(), sz)));
        sz
    }

    pub fn flush(&self) {
        let _ = self.conn.flush();
    }

    /// The next event: set-aside events first, then the connection.
    pub fn next_event(&self) -> Option<Event> {
        let e = match self.pending.borrow_mut().pop_front() {
            Some(e) => Some(e),
            None => self.conn.poll_for_event().ok().flatten(),
        };
        if let Some(Event::ConfigureNotify(c)) = &e {
            if c.window == self.root {
                self.root_size.set(Some((std::time::Instant::now(), (c.width as i32, c.height as i32))));
                self.primary.set(None);
            }
        }
        e
    }

    /// Wait up to `timeout_ms` (-1 forever) for the connection to be readable.
    pub fn wait(&self, timeout_ms: i32) {
        if !self.pending.borrow().is_empty() {
            return;
        }
        // x11rb may already have read events off the socket (while waiting
        // for a reply during drawing): poll() wouldn't see them, and the app
        // would sleep on a wake that has arrived until the next click.
        if let Ok(Some(e)) = self.conn.poll_for_event() {
            self.pending.borrow_mut().push_back(e);
            return;
        }
        use std::os::fd::AsRawFd;
        let fd = self.conn.stream().as_raw_fd();
        let mut pfd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        unsafe {
            libc::poll(&mut pfd, 1, timeout_ms);
        }
    }

    /// A Platinum pointer cursor (ARGB through RENDER, cached).
    pub fn cursor(&self, shape: platinum::cursors::Shape, scale: platinum::Scale) -> Cursor {
        if let Some(&c) = self.cursors.borrow().get(&(shape, scale)) {
            return c;
        }
        let c = self.make_cursor(shape, scale).unwrap_or_else(|| self.font_cursor(68));
        self.cursors.borrow_mut().insert((shape, scale), c);
        c
    }

    fn make_cursor(&self, shape: platinum::cursors::Shape, scale: platinum::Scale) -> Option<Cursor> {
        use x11rb::protocol::render::{self, ConnectionExt as _};
        let img = platinum::cursors::image(shape, scale.round());
        let formats = self.conn.render_query_pict_formats().ok()?.reply().ok()?;
        let fmt = formats.formats.iter().find(|f| {
            f.type_ == render::PictType::DIRECT && f.depth == 32 && f.direct.alpha_shift == 24 && f.direct.alpha_mask == 0xFF && f.direct.red_shift == 16 && f.direct.green_shift == 8 && f.direct.blue_shift == 0
        })?;
        let c = &self.conn;
        let pm = c.generate_id().ok()?;
        c.create_pixmap(32, pm, self.root, img.w as u16, img.h as u16).ok()?;
        let gc = c.generate_id().ok()?;
        c.create_gc(gc, pm, &CreateGCAux::new()).ok()?;
        let mut data = Vec::with_capacity(img.px.len() * 4);
        for p in &img.px {
            data.extend_from_slice(&p.to_le_bytes());
        }
        c.put_image(ImageFormat::Z_PIXMAP, pm, gc, img.w as u16, img.h as u16, 0, 0, 0, 32, &data).ok()?;
        let pic = c.generate_id().ok()?;
        c.render_create_picture(pic, pm, fmt.id, &render::CreatePictureAux::new()).ok()?;
        let cur = c.generate_id().ok()?;
        c.render_create_cursor(cur, pic, img.hot_x as u16, img.hot_y as u16).ok()?;
        let _ = c.render_free_picture(pic);
        let _ = c.free_gc(gc);
        let _ = c.free_pixmap(pm);
        Some(cur)
    }

    /// A cursor from the core "cursor" font (fallback without RENDER).
    fn font_cursor(&self, glyph: u16) -> Cursor {
        let c = &self.conn;
        let font = c.generate_id().unwrap();
        let _ = c.open_font(font, b"cursor");
        let cur = c.generate_id().unwrap();
        let _ = c.create_glyph_cursor(cur, font, font, glyph, glyph + 1, 0, 0, 0, 0xFFFF, 0xFFFF, 0xFFFF);
        let _ = c.close_font(font);
        cur
    }

    /// Repaint an exposed area (device pixels) from the window's backing
    /// image. False if the window has none.
    pub fn replay(&self, win: Window, x: i32, y: i32, w: i32, h: i32) -> bool {
        let b = self.backing.borrow();
        let Some(bk) = b.get(&win) else { return false };
        if bk.px.len() != (bk.w * bk.h) as usize {
            return false;
        }
        let s = bk.scale;
        let r = platinum::Rect::new(x / s - 1, y / s - 1, w / s + 3, h / s + 3);
        self.put_pixels(win, &bk.px, bk.w, bk.h, r, s);
        true
    }

    pub fn gc(&self) -> Gcontext {
        if let Some(g) = *self.gc.borrow() {
            return g;
        }
        let g = self.conn.generate_id().unwrap();
        let _ = self.conn.create_gc(g, self.root, &CreateGCAux::new().graphics_exposures(0));
        *self.gc.borrow_mut() = Some(g);
        g
    }

    /// Upload a canvas region (device pixels of the canvas, scaled by
    /// `scale`) to a drawable at (dx, dy) * scale.
    pub fn put_canvas(&self, drawable: Drawable, c: &Canvas, region: platinum::Rect, scale: platinum::Scale) {
        self.put_pixels(drawable, &c.px, c.w, c.h, region, scale);
    }

    pub fn put_pixels(&self, drawable: Drawable, px: &[u32], w: i32, h: i32, region: platinum::Rect, scale: platinum::Scale) {
        let r = region.intersect(&platinum::Rect::new(0, 0, w, h));
        if r.is_empty() {
            return;
        }
        if !scale.is_int() {
            return self.put_pixels_frac(drawable, px, w, h, r, scale);
        }
        let gc = self.gc();
        let s = scale.round();
        let row_bytes = (r.w * s * 4) as usize;
        let rows_per = ((self.max_req.saturating_sub(64)) / row_bytes.max(1)).max(1) as i32;
        let mut y = 0;
        let total_rows = r.h * s;
        while y < total_rows {
            let n = rows_per.min(total_rows - y);
            let mut data = Vec::with_capacity(row_bytes * n as usize);
            for dy in 0..n {
                let sy = r.y + (y + dy) / s;
                let row = &px[(sy * w) as usize..];
                for sx in r.x..r.right() {
                    let p = row[sx as usize].to_le_bytes();
                    for _ in 0..s {
                        data.extend_from_slice(&[p[0], p[1], p[2], 0xFF]);
                    }
                }
            }
            let _ = self.conn.put_image(ImageFormat::Z_PIXMAP, drawable, gc, (r.w * s) as u16, n as u16, (r.x * s) as i16, (r.y * s + y) as i16, 0, self.depth, &data);
            y += n;
        }
    }

    /// Fractional scales: each screen pixel takes the area of the Platinum
    /// pixels it covers, so pixel art stays sharp with soft single-pixel
    /// edges instead of uneven doubled pixels.
    fn put_pixels_frac(&self, drawable: Drawable, px: &[u32], w: i32, h: i32, r: platinum::Rect, scale: platinum::Scale) {
        let gc = self.gc();
        let f = scale.0 as i64; // hundredths
        // Screen rectangle covering the region.
        let (dx0, dy0) = ((r.x as i64 * f / 100) as i32, (r.y as i64 * f / 100) as i32);
        let (dx1, dy1) = (scale.up(r.right()), scale.up(r.bottom()));
        let (dw, dh) = (dx1 - dx0, dy1 - dy0);
        if dw <= 0 || dh <= 0 {
            return;
        }
        // Per screen column/row: the source pixel and the weight (0..256)
        // of the next one.
        let axis = |d0: i32, n: i32, max: i32| -> Vec<(i32, i32, u32)> {
            (0..n)
                .map(|i| {
                    // Screen pixel [d, d+1) covers source [d/f, (d+1)/f).
                    let d = (d0 + i) as i64;
                    let a = d * 100 * 256 / f; // source start, 1/256 px
                    let b = (d + 1) * 100 * 256 / f;
                    let i0 = (a >> 8) as i32;
                    let edge = ((i0 as i64 + 1) << 8).min(b);
                    let span = (b - a).max(1);
                    let w1 = ((b - edge).max(0) * 256 / span) as u32;
                    let i0c = i0.clamp(0, max - 1);
                    let i1c = (i0 + 1).clamp(0, max - 1);
                    (i0c, i1c, w1.min(256))
                })
                .collect()
        };
        let xs = axis(dx0, dw, w);
        let ys = axis(dy0, dh, h);
        let mix = |a: u32, b: u32, t: u32| -> u32 {
            if t == 0 {
                return a;
            }
            if t >= 256 {
                return b;
            }
            let ch = |s: u32| -> u32 { (((a >> s) & 0xFF) * (256 - t) + ((b >> s) & 0xFF) * t) >> 8 };
            (ch(16) << 16) | (ch(8) << 8) | ch(0)
        };
        let row_bytes = (dw * 4) as usize;
        let rows_per = ((self.max_req.saturating_sub(64)) / row_bytes.max(1)).max(1) as i32;
        let mut y = 0;
        while y < dh {
            let n = rows_per.min(dh - y);
            let mut data = Vec::with_capacity(row_bytes * n as usize);
            for yy in y..y + n {
                let (r0, r1, ty) = ys[yy as usize];
                let row0 = &px[(r0 * w) as usize..];
                let row1 = &px[(r1 * w) as usize..];
                for &(c0, c1, tx) in &xs {
                    let top = mix(row0[c0 as usize], row0[c1 as usize], tx);
                    let p = if ty == 0 { top } else { mix(top, mix(row1[c0 as usize], row1[c1 as usize], tx), ty) };
                    data.extend_from_slice(&[(p & 0xFF) as u8, ((p >> 8) & 0xFF) as u8, ((p >> 16) & 0xFF) as u8, 0xFF]);
                }
            }
            let _ = self.conn.put_image(ImageFormat::Z_PIXMAP, drawable, gc, dw as u16, n as u16, dx0 as i16, (dy0 + y) as i16, 0, self.depth, &data);
            y += n;
        }
    }

    /// Upload an image (straight alpha, composited over `bg`).
    pub fn put_image_over(&self, drawable: Drawable, img: &Image, bg: u32, scale: platinum::Scale) {
        let px: Vec<u32> = img.px.iter().map(|&p| platinum::canvas::blend(bg, p)).collect();
        self.put_pixels(drawable, &px, img.w, img.h, platinum::Rect::new(0, 0, img.w, img.h), scale);
    }

    // ---- properties ------------------------------------------------------

    pub fn get_prop_bytes(&self, win: Window, prop: Atom, ty: impl Into<Atom>) -> Option<Vec<u8>> {
        let r = self.conn.get_property(false, win, prop, ty.into(), 0, u32::MAX / 4).ok()?.reply().ok()?;
        if r.type_ == x11rb::NONE {
            return None;
        }
        Some(r.value)
    }

    pub fn get_prop_u32s(&self, win: Window, prop: Atom, ty: impl Into<Atom>) -> Vec<u32> {
        match self.conn.get_property(false, win, prop, ty.into(), 0, u32::MAX / 4).ok().and_then(|c| c.reply().ok()) {
            Some(r) => r.value32().map(|v| v.collect()).unwrap_or_default(),
            None => vec![],
        }
    }

    pub fn get_window_prop(&self, win: Window, prop: Atom) -> Option<Window> {
        self.get_prop_u32s(win, prop, AtomEnum::WINDOW).first().copied().filter(|&w| w != 0)
    }

    pub fn get_string(&self, win: Window, prop: Atom) -> Option<String> {
        let r = self.conn.get_property(false, win, prop, AtomEnum::ANY, 0, 65536).ok()?.reply().ok()?;
        if r.type_ == x11rb::NONE || r.value.is_empty() {
            return None;
        }
        Some(String::from_utf8_lossy(&r.value).trim_end_matches('\0').to_string())
    }

    /// _NET_WM_NAME, falling back to WM_NAME.
    pub fn window_title(&self, win: Window) -> String {
        self.get_string(win, self.atoms._NET_WM_NAME).or_else(|| self.get_string(win, AtomEnum::WM_NAME.into())).unwrap_or_default()
    }

    /// WM_CLASS as (instance, class).
    pub fn window_class(&self, win: Window) -> (String, String) {
        let v = self.get_prop_bytes(win, AtomEnum::WM_CLASS.into(), AtomEnum::STRING).unwrap_or_default();
        let mut parts = v.split(|&b| b == 0).map(|s| String::from_utf8_lossy(s).to_string());
        let inst = parts.next().unwrap_or_default();
        let class = parts.next().unwrap_or_default();
        (inst, class)
    }

    pub fn set_string(&self, win: Window, prop: Atom, s: &str) {
        let _ = self.conn.change_property8(PropMode::REPLACE, win, prop, self.atoms.UTF8_STRING, s.as_bytes());
    }

    pub fn set_atoms(&self, win: Window, prop: Atom, vals: &[Atom]) {
        let _ = self.conn.change_property32(PropMode::REPLACE, win, prop, AtomEnum::ATOM, vals);
    }

    pub fn set_cardinals(&self, win: Window, prop: Atom, vals: &[u32]) {
        let _ = self.conn.change_property32(PropMode::REPLACE, win, prop, AtomEnum::CARDINAL, vals);
    }

    pub fn send_client_message(&self, target: Window, dest: Window, ty: Atom, data: [u32; 5]) {
        let ev = ClientMessageEvent::new(32, target, ty, data);
        let _ = self.conn.send_event(false, dest, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ev);
        self.flush();
    }

    /// Ask the window manager to do something with a window (EWMH style).
    pub fn wm_request(&self, win: Window, ty: Atom, data: [u32; 5]) {
        self.send_client_message(win, self.root, ty, data);
    }

    /// _NET_WM_ICON as the image closest to `size`.
    pub fn window_icon(&self, win: Window, size: i32) -> Option<Image> {
        let v = self.get_prop_u32s(win, self.atoms._NET_WM_ICON, AtomEnum::CARDINAL);
        let mut best: Option<(i32, i32, usize)> = None;
        let mut i = 0;
        while i + 2 <= v.len() {
            let (w, h) = (v[i] as i32, v[i + 1] as i32);
            let n = (w * h) as usize;
            if w <= 0 || h <= 0 || i + 2 + n > v.len() {
                break;
            }
            let score = |w: i32| if w >= size { w - size } else { (size - w) * 4 };
            if best.map(|b| score(w) < score(b.0)).unwrap_or(true) {
                best = Some((w, h, i + 2));
            }
            i += 2 + n;
        }
        let (w, h, off) = best?;
        let img = Image { w, h, px: v[off..off + (w * h) as usize].to_vec() };
        Some(img.resized(size, size))
    }

    pub fn set_window_icon(&self, win: Window, imgs: &[Image]) {
        let mut v = vec![];
        for img in imgs {
            v.push(img.w as u32);
            v.push(img.h as u32);
            v.extend(img.px.iter());
        }
        self.set_cardinals(win, self.atoms._NET_WM_ICON, &v);
    }

    pub fn query_pointer(&self) -> (i32, i32, u16) {
        match self.conn.query_pointer(self.root).ok().and_then(|c| c.reply().ok()) {
            Some(r) => (r.root_x as i32, r.root_y as i32, u16::from(r.mask)),
            None => (0, 0, 0),
        }
    }

    /// The window's top-left in root coordinates.
    pub fn root_origin(&self, win: Window) -> (i32, i32) {
        match self.conn.translate_coordinates(win, self.root, 0, 0).ok().and_then(|c| c.reply().ok()) {
            Some(r) => (r.dst_x as i32, r.dst_y as i32),
            None => (0, 0),
        }
    }

    /// The deepest top-level (direct child of root) at a root point.
    pub fn toplevel_at(&self, x: i32, y: i32) -> Option<Window> {
        let r = self.conn.translate_coordinates(self.root, self.root, x as i16, y as i16).ok()?.reply().ok()?;
        if r.child == x11rb::NONE {
            None
        } else {
            Some(r.child)
        }
    }

    /// Follow a point down from `top` to the deepest descendant.
    pub fn deepest_at(&self, x: i32, y: i32) -> Option<Window> {
        let mut win = self.root;
        let mut found = None;
        for _ in 0..8 {
            let r = self.conn.translate_coordinates(self.root, win, x as i16, y as i16).ok()?.reply().ok()?;
            if r.child == x11rb::NONE {
                break;
            }
            found = Some(r.child);
            win = r.child;
        }
        found
    }

    /// Tell every NeoOS program the settings changed.
    pub fn broadcast_settings_changed(&self) {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u32).unwrap_or(0);
        self.set_cardinals(self.root, self.atoms._NEOOS9_SETTINGS, &[stamp]);
        self.flush();
    }

    /// Zoom rects (physical root coordinates): a trail of XOR outlines
    /// from `from` to `to`, drawn over everything, then erased.
    pub fn zoom_rects(&self, from: platinum::Rect, to: platinum::Rect) {
        let Ok(gc) = self.conn.generate_id() else { return };
        let aux = CreateGCAux::new().function(GX::XOR).foreground(0x00FF_FFFF).subwindow_mode(SubwindowMode::INCLUDE_INFERIORS).line_width(1);
        if self.conn.create_gc(gc, self.root, &aux).is_err() {
            return;
        }
        const STEPS: i32 = 10;
        const TRAIL: usize = 3;
        let at = |i: i32| {
            // Ease out: quick at first, settling at the window.
            let t = 1.0 - (1.0 - i as f32 / STEPS as f32).powi(2);
            let l = |a: i32, b: i32| a + ((b - a) as f32 * t) as i32;
            Rectangle { x: l(from.x, to.x) as i16, y: l(from.y, to.y) as i16, width: l(from.w, to.w).max(1) as u16, height: l(from.h, to.h).max(1) as u16 }
        };
        let mut shown: VecDeque<Rectangle> = VecDeque::new();
        for i in 0..=STEPS {
            let r = at(i);
            let _ = self.conn.poly_rectangle(self.root, gc, &[r]);
            shown.push_back(r);
            if shown.len() > TRAIL {
                let o = shown.pop_front().unwrap();
                let _ = self.conn.poly_rectangle(self.root, gc, &[o]);
            }
            let _ = self.conn.flush();
            std::thread::sleep(std::time::Duration::from_millis(14));
        }
        for o in shown {
            let _ = self.conn.poly_rectangle(self.root, gc, &[o]);
        }
        let _ = self.conn.free_gc(gc);
        self.flush();
    }

    pub fn bell(&self) {
        let _ = self.conn.bell(0);
        self.flush();
    }
}

// ---- keyboard ----------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Enter,
    Escape,
    Backspace,
    Delete,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    F(u8),
    Insert,
    Other(u32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub sup: bool,
}

impl Mods {
    pub fn from_state(state: u16) -> Mods {
        Mods { shift: state & 1 != 0, ctrl: state & 4 != 0, alt: state & 8 != 0, sup: state & 0x40 != 0 }
    }
    /// The "command" key: Ctrl, or the Super key.
    pub fn cmd(&self) -> bool {
        self.ctrl || self.sup
    }
}

#[derive(Clone, Debug)]
pub struct KeyEvent {
    pub key: Key,
    /// The text the key types, if any.
    pub text: Option<char>,
    pub mods: Mods,
    pub keysym: u32,
}

#[derive(Default)]
pub struct Keymap {
    min: u8,
    per: u8,
    syms: Vec<u32>,
}

impl Keymap {
    pub fn load(conn: &RustConnection) -> Keymap {
        let setup = conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        match conn.get_keyboard_mapping(min, max - min + 1).ok().and_then(|c| c.reply().ok()) {
            Some(r) => Keymap { min, per: r.keysyms_per_keycode, syms: r.keysyms },
            None => Keymap::default(),
        }
    }

    pub fn keysym(&self, code: u8, col: usize) -> u32 {
        if self.per == 0 || code < self.min {
            return 0;
        }
        let i = (code - self.min) as usize * self.per as usize;
        let row = &self.syms[i.min(self.syms.len())..(i + self.per as usize).min(self.syms.len())];
        let s = row.get(col).copied().unwrap_or(0);
        if s == 0 && col == 1 {
            // Single-symbol keys: the shifted form is the upper case.
            let base = row.first().copied().unwrap_or(0);
            if let Some(c) = keysym_char(base) {
                return c.to_uppercase().next().map(|u| u as u32).unwrap_or(base);
            }
            return base;
        }
        s
    }

    /// Keycodes that produce `keysym` (for grabs).
    pub fn keycodes_for(&self, keysym: u32) -> Vec<u8> {
        let mut v = vec![];
        if self.per == 0 {
            return v;
        }
        for (i, chunk) in self.syms.chunks(self.per as usize).enumerate() {
            if chunk.iter().take(2).any(|&s| s == keysym) {
                v.push(self.min + i as u8);
            }
        }
        v
    }

    pub fn translate(&self, code: u8, state: u16) -> KeyEvent {
        let mods = Mods::from_state(state);
        let caps = state & 2 != 0;
        let numlock = state & 0x10 != 0;
        let base = self.keysym(code, 0);
        let mut sym = if mods.shift { self.keysym(code, 1) } else { base };
        // Keypad with NumLock.
        if (0xFF80..=0xFFBD).contains(&self.keysym(code, 1)) && numlock {
            sym = if mods.shift { base } else { self.keysym(code, 1) };
        }
        if caps && !mods.shift {
            if let Some(c) = keysym_char(sym) {
                if c.is_lowercase() {
                    sym = self.keysym(code, 1);
                }
            }
        }
        let key = match sym {
            0xFF0D | 0xFF8D => Key::Enter,
            0xFF1B => Key::Escape,
            0xFF08 => Key::Backspace,
            0xFFFF | 0xFF9F => Key::Delete,
            0xFF09 | 0xFE20 => Key::Tab,
            0xFF51 | 0xFF96 => Key::Left,
            0xFF53 | 0xFF98 => Key::Right,
            0xFF52 | 0xFF97 => Key::Up,
            0xFF54 | 0xFF99 => Key::Down,
            0xFF50 | 0xFF95 => Key::Home,
            0xFF57 | 0xFF9C => Key::End,
            0xFF55 | 0xFF9A => Key::PageUp,
            0xFF56 | 0xFF9B => Key::PageDown,
            0xFF63 | 0xFF9E => Key::Insert,
            0xFFBE..=0xFFD5 => Key::F((sym - 0xFFBE + 1) as u8),
            _ => match keysym_char(sym) {
                Some(c) => Key::Char(c),
                None => Key::Other(sym),
            },
        };
        let text = match key {
            Key::Char(c) if !mods.ctrl && !mods.sup => Some(c),
            _ => None,
        };
        // Shortcuts match on the unshifted letter.
        let key = match key {
            Key::Char(c) if mods.ctrl || mods.sup => Key::Char(keysym_char(base).unwrap_or(c).to_ascii_lowercase()),
            k => k,
        };
        KeyEvent { key, text, mods, keysym: sym }
    }
}

/// The character a keysym types.
pub fn keysym_char(sym: u32) -> Option<char> {
    match sym {
        0x20..=0x7E | 0xA0..=0xFF => char::from_u32(sym),
        0x0100_0000..=0x0110_FFFF => char::from_u32(sym - 0x0100_0000),
        0xFFAA => Some('*'),
        0xFFAB => Some('+'),
        0xFFAD => Some('-'),
        0xFFAE => Some('.'),
        0xFFAF => Some('/'),
        0xFFB0..=0xFFB9 => char::from_u32(sym - 0xFFB0 + '0' as u32),
        0xFFBD => Some('='),
        0x20AC => Some('€'),
        _ => None,
    }
}

/// Wakes a window from another thread (a reader or decoder thread): the
/// window is redrawn soon. Wakes coalesce until the app calls `clear`.
#[derive(Clone)]
pub struct Waker {
    conn: std::sync::Arc<std::sync::Mutex<Option<RustConnection>>>,
    win: Window,
    atom: Atom,
    pending: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Waker {
    pub fn new(win: Window, atom: Atom) -> Waker {
        Waker { conn: Default::default(), win, atom, pending: Default::default() }
    }
    pub fn wake(&self) {
        use std::sync::atomic::Ordering;
        if self.pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let mut g = self.conn.lock().unwrap();
        if g.is_none() {
            *g = x11rb::connect(None).ok().map(|(c, _)| c);
        }
        if let Some(c) = g.as_ref() {
            let ev = ClientMessageEvent::new(32, self.win, self.atom, [0u32; 5]);
            let _ = c.send_event(false, self.win, EventMask::NO_EVENT, ev);
            let _ = c.flush();
        }
    }
    /// Call when handling the wake (before reading the shared state).
    pub fn clear(&self) {
        self.pending.store(false, std::sync::atomic::Ordering::Release);
    }
}
