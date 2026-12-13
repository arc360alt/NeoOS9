//! Platinum controls, painted to the measured HIG figures. These are pure
//! painters plus geometry/hit helpers; the toolkit wires up the input.

use crate::canvas::{gray, Canvas, Color, Rect, BLACK, WHITE};
use crate::font;
use crate::theme::Accent;

pub const BUTTON_H: i32 = 20;
pub const BUTTON_RING: i32 = 3;
pub const BUTTON_MIN_W: i32 = 58;
pub const CHECK_SIZE: i32 = 12;
pub const CHECK_LABEL_X: i32 = 17;
pub const CHECK_BASELINE: i32 = 9;
pub const SB: i32 = 16;
pub const TAB_H: i32 = 21;
pub const EDIT_H: i32 = 22;
pub const POPUP_H: i32 = 20;
pub const PROGRESS_H: i32 = 12;
pub const SLIDER_H: i32 = 23;
pub const SLIDER_THUMB_W: i32 = 15;
pub const LIST_ROW_H: i32 = 16;

fn hexgray(ch: char) -> Option<Color> {
    ch.to_digit(16).map(gray)
}

// ---- push buttons (HIG figure 3-2) ---------------------------------------

struct Nine {
    left: usize,
    right: usize,
    rows: &'static [&'static str],
}

const BUTTON_STD: Nine = Nine {
    left: 8,
    right: 8,
    rows: &[
        "..2000000000002..", ".0bdddddddddddb0.", "2bffffffffffffdb2", "0dffdddddddddda70", "0dfddddddddddda70", "0dfddddddddddda70",
        "0dfddddddddddda70", "0dfddddddddddda70", "0dfddddddddddda70", "0dfddddddddddda70", "0dfddddddddddda70", "0dfddddddddddda70",
        "0dfddddddddddda70", "0dfddddddddddda70", "0dfddddddddddda70", "0dfddddddddddda70", "0dfddddddddddaa70", "2bdaaaaaaaaaaa772",
        ".0b7777777777770.", "..2000000000002..",
    ],
};
const BUTTON_STD_PRESSED: Nine = Nine {
    left: 8,
    right: 8,
    rows: &[
        "..2000000000002..", ".044444444444440.", "24455555555555672", "04556666666666780", "04566666666666780", "04566666666666780",
        "04566666666666780", "04566666666666780", "04566666666666780", "04566666666666780", "04566666666666780", "04566666666666780",
        "04566666666666780", "04566666666666780", "04566666666666780", "04566666666666780", "04566666666667780", "24677777777777882",
        ".078888888888880.", "..2000000000002..",
    ],
};
const BUTTON_DEFAULT: Nine = Nine {
    left: 11,
    right: 11,
    rows: &[
        "...20000000000000002...", "..0ddddddddddddddddc0..", ".0ddaaaaaaaaaaaaaaaab0.", "2dda720000000000027aa82", "0da70bdddddddddddb07a70",
        "0da2bffffffffffffdb2a70", "0da0dffdddddddddda70a70", "0da0dfddddddddddda70a70", "0da0dfddddddddddda70a70", "0da0dfddddddddddda70a70",
        "0da0dfddddddddddda70a70", "0da0dfddddddddddda70a70", "0da0dfddddddddddda70a70", "0da0dfddddddddddda70a70", "0da0dfddddddddddda70a70",
        "0da0dfddddddddddda70a70", "0da0dfddddddddddda70a70", "0da0dfddddddddddda70a70", "0da0dfddddddddddda70a70", "0da0dfddddddddddaa70a70",
        "0da2bdaaaaaaaaaaa772a70", "0da70b77777777777707a70", "2caa720000000000027a872", ".0baaaaaaaaaaaaaaaa870.", "..0877777777777777770..",
        "...20000000000000002...",
    ],
};
const BUTTON_DEFAULT_PRESSED: Nine = Nine {
    left: 11,
    right: 11,
    rows: &[
        "...20000000000000002...", "..0ddddddddddddddddc0..", ".0ddaaaaaaaaaaaaaaaab0.", "2dda720000000000027aa82", "0da70444444444444407a70",
        "0da24455555555555672a70", "0da04556666666666780a70", "0da04566666666666780a70", "0da04566666666666780a70", "0da04566666666666780a70",
        "0da04566666666666780a70", "0da04566666666666780a70", "0da04566666666666780a70", "0da04566666666666780a70", "0da04566666666666780a70",
        "0da04566666666666780a70", "0da04566666666666780a70", "0da04566666666666780a70", "0da04566666666666780a70", "0da04566666666667780a70",
        "0da24677777777777882a70", "0da70788888888888807a70", "2caa720000000000027a872", ".0baaaaaaaaaaaaaaaa870.", "..0877777777777777770..",
        "...20000000000000002...",
    ],
};

fn paint_nine(c: &mut Canvas, x: i32, y: i32, w: i32, s: &Nine, disabled: bool) {
    let w = w.max((s.left + s.right + 1) as i32);
    for (j, row) in s.rows.iter().enumerate() {
        let row = row.as_bytes();
        for i in 0..w {
            let k = if (i as usize) < s.left {
                i as usize
            } else if i >= w - s.right as i32 {
                s.left + 1 + (i - (w - s.right as i32)) as usize
            } else {
                s.left
            };
            let ch = row[k] as char;
            if let Some(mut col) = hexgray(ch) {
                if disabled {
                    // Disabled: black lines go grey.
                    if col == BLACK || col == gray(2) {
                        col = gray(8);
                    }
                }
                c.put(x + i, y + j as i32, col);
            }
        }
    }
}

