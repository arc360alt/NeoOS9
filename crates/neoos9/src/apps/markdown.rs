//! Markdown for Scribe: a small CommonMark-style parser, the layout and
//! drawing of the preview, and syntax colours for the editor.

use platinum::font::{self, Face, Font, Style};
use platinum::{gray, Canvas, Color, Image, Rect, BLACK, WHITE};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

// ---- the document model -------------------------------------------------------

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Sty {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
}

#[derive(Clone, Debug)]
pub struct Span {
    pub text: String,
    pub sty: Sty,
    pub url: Option<String>,
    pub image: bool,
}

#[derive(Debug)]
pub enum Block {
    Heading(u8, Vec<Span>),
    Para(Vec<Span>),
    Code(String),
    Quote(Vec<Block>),
    List { ordered: bool, start: u64, items: Vec<ListItem> },
    Rule,
    Table { head: Vec<Vec<Span>>, rows: Vec<Vec<Vec<Span>>> },
}

#[derive(Debug)]
pub struct ListItem {
    pub task: Option<bool>,
    /// Source line of the item (for ticking task boxes).
    pub line: usize,
    pub blocks: Vec<Block>,
}

type L<'a> = (usize, &'a str);

pub fn parse(text: &str) -> Vec<Block> {
    let lines: Vec<L> = text.split('\n').enumerate().collect();
    parse_lines(&lines)
}

fn indent(s: &str) -> usize {
    s.len() - s.trim_start_matches(' ').len()
}

fn blank(s: &str) -> bool {
    s.trim().is_empty()
}

fn is_rule(s: &str) -> bool {
    if indent(s) > 3 {
        return false;
    }
    let t = s.trim();
    let Some(c) = t.chars().next() else { return false };
    matches!(c, '-' | '*' | '_') && t.chars().filter(|&x| x == c).count() >= 3 && t.chars().all(|x| x == c || x == ' ')
}

fn heading(s: &str) -> Option<(u8, &str)> {
    if indent(s) > 3 {
        return None;
    }
    let t = s.trim_start();
    let n = t.bytes().take_while(|&c| c == b'#').count();
    if n == 0 || n > 6 {
        return None;
    }
    let rest = &t[n..];
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    let mut rest = rest.trim();
    // A closing run of #s after a space.
    let stripped = rest.trim_end_matches('#');
    if stripped.is_empty() || stripped.ends_with(' ') {
        rest = stripped.trim_end();
    }
    Some((n as u8, rest))
}

/// (ordered, number, offset of the content)
fn list_marker(s: &str) -> Option<(bool, u64, usize)> {
    let ind = indent(s);
    if ind > 3 {
        return None;
    }
    let t = &s[ind..];
    let b = t.as_bytes();
    let (ordered, num, mlen) = if matches!(b.first(), Some(b'-' | b'*' | b'+')) {
        (false, 0, 1)
    } else {
        let d = b.iter().take_while(|c| c.is_ascii_digit()).count();
        if d == 0 || d > 9 || !matches!(b.get(d), Some(b'.' | b')')) {
            return None;
        }
        (true, t[..d].parse().unwrap_or(1), d + 1)
    };
    match b.get(mlen) {
        None => Some((ordered, num, ind + mlen)),
        Some(b' ') => {
            let sp = t[mlen..].bytes().take_while(|&c| c == b' ').count();
            let sp = if sp > 4 { 1 } else { sp };
            Some((ordered, num, ind + mlen + sp))
        }
        _ => None,
    }
}

fn fence(s: &str) -> Option<(u8, usize)> {
    if indent(s) > 3 {
        return None;
    }
    let t = s.trim_start().as_bytes();
    let c = *t.first()?;
    if c != b'`' && c != b'~' {
        return None;
    }
    let n = t.iter().take_while(|&&x| x == c).count();
    (n >= 3).then_some((c, n))
}

fn split_row(s: &str) -> Vec<&str> {
    let t = s.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    let mut cells = vec![];
    let mut start = 0;
    let b = t.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' {
            i += 2;
            continue;
        }
        if b[i] == b'|' {
            cells.push(t[start..i].trim());
            start = i + 1;
        }
        i += 1;
    }
    cells.push(t[start.min(t.len())..].trim());
    cells
}

fn table_sep(s: &str) -> Option<usize> {
    let t = s.trim();
    if !t.contains('-') || !t.chars().all(|c| matches!(c, '|' | ':' | '-' | ' ')) || !(t.contains('|') || t.starts_with(':')) {
        return None;
    }
    let cells = split_row(t);
    cells.iter().all(|c| c.contains('-')).then_some(cells.len())
}

fn quote_line(s: &str) -> Option<&str> {
    if indent(s) > 3 {
        return None;
    }
    let t = s.trim_start().strip_prefix('>')?;
    Some(t.strip_prefix(' ').unwrap_or(t))
}

fn starts_block(s: &str) -> bool {
    heading(s).is_some() || fence(s).is_some() || is_rule(s) || quote_line(s).is_some() || list_marker(s).is_some()
}

