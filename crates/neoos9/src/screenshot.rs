//! `neoos9 screenshot [--full]`: the screenshot tool (Super+Shift+S).
//!
//! The screen is frozen and you drag out the part you want (click a window
//! to take just that window, click the desktop for the whole screen; Escape
//! or a right-click cancels). The picture is saved as a PNG in the folder
//! chosen in General Controls (Pictures/Screenshots by default), put on the
//! clipboard, and a notification says where it went.
//!
//! The process stays around afterwards to hand the picture to programs that
//! paste it, until something else is copied.

use platinum::{font, Canvas, Rect, BLACK};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

fn atom(c: &RustConnection, name: &str) -> Atom {
    c.intern_atom(false, name.as_bytes()).ok().and_then(|r| r.reply().ok()).map(|r| r.atom).unwrap_or(0)
}

/// The folder screenshots go in (setting "screenshot-folder").
pub fn folder() -> PathBuf {
    let s = platinum::Settings::load();
    if let Some(f) = s.get("screenshot-folder").filter(|f| !f.is_empty()) {
        let home = platinum::theme::home();
        return match f.strip_prefix("~/") {
            Some(r) => home.join(r),
            None => PathBuf::from(f),
        };
    }
    default_folder()
}

pub fn default_folder() -> PathBuf {
    neoui::xdg::user_dir("Pictures").unwrap_or_else(|| platinum::theme::home().join("Pictures")).join("Screenshots")
}

fn file_name(dir: &std::path::Path) -> PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::localtime_r(&t, &mut tm);
    }
    let base = format!("Screenshot {}-{:02}-{:02} at {:02}.{:02}.{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec);
    let mut p = dir.join(format!("{base}.png"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{base} ({n}).png"));
        n += 1;
    }
    p
}

struct Overlay<'a> {
    c: &'a RustConnection,
    win: Window,
    gc: Gcontext,
    depth: u8,
    /// What's drawn now (to wipe it): the selection and the size label.
    drawn: Vec<Rect>,
}

impl Overlay<'_> {
    fn wipe(&mut self) {
        for r in self.drawn.drain(..) {
            let _ = self.c.clear_area(false, self.win, r.x as i16, r.y as i16, r.w.max(0) as u16, r.h.max(0) as u16);
        }
    }

    fn draw(&mut self, sel: Rect) {
        self.wipe();
        let c = self.c;
        let outline = |r: Rect, color: u32| {
            let _ = c.change_gc(self.gc, &ChangeGCAux::new().foreground(color));
            let _ = c.poly_rectangle(self.win, self.gc, &[Rectangle { x: r.x as i16, y: r.y as i16, width: (r.w - 1).max(0) as u16, height: (r.h - 1).max(0) as u16 }]);
        };
        let outer = sel.inset(-1);
        outline(outer, 0x000000);
        outline(sel, 0xFFFFFF);
        // Thin lines only: wipe just the edges.
        let o = outer;
        self.drawn.extend([Rect::new(o.x, o.y, o.w, 2), Rect::new(o.x, o.bottom() - 2, o.w, 2), Rect::new(o.x, o.y, 2, o.h), Rect::new(o.right() - 2, o.y, 2, o.h)]);
        // The size, in a little yellow tag below the corner.
        let text = format!("{} × {}", sel.w, sel.h);
        let f = font::views();
        let (lw, lh) = (f.width(&text) + 10, 16);
        let mut cv = Canvas::new(lw, lh);
        let all = Rect::new(0, 0, lw, lh);
        cv.fill(all, 0xFFFFC0);
        cv.outline(all, BLACK);
        f.draw(&mut cv, 5, 12, &text, BLACK);
        let (lx, ly) = (sel.right() - lw, sel.bottom() + 4);
        let data: Vec<u8> = cv.px.iter().flat_map(|p| p.to_le_bytes()).collect();
        let _ = c.put_image(ImageFormat::Z_PIXMAP, self.win, self.gc, lw as u16, lh as u16, lx as i16, ly as i16, 0, self.depth, &data);
        self.drawn.push(Rect::new(lx, ly, lw, lh));
        let _ = c.flush();
    }
}

