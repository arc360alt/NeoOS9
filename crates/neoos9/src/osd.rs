//! Volume and brightness keys, and the on-screen display that shows the new
//! level (drawn by the notification server, `neoos9 notifyd`).
//!
//! The window manager catches the keys (XF86AudioRaiseVolume…) and runs
//! `neoos9 osd ACTION`, which asks notifyd over DBus (org.neoos9.OSD) to do
//! it and show the level; without notifyd it just does it.

use platinum::{font, Canvas, Rect, BLACK, WHITE};
use std::path::PathBuf;

/// Steps on the level bar (Mac OS 9's volume had 16 notches too).
pub const STEPS: i32 = 16;
pub const W: i32 = 236;
pub const H: i32 = 60;

pub const ACTIONS: &[(&str, u32)] = &[
    ("volume-up", 0x1008FF13),
    ("volume-down", 0x1008FF11),
    ("mute", 0x1008FF12),
    ("brightness-up", 0x1008FF02),
    ("brightness-down", 0x1008FF03),
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Volume,
    Brightness,
}

/// What to show: kind, level 0..=STEPS, muted.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Level {
    pub kind: Kind,
    pub level: i32,
    pub muted: bool,
}

fn backlight() -> Option<(PathBuf, String, i64, i64)> {
    let rd = std::fs::read_dir("/sys/class/backlight").ok()?;
    let mut devs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    // Firmware/platform interfaces are better than raw ACPI video.
    devs.sort_by_key(|p| {
        let t = std::fs::read_to_string(p.join("type")).unwrap_or_default();
        match t.trim() {
            "firmware" => 0,
            "platform" => 1,
            _ => 2,
        }
    });
    let p = devs.into_iter().next()?;
    let name = p.file_name()?.to_string_lossy().to_string();
    let cur = std::fs::read_to_string(p.join("brightness")).ok()?.trim().parse().ok()?;
    let max = std::fs::read_to_string(p.join("max_brightness")).ok()?.trim().parse().ok()?;
    Some((p, name, cur, max))
}

fn set_brightness(path: &std::path::Path, name: &str, v: i64) {
    // logind lets the session's user change it without root.
    if let Ok(c) = zbus::blocking::Connection::system() {
        let r = c.call_method(Some("org.freedesktop.login1"), "/org/freedesktop/login1/session/auto", Some("org.freedesktop.login1.Session"), "SetBrightness", &("backlight", name, v as u32));
        if r.is_ok() {
            return;
        }
    }
    if neoui::xdg::which("brightnessctl").is_some() {
        let _ = std::process::Command::new("brightnessctl").args(["-q", "-d", name, "set", &v.to_string()]).status();
        return;
    }
    let _ = std::fs::write(path.join("brightness"), v.to_string());
}

/// Do a key's action; the new level to show.
pub fn apply(action: &str) -> Option<Level> {
    match action {
        "volume-up" | "volume-down" | "mute" => {
            let (pct, muted) = crate::panels::get_volume().unwrap_or((50, false));
            let step = 100 / STEPS;
            let (pct, muted) = match action {
                "volume-up" => (((pct + step) / step * step).min(100), false),
                "volume-down" => (((pct - 1).max(0) / step * step).max(0), muted),
                _ => (pct, !muted),
            };
            crate::panels::set_volume(pct, muted);
            if !muted && action != "mute" {
                platinum::theme::play_sound("volume");
            }
            Some(Level { kind: Kind::Volume, level: (pct * STEPS + 50) / 100, muted })
        }
        "brightness-up" | "brightness-down" => {
            let (p, name, cur, max) = backlight()?;
            let step = (max / STEPS as i64).max(1);
            let v = if action == "brightness-up" { (cur + step).min(max) } else { (cur - step).max(max / 100) };
            set_brightness(&p, &name, v);
            Some(Level { kind: Kind::Brightness, level: ((v * STEPS as i64 + max / 2) / max.max(1)) as i32, muted: false })
        }
        _ => None,
    }
}

