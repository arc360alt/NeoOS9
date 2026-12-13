//! Platinum menus: the menu model shared by the menu bar, pop-up buttons and
//! contextual menus, and their measured drawing (HIG chapter 4).

use crate::canvas::{gray, Canvas, Color, Image, Rect, BLACK, WHITE};
use crate::font;
use crate::theme::Accent;

pub const BAR_H: i32 = 20;

/// The menu bar's measurements for its size setting (small, medium, large).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BarDims {
    pub h: i32,
    pub icon: i32,
    /// Padding either side of a title.
    pub pad: i32,
    large: u8,
}

pub const BAR_SIZES: &[(&str, &str)] = &[("small", "Small"), ("medium", "Medium"), ("large", "Large")];

pub fn bar_dims(size: &str) -> BarDims {
    match size {
        "medium" => BarDims { h: 28, icon: 22, pad: 13, large: 1 },
        "large" => BarDims { h: 40, icon: 32, pad: 20, large: 2 },
        _ => BarDims { h: BAR_H, icon: 16, pad: 10, large: 0 },
    }
}

/// The bar's size from settings.
pub fn bar_dims_for(s: &crate::Settings) -> BarDims {
    bar_dims(s.str_or("menubar-size", "small"))
}

impl BarDims {
    /// The font for titles and the clock.
    pub fn font(&self) -> &'static font::Font {
        match self.large {
            1 => font::sized(font::Face::SansBold, 15),
            2 => font::sized(font::Face::System, 24),
            _ => font::system(),
        }
    }
    pub fn baseline(&self) -> i32 {
        (self.h + self.font().cap) / 2
    }
}
pub const ITEM_H: i32 = 16;
pub const ICON_ITEM_H: i32 = 18;
pub const SEP_H: i32 = 6;

#[derive(Clone, Debug, Default)]
pub struct MenuItem {
    pub id: String,
    pub label: String,
    /// "N", "shift+N", "alt+N"; drawn as ⌘ plus modifiers.
    pub shortcut: String,
    pub enabled: bool,
    pub checked: bool,
    pub separator: bool,
    pub icon: Option<Image>,
    pub submenu: Option<Vec<MenuItem>>,
    /// Draw the label in bold (e.g. section headers).
    pub bold: bool,
}

impl MenuItem {
    pub fn new(id: &str, label: &str) -> MenuItem {
        MenuItem { id: id.into(), label: label.into(), enabled: true, ..Default::default() }
    }
    pub fn key(mut self, k: &str) -> Self {
        self.shortcut = k.into();
        self
    }
    pub fn enabled(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }
    pub fn checked(mut self, c: bool) -> Self {
        self.checked = c;
        self
    }
    pub fn icon(mut self, i: Option<Image>) -> Self {
        self.icon = i;
        self
    }
    pub fn sub(mut self, items: Vec<MenuItem>) -> Self {
        self.submenu = Some(items);
        self
    }
    pub fn sep() -> MenuItem {
        MenuItem { separator: true, ..Default::default() }
    }
    pub fn disabled(label: &str) -> MenuItem {
        MenuItem { label: label.into(), enabled: false, ..Default::default() }
    }
    pub fn selectable(&self) -> bool {
        !self.separator && self.enabled
    }
}

#[derive(Clone, Debug, Default)]
pub struct Menu {
    pub title: String,
    /// A title drawn as an icon (the NeoOS menu).
    pub title_icon: Option<Image>,
    pub items: Vec<MenuItem>,
    pub enabled: bool,
}

impl Menu {
    pub fn new(title: &str, items: Vec<MenuItem>) -> Menu {
        Menu { title: title.into(), title_icon: None, items, enabled: true }
    }
}

/// Parse a shortcut into (shift, alt, ctrl-extra, key).
pub fn parse_shortcut(s: &str) -> (bool, bool, String) {
    let mut shift = false;
    let mut alt = false;
    let mut key = String::new();
    for part in s.split('+') {
        match part.to_ascii_lowercase().as_str() {
            "shift" => shift = true,
            "alt" | "option" => alt = true,
            _ => key = part.to_string(),
        }
    }
    (shift, alt, key)
}

pub fn has_icons(items: &[MenuItem]) -> bool {
    items.iter().any(|i| i.icon.is_some())
}

pub fn item_height(items: &[MenuItem], i: &MenuItem) -> i32 {
    if i.separator {
        SEP_H
    } else if has_icons(items) {
        ICON_ITEM_H
    } else {
        ITEM_H
    }
}

fn text_x(items: &[MenuItem]) -> i32 {
    if has_icons(items) {
        38
    } else {
        18
    }
}

