//! The Keyboard menu: when more than one keyboard layout is set up (in the
//! Keyboard control panel), the menu bar shows the current layout's flag;
//! its menu switches layouts (setxkbmap).

use platinum::{font, gray, menu::MenuItem, Canvas, Image, Rect, Settings, BLACK, WHITE};

pub const FLAG_W: i32 = 16;
pub const FLAG_H: i32 = 11;

/// The layouts chosen in the Keyboard panel.
pub fn layouts(s: &Settings) -> Vec<String> {
    s.str_or("keyboard-layouts", "").split(',').map(|l| l.trim().to_lowercase()).filter(|l| !l.is_empty()).collect()
}

/// Shown in the menu bar only with two or more layouts.
pub fn enabled(s: &Settings) -> bool {
    layouts(s).len() >= 2 && neoui::xdg::which("setxkbmap").is_some()
}

pub fn current() -> String {
    crate::apps::output("setxkbmap", &["-query"]).lines().find_map(|l| l.strip_prefix("layout:").map(|v| v.trim().split(',').next().unwrap_or("").to_string())).unwrap_or_default()
}

pub fn set(layout: &str) {
    let _ = crate::apps::run_cmd("setxkbmap", &["-layout", layout]);
}

pub fn name(code: &str) -> String {
    let n = match code {
        "us" => "U.S.",
        "gb" | "uk" => "British",
        "de" => "German",
        "fr" => "French",
        "es" => "Spanish",
        "it" => "Italian",
        "pt" => "Portuguese",
        "br" => "Brazilian",
        "nl" => "Dutch",
        "be" => "Belgian",
        "ch" => "Swiss",
        "at" => "Austrian",
        "se" => "Swedish",
        "no" => "Norwegian",
        "dk" => "Danish",
        "fi" => "Finnish",
        "is" => "Icelandic",
        "ie" => "Irish",
        "pl" => "Polish",
        "cz" => "Czech",
        "sk" => "Slovak",
        "hu" => "Hungarian",
        "ro" => "Romanian",
        "ru" => "Russian",
        "ua" => "Ukrainian",
        "gr" => "Greek",
        "tr" => "Turkish",
        "jp" => "Japanese",
        "kr" => "Korean",
        "cn" => "Chinese",
        "ca" => "Canadian",
        "latam" => "Latin American",
        "il" => "Hebrew",
        "ara" => "Arabic",
        "in" => "Indian",
        _ => return code.to_uppercase(),
    };
    n.to_string()
}

fn rgb(v: u32) -> u32 {
    0xFF00_0000 | v
}