/// A push button with its top-left at (x, y), 20 px tall. A default button
/// also gets its 3 px ring outside that box.
pub fn button(c: &mut Canvas, r: Rect, label: &str, default: bool, pressed: bool, enabled: bool) {
    let pressed = pressed && enabled;
    if default {
        let s = if pressed { &BUTTON_DEFAULT_PRESSED } else { &BUTTON_DEFAULT };
        paint_nine(c, r.x - BUTTON_RING, r.y - BUTTON_RING, r.w + 2 * BUTTON_RING, s, !enabled);
    } else {
        let s = if pressed { &BUTTON_STD_PRESSED } else { &BUTTON_STD };
        paint_nine(c, r.x, r.y, r.w, s, !enabled);
    }
    let f = font::system();
    let col = if pressed {
        WHITE
    } else if enabled {
        BLACK
    } else {
        gray(8)
    };
    let iw = f.ink_width(label);
    let l = f.ink(label).map(|x| x.0).unwrap_or(0);
    f.draw(c, r.x + (r.w - iw) / 2 - l, r.y + 13, label, col);
}

/// Width a push button needs for its label.
pub fn button_width(label: &str) -> i32 {
    (font::system().ink_width(label) + 24).max(BUTTON_MIN_W)
}

/// A square bevel button face (toolbars, calculator keys).
pub fn bevel_button(c: &mut Canvas, r: Rect, pressed: bool) {
    let (x, y, x1, y1) = (r.x, r.y, r.right() - 1, r.bottom() - 1);
    if !pressed {
        c.fill_xy(x + 2, y + 2, x1 - 2, y1 - 2, gray(0xC));
        c.hline(x, x1 - 1, y, gray(8));
        c.vline(x, y, y1 - 1, gray(8));
        c.hline(x + 1, x1, y1, gray(4));
        c.vline(x1, y + 1, y1, gray(4));
        c.put(x1, y, gray(7));
        c.put(x, y1, gray(7));
        c.hline(x + 1, x1 - 2, y + 1, WHITE);
        c.vline(x + 1, y + 1, y1 - 2, WHITE);
        c.hline(x + 2, x1 - 1, y1 - 1, gray(9));
        c.vline(x1 - 1, y + 2, y1 - 1, gray(9));
        c.put(x1 - 1, y + 1, gray(0xC));
        c.put(x + 1, y1 - 1, gray(0xC));
    } else {
        c.fill_xy(x + 2, y + 2, x1 - 2, y1 - 2, gray(8));
        c.hline(x, x1 - 1, y, gray(2));
        c.vline(x, y, y1 - 1, gray(2));
        c.hline(x + 1, x1, y1, gray(6));
        c.vline(x1, y + 1, y1, gray(6));
        c.put(x1, y, gray(5));
        c.put(x, y1, gray(5));
        c.hline(x + 1, x1 - 2, y + 1, gray(5));
        c.vline(x + 1, y + 1, y1 - 2, gray(5));
        c.hline(x + 2, x1 - 1, y1 - 1, gray(0xA));
        c.vline(x1 - 1, y + 2, y1 - 1, gray(0xA));
        c.put(x1 - 1, y + 1, gray(8));
        c.put(x + 1, y1 - 1, gray(8));
    }
}

/// Bevel button with a centred label.
pub fn bevel_button_label(c: &mut Canvas, r: Rect, label: &str, pressed: bool, enabled: bool) {
    bevel_button(c, r, pressed && enabled);
    let f = font::system();
    let col = if !enabled {
        gray(8)
    } else if pressed {
        WHITE
    } else {
        BLACK
    };
    f.draw_centered(c, r.x + r.w / 2, r.y + r.h / 2 + 5, label, col);
}

// ---- checkboxes and radio buttons ---------------------------------------

const CHECK_OFF: [&str; 12] = [
    "KKKKKKKKKKKK", "KWWWWWWWWWdK", "KWdddddddd8K", "KWdddddddd8K", "KWdddddddd8K", "KWdddddddd8K", "KWdddddddd8K", "KWdddddddd8K",
    "KWdddddddd8K", "KWdddddddd8K", "Kd888888888K", "KKKKKKKKKKKK",
];
const CHECK_ON: [&str; 12] = [
    "KKKKKKKKKKKK..", "KWWWWWWWWWdKK.", "KWddddddddKK7a", "KWdddddddKKKa.", "KWddddddKK5K..", "KWKKdddKK77K..", "KWdKKdKK7a8K..",
    "KWdaKKK7ad8K..", "KWddaK7add8K..", "KWddd7addd8K..", "Kd888888888K..", "KKKKKKKKKKKK..",
];