fn parse_lines(lines: &[L]) -> Vec<Block> {
    let mut out = vec![];
    let n = lines.len();
    let mut i = 0;
    while i < n {
        let s = lines[i].1;
        if blank(s) {
            i += 1;
            continue;
        }
        if let Some((ch, len)) = fence(s) {
            let ind = indent(s);
            let mut code = String::new();
            i += 1;
            while i < n {
                let t = lines[i].1;
                if let Some((c2, n2)) = fence(t) {
                    if c2 == ch && n2 >= len && t.trim()[n2..].trim().is_empty() {
                        i += 1;
                        break;
                    }
                }
                let strip = indent(t).min(ind);
                code.push_str(&t[strip..]);
                code.push('\n');
                i += 1;
            }
            out.push(Block::Code(code.trim_end_matches('\n').to_string()));
            continue;
        }
        if let Some((lvl, t)) = heading(s) {
            out.push(Block::Heading(lvl, inline(t)));
            i += 1;
            continue;
        }
        if is_rule(s) {
            out.push(Block::Rule);
            i += 1;
            continue;
        }
        if indent(s) >= 4 {
            let mut code: Vec<&str> = vec![];
            while i < n && (blank(lines[i].1) || indent(lines[i].1) >= 4) {
                code.push(lines[i].1.get(4..).unwrap_or(""));
                i += 1;
            }
            while code.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
                code.pop();
            }
            out.push(Block::Code(code.join("\n")));
            continue;
        }
        if quote_line(s).is_some() {
            let mut inner: Vec<L> = vec![];
            while i < n {
                let t = lines[i].1;
                if let Some(q) = quote_line(t) {
                    inner.push((lines[i].0, q));
                } else if !blank(t) && !starts_block(t) && inner.last().map(|l| !blank(l.1)).unwrap_or(false) {
                    inner.push((lines[i].0, t)); // lazy continuation
                } else {
                    break;
                }
                i += 1;
            }
            out.push(Block::Quote(parse_lines(&inner)));
            continue;
        }
        if let Some((ordered, start, _)) = list_marker(s) {
            let mut items = vec![];
            while i < n {
                let Some((o2, _, off)) = list_marker(lines[i].1) else { break };
                if o2 != ordered {
                    break;
                }
                let line = lines[i].0;
                let first = lines[i].1.get(off..).unwrap_or("");
                let mut content: Vec<L> = vec![(line, first)];
                i += 1;
                let mut prev_blank = false;
                while i < n {
                    let t = lines[i].1;
                    if blank(t) {
                        let mut j = i;
                        while j < n && blank(lines[j].1) {
                            j += 1;
                        }
                        if j < n && indent(lines[j].1) >= off {
                            for k in i..j {
                                content.push((lines[k].0, ""));
                            }
                            i = j;
                            prev_blank = true;
                            continue;
                        }
                        break;
                    }
                    if indent(t) >= off {
                        content.push((lines[i].0, &t[off..]));
                        i += 1;
                        prev_blank = false;
                        continue;
                    }
                    if prev_blank || starts_block(t) {
                        break;
                    }
                    content.push((lines[i].0, t.trim_start()));
                    i += 1;
                }
                let mut task = None;
                if let Some(f) = content.first_mut() {
                    let t = f.1;
                    let lower = t.get(..3).map(|p| p.to_ascii_lowercase());
                    if (lower.as_deref() == Some("[ ]") || lower.as_deref() == Some("[x]")) && (t.len() == 3 || t.as_bytes()[3] == b' ') {
                        task = Some(lower.as_deref() == Some("[x]"));
                        f.1 = t.get(4..).unwrap_or("");
                    }
                }
                items.push(ListItem { task, line, blocks: parse_lines(&content) });
                let mut j = i;
                while j < n && blank(lines[j].1) {
                    j += 1;
                }
                if j < n && list_marker(lines[j].1).map(|m| m.0 == ordered).unwrap_or(false) {
                    i = j;
                } else {
                    break;
                }
            }
            out.push(Block::List { ordered, start, items });
            continue;
        }
        if s.contains('|') && i + 1 < n {
            if let Some(cols) = table_sep(lines[i + 1].1) {
                let head_cells = split_row(s);
                if head_cells.len() == cols {
                    let head = head_cells.iter().map(|c| inline(c)).collect();
                    let mut rows = vec![];
                    i += 2;
                    while i < n && !blank(lines[i].1) && lines[i].1.contains('|') {
                        let mut cells: Vec<Vec<Span>> = split_row(lines[i].1).iter().map(|c| inline(c)).collect();
                        cells.resize(cols, vec![]);
                        rows.push(cells);
                        i += 1;
                    }
                    out.push(Block::Table { head, rows });
                    continue;
                }
            }
        }
        // A paragraph, or a setext heading.
        let mut para = String::new();
        let mut setext = 0u8;
        while i < n {
            let t = lines[i].1;
            if blank(t) {
                break;
            }
            if !para.is_empty() {
                let tt = t.trim();
                if indent(t) <= 3 && tt.bytes().all(|c| c == b'=') {
                    setext = 1;
                    i += 1;
                    break;
                }
                if indent(t) <= 3 && tt.bytes().all(|c| c == b'-') {
                    setext = 2;
                    i += 1;
                    break;
                }
                if starts_block(t) {
                    break;
                }
            }
            let hard = t.ends_with("  ") || t.ends_with('\\');
            if !para.is_empty() && !para.ends_with('\n') {
                para.push(' ');
            }
            para.push_str(t.trim().trim_end_matches('\\'));
            if hard {
                para.push('\n');
            }
            i += 1;
        }
        let spans = inline(para.trim_end_matches('\n'));
        out.push(if setext > 0 { Block::Heading(setext, spans) } else { Block::Para(spans) });
    }
    out
}

// ---- inline text -------------------------------------------------------------

pub fn inline(s: &str) -> Vec<Span> {
    let mut out: Vec<Span> = vec![];
    parse_inline(s, Sty::default(), None, &mut out);
    // Merge neighbours with the same style.
    let mut merged: Vec<Span> = vec![];
    for sp in out {
        if let Some(last) = merged.last_mut() {
            if last.sty == sp.sty && last.url == sp.url && !last.image && !sp.image {
                last.text.push_str(&sp.text);
                continue;
            }
        }
        merged.push(sp);
    }
    merged
}

fn push(out: &mut Vec<Span>, text: &str, sty: Sty, url: Option<&str>) {
    if !text.is_empty() {
        out.push(Span { text: text.to_string(), sty, url: url.map(String::from), image: false });
    }
}

