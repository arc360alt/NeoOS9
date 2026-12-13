//! The Platinum icon set (assets/icons/platinum-icons.picon) plus icons
//! drawn in code: the NeoOS logo and document-kind badges.

use crate::canvas::{rgb, Canvas, Color, Image, BLACK, WHITE};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

fn parse_picon(src: &str) -> HashMap<String, Image> {
    let mut palette: HashMap<char, Color> = HashMap::new();
    let mut out = HashMap::new();
    let mut cur: Option<(String, i32, Vec<String>)> = None;
    let flush = |cur: &mut Option<(String, i32, Vec<String>)>, out: &mut HashMap<String, Image>, palette: &HashMap<char, Color>| {
        if let Some((name, size, rows)) = cur.take() {
            let mut img = Image::new(size, size);
            for (y, row) in rows.iter().enumerate().take(size as usize) {
                for (x, ch) in row.chars().enumerate().take(size as usize) {
                    if ch != '.' {
                        img.px[y * size as usize + x] = *palette.get(&ch).unwrap_or(&0);
                    }
                }
            }
            out.insert(format!("{name}@{size}"), img);
        }
    };
    for line in src.lines() {
        let t = line.trim_end();
        if t.starts_with(';') || t.is_empty() {
            continue;
        }
        if let Some(rest) = t.strip_prefix("color ") {
            let mut p = rest.split_whitespace();
            if let (Some(k), Some(v)) = (p.next(), p.next()) {
                if let (Some(c), Ok(n)) = (k.chars().next(), u32::from_str_radix(v, 16)) {
                    palette.insert(c, 0xFF00_0000 | n);
                }
            }
            continue;
        }
        if let Some(rest) = t.strip_prefix("icon ") {
            flush(&mut cur, &mut out, &palette);
            let mut p = rest.split_whitespace();
            let name = p.next().unwrap_or("").to_string();
            let size = p.next().and_then(|s| s.parse().ok()).unwrap_or(32);
            cur = Some((name, size, vec![]));
            continue;
        }
        if let Some((_, _, rows)) = cur.as_mut() {
            rows.push(t.to_string());
        }
    }
    flush(&mut cur, &mut out, &palette);
    out
}

fn set() -> &'static HashMap<String, Image> {
    static SET: OnceLock<HashMap<String, Image>> = OnceLock::new();
    SET.get_or_init(|| {
        let mut m = parse_picon(include_str!("../../../assets/icons/platinum-icons.picon"));
        add_generated(&mut m);
        m
    })
}

/// An icon by name at 16 or 32 px. Falls back to scaling the other size.
pub fn icon(name: &str, size: i32) -> Option<Image> {
    let s = set();
    if let Some(i) = s.get(&format!("{name}@{size}")) {
        return Some(i.clone());
    }
    static SCALED: OnceLock<Mutex<HashMap<String, Image>>> = OnceLock::new();
    let key = format!("{name}@{size}");
    let cache = SCALED.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(i) = cache.lock().unwrap().get(&key) {
        return Some(i.clone());
    }
    let other = [32, 16, 48].iter().find_map(|o| s.get(&format!("{name}@{o}")))?;
    let img = other.resized(size, size);
    cache.lock().unwrap().insert(key, img.clone());
    Some(img)
}

/// An icon, or the generic document icon.
pub fn icon_or_doc(name: &str, size: i32) -> Image {
    icon(name, size).or_else(|| icon("document", size)).unwrap_or_else(|| Image::new(size, size))
}

pub fn has_icon(name: &str) -> bool {
    set().contains_key(&format!("{name}@32")) || set().contains_key(&format!("{name}@16"))
}

// ---- generated icons ------------------------------------------------------

