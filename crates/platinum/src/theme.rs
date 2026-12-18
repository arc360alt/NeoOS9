//! Appearance: accent colour ramps, highlight colours, desktop patterns and
//! the desktop-wide settings file (~/.config/neoos9/settings.conf).

use crate::canvas::{gray, rgb, rgb_hex, Color, Image};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// An accent colour ramp. Scroll thumbs use the light end; menu highlights
/// the dark end (top row `dark`, body `shadow`, bottom row `deep`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Accent {
    pub corner: Color,
    pub grip_hi: Color,
    pub light: Color,
    pub body: Color,
    pub dark: Color,
    pub shadow: Color,
    pub deep: Color,
}

const fn ramp(light: u32, body: u32, dark: u32, shadow: u32, deep: u32) -> Accent {
    Accent {
        corner: rgb(0xEE, 0xEE, 0xEE),
        grip_hi: rgb(0xEE, 0xEE, 0xEE),
        light: rgb_hex(light),
        body: rgb_hex(body),
        dark: rgb_hex(dark),
        shadow: rgb_hex(shadow),
        deep: rgb_hex(deep),
    }
}

/// (id, name, ramp). Lavender is the Mac OS 8 default.
pub const ACCENTS: &[(&str, &str, Accent)] = &[
    ("lavender", "Lavender", ramp(0xCCCCFF, 0x9999FF, 0x6666CC, 0x333399, 0x000088)),
    ("graphite", "Graphite", ramp(0xE6E6E6, 0xCCCCCC, 0x999999, 0x666666, 0x444444)),
    ("gold", "Gold", ramp(0xFFF2CC, 0xFFE699, 0xCCB366, 0x998033, 0x886600)),
    ("bronze", "Bronze", ramp(0xF4E3D7, 0xE8C7B0, 0xB5947D, 0x82614A, 0x693E1F)),
    ("ivy", "Ivy", Accent {
        corner: rgb(0xFF, 0xFF, 0xFF),
        grip_hi: rgb(0xCC, 0xFF, 0xCC),
        light: rgb(0x66, 0xFF, 0x99),
        body: rgb(0x33, 0xCC, 0x66),
        dark: rgb(0x33, 0x99, 0x66),
        shadow: rgb(0x00, 0x66, 0x33),
        deep: rgb(0x00, 0x33, 0x00),
    }),
    ("ocean", "Ocean", ramp(0xCFEDFC, 0x9EDBFA, 0x6BA8C7, 0x387594, 0x075881)),
    ("rose", "Rose", ramp(0xF9D2DF, 0xF2A6BF, 0xBF738C, 0x8C4059, 0x771133)),
    ("plum", "Plum", ramp(0xF0D6F5, 0xE0ADEB, 0xAD7AB8, 0x7A4785, 0x5F1B6D)),
    ("teal", "Teal", ramp(0xCCF2EE, 0x99E5DD, 0x66B2AA, 0x337F77, 0x005A52)),
    ("cherry", "Cherry", ramp(0xFFD0D0, 0xFFA0A0, 0xCC6666, 0x993333, 0x770000)),
];

/// Text highlight colours, as in the Appearance control panel.
pub const HIGHLIGHTS: &[(&str, u32)] = &[
    ("Lavender", 0xCCCCFF),
    ("Black & White", 0x000000),
    ("Blue", 0x99CCFF),
    ("Gold", 0xFFEE99),
    ("Green", 0xCCFFCC),
    ("Orange", 0xFFCC99),
    ("Pink", 0xFFCCDD),
    ("Purple", 0xDDCCFF),
    ("Red", 0xFFAAAA),
    ("Silver", 0xDDDDDD),
    ("Turquoise", 0xAAEEEE),
    ("Yellow", 0xFFFF99),
];

pub fn accent_by_id(id: &str) -> Accent {
    ACCENTS.iter().find(|a| a.0 == id).map(|a| a.2).unwrap_or(ACCENTS[0].2)
}

// ---- desktop patterns -----------------------------------------------------

/// Built-in patterns: (id, display name).
pub const PATTERNS: &[(&str, &str)] = &[
    ("neo-blue", "NeoOS Blue"),
    ("neo-emboss", "NeoOS Planets"),
    ("ocean-ripple", "Ocean Ripple"),
    ("lavender-weave", "Lavender Weave"),
    ("grape-tiles", "Grape Tiles"),
    ("graphite", "Graphite"),
    ("gray-dither", "Gray Dither"),
    ("meadow", "Meadow"),
    ("pewter", "Pewter"),
    ("sandstone", "Sandstone"),
    ("slate", "Slate"),
    ("solid-gray", "Solid Gray"),
    ("teal-grid", "Teal Grid"),
    ("bondi-stripes", "Bondi Stripes"),
    ("bricks", "Red Bricks"),
    ("houndstooth", "Houndstooth"),
    ("night-sky", "Night Sky"),
];