/// Where a closing run of `n` `d`s ends the emphasis that opens at `from`.
fn find_close(s: &str, from: usize, d: u8, n: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut j = from;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            b'`' => {
                let r = b[j..].iter().take_while(|&&c| c == b'`').count();
                let tick = "`".repeat(r);
                match s[j + r..].find(&tick) {
                    Some(k) => j = j + r + k + r,
                    None => j += r,
                }
            }
            c if c == d => {
                let r = b[j..].iter().take_while(|&&c| c == d).count();
                let before_ok = j > from && !b[j - 1].is_ascii_whitespace();
                let after_ok = d != b'_' || b.get(j + r).map(|c| !c.is_ascii_alphanumeric()).unwrap_or(true);
                if r >= n && before_ok && after_ok && (r == n || n == 3 || r <= 3) {
                    return Some(j + r - n);
                }
                j += r;
            }
            _ => j += 1,
        }
    }
    None
}

fn bracket_end(s: &str, open: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut depth = 0;
    let mut j = open;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 1,
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(j);
                }
            }
            _ => {}
        }
        j += 1;
    }
    None
}

fn paren_end(s: &str, open: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut depth = 0;
    for (j, &c) in b.iter().enumerate().skip(open) {
        match c {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(j);
                }
            }
            b'\n' => return None,
            _ => {}
        }
    }
    None
}

fn link_target(raw: &str) -> String {
    // Drop an optional title: (url "title")
    let t = raw.trim();
    let t = t.strip_prefix('<').and_then(|t| t.strip_suffix('>')).unwrap_or(t);
    t.split_once(" \"").map(|(u, _)| u).unwrap_or(t).trim().to_string()
}

fn parse_inline(s: &str, sty: Sty, url: Option<&str>, out: &mut Vec<Span>) {
    let b = s.as_bytes();
    let mut i = 0;
    let mut lit = 0;
    while i < b.len() {
        let c = b[i];
        let prev_alnum = i > 0 && b[i - 1].is_ascii_alphanumeric();
        match c {
            b'\\' if i + 1 < b.len() && b[i + 1].is_ascii_punctuation() => {
                push(out, &s[lit..i], sty, url);
                lit = i + 1;
                i += 2;
            }
            b'`' => {
                let r = b[i..].iter().take_while(|&&c| c == b'`').count();
                let tick = "`".repeat(r);
                if let Some(k) = s[i + r..].find(&tick) {
                    push(out, &s[lit..i], sty, url);
                    let inner = &s[i + r..i + r + k];
                    let inner = if inner.len() > 2 && inner.starts_with(' ') && inner.ends_with(' ') { &inner[1..inner.len() - 1] } else { inner };
                    push(out, &inner.replace('\n', " "), Sty { code: true, ..sty }, url);
                    i = i + r + k + r;
                    lit = i;
                } else {
                    i += r;
                }
            }
            b'*' | b'_' if !(c == b'_' && prev_alnum) && !sty.code => {
                let r = b[i..].iter().take_while(|&&x| x == c).count();
                let n = r.min(3);
                let opens = b.get(i + r).map(|x| !x.is_ascii_whitespace()).unwrap_or(false);
                if let Some(j) = opens.then(|| find_close(s, i + n, c, n)).flatten() {
                    push(out, &s[lit..i + (r - n)], sty, url);
                    let inner = Sty { bold: sty.bold || n >= 2, italic: sty.italic || n != 2, ..sty };
                    parse_inline(&s[i + r..j], inner, url, out);
                    i = j + n;
                    lit = i;
                } else {
                    i += r;
                }
            }
            b'~' if b.get(i + 1) == Some(&b'~') => {
                if let Some(k) = s[i + 2..].find("~~") {
                    push(out, &s[lit..i], sty, url);
                    parse_inline(&s[i + 2..i + 2 + k], Sty { strike: true, ..sty }, url, out);
                    i = i + 2 + k + 2;
                    lit = i;
                } else {
                    i += 2;
                }
            }
            b'!' if b.get(i + 1) == Some(&b'[') => {
                if let Some(close) = bracket_end(s, i + 1) {
                    if b.get(close + 1) == Some(&b'(') {
                        if let Some(pe) = paren_end(s, close + 1) {
                            push(out, &s[lit..i], sty, url);
                            out.push(Span { text: s[i + 2..close].to_string(), sty, url: Some(link_target(&s[close + 2..pe])), image: true });
                            i = pe + 1;
                            lit = i;
                            continue;
                        }
                    }
                }
                i += 1;
            }
            b'[' if url.is_none() => {
                if let Some(close) = bracket_end(s, i) {
                    if b.get(close + 1) == Some(&b'(') {
                        if let Some(pe) = paren_end(s, close + 1) {
                            push(out, &s[lit..i], sty, url);
                            let target = link_target(&s[close + 2..pe]);
                            parse_inline(&s[i + 1..close], sty, Some(&target), out);
                            i = pe + 1;
                            lit = i;
                            continue;
                        }
                    }
                }
                i += 1;
            }
            b'<' if url.is_none() => {
                let rest = &s[i + 1..];
                if rest.starts_with("http://") || rest.starts_with("https://") || rest.starts_with("mailto:") {
                    if let Some(k) = rest.find('>') {
                        if !rest[..k].contains(' ') {
                            push(out, &s[lit..i], sty, url);
                            push(out, &rest[..k], sty, Some(&rest[..k]));
                            i = i + 1 + k + 1;
                            lit = i;
                            continue;
                        }
                    }
                }
                i += 1;
            }
            b'h' if url.is_none() && !prev_alnum && (s[i..].starts_with("http://") || s[i..].starts_with("https://")) => {
                let end = s[i..].find(|c: char| c.is_whitespace() || c == '<' || c == '>').map(|k| i + k).unwrap_or(s.len());
                let mut e = end;
                while e > i && matches!(b[e - 1], b'.' | b',' | b')' | b';' | b':' | b'!' | b'?' | b'"' | b'\'') {
                    e -= 1;
                }
                push(out, &s[lit..i], sty, url);
                push(out, &s[i..e], sty, Some(&s[i..e]));
                i = e;
                lit = i;
            }
            _ => i += 1,
        }
    }
    push(out, &s[lit..], sty, url);
}

