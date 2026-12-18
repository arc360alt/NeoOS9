//! Bitmap fonts in the `.pfont` text format (see assets/fonts/*.pfont).
//!
//! "char C ADVANCE TOP" introduces a glyph; the rows that follow start at
//! row TOP relative to the baseline (0 = baseline row, negative above) and
//! are ADVANCE characters wide, '#' ink and '.' blank. "mark NAME" defines
//! an accent used to compose accented Latin letters.

use crate::canvas::{Canvas, Color};
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Debug, Default)]
pub struct Glyph {
    pub advance: i32,
    /// Row of the first bitmap row relative to the baseline.
    pub top: i32,
    pub w: i32,
    pub rows: Vec<Vec<bool>>,
    /// Columns between the pen and the first bitmap column.
    pub left: i32,
    /// Anti-aliased coverage, row-major (w × rows), for scalable fonts.
    pub alpha: Vec<u8>,
}

impl Glyph {
    /// Leftmost and rightmost ink columns, or None for blank glyphs.
    pub fn ink(&self) -> Option<(i32, i32)> {
        let mut l = i32::MAX;
        let mut r = i32::MIN;
        for row in &self.rows {
            for (x, &b) in row.iter().enumerate() {
                if b {
                    l = l.min(x as i32);
                    r = r.max(x as i32);
                }
            }
        }
        if l == i32::MAX {
            None
        } else {
            Some((l + self.left, r + self.left))
        }
    }
    fn top_ink_row(&self) -> i32 {
        for (i, row) in self.rows.iter().enumerate() {
            if row.iter().any(|&b| b) {
                return self.top + i as i32;
            }
        }
        0
    }
}

#[derive(Default)]
pub struct Font {
    pub name: String,
    pub height: i32,
    pub baseline: i32,
    pub cap: i32,
    pub xheight: i32,
    accent_gap: i32,
    glyphs: HashMap<char, Glyph>,
    marks: HashMap<String, Vec<Vec<bool>>>,
    /// Scalable fonts: the outline font and pixel size, to render characters
    /// outside the pre-made ranges (icons, CJK…) the first time they're drawn.
    src: Option<(std::sync::Arc<fontdue::Font>, f32)>,
    lazy: std::sync::Mutex<HashMap<char, Option<&'static Glyph>>>,
}

impl std::fmt::Debug for Font {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("Font").field("name", &self.name).field("height", &self.height).finish()
    }
}

fn parse_char(tok: &str) -> Option<char> {
    if tok == "space" {
        return Some(' ');
    }
    if let Some(hex) = tok.strip_prefix("U+") {
        return u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
    }
    let mut it = tok.chars();
    let c = it.next()?;
    if it.next().is_none() {
        Some(c)
    } else {
        None
    }
}

/// Decompositions for the accented letters we compose: (letter, base, mark).
const COMPOSE: &[(char, char, &str)] = &[
    ('À', 'A', "grave"), ('Á', 'A', "acute"), ('Â', 'A', "circumflex"), ('Ã', 'A', "tilde"), ('Ä', 'A', "diaeresis"), ('Å', 'A', "ring"),
    ('Ç', 'C', "cedilla"), ('È', 'E', "grave"), ('É', 'E', "acute"), ('Ê', 'E', "circumflex"), ('Ë', 'E', "diaeresis"),
    ('Ì', 'I', "grave"), ('Í', 'I', "acute"), ('Î', 'I', "circumflex"), ('Ï', 'I', "diaeresis"), ('Ñ', 'N', "tilde"),
    ('Ò', 'O', "grave"), ('Ó', 'O', "acute"), ('Ô', 'O', "circumflex"), ('Õ', 'O', "tilde"), ('Ö', 'O', "diaeresis"),
    ('Ù', 'U', "grave"), ('Ú', 'U', "acute"), ('Û', 'U', "circumflex"), ('Ü', 'U', "diaeresis"), ('Ý', 'Y', "acute"),
    ('à', 'a', "grave"), ('á', 'a', "acute"), ('â', 'a', "circumflex"), ('ã', 'a', "tilde"), ('ä', 'a', "diaeresis"), ('å', 'a', "ring"),
    ('ç', 'c', "cedilla"), ('è', 'e', "grave"), ('é', 'e', "acute"), ('ê', 'e', "circumflex"), ('ë', 'e', "diaeresis"),
    ('ì', 'ı', "grave"), ('í', 'ı', "acute"), ('î', 'ı', "circumflex"), ('ï', 'ı', "diaeresis"), ('ñ', 'n', "tilde"),
    ('ò', 'o', "grave"), ('ó', 'o', "acute"), ('ô', 'o', "circumflex"), ('õ', 'o', "tilde"), ('ö', 'o', "diaeresis"),
    ('ù', 'u', "grave"), ('ú', 'u', "acute"), ('û', 'u', "circumflex"), ('ü', 'u', "diaeresis"), ('ý', 'y', "acute"), ('ÿ', 'y', "diaeresis"),
    ('Ÿ', 'Y', "diaeresis"),
];