fn embedded_pattern(id: &str) -> Option<&'static [u8]> {
    Some(match id {
        "ocean-ripple" => include_bytes!("../../../assets/patterns/ocean-ripple.png"),
        "lavender-weave" => include_bytes!("../../../assets/patterns/lavender-weave.png"),
        "grape-tiles" => include_bytes!("../../../assets/patterns/grape-tiles.png"),
        "graphite" => include_bytes!("../../../assets/patterns/graphite.png"),
        "gray-dither" => include_bytes!("../../../assets/patterns/gray-dither.png"),
        "meadow" => include_bytes!("../../../assets/patterns/meadow.png"),
        "pewter" => include_bytes!("../../../assets/patterns/pewter.png"),
        "sandstone" => include_bytes!("../../../assets/patterns/sandstone.png"),
        "slate" => include_bytes!("../../../assets/patterns/slate.png"),
        "solid-gray" => include_bytes!("../../../assets/patterns/solid-gray.png"),
        _ => return None,
    })
}

/// An 8×8 two-colour pattern from rows of bits.
fn bits8(rows: [u8; 8], fg: Color, bg: Color) -> Image {
    let mut img = Image::new(8, 8);
    for (y, r) in rows.iter().enumerate() {
        for x in 0..8 {
            img.px[y * 8 + x] = if r & (0x80 >> x) != 0 { fg } else { bg };
        }
    }
    img
}

/// Load a desktop pattern by id: built-in, generated, or a PNG in the
/// user's pattern folder.
pub fn pattern(id: &str) -> Image {
    if let Some(bytes) = embedded_pattern(id) {
        if let Some(img) = Image::from_png(bytes) {
            return img;
        }
    }
    match id {
        "neo-blue" => {
            // The classic blue-violet desktop: a soft two-tone dither.
            let a = rgb(0x66, 0x66, 0xCC);
            let b = rgb(0x6F, 0x6F, 0xD6);
            bits8([0x88, 0x00, 0x22, 0x00, 0x88, 0x00, 0x22, 0x00], b, a)
        }
        "neo-emboss" => emboss_tile(),
        "teal-grid" => bits8([0xFF, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80], rgb(0x22, 0x88, 0x88), rgb(0x33, 0x99, 0x99)),
        "bondi-stripes" => {
            let mut img = Image::new(8, 8);
            for y in 0..8 {
                for x in 0..8 {
                    let s = (x + y) % 8 < 4;
                    img.px[y * 8 + x] = if s { rgb(0x00, 0x99, 0xAA) } else { rgb(0x22, 0xAA, 0xBB) };
                }
            }
            img
        }
        "bricks" => bits8([0xFF, 0x80, 0x80, 0x80, 0xFF, 0x08, 0x08, 0x08], rgb(0xEE, 0xDD, 0xCC), rgb(0xAA, 0x44, 0x33)),
        "houndstooth" => bits8([0xC3, 0xE1, 0xF0, 0x7F, 0x3F, 0x1E, 0x0C, 0x18], gray(3), gray(0xC)),
        "night-sky" => {
            let mut img = Image::filled(32, 32, rgb(0x11, 0x11, 0x33));
            for (x, y) in [(3, 5), (17, 2), (27, 11), (9, 19), (22, 24), (13, 29), (30, 30), (5, 13)] {
                img.px[y * 32 + x] = rgb(0xFF, 0xFF, 0xCC);
            }
            img
        }
        _ => {
            let p = user_patterns_dir().join(format!("{id}.png"));
            Image::load_png(&p).unwrap_or_else(|| pattern("neo-blue"))
        }
    }
}