// ---- layout --------------------------------------------------------------------

pub const LINK: Color = 0xFF00_33CC;
const CODE_BG: Color = 0xFFEE_EEEE;

pub enum Item {
    Text { x: i32, y: i32, s: String, f: &'static Font, color: Color, synth: Style, strike: bool },
    Fill(Rect, Color),
    Frame(Rect, Color),
    Check { r: Rect, on: bool },
    Bullet { r: Rect, level: usize },
    Img { r: Rect, key: PathBuf },
}

#[derive(Default)]
pub struct Layout {
    pub items: Vec<Item>,
    pub height: i32,
    pub links: Vec<(Rect, String)>,
    pub checks: Vec<(Rect, usize)>,
    pub key: (u64, i32, i32, u8),
}

/// The fonts of a preview.
pub struct Fonts {
    pub body: &'static Font,
    pub bold: Option<&'static Font>,
    pub italic: Option<&'static Font>,
    pub code: &'static Font,
    pub heads: [&'static Font; 6],
}

impl Fonts {
    /// `face` is the document's face; the preview follows its style.
    pub fn new(face: Face, size: i32) -> Fonts {
        let sz = |k: f32| ((size as f32) * k).round() as i32;
        if face.is_bitmap() {
            // The Platinum bitmaps: Charcoal-style headings, QuickDraw styles.
            let body = font::sized(Face::Views, size);
            let h = |k: f32| font::sized(Face::System, sz(k).max(12));
            Fonts { body, bold: None, italic: None, code: body, heads: [h(2.0), h(1.5), h(1.25), h(1.0), h(1.0), h(1.0)] }
        } else {
            let (reg, bold, ital) = if face == Face::Serif { (Face::Serif, Face::SansBold, None) } else { (Face::Sans, Face::SansBold, Some(Face::SansItalic)) };
            let h = |k: f32| font::sized(bold, sz(k));
            Fonts {
                body: font::sized(reg, size),
                bold: Some(font::sized(bold, size)),
                italic: ital.map(|f| font::sized(f, size)),
                code: font::sized(Face::Mono, sz(0.92)),
                heads: [h(2.0), h(1.6), h(1.3), h(1.15), h(1.0), h(0.9)],
            }
        }
    }
}

/// Images the preview has loaded, by path (None: could not be read).
#[derive(Default)]
pub struct Images {
    pub files: HashMap<PathBuf, Option<Image>>,
    pub scaled: HashMap<(PathBuf, i32, i32), Image>,
}

impl Images {
    fn get(&mut self, p: &Path) -> Option<&Image> {
        if !self.files.contains_key(p) {
            let img = neoui::xdg::load_image(p, 256);
            self.files.insert(p.to_path_buf(), img);
        }
        self.files.get(p).and_then(|i| i.as_ref())
    }
    fn draw(&mut self, c: &mut Canvas, key: &Path, r: Rect) {
        let k = (key.to_path_buf(), r.w, r.h);
        if !self.scaled.contains_key(&k) {
            let Some(img) = self.get(key) else { return };
            let s = if img.w == r.w && img.h == r.h { img.clone() } else { img.resized(r.w, r.h) };
            self.scaled.insert(k.clone(), s);
        }
        if let Some(img) = self.scaled.get(&k) {
            c.image(img, r.x, r.y);
        }
    }
}

struct Ctx<'a> {
    f: &'a Fonts,
    base_dir: Option<&'a Path>,
    images: &'a mut Images,
    lay: Layout,
}

/// One word, space or line break in a run of text.
struct Tok {
    s: String,
    f: &'static Font,
    synth: Style,
    color: Color,
    url: Option<String>,
    code: bool,
    strike: bool,
    space: bool,
    br: bool,
    image: Option<(PathBuf, i32, i32)>,
}

impl Tok {
    fn width(&self) -> i32 {
        if let Some((_, w, _)) = &self.image {
            return *w;
        }
        self.f.width(&self.s) + if self.synth.bold { self.s.chars().count() as i32 } else { 0 }
    }
}

impl<'a> Ctx<'a> {
    fn tokens(&mut self, spans: &[Span], base: &'static Font, heading: bool, color: Color, maxw: i32) -> Vec<Tok> {
        let mut toks = vec![];
        for sp in spans {
            if sp.image {
                let path = sp.url.as_deref().filter(|u| !u.contains("://")).map(|u| match self.base_dir {
                    Some(d) if !u.starts_with('/') => d.join(u),
                    _ => PathBuf::from(u),
                });
                if let Some(p) = path {
                    if let Some(img) = self.images.get(&p) {
                        let (mut w, mut h) = (img.w, img.h);
                        if w > maxw {
                            h = h * maxw / w.max(1);
                            w = maxw;
                        }
                        toks.push(Tok { s: String::new(), f: base, synth: Style::default(), color, url: None, code: false, strike: false, space: false, br: false, image: Some((p, w.max(1), h.max(1))) });
                        continue;
                    }
                }
                let alt = if sp.text.is_empty() { "image".to_string() } else { sp.text.clone() };
                toks.push(Tok { s: format!("[{alt}]"), f: base, synth: Style { italic: true, ..Default::default() }, color: gray(6), url: sp.url.clone(), code: false, strike: false, space: false, br: false, image: None });
                continue;
            }
            let st = sp.sty;
            let (f, synth) = if st.code {
                (self.f.code, Style::default())
            } else if heading {
                (base, Style { italic: st.italic, ..Default::default() })
            } else {
                match (st.bold, st.italic, self.f.bold, self.f.italic) {
                    (true, it, Some(b), _) => (b, Style { italic: it, ..Default::default() }),
                    (true, it, None, _) => (base, Style { bold: true, italic: it, ..Default::default() }),
                    (false, true, _, Some(i)) => (i, Style::default()),
                    (false, true, _, None) => (base, Style { italic: true, ..Default::default() }),
                    _ => (base, Style::default()),
                }
            };
            let col = if sp.url.is_some() { LINK } else { color };
            let synth = Style { underline: sp.url.is_some(), ..synth };
            let mut word = String::new();
            let mk = |s: String, space: bool, br: bool| Tok { s, f, synth, color: col, url: sp.url.clone(), code: st.code, strike: st.strike, space, br, image: None };
            for ch in sp.text.chars() {
                if ch == '\n' || ch == ' ' {
                    if !word.is_empty() {
                        toks.push(mk(std::mem::take(&mut word), false, false));
                    }
                    toks.push(mk(" ".into(), ch == ' ', ch == '\n'));
                } else {
                    word.push(ch);
                }
            }
            if !word.is_empty() {
                toks.push(mk(word, false, false));
            }
        }
        toks
    }