impl Font {
    pub fn parse(src: &str) -> Font {
        let mut f = Font { height: 16, baseline: 12, accent_gap: 1, ..Default::default() };
        enum Cur {
            None,
            Glyph(char),
            Mark(String),
        }
        let mut cur = Cur::None;
        for line in src.lines() {
            let t = line.trim_end();
            if t.starts_with(';') {
                continue;
            }
            if t.is_empty() {
                cur = Cur::None;
                continue;
            }
            let is_row = t.chars().all(|c| c == '#' || c == '.');
            if is_row {
                let row: Vec<bool> = t.chars().map(|c| c == '#').collect();
                match &cur {
                    Cur::Glyph(c) => {
                        if let Some(g) = f.glyphs.get_mut(c) {
                            g.w = g.w.max(row.len() as i32);
                            g.rows.push(row);
                        }
                    }
                    Cur::Mark(n) => {
                        f.marks.entry(n.clone()).or_default().push(row);
                    }
                    Cur::None => {}
                }
                continue;
            }
            let mut parts = t.split_whitespace();
            let key = parts.next().unwrap_or("");
            let rest: Vec<&str> = parts.collect();
            let num = |i: usize| rest.get(i).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
            match key {
                "font" => f.name = rest.join(" "),
                "height" => f.height = num(0),
                "baseline" => f.baseline = num(0),
                "cap" => f.cap = num(0),
                "xheight" => f.xheight = num(0),
                "accent-gap" => f.accent_gap = num(0),
                "char" => {
                    if let Some(c) = rest.first().and_then(|s| parse_char(s)) {
                        f.glyphs.insert(c, Glyph { advance: num(1), top: num(2), w: 0, rows: vec![], ..Default::default() });
                        cur = Cur::Glyph(c);
                    } else {
                        cur = Cur::None;
                    }
                }
                "mark" => {
                    let n = rest.first().copied().unwrap_or("").to_string();
                    f.marks.insert(n.clone(), vec![]);
                    cur = Cur::Mark(n);
                }
                _ => cur = Cur::None,
            }
        }
        f.compose_all();
        f.add_fallbacks();
        f
    }

    fn compose_all(&mut self) {
        for &(ch, base, mark) in COMPOSE {
            if self.glyphs.contains_key(&ch) {
                continue;
            }
            let base_g = match self.glyphs.get(&base).or_else(|| if base == 'ı' { self.glyphs.get(&'i') } else { None }) {
                Some(g) => g.clone(),
                None => continue,
            };
            let m = match self.marks.get(mark) {
                Some(m) if !m.is_empty() => m.clone(),
                _ => continue,
            };
            let mw = m.iter().map(|r| r.len()).max().unwrap_or(0) as i32;
            let (il, ir) = base_g.ink().unwrap_or((0, base_g.advance - 1));
            let mx = il + ((ir - il + 1) - mw) / 2;
            // Grid spanning from min top to max bottom.
            let below = mark == "cedilla";
            let mut g = base_g.clone();
            if below {
                let bottom = g.top + g.rows.len() as i32; // first row below glyph
                let start = bottom.max(1);
                while g.top + (g.rows.len() as i32) < start + m.len() as i32 {
                    g.rows.push(vec![false; g.w as usize]);
                }
                for (j, row) in m.iter().enumerate() {
                    let y = (start - g.top) as usize + j;
                    for (i, &b) in row.iter().enumerate() {
                        let x = mx + i as i32;
                        if b && x >= 0 && (x as usize) < g.rows[y].len() {
                            g.rows[y][x as usize] = true;
                        }
                    }
                }
            } else {
                let ink_top = if base == 'ı' { -self.xheight + 1 } else { base_g.top_ink_row() };
                let mtop = ink_top - self.accent_gap - m.len() as i32;
                while g.top > mtop {
                    g.rows.insert(0, vec![false; g.w as usize]);
                    g.top -= 1;
                }
                for (j, row) in m.iter().enumerate() {
                    let y = (mtop - g.top) as usize + j;
                    for (i, &b) in row.iter().enumerate() {
                        let x = mx + i as i32;
                        if b && x >= 0 && (x as usize) < g.rows[y].len() {
                            g.rows[y][x as usize] = true;
                        }
                    }
                }
            }
            self.glyphs.insert(ch, g);
        }
    }