/// The NeoOS planet as line art pressed into a blue-violet desktop, one per
/// tile, tilted.
fn emboss_tile() -> Image {
    const TW: usize = 120;
    const TH: usize = 112;
    let base = (98.0f32, 100.0f32, 155.0f32);
    let size = 76.0f32;
    let turn: f32 = -0.21;
    let (cr, sr) = (turn.cos(), turn.sin());
    let tilt: f32 = -0.38;
    let (ct, st) = (tilt.cos(), tilt.sin());
    // Which part of the logo a point (in pixels) falls on: 0 nothing,
    // 1 planet, 2 ring (front of the ring over the planet over its back).
    let part = |x: f32, y: f32| -> u8 {
        let (dx, dy) = ((x - TW as f32 / 2.0) / size, (y - TH as f32 / 2.0) / size);
        let (u, v) = (dx * cr + dy * sr, -dx * sr + dy * cr);
        let (rx, ry) = (u * ct + v * st, -u * st + v * ct);
        let band = (rx / 0.49).powi(2) + (ry / 0.17).powi(2) <= 1.0 && (rx / 0.36).powi(2) + (ry / 0.10).powi(2) >= 1.0;
        let planet = u * u + v * v <= 0.30 * 0.30;
        if band && ry > 0.0 {
            2
        } else if planet {
            1
        } else if band {
            2
        } else {
            0
        }
    };
    // Line strength at a pixel: how much of it lies on an outline.
    const N: usize = 4;
    let mut line = vec![0f32; TW * TH];
    for y in 0..TH {
        for x in 0..TW {
            let mut hits = 0;
            for j in 0..N {
                for i in 0..N {
                    let (px, py) = (x as f32 + (i as f32 + 0.5) / N as f32, y as f32 + (j as f32 + 0.5) / N as f32);
                    let a = part(px, py);
                    if a != part(px + 1.1, py) || a != part(px, py + 1.1) {
                        hits += 1;
                    }
                }
            }
            line[y * TW + x] = hits as f32 / (N * N) as f32;
        }
    }
    let at = |x: i32, y: i32| line[(y.rem_euclid(TH as i32) as usize) * TW + x.rem_euclid(TW as i32) as usize];
    let mut img = Image::new(TW as i32, TH as i32);
    for y in 0..TH as i32 {
        for x in 0..TW as i32 {
            // Shadow on the line, light just below and right of it.
            let dark = (at(x, y) * 0.8 + (at(x - 1, y) + at(x, y - 1)) * 0.15).min(1.0);
            let light = ((at(x - 1, y - 1) + at(x - 2, y - 1) * 0.5 + at(x - 1, y - 2) * 0.5) * 0.7 - dark).clamp(0.0, 1.0);
            let k = 1.0 - 0.16 * dark;
            let ch = |b: f32, hi: f32| (b * k + (hi - b) * 0.30 * light).round().clamp(0.0, 255.0) as u8;
            img.px[y as usize * TW + x as usize] = rgb(ch(base.0, 175.0), ch(base.1, 178.0), ch(base.2, 225.0));
        }
    }
    img
}

/// All pattern ids: built-ins then the user's own.
pub fn all_patterns() -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = PATTERNS.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    if let Ok(rd) = std::fs::read_dir(user_patterns_dir()) {
        let mut extra: Vec<_> = rd
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.extension()?.to_str()? == "png" {
                    let stem = p.file_stem()?.to_str()?.to_string();
                    Some((stem.clone(), stem))
                } else {
                    None
                }
            })
            .collect();
        extra.sort();
        v.extend(extra);
    }
    v
}

// ---- paths -----------------------------------------------------------------

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}
pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".config"));
    base.join("neoos9")
}
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/share"));
    base.join("neoos9")
}
pub fn user_patterns_dir() -> PathBuf {
    data_dir().join("patterns")
}
pub fn settings_path() -> PathBuf {
    config_dir().join("settings.conf")
}

// ---- settings --------------------------------------------------------------

/// Desktop-wide settings. Stored as key=value lines; unknown keys are kept
/// so newer programs' settings survive older ones saving.
#[derive(Clone, Debug)]
pub struct Settings {
    pub raw: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { raw: BTreeMap::new() }
    }
}

impl Settings {
    pub fn load() -> Settings {
        let mut s = Settings::default();
        if let Ok(text) = std::fs::read_to_string(settings_path()) {
            for line in text.lines() {
                let line = line.trim();
                if line.starts_with('#') {
                    continue;
                }
                if let Some((k, v)) = line.split_once('=') {
                    s.raw.insert(k.trim().to_string(), v.trim().to_string());
                }
            }
        }
        crate::canvas::set_dark(s.bool_or("dark-mode", false));
        crate::canvas::set_smooth_min(if s.bool_or("smooth-fonts", true) { s.int_or("smooth-min", 12) as i32 } else { i32::MAX });
        s
    }

    pub fn save(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(config_dir())?;
        let mut out = String::from("# NeoOS 9 settings: written by the control panels.\n");
        for (k, v) in &self.raw {
            out.push_str(&format!("{k}={v}\n"));
        }
        let tmp = settings_path().with_extension("tmp");
        std::fs::write(&tmp, out)?;
        std::fs::rename(tmp, settings_path())
    }