    /// Lay out a run of text from y; returns the new y.
    fn flow(&mut self, spans: &[Span], x0: i32, width: i32, mut y: i32, base: &'static Font, heading: bool, color: Color) -> i32 {
        let toks = self.tokens(spans, base, heading, color, width);
        let mut line: Vec<(Tok, i32)> = vec![];
        let mut cx = 0;
        let emit = |ctx: &mut Ctx, line: &mut Vec<(Tok, i32)>, y: &mut i32| {
            while line.last().map(|t| t.0.space).unwrap_or(false) {
                line.pop();
            }
            let asc = line.iter().map(|(t, _)| if let Some((_, _, h)) = &t.image { *h } else { t.f.baseline }).max().unwrap_or(base.baseline).max(base.baseline);
            let desc = line.iter().map(|(t, _)| if t.image.is_some() { 2 } else { t.f.height - t.f.baseline }).max().unwrap_or(base.height - base.baseline).max(base.height - base.baseline);
            let by = *y + asc;
            for (t, x) in line.drain(..) {
                let w = t.width();
                if let Some((p, iw, ih)) = t.image {
                    ctx.lay.items.push(Item::Img { r: Rect::new(x0 + x, by - ih, iw, ih), key: p });
                    continue;
                }
                if t.code {
                    ctx.lay.items.push(Item::Fill(Rect::new(x0 + x - 2, by - t.f.baseline + 1, w + 4, t.f.height - 1), CODE_BG));
                }
                if let Some(u) = &t.url {
                    ctx.lay.links.push((Rect::new(x0 + x, by - t.f.baseline, w, t.f.height), u.clone()));
                }
                let tx = x0 + x;
                if t.space && !t.synth.underline && !t.strike {
                    continue;
                }
                ctx.lay.items.push(Item::Text { x: tx, y: by, s: t.s, f: t.f, color: t.color, synth: t.synth, strike: t.strike });
            }
            *y = by + desc;
        };
        let mut had_any = false;
        for t in toks {
            if t.br {
                emit(self, &mut line, &mut y);
                cx = 0;
                had_any = true;
                continue;
            }
            if t.space && line.is_empty() {
                continue;
            }
            let w = t.width();
            if cx + w > width && !line.is_empty() && !t.space {
                emit(self, &mut line, &mut y);
                cx = 0;
            }
            if w > width && t.image.is_none() && !t.space {
                // Break a long word.
                let mut chunk = String::new();
                for ch in t.s.chars() {
                    let mut probe = chunk.clone();
                    probe.push(ch);
                    if t.f.width(&probe) + cx > width && !chunk.is_empty() {
                        line.push((Tok { s: std::mem::take(&mut chunk), url: t.url.clone(), ..Tok { s: String::new(), ..clone_tok(&t) } }, cx));
                        emit(self, &mut line, &mut y);
                        cx = 0;
                    }
                    chunk.push(ch);
                }
                let last = Tok { s: chunk, ..clone_tok(&t) };
                let lw = last.width();
                line.push((last, cx));
                cx += lw;
                had_any = true;
                continue;
            }
            line.push((t, cx));
            cx += w;
            had_any = true;
        }
        if !line.is_empty() || !had_any {
            emit(self, &mut line, &mut y);
        }
        y
    }