/// Supersampled shape coverage helper.
fn render_ss(size: i32, f: impl Fn(f32, f32) -> Option<Color>) -> Image {
    let mut img = Image::new(size, size);
    const SS: i32 = 4;
    for y in 0..size {
        for x in 0..size {
            let (mut a, mut r, mut g, mut b) = (0u32, 0u32, 0u32, 0u32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let fx = (x as f32 + (sx as f32 + 0.5) / SS as f32) / size as f32;
                    let fy = (y as f32 + (sy as f32 + 0.5) / SS as f32) / size as f32;
                    if let Some(c) = f(fx, fy) {
                        a += 255;
                        r += (c >> 16) & 0xFF;
                        g += (c >> 8) & 0xFF;
                        b += c & 0xFF;
                    }
                }
            }
            let n = (SS * SS) as u32;
            if a > 0 {
                let cnt = a / 255;
                img.px[(y * size + x) as usize] = (a / n) << 24 | (r / cnt) << 16 | (g / cnt) << 8 | (b / cnt);
            }
        }
    }
    img
}

/// The NeoOS logo: a ringed planet in lavender with a golden ring.
pub fn logo(size: i32) -> Image {
    let s = size as f32;
    let tilt: f32 = -0.38;
    let (ct, st) = (tilt.cos(), tilt.sin());
    let outline = 1.3 / s;
    render_ss(size, |x, y| {
        let cx = x - 0.5;
        let cy = y - 0.5;
        // Ring frame (rotated ellipse).
        let rx = cx * ct + cy * st;
        let ry = -cx * st + cy * ct;
        let ring_d = (rx / 0.49).powi(2) + (ry / 0.17).powi(2);
        let ring_in = (rx / 0.36).powi(2) + (ry / 0.10).powi(2);
        let on_ring = ring_d <= 1.0 && ring_in >= 1.0;
        let ring_edge = ring_d <= 1.0 && ((rx / (0.49 - outline)).powi(2) + (ry / (0.17 - outline)).powi(2) > 1.0
            || (rx / (0.36 + outline)).powi(2) + (ry / (0.10 + outline)).powi(2) < 1.0);
        let pr = 0.30;
        let d = (cx * cx + cy * cy).sqrt();
        let on_planet = d <= pr;
        let front = ry > 0.0; // lower half of the ring passes in front
        let ring_col = || {
            if ring_edge {
                rgb(0x55, 0x33, 0x00)
            } else if rx < 0.0 {
                rgb(0xFF, 0xDD, 0x55)
            } else {
                rgb(0xEE, 0xAA, 0x22)
            }
        };
        if on_ring && (front || !on_planet) {
            return Some(ring_col());
        }
        if on_planet {
            if d > pr - outline {
                return Some(rgb(0x22, 0x11, 0x55));
            }
            // Lit from the top left, with gentle bands.
            let light = ((-cx - cy) / (2.0 * pr) + 0.5).clamp(0.0, 1.0);
            let band = ((cy + 0.3) * 14.0).floor() as i32 % 3;
            let base: [Color; 3] = [rgb(0x99, 0x88, 0xFF), rgb(0x88, 0x77, 0xEE), rgb(0xAA, 0x99, 0xFF)];
            let c = base[band.rem_euclid(3) as usize];
            let shade = crate::canvas::mix(rgb(0x33, 0x22, 0x88), c, (light * 255.0) as u32);
            if (cx + 0.12).powi(2) + (cy + 0.12).powi(2) < 0.004 {
                return Some(WHITE);
            }
            return Some(shade);
        }
        None
    })
}

/// A document icon with a coloured badge drawn over it.
fn badge_doc(base: &Image, size: i32, draw: &dyn Fn(&mut Canvas, i32)) -> Image {
    let mut cv = Canvas::new(size, size);
    cv.clear(0);
    cv.image(base, 0, 0);
    draw(&mut cv, size);
    let mut img = Image::new(size, size);
    for (i, p) in cv.px.iter().enumerate() {
        img.px[i] = *p;
    }
    // Restore transparency outside the base shape.
    for (i, p) in img.px.iter_mut().enumerate() {
        if base.px[i] >> 24 == 0 && *p == 0 {
            *p = 0;
        }
    }
    img
}