/// A 16×11 flag for a layout (a lettered badge when there isn't one).
pub fn flag(code: &str) -> Image {
    let (w, h) = (FLAG_W, FLAG_H);
    let mut c = Canvas::new(w, h);
    let horiz = |c: &mut Canvas, cols: &[u32]| {
        let n = cols.len() as i32;
        for (i, &col) in cols.iter().enumerate() {
            let (y0, y1) = (i as i32 * h / n, (i as i32 + 1) * h / n);
            c.fill(Rect::new(0, y0, w, y1 - y0), rgb(col));
        }
    };
    let vert = |c: &mut Canvas, cols: &[u32]| {
        let n = cols.len() as i32;
        for (i, &col) in cols.iter().enumerate() {
            let (x0, x1) = (i as i32 * w / n, (i as i32 + 1) * w / n);
            c.fill(Rect::new(x0, 0, x1 - x0, h), rgb(col));
        }
    };
    // A Nordic cross: background, cross, optional inner cross.
    let nordic = |c: &mut Canvas, bg: u32, cross: u32, inner: Option<u32>| {
        c.fill(Rect::new(0, 0, w, h), rgb(bg));
        c.fill(Rect::new(4, 0, 3, h), rgb(cross));
        c.fill(Rect::new(0, 4, w, 3), rgb(cross));
        if let Some(i) = inner {
            c.vline(5, 0, h - 1, rgb(i));
            c.hline(0, w - 1, 5, rgb(i));
        }
    };
    let (red, white, blue) = (0xCC_22_22, 0xFF_FF_FF, 0x22_33_99);
    match code {
        "us" => {
            for i in 0..h {
                c.hline(0, w - 1, i, rgb(if i % 2 == 0 { red } else { white }));
            }
            c.fill(Rect::new(0, 0, 7, 6), rgb(blue));
            for (x, y) in [(1, 1), (3, 1), (5, 1), (2, 3), (4, 3), (1, 4), (3, 4), (5, 4)] {
                c.put(x, y, rgb(white));
            }
        }
        "gb" | "uk" => {
            c.fill(Rect::new(0, 0, w, h), rgb(blue));
            c.line(0, 0, w - 1, h - 1, rgb(white));
            c.line(0, h - 1, w - 1, 0, rgb(white));
            c.fill(Rect::new(6, 0, 4, h), rgb(white));
            c.fill(Rect::new(0, 4, w, 3), rgb(white));
            c.fill(Rect::new(7, 0, 2, h), rgb(red));
            c.hline(0, w - 1, 5, rgb(red));
        }
        "de" => horiz(&mut c, &[0x11_11_11, 0xDD_00_00, 0xFF_CC_00]),
        "fr" => vert(&mut c, &[0x22_44_AA, white, 0xDD_22_33]),
        "it" => vert(&mut c, &[0x11_99_44, white, 0xDD_22_33]),
        "ie" => vert(&mut c, &[0x11_99_55, white, 0xFF_88_22]),
        "be" => vert(&mut c, &[0x11_11_11, 0xFF_DD_22, 0xEE_22_33]),
        "nl" => horiz(&mut c, &[0xAA_22_33, white, 0x22_44_88]),
        "ru" => horiz(&mut c, &[white, 0x22_44_AA, 0xCC_22_22]),
        "at" => horiz(&mut c, &[0xDD_22_33, white, 0xDD_22_33]),
        "hu" => horiz(&mut c, &[0xCC_33_33, white, 0x44_88_55]),
        "pl" => horiz(&mut c, &[white, 0xDD_11_33]),
        "ua" => horiz(&mut c, &[0x00_55_BB, 0xFF_D5_00]),
        "es" | "latam" => {
            horiz(&mut c, &[0xCC_11_22, 0xFF_CC_00, 0xFF_CC_00, 0xCC_11_22]);
        }
        "pt" => {
            c.fill(Rect::new(0, 0, w, h), rgb(0xDD_22_11));
            c.fill(Rect::new(0, 0, 6, h), rgb(0x00_66_33));
            c.fill_ellipse(Rect::new(4, 3, 5, 5), rgb(0xFF_DD_00));
        }
        "se" => nordic(&mut c, 0x00_66_AA, 0xFF_CC_00, None),
        "fi" => nordic(&mut c, white, 0x00_33_88, None),
        "dk" => nordic(&mut c, 0xCC_11_33, white, None),
        "no" => nordic(&mut c, 0xBB_11_33, white, Some(0x00_22_66)),
        "is" => nordic(&mut c, 0x00_44_99, white, Some(0xDD_22_11)),
        "ch" => {
            c.fill(Rect::new(0, 0, w, h), rgb(0xDD_11_11));
            c.fill(Rect::new(7, 2, 2, 7), rgb(white));
            c.fill(Rect::new(5, 4, 6, 3), rgb(white));
        }
        "jp" => {
            c.fill(Rect::new(0, 0, w, h), rgb(white));
            c.fill_ellipse(Rect::new(5, 2, 7, 7), rgb(0xCC_00_22));
        }
        "ca" => {
            vert(&mut c, &[0xDD_11_22, white, white, 0xDD_11_22]);
            c.fill(Rect::new(7, 3, 2, 6), rgb(0xDD_11_22));
            c.fill(Rect::new(6, 4, 4, 2), rgb(0xDD_11_22));
        }
        "br" => {
            c.fill(Rect::new(0, 0, w, h), rgb(0x00_99_44));
            for y in 1..h - 1 {
                let d = 6 - (y - 5).abs();
                c.hline(8 - d, 7 + d, y, rgb(0xFF_DD_00));
            }
            c.fill_ellipse(Rect::new(5, 3, 6, 5), rgb(0x00_22_77));
        }
        "gr" => {
            for i in 0..h {
                c.hline(0, w - 1, i, rgb(if i % 2 == 0 { 0x22_66_BB } else { white }));
            }
            c.fill(Rect::new(0, 0, 6, 5), rgb(0x22_66_BB));
            c.vline(2, 0, 4, rgb(white));
            c.hline(0, 5, 2, rgb(white));
        }
        "tr" => {
            c.fill(Rect::new(0, 0, w, h), rgb(0xDD_11_22));
            c.fill_ellipse(Rect::new(3, 2, 7, 7), rgb(white));
            c.fill_ellipse(Rect::new(5, 3, 5, 5), rgb(0xDD_11_22));
        }
        "cz" => {
            horiz(&mut c, &[white, 0xDD_11_22]);
            for y in 0..h {
                let d = 5 - (y - 5).abs();
                c.hline(0, d.max(0), y, rgb(0x11_44_88));
            }
        }
        _ => {
            c.fill(Rect::new(0, 0, w, h), gray(0xE));
            let t: String = code.chars().take(2).collect::<String>().to_uppercase();
            let f = font::views();
            f.draw(&mut c, (w - f.width(&t)) / 2, h - 2, &t, BLACK);
        }
    }
    c.outline(Rect::new(0, 0, w, h), gray(5));
    let _ = WHITE;
    c.snapshot(Rect::new(0, 0, w, h))
}

/// The menu: one item per layout, the current one checked.
pub fn menu_items(s: &Settings) -> Vec<MenuItem> {
    let cur = current();
    let mut v: Vec<MenuItem> = layouts(s).iter().map(|l| MenuItem::new(&format!("mb.kbd:{l}"), &name(l)).icon(Some(flag(l))).checked(*l == cur)).collect();
    v.push(MenuItem::sep());
    v.push(MenuItem::new("mb.builtin:panel:keyboard", "Keyboard…"));
    v
}
