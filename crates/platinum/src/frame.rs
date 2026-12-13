//! Platinum window frames, drawn pixel for pixel from the measured
//! reference (Mac OS 8 HIG figure 5-1/5-6). Coordinates are frame-local:
//! (0,0) is the outer border's top-left; W×H excludes the 1 px drop shadow.

use crate::canvas::{gray, Canvas, Color, Rect, BLACK, WHITE};
use crate::font;

pub const LEFT: i32 = 6;
pub const RIGHT: i32 = 6;
pub const TOP: i32 = 22;
pub const BOTTOM: i32 = 6;
pub const SHADOW: i32 = 1;
pub const COLLAPSED_H: i32 = 22;
pub const GROW: i32 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// A document window: title bar, close/zoom/collapse boxes, grow box.
    Document,
    /// A movable modal dialog: title bar without boxes.
    Dialog,
    /// A modal alert: a thick platinum border and no title bar.
    Alert,
    /// A floating utility window: a short title bar.
    Utility,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Margins {
    pub left: i32,
    pub right: i32,
    pub top: i32,
    pub bottom: i32,
}

pub fn margins(style: Style) -> Margins {
    match style {
        Style::Document | Style::Dialog => Margins { left: LEFT, right: RIGHT, top: TOP, bottom: BOTTOM },
        Style::Alert => Margins { left: 5, right: 5, top: 5, bottom: 5 },
        Style::Utility => Margins { left: 4, right: 4, top: 15, bottom: 4 },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    None,
    Client,
    Drag,
    Close,
    Zoom,
    Collapse,
    Grow,
    /// The frame's bottom-right corner, outside the grow box: resizes too.
    Corner,
}

#[derive(Clone, Debug)]
pub struct FrameState<'a> {
    pub style: Style,
    pub w: i32,
    pub h: i32,
    pub active: bool,
    pub collapsed: bool,
    pub has_close: bool,
    pub has_zoom: bool,
    pub has_collapse: bool,
    pub has_grow: bool,
    /// The box under a held mouse button.
    pub pressed: Part,
    pub title: &'a str,
}

/// Total height of the frame as drawn (without shadow).
pub fn frame_height(st: &FrameState) -> i32 {
    if st.collapsed {
        match st.style {
            Style::Utility => 15,
            _ => COLLAPSED_H,
        }
    } else {
        st.h
    }
}

fn close_x() -> i32 {
    4
}
fn zoom_x(w: i32) -> i32 {
    w - 33
}
fn collapse_x(w: i32) -> i32 {
    w - 17
}

fn boxes(st: &FrameState) -> (bool, bool, bool) {
    let doc = matches!(st.style, Style::Document | Style::Utility);
    (doc && st.has_close, st.style == Style::Document && st.has_zoom, st.style == Style::Document && st.has_collapse)
}

/// A 12×12 title-bar box with its white emboss: the measured close box,
/// with the zoom and collapse glyphs over it.
fn paint_box(c: &mut Canvas, bx: i32, by: i32, glyph: Part, pressed: bool) {
    // Outer #888 top/left, #222 inner frame, #FFF emboss right/bottom.
    c.hline(bx, bx + 11, by, gray(8));
    c.vline(bx, by, by + 11, gray(8));
    c.put(bx + 12, by, gray(0xC));
    c.vline(bx + 12, by + 1, by + 12, WHITE);
    c.hline(bx, bx + 11, by + 12, if pressed { WHITE } else { WHITE });
    c.put(bx, by + 12, gray(0xC));
    c.outline_xy(bx + 1, by + 1, bx + 11, by + 11, gray(2));
    // 9×9 interior.
    let ix = bx + 2;
    let iy = by + 2;
    if pressed {
        for j in 0..9 {
            for i in 0..9 {
                let v = 4 + (i + j) / 4;
                c.put(ix + i, iy + j, gray(v as u32));
            }
        }
        c.hline(ix, ix + 8, iy, gray(3));
        c.vline(ix, iy, iy + 8, gray(3));
    } else {
        c.put(ix, iy, WHITE);
        c.hline(ix + 1, ix + 8, iy, gray(0xC));
        c.vline(ix, iy + 1, iy + 8, gray(0xC));
        c.hline(ix + 1, ix + 8, iy + 8, gray(8));
        c.vline(ix + 8, iy + 1, iy + 8, gray(8));
        for j in 0..7 {
            for i in 0..7 {
                let v = 0x9 + (i + j) / 2;
                c.put(ix + 1 + i, iy + 1 + j, gray(v as u32));
            }
        }
    }
    match glyph {
        Part::Zoom => {
            c.vline(bx + 7, by + 2, by + 7, gray(2));
            c.hline(bx + 2, bx + 7, by + 7, gray(2));
        }
        Part::Collapse => {
            c.hline(bx + 1, bx + 11, by + 5, gray(2));
            c.hline(bx + 1, bx + 11, by + 7, gray(2));
        }
        _ => {}
    }
}