    fn add_fallbacks(&mut self) {
        // Characters the fonts lack that menus and lists use.
        let pairs = [('\u{00A0}', ' '), ('\u{2010}', '-'), ('\u{2011}', '-'), ('\u{2212}', '-'), ('\u{2032}', '\''), ('\u{00B4}', '\'')];
        for (c, base) in pairs {
            if !self.glyphs.contains_key(&c) {
                if let Some(g) = self.glyphs.get(&base).cloned() {
                    self.glyphs.insert(c, g);
                }
            }
        }
        // Symbols drawn here, sized to the font.
        let big = self.cap >= 9;
        let xh = self.xheight;
        let cap = self.cap;
        self.add_bitmap('·', 4, -(xh / 2) - 1, &[".##", ".##"]);
        if big {
            self.add_bitmap('×', 7, -6, &["#...#", ".#.#.", "..#..", ".#.#.", "#...#"]);
            self.add_bitmap('▸', 6, -7, &["#...", "##..", "###.", "####", "###.", "##..", "#..."]);
            self.add_bitmap('⌘', 10, -(cap - 1), &[".##...##.", "#..#.#..#", "#..#.#..#", ".#######.", "...#.#...", ".#######.", "#..#.#..#", "#..#.#..#", ".##...##."]);
            self.add_bitmap('→', 9, -6, &[".....#..", "......#.", "########", "......#.", ".....#.."]);
            self.add_bitmap('€', 8, -(cap - 1), &["...####", "..#....", ".#.....", "#####..", ".#.....", "#####..", ".#.....", "..#....", "...####"]);
        } else {
            self.add_bitmap('×', 6, -5, &["#...#", ".#.#.", "..#..", ".#.#.", "#...#"]);
            self.add_bitmap('▸', 5, -6, &["#...", "##..", "###.", "##..", "#..."]);
            self.add_bitmap('⌘', 8, -(cap - 1), &[".#...#.", "#.#.#.#", ".#####.", "..#.#..", ".#####.", "#.#.#.#", ".#...#."]);
            self.add_bitmap('→', 8, -5, &["....#..", ".....#.", "#######", ".....#.", "....#.."]);
            self.add_bitmap('©', 9, -(cap - 1), &["..###..", ".#...#.", "#..##.#", "#.#...#", "#.#...#", "#..##.#", ".#...#.", "..###.."]);
            self.add_bitmap('€', 7, -(cap - 1), &["..###", ".#...", "####.", ".#...", "####.", ".#...", "..###"]);
        }
    }

    fn add_bitmap(&mut self, c: char, advance: i32, top: i32, rows: &[&str]) {
        if self.glyphs.contains_key(&c) {
            return;
        }
        let rows: Vec<Vec<bool>> = rows.iter().map(|r| r.chars().map(|ch| ch == '#').collect()).collect();
        let w = rows.iter().map(|r| r.len()).max().unwrap_or(0) as i32;
        self.glyphs.insert(c, Glyph { advance, top, w, rows, ..Default::default() });
    }

    fn missing_glyph(&self) -> Glyph {
        // A hollow box the size of a lower-case letter.
        let w = 6;
        let h = self.xheight.max(5);
        let mut rows = vec![vec![false; w as usize]; h as usize];
        for (y, row) in rows.iter_mut().enumerate() {
            for (x, px) in row.iter_mut().enumerate().take(w as usize - 1) {
                *px = y == 0 || y == h as usize - 1 || x == 0 || x == w as usize - 2;
            }
        }
        Glyph { advance: w, top: -(h - 1), w, rows, ..Default::default() }
    }