/// Draw the display: a small Platinum panel with an icon, what it is, and
/// a row of notches.
pub fn paint(c: &mut Canvas, lv: Level, ac: &platinum::Accent) {
    let all = Rect::new(0, 0, W, H);
    c.fill(all, platinum::gray(0xD));
    c.outline(all, BLACK);
    c.bevel(all.inset(1), WHITE, platinum::gray(9));
    c.outline(all.inset(3), platinum::gray(0xA));
    let (ix, iy) = (14, (H - 32) / 2);
    match lv.kind {
        Kind::Volume => speaker(c, ix, iy, lv),
        Kind::Brightness => sun(c, ix, iy),
    }
    let label = match (lv.kind, lv.muted) {
        (Kind::Volume, true) => "Sound Off",
        (Kind::Volume, false) => "Volume",
        (Kind::Brightness, _) => "Brightness",
    };
    font::system().draw(c, 58, 22, label, BLACK);
    let (bx, by, sw, sh) = (58, 30, 9, 16);
    for i in 0..STEPS {
        let r = Rect::new(bx + i * (sw + 1), by, sw, sh);
        let on = i < lv.level && !lv.muted;
        c.fill(r, if on { ac.dark } else { WHITE });
        c.outline(r, if on { ac.deep } else { platinum::gray(8) });
        if on {
            c.hline(r.x + 1, r.right() - 2, r.y + 1, ac.light);
        }
    }
}

/// A 32 px speaker with sound waves (fewer when quieter, a red slash when
/// muted).
fn speaker(c: &mut Canvas, x: i32, y: i32, lv: Level) {
    let g = platinum::gray;
    // Body and cone.
    c.fill(Rect::new(x + 2, y + 11, 7, 10), g(6));
    c.outline(Rect::new(x + 2, y + 11, 7, 10), BLACK);
    for i in 0..9 {
        let h = 10 + i * 2;
        let top = y + 16 - h / 2;
        c.vline(x + 9 + i, top, top + h - 1, if i == 0 || i == 8 { BLACK } else { g(0xB - (i as u32 / 3)) });
        c.put(x + 9 + i, top, BLACK);
        c.put(x + 9 + i, top + h - 1, BLACK);
    }
    let waves = if lv.muted { 0 } else { (lv.level * 3 + STEPS - 1) / STEPS };
    for w in 0..waves.min(3) {
        let r = 4 + w * 4;
        c.ellipse(Rect::new(x + 18 - r, y + 16 - r - 1, 2 * r, 2 * r + 2), BLACK);
        // Keep only the right half (cover the left with the face colour).
        c.fill(Rect::new(x + 18 - r - 1, y + 16 - r - 2, r + 1, 2 * r + 5), g(0xD));
    }
    // Redraw the cone over the wave halves we just covered.
    for i in 0..9 {
        let h = 10 + i * 2;
        let top = y + 16 - h / 2;
        c.vline(x + 9 + i, top, top + h - 1, if i == 0 || i == 8 { BLACK } else { g(0xB - (i as u32 / 3)) });
        c.put(x + 9 + i, top, BLACK);
        c.put(x + 9 + i, top + h - 1, BLACK);
    }
    if lv.muted {
        for d in 0..3 {
            c.line(x + 2 + d, y + 28, x + 28 + d, y + 3, platinum::rgb(0xCC, 0, 0));
        }
    }
}

/// A 32 px sun.
fn sun(c: &mut Canvas, x: i32, y: i32) {
    let (cx, cy) = (x + 16, y + 16);
    let yellow = platinum::rgb(0xFF, 0xCC, 0x00);
    for k in 0..8 {
        let a = k as f32 * std::f32::consts::PI / 4.0;
        let (dx, dy) = (a.cos(), a.sin());
        let (x0, y0) = (cx + (dx * 10.0) as i32, cy + (dy * 10.0) as i32);
        let (x1, y1) = (cx + (dx * 15.0) as i32, cy + (dy * 15.0) as i32);
        c.line(x0, y0, x1, y1, BLACK);
        c.line(x0 + 1, y0, x1 + 1, y1, BLACK);
    }
    c.fill_ellipse(Rect::new(cx - 8, cy - 8, 17, 17), yellow);
    c.ellipse(Rect::new(cx - 8, cy - 8, 17, 17), BLACK);
    c.hline(cx - 3, cx, cy - 5, WHITE);
}

/// `neoos9 osd ACTION`.
pub fn run(args: Vec<String>) {
    let Some(action) = args.first() else {
        eprintln!("usage: neoos9 osd volume-up|volume-down|mute|brightness-up|brightness-down");
        std::process::exit(2);
    };
    let shown = zbus::blocking::Connection::session().ok().and_then(|c| c.call_method(Some("org.freedesktop.Notifications"), "/org/neoos9/OSD", Some("org.neoos9.OSD"), "Key", &(action.as_str(),)).ok()).is_some();
    if !shown {
        apply(action);
    }
}