    fn blocks(&mut self, blocks: &[Block], x0: i32, width: i32, mut y: i32, color: Color, depth: usize, tight: bool) -> i32 {
        let gap = (self.f.body.height * 2 / 3).max(4);
        for (k, b) in blocks.iter().enumerate() {
            if k > 0 {
                y += if tight { gap / 3 } else { gap };
            }
            match b {
                Block::Heading(lvl, spans) => {
                    if k > 0 {
                        y += gap / 2;
                    }
                    let f = self.f.heads[(*lvl as usize - 1).min(5)];
                    y = self.flow(spans, x0, width, y, f, true, BLACK);
                    if *lvl <= 2 {
                        y += 3;
                        self.lay.items.push(Item::Fill(Rect::new(x0, y, width, 1), gray(0xB)));
                        self.lay.items.push(Item::Fill(Rect::new(x0, y + 1, width, 1), WHITE));
                        y += 2;
                    }
                }
                Block::Para(spans) => {
                    y = self.flow(spans, x0, width, y, self.f.body, false, color);
                }
                Block::Code(code) => {
                    let f = self.f.code;
                    let pad = 6;
                    let top = y;
                    let mut items = vec![];
                    let mut yy = y + pad;
                    let maxw = width - pad * 2;
                    for l in code.split('\n') {
                        let mut rest = l.replace('\t', "    ");
                        loop {
                            let (head, tail) = if f.width(&rest) > maxw && maxw > 0 {
                                let mut k = 0;
                                let mut acc = 0;
                                for (bi, ch) in rest.char_indices() {
                                    acc += f.width(ch.encode_utf8(&mut [0; 4]));
                                    if acc > maxw {
                                        break;
                                    }
                                    k = bi + ch.len_utf8();
                                }
                                let k = k.max(rest.chars().next().map(|c| c.len_utf8()).unwrap_or(1)).min(rest.len());
                                (rest[..k].to_string(), Some(rest[k..].to_string()))
                            } else {
                                (rest.clone(), None)
                            };
                            items.push(Item::Text { x: x0 + pad, y: yy + f.baseline, s: head, f, color: 0xFF22_2222, synth: Style::default(), strike: false });
                            yy += f.height;
                            match tail {
                                Some(t) if !t.is_empty() => rest = t,
                                _ => break,
                            }
                        }
                    }
                    let r = Rect::new(x0, top, width, yy + pad - top);
                    self.lay.items.push(Item::Fill(r, 0xFFF4_F4F4));
                    self.lay.items.push(Item::Frame(r, gray(0xC)));
                    self.lay.items.extend(items);
                    y = r.bottom();
                }
                Block::Quote(inner) => {
                    let top = y;
                    y = self.blocks(inner, x0 + 14, width - 14, y, gray(4), depth, false);
                    self.lay.items.push(Item::Fill(Rect::new(x0 + 2, top, 3, (y - top).max(4)), gray(0xA)));
                }
                Block::Rule => {
                    y += gap / 2;
                    self.lay.items.push(Item::Fill(Rect::new(x0, y, width, 1), gray(8)));
                    self.lay.items.push(Item::Fill(Rect::new(x0, y + 1, width, 1), WHITE));
                    y += 2 + gap / 2;
                }
                Block::List { ordered, start, items } => {
                    let body = self.f.body;
                    let ind = (body.width("000.") + 6).max(body.height + 6);
                    for (n, it) in items.iter().enumerate() {
                        if n > 0 {
                            y += gap / 3;
                        }
                        let top = y;
                        let base = top + first_baseline(&it.blocks, self.f).unwrap_or(body.baseline);
                        let mx = x0 + ind - 6;
                        if let Some(on) = it.task {
                            let s = (body.cap + 5).max(10);
                            let r = Rect::new(mx - s, base - s + 1, s, s);
                            self.lay.items.push(Item::Check { r, on });
                            self.lay.checks.push((r.inset(-2), it.line));
                        } else if *ordered {
                            let label = format!("{}.", start + n as u64);
                            self.lay.items.push(Item::Text { x: mx - body.width(&label), y: base, s: label, f: body, color, synth: Style::default(), strike: false });
                        } else {
                            let d = (body.xheight * 3 / 4).clamp(4, 9);
                            let r = Rect::new(mx - d - 2, base - body.xheight / 2 - d / 2 - 1, d, d);
                            self.lay.items.push(Item::Bullet { r, level: depth });
                        }
                        y = self.blocks(&it.blocks, x0 + ind, width - ind, y, color, depth + 1, true);
                        if it.blocks.is_empty() {
                            y += body.height;
                        }
                    }
                }
                Block::Table { head, rows } => {
                    let cols = head.len().max(1);
                    let pad = 5;
                    // Natural widths, then shrink to fit.
                    let mut nat = vec![30; cols];
                    for (ci, cell) in head.iter().enumerate() {
                        nat[ci] = nat[ci].max(span_width(cell, self.f.bold.unwrap_or(self.f.body)) + pad * 2 + 2);
                    }
                    for r in rows {
                        for (ci, cell) in r.iter().enumerate().take(cols) {
                            nat[ci] = nat[ci].max(span_width(cell, self.f.body) + pad * 2);
                        }
                    }
                    let total: i32 = nat.iter().sum();
                    let widths: Vec<i32> = if total > width { nat.iter().map(|w| (w * width / total).max(24)).collect() } else { nat };
                    let tw: i32 = widths.iter().sum();
                    let top = y;
                    for (ri, cells) in std::iter::once(head).chain(rows.iter()).enumerate() {
                        let mut cx = x0;
                        let mut bottom = y;
                        let mark = self.lay.items.len();
                        for (ci, cell) in cells.iter().enumerate().take(cols) {
                            let spans: Vec<Span> = if ri == 0 { cell.iter().map(|s| Span { sty: Sty { bold: true, ..s.sty }, ..s.clone() }).collect() } else { cell.clone() };
                            let b = self.flow(&spans, cx + pad, widths[ci] - pad * 2, y + 3, self.f.body, false, color);
                            bottom = bottom.max(b + 3);
                            cx += widths[ci];
                        }
                        if ri == 0 {
                            self.lay.items.insert(mark, Item::Fill(Rect::new(x0, y, tw, bottom - y), gray(0xE)));
                        } else if ri % 2 == 0 {
                            self.lay.items.insert(mark, Item::Fill(Rect::new(x0, y, tw, bottom - y), 0xFFF7_F7F7));
                        }
                        self.lay.items.push(Item::Fill(Rect::new(x0, bottom, tw, 1), gray(0xC)));
                        y = bottom + 1;
                    }
                    let mut cx = x0;
                    for w in &widths[..widths.len() - 1] {
                        cx += w;
                        self.lay.items.push(Item::Fill(Rect::new(cx, top, 1, y - top), gray(0xC)));
                    }
                    self.lay.items.push(Item::Frame(Rect::new(x0, top, tw + 1, y - top), gray(0xA)));
                }
            }
        }
        y
    }
}

fn clone_tok(t: &Tok) -> Tok {
    Tok { s: t.s.clone(), f: t.f, synth: t.synth, color: t.color, url: t.url.clone(), code: t.code, strike: t.strike, space: t.space, br: t.br, image: t.image.clone() }
}

fn span_width(spans: &[Span], f: &Font) -> i32 {
    spans.iter().map(|s| f.width(&s.text)).sum()
}

fn first_baseline(blocks: &[Block], f: &Fonts) -> Option<i32> {
    match blocks.first()? {
        Block::Para(_) | Block::List { .. } => Some(f.body.baseline),
        Block::Heading(l, _) => Some(f.heads[(*l as usize - 1).min(5)].baseline),
        Block::Code(_) => Some(6 + f.code.baseline),
        Block::Quote(b) => first_baseline(b, f),
        _ => None,
    }
}

/// Lay out a document `width` pixels wide.
pub fn layout(blocks: &[Block], fonts: &Fonts, width: i32, base_dir: Option<&Path>, images: &mut Images) -> Layout {
    let mut cx = Ctx { f: fonts, base_dir, images, lay: Layout::default() };
    let pad = 14;
    let h = cx.blocks(blocks, pad, (width - pad * 2).max(40), pad, BLACK, 0, false);
    cx.lay.height = h + pad;
    cx.lay
}

/// Draw a layout scrolled up by `scroll`, offset by (ox, oy).
pub fn draw(c: &mut Canvas, lay: &Layout, ox: i32, oy: i32, scroll: i32, view_h: i32, images: &mut Images) {
    let vis = |y0: i32, y1: i32| y1 - scroll >= 0 && y0 - scroll <= view_h;
    let dy = oy - scroll;
    for it in &lay.items {
        match it {
            Item::Text { x, y, s, f, color, synth, strike } => {
                if !vis(y - f.baseline, y + f.height) {
                    continue;
                }
                let w = f.draw_styled(c, ox + x, dy + y, s, *color, *synth);
                if *strike {
                    c.hline(ox + x, ox + x + w - 1, dy + y - f.xheight / 2 - 1, *color);
                }
            }
            Item::Fill(r, col) => {
                if vis(r.y, r.bottom()) {
                    c.fill(r.offset(ox, dy), *col);
                }
            }
            Item::Frame(r, col) => {
                if vis(r.y, r.bottom()) {
                    c.outline(r.offset(ox, dy), *col);
                }
            }
            Item::Check { r, on } => {
                if vis(r.y, r.bottom()) {
                    let r = r.offset(ox, dy);
                    // A Platinum check box: sunken white well, black check.
                    c.fill(r, WHITE);
                    c.outline(r, BLACK);
                    c.hline(r.x + 1, r.right() - 2, r.y + 1, gray(0xA));
                    c.vline(r.x + 1, r.y + 1, r.bottom() - 2, gray(0xA));
                    if *on {
                        let (x0, y0, s) = (r.x + 2, r.y + 2, r.w - 4);
                        for t in 0..2 {
                            c.line(x0, y0 + s / 2 + t - 1, x0 + s / 3, y0 + s - 2 + t, BLACK);
                            c.line(x0 + s / 3, y0 + s - 2 + t, x0 + s - 1, y0 + t - 1, BLACK);
                        }
                    }
                }
            }
            Item::Bullet { r, level } => {
                if vis(r.y, r.bottom()) {
                    let r = r.offset(ox, dy);
                    match level % 3 {
                        0 => c.fill_ellipse(r, BLACK),
                        1 => c.ellipse(r, BLACK),
                        _ => c.fill(r.inset(1), BLACK),
                    }
                }
            }
            Item::Img { r, key } => {
                if vis(r.y, r.bottom()) {
                    images.draw(c, key, r.offset(ox, dy));
                }
            }
        }
    }
}

// ---- editor colours ------------------------------------------------------------

pub const C_HEAD: Color = 0xFF1A_3A8A;
pub const C_MARK: Color = 0xFF8A_8A8A;
pub const C_CODE: Color = 0xFF1F_6B2F;
pub const C_QUOTE: Color = 0xFF5A_5A6A;
pub const C_LIST: Color = 0xFFA0_4A10;

/// Colour ranges (byte start, end, colour) for Markdown source, sorted and
/// not overlapping.
pub fn tints(text: &str) -> Vec<(usize, usize, Color)> {
    let mut out = vec![];
    let mut off = 0;
    let mut in_fence: Option<(u8, usize)> = None;
    for line in text.split('\n') {
        let end = off + line.len();
        if let Some((ch, n)) = in_fence {
            out.push((off, end, C_CODE));
            if let Some((c2, n2)) = fence(line) {
                if c2 == ch && n2 >= n {
                    in_fence = None;
                }
            }
        } else if let Some(f) = fence(line) {
            in_fence = Some(f);
            out.push((off, end, C_CODE));
        } else if heading(line).is_some() {
            out.push((off, end, C_HEAD));
        } else if is_rule(line) {
            out.push((off, end, C_MARK));
        } else if quote_line(line).is_some() {
            out.push((off, end, C_QUOTE));
        } else {
            let mut start = 0;
            let rest = line.trim_start();
            let ind = line.len() - rest.len();
            if let Some((_, _, m)) = list_marker(rest) {
                out.push((off + ind, off + ind + m, C_LIST));
                start = ind + m;
                let after = &line[start..];
                if after.len() >= 3 && matches!(&after[..3], "[ ]" | "[x]" | "[X]") {
                    out.push((off + start, off + start + 3, C_LIST));
                    start += 3;
                }
            } else if indent(line) >= 4 && !line.trim().is_empty() {
                out.push((off, end, C_CODE));
                off = end + 1;
                continue;
            }
            inline_tints(&line[start..], off + start, &mut out);
        }
        off = end + 1;
    }
    out
}

fn inline_tints(s: &str, base: usize, out: &mut Vec<(usize, usize, Color)>) {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'`' => {
                let r = b[i..].iter().take_while(|&&c| c == b'`').count();
                let tick = "`".repeat(r);
                if let Some(k) = s[i + r..].find(&tick) {
                    out.push((base + i, base + i + r + k + r, C_CODE));
                    i += r + k + r;
                } else {
                    i += r;
                }
            }
            b'*' | b'_' | b'~' => {
                let c = b[i];
                let r = b[i..].iter().take_while(|&&x| x == c).count();
                let near_word = b.get(i + r).map(|x| !x.is_ascii_whitespace()).unwrap_or(false) || (i > 0 && !b[i - 1].is_ascii_whitespace());
                if near_word && r <= 3 && !(c == b'~' && r != 2) && !(c == b'_' && i > 0 && b[i - 1].is_ascii_alphanumeric()) {
                    out.push((base + i, base + i + r, C_MARK));
                }
                i += r;
            }
            b'[' | b'!' => {
                let open = if b[i] == b'!' { i + 1 } else { i };
                if b.get(open) == Some(&b'[') {
                    if let Some(close) = bracket_end(s, open) {
                        if b.get(close + 1) == Some(&b'(') {
                            if let Some(pe) = paren_end(s, close + 1) {
                                out.push((base + i, base + close + 1, LINK));
                                out.push((base + close + 1, base + pe + 1, C_MARK));
                                i = pe + 1;
                                continue;
                            }
                        }
                    }
                }
                i += 1;
            }
            b'h' if (i == 0 || !b[i - 1].is_ascii_alphanumeric()) && (s[i..].starts_with("http://") || s[i..].starts_with("https://")) => {
                let e = s[i..].find(char::is_whitespace).map(|k| i + k).unwrap_or(s.len());
                out.push((base + i, base + e, LINK));
                i = e;
            }
            _ => i += 1,
        }
    }
}