fn grey_char(ch: char) -> Color {
    match ch {
        'K' => BLACK,
        'W' => WHITE,
        '3' => gray(3),
        '5' => gray(5),
        '6' => gray(6),
        '7' => gray(7),
        '8' => gray(8),
        '9' => gray(9),
        'a' | 'A' => gray(0xA),
        'B' => gray(0xB),
        'C' => gray(0xC),
        'E' => gray(0xE),
        _ => gray(0xD),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Check {
    Off,
    On,
    Mixed,
}

pub fn checkbox(c: &mut Canvas, x: i32, y: i32, value: Check, pressed: bool, enabled: bool, label: &str) {
    let rows: &[&str] = if value == Check::On { &CHECK_ON } else { &CHECK_OFF };
    for (j, row) in rows.iter().enumerate() {
        for (i, ch) in row.chars().enumerate() {
            if ch == '.' {
                continue;
            }
            let bevel_hi = ch == 'W';
            let bevel_lo = ch == '8' && (j == 10 || i == 10);
            let face = ch == 'd';
            let mut v = grey_char(ch);
            if pressed && enabled {
                v = if bevel_hi {
                    gray(5)
                } else if face {
                    gray(7)
                } else if bevel_lo {
                    gray(9)
                } else {
                    v
                };
            } else if !enabled {
                v = if ch == 'K' { gray(8) } else { gray(0xD) };
            }
            c.put(x + i as i32, y + j as i32, v);
        }
    }
    if value == Check::Mixed {
        c.fill_xy(x + 2, y + 5, x + 9, y + 6, if enabled { BLACK } else { gray(8) });
    }
    if !label.is_empty() {
        font::system().draw(c, x + CHECK_LABEL_X, y + CHECK_BASELINE + 1, label, if enabled { BLACK } else { gray(8) });
    }
}

const RADIO_OFF: [&str; 12] = [
    "....5KK5....", "..K6   C5K..", ".KC EWWW 9K.", ".6 EWWEE C5.", "5 EWWEE  C95", "K WWEE  CC9K", "K WEE  CCB9K", "5CWE  CCBB95",
    ".6   CCBB95.", ".K9CCCBB99K.", "..K699995K..", "....5KK5....",
];
const RADIO_ON: [&str; 12] = [
    "....3KK3....", "..3K56665K..", ".35688899AK.", ".K68KKKKAA5.", "358KKKKKKAC5", "K68KKKKKKCCK", "K68KKKKKKC K", "369KKKKKK W5",
    ".39AKKKK W5.", ".3AAACC WWK.", "..35CC W5K..", "....5KK5....",
];

pub fn radio(c: &mut Canvas, x: i32, y: i32, on: bool, pressed: bool, enabled: bool, label: &str) {
    let rows = if on { &RADIO_ON } else { &RADIO_OFF };
    for (j, row) in rows.iter().enumerate() {
        for (i, ch) in row.chars().enumerate() {
            if ch == '.' {
                continue;
            }
            let mut v = grey_char(ch);
            if pressed && enabled {
                v = 0xFF00_0000 | ((v >> 1) & 0x7F_7F7F) | 0x20_2020;
            } else if !enabled {
                v = if matches!(ch, 'K' | '3' | '5' | '6') { gray(8) } else { gray(0xD) };
            }
            c.put(x + i as i32, y + j as i32, v);
        }
    }
    if !label.is_empty() {
        font::system().draw(c, x + CHECK_LABEL_X, y + CHECK_BASELINE + 1, label, if enabled { BLACK } else { gray(8) });
    }
}

// ---- slider (figures 2-17, 2-18) -----------------------------------------

const SLIDER_THUMB: [&str; 17] = [
    ".KKKKKKKKKKKKK.", "KLMMMMMMMMMMMNK", "KMNNNNNNNNNNNPK", "KMNNLNLNLNNNNPK", "KMNNMDMDMDNNNPK", "KMNNMDMDMDNNNPK", "KMNNMDMDMDNNNPK",
    "KMNNMDMDMDNNNPK", "KMNNMDMDMDNNNPK", "KMNNNDNDNDNNNPK", "KMNNNDNDNDNNNPK", ".KPNNNNNNNNNPK.", "..KPNNNNNNNPK..", "...KPNNNNNPK...",
    "....KPNNNPK....", ".....KPPPK.....", "......KKK......",
];

pub fn slider_thumb_x(x: i32, w: i32, steps: i32, value: i32) -> i32 {
    let span = w - 2 - SLIDER_THUMB_W;
    if steps < 2 {
        return x + 1;
    }
    x + 1 + span * value / (steps - 1)
}

pub fn slider_value_at(x: i32, w: i32, steps: i32, px: i32) -> i32 {
    if steps < 2 {
        return 0;
    }
    let span = (w - 2 - SLIDER_THUMB_W).max(1);
    let rel = px - (x + 1 + SLIDER_THUMB_W / 2);
    let v = (rel * (steps - 1) + span / 2).div_euclid(span);
    v.clamp(0, steps - 1)
}

pub fn slider(c: &mut Canvas, x: i32, y: i32, w: i32, steps: i32, value: i32, enabled: bool, ac: &Accent, ticks: bool) {
    let (l, r, t) = (x, x + w - 1, y + 3);
    let dark = if enabled { gray(2) } else { gray(8) };
    c.hline(l + 1, r - 2, t, gray(0xA));
    c.hline(l, l + 2, t + 1, gray(0xA));
    c.hline(l + 3, r - 2, t + 1, dark);
    c.put(r - 1, t + 1, gray(0xA));
    for k in 2..=4 {
        c.put(l, t + k, gray(0xA));
        c.hline(l + 1, l + 2, t + k, dark);
        c.hline(l + 3, r - 2, t + k, gray(0xA));
        c.put(r - 1, t + k, dark);
        c.put(r, t + k, WHITE);
    }
    c.hline(l + 1, l + 2, t + 5, WHITE);
    c.hline(l + 3, r - 2, t + 5, dark);
    c.hline(r - 1, r, t + 5, WHITE);
    c.hline(l + 3, r - 1, t + 6, WHITE);
    c.hline(l + 3, r - 1, t + 7, WHITE);
    if ticks && steps <= 64 {
        for i in 0..steps {
            let tx = slider_thumb_x(x, w, steps, i) + SLIDER_THUMB_W / 2;
            c.vline(tx, y + 19, y + 22, if enabled { BLACK } else { gray(8) });
        }
    }
    let tx = slider_thumb_x(x, w, steps, value);
    for (j, row) in SLIDER_THUMB.iter().enumerate() {
        for (i, ch) in row.chars().enumerate() {
            let v = match ch {
                'K' => {
                    if enabled {
                        BLACK
                    } else {
                        gray(8)
                    }
                }
                'L' => {
                    if enabled {
                        ac.light
                    } else {
                        gray(0xE)
                    }
                }
                'M' => {
                    if enabled {
                        ac.body
                    } else {
                        gray(0xD)
                    }
                }
                'N' => {
                    if enabled {
                        ac.dark
                    } else {
                        gray(0xC)
                    }
                }
                'P' => {
                    if enabled {
                        ac.shadow
                    } else {
                        gray(0xA)
                    }
                }
                'D' => {
                    if enabled {
                        let d = ac.deep;
                        0xFF00_0000 | ((((d >> 16) & 0xFF) * 5 / 8) << 16) | ((((d >> 8) & 0xFF) * 5 / 8) << 8) | ((d & 0xFF) * 5 / 8)
                    } else {
                        gray(9)
                    }
                }
                _ => continue,
            };
            c.put(tx + i as i32, y + j as i32, v);
        }
    }
}

// ---- edit text frame, focus ring, group box -------------------------------

pub fn edit_frame(c: &mut Canvas, r: Rect) {
    let (x0, y0, x1, y1) = (r.x, r.y, r.right() - 1, r.bottom() - 1);
    c.hline(x0 - 1, x1, y0 - 1, gray(8));
    c.vline(x0 - 1, y0 - 1, y1, gray(8));
    c.hline(x0, x1 + 1, y1 + 1, WHITE);
    c.vline(x1 + 1, y0, y1 + 1, WHITE);
    c.outline_xy(x0, y0, x1, y1, BLACK);
    c.fill_xy(x0 + 1, y0 + 1, x1 - 1, y1 - 1, WHITE);
}

pub fn focus_ring(c: &mut Canvas, r: Rect, ac: &Accent, bg: Color) {
    let (x0, y0, x1, y1) = (r.x, r.y, r.right() - 1, r.bottom() - 1);
    for k in 1..=2 {
        c.outline_xy(x0 - k, y0 - k, x1 + k, y1 + k, ac.dark);
    }
    c.put(x0 - 2, y0 - 2, bg);
    c.put(x1 + 2, y0 - 2, bg);
    c.put(x0 - 2, y1 + 2, bg);
    c.put(x1 + 2, y1 + 2, bg);
}

pub fn group_box(c: &mut Canvas, r: Rect, title: &str, bg: Color) {
    let (x0, y0, x1, y1) = (r.x, r.y, r.right() - 1, r.bottom() - 1);
    c.outline_xy(x0 + 1, y0 + 1, x1 + 1, y1 + 1, WHITE);
    c.outline_xy(x0, y0, x1, y1, gray(8));
    if title.is_empty() {
        return;
    }
    let f = font::system();
    let ink_x = x0 + 13;
    let iw = f.ink_width(title);
    for x in ink_x - 4..=ink_x + iw + 3 {
        c.put(x, y0, bg);
        c.put(x, y0 + 1, bg);
    }
    f.draw_ink_at(c, ink_x, y0 + 4, title, BLACK);
}

/// A recessed separator line.
pub fn separator(c: &mut Canvas, x0: i32, x1: i32, y: i32) {
    c.hline(x0, x1, y, gray(8));
    c.hline(x0, x1, y + 1, WHITE);
}

/// A raised platinum panel (placards, headers).
pub fn raised(c: &mut Canvas, r: Rect, face: Color) {
    c.fill(r, face);
    c.hline(r.x, r.right() - 2, r.y, WHITE);
    c.vline(r.x, r.y, r.bottom() - 2, WHITE);
    c.hline(r.x + 1, r.right() - 1, r.bottom() - 1, gray(0xA));
    c.vline(r.right() - 1, r.y + 1, r.bottom() - 1, gray(0xA));
}

/// A recessed well (list boxes, image wells).
pub fn sunken(c: &mut Canvas, r: Rect, face: Color) {
    c.fill(r, face);
    c.hline(r.x, r.right() - 1, r.y, gray(8));
    c.vline(r.x, r.y, r.bottom() - 1, gray(8));
    c.hline(r.x + 1, r.right() - 1, r.bottom() - 1, WHITE);
    c.vline(r.right() - 1, r.y + 1, r.bottom() - 1, WHITE);
}

// ---- progress bar (figure 2-45) --------------------------------------------

pub fn progress(c: &mut Canvas, x: i32, y: i32, w: i32, fraction: f32, ac: &Accent) {
    let x1 = x + w - 1;
    let y1 = y + PROGRESS_H - 1;
    let inner = w - 2;
    let fill = ((fraction.clamp(0.0, 1.0) * inner as f32) + 0.5) as i32;
    c.hline(x - 1, x1, y - 1, gray(0xB));
    c.vline(x - 1, y - 1, y1, gray(0xB));
    c.hline(x, x1 + 1, y1 + 1, WHITE);
    c.vline(x1 + 1, y, y1 + 1, WHITE);
    c.outline_xy(x, y, x1, y1, BLACK);
    let profile = [ac.shadow, ac.dark, ac.body, ac.light, ac.grip_hi, ac.light, ac.body, ac.dark, ac.shadow, ac.deep];
    for i in 0..fill {
        for (r, &v) in profile.iter().enumerate() {
            c.put(x + 1 + i, y + 1 + r as i32, if i == 0 { ac.dark } else { v });
        }
    }
    if fill >= inner {
        return;
    }
    let mut wx = x + 1 + fill;
    if fill > 0 {
        c.vline(wx, y + 1, y1 - 1, BLACK);
        wx += 1;
    }
    if wx > x1 - 1 {
        return;
    }
    c.fill_xy(wx, y + 1, x1 - 1, y1 - 1, gray(0xC));
    c.hline(wx, x1 - 1, y + 1, gray(9));
    c.hline(wx, x1 - 1, y1 - 1, gray(0xD));
    c.vline(x1 - 1, y + 2, y1 - 1, gray(0xD));
    c.vline(wx, y + 1, y1 - 1, gray(6));
}

/// Indeterminate (barber-pole) progress bar; `phase` advances the stripes.
pub fn progress_indeterminate(c: &mut Canvas, x: i32, y: i32, w: i32, phase: i32, ac: &Accent) {
    progress(c, x, y, w, 1.0, ac);
    for i in 0..w - 2 {
        for r in 0..10 {
            if ((i + r + phase) / 6) % 2 == 0 {
                let p = c.get(x + 1 + i, y + 1 + r);
                c.put(x + 1 + i, y + 1 + r, crate::canvas::mix(p, WHITE, 150));
            }
        }
    }
}

// ---- scroll bars ----------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SbPart {
    None,
    Dec,
    Inc,
    PageDec,
    PageInc,
    Thumb,
}

/// Scroll bar geometry along its axis. Arrows at both ends (Mac OS 8
/// default); the thumb is proportional when smart scrolling is on.
#[derive(Clone, Copy, Debug)]
pub struct ScrollGeom {
    pub len: i32,
    pub track0: i32,
    pub track1: i32, // exclusive
    pub thumb0: i32,
    pub thumb_len: i32,
    pub enabled: bool,
}

pub fn scroll_geom(len: i32, value: i32, max: i32, page: i32, proportional: bool) -> ScrollGeom {
    let track0 = 15; // separator line after the dec arrow
    let track1 = len - 15; // separator before the inc arrow (exclusive end + 1 line)
    let enabled = max > 0 && track1 - track0 > 18;
    let avail = track1 - track0 + 1;
    let mut tl = 16;
    if proportional && enabled {
        let total = max + page;
        tl = ((avail as i64 * page as i64) / total.max(1) as i64) as i32;
        tl = tl.clamp(16, avail);
    }
    let travel = (avail - tl).max(0);
    let thumb0 = if enabled { track0 + (travel as i64 * value.clamp(0, max) as i64 / max.max(1) as i64) as i32 } else { track0 };
    ScrollGeom { len, track0, track1, thumb0, thumb_len: tl, enabled }
}

impl ScrollGeom {
    pub fn hit(&self, a: i32) -> SbPart {
        if a < 0 || a >= self.len {
            return SbPart::None;
        }
        if a < 15 {
            return SbPart::Dec;
        }
        if a >= self.len - 15 {
            return SbPart::Inc;
        }
        if !self.enabled {
            return SbPart::None;
        }
        if a < self.thumb0 {
            SbPart::PageDec
        } else if a < self.thumb0 + self.thumb_len {
            SbPart::Thumb
        } else {
            SbPart::PageInc
        }
    }
    /// Value for a thumb whose leading line is at `a`.
    pub fn value_for(&self, a: i32, max: i32) -> i32 {
        let travel = (self.track1 - self.track0 + 1 - self.thumb_len).max(1);
        let rel = (a - self.track0).clamp(0, travel);
        ((rel as i64 * max as i64 + travel as i64 / 2) / travel as i64) as i32
    }
}

struct Sb<'a> {
    c: &'a mut Canvas,
    x: i32,
    y: i32,
    vertical: bool,
}
impl Sb<'_> {
    fn p(&mut self, a: i32, b: i32, col: Color) {
        if self.vertical {
            self.c.put(self.x + b, self.y + a, col);
        } else {
            self.c.put(self.x + a, self.y + b, col);
        }
    }
    fn run(&mut self, a0: i32, a1: i32, b: i32, col: Color) {
        for a in a0..=a1 {
            self.p(a, b, col);
        }
    }
    fn col(&mut self, a: i32, b0: i32, b1: i32, col: Color) {
        for b in b0..=b1 {
            self.p(a, b, col);
        }
    }
}