/// Width and height of a pull-down menu (without its shadow).
pub fn menu_size(items: &[MenuItem]) -> (i32, i32) {
    let f = font::system();
    let tx = text_x(items);
    let mut w = 0;
    let mut short_w = 0;
    let mut sub = false;
    for it in items {
        if it.separator {
            continue;
        }
        let lw = if it.bold { f.width_bold(&it.label) } else { f.width(&it.label) };
        w = w.max(lw);
        if !it.shortcut.is_empty() {
            let (s, a, k) = parse_shortcut(&it.shortcut);
            let mods = (s as i32 + a as i32) * 11;
            short_w = short_w.max(mods + 11 + f.width(&k).max(8));
        }
        if it.submenu.is_some() {
            sub = true;
        }
    }
    let mut width = tx + w + 12;
    if short_w > 0 {
        width += short_w + 18;
    }
    if sub {
        width += 18;
    }
    let width = width.max(80);
    let h = 2 + items.iter().map(|i| item_height(items, i)).sum::<i32>();
    (width, h)
}

/// Rectangle of item `idx` in menu-local coordinates.
pub fn item_rect(items: &[MenuItem], w: i32, idx: usize) -> Rect {
    let mut y = 1;
    for (i, it) in items.iter().enumerate() {
        let h = item_height(items, it);
        if i == idx {
            return Rect::new(1, y, w - 2, h);
        }
        y += h;
    }
    Rect::new(0, 0, 0, 0)
}

/// Index of the item at (x, y), menu-local.
pub fn item_at(items: &[MenuItem], w: i32, x: i32, y: i32) -> Option<usize> {
    if x < 1 || x >= w - 1 {
        return None;
    }
    let mut top = 1;
    for (i, it) in items.iter().enumerate() {
        let h = item_height(items, it);
        if y >= top && y < top + h {
            return Some(i);
        }
        top += h;
    }
    None
}

/// The ⌘ glyph (9×9), from figure 4-1.
pub fn paint_cmd(c: &mut Canvas, x: i32, y: i32, col: Color) {
    const G: [&str; 9] = [".##...##.", "#..#.#..#", "#..#.#..#", ".#######.", "...#.#...", ".#######.", "#..#.#..#", "#..#.#..#", ".##...##."];
    paint_bits(c, x, y, &G, col);
}

/// The ⇧ glyph (9×9).
pub fn paint_shift(c: &mut Canvas, x: i32, y: i32, col: Color) {
    const G: [&str; 9] = ["....#....", "...#.#...", "..#...#..", ".#.....#.", "###...###", "..#...#..", "..#...#..", "..#...#..", "..#####.."];
    paint_bits(c, x, y, &G, col);
}

/// The ⌥ glyph (9×9).
pub fn paint_option(c: &mut Canvas, x: i32, y: i32, col: Color) {
    const G: [&str; 9] = [".........", ".........", "###..####", "..#......", "...#.....", "....#....", ".....####", ".........", "........."];
    paint_bits(c, x, y, &G, col);
}

/// Checkmark (9×8), bottom row on the baseline.
pub fn paint_check(c: &mut Canvas, x: i32, baseline: i32, col: Color) {
    const G: [&str; 8] = ["........#", ".......##", "......##.", ".....##..", "#...##...", "##.##....", ".###.....", "..#......"];
    paint_bits(c, x, baseline - 7, &G, col);
}

pub fn paint_bits(c: &mut Canvas, x: i32, y: i32, rows: &[&str], col: Color) {
    for (j, r) in rows.iter().enumerate() {
        for (i, ch) in r.chars().enumerate() {
            if ch == '#' {
                c.put(x + i as i32, y + j as i32, col);
            }
        }
    }
}

/// Solid triangle pointing right, 6×11 (submenu arrow).
pub fn paint_submenu_arrow(c: &mut Canvas, x: i32, y: i32, col: Color) {
    for (j, w) in [1, 2, 3, 4, 5, 6, 5, 4, 3, 2, 1].iter().enumerate() {
        c.hline(x, x + w - 1, y + j as i32, col);
    }
}