/// The topmost visible window at a point (its frame), not counting `skip`.
fn window_at(c: &RustConnection, root: Window, skip: Window, x: i32, y: i32) -> Option<Rect> {
    let tree = c.query_tree(root).ok()?.reply().ok()?;
    for &w in tree.children.iter().rev() {
        if w == skip {
            continue;
        }
        let Some(a) = c.get_window_attributes(w).ok().and_then(|r| r.reply().ok()) else { continue };
        if a.map_state != MapState::VIEWABLE || a.class != WindowClass::INPUT_OUTPUT {
            continue;
        }
        let Some(g) = c.get_geometry(w).ok().and_then(|r| r.reply().ok()) else { continue };
        let r = Rect::new(g.x as i32, g.y as i32, g.width as i32 + 2 * g.border_width as i32, g.height as i32 + 2 * g.border_width as i32);
        if r.contains(x, y) {
            return Some(r);
        }
    }
    None
}

/// Let the user pick a region of the frozen screen in `pix`.
fn select(c: &RustConnection, scr: &Screen, pix: Pixmap) -> Option<Rect> {
    let root = scr.root;
    let (sw, sh) = (scr.width_in_pixels, scr.height_in_pixels);
    let win = c.generate_id().ok()?;
    let mask = EventMask::EXPOSURE | EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION | EventMask::KEY_PRESS;
    c.create_window(scr.root_depth, win, root, 0, 0, sw, sh, 0, WindowClass::INPUT_OUTPUT, scr.root_visual, &CreateWindowAux::new().override_redirect(1).background_pixmap(pix).event_mask(mask)).ok()?;
    // A crosshair pointer.
    let cfont = c.generate_id().ok()?;
    let _ = c.open_font(cfont, b"cursor");
    let cursor = c.generate_id().ok()?;
    let _ = c.create_glyph_cursor(cursor, cfont, cfont, 34, 35, 0, 0, 0, 0xFFFF, 0xFFFF, 0xFFFF);
    let _ = c.change_window_attributes(win, &ChangeWindowAttributesAux::new().cursor(cursor));
    let _ = c.map_window(win);
    let _ = c.flush();
    // The keys that started us may still be held (the window manager's grab).
    let mut grabbed = false;
    for _ in 0..40 {
        let kb = c.grab_keyboard(true, win, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC).ok().and_then(|r| r.reply().ok()).map(|r| r.status == GrabStatus::SUCCESS).unwrap_or(false);
        let ptr = kb
            && c.grab_pointer(false, win, EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION, GrabMode::ASYNC, GrabMode::ASYNC, win, cursor, x11rb::CURRENT_TIME)
                .ok()
                .and_then(|r| r.reply().ok())
                .map(|r| r.status == GrabStatus::SUCCESS)
                .unwrap_or(false);
        if ptr {
            grabbed = true;
            break;
        }
        let _ = c.ungrab_keyboard(x11rb::CURRENT_TIME);
        std::thread::sleep(Duration::from_millis(50));
    }
    if !grabbed {
        eprintln!("neoos9 screenshot: cannot grab the pointer and keyboard");
        let _ = c.destroy_window(win);
        return None;
    }
    let gc = c.generate_id().ok()?;
    let _ = c.create_gc(gc, win, &CreateGCAux::new().graphics_exposures(0));
    let mut ov = Overlay { c, win, gc, depth: scr.root_depth, drawn: vec![] };
    let esc = {
        let setup = c.setup();
        let km = c.get_keyboard_mapping(setup.min_keycode, setup.max_keycode - setup.min_keycode + 1).ok().and_then(|r| r.reply().ok());
        let mut codes = vec![];
        if let Some(km) = km {
            let per = km.keysyms_per_keycode as usize;
            for (i, ks) in km.keysyms.chunks(per.max(1)).enumerate() {
                if ks.contains(&0xFF1B) {
                    codes.push(setup.min_keycode + i as u8);
                }
            }
        }
        codes
    };
    let mut start: Option<(i32, i32)> = None;
    let mut sel = None;
    let result = loop {
        let Ok(ev) = c.wait_for_event() else { break None };
        match ev {
            Event::KeyPress(k) if esc.contains(&k.detail) => break None,
            Event::ButtonPress(b) if b.detail == 1 => start = Some((b.root_x as i32, b.root_y as i32)),
            Event::ButtonPress(b) if b.detail == 3 => break None,
            Event::MotionNotify(m) => {
                if let Some((x0, y0)) = start {
                    let (x1, y1) = (m.root_x as i32, m.root_y as i32);
                    let r = Rect::new(x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs());
                    if r.w > 0 || r.h > 0 {
                        ov.draw(r);
                        sel = Some(r);
                    }
                }
            }
            Event::ButtonRelease(b) if b.detail == 1 => {
                let Some((x0, y0)) = start else { continue };
                let (x1, y1) = (b.root_x as i32, b.root_y as i32);
                if (x1 - x0).abs() < 4 && (y1 - y0).abs() < 4 {
                    // A click: that window (or the whole screen).
                    break Some(window_at(c, root, win, x1, y1).unwrap_or(Rect::new(0, 0, sw as i32, sh as i32)));
                }
                break sel;
            }
            _ => {}
        }
    };
    let _ = c.ungrab_pointer(x11rb::CURRENT_TIME);
    let _ = c.ungrab_keyboard(x11rb::CURRENT_TIME);
    let _ = c.destroy_window(win);
    let _ = c.free_cursor(cursor);
    let _ = c.flush();
    result.map(|r| r.intersect(&Rect::new(0, 0, sw as i32, sh as i32))).filter(|r| r.w > 0 && r.h > 0)
}

