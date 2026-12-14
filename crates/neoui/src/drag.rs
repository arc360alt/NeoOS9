//! Dragging an image (file icons) across the screen.

use crate::app::{Cx, DragResult};
use crate::x::{Key, X};
use platinum::{Image, Rect};
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

/// The managed client window under a root point, topmost first, using the
/// window manager's stacking list.
pub fn client_at(x: &X, rx: i32, ry: i32, skip: &[Window]) -> Option<Window> {
    let stack = x.get_prop_u32s(x.root, x.atoms._NET_CLIENT_LIST_STACKING, AtomEnum::WINDOW);
    for &w in stack.iter().rev() {
        if skip.contains(&w) {
            continue;
        }
        let Some(attr) = x.conn.get_window_attributes(w).ok().and_then(|c| c.reply().ok()) else { continue };
        if attr.map_state != MapState::VIEWABLE {
            continue;
        }
        let Some(g) = x.conn.get_geometry(w).ok().and_then(|c| c.reply().ok()) else { continue };
        let (ox, oy) = x.root_origin(w);
        if rx >= ox && ry >= oy && rx < ox + g.width as i32 && ry < oy + g.height as i32 {
            return Some(w);
        }
    }
    None
}

pub fn run(cx: &mut Cx, img: &Image, hot_x: i32, hot_y: i32) -> DragResult {
    let x = cx.x.clone();
    let s = cx.scale;
    let win = x.conn.generate_id().unwrap();
    let (rx0, ry0, _) = x.query_pointer();
    let _ = x.conn.create_window(
        x.depth,
        win,
        x.root,
        (rx0 - hot_x * s) as i16,
        (ry0 - hot_y * s) as i16,
        (img.w * s).max(1) as u16,
        (img.h * s).max(1) as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        x.visual,
        &CreateWindowAux::new().override_redirect(1).event_mask(EventMask::EXPOSURE),
    );
    // Shape the window to the image's opaque pixels.
    let mut rects = vec![];
    for y in 0..img.h {
        let mut xs = 0;
        while xs < img.w {
            while xs < img.w && img.px[(y * img.w + xs) as usize] >> 24 < 100 {
                xs += 1;
            }
            let start = xs;
            while xs < img.w && img.px[(y * img.w + xs) as usize] >> 24 >= 100 {
                xs += 1;
            }
            if xs > start {
                rects.push(Rectangle { x: (start * s) as i16, y: (y * s) as i16, width: ((xs - start) * s) as u16, height: ((y + 1) * s - y * s) as u16 });
            }
        }
    }
    let _ = x.conn.shape_rectangles(shape::SO::SET, shape::SK::BOUNDING, ClipOrdering::UNSORTED, win, 0, 0, &rects);
    let _ = x.conn.shape_rectangles(shape::SO::SET, shape::SK::INPUT, ClipOrdering::UNSORTED, win, 0, 0, &[]);
    let _ = x.conn.map_window(win);
    let paint = |x: &X| {
        x.put_image_over(win, img, 0xFF80_8080, s);
        x.flush();
    };
    paint(&x);
    let mask = EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION | EventMask::BUTTON_PRESS;
    for _ in 0..50 {
        let ok = x
            .conn
            .grab_pointer(false, x.root, mask, GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, x11rb::NONE, x11rb::CURRENT_TIME)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.status == GrabStatus::SUCCESS)
            .unwrap_or(false);
        if ok {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = x.conn.grab_keyboard(false, x.root, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC);
    x.flush();
    let mut result = DragResult { root_x: rx0, root_y: ry0, target: None, cancelled: false, copy: false };
    loop {
        x.wait(100);
        let ev = match x.conn.poll_for_event() {
            Ok(Some(e)) => e,
            Ok(None) => continue,
            Err(_) => {
                result.cancelled = true;
                break;
            }
        };
        match ev {
            Event::MotionNotify(e) => {
                let mut e = e;
                while let Ok(Some(n)) = x.conn.poll_for_event() {
                    match n {
                        Event::MotionNotify(m) => e = m,
                        other => x.pending.borrow_mut().push_back(other),
                    }
                }
                let _ = x.conn.configure_window(win, &ConfigureWindowAux::new().x(e.root_x as i32 - hot_x * s).y(e.root_y as i32 - hot_y * s));
                x.flush();
            }
            Event::ButtonRelease(e) => {
                result.root_x = e.root_x as i32;
                result.root_y = e.root_y as i32;
                result.copy = u16::from(e.state) & 8 != 0;
                break;
            }
            Event::KeyPress(e) => {
                let ke = x.keymap.borrow().translate(e.detail, u16::from(e.state));
                if ke.key == Key::Escape {
                    result.cancelled = true;
                    break;
                }
            }
            Event::Expose(e) if e.window == win => paint(&x),
            Event::Expose(e) if x.replay(e.window, e.x as i32, e.y as i32, e.width as i32, e.height as i32) => {}
            other => x.pending.borrow_mut().push_back(other),
        }
    }
    let _ = x.conn.destroy_window(win);
    let _ = x.conn.ungrab_pointer(x11rb::CURRENT_TIME);
    let _ = x.conn.ungrab_keyboard(x11rb::CURRENT_TIME);
    x.flush();
    if !result.cancelled {
        result.target = client_at(&x, result.root_x, result.root_y, &[win]);
    }
    let _ = Rect::default();
    result
}