fn add_generated(m: &mut HashMap<String, Image>) {
    for size in [16, 32] {
        m.insert(format!("neo-logo@{size}"), logo(size));
        let base = match m.get(&format!("document@{size}")) {
            Some(b) => b.clone(),
            None => continue,
        };
        let k = size / 16; // 1 or 2
        let lines = |cv: &mut Canvas, s: i32, c: Color| {
            let k = s / 16;
            for i in 0..4 {
                let y = (6 + i * 2) * k;
                cv.fill(crate::Rect::new(4 * k, y, (if i == 3 { 4 } else { 7 }) * k, k.max(1)), c);
            }
        };
        let text = badge_doc(&base, size, &|cv, s| lines(cv, s, crate::canvas::gray(6)));
        m.insert(format!("doc-text@{size}"), text);
        let image = badge_doc(&base, size, &|cv, s| {
            let k = s / 16;
            let r = crate::Rect::new(3 * k, 6 * k, 8 * k, 6 * k);
            cv.fill(r, rgb(0x99, 0xCC, 0xFF));
            cv.fill(crate::Rect::new(3 * k, 10 * k, 8 * k, 2 * k), rgb(0x33, 0x99, 0x33));
            cv.fill_ellipse(crate::Rect::new(8 * k, 7 * k, 2 * k, 2 * k), rgb(0xFF, 0xCC, 0x00));
            cv.outline(r, BLACK);
        });
        m.insert(format!("doc-image@{size}"), image);
        let audio = badge_doc(&base, size, &|cv, s| {
            let k = s / 16;
            cv.fill(crate::Rect::new(8 * k, 5 * k, k, 6 * k), BLACK);
            cv.fill(crate::Rect::new(8 * k, 5 * k, 3 * k, k), BLACK);
            cv.fill_ellipse(crate::Rect::new(5 * k, 10 * k, 4 * k, 3 * k), rgb(0x33, 0x33, 0x99));
        });
        m.insert(format!("doc-audio@{size}"), audio);
        let video = badge_doc(&base, size, &|cv, s| {
            let k = s / 16;
            let r = crate::Rect::new(3 * k, 6 * k, 8 * k, 6 * k);
            cv.fill(r, rgb(0x22, 0x22, 0x22));
            for i in 0..3 {
                cv.fill(crate::Rect::new(3 * k + i * 3 * k, 6 * k, k, k), WHITE);
                cv.fill(crate::Rect::new(3 * k + i * 3 * k, 11 * k, k, k), WHITE);
            }
            cv.fill(crate::Rect::new(6 * k, 8 * k, 2 * k, 2 * k), rgb(0xDD, 0x33, 0x33));
        });
        m.insert(format!("doc-video@{size}"), video);
        let archive = badge_doc(&base, size, &|cv, s| {
            let k = s / 16;
            for i in 0..5 {
                cv.fill(crate::Rect::new(7 * k, (3 + i * 2) * k, k, k), BLACK);
                cv.fill(crate::Rect::new(8 * k, (4 + i * 2) * k, k, k), BLACK);
            }
            cv.fill(crate::Rect::new(6 * k, 12 * k, 4 * k, 2 * k), rgb(0x88, 0x88, 0x88));
        });
        m.insert(format!("doc-archive@{size}"), archive);
        let pdf = badge_doc(&base, size, &|cv, s| {
            lines(cv, s, crate::canvas::gray(9));
            let k = s / 16;
            cv.fill(crate::Rect::new(2 * k, 10 * k, 9 * k, 4 * k), rgb(0xCC, 0x22, 0x22));
        });
        m.insert(format!("doc-pdf@{size}"), pdf);
        let code = badge_doc(&base, size, &|cv, s| {
            let k = s / 16;
            let c = rgb(0x22, 0x66, 0x22);
            for i in 0..3 {
                cv.fill(crate::Rect::new((5 - i) * k, (7 + i) * k, k, k), c);
                cv.fill(crate::Rect::new((5 - 2 + i) * k, (9 + i) * k, k, k), c);
                cv.fill(crate::Rect::new((8 + i) * k, (7 + i) * k, k, k), c);
                cv.fill(crate::Rect::new((10 - i) * k, (9 + i) * k, k, k), c);
            }
        });
        m.insert(format!("doc-code@{size}"), code);
        let _ = k;
    }
}