/// The picture in `r` of `pix`, as PNG.
fn encode(c: &RustConnection, pix: Pixmap, r: Rect) -> Option<Vec<u8>> {
    let img = c.get_image(ImageFormat::Z_PIXMAP, pix, r.x as i16, r.y as i16, r.w as u16, r.h as u16, !0).ok()?.reply().ok()?;
    let n = (r.w * r.h) as usize;
    let bpp = if img.data.len() >= n * 4 { 4 } else { 3 };
    let stride = img.data.len() / r.h as usize;
    let mut rgb = Vec::with_capacity(n * 3);
    for y in 0..r.h as usize {
        let row = &img.data[y * stride..];
        for x in 0..r.w as usize {
            let p = &row[x * bpp..x * bpp + 3];
            rgb.extend_from_slice(&[p[2], p[1], p[0]]);
        }
    }
    let mut out = vec![];
    {
        let mut e = png::Encoder::new(&mut out, r.w as u32, r.h as u32);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        let mut w = e.write_header().ok()?;
        w.write_image_data(&rgb).ok()?;
    }
    Some(out)
}

/// Tell the user (through the notification server); clicking the
/// notification opens the picture, "Show in Folder" opens its folder.
fn notify(path: &std::path::Path, copied: bool, open: Arc<AtomicBool>) {
    let Ok(conn) = zbus::blocking::Connection::session() else {
        open.store(false, Ordering::Release);
        return;
    };
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let dir = path.parent().map(|d| d.to_path_buf()).unwrap_or_default();
    let home = platinum::theme::home();
    let shown_dir = match dir.strip_prefix(&home) {
        Ok(r) => format!("~/{}", r.display()),
        Err(_) => dir.display().to_string(),
    };
    let body = if copied { format!("“{name}” was saved in {shown_dir} and copied to the clipboard.") } else { format!("“{name}” was saved in {shown_dir}.") };
    let mut hints = std::collections::HashMap::new();
    let p = path.to_string_lossy().to_string();
    hints.insert("image-path", zbus::zvariant::Value::from(p.as_str()));
    hints.insert("desktop-entry", zbus::zvariant::Value::from("neoos9-screenshot"));
    let actions = vec!["default", "Open", "folder", "Show in Folder"];
    let r = conn.call_method(Some("org.freedesktop.Notifications"), "/org/freedesktop/Notifications", Some("org.freedesktop.Notifications"), "Notify", &("Screenshot", 0u32, "", "Screenshot Taken", body.as_str(), actions, hints, -1i32));
    let Some(id) = r.ok().and_then(|m| m.body().deserialize::<u32>().ok()) else {
        open.store(false, Ordering::Release);
        return;
    };
    let path = path.to_path_buf();
    std::thread::spawn(move || {
        let rule = "type='signal',interface='org.freedesktop.Notifications'";
        let Ok(rule) = zbus::MatchRule::try_from(rule) else { return };
        let Ok(it) = zbus::blocking::MessageIterator::for_match_rule(rule, &conn, Some(16)) else { return };
        let exe = neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "neoos9".into());
        for m in it.flatten() {
            let member = m.header().member().map(|m| m.to_string()).unwrap_or_default();
            if member == "ActionInvoked" {
                if let Ok((i, key)) = m.body().deserialize::<(u32, String)>() {
                    if i == id {
                        let target = if key == "folder" { dir.clone() } else { path.clone() };
                        let _ = neoui::xdg::spawn(&[exe.clone(), "open".into(), target.to_string_lossy().to_string()], None);
                    }
                }
            } else if member == "NotificationClosed" {
                if let Ok((i, _)) = m.body().deserialize::<(u32, u32)>() {
                    if i == id {
                        break;
                    }
                }
            }
        }
        open.store(false, Ordering::Release);
    });
}