    pub fn has(&self, c: char) -> bool {
        self.glyph(c).is_some()
    }

    /// The glyph for `c`. Scalable fonts make glyphs they don't have yet on
    /// first use, from the font itself or the symbol fallbacks.
    pub fn glyph(&self, c: char) -> Option<&Glyph> {
        if let Some(g) = self.glyphs.get(&c) {
            return Some(g);
        }
        let (tf, size) = self.src.as_ref()?;
        if (c as u32) < 0x20 {
            return None;
        }
        let mut m = self.lazy.lock().unwrap();
        if let Some(g) = m.get(&c) {
            return *g;
        }
        let g = raster_glyph(tf, c, *size).map(|g| &*Box::leak(Box::new(g)));
        m.insert(c, g);
        g
    }

    fn advance_of(&self, c: char) -> i32 {
        match c {
            '\t' => self.glyphs.get(&' ').map(|g| g.advance * 4).unwrap_or(16),
            _ => match self.glyph(c) {
                Some(g) => g.advance,
                None => {
                    if let Some(g) = self.glyphs.get(&c.to_ascii_uppercase()).filter(|_| c.is_ascii()) {
                        g.advance
                    } else {
                        6
                    }
                }
            },
        }
    }

    /// Total advance of a string.
    pub fn width(&self, s: &str) -> i32 {
        s.chars().map(|c| self.advance_of(c)).sum()
    }

    /// Advance of a string drawn with synthesized bold (QuickDraw added one
    /// pixel per character).
    pub fn width_bold(&self, s: &str) -> i32 {
        s.chars().map(|c| self.advance_of(c) + 1).sum()
    }

    /// Ink extent (left, right inclusive) relative to the pen start.
    pub fn ink(&self, s: &str) -> Option<(i32, i32)> {
        let mut x = 0;
        let mut l = i32::MAX;
        let mut r = i32::MIN;
        for c in s.chars() {
            if let Some(g) = self.glyph(c) {
                if let Some((gl, gr)) = g.ink() {
                    l = l.min(x + gl);
                    r = r.max(x + gr);
                }
            } else if c != ' ' && c != '\t' {
                l = l.min(x);
                r = r.max(x + 4);
            }
            x += self.advance_of(c);
        }
        if l == i32::MAX {
            None
        } else {
            Some((l, r))
        }
    }

    /// Ink width, or 0 for blank strings.
    pub fn ink_width(&self, s: &str) -> i32 {
        self.ink(s).map(|(l, r)| r - l + 1).unwrap_or(0)
    }

    fn draw_glyph(&self, cv: &mut Canvas, g: &Glyph, x: i32, baseline: i32, color: Color, italic: bool) {
        let x = x + g.left;
        let color = crate::canvas::ink(color);
        let smooth = self.src.as_ref().is_some_and(|s| s.1 >= crate::canvas::smooth_min() as f32);
        if !g.alpha.is_empty() && smooth {
            let rgb = color & 0x00FF_FFFF;
            for j in 0..g.rows.len() {
                let y = baseline + g.top + j as i32;
                let shift = if italic { -(g.top + j as i32) / 4 } else { 0 };
                for i in 0..g.w as usize {
                    let a = g.alpha[j * g.w as usize + i] as u32;
                    if a > 0 {
                        cv.put_raw(x + i as i32 + shift, y, a << 24 | rgb);
                    }
                }
            }
            return;
        }
        for (j, row) in g.rows.iter().enumerate() {
            let y = baseline + g.top + j as i32;
            // QuickDraw italic: shift right one pixel per two rows above the
            // baseline.
            let shift = if italic { -(g.top + j as i32) / 2 } else { 0 };
            for (i, &b) in row.iter().enumerate() {
                if b {
                    cv.put_raw(x + i as i32 + shift, y, color);
                }
            }
        }
    }

    /// Draw text with its pen starting at `x`, on the baseline `baseline`.
    /// Returns the advance.
    pub fn draw(&self, cv: &mut Canvas, x: i32, baseline: i32, s: &str, color: Color) -> i32 {
        self.draw_styled(cv, x, baseline, s, color, Style::default())
    }

