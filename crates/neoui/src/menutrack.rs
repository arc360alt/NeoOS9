//! Menu tracking: shows a pull-down (and its submenus) in override-redirect
//! windows and follows the mouse until the user chooses or cancels. Used by
//! the menu bar, pop-up buttons and contextual menus.

use platinum::sound::Ui;
use crate::x::{Key, X};
use platinum::menu::{self, MenuItem};
use platinum::{Accent, Canvas, Rect};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

pub struct BarContext<'a> {
    /// Each title's highlight span (x0, x1) in physical root pixels.
    pub titles: &'a [(i32, i32)],
    pub current: usize,
    /// Bottom of the bar (physical).
    pub bar_h: i32,
}

pub struct TrackOpts<'a> {
    /// Top-left of the menu, physical root pixels.
    pub x: i32,
    pub y: i32,
    /// Minimum width (logical).
    pub min_w: i32,
    pub bar: Option<BarContext<'a>>,
    /// Item to highlight first (pop-up menus).
    pub hilite: Option<usize>,
    pub accent: Accent,
    pub scale: i32,
    pub blinks: i64,
    /// The pointer button is still held (menus opened by a press).
    pub held: bool,
    /// Already sticky (re-opened after a title switch in sticky mode).
    pub sticky: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TrackResult {
    /// Index path through submenus.
    Chosen(Vec<usize>),
    Cancelled,
    /// The pointer moved onto another menu-bar title (or arrow keys).
    Switch(usize, bool),
}

struct Level {
    items: Vec<MenuItem>,
    win: Window,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    hilite: Option<usize>,
    canvas: Canvas,
    /// Item whose submenu is open at the next level.
    open_sub: Option<usize>,
}

impl Level {
    fn contains(&self, rx: i32, ry: i32, s: i32) -> Option<(i32, i32)> {
        let (lx, ly) = ((rx - self.x) / s, (ry - self.y) / s);
        if rx >= self.x && ry >= self.y && lx < self.w && ly < self.h {
            Some((lx, ly))
        } else {
            None
        }
    }
}

fn open_level(x: &X, items: Vec<MenuItem>, mut px: i32, mut py: i32, min_w: i32, scale: i32, accent: &Accent, alt_left: Option<i32>) -> Level {
    let (mw, mh) = menu::menu_size(&items);
    let w = mw.max(min_w);
    let h = mh;
    let (sw, sh) = x.screen_size();
    if px + (w + 1) * scale > sw {
        px = match alt_left {
            Some(l) => (l - (w - 2) * scale).max(0),
            None => (sw - (w + 1) * scale).max(0),
        };
    }
    if py + (h + 1) * scale > sh {
        py = (sh - (h + 1) * scale).max(0);
    }
    let win = x.conn.generate_id().unwrap();
    let _ = x.conn.create_window(
        x.depth,
        win,
        x.root,
        px as i16,
        py as i16,
        ((w + 1) * scale) as u16,
        ((h + 1) * scale) as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        x.visual,
        &CreateWindowAux::new().override_redirect(1).save_under(1).event_mask(EventMask::EXPOSURE).background_pixel(x11rb::NONE),
    );
    x.set_atoms(win, x.atoms._NET_WM_WINDOW_TYPE, &[x.atoms._NET_WM_WINDOW_TYPE_DROPDOWN_MENU]);
    let _ = x.conn.map_window(win);
    let mut lv = Level { items, win, x: px, y: py, w, h, hilite: None, canvas: Canvas::new(w + 1, h + 1), open_sub: None };
    // Pre-fill the shadow corners with what's under them is not possible
    // without compositing; leave them as the platinum fill.
    paint_level(x, &mut lv, accent, scale);
    lv
}

fn paint_level(x: &X, lv: &mut Level, accent: &Accent, scale: i32) {
    lv.canvas.clear(platinum::gray(0xD));
    menu::paint_menu(&mut lv.canvas, &lv.items, lv.w, lv.h, lv.hilite, accent, true);
    // The two shadow corners show the menu fill (no compositing): soften
    // them to the desktop-neutral grey rather than leaving black.
    x.put_canvas(lv.win, &lv.canvas, Rect::new(0, 0, lv.w + 1, lv.h + 1), scale);
    x.flush();
}