/// Own the clipboard with the PNG and answer paste requests until something
/// else is copied (and the notification is gone).
fn serve_clipboard(c: &RustConnection, root: Window, png: Vec<u8>, note_open: Arc<AtomicBool>) {
    let (clipboard, targets, image, incr, multiple, timestamp) = (atom(c, "CLIPBOARD"), atom(c, "TARGETS"), atom(c, "image/png"), atom(c, "INCR"), atom(c, "MULTIPLE"), atom(c, "TIMESTAMP"));
    let Ok(win) = c.generate_id() else { return };
    if c.create_window(0, win, root, -1, -1, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new()).is_err() {
        return;
    }
    let _ = c.set_selection_owner(win, clipboard, x11rb::CURRENT_TIME);
    let owner = c.get_selection_owner(clipboard).ok().and_then(|r| r.reply().ok()).map(|r| r.owner);
    if owner != Some(win) {
        return;
    }
    let _ = c.flush();
    // Big pictures go in pieces (INCR): (requestor, property, offset).
    let chunk = (c.maximum_request_bytes() / 2).clamp(4096, 1 << 20);
    let mut transfers: Vec<(Window, Atom, usize)> = vec![];
    let mut owned = true;
    loop {
        if !owned && transfers.is_empty() && !note_open.load(Ordering::Acquire) {
            break;
        }
        let ev = match c.poll_for_event() {
            Ok(Some(e)) => e,
            Ok(None) => {
                std::thread::sleep(Duration::from_millis(30));
                continue;
            }
            Err(_) => break,
        };
        match ev {
            Event::SelectionClear(e) if e.selection == clipboard => owned = false,
            Event::SelectionRequest(e) => {
                let prop = if e.property == 0 { e.target } else { e.property };
                let mut ok = true;
                if e.target == targets {
                    let _ = c.change_property32(PropMode::REPLACE, e.requestor, prop, AtomEnum::ATOM, &[targets, image, timestamp]);
                } else if e.target == image {
                    if png.len() <= chunk {
                        let _ = c.change_property8(PropMode::REPLACE, e.requestor, prop, image, &png);
                    } else {
                        let _ = c.change_window_attributes(e.requestor, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE));
                        let _ = c.change_property32(PropMode::REPLACE, e.requestor, prop, incr, &[png.len() as u32]);
                        transfers.push((e.requestor, prop, 0));
                    }
                } else if e.target == timestamp {
                    let _ = c.change_property32(PropMode::REPLACE, e.requestor, prop, AtomEnum::INTEGER, &[0]);
                } else {
                    let _ = multiple;
                    ok = false;
                }
                let ev = SelectionNotifyEvent { response_type: SELECTION_NOTIFY_EVENT, sequence: 0, time: e.time, requestor: e.requestor, selection: e.selection, target: e.target, property: if ok { prop } else { 0 } };
                let _ = c.send_event(false, e.requestor, EventMask::NO_EVENT, ev);
                let _ = c.flush();
            }
            Event::PropertyNotify(e) if e.state == Property::DELETE => {
                if let Some(i) = transfers.iter().position(|t| t.0 == e.window && t.1 == e.atom) {
                    let (w, p, off) = transfers[i];
                    let end = (off + chunk).min(png.len());
                    let _ = c.change_property8(PropMode::REPLACE, w, p, image, &png[off..end]);
                    if off >= png.len() {
                        // That was the empty piece that ends it.
                        transfers.remove(i);
                    } else {
                        transfers[i].2 = end;
                    }
                    let _ = c.flush();
                }
            }
            _ => {}
        }
    }
}