/// Paint a scroll bar in `r` (16 px across, sharing border lines with its
/// neighbours). `pressed` is the part under a held mouse button.
pub fn scrollbar(c: &mut Canvas, r: Rect, vertical: bool, g: &ScrollGeom, pressed: SbPart, active: bool, ac: &Accent) {
    let len = g.len;
    let mut s = Sb { c, x: r.x, y: r.y, vertical };
    // Borders.
    s.run(0, len - 1, 0, BLACK);
    s.run(0, len - 1, 15, BLACK);
    s.col(0, 0, 15, BLACK);
    s.col(len - 1, 0, 15, BLACK);
    if !active {
        // Inactive windows show an empty frame.
        for a in 1..len - 1 {
            s.col(a, 1, 14, gray(0xE));
        }
        return;
    }
    // Arrow boxes.
    let arrow_box = |s: &mut Sb, a0: i32, dir: i32, down: bool| {
        // a0..a0+13 interior along, 1..14 across.
        let (hi, lo, face) = if down { (gray(5), gray(9), gray(7)) } else { (WHITE, gray(0xA), gray(0xD)) };
        for a in a0..a0 + 14 {
            s.col(a, 1, 14, face);
        }
        s.col(a0, 1, 13, hi);
        s.run(a0, a0 + 12, 1, hi);
        s.col(a0 + 13, 2, 14, lo);
        s.run(a0 + 1, a0 + 13, 14, lo);
        // Triangle: 4 along, 7 across, pointing toward `dir`.
        let col = if g.enabled { BLACK } else { gray(8) };
        let mid = 7;
        for k in 0..4 {
            let a = if dir < 0 { a0 + 5 + k } else { a0 + 8 - k };
            s.col(a, mid - k, mid + k + 1 - 1 + if k > 0 { 0 } else { 0 }, col);
        }
    };
    arrow_box(&mut s, 1, -1, pressed == SbPart::Dec && g.enabled);
    s.col(15, 1, 14, BLACK);
    arrow_box(&mut s, len - 15, 1, pressed == SbPart::Inc && g.enabled);
    s.col(len - 16, 1, 14, BLACK);
    // Track.
    let (t0, t1) = (16, len - 17);
    if !g.enabled {
        for a in t0..=t1 {
            s.col(a, 1, 14, gray(0xE));
        }
        return;
    }
    let track_col = |b: i32| match b {
        1 => gray(7),
        2 => gray(8),
        3..=11 => gray(0xA),
        12 | 13 => gray(0xB),
        _ => gray(0xC),
    };
    for a in t0..=t1 {
        for b in 1..=14 {
            s.p(a, b, track_col(b));
        }
    }
    // Shadow columns after the leading separator and after the thumb.
    let shadow = |s: &mut Sb, a: i32| {
        if a <= t1 {
            s.col(a, 1, 14, gray(7));
        }
        if a + 1 <= t1 {
            s.col(a + 1, 2, 13, gray(8));
        }
    };
    shadow(&mut s, t0);
    // Thumb: black lines at both ends, accent body.
    let th0 = g.thumb0;
    let th1 = g.thumb0 + g.thumb_len - 1;
    let th1 = th1.min(len - 16);
    s.col(th0, 1, 14, BLACK);
    s.col(th1, 1, 14, BLACK);
    let (light, body, dark, gshadow, ghi) =
        if pressed == SbPart::Thumb { (ac.body, ac.dark, ac.shadow, ac.deep, ac.light) } else { (ac.light, ac.body, ac.dark, ac.shadow, ac.grip_hi) };
    for a in th0 + 1..th1 {
        for b in 1..=14 {
            let first = a == th0 + 1;
            let last = a == th1 - 1;
            let col = if b == 1 {
                if first {
                    ac.corner
                } else if last {
                    dark
                } else {
                    light
                }
            } else if b == 14 {
                if first {
                    body
                } else {
                    dark
                }
            } else if first {
                light
            } else if last {
                dark
            } else {
                body
            };
            s.p(a, b, col);
        }
    }
    // Grip: four ridges centred.
    let mid = (th0 + th1) / 2;
    if th1 - th0 > 12 {
        for k in 0..4 {
            let a = mid - 4 + k * 2;
            s.col(a, 4, 10, light);
            s.p(a, 3, ghi);
            s.col(a + 1, 4, 11, gshadow);
        }
    }
    if th1 + 1 <= t1 {
        shadow(&mut s, th1 + 1);
    }
}