// ---- editing commands ----------------------------------------------------------

/// The byte range of the lines touched by the selection.
pub fn line_span(text: &str, a: usize, b: usize) -> (usize, usize) {
    let s = text[..a].rfind('\n').map(|k| k + 1).unwrap_or(0);
    let e = if b > a && text[..b].ends_with('\n') { b - 1 } else { b };
    let e = text[e..].find('\n').map(|k| e + k).unwrap_or(text.len());
    (s, e.max(s))
}

/// Strip any block prefix (heading, list, quote) from a line.
pub fn strip_prefix(line: &str) -> &str {
    let t = line.trim_start();
    if let Some((_, rest)) = heading(t) {
        return rest;
    }
    if let Some(q) = quote_line(t) {
        return q;
    }
    if let Some((_, _, m)) = list_marker(t) {
        let r = &t[m..];
        for p in ["[ ] ", "[x] ", "[X] "] {
            if let Some(x) = r.strip_prefix(p) {
                return x;
            }
        }
        return r;
    }
    t
}

/// Toggle a task box on a source line; returns the new text.
#[allow(dead_code)]
pub fn toggle_task(text: &str, line: usize) -> Option<String> {
    let mut lines: Vec<String> = text.split('\n').map(String::from).collect();
    let l = lines.get_mut(line)?;
    let t = l.trim_start();
    let ind = l.len() - t.len();
    let (_, _, m) = list_marker(t)?;
    let at = ind + m;
    let box_ = l.get(at..at + 3)?.to_string();
    let new = match box_.as_str() {
        "[ ]" => "[x]",
        "[x]" | "[X]" => "[ ]",
        _ => return None,
    };
    l.replace_range(at..at + 3, new);
    Some(lines.join("\n"))
}