pub fn run(args: Vec<String>) {
    let full = args.iter().any(|a| a == "--full");
    let Ok((c, n)) = x11rb::connect(None) else {
        eprintln!("neoos9 screenshot: cannot open the display");
        std::process::exit(1);
    };
    let scr = c.setup().roots[n].clone();
    let (sw, sh) = (scr.width_in_pixels, scr.height_in_pixels);
    // Freeze the screen as it is now.
    let pix = c.generate_id().unwrap();
    let _ = c.create_pixmap(scr.root_depth, pix, scr.root, sw, sh);
    let gc = c.generate_id().unwrap();
    let _ = c.create_gc(gc, pix, &CreateGCAux::new().subwindow_mode(SubwindowMode::INCLUDE_INFERIORS).graphics_exposures(0));
    let _ = c.copy_area(scr.root, pix, gc, 0, 0, 0, 0, sw, sh);
    let _ = c.sync();
    let r = if full { Some(Rect::new(0, 0, sw as i32, sh as i32)) } else { select(&c, &scr, pix) };
    let Some(r) = r else { return };
    let Some(png) = encode(&c, pix, r) else {
        eprintln!("neoos9 screenshot: cannot read the screen");
        std::process::exit(1);
    };
    let _ = c.free_pixmap(pix);
    let dir = folder();
    let _ = std::fs::create_dir_all(&dir);
    let path = file_name(&dir);
    let saved = std::fs::write(&path, &png);
    if let Err(e) = &saved {
        eprintln!("neoos9 screenshot: cannot save {}: {e}", path.display());
        if let Ok(conn) = zbus::blocking::Connection::session() {
            let msg = format!("It couldn't be saved in {}: {e}", dir.display());
            let _ = conn.call_method(Some("org.freedesktop.Notifications"), "/org/freedesktop/Notifications", Some("org.freedesktop.Notifications"), "Notify", &("Screenshot", 0u32, "dialog-error", "Screenshot Not Saved", msg.as_str(), Vec::<&str>::new(), std::collections::HashMap::<&str, zbus::zvariant::Value>::new(), -1i32));
        }
    }
    platinum::theme::play_sound("screenshot");
    let open = Arc::new(AtomicBool::new(saved.is_ok()));
    if saved.is_ok() {
        notify(&path, true, open.clone());
    }
    serve_clipboard(&c, scr.root, png, open);
}