/// The measured grow-box cell, (x,y) = its top-left (frame W-21, H-21).
pub fn paint_grow_box(c: &mut Canvas, x: i32, y: i32, active: bool) {
    const GRID: [&str; 15] = [
        "0000000000000000",
        "0fffffffffffffff",
        "0fcccccccccccccc",
        "0fcccccccccccccc",
        "0fcccccccffccccc",
        "0fccccccfc7ccccc",
        "0fcccccfc7cffccc",
        "0fccccfc7cfc7ccc",
        "0fcccfc7cfc7cffc",
        "0fccfc7cfc7cfc7c",
        "0fcca7cfc7cfc7cc",
        "0fccccfc7cfc7ccc",
        "0fcccca7cfc7cccc",
        "0fccccccfc7ccccc",
        "0fcccccca7cccccc",
    ];
    if !active {
        c.fill(Rect::new(x, y, 16, 16), gray(0xD));
        c.hline(x, x + 15, y, gray(5));
        c.vline(x, y, y + 15, gray(5));
        return;
    }
    for (j, row) in GRID.iter().enumerate() {
        for (i, ch) in row.chars().enumerate() {
            let v = ch.to_digit(16).unwrap_or(0xC);
            c.put(x + i as i32, y + j as i32, gray(v));
        }
    }
    c.hline(x + 1, x + 15, y + 15, gray(0xC));
    c.put(x, y + 15, gray(0));
}

fn paint_stripes(c: &mut Canvas, x0: i32, x1: i32, y0: i32, y1: i32) {
    if x1 - x0 < 3 {
        return;
    }
    let mut y = y0;
    while y <= y1 {
        c.hline(x0, x1 - 1, y, WHITE);
        if y + 1 <= y1 {
            c.hline(x0 + 1, x1, y + 1, gray(7));
        }
        y += 2;
    }
}