pub fn is_markdown_path(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(), Some("md" | "markdown" | "mdown" | "mkd" | "mdwn"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks() {
        let d = parse("# Title\n\nSome *em* and **strong** `code`.\n\n- one\n- [x] two\n  - nested\n\n> quote\n\n```\nfn x() {}\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n---\n1. first\n2. second");
        assert!(matches!(d[0], Block::Heading(1, _)));
        assert!(matches!(d[1], Block::Para(_)));
        match &d[2] {
            Block::List { items, .. } => {
                assert_eq!(items.len(), 2);
                assert_eq!(items[1].task, Some(true));
                assert!(matches!(items[1].blocks.get(1), Some(Block::List { .. })));
            }
            b => panic!("{b:?}"),
        }
        assert!(matches!(d[3], Block::Quote(_)));
        assert!(matches!(d[4], Block::Code(_)));
        assert!(matches!(d[5], Block::Table { .. }));
        assert!(matches!(d[6], Block::Rule));
        assert!(matches!(d[7], Block::List { ordered: true, .. }));
    }

    #[test]
    fn spans() {
        let s = inline("a **b *c*** [link](http://x.y) `z` ~~s~~ snake_case_name");
        let bold: Vec<&str> = s.iter().filter(|s| s.sty.bold).map(|s| s.text.as_str()).collect();
        assert_eq!(bold.concat(), "b c");
        assert!(s.iter().any(|s| s.url.as_deref() == Some("http://x.y") && s.text == "link"));
        assert!(s.iter().any(|s| s.sty.code && s.text == "z"));
        assert!(s.iter().any(|s| s.sty.strike && s.text == "s"));
        assert!(s.iter().any(|s| s.text.contains("snake_case_name") && !s.sty.italic));
    }

    #[test]
    fn task_toggle() {
        assert_eq!(toggle_task("- [ ] a\n- [x] b", 1).unwrap(), "- [ ] a\n- [ ] b");
        assert_eq!(toggle_task("- [ ] a", 0).unwrap(), "- [x] a");
    }

    #[test]
    fn tint_sorted() {
        let t = tints("# h\n- **a** `b` [c](d)\n```\nx\n```\n");
        for w in t.windows(2) {
            assert!(w[0].1 <= w[1].0, "{t:?}");
        }
    }
}