// ---- tabs (figure 2-30) ----------------------------------------------------

struct TabEdge {
    dx: i32,
    px: &'static str,
}
const fn te(dx: i32, px: &'static str) -> TabEdge {
    TabEdge { dx, px }
}
const FRONT_LEFT: [TabEdge; 21] = [
    te(10, "1"), te(8, "1KB"), te(7, "1BC"), te(6, "1BCW"), te(6, "KCW"), te(5, "1BW"), te(5, "KCW"), te(5, "KCW"), te(4, "1BW"), te(4, "KCW"),
    te(4, "KCW"), te(3, "1BW"), te(3, "KCW"), te(3, "KCW"), te(2, "1BW"), te(2, "KCW"), te(2, "KCW"), te(1, "1BW"), te(1, "KCW"), te(1, "KCW"),
    te(0, "1BW"),
];
const BACK_LEFT: [TabEdge; 21] = [
    te(10, "1"), te(8, "1KA"), te(7, "1AC"), te(6, "1ADW"), te(6, "KCW"), te(5, "1AW"), te(5, "KCW"), te(5, "KCW"), te(4, "1AW"), te(4, "KCW"),
    te(4, "KCW"), te(3, "1AW"), te(3, "KCW"), te(3, "KCW"), te(2, "1AW"), te(2, "KCW"), te(2, "KCW"), te(1, "1AW"), te(1, "KCW"), te(1, "KCW"),
    te(0, "1AW"),
];
const FRONT_RIGHT: [TabEdge; 21] = [
    te(-10, ""), te(-10, "BKK"), te(-9, "D8K"), te(-8, "B43"), te(-8, "D8K"), te(-7, "B43"), te(-7, "D8K"), te(-7, "D8K"), te(-6, "B43"), te(-6, "D8K"),
    te(-6, "D8K"), te(-5, "B43"), te(-5, "C8K"), te(-5, "D8K"), te(-4, "B43"), te(-4, "C8K"), te(-4, "D8K"), te(-3, "B43"), te(-3, "D8K"), te(-3, "E8K"),
    te(-2, "B4K"),
];
const BACK_RIGHT: [TabEdge; 21] = [
    te(-10, ""), te(-10, "AKK"), te(-9, "D8K"), te(-8, "B43"), te(-8, "C8K"), te(-7, "B43"), te(-7, "C8K"), te(-7, "CAK"), te(-6, "B43"), te(-6, "C8K"),
    te(-6, "CAK"), te(-5, "B43"), te(-5, "C8K"), te(-5, "CAK"), te(-4, "B43"), te(-4, "C8K"), te(-4, "CAK"), te(-3, "B43"), te(-3, "C8K"), te(-3, "CAK"),
    te(-2, "B4K"),
];