    pub fn draw_styled(&self, cv: &mut Canvas, x: i32, baseline: i32, s: &str, color: Color, st: Style) -> i32 {
        let mut pen = x;
        let missing = self.missing_glyph();
        for c in s.chars() {
            let adv = self.advance_of(c) + if st.bold { 1 } else { 0 };
            if c != ' ' && c != '\t' {
                let g = match self.glyph(c) {
                    Some(g) => g,
                    None => &missing,
                };
                self.draw_glyph(cv, g, pen, baseline, color, st.italic);
                if st.bold {
                    self.draw_glyph(cv, g, pen + 1, baseline, color, st.italic);
                }
            }
            pen += adv;
        }
        if st.underline {
            cv.hline(x, pen - 2, baseline + 1, color);
        }
        pen - x
    }

    /// Draw text so its ink starts at `ink_x`.
    pub fn draw_ink_at(&self, cv: &mut Canvas, ink_x: i32, baseline: i32, s: &str, color: Color) {
        let off = self.ink(s).map(|(l, _)| l).unwrap_or(0);
        self.draw(cv, ink_x - off, baseline, s, color);
    }

    /// Draw text centred (by ink) on the column `cx`.
    pub fn draw_centered(&self, cv: &mut Canvas, cx: i32, baseline: i32, s: &str, color: Color) {
        if let Some((l, r)) = self.ink(s) {
            let w = r - l + 1;
            self.draw(cv, cx - w / 2 - l, baseline, s, color);
        }
    }

    /// Shorten `s` with an ellipsis so its advance fits in `max_w`.
    pub fn truncate(&self, s: &str, max_w: i32) -> String {
        if self.width(s) <= max_w {
            return s.to_string();
        }
        let ell = self.advance_of('…');
        let mut out = String::new();
        let mut w = 0;
        for c in s.chars() {
            let a = self.advance_of(c);
            if w + a + ell > max_w {
                break;
            }
            w += a;
            out.push(c);
        }
        out.push('…');
        out
    }

    /// Shorten in the middle ("Long…name.txt"), as the Finder did.
    pub fn truncate_middle(&self, s: &str, max_w: i32) -> String {
        if self.width(s) <= max_w {
            return s.to_string();
        }
        let chars: Vec<char> = s.chars().collect();
        let ell = self.advance_of('…');
        let (mut a, mut b) = (0usize, chars.len());
        let mut w = ell;
        loop {
            let take_left = (a + (chars.len() - b)) % 2 == 0;
            let idx = if take_left { a } else { b - 1 };
            if a >= b {
                break;
            }
            let cw = self.advance_of(chars[idx]);
            if w + cw > max_w {
                break;
            }
            w += cw;
            if take_left {
                a += 1;
            } else {
                b -= 1;
            }
        }
        let mut out: String = chars[..a].iter().collect();
        out.push('…');
        out.extend(chars[b..].iter());
        out
    }

    /// Index of the character boundary closest to pixel offset `px`.
    pub fn index_at(&self, s: &str, px: i32) -> usize {
        let mut x = 0;
        for (i, c) in s.char_indices() {
            let a = self.advance_of(c);
            if px < x + a / 2 {
                return i;
            }
            x += a;
        }
        s.len()
    }

    /// Pixel offset of byte index `idx`.
    pub fn offset_of(&self, s: &str, idx: usize) -> i32 {
        self.width(&s[..idx.min(s.len())])
    }

    /// Word-wrap text to lines no wider than `max_w`.
    pub fn wrap(&self, s: &str, max_w: i32) -> Vec<String> {
        let mut lines = vec![];
        for para in s.split('\n') {
            let mut line = String::new();
            for word in para.split(' ') {
                let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
                if self.width(&candidate) <= max_w || line.is_empty() {
                    line = candidate;
                } else {
                    lines.push(std::mem::take(&mut line));
                    line = word.to_string();
                }
                // Hard-break words wider than the line.
                while self.width(&line) > max_w && line.chars().count() > 1 {
                    let mut w = 0;
                    let mut cut = 0;
                    for (i, c) in line.char_indices() {
                        w += self.advance_of(c);
                        if w > max_w {
                            break;
                        }
                        cut = i + c.len_utf8();
                    }
                    if cut == 0 {
                        break;
                    }
                    lines.push(line[..cut].to_string());
                    line = line[cut..].to_string();
                }
            }
            lines.push(line);
        }
        lines
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

static SYSTEM: OnceLock<Font> = OnceLock::new();
static VIEWS: OnceLock<Font> = OnceLock::new();

/// The system font (Charcoal 12 metrics): menus, titles, buttons.
pub fn system() -> &'static Font {
    SYSTEM.get_or_init(|| Font::parse(include_str!("../../../assets/fonts/platinum-system-12.pfont")))
}

/// The views font (Geneva 9 metrics): icon labels, lists, small text.
pub fn views() -> &'static Font {
    VIEWS.get_or_init(|| Font::parse(include_str!("../../../assets/fonts/platinum-views-9.pfont")))
}