    pub fn get(&self, k: &str) -> Option<&str> {
        self.raw.get(k).map(|s| s.as_str())
    }
    pub fn str_or<'a>(&'a self, k: &str, d: &'a str) -> &'a str {
        self.get(k).unwrap_or(d)
    }
    pub fn bool_or(&self, k: &str, d: bool) -> bool {
        match self.get(k) {
            Some("1") | Some("true") | Some("yes") | Some("on") => true,
            Some("0") | Some("false") | Some("no") | Some("off") => false,
            _ => d,
        }
    }
    pub fn int_or(&self, k: &str, d: i64) -> i64 {
        self.get(k).and_then(|v| v.parse().ok()).unwrap_or(d)
    }
    pub fn set(&mut self, k: &str, v: impl ToString) {
        self.raw.insert(k.to_string(), v.to_string());
    }
    pub fn set_bool(&mut self, k: &str, v: bool) {
        self.set(k, if v { "1" } else { "0" });
    }

    // Typed accessors for the common keys.
    pub fn accent_id(&self) -> &str {
        self.str_or("accent", "lavender")
    }
    pub fn accent(&self) -> Accent {
        accent_by_id(self.accent_id())
    }
    pub fn highlight(&self) -> Color {
        self.get("highlight").and_then(|h| u32::from_str_radix(h.trim_start_matches('#'), 16).ok()).map(rgb_hex).unwrap_or(rgb(0xCC, 0xCC, 0xFF))
    }
    pub fn pattern_id(&self) -> &str {
        self.str_or("pattern", "neo-emboss")
    }
    pub fn wallpaper(&self) -> Option<PathBuf> {
        self.get("wallpaper").filter(|s| !s.is_empty()).map(PathBuf::from)
    }
    /// tile | center | fill | fit | stretch
    pub fn wallpaper_mode(&self) -> &str {
        self.str_or("wallpaper-mode", "fill")
    }
    pub fn collapse_on_double_click(&self) -> bool {
        self.bool_or("collapse-double-click", true)
    }
    pub fn window_sounds(&self) -> bool {
        self.bool_or("window-sounds", true)
    }
    pub fn alert_sound(&self) -> &str {
        self.str_or("alert-sound", "platinum")
    }
    pub fn clock_24h(&self) -> bool {
        self.bool_or("clock-24h", false)
    }
    pub fn clock_seconds(&self) -> bool {
        self.bool_or("clock-seconds", false)
    }
    pub fn clock_show_date(&self) -> bool {
        self.bool_or("clock-date", false)
    }
    pub fn clock_visible(&self) -> bool {
        self.bool_or("clock-visible", true)
    }
    pub fn menu_blinks(&self) -> i64 {
        self.int_or("menu-blinks", 1).clamp(0, 3)
    }
    pub fn caret_blink_ms(&self) -> i64 {
        self.int_or("caret-blink-ms", 530)
    }
    pub fn double_click_ms(&self) -> i64 {
        self.int_or("double-click-ms", 400)
    }
    pub fn scale(&self) -> crate::Scale {
        crate::Scale::parse(self.str_or("scale", "1"))
    }
    pub fn smart_scrolling(&self) -> bool {
        self.bool_or("smart-scrolling", true)
    }
    pub fn live_drag(&self) -> bool {
        self.bool_or("live-drag", true)
    }
    pub fn app_layers(&self) -> bool {
        self.bool_or("app-layers", true)
    }
    pub fn show_desktop_icons(&self) -> bool {
        self.bool_or("desktop-icons", true)
    }
    pub fn grow_box(&self) -> bool {
        self.bool_or("grow-box", true)
    }
}

/// Where the built-in alert/window sounds are looked up.
pub fn sound_dirs() -> Vec<PathBuf> {
    let mut v = vec![data_dir().join("sounds")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            v.push(dir.join("../share/neoos9/sounds"));
            v.push(dir.join("../../assets/sounds"));
        }
    }
    v.push(PathBuf::from("/usr/local/share/neoos9/sounds"));
    v.push(PathBuf::from("/usr/share/neoos9/sounds"));
    v
}

pub fn find_sound(name: &str) -> Option<PathBuf> {
    sound_dirs().into_iter().map(|d| d.join(format!("{name}.wav"))).find(|p| p.exists())
}

pub fn sound_names() -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for d in sound_dirs() {
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().and_then(|e| e.to_str()) == Some("wav") {
                    if let Some(s) = p.file_stem().and_then(|s| s.to_str()) {
                        if !v.iter().any(|x| x == s) {
                            v.push(s.to_string());
                        }
                    }
                }
            }
        }
    }
    v.sort();
    v
}

/// Play a named sound (alert sounds; see `sound` for the theme sounds).
pub fn play_sound(name: &str) {
    if let Some(path) = find_sound(name) {
        crate::sound::play_file(&path);
    }
}