fn tab_color(ch: char) -> Color {
    match ch {
        '1' => gray(2),
        'K' => BLACK,
        'A' => gray(0xA),
        'B' => gray(0xB),
        'C' => gray(0xC),
        'D' => gray(0xD),
        'E' => gray(0xE),
        '8' => gray(8),
        '4' => gray(4),
        '3' => gray(3),
        _ => WHITE,
    }
}

/// Returns (bottom-left x, top line x0, top line x1) of tab i.
fn tab_geometry(x0: i32, labels: &[&str], i: usize) -> (i32, i32, i32) {
    let f = font::system();
    let mut left = x0 + 4 + 11;
    let (mut tx0, mut tx1) = (0, 0);
    for l in labels.iter().take(i + 1) {
        let ink = f.ink_width(l);
        tx0 = left;
        tx1 = left + 7 + ink + 8 - 1;
        left = tx1 + 21;
    }
    (tx0 - 11, tx0, tx1)
}

fn paint_tab(c: &mut Canvas, x0: i32, y0: i32, labels: &[&str], i: usize, front: bool, last: bool) {
    let (bl, tx0, tx1) = tab_geometry(x0, labels, i);
    let br = tx1 + 10;
    let fill = if front { gray(0xE) } else { gray(0xC) };
    let left = if front { &FRONT_LEFT } else { &BACK_LEFT };
    let right = if front { &FRONT_RIGHT } else { &BACK_RIGHT };
    for r in 0..TAB_H as usize {
        let y = y0 + r as i32;
        let lx = bl + left[r].dx;
        let rx = br + right[r].dx;
        let l_end = lx + left[r].px.len() as i32;
        let inside = match r {
            1 => gray(0xC),
            2 => WHITE,
            _ => fill,
        };
        if r == 0 {
            c.hline(tx0, tx1, y, BLACK);
        } else {
            c.hline(l_end, rx - 1, y, inside);
        }
        for (k, ch) in left[r].px.chars().enumerate() {
            c.put(lx + k as i32, y, tab_color(ch));
        }
        for (k, ch) in right[r].px.chars().enumerate() {
            c.put(rx + k as i32, y, tab_color(ch));
        }
        if !front && last && r >= 7 && r % 3 == 1 {
            c.put(lx + 2, y, gray(0xE));
        }
    }
    font::system().draw_ink_at(c, tx0 + 7, y0 + 15, labels[i], BLACK);
}