// ---- sized faces ---------------------------------------------------------------

/// A typeface for documents. The Platinum faces are bitmaps drawn at whole
/// multiples of their size; the others are the system's own TrueType or
/// OpenType fonts (found with fontconfig), rasterised at any size.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Face {
    Views,
    System,
    Sans,
    SansBold,
    SansItalic,
    Serif,
    Mono,
    MonoBold,
}

impl Face {
    pub fn is_bitmap(self) -> bool {
        matches!(self, Face::Views | Face::System)
    }
    /// The size a bitmap face is drawn at, at 1×.
    pub fn native(self) -> i32 {
        match self {
            Face::Views => 9,
            Face::System => 12,
            _ => 12,
        }
    }
    fn pattern(self) -> &'static str {
        match self {
            Face::Sans | Face::Views | Face::System => "sans-serif",
            Face::SansBold => "sans-serif:bold",
            Face::SansItalic => "sans-serif:italic",
            Face::Serif => "serif",
            Face::Mono => "monospace",
            Face::MonoBold => "monospace:bold",
        }
    }
    /// The installed font file behind a scalable face.
    pub fn file(self) -> Option<std::path::PathBuf> {
        if self.is_bitmap() {
            return None;
        }
        static FILES: OnceLock<std::sync::Mutex<HashMap<Face, Option<std::path::PathBuf>>>> = OnceLock::new();
        let m = FILES.get_or_init(Default::default);
        if let Some(p) = m.lock().unwrap().get(&self) {
            return p.clone();
        }
        let ok = |p: &std::path::Path| p.is_file() && matches!(p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(), Some("ttf" | "otf"));
        let mut found = std::process::Command::new("fc-match")
            .args(["-f", "%{file}", self.pattern()])
            .output()
            .ok()
            .map(|o| std::path::PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
            .filter(|p| ok(p));
        if found.is_none() {
            // No fontconfig: look for common families.
            let names: &[&str] = match self {
                Face::SansBold => &["DejaVuSans-Bold.ttf", "NotoSans-Bold.ttf", "LiberationSans-Bold.ttf"],
                Face::SansItalic => &["DejaVuSans-Oblique.ttf", "NotoSans-Italic.ttf", "LiberationSans-Italic.ttf"],
                Face::Serif => &["DejaVuSerif.ttf", "NotoSerif-Regular.ttf", "LiberationSerif-Regular.ttf"],
                Face::Mono => &["DejaVuSansMono.ttf", "NotoSansMono-Regular.ttf", "LiberationMono-Regular.ttf"],
                Face::MonoBold => &["DejaVuSansMono-Bold.ttf", "NotoSansMono-Bold.ttf", "LiberationMono-Bold.ttf"],
                _ => &["DejaVuSans.ttf", "NotoSans-Regular.ttf", "LiberationSans-Regular.ttf"],
            };
            found = find_font_file(std::path::Path::new("/usr/share/fonts"), names, 0);
        }
        m.lock().unwrap().insert(self, found.clone());
        found
    }
}

fn find_font_file(dir: &std::path::Path, names: &[&str], depth: u32) -> Option<std::path::PathBuf> {
    if depth > 4 {
        return None;
    }
    let rd = std::fs::read_dir(dir).ok()?;
    let mut sub = vec![];
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            sub.push(p);
        } else if let Some(n) = p.file_name().and_then(|n| n.to_str()) {
            if names.contains(&n) {
                return Some(p);
            }
        }
    }
    sub.into_iter().find_map(|d| find_font_file(&d, names, depth + 1))
}