fn close_level(x: &X, lv: Level) {
    let _ = x.conn.destroy_window(lv.win);
}

fn next_selectable(items: &[MenuItem], from: Option<usize>, dir: i32) -> Option<usize> {
    let n = items.len() as i32;
    if n == 0 {
        return None;
    }
    let mut i = match from {
        Some(i) => i as i32,
        None => {
            if dir > 0 {
                -1
            } else {
                n
            }
        }
    };
    for _ in 0..n {
        i += dir;
        if i < 0 || i >= n {
            return from;
        }
        if items[i as usize].selectable() {
            return Some(i as usize);
        }
    }
    from
}

/// Show `items` and track the mouse. Blocks until done.
fn snd(u: Ui) {
    platinum::sound::ui(u);
}

pub fn track(x: &X, items: &[MenuItem], opts: TrackOpts) -> TrackResult {
    let s = opts.scale.max(1);
    let accent = opts.accent;
    let mut levels: Vec<Level> = vec![open_level(x, items.to_vec(), opts.x, opts.y, opts.min_w, s, &accent, None)];
    if let Some(h) = opts.hilite {
        levels[0].hilite = Some(h);
        paint_level(x, &mut levels[0], &accent, s);
    }
    let grab_win = levels[0].win;
    let mask = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION;
    for _ in 0..50 {
        let ok = x
            .conn
            .grab_pointer(false, grab_win, mask, GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, x11rb::NONE, x11rb::CURRENT_TIME)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.status == GrabStatus::SUCCESS)
            .unwrap_or(false);
        if ok {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = x.conn.grab_keyboard(false, grab_win, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC);
    x.flush();

    let opened = Instant::now();
    snd(Ui::MenuOpen);
    let mut sticky = opts.sticky || !opts.held;
    let mut pressed_in_sticky = false;
    let result;

    // Process a pointer position; returns Some(result) to finish.
    let finish = |levels: Vec<Level>, x: &X| {
        for lv in levels {
            close_level(x, lv);
        }
    };

    'outer: loop {
        x.wait(50);
        let ev = match x.conn.poll_for_event() {
            Ok(Some(e)) => e,
            Ok(None) => continue,
            Err(_) => {
                result = TrackResult::Cancelled;
                break;
            }
        };
        match ev {
            Event::Expose(e) => {
                if let Some(lv) = levels.iter_mut().find(|l| l.win == e.window) {
                    x.put_canvas(lv.win, &lv.canvas, Rect::new(0, 0, lv.w + 1, lv.h + 1), s);
                    x.flush();
                } else if x.replay(e.window, e.x as i32, e.y as i32, e.width as i32, e.height as i32) {
                    x.flush();
                } else {
                    x.pending.borrow_mut().push_back(Event::Expose(e));
                }
            }
            Event::MotionNotify(e) => {
                let (rx, ry) = (e.root_x as i32, e.root_y as i32);
                // Deepest level under the pointer.
                let mut over = None;
                for (li, lv) in levels.iter().enumerate().rev() {
                    if let Some((lx, ly)) = lv.contains(rx, ry, s) {
                        over = Some((li, menu::item_at(&lv.items, lv.w, lx, ly)));
                        break;
                    }
                }
                match over {
                    Some((li, item)) => {
                        // Close deeper levels unless they belong to this item.
                        while levels.len() > li + 1 {
                            let keep = levels[li].open_sub.is_some() && levels[li].open_sub == item;
                            if keep {
                                break;
                            }
                            let lv = levels.pop().unwrap();
                            close_level(x, lv);
                            levels[li].open_sub = None;
                        }
                        let new_h = item.filter(|&i| levels[li].items[i].selectable());
                        if levels[li].hilite != new_h {
                            if new_h.is_some() {
                                snd(Ui::MenuItem);
                            }
                            levels[li].hilite = new_h;
                            paint_level(x, &mut levels[li], &accent, s);
                        }
                        if let Some(i) = new_h {
                            if levels[li].items[i].submenu.is_some() && levels[li].open_sub != Some(i) {
                                let parent = &levels[li];
                                let r = menu::item_rect(&parent.items, parent.w, i);
                                let sub = parent.items[i].submenu.clone().unwrap_or_default();
                                let px = parent.x + (parent.w - 2) * s;
                                let py = parent.y + (r.y - 1) * s;
                                let left = parent.x;
                                levels[li].open_sub = Some(i);
                                let lv = open_level(x, sub, px, py, 0, s, &accent, Some(left));
                                levels.push(lv);
                            }
                        }
                    }
                    None => {
                        if let Some(bar) = &opts.bar {
                            if ry < bar.bar_h {
                                for (ti, &(x0, x1)) in bar.titles.iter().enumerate() {
                                    if rx >= x0 && rx <= x1 && ti != bar.current {
                                        result = TrackResult::Switch(ti, sticky);
                                        break 'outer;
                                    }
                                }
                            }
                        }
                        // Off every menu: drop the deepest highlight, keep
                        // open submenus' parents lit.
                        let last = levels.len() - 1;
                        if levels[last].hilite.is_some() {
                            levels[last].hilite = None;
                            paint_level(x, &mut levels[last], &accent, s);
                        }
                    }
                }
            }
            Event::ButtonPress(e) => {
                let (rx, ry) = (e.root_x as i32, e.root_y as i32);
                let inside = levels.iter().any(|l| l.contains(rx, ry, s).is_some());
                if e.detail >= 4 {
                    continue;
                }
                if inside {
                    pressed_in_sticky = true;
                    continue;
                }
                if let Some(bar) = &opts.bar {
                    if ry < bar.bar_h {
                        for (ti, &(x0, x1)) in bar.titles.iter().enumerate() {
                            if rx >= x0 && rx <= x1 {
                                result = if ti == bar.current { TrackResult::Cancelled } else { TrackResult::Switch(ti, false) };
                                break 'outer;
                            }
                        }
                    }
                }
                result = TrackResult::Cancelled;
                break;
            }
            Event::ButtonRelease(e) => {
                if e.detail >= 4 {
                    continue;
                }
                let (rx, ry) = (e.root_x as i32, e.root_y as i32);
                let mut chosen = None;
                for (li, lv) in levels.iter().enumerate().rev() {
                    if let Some((lx, ly)) = lv.contains(rx, ry, s) {
                        if let Some(i) = menu::item_at(&lv.items, lv.w, lx, ly) {
                            let it = &lv.items[i];
                            if it.selectable() && it.submenu.is_none() {
                                chosen = Some((li, i));
                            }
                        }
                        break;
                    }
                }
                let first_release = !pressed_in_sticky && opts.held;
                if let Some((li, i)) = chosen {
                    if first_release && li == 0 && opts.hilite == Some(i) && opened.elapsed() < Duration::from_millis(400) {
                        // A pop-up opened under the pointer: a quick click
                        // leaves it open instead of re-choosing the item.
                        sticky = true;
                        pressed_in_sticky = true;
                        continue;
                    }
                    if !sticky && opened.elapsed() < Duration::from_millis(120) && opts.held && opts.hilite.is_none() {
                        // A quick click on a title: stay open.
                        sticky = true;
                        continue;
                    }
                    snd(Ui::MenuSelect);
                    // Blink the chosen item.
                    for _ in 0..opts.blinks {
                        levels[li].hilite = None;
                        paint_level(x, &mut levels[li], &accent, s);
                        std::thread::sleep(Duration::from_millis(45));
                        levels[li].hilite = Some(i);
                        paint_level(x, &mut levels[li], &accent, s);
                        std::thread::sleep(Duration::from_millis(45));
                    }
                    let mut path: Vec<usize> = levels[..li].iter().map(|l| l.open_sub.unwrap_or(0)).collect();
                    path.push(i);
                    result = TrackResult::Chosen(path);
                    break;
                }
                let inside = levels.iter().any(|l| l.contains(rx, ry, s).is_some());
                if !sticky {
                    // Released on the title or quickly: the menu stays open.
                    let on_title = opts.bar.as_ref().map(|b| ry < b.bar_h).unwrap_or(false);
                    if on_title || opened.elapsed() < Duration::from_millis(350) || inside {
                        sticky = true;
                        continue;
                    }
                    result = TrackResult::Cancelled;
                    break;
                }
                if pressed_in_sticky && !inside {
                    result = TrackResult::Cancelled;
                    break;
                }
            }
            Event::KeyPress(e) => {
                let ke = x.keymap.borrow().translate(e.detail, u16::from(e.state));
                let last = levels.len() - 1;
                match ke.key {
                    Key::Escape => {
                        result = TrackResult::Cancelled;
                        break;
                    }
                    Key::Up | Key::Down => {
                        let dir = if ke.key == Key::Up { -1 } else { 1 };
                        let lv = &mut levels[last];
                        lv.hilite = next_selectable(&lv.items, lv.hilite, dir);
                        snd(Ui::MenuItem);
                        paint_level(x, lv, &accent, s);
                        sticky = true;
                    }
                    Key::Right => {
                        let lv = &levels[last];
                        if let Some(i) = lv.hilite.filter(|&i| lv.items[i].submenu.is_some()) {
                            let r = menu::item_rect(&lv.items, lv.w, i);
                            let sub = lv.items[i].submenu.clone().unwrap_or_default();
                            let (px, py, left) = (lv.x + (lv.w - 2) * s, lv.y + (r.y - 1) * s, lv.x);
                            levels[last].open_sub = Some(i);
                            let mut nl = open_level(x, sub, px, py, 0, s, &accent, Some(left));
                            nl.hilite = next_selectable(&nl.items, None, 1);
                            paint_level(x, &mut nl, &accent, s);
                            levels.push(nl);
                        } else if let Some(bar) = &opts.bar {
                            result = TrackResult::Switch((bar.current + 1) % bar.titles.len().max(1), true);
                            break;
                        }
                    }
                    Key::Left => {
                        if levels.len() > 1 {
                            let lv = levels.pop().unwrap();
                            close_level(x, lv);
                            let l = levels.len() - 1;
                            levels[l].open_sub = None;
                        } else if let Some(bar) = &opts.bar {
                            let n = bar.titles.len().max(1);
                            result = TrackResult::Switch((bar.current + n - 1) % n, true);
                            break;
                        }
                    }
                    Key::Enter => {
                        let lv = &levels[last];
                        if let Some(i) = lv.hilite {
                            if lv.items[i].submenu.is_none() {
                                snd(Ui::MenuSelect);
                                let mut path: Vec<usize> = levels[..last].iter().map(|l| l.open_sub.unwrap_or(0)).collect();
                                path.push(i);
                                result = TrackResult::Chosen(path);
                                break;
                            }
                        }
                    }
                    Key::Char(c) => {
                        // Type-select by first letter.
                        let lv = &mut levels[last];
                        let lc = c.to_ascii_lowercase();
                        if let Some(i) = lv.items.iter().position(|it| it.selectable() && it.label.to_lowercase().starts_with(lc)) {
                            lv.hilite = Some(i);
                            paint_level(x, lv, &accent, s);
                            sticky = true;
                        }
                    }
                    _ => {}
                }
            }
            Event::KeyRelease(_) => {}
            other => x.pending.borrow_mut().push_back(other),
        }
    }
    finish(levels, x);
    match result {
        TrackResult::Chosen(_) => {}
        TrackResult::Cancelled => snd(Ui::MenuClose),
        TrackResult::Switch(..) => {}
    }
    if !matches!(result, TrackResult::Switch(..)) {
        let _ = x.conn.ungrab_pointer(x11rb::CURRENT_TIME);
    }
    let _ = x.conn.ungrab_keyboard(x11rb::CURRENT_TIME);
    x.flush();
    result
}

/// Resolve an index path to the chosen item.
pub fn item_at_path<'a>(items: &'a [MenuItem], path: &[usize]) -> Option<&'a MenuItem> {
    let (&first, rest) = path.split_first()?;
    let it = items.get(first)?;
    if rest.is_empty() {
        Some(it)
    } else {
        item_at_path(it.submenu.as_deref()?, rest)
    }
}

/// Show a contextual or pop-up menu at a root point; returns the chosen
/// item's id.
pub fn popup(x: &X, items: &[MenuItem], rx: i32, ry: i32, accent: Accent, scale: i32, held: bool) -> Option<String> {
    let opts = TrackOpts { x: rx, y: ry, min_w: 0, bar: None, hilite: None, accent, scale, blinks: 1, held, sticky: true };
    match track(x, items, opts) {
        TrackResult::Chosen(p) => item_at_path(items, &p).map(|i| i.id.clone()),
        _ => None,
    }
}