/// Tabs on top of a raised pane occupying `r` (tabs included).
pub fn tabs(c: &mut Canvas, r: Rect, labels: &[&str], selected: usize) {
    let (x0, y0, x1, y1) = (r.x, r.y, r.right() - 1, r.bottom() - 1);
    let py = y0 + TAB_H;
    c.fill_xy(x0 + 1, py + 1, x1 - 1, y1 - 1, gray(0xE));
    c.outline_xy(x0, py, x1, y1, BLACK);
    c.hline(x0 + 1, x1 - 1, py + 1, gray(0xC));
    c.vline(x0 + 1, py + 1, y1 - 1, gray(0xC));
    c.hline(x0 + 2, x1 - 3, py + 2, WHITE);
    c.vline(x0 + 2, py + 2, y1 - 3, WHITE);
    c.hline(x0 + 2, x1 - 1, y1 - 1, gray(9));
    c.vline(x1 - 1, py + 2, y1 - 1, gray(9));
    let n = labels.len();
    for i in (0..n).rev() {
        if i != selected {
            paint_tab(c, x0, y0, labels, i, false, i == n - 1);
        }
    }
    if selected >= n {
        return;
    }
    paint_tab(c, x0, y0, labels, selected, true, selected == n - 1);
    let (bl, _tx0, tx1) = tab_geometry(x0, labels, selected);
    let br = tx1 + 10;
    c.put(bl, py, BLACK);
    c.put(bl + 1, py, gray(0xC));
    c.put(bl + 2, py, WHITE);
    c.hline(bl + 3, br - 2, py, gray(0xE));
    c.put(br - 1, py, gray(8));
    c.put(br, py, BLACK);
    c.hline(bl + 2, br - 2, py + 1, gray(0xE));
    c.hline(bl + 1, br - 1, py + 2, gray(0xE));
}