/// Characters rasterised for scalable faces.
const RANGES: &[(u32, u32)] = &[
    (0x20, 0x7E), (0xA0, 0x17F), (0x370, 0x3CE), (0x400, 0x45F), (0x2010, 0x2027), (0x2030, 0x205E),
    (0x20AC, 0x20AC), (0x2122, 0x2122), (0x2190, 0x21FF), (0x2200, 0x22FF), (0x2318, 0x2318), (0x2500, 0x259F),
    (0x25A0, 0x25FF), (0x2610, 0x2612), (0x2713, 0x2718), (0x2022, 0x2022),
];

fn load_ttf(path: &std::path::Path) -> Option<std::sync::Arc<fontdue::Font>> {
    static LOADED: OnceLock<std::sync::Mutex<HashMap<std::path::PathBuf, Option<std::sync::Arc<fontdue::Font>>>>> = OnceLock::new();
    let lm = LOADED.get_or_init(Default::default);
    let mut m = lm.lock().unwrap();
    if let Some(f) = m.get(path) {
        return f.clone();
    }
    let f = std::fs::read(path).ok().and_then(|d| fontdue::Font::from_bytes(d, fontdue::FontSettings::default()).ok()).map(std::sync::Arc::new);
    m.insert(path.to_path_buf(), f.clone());
    f
}

/// Fonts that fill in characters a face lacks (⌘, arrows, symbols).
fn fallback_fonts() -> &'static [std::sync::Arc<fontdue::Font>] {
    static FB: OnceLock<Vec<std::sync::Arc<fontdue::Font>>> = OnceLock::new();
    FB.get_or_init(|| {
        let mut files: Vec<std::path::PathBuf> = vec![];
        for pat in ["DejaVu Sans", "Noto Sans Symbols2", "Noto Sans Symbols", "Noto Sans Math", "FreeSans", "FreeSerif", "Symbola", "Symbols Nerd Font Mono", "Symbols Nerd Font", "Noto Sans CJK JP", "Noto Sans Mono CJK JP"] {
            let out = std::process::Command::new("fc-match").args(["-f", "%{file}", pat]).output();
            if let Ok(o) = out {
                let p = std::path::PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
                let ok = matches!(p.extension().and_then(|e| e.to_str()), Some("ttf" | "otf" | "TTF" | "OTF"));
                if ok && p.is_file() && !files.contains(&p) {
                    files.push(p);
                }
            }
        }
        files.iter().filter_map(|p| load_ttf(p)).collect()
    })
}

fn rasterize(face: Face, px: i32) -> Option<Font> {
    let path = face.file()?;
    rasterize_file(&path, px)
}

fn rasterize_file(path: &std::path::Path, px: i32) -> Option<Font> {
    let tf = load_ttf(path)?;
    let size = px as f32;
    let lm = tf.horizontal_line_metrics(size)?;
    let mut f = Font {
        name: path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
        height: (lm.ascent - lm.descent + lm.line_gap).ceil() as i32 + 1,
        baseline: lm.ascent.ceil() as i32,
        accent_gap: 1,
        ..Default::default()
    };
    for &(a, b) in RANGES {
        for cp in a..=b {
            let Some(c) = char::from_u32(cp) else { continue };
            if let Some(g) = raster_glyph(&tf, c, size) {
                f.glyphs.insert(c, g);
            }
        }
    }
    f.src = Some((tf.clone(), size));
    f.cap = f.glyphs.get(&'H').map(|g| -g.top).unwrap_or(px * 7 / 10);
    f.xheight = f.glyphs.get(&'x').map(|g| -g.top).unwrap_or(px / 2);
    Some(f)
}

/// One character from `tf`, or from a fallback font that has it.
fn raster_glyph(tf: &std::sync::Arc<fontdue::Font>, c: char, size: f32) -> Option<Glyph> {
    let src = if c == ' ' || tf.lookup_glyph_index(c) != 0 {
        tf
    } else {
        fallback_fonts().iter().find(|f| f.lookup_glyph_index(c) != 0)?
    };
    let (m, cov) = src.rasterize(c, size);
    let w = m.width as i32;
    let h = m.height as i32;
    let rows: Vec<Vec<bool>> = (0..h).map(|y| (0..w).map(|x| cov[(y * w + x) as usize] >= 100).collect()).collect();
    Some(Glyph { advance: m.advance_width.round() as i32, top: -(m.ymin + h), w, rows, left: m.xmin, alpha: cov })
}