/// Paint a pull-down menu at the canvas origin. `w`,`h` from `menu_size`;
/// the canvas should be (w+1)×(h+1) for the shadow.
pub fn paint_menu(c: &mut Canvas, items: &[MenuItem], w: i32, h: i32, hilite: Option<usize>, accent: &Accent, top_border: bool) {
    let f = font::system();
    c.fill(Rect::new(0, 0, w, h), gray(0xD));
    // Border, highlight and shade.
    c.outline_xy(0, 0, w - 1, h - 1, BLACK);
    if !top_border {
        // Hanging from the menu bar: its top border is the bar's line.
    }
    c.hline(1, w - 3, 1, WHITE);
    c.vline(1, 1, h - 3, WHITE);
    c.vline(w - 2, 2, h - 2, gray(9));
    c.hline(2, w - 2, h - 2, gray(9));
    c.put(1, h - 2, gray(0xD));
    // Shadow (#222).
    c.vline(w, 2, h, gray(2));
    c.hline(2, w, h, gray(2));

    let tx = text_x(items);
    let icons = has_icons(items);
    let mut y = 1;
    for (i, it) in items.iter().enumerate() {
        let ih = item_height(items, it);
        if it.separator {
            c.hline(1, w - 2, y + 2, gray(8));
            c.hline(1, w - 2, y + 3, WHITE);
            y += ih;
            continue;
        }
        let selected = hilite == Some(i) && it.enabled;
        if selected {
            c.fill(Rect::new(1, y, w - 2, ih), accent.shadow);
            c.hline(1, w - 3, y, accent.dark);
            c.vline(1, y, y + ih - 1, accent.dark);
            c.vline(w - 2, y + 1, y + ih - 1, accent.deep);
        }
        let col = if selected {
            WHITE
        } else if it.enabled {
            BLACK
        } else {
            gray(8)
        };
        let baseline = y + if icons { 12 } else { 11 };
        if it.checked {
            paint_check(c, 4, baseline, col);
        }
        if let Some(icon) = &it.icon {
            let img = if it.enabled { icon.clone() } else { icon.ghosted() };
            c.image(&img, 16, y + (ih - img.h) / 2);
        }
        if it.bold {
            f.draw_styled(c, tx, baseline, &it.label, col, font::Style { bold: true, ..Default::default() });
        } else {
            f.draw(c, tx, baseline, &it.label, col);
        }
        if !it.shortcut.is_empty() {
            let (shift, alt, key) = parse_shortcut(&it.shortcut);
            let kx = w - 17;
            f.draw(c, kx, baseline, &key, col);
            let mut gx = w - 28;
            paint_cmd(c, gx, baseline - 8, col);
            if alt {
                gx -= 11;
                paint_option(c, gx, baseline - 8, col);
            }
            if shift {
                gx -= 11;
                paint_shift(c, gx, baseline - 8, col);
            }
        }
        if it.submenu.is_some() {
            paint_submenu_arrow(c, w - 19, y + (ih - 11) / 2, col);
        }
        y += ih;
    }
}

// ---- the menu bar ---------------------------------------------------------

/// The bar's background across `w` pixels, with rounded screen corners.
pub fn paint_bar(c: &mut Canvas, w: i32) {
    paint_bar_h(c, w, BAR_H);
}

/// The bar `h` pixels tall.
pub fn paint_bar_h(c: &mut Canvas, w: i32, h: i32) {
    c.fill(Rect::new(0, 0, w, h), gray(0xD));
    c.hline(0, w - 1, 0, WHITE);
    c.hline(0, w - 1, h - 2, gray(9));
    c.hline(0, w - 1, h - 1, BLACK);
    c.vline(0, 7, h - 3, WHITE);
    c.put(0, h - 2, gray(0xD));
    // Rounded top-left corner, measured.
    const CORNER: [&str; 9] = ["000005adf", "0005afffd", "005dfdddd", "05dfddddd", "0afdddddd", "5fddddddd", "afddddddd", "dfddddddd", "fdddddddd"];
    for (j, row) in CORNER.iter().enumerate() {
        for (i, ch) in row.chars().enumerate() {
            let v = ch.to_digit(16).unwrap();
            c.put(i as i32, j as i32, gray(v));
            // Top-right: mirrored, without the highlight column.
            let mv = if v == 0xF && i <= 1 { 0xD } else { v };
            c.put(w - 1 - i as i32, j as i32, gray(mv));
        }
    }
}

/// Highlight box behind an open title (from ink_l-10 to ink_r+10).
pub fn paint_title_hilite(c: &mut Canvas, x0: i32, x1: i32, accent: &Accent) {
    paint_title_hilite_h(c, x0, x1, BAR_H, accent);
}

/// The highlight in a bar `h` pixels tall.
pub fn paint_title_hilite_h(c: &mut Canvas, x0: i32, x1: i32, h: i32, accent: &Accent) {
    c.hline(x0, x1, 0, accent.dark);
    c.fill(Rect::new(x0, 1, x1 - x0 + 1, h - 3), accent.shadow);
    c.hline(x0, x1, h - 2, accent.deep);
}