pub fn tabs_hit(r: Rect, labels: &[&str], x: i32, y: i32) -> Option<usize> {
    if y < r.y || y >= r.y + TAB_H {
        return None;
    }
    let row = (y - r.y) as usize;
    for i in 0..labels.len() {
        let (bl, _tx0, tx1) = tab_geometry(r.x, labels, i);
        if x >= bl + FRONT_LEFT[row].dx && x <= tx1 + 10 + FRONT_RIGHT[row].dx + 2 {
            return Some(i);
        }
    }
    None
}

/// The pane rectangle under the tabs.
pub fn tabs_pane(r: Rect) -> Rect {
    Rect::new(r.x + 3, r.y + TAB_H + 3, r.w - 6, r.h - TAB_H - 6)
}

// ---- pop-up menu button ------------------------------------------------------

pub fn popup_button(c: &mut Canvas, r: Rect, text: &str, pressed: bool, enabled: bool) {
    let s = if pressed && enabled { &BUTTON_STD_PRESSED } else { &BUTTON_STD };
    paint_nine(c, r.x, r.y, r.w, s, !enabled);
    let col = if !enabled {
        gray(8)
    } else if pressed {
        WHITE
    } else {
        BLACK
    };
    let f = font::system();
    let arrow_x = r.right() - 21;
    let t = f.truncate(text, arrow_x - r.x - 10);
    f.draw(c, r.x + 7, r.y + 13, &t, col);
    // Divider and the up/down arrows.
    c.vline(arrow_x, r.y + 3, r.bottom() - 4, if pressed { gray(4) } else { gray(9) });
    c.vline(arrow_x + 1, r.y + 3, r.bottom() - 4, if pressed { gray(7) } else { WHITE });
    let cx = arrow_x + 10;
    let cy = r.y + r.h / 2;
    for k in 0..4 {
        c.hline(cx - k, cx + k, cy - 5 + k, col);
        c.hline(cx - k, cx + k, cy + 4 - k, col);
    }
}

// ---- little arrows and disclosure triangles -----------------------------------

pub fn little_arrows(c: &mut Canvas, x: i32, y: i32, pressed_up: bool, pressed_down: bool, enabled: bool) {
    let h = 11;
    for (i, pressed) in [(0, pressed_up), (1, pressed_down)] {
        let by = y + i * (h + 1);
        bevel_button(c, Rect::new(x, by, 13, h + 1), pressed && enabled);
        let col = if !enabled {
            gray(8)
        } else if pressed {
            WHITE
        } else {
            BLACK
        };
        let cx = x + 6;
        for k in 0..3 {
            if i == 0 {
                c.hline(cx - k, cx + k, by + 4 + k, col);
            } else {
                c.hline(cx - k, cx + k, by + 7 - k, col);
            }
        }
    }
}

/// Disclosure triangle: 7×7-ish, accent-filled with a black outline.
pub fn disclosure(c: &mut Canvas, x: i32, y: i32, open: bool, ac: &Accent) {
    if open {
        // Pointing down: rows widening from the top.
        for k in 0..6 {
            let x0 = x + k / 1 - 0;
            let _ = x0;
        }
        for j in 0..6 {
            let x0 = x + j;
            let x1 = x + 10 - j;
            if x1 < x0 {
                break;
            }
            c.hline(x0, x1, y + 2 + j, if j == 0 { BLACK } else { ac.body });
            c.put(x0, y + 2 + j, BLACK);
            c.put(x1, y + 2 + j, BLACK);
        }
        c.put(x + 5, y + 7, BLACK);
    } else {
        for j in 0..6 {
            let y0 = y + j;
            let y1 = y + 10 - j;
            if y1 < y0 {
                break;
            }
            c.vline(x + 2 + j, y0, y1, if j == 0 { BLACK } else { ac.body });
            c.put(x + 2 + j, y0, BLACK);
            c.put(x + 2 + j, y1, BLACK);
        }
        c.put(x + 7, y + 5, BLACK);
    }
}

/// The Platinum window background used inside dialogs and panels.
pub const DIALOG_BG: Color = gray(0xD);
/// List and field backgrounds.
pub const FIELD_BG: Color = WHITE;