/// A bitmap font drawn n times larger.
fn scaled(base: &Font, n: i32) -> Font {
    let mut f = Font {
        name: format!("{} ×{n}", base.name),
        height: base.height * n,
        baseline: base.baseline * n,
        cap: base.cap * n,
        xheight: base.xheight * n,
        accent_gap: base.accent_gap * n,
        ..Default::default()
    };
    for (c, g) in &base.glyphs {
        let rows: Vec<Vec<bool>> = g.rows.iter().flat_map(|r| {
            let wide: Vec<bool> = r.iter().flat_map(|&b| std::iter::repeat(b).take(n as usize)).collect();
            std::iter::repeat(wide).take(n as usize)
        }).collect();
        f.glyphs.insert(*c, Glyph { advance: g.advance * n, top: g.top * n, w: g.w * n, rows, left: g.left * n, alpha: vec![] });
    }
    f
}

/// Every installed font family (from fontconfig), sorted by name.
pub fn families() -> Vec<String> {
    let Ok(o) = std::process::Command::new("fc-list").args([":", "family"]).output() else { return vec![] };
    let mut v: Vec<String> = String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| l.split(',').next())
        .map(|f| f.trim().replace("\\-", "-"))
        .filter(|f| !f.is_empty() && !f.starts_with('.'))
        .collect();
    v.sort_by_key(|f| f.to_lowercase());
    v.dedup();
    v
}

/// An installed family by name (regular or bold) at `px` pixels, or None if
/// it isn't a TrueType/OpenType text font. Made once and kept.
pub fn family_sized(family: &str, bold: bool, px: i32) -> Option<&'static Font> {
    type Key = (String, bool, i32);
    static CACHE: OnceLock<std::sync::Mutex<HashMap<Key, Option<&'static Font>>>> = OnceLock::new();
    let px = px.clamp(6, 144);
    let key = (family.to_string(), bold, px);
    let m = CACHE.get_or_init(Default::default);
    if let Some(f) = m.lock().unwrap().get(&key) {
        return *f;
    }
    let pat = format!("{}{}", family.replace('-', "\\-").replace(':', "\\:"), if bold { ":bold" } else { "" });
    let file = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", &pat])
        .output()
        .ok()
        .map(|o| std::path::PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .filter(|p| p.is_file() && matches!(p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(), Some("ttf" | "otf")));
    // Symbol-only fonts (Nerd Font symbols, emoji) have no letters to set
    // text in: None, so callers use a text font (which finds the symbols
    // through the fallbacks anyway).
    let has_letters = |p: &std::path::PathBuf| load_ttf(p).map(|t| t.lookup_glyph_index('a') != 0 && t.lookup_glyph_index('0') != 0).unwrap_or(false);
    let made = file.filter(has_letters).and_then(|p| rasterize_file(&p, px)).map(|f| &*Box::leak(Box::new(f)));
    m.lock().unwrap().insert(key, made);
    made
}

/// The face at (about) `px` pixels. Fonts are made once and kept.
pub fn sized(face: Face, px: i32) -> &'static Font {
    static CACHE: OnceLock<std::sync::Mutex<HashMap<(Face, i32), &'static Font>>> = OnceLock::new();
    let px = px.clamp(6, 144);
    let m = CACHE.get_or_init(Default::default);
    if let Some(f) = m.lock().unwrap().get(&(face, px)) {
        return f;
    }
    let made: &'static Font = if face.is_bitmap() || face.file().is_none() {
        // Missing scalable faces fall back to the Platinum bitmaps.
        let bm = match face {
            Face::Views => Face::Views,
            Face::System | Face::SansBold | Face::MonoBold => Face::System,
            _ if px >= 12 => Face::System,
            _ => Face::Views,
        };
        let n = ((px as f32 / bm.native() as f32).round() as i32).max(1);
        let base = if bm == Face::Views { views() } else { system() };
        if n == 1 {
            base
        } else {
            Box::leak(Box::new(scaled(base, n)))
        }
    } else {
        match rasterize(face, px) {
            Some(f) => Box::leak(Box::new(f)),
            None => if px >= 12 { system() } else { views() },
        }
    };
    m.lock().unwrap().insert((face, px), made);
    made
}