/// Paint the whole frame onto a canvas of (W+1)×(H+1) (with shadow).
pub fn paint(c: &mut Canvas, st: &FrameState, bg: Color) {
    let w = st.w;
    let h = frame_height(st);
    let act = st.active;
    let border = if act { BLACK } else { gray(5) };
    let fill = if act { gray(0xC) } else { gray(0xD) };
    c.fill(Rect::new(0, 0, w + SHADOW, h + SHADOW), bg);

    if st.style == Style::Alert {
        // Modal dialog frame: black, white, platinum, shade, black.
        c.fill(Rect::new(0, 0, w, h), fill);
        c.outline_xy(0, 0, w - 1, h - 1, border);
        if act {
            c.hline(1, w - 3, 1, WHITE);
            c.vline(1, 1, h - 3, WHITE);
            c.hline(2, w - 2, h - 2, gray(9));
            c.vline(w - 2, 2, h - 2, gray(9));
        }
        c.outline_xy(4, 4, w - 5, h - 5, border);
        c.vline(w, 2, h, border);
        c.hline(2, w, h, border);
        return;
    }

    let m = margins(st.style);
    let title_bottom = m.top - 3; // last title-bar row (19 for documents)
    c.fill(Rect::new(0, 0, w, h), fill);
    c.outline_xy(0, 0, w - 1, h - 1, border);
    if act {
        c.hline(1, w - 3, 1, WHITE);
        c.vline(1, 1, h - 3, WHITE);
        c.vline(w - 2, 2, h - 2, gray(9));
        c.hline(2, w - 2, h - 2, gray(9));
    }
    // Drop shadow.
    c.vline(w, 2, h, border);
    c.hline(2, w, h, border);

    if !st.collapsed {
        // The content well around the client.
        let (wl, wt) = (m.left - 1, m.top - 1);
        let (wr, wb) = (w - m.right, h - m.bottom);
        if act {
            c.hline(wl - 1, wr - 1, wt - 1, gray(9));
            c.vline(wl - 1, wt - 1, wb, gray(9));
            c.vline(wr + 1, wt, wb + 1, WHITE);
            c.hline(wl - 1, wr + 1, wb + 1, WHITE);
        }
        c.outline_xy(wl, wt, wr, wb, border);
    } else if act {
        // Collapsed: the shade row closes the title bar.
        c.hline(2, w - 2, h - 2, gray(9));
    }

    // Title bar contents.
    let (has_close, has_zoom, has_collapse) = boxes(st);
    let small = st.style == Style::Utility;
    let f = if small { font::views() } else { font::system() };
    let baseline = if small { 11 } else { 14 };
    let stripe_y0 = if small { 3 } else { 4 };
    let stripe_y1 = if small { title_bottom - 2 } else { 15 };

    let left_limit = if has_close { if small { 17 } else { 21 } } else { 5 };
    let right_limit = if has_zoom { w - 38 } else if has_collapse { w - 22 } else { w - 6 };
    let avail = (right_limit - left_limit - 10).max(0);
    let title = f.truncate(st.title, avail);
    let ink = f.ink(&title);
    let title_color = if act { BLACK } else { gray(6) };
    let (ink_l, ink_r) = match ink {
        Some((l, r)) => {
            let iw = r - l + 1;
            let ix = (w - 1) / 2 - iw / 2;
            f.draw(c, ix - l, baseline, &title, title_color);
            (ix, ix + iw - 1)
        }
        None => ((w - 1) / 2, (w - 1) / 2),
    };
    if act {
        if ink.is_some() {
            paint_stripes(c, left_limit, ink_l - 5, stripe_y0, stripe_y1);
            paint_stripes(c, ink_r + 5, right_limit, stripe_y0, stripe_y1);
        } else {
            paint_stripes(c, left_limit, right_limit, stripe_y0, stripe_y1);
        }
        if small {
            if has_close {
                paint_small_box(c, 4, 3, st.pressed == Part::Close);
            }
        } else {
            if has_close {
                paint_box(c, close_x(), 4, Part::Close, st.pressed == Part::Close);
            }
            if has_zoom {
                paint_box(c, zoom_x(w), 4, Part::Zoom, st.pressed == Part::Zoom);
            }
            if has_collapse {
                paint_box(c, collapse_x(w), 4, Part::Collapse, st.pressed == Part::Collapse);
            }
        }
    }
    let _ = title_bottom;
}

fn paint_small_box(c: &mut Canvas, bx: i32, by: i32, pressed: bool) {
    c.outline_xy(bx, by, bx + 8, by + 8, gray(2));
    c.fill(Rect::new(bx + 1, by + 1, 7, 7), if pressed { gray(6) } else { gray(0xB) });
    c.hline(bx + 1, bx + 7, by + 1, if pressed { gray(4) } else { WHITE });
    c.vline(bx + 1, by + 1, by + 7, if pressed { gray(4) } else { WHITE });
    c.vline(bx + 9, by + 1, by + 9, WHITE);
    c.hline(bx + 1, bx + 9, by + 9, WHITE);
}

/// Which part of the frame is at (x, y).
pub fn hit(st: &FrameState, x: i32, y: i32) -> Part {
    let w = st.w;
    let h = frame_height(st);
    if x < 0 || y < 0 || x >= w || y >= h {
        return Part::None;
    }
    let m = margins(st.style);
    let (has_close, has_zoom, has_collapse) = boxes(st);
    let in_box = |bx: i32, by: i32, s: i32| x >= bx && x <= bx + s && y >= by && y <= by + s;
    if st.style == Style::Utility {
        if has_close && in_box(4, 3, 9) {
            return Part::Close;
        }
    } else if y < m.top {
        if has_close && in_box(close_x(), 4, 12) {
            return Part::Close;
        }
        if has_zoom && in_box(zoom_x(w), 4, 12) {
            return Part::Zoom;
        }
        if has_collapse && in_box(collapse_x(w), 4, 12) {
            return Part::Collapse;
        }
    }
    if st.collapsed {
        return Part::Drag;
    }
    if st.has_grow && st.style == Style::Document && x >= w - 21 && y >= h - 21 {
        return Part::Grow;
    }
    if st.has_grow && x >= w - 14 && y >= h - 14 {
        return Part::Corner;
    }
    if x >= m.left && x < w - m.right && y >= m.top && y < h - m.bottom {
        return Part::Client;
    }
    if st.style == Style::Alert {
        return Part::None;
    }
    Part::Drag
}
