//! Easel: a bitmap painting program in the Platinum style. Pencil,
//! brushes, a spray can and a paint bucket; lines, boxes and ovals; text;
//! marquee and lasso selections you can drag, flip and rotate; 8×8 fill
//! patterns and a 16-colour palette; and fat-pixel zooming with a grid.

use super::common_menu;
use neoui::{App, Cx, Key, Menu, MenuItem, Ui, WinId, WindowSpec};
use platinum::font::{Face, Font, Style};
use platinum::widgets as pw;
use platinum::{font, gray, icons, Canvas, Color, Image, Rect, BLACK, WHITE};
use std::path::{Path, PathBuf};

/// Tool palette width, pattern bar height, tool button size.
const TW: i32 = 58;
const PH: i32 = 48;
const BTN: i32 = 25;
const NEW_W: i32 = 640;
const NEW_H: i32 = 480;
const ZOOMS: [i32; 5] = [1, 2, 4, 8, 16];
const WIDTHS: [i32; 6] = [1, 2, 3, 4, 6, 8];

// ---- tools -----------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tool {
    Select,
    Lasso,
    Hand,
    Text,
    Bucket,
    Spray,
    Brush,
    Pencil,
    Line,
    Eraser,
    Box,
    FillBox,
    Round,
    FillRound,
    Oval,
    FillOval,
    Picker,
    Zoom,
}

const TOOLS: [Tool; 18] = [
    Tool::Select,
    Tool::Lasso,
    Tool::Hand,
    Tool::Text,
    Tool::Bucket,
    Tool::Spray,
    Tool::Brush,
    Tool::Pencil,
    Tool::Line,
    Tool::Eraser,
    Tool::Box,
    Tool::FillBox,
    Tool::Round,
    Tool::FillRound,
    Tool::Oval,
    Tool::FillOval,
    Tool::Picker,
    Tool::Zoom,
];

impl Tool {
    /// The key that picks the tool.
    fn key(self) -> Option<char> {
        Some(match self {
            Tool::Select => 's',
            Tool::Lasso => 'l',
            Tool::Hand => 'h',
            Tool::Text => 't',
            Tool::Bucket => 'k',
            Tool::Spray => 'a',
            Tool::Brush => 'b',
            Tool::Pencil => 'p',
            Tool::Line => 'n',
            Tool::Eraser => 'e',
            Tool::Box => 'r',
            Tool::Oval => 'o',
            Tool::Picker => 'i',
            Tool::Zoom => 'z',
            _ => return None,
        })
    }
    fn is_shape(self) -> bool {
        matches!(self, Tool::Box | Tool::FillBox | Tool::Round | Tool::FillRound | Tool::Oval | Tool::FillOval)
    }
    fn filled(self) -> bool {
        matches!(self, Tool::FillBox | Tool::FillRound | Tool::FillOval)
    }
}

/// Tool pictures, 16×16: '#' ink, 'o' paper, 'g' grey, '.' clear. The
/// shape tools are drawn in code.
fn tool_art(t: Tool) -> &'static [&'static str] {
    match t {
        Tool::Select => &[
            "................",
            ".##.##.##.##.##.",
            ".#............#.",
            "................",
            ".#............#.",
            ".#............#.",
            "................",
            ".#............#.",
            ".#............#.",
            "................",
            ".#............#.",
            ".#............#.",
            "................",
            ".#............#.",
            ".##.##.##.##.##.",
            "................",
        ],
        Tool::Lasso => &[
            "................",
            ".....######.....",
            "...##......##...",
            "..#..........#..",
            ".#............#.",
            ".#............#.",
            ".#............#.",
            "..#..........#..",
            "...##......##...",
            ".....##.####....",
            "......#.#.......",
            "......#..#......",
            ".......#..#.....",
            "........#..#....",
            ".........##.....",
            "................",
        ],
        Tool::Hand => &[
            ".......##.......",
            "...##.#oo#......",
            "..#oo##oo#.##...",
            "..#oo##oo##oo#..",
            "...#oo#oo#oo#...",
            "...#oo#oo#oo#.#.",
            ".##.#oooooooo#o#",
            "#oo##oooooooo#o#",
            "#ooo#ooooooooo#.",
            ".#ooooooooooooo#",
            "..#oooooooooooo#",
            "..#ooooooooooo#.",
            "...#oooooooooo#.",
            "....#oooooooo#..",
            ".....#ooooooo#..",
            ".....#########..",
        ],
        Tool::Text => &[
            "................",
            ".......##.......",
            ".......##.......",
            "......#.##......",
            "......#.##......",
            ".....#...##.....",
            ".....#...##.....",
            "....#.....##....",
            "....########....",
            "...#.......##...",
            "...#.......##...",
            "..#.........##..",
            ".###.......####.",
            "................",
            "................",
            "................",
        ],
        Tool::Bucket => &[
            "................",
            "......##........",
            ".....#..#.......",
            "....#.#..#......",
            "...#o.##..#.....",
            "..#oo.#.#..#....",
            ".#ooo.##.oo.#...",
            "#oooo.#.oooo.#..",
            ".#ooooooooooo#.#",
            "..#ooooooooo#.##",
            "...#ooooooo#..##",
            "....#ooooo#...##",
            ".....#ooo#.....#",
            "......###.......",
            "................",
            "................",
        ],
        Tool::Spray => &[
            ".........#.#.#..",
            "......##..#.#...",
            ".....####..#.#..",
            ".....#oo#.#.#...",
            "....######......",
            "....#oooo#......",
            "....#oooo#......",
            "....#o##o#......",
            "....#o##o#......",
            "....#oooo#......",
            "....#oooo#......",
            "....#oooo#......",
            "....#oooo#......",
            "....#oooo#......",
            "....######......",
            "................",
        ],
        Tool::Brush => &[
            "............##..",
            "...........#oo#.",
            "..........#oo#..",
            ".........#oo#...",
            "........#oo#....",
            ".......#oo#.....",
            "......####......",
            ".....#oo##......",
            "....#oooo#......",
            "...##ooo#.......",
            "..####o#........",
            ".######.........",
            ".#####..........",
            ".####...........",
            "..#.............",
            "................",
        ],
        Tool::Pencil => &[
            "...........##...",
            "..........#oo#..",
            ".........#oo##..",
            "........#oo#o#..",
            ".......#oo#o#...",
            "......#oo#o#....",
            ".....#oo#o#.....",
            "....#oo#o#......",
            "...#oo#o#.......",
            "...##o#o#.......",
            "...#o##.........",
            "...###..........",
            "...##...........",
            "...#............",
            "................",
            "................",
        ],
        Tool::Line => &[
            "................",
            ".#..............",
            "..#.............",
            "...#............",
            "....#...........",
            ".....#..........",
            "......#.........",
            ".......#........",
            "........#.......",
            ".........#......",
            "..........#.....",
            "...........#....",
            "............#...",
            ".............#..",
            "..............#.",
            "................",
        ],
        Tool::Eraser => &[
            "................",
            "................",
            ".......########.",
            "......#oooooo##.",
            ".....#oooooo#o#.",
            "....#oooooo#oo#.",
            "...#oooooo#ooo#.",
            "..########ooo#..",
            "..#oooooo#oo#...",
            "..#oooooo#o#....",
            "..#oooooo##.....",
            "..#oooooo#......",
            "..########......",
            "................",
            "................",
            "................",
        ],
        Tool::Picker => &[
            "............##..",
            "...........####.",
            "..........#####.",
            ".........#####..",
            "........#o###...",
            ".......#ooo#....",
            "......#ooo#.....",
            ".....#ooo#......",
            "....#ooo#.......",
            "...#ooo#........",
            "..#ooo#.........",
            "..#oo#..........",
            ".#.##...........",
            ".#..............",
            "................",
            "................",
        ],
        Tool::Zoom => &[
            "................",
            ".....####.......",
            "...##oooo##.....",
            "..#oooooooo#....",
            "..#oooooooo#....",
            ".#oooooooooo#...",
            ".#oooooooooo#...",
            ".#oooooooooo#...",
            "..#oooooooo#....",
            "..#oooooooo#....",
            "...##oooo###....",
            ".....####.###...",
            "...........###..",
            "............###.",
            ".............##.",
            "................",
        ],
        _ => &[],
    }
}

fn art(rows: &[&str]) -> Image {
    let mut img = Image::new(16, 16);
    for (y, row) in rows.iter().enumerate().take(16) {
        for (x, ch) in row.chars().enumerate().take(16) {
            img.px[y * 16 + x] = match ch {
                '#' => BLACK,
                'o' => WHITE,
                'g' => gray(8),
                _ => 0,
            };
        }
    }
    img
}

fn tool_icon(t: Tool) -> Image {
    if !t.is_shape() {
        return art(tool_art(t));
    }
    let mut img = Image::new(16, 16);
    shape(t, Rect::new(1, 3, 14, 10), 1, &mut |x, y, border| {
        set(&mut img, x, y, if border { BLACK } else if t.filled() { gray(8) } else { 0 });
    });
    img
}

// ---- patterns, colours, brushes ----------------------------------------------------

/// 8×8 fill patterns, one byte a row, high bit leftmost: 1 is the
/// foreground colour, 0 the background.
const PATTERNS: [[u8; 8]; 28] = [
    [0xFF; 8],
    [0x00; 8],
    [0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55],
    [0x88, 0x22, 0x88, 0x22, 0x88, 0x22, 0x88, 0x22],
    [0x88, 0x00, 0x22, 0x00, 0x88, 0x00, 0x22, 0x00],
    [0x77, 0xDD, 0x77, 0xDD, 0x77, 0xDD, 0x77, 0xDD],
    [0x77, 0xFF, 0xDD, 0xFF, 0x77, 0xFF, 0xDD, 0xFF],
    [0x80, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00],
    [0xFF, 0x00, 0x00, 0x00, 0xFF, 0x00, 0x00, 0x00],
    [0x88; 8],
    [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80],
    [0x80, 0x40, 0x20, 0x10, 0x08, 0x04, 0x02, 0x01],
    [0x03, 0x06, 0x0C, 0x18, 0x30, 0x60, 0xC0, 0x81],
    [0xC0, 0x60, 0x30, 0x18, 0x0C, 0x06, 0x03, 0x81],
    [0xFF, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80],
    [0x81, 0x42, 0x24, 0x18, 0x18, 0x24, 0x42, 0x81],
    [0xFF, 0x80, 0x80, 0x80, 0xFF, 0x08, 0x08, 0x08],
    [0xCC, 0xCC, 0x33, 0x33, 0xCC, 0xCC, 0x33, 0x33],
    [0xF0, 0xF0, 0xF0, 0xF0, 0x0F, 0x0F, 0x0F, 0x0F],
    [0x00, 0x00, 0x18, 0x3C, 0x3C, 0x18, 0x00, 0x00],
    [0xFF, 0xFF, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00],
    [0xCC; 8],
    [0x18, 0x24, 0x42, 0x81, 0x00, 0x00, 0x00, 0x00],
    [0x10, 0x28, 0x44, 0x82, 0x44, 0x28, 0x10, 0x00],
    [0xF8, 0x74, 0x22, 0x47, 0x8F, 0x17, 0x22, 0x71],
    [0x80, 0x80, 0x41, 0x3E, 0x08, 0x08, 0x14, 0xE3],
    [0x84, 0x10, 0x01, 0x48, 0x02, 0x20, 0x88, 0x04],
    [0x3C, 0x42, 0x81, 0x81, 0x81, 0x81, 0x42, 0x3C],
];
const PAT_COLS: usize = 14;

/// The classic 16-colour system palette.
const COLORS: [Color; 16] = [
    0xFF00_0000,
    0xFF40_4040,
    0xFF80_8080,
    0xFFC0_C0C0,
    0xFFFF_FFFF,
    0xFFFC_F305,
    0xFFFF_6403,
    0xFFDD_0806,
    0xFFF2_0884,
    0xFF46_00A5,
    0xFF00_00D4,
    0xFF02_ABEA,
    0xFF1F_B714,
    0xFF00_6411,
    0xFF56_2C05,
    0xFF90_713A,
];

#[derive(Clone, Copy)]
enum BrushShape {
    Round(i32),
    Square(i32),
    Slash(i32),
    Back(i32),
}

const BRUSHES: [BrushShape; 8] = [
    BrushShape::Round(2),
    BrushShape::Round(4),
    BrushShape::Round(7),
    BrushShape::Round(11),
    BrushShape::Square(3),
    BrushShape::Square(7),
    BrushShape::Slash(8),
    BrushShape::Back(8),
];

fn brush_offsets(b: BrushShape) -> Vec<(i32, i32)> {
    let mut v = vec![];
    match b {
        BrushShape::Round(d) => {
            let r = d as f32 / 2.0;
            for y in 0..d {
                for x in 0..d {
                    let (fx, fy) = (x as f32 + 0.5 - r, y as f32 + 0.5 - r);
                    if fx * fx + fy * fy <= r * r + 0.3 {
                        v.push((x - d / 2, y - d / 2));
                    }
                }
            }
        }
        BrushShape::Square(d) => {
            for y in 0..d {
                for x in 0..d {
                    v.push((x - d / 2, y - d / 2));
                }
            }
        }
        BrushShape::Slash(d) => {
            for k in 0..d {
                v.push((k - d / 2, d / 2 - k));
                v.push((k - d / 2 + 1, d / 2 - k));
            }
        }
        BrushShape::Back(d) => {
            for k in 0..d {
                v.push((k - d / 2, k - d / 2));
                v.push((k - d / 2 + 1, k - d / 2));
            }
        }
    }
    v
}

/// What the painting tools paint with.
#[derive(Clone, Copy)]
struct Paint {
    fg: Color,
    bg: Color,
    pat: usize,
    width: usize,
    brush: usize,
}

impl Paint {
    /// The pattern's colour at a picture pixel (patterns are anchored to
    /// the picture, so neighbouring strokes line up).
    fn at(&self, x: i32, y: i32) -> Color {
        let row = PATTERNS[self.pat][(y & 7) as usize];
        if (row >> (7 - (x & 7))) & 1 == 1 {
            self.fg
        } else {
            self.bg
        }
    }
    fn wd(&self) -> i32 {
        WIDTHS[self.width]
    }
}

// ---- raster helpers -----------------------------------------------------------

fn set(img: &mut Image, x: i32, y: i32, c: Color) {
    if x >= 0 && y >= 0 && x < img.w && y < img.h {
        img.px[(y * img.w + x) as usize] = c;
    }
}

/// Fill a rectangle without dark-mode remapping (picture colours are
/// picture colours).
fn raw_rect(c: &mut Canvas, r: Rect, col: Color) {
    let d = r.intersect(&c.local_clip());
    for y in d.y..d.bottom() {
        for x in d.x..d.right() {
            c.put_raw(x, y, col);
        }
    }
}

/// Draw a 16×16 tool picture, letting dark mode remap its ink.
fn draw_icon(c: &mut Canvas, img: &Image, x: i32, y: i32) {
    for j in 0..img.h {
        for i in 0..img.w {
            let p = img.px[(j * img.w + i) as usize];
            if p >> 24 != 0 {
                c.put(x + i, y + j, p);
            }
        }
    }
}

fn line(x0: i32, y0: i32, x1: i32, y1: i32, f: &mut dyn FnMut(i32, i32)) {
    let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
    let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
    let (mut x, mut y, mut err) = (x0, y0, dx + dy);
    loop {
        f(x, y);
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

/// The rectangle two corner pixels span (both included).
fn span(a: (i32, i32), b: (i32, i32)) -> Rect {
    let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
    let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
    Rect::new(x0, y0, x1 - x0 + 1, y1 - y0 + 1)
}

/// Shift-drag: lines snap to 45°, shapes become squares and circles.
fn constrain(tool: Tool, a: (i32, i32), b: (i32, i32)) -> (i32, i32) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    if tool == Tool::Line {
        let (ax, ay) = (dx.abs(), dy.abs());
        if ax > ay * 2 {
            (b.0, a.1)
        } else if ay > ax * 2 {
            (a.0, b.1)
        } else {
            let m = ax.max(ay);
            (a.0 + m * dx.signum(), a.1 + m * dy.signum())
        }
    } else {
        let m = dx.abs().max(dy.abs());
        (a.0 + m * if dx < 0 { -1 } else { 1 }, a.1 + m * if dy < 0 { -1 } else { 1 })
    }
}

fn corner_radius(r: Rect) -> f32 {
    (r.w.min(r.h) as f32 / 3.0).min(10.0)
}

/// Is a pixel inside a filled shape?
fn inside(kind: Tool, r: Rect, rad: f32, x: i32, y: i32) -> bool {
    if r.w <= 0 || r.h <= 0 || !r.contains(x, y) {
        return false;
    }
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    match kind {
        Tool::Oval | Tool::FillOval => {
            let (rx, ry) = (r.w as f32 / 2.0, r.h as f32 / 2.0);
            let (dx, dy) = ((px - r.x as f32 - rx) / rx, (py - r.y as f32 - ry) / ry);
            dx * dx + dy * dy <= 1.0
        }
        Tool::Round | Tool::FillRound => {
            let cx = px.clamp(r.x as f32 + rad, r.right() as f32 - rad);
            let cy = py.clamp(r.y as f32 + rad, r.bottom() as f32 - rad);
            (px - cx).powi(2) + (py - cy).powi(2) <= rad * rad
        }
        _ => true,
    }
}

/// Every pixel of a shape; `border` says whether it's on the outline
/// (`wd` thick) or inside it.
fn shape(kind: Tool, r: Rect, wd: i32, f: &mut dyn FnMut(i32, i32, bool)) {
    let rad = corner_radius(r);
    let inner = r.inset(wd);
    let irad = (rad - wd as f32).max(0.0);
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            if !inside(kind, r, rad, x, y) {
                continue;
            }
            f(x, y, !inside(kind, inner, irad, x, y));
        }
    }
}

/// Lines and shapes, for previews and for the picture.
fn draw_figure(tool: Tool, a: (i32, i32), b: (i32, i32), p: &Paint, plot: &mut dyn FnMut(i32, i32, Color)) {
    let wd = p.wd();
    if tool == Tool::Line {
        line(a.0, a.1, b.0, b.1, &mut |x, y| {
            for j in 0..wd {
                for i in 0..wd {
                    plot(x + i - wd / 2, y + j - wd / 2, p.fg);
                }
            }
        });
        return;
    }
    let filled = tool.filled();
    shape(tool, span(a, b), wd, &mut |x, y, border| {
        if border {
            plot(x, y, p.fg);
        } else if filled {
            plot(x, y, p.at(x, y));
        }
    });
}

fn eraser_size(zoom: i32) -> i32 {
    (16 / zoom).max(2)
}

/// Paint one segment of a freehand stroke.
fn stroke(tool: Tool, p: &Paint, zoom: i32, a: (i32, i32), b: (i32, i32), pencil: Color, plot: &mut dyn FnMut(i32, i32, Color)) {
    match tool {
        Tool::Pencil => line(a.0, a.1, b.0, b.1, &mut |x, y| plot(x, y, pencil)),
        Tool::Brush => {
            let offs = brush_offsets(BRUSHES[p.brush]);
            line(a.0, a.1, b.0, b.1, &mut |x, y| {
                for &(i, j) in &offs {
                    plot(x + i, y + j, p.at(x + i, y + j));
                }
            });
        }
        Tool::Eraser => {
            let s = eraser_size(zoom);
            line(a.0, a.1, b.0, b.1, &mut |x, y| {
                for j in 0..s {
                    for i in 0..s {
                        plot(x + i - s / 2, y + j - s / 2, p.bg);
                    }
                }
            });
        }
        _ => {}
    }
}

fn xorshift(s: &mut u64) -> u64 {
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    *s
}

/// Fill the area of one colour around (x, y) with the pattern.
fn flood(img: &mut Image, x: i32, y: i32, p: &Paint) {
    if x < 0 || y < 0 || x >= img.w || y >= img.h {
        return;
    }
    let (w, h) = (img.w, img.h);
    let target = img.px[(y * w + x) as usize];
    let mut seen = vec![false; (w * h) as usize];
    let mut stack = vec![(x, y)];
    while let Some((x, y)) = stack.pop() {
        let i = (y * w + x) as usize;
        if seen[i] || img.px[i] != target {
            continue;
        }
        // Run left and right along the row, then look above and below.
        let mut l = x;
        while l > 0 && !seen[(y * w + l - 1) as usize] && img.px[(y * w + l - 1) as usize] == target {
            l -= 1;
        }
        let mut r = x;
        while r + 1 < w && !seen[(y * w + r + 1) as usize] && img.px[(y * w + r + 1) as usize] == target {
            r += 1;
        }
        for xx in l..=r {
            seen[(y * w + xx) as usize] = true;
            for ny in [y - 1, y + 1] {
                if ny >= 0 && ny < h {
                    let j = (ny * w + xx) as usize;
                    if !seen[j] && img.px[j] == target {
                        stack.push((xx, ny));
                    }
                }
            }
        }
    }
    for (i, s) in seen.iter().enumerate() {
        if *s {
            let (xx, yy) = (i as i32 % w, i as i32 / w);
            img.px[i] = p.at(xx, yy);
        }
    }
}

/// The pixels inside a lasso loop (even-odd rule), over its bounds `r`.
fn polygon_mask(pts: &[(i32, i32)], r: Rect) -> Vec<bool> {
    let mut m = vec![false; (r.w * r.h).max(0) as usize];
    for y in 0..r.h {
        let py = (r.y + y) as f32 + 0.5;
        let mut xs: Vec<f32> = vec![];
        for k in 0..pts.len() {
            let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
            let (ay, by) = (a.1 as f32 + 0.5, b.1 as f32 + 0.5);
            if (ay <= py) != (by <= py) {
                let t = (py - ay) / (by - ay);
                xs.push(a.0 as f32 + 0.5 + t * (b.0 - a.0) as f32);
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        for pair in xs.chunks(2) {
            if pair.len() < 2 {
                break;
            }
            for x in 0..r.w {
                let px = (r.x + x) as f32 + 0.5;
                if px >= pair[0] && px < pair[1] {
                    m[(y * r.w + x) as usize] = true;
                }
            }
        }
        // The outline itself belongs to the selection too.
    }
    for k in 0..pts.len() {
        let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
        line(a.0, a.1, b.0, b.1, &mut |x, y| {
            if r.contains(x, y) {
                m[((y - r.y) * r.w + x - r.x) as usize] = true;
            }
        });
    }
    m
}

fn crop(img: &Image, r: Rect) -> Image {
    let mut out = Image::new(r.w, r.h);
    for y in 0..r.h {
        for x in 0..r.w {
            out.px[(y * r.w + x) as usize] = img.get(r.x + x, r.y + y);
        }
    }
    out
}

/// Lay `src` onto `dst` at (x, y); pixels at least half opaque count.
fn stamp(dst: &mut Image, src: &Image, x: i32, y: i32) {
    for j in 0..src.h {
        for i in 0..src.w {
            let p = src.px[(j * src.w + i) as usize];
            if p >> 24 >= 128 {
                set(dst, x + i, y + j, p | 0xFF00_0000);
            }
        }
    }
}

/// Pictures are kept opaque: transparency becomes white paper.
fn flatten(mut img: Image) -> Image {
    for p in img.px.iter_mut() {
        *p = platinum::canvas::blend(WHITE, *p);
    }
    img
}

fn flip_h(img: &Image) -> Image {
    let mut o = img.clone();
    for y in 0..img.h {
        for x in 0..img.w {
            o.px[(y * img.w + x) as usize] = img.px[(y * img.w + img.w - 1 - x) as usize];
        }
    }
    o
}

fn flip_v(img: &Image) -> Image {
    let mut o = img.clone();
    for y in 0..img.h {
        let (a, b) = ((y * img.w) as usize, ((img.h - 1 - y) * img.w) as usize);
        o.px[a..a + img.w as usize].copy_from_slice(&img.px[b..b + img.w as usize]);
    }
    o
}

fn rotate(img: &Image, clockwise: bool) -> Image {
    let mut o = Image::new(img.h, img.w);
    for y in 0..img.h {
        for x in 0..img.w {
            let (nx, ny) = if clockwise { (img.h - 1 - y, x) } else { (y, img.w - 1 - x) };
            o.px[(ny * o.w + nx) as usize] = img.px[(y * img.w + x) as usize];
        }
    }
    o
}

fn invert(img: &Image) -> Image {
    let mut o = img.clone();
    for p in o.px.iter_mut() {
        *p = (*p & 0xFF00_0000) | (!*p & 0x00FF_FFFF);
    }
    o
}

/// Outline the shapes: pixels that differ from the paper and touch it
/// become ink; everything else becomes paper.
fn trace_edges(img: &Image, fg: Color, bg: Color) -> Image {
    let mut o = img.clone();
    let paper = |x: i32, y: i32| -> bool {
        let p = img.get(x, y);
        p >> 24 < 128 || p | 0xFF00_0000 == bg
    };
    for y in 0..img.h {
        for x in 0..img.w {
            let i = (y * img.w + x) as usize;
            if img.px[i] >> 24 < 128 {
                continue;
            }
            let edge = !paper(x, y) && (paper(x - 1, y) || paper(x + 1, y) || paper(x, y - 1) || paper(x, y + 1));
            o.px[i] = if edge { fg } else { bg };
        }
    }
    o
}

/// Set text into a picture-sized mask (ink in `color`, clear elsewhere).
fn render_text(s: &str, f: &Font, st: Style, color: Color) -> Image {
    let lines: Vec<&str> = s.split('\n').collect();
    let lh = f.height.max(1);
    let wmax = lines.iter().map(|l| f.width(l) + if st.bold { 1 } else { 0 }).max().unwrap_or(0);
    let (w, h) = ((wmax + lh / 2 + 3).max(1), (lh * lines.len() as i32).max(1));
    let mut cv = Canvas::new(w, h);
    cv.px.fill(WHITE);
    for (k, l) in lines.iter().enumerate() {
        f.draw_styled(&mut cv, 1, k as i32 * lh + f.baseline, l, BLACK, st);
    }
    let mut img = Image::new(w, h);
    for (i, p) in cv.px.iter().enumerate() {
        if (p & 0xFF) < 128 {
            img.px[i] = color;
        }
    }
    img
}

fn encode_png(img: &Image, alpha: bool) -> Option<Vec<u8>> {
    let mut data = Vec::with_capacity(img.px.len() * if alpha { 4 } else { 3 });
    for &c in &img.px {
        data.extend_from_slice(&[(c >> 16) as u8, (c >> 8) as u8, c as u8]);
        if alpha {
            data.push((c >> 24) as u8);
        }
    }
    let mut out = vec![];
    {
        let mut e = png::Encoder::new(&mut out, img.w as u32, img.h as u32);
        e.set_color(if alpha { png::ColorType::Rgba } else { png::ColorType::Rgb });
        e.set_depth(png::BitDepth::Eight);
        let mut w = e.write_header().ok()?;
        w.write_image_data(&data).ok()?;
    }
    Some(out)
}

// ---- documents ------------------------------------------------------------------

/// A selection: a rectangle of the picture, optionally shaped by a lasso
/// mask. Once moved or changed it "floats": its pixels are lifted out of
/// the picture until it's put down again.
struct Sel {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    mask: Option<Vec<bool>>,
    float: Option<Image>,
}

impl Sel {
    fn rect(&self) -> Rect {
        Rect::new(self.x, self.y, self.w, self.h)
    }
    fn in_mask(&self, i: i32, j: i32) -> bool {
        match &self.mask {
            Some(m) => i >= 0 && j >= 0 && i < self.w && j < self.h && m[(j * self.w + i) as usize],
            None => true,
        }
    }
    fn hit(&self, x: i32, y: i32) -> bool {
        if !self.rect().contains(x, y) {
            return false;
        }
        match &self.float {
            Some(f) => f.get(x - self.x, y - self.y) >> 24 >= 128,
            None => self.in_mask(x - self.x, y - self.y),
        }
    }
}

struct TextEd {
    x: i32,
    y: i32,
    s: String,
}

enum Drag {
    Stroke { last: (i32, i32), pencil: Color },
    Figure { a: (i32, i32), b: (i32, i32) },
    Marquee { a: (i32, i32), b: (i32, i32) },
    Lasso { pts: Vec<(i32, i32)> },
    Move { gx: i32, gy: i32 },
    Pan { mx: i32, my: i32, sx: i32, sy: i32 },
}

struct Doc {
    win: WinId,
    path: Option<PathBuf>,
    name: String,
    img: Image,
    undo: Vec<Image>,
    redo: Vec<Image>,
    version: u64,
    saved: u64,
    zoom: i32,
    sx: i32,
    sy: i32,
    grid: bool,
    sel: Option<Sel>,
    text: Option<TextEd>,
    drag: Option<Drag>,
    closing: bool,
}

impl Doc {
    fn dirty(&self) -> bool {
        self.version != self.saved
    }
    fn title(&self) -> String {
        self.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| self.name.clone())
    }
    fn push_undo(&mut self) {
        self.undo.push(self.img.clone());
        // Keep at most ~400 MB of history (and always a few steps).
        let per = (self.img.w.max(1) as usize) * (self.img.h.max(1) as usize) * 4;
        let max = (400 << 20) / per;
        let max = max.clamp(4, 40);
        while self.undo.len() > max {
            self.undo.remove(0);
        }
        self.redo.clear();
    }
    fn touch(&mut self) {
        self.version += 1;
    }
    /// Lift a selection's pixels out of the picture (leaving paper behind,
    /// unless `dup`).
    fn lift(&mut self, dup: bool, bg: Color) {
        let Some(s) = self.sel.as_mut() else { return };
        if s.float.is_some() {
            return;
        }
        let mut f = crop(&self.img, s.rect());
        for j in 0..s.h {
            for i in 0..s.w {
                if !s.in_mask(i, j) {
                    f.px[(j * s.w + i) as usize] = 0;
                } else if !dup {
                    set(&mut self.img, s.x + i, s.y + j, bg);
                }
            }
        }
        s.float = Some(f);
        self.version += 1;
    }
    /// Put a floating selection down and deselect.
    fn drop_sel(&mut self) {
        if let Some(s) = self.sel.take() {
            if let Some(f) = s.float {
                stamp(&mut self.img, &f, s.x, s.y);
                self.version += 1;
            }
        }
    }
    /// The selected pixels (clear outside a lasso shape).
    fn sel_image(&self) -> Option<Image> {
        let s = self.sel.as_ref()?;
        if let Some(f) = &s.float {
            return Some(f.clone());
        }
        let mut f = crop(&self.img, s.rect());
        for j in 0..s.h {
            for i in 0..s.w {
                if !s.in_mask(i, j) {
                    f.px[(j * s.w + i) as usize] = 0;
                }
            }
        }
        Some(f)
    }
}

/// Where the picture is drawn in the window.
#[derive(Clone, Copy)]
struct Vw {
    view: Rect,
    ox: i32,
    oy: i32,
    z: i32,
}

impl Vw {
    fn doc(&self, mx: i32, my: i32) -> (i32, i32) {
        ((mx - self.ox).div_euclid(self.z), (my - self.oy).div_euclid(self.z))
    }
    fn screen(&self, r: Rect) -> Rect {
        Rect::new(self.ox + r.x * self.z, self.oy + r.y * self.z, r.w * self.z, r.h * self.z)
    }
    fn px(&self, c: &mut Canvas, x: i32, y: i32, col: Color) {
        raw_rect(c, Rect::new(self.ox + x * self.z, self.oy + y * self.z, self.z, self.z), col);
    }
}

// ---- the program ------------------------------------------------------------------

const FACES: &[(Face, &str, &str)] = &[
    (Face::Views, "views", "Platinum Views"),
    (Face::System, "system", "Platinum System"),
    (Face::Sans, "sans", "Sans Serif"),
    (Face::Serif, "serif", "Serif"),
    (Face::Mono, "mono", "Monospace"),
];

fn sizes(f: Face) -> Vec<i32> {
    match f {
        Face::Views | Face::System => (1..=6).map(|n| n * f.native()).collect(),
        _ => vec![9, 10, 12, 14, 18, 24, 36, 48, 72],
    }
}

pub struct Easel {
    docs: Vec<Doc>,
    untitled: usize,
    quitting: bool,
    tool: Tool,
    p: Paint,
    face: Face,
    size: i32,
    style: Style,
    rng: u64,
    /// The last thing copied, kept whole (with its lasso shape).
    clip: Option<Image>,
    icons: Vec<Image>,
}

const ABOUT: &str = "Paint pictures pixel by pixel with brushes, patterns, shapes and text.\n\nHold Shift to draw straight lines, squares and circles. Hold Option (Alt) while dragging a selection to copy it, or while clicking with the eyedropper to pick the background colour. Right-click a colour to make it the background. Double-click the eraser to erase everything, or the marquee to select everything.";

pub fn run(args: Vec<String>) {
    neoui::run("Easel", "NeoOS9-Easel", icons::icon("app-easel", 32), move |cx| {
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7) | 1;
        let mut e = Easel {
            docs: vec![],
            untitled: 0,
            quitting: false,
            tool: Tool::Brush,
            p: Paint { fg: BLACK, bg: WHITE, pat: 0, width: 0, brush: 2 },
            face: Face::System,
            size: 12,
            style: Style::default(),
            rng: seed,
            clip: None,
            icons: TOOLS.iter().map(|&t| tool_icon(t)).collect(),
        };
        let files: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
        if files.is_empty() {
            e.new_doc(cx, None, Image::filled(NEW_W, NEW_H, WHITE));
        }
        for f in files {
            e.open(cx, Path::new(f));
        }
        e
    });
}

impl Easel {
    fn font(&self) -> &'static Font {
        font::sized(self.face, self.size)
    }

    fn idx(&self, win: WinId) -> Option<usize> {
        self.docs.iter().position(|d| d.win == win)
    }

    fn new_doc(&mut self, cx: &mut Cx, path: Option<PathBuf>, img: Image) -> usize {
        let n = self.docs.len() as i32;
        let name = if path.is_none() {
            self.untitled += 1;
            if self.untitled == 1 {
                "untitled".to_string()
            } else {
                format!("untitled {}", self.untitled)
            }
        } else {
            String::new()
        };
        let (w, h) = ((img.w + TW + pw::SB + 24).clamp(600, 1100), (img.h + PH + pw::SB + 24).clamp(440, 800));
        let mut d = Doc {
            win: 0,
            path,
            name,
            img,
            undo: vec![],
            redo: vec![],
            version: 0,
            saved: 0,
            zoom: 1,
            sx: 0,
            sy: 0,
            grid: true,
            sel: None,
            text: None,
            drag: None,
            closing: false,
        };
        d.win = cx.open_window(WindowSpec::new(&d.title(), w, h).at(50 + (n % 8) * 22, 40 + (n % 8) * 22).min(580, 440).icon(icons::icon("app-easel", 32)));
        self.docs.push(d);
        self.docs.len() - 1
    }

    fn open(&mut self, cx: &mut Cx, p: &Path) {
        if let Some(d) = self.docs.iter().find(|d| d.path.as_deref() == Some(p)) {
            cx.activate(d.win);
            return;
        }
        let Some(img) = super::media::load_picture(p) else {
            cx.alert(None, "err", "stop", &format!("“{}” could not be opened.", p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()), "Easel opens PNG and JPEG pictures (and other kinds if ffmpeg is installed).", &["OK"]);
            return;
        };
        if img.w > 10000 || img.h > 10000 {
            cx.alert(None, "err", "stop", "This picture is too large for Easel.", "Easel opens pictures up to 10000 pixels wide and high.", &["OK"]);
            return;
        }
        let img = flatten(img);
        // Use an untouched untitled window if there is one.
        if let Some(i) = self.docs.iter().position(|d| d.path.is_none() && d.version == 0) {
            let d = &mut self.docs[i];
            d.path = Some(p.to_path_buf());
            d.img = img;
            d.undo.clear();
            d.redo.clear();
            cx.set_title(d.win, &d.title());
            cx.activate(d.win);
            return;
        }
        self.new_doc(cx, Some(p.to_path_buf()), img);
    }

    fn save(&mut self, cx: &mut Cx, i: usize, ask: bool) {
        let d = &self.docs[i];
        match (&d.path, ask) {
            (Some(p), false) => {
                let p = p.clone();
                self.write(cx, i, &p);
            }
            _ => {
                let dir = d.path.as_ref().and_then(|p| p.parent().map(|p| p.to_path_buf())).or_else(|| Some(platinum::theme::home().join("Pictures")).filter(|p| p.is_dir()));
                let name = d.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| format!("{}.png", d.name));
                cx.ask_save(Some(d.win), &format!("save:{}", d.win), dir, &name);
            }
        }
    }

    fn write(&mut self, cx: &mut Cx, i: usize, p: &Path) {
        self.settle(i);
        let d = &mut self.docs[i];
        let mut p = p.to_path_buf();
        let ext = p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
        if ext.is_empty() {
            p.set_extension("png");
        }
        let res = match encode_png(&d.img, false) {
            None => Err("The picture couldn't be encoded.".to_string()),
            Some(bytes) if ext.is_empty() || ext == "png" => std::fs::write(&p, bytes).map_err(|e| e.to_string()),
            Some(bytes) => {
                // Other kinds go through ffmpeg.
                if neoui::xdg::which("ffmpeg").is_none() {
                    Err(format!("Easel saves pictures as PNG. Saving as “.{ext}” needs ffmpeg."))
                } else {
                    let tmp = std::env::temp_dir().join(format!("easel-{}.png", std::process::id()));
                    let r = std::fs::write(&tmp, bytes).map_err(|e| e.to_string()).and_then(|_| {
                        let t = tmp.to_string_lossy().to_string();
                        let o = p.to_string_lossy().to_string();
                        super::run_cmd("ffmpeg", &["-nostdin", "-y", "-v", "error", "-i", &t, &o])
                    });
                    let _ = std::fs::remove_file(&tmp);
                    r
                }
            }
        };
        match res {
            Ok(()) => {
                d.path = Some(p);
                d.saved = d.version;
                cx.set_title(d.win, &d.title());
                if d.closing {
                    let w = d.win;
                    self.docs.remove(i);
                    cx.close(w);
                    self.continue_quit(cx);
                }
            }
            Err(e) => {
                d.closing = false;
                self.quitting = false;
                cx.alert(Some(d.win), "err", "stop", &format!("“{}” could not be saved.", p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()), &e, &["OK"]);
            }
        }
    }

    fn try_close(&mut self, cx: &mut Cx, i: usize) -> bool {
        let d = &self.docs[i];
        if d.dirty() || d.text.as_ref().map(|t| !t.s.is_empty()).unwrap_or(false) {
            cx.activate(d.win);
            cx.alert(Some(d.win), &format!("close:{}", d.win), "caution", &format!("Save changes to the picture “{}” before closing?", d.title()), "", &["Save", "Cancel", "Don't Save"]);
            false
        } else {
            let w = d.win;
            self.docs.remove(i);
            cx.close(w);
            true
        }
    }

    fn continue_quit(&mut self, cx: &mut Cx) {
        if !self.quitting {
            return;
        }
        while !self.docs.is_empty() {
            if !self.try_close(cx, 0) {
                return;
            }
        }
        cx.quit();
    }

    /// Set any text being typed into the picture.
    fn commit_text(&mut self, i: usize) {
        let (f, st, fg) = (self.font(), self.style, self.p.fg);
        let d = &mut self.docs[i];
        if let Some(t) = d.text.take() {
            if !t.s.is_empty() {
                d.push_undo();
                let img = render_text(&t.s, f, st, fg);
                stamp(&mut d.img, &img, t.x, t.y);
                d.touch();
            }
        }
    }

    /// Finish text and put down any selection.
    fn settle(&mut self, i: usize) {
        self.commit_text(i);
        self.docs[i].drop_sel();
        self.docs[i].drag = None;
    }

    fn set_tool(&mut self, t: Tool) {
        for i in 0..self.docs.len() {
            self.commit_text(i);
            if !matches!(t, Tool::Select | Tool::Lasso | Tool::Hand | Tool::Zoom) {
                self.docs[i].drop_sel();
            }
        }
        self.tool = t;
    }

    /// The picture's area of a window `w`×`h`.
    fn view_of(w: i32, h: i32) -> Rect {
        Rect::new(TW, 0, w - TW - pw::SB, h - PH - pw::SB)
    }

    /// Change the zoom keeping the picture point under (mx, my) still.
    fn zoom_to(d: &mut Doc, nz: i32, view: Rect, mx: i32, my: i32) {
        let nz = nz.clamp(1, 16);
        if nz == d.zoom {
            return;
        }
        let (cw, ch) = (d.img.w * d.zoom, d.img.h * d.zoom);
        let ox = if cw <= view.w { view.x + (view.w - cw) / 2 } else { view.x - d.sx };
        let oy = if ch <= view.h { view.y + (view.h - ch) / 2 } else { view.y - d.sy };
        let fx = (mx - ox) as f32 / d.zoom as f32;
        let fy = (my - oy) as f32 / d.zoom as f32;
        d.zoom = nz;
        d.sx = (fx * nz as f32) as i32 - (mx - view.x);
        d.sy = (fy * nz as f32) as i32 - (my - view.y);
    }

    fn zoom_step(d: &mut Doc, up: bool, view: Rect, mx: i32, my: i32) {
        let k = ZOOMS.iter().position(|&z| z == d.zoom).unwrap_or(0);
        let nk = if up { (k + 1).min(ZOOMS.len() - 1) } else { k.saturating_sub(1) };
        Self::zoom_to(d, ZOOMS[nk], view, mx, my);
    }

    /// Apply a picture change to the selection (lifting it first), or to
    /// the whole picture.
    fn transform(&mut self, i: usize, f: impl Fn(&Image) -> Image) {
        self.commit_text(i);
        let bg = self.p.bg;
        let d = &mut self.docs[i];
        d.push_undo();
        if d.sel.is_some() {
            d.lift(false, bg);
            let s = d.sel.as_mut().unwrap();
            let fl = s.float.as_ref().unwrap();
            let n = f(fl);
            // Keep it centred where it was (rotation swaps the sides).
            s.x += (s.w - n.w) / 2;
            s.y += (s.h - n.h) / 2;
            s.w = n.w;
            s.h = n.h;
            if s.mask.is_some() {
                s.mask = Some(n.px.iter().map(|p| p >> 24 >= 128).collect());
            }
            s.float = Some(n);
        } else {
            d.img = f(&d.img);
        }
        d.touch();
    }

    fn copy(&mut self, cx: &mut Cx, i: usize) -> bool {
        let Some(img) = self.docs[i].sel_image() else { return false };
        if let Some(png) = encode_png(&img, true) {
            cx.set_clipboard_image(png);
        }
        self.clip = Some(img);
        true
    }

    fn clear_sel(&mut self, i: usize) {
        let bg = self.p.bg;
        let d = &mut self.docs[i];
        let Some(s) = d.sel.take() else { return };
        if s.float.is_none() {
            d.push_undo();
            for j in 0..s.h {
                for k in 0..s.w {
                    if s.in_mask(k, j) {
                        set(&mut d.img, s.x + k, s.y + j, bg);
                    }
                }
            }
        }
        d.touch();
    }

    fn paste(&mut self, cx: &mut Cx, i: usize) {
        let img = if cx.owns_clipboard() && self.clip.is_some() { self.clip.clone() } else { cx.clipboard_image().and_then(|b| Image::from_png(&b)) };
        let Some(img) = img else {
            cx.beep();
            return;
        };
        self.settle(i);
        let (w, h) = cx.size(self.docs[i].win);
        let view = Self::view_of(w, h);
        let d = &mut self.docs[i];
        d.push_undo();
        // At the top left of what's showing.
        let (cw, ch) = (d.img.w * d.zoom, d.img.h * d.zoom);
        let x = if cw <= view.w { 0 } else { d.sx / d.zoom };
        let y = if ch <= view.h { 0 } else { d.sy / d.zoom };
        let mask = img.px.iter().any(|p| p >> 24 < 128).then(|| img.px.iter().map(|p| p >> 24 >= 128).collect());
        d.sel = Some(Sel { x, y, w: img.w, h: img.h, mask, float: Some(img) });
        d.touch();
        if !matches!(self.tool, Tool::Select | Tool::Lasso) {
            self.tool = Tool::Select;
        }
    }

    fn select_all(&mut self, i: usize) {
        self.settle(i);
        let d = &mut self.docs[i];
        d.sel = Some(Sel { x: 0, y: 0, w: d.img.w, h: d.img.h, mask: None, float: None });
        if !matches!(self.tool, Tool::Select | Tool::Lasso) {
            self.tool = Tool::Select;
        }
    }

    fn undo(&mut self, i: usize) {
        let d = &mut self.docs[i];
        d.drag = None;
        if d.text.take().map(|t| !t.s.is_empty()).unwrap_or(false) {
            return;
        }
        if let Some(prev) = d.undo.pop() {
            d.redo.push(std::mem::replace(&mut d.img, prev));
            d.sel = None;
            d.touch();
        }
    }

    fn redo(&mut self, i: usize) {
        let d = &mut self.docs[i];
        if let Some(next) = d.redo.pop() {
            d.undo.push(std::mem::replace(&mut d.img, next));
            d.sel = None;
            d.text = None;
            d.touch();
        }
    }

    // ---- drawing the window ----------------------------------------------------

    fn tools_ui(&mut self, ui: &mut Ui, i: usize, h: i32) {
        ui.fill(Rect::new(0, 0, TW, h), gray(0xD));
        ui.c.vline(TW - 1, 0, h - 1, gray(8));
        for (k, &t) in TOOLS.iter().enumerate() {
            let r = Rect::new(4 + (k as i32 % 2) * BTN, 4 + (k as i32 / 2) * BTN, BTN, BTN);
            pw::bevel_button(ui.c, r, self.tool == t);
            draw_icon(ui.c, &self.icons[k], r.x + (BTN - 16) / 2, r.y + (BTN - 16) / 2);
            if ui.pressed_in(r) {
                if ui.double_clicked_in(r) {
                    match t {
                        Tool::Eraser => {
                            self.settle(i);
                            let bg = self.p.bg;
                            let d = &mut self.docs[i];
                            d.push_undo();
                            d.img.px.fill(bg);
                            d.touch();
                        }
                        Tool::Select => self.select_all(i),
                        Tool::Zoom | Tool::Hand => {
                            let d = &mut self.docs[i];
                            d.zoom = 1;
                            d.sx = 0;
                            d.sy = 0;
                        }
                        _ => {}
                    }
                } else {
                    self.set_tool(t);
                }
                ui.changed();
            }
        }
        // Line widths.
        let y0 = 4 + 9 * BTN + 6;
        let wr = Rect::new(4, y0, 2 * BTN, WIDTHS.len() as i32 * 9 + 4);
        pw::sunken(ui.c, wr, WHITE);
        for (k, &wd) in WIDTHS.iter().enumerate() {
            let row = Rect::new(wr.x + 1, wr.y + 2 + k as i32 * 9, wr.w - 2, 9);
            if self.p.width == k {
                ui.fill(Rect::new(row.x + 1, row.y, row.w - 2, row.h), gray(0xC));
            }
            ui.fill(Rect::new(row.x + 8, row.y + (9 - wd) / 2, row.w - 16, wd), BLACK);
            if ui.pressed_in(row) {
                self.p.width = k;
                ui.changed();
            }
        }
        // Brush shapes.
        let y1 = wr.bottom() + 6;
        for (k, &b) in BRUSHES.iter().enumerate() {
            let r = Rect::new(4 + (k as i32 % 2) * BTN, y1 + (k as i32 / 2) * 19, BTN, 19);
            let on = self.p.brush == k;
            pw::sunken(ui.c, r, if on { gray(0xC) } else { WHITE });
            let (cx, cy) = (r.x + BTN / 2, r.y + 9);
            for (x, y) in brush_offsets(b) {
                ui.c.put(cx + x, cy + y, BLACK);
            }
            if ui.pressed_in(r) {
                self.p.brush = k;
                if !matches!(self.tool, Tool::Brush | Tool::Spray) {
                    self.set_tool(Tool::Brush);
                }
                ui.changed();
            }
        }
    }

    fn palette_ui(&mut self, ui: &mut Ui, r: Rect) {
        ui.fill(r, gray(0xD));
        ui.c.hline(r.x, r.right() - 1, r.y, gray(8));
        ui.c.hline(r.x, r.right() - 1, r.y + 1, WHITE);
        // The current fill.
        let cur = Rect::new(r.x + 8, r.y + 6, 36, 36);
        ui.c.outline(cur, BLACK);
        let p = self.p;
        for y in 1..cur.h - 1 {
            for x in 1..cur.w - 1 {
                ui.c.put_raw(cur.x + x, cur.y + y, p.at(x - 1, y - 1));
            }
        }
        // Foreground and background colours; click to swap.
        let bgr = Rect::new(cur.right() + 20, r.y + 18, 20, 20);
        let fgr = Rect::new(cur.right() + 10, r.y + 8, 20, 20);
        for (rr, c) in [(bgr, p.bg), (fgr, p.fg)] {
            ui.c.outline(rr, BLACK);
            ui.c.outline(rr.inset(1), WHITE);
            raw_rect(ui.c, rr.inset(2), c);
        }
        if ui.pressed_in(Rect::new(fgr.x, fgr.y, bgr.right() - fgr.x, bgr.bottom() - fgr.y)) {
            std::mem::swap(&mut self.p.fg, &mut self.p.bg);
            ui.changed();
        }
        // Patterns, shown in black and white.
        let px0 = bgr.right() + 12;
        for (k, pat) in PATTERNS.iter().enumerate() {
            let c = Rect::new(px0 + (k % PAT_COLS) as i32 * 18, r.y + 6 + (k / PAT_COLS) as i32 * 18, 17, 17);
            ui.c.outline(c, BLACK);
            for y in 0..15 {
                for x in 0..15 {
                    let on = (pat[(y & 7) as usize] >> (7 - (x & 7))) & 1 == 1;
                    ui.c.put_raw(c.x + 1 + x, c.y + 1 + y, if on { BLACK } else { WHITE });
                }
            }
            if self.p.pat == k {
                ui.c.outline(c.inset(-1), BLACK);
                ui.c.outline(c.inset(1), WHITE);
            }
            if ui.pressed_in(c) {
                self.p.pat = k;
                ui.changed();
            }
        }
        // Colours: click for the foreground, right-click for the background.
        let cx0 = px0 + PAT_COLS as i32 * 18 + 12;
        for (k, &col) in COLORS.iter().enumerate() {
            let c = Rect::new(cx0 + (k % 8) as i32 * 18, r.y + 6 + (k / 8) as i32 * 18, 17, 17);
            ui.c.outline(c, BLACK);
            raw_rect(ui.c, c.inset(1), col);
            if p.fg == col {
                ui.c.outline(c.inset(1), if platinum::canvas::luma(col) > 128 { BLACK } else { WHITE });
            }
            if ui.pressed_in(c) {
                if ui.mods().shift {
                    self.p.bg = col;
                } else {
                    self.p.fg = col;
                }
                ui.changed();
            } else if ui.right_pressed_in(c) {
                self.p.bg = col;
                ui.changed();
            }
        }
    }

    fn canvas_ui(&mut self, ui: &mut Ui, i: usize, area: Rect) {
        let sb = pw::SB;
        let view = Rect::new(area.x, area.y, area.w - sb, area.h - sb);
        let tool = self.tool;
        let p = self.p;
        let font = self.font();
        let style = self.style;
        let d = &mut self.docs[i];
        let z = d.zoom;
        let (cw, ch) = (d.img.w * z, d.img.h * z);
        let (max_x, max_y) = ((cw - view.w).max(0), (ch - view.h).max(0));
        let s = ui.take_scroll(view);
        if s != 0 {
            if ui.mods().shift {
                d.sx += s * 40;
            } else {
                d.sy += s * 40;
            }
        }
        if ui.hover(view) && ui.input().scroll_x != 0 {
            d.sx += ui.input().scroll_x * 40;
        }
        d.sx = d.sx.clamp(0, max_x);
        d.sy = d.sy.clamp(0, max_y);
        ui.scrollbar(Rect::new(view.right(), view.y, sb, view.h), true, &mut d.sy, max_y, view.h, 16 * z);
        ui.scrollbar(Rect::new(view.x, view.bottom(), view.w, sb), false, &mut d.sx, max_x, view.w, 16 * z);
        ui.fill(Rect::new(view.right(), view.bottom(), sb, sb), gray(0xD));
        let ox = if cw <= view.w { view.x + (view.w - cw) / 2 } else { view.x - d.sx };
        let oy = if ch <= view.h { view.y + (view.h - ch) / 2 } else { view.y - d.sy };
        let v = Vw { view, ox, oy, z };

        // Input.
        let (mx, my) = ui.mouse();
        let (dx, dy) = v.doc(mx, my);
        let mods = ui.mods();
        let in_sel = d.sel.as_ref().map(|s| s.hit(dx, dy)).unwrap_or(false);
        let shape = match tool {
            Tool::Text => platinum::cursors::Shape::IBeam,
            Tool::Hand => platinum::cursors::Shape::Hand,
            Tool::Select | Tool::Lasso if in_sel => platinum::cursors::Shape::Move,
            Tool::Zoom | Tool::Picker => platinum::cursors::Shape::Arrow,
            _ => platinum::cursors::Shape::Cross,
        };
        ui.cursor_rect(view, shape);
        let pressed = ui.pressed_in(view);
        let mut begin: Option<Tool> = None;
        if pressed {
            begin = Some(tool);
        }
        let _ = d;
        if let Some(t) = begin {
            self.begin(ui.cx, i, t, v, (mx, my), (dx, dy), mods);
            ui.changed();
        }
        let d = &mut self.docs[i];
        if ui.mouse_down() && d.drag.is_some() {
            Self::update(d, tool, &p, &mut self.rng, v, (mx, my), (dx, dy), mods.shift);
            if tool == Tool::Spray {
                ui.frame_in(30);
            }
            ui.changed();
        } else if d.drag.is_some() {
            Self::finish(d, tool, &p);
            ui.changed();
        }
        if let Some(id) = ui.context_menu(
            view,
            &[
                MenuItem::new("edit.cut", "Cut").enabled(self.docs[i].sel.is_some()),
                MenuItem::new("edit.copy", "Copy").enabled(self.docs[i].sel.is_some()),
                MenuItem::new("edit.paste", "Paste"),
                MenuItem::new("edit.clear", "Clear").enabled(self.docs[i].sel.is_some()),
                MenuItem::sep(),
                MenuItem::new("edit.select_all", "Select All"),
                MenuItem::sep(),
                MenuItem::new("v.in", "Zoom In"),
                MenuItem::new("v.out", "Zoom Out"),
            ],
        ) {
            let w = ui.win;
            self.menu(ui.cx, w, &id);
        }
        let d = &mut self.docs[i];

        // The picture.
        ui.c.push_clip(view);
        ui.fill(view, gray(9));
        ui.fill(Rect::new(ox + 3, oy + 3, cw, ch), gray(5));
        ui.c.image_scaled(&d.img, Rect::new(ox, oy, cw, ch));
        if let Some(s) = &d.sel {
            if let Some(f) = &s.float {
                ui.c.image_scaled(f, v.screen(s.rect()));
            }
        }
        if d.grid && z >= 4 {
            let vis = view.intersect(&Rect::new(ox, oy, cw, ch));
            let gx0 = (vis.x - ox) / z;
            let gy0 = (vis.y - oy) / z;
            for gx in gx0..=(vis.right() - ox) / z {
                ui.c.vline(ox + gx * z, vis.y, vis.bottom() - 1, 0x40_80_80_80);
            }
            for gy in gy0..=(vis.bottom() - oy) / z {
                ui.c.hline(vis.x, vis.right() - 1, oy + gy * z, 0x40_80_80_80);
            }
        }
        // What's being drawn.
        match &d.drag {
            Some(Drag::Figure { a, b }) => {
                draw_figure(tool, *a, *b, &p, &mut |x, y, c| v.px(ui.c, x, y, c));
            }
            Some(Drag::Marquee { a, b }) => ants(ui.c, v.screen(span(*a, *b)), 0),
            Some(Drag::Lasso { pts }) => {
                for k in 1..pts.len() {
                    let (a, b) = (pts[k - 1], pts[k]);
                    let h = z / 2;
                    line(ox + a.0 * z + h, oy + a.1 * z + h, ox + b.0 * z + h, oy + b.1 * z + h, &mut |x, y| {
                        ui.c.put_raw(x, y, if (x + y) / 3 % 2 == 0 { BLACK } else { WHITE });
                    });
                }
            }
            _ => {}
        }
        if let Some(t) = &d.text {
            let img = render_text(&t.s, font, style, p.fg);
            ui.c.image_scaled(&img, Rect::new(ox + t.x * z, oy + t.y * z, img.w * z, img.h * z));
            let lines: Vec<&str> = t.s.split('\n').collect();
            let last = lines.last().copied().unwrap_or("");
            let cx = ox + (t.x + 1 + font.width(last)) * z;
            let cy = oy + (t.y + (lines.len() as i32 - 1) * font.height) * z;
            raw_rect(ui.c, Rect::new(cx, cy, z.max(1), font.height * z), BLACK);
            ui.c.dotted_outline(Rect::new(ox + t.x * z - 2, oy + t.y * z - 2, img.w * z + 4, img.h * z + 4), gray(6));
        }
        if let Some(s) = &d.sel {
            let phase = ((std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) / 150) % 8) as i32;
            match &s.mask {
                None => ants(ui.c, v.screen(s.rect()), phase),
                Some(_) => {
                    // Ants along the lasso shape's edge.
                    let float_a = |i: i32, j: i32| match &s.float {
                        Some(f) => f.get(i, j) >> 24 >= 128,
                        None => s.in_mask(i, j),
                    };
                    for j in 0..s.h {
                        for k in 0..s.w {
                            if !float_a(k, j) {
                                continue;
                            }
                            let (sx, sy) = (ox + (s.x + k) * z, oy + (s.y + j) * z);
                            let col = |n: i32| if (n + phase).rem_euclid(8) < 4 { BLACK } else { WHITE };
                            if !float_a(k - 1, j) {
                                for q in 0..z {
                                    ui.c.put_raw(sx, sy + q, col(sx + sy + q));
                                }
                            }
                            if !float_a(k + 1, j) {
                                for q in 0..z {
                                    ui.c.put_raw(sx + z - 1, sy + q, col(sx + sy + q));
                                }
                            }
                            if !float_a(k, j - 1) {
                                for q in 0..z {
                                    ui.c.put_raw(sx + q, sy, col(sx + q + sy));
                                }
                            }
                            if !float_a(k, j + 1) {
                                for q in 0..z {
                                    ui.c.put_raw(sx + q, sy + z - 1, col(sx + q + sy));
                                }
                            }
                        }
                    }
                }
            }
            if ui.window_focused() {
                ui.frame_in(150);
            }
        }
        // The eraser's outline follows the pointer.
        if tool == Tool::Eraser && ui.hover(view) {
            let s = eraser_size(z);
            let r = v.screen(Rect::new(dx - s / 2, dy - s / 2, s, s));
            ui.c.outline(r, BLACK);
            ui.c.outline(r.inset(1), WHITE);
            ui.want_motion();
        }
        ui.c.pop();
    }

    // ---- mouse --------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn begin(&mut self, cx: &mut Cx, i: usize, tool: Tool, v: Vw, m: (i32, i32), at: (i32, i32), mods: neoui::Mods) {
        let p = self.p;
        if tool != Tool::Text {
            self.commit_text(i);
        }
        match tool {
            Tool::Select | Tool::Lasso => {
                let d = &mut self.docs[i];
                if let Some(s) = &d.sel {
                    if s.hit(at.0, at.1) {
                        if s.float.is_none() {
                            d.push_undo();
                            d.lift(mods.alt, p.bg);
                        } else if mods.alt {
                            // Option-drag a floating selection: leave a copy.
                            let s = d.sel.as_ref().unwrap();
                            let (f, x, y) = (s.float.clone().unwrap(), s.x, s.y);
                            d.push_undo();
                            stamp(&mut d.img, &f, x, y);
                            d.touch();
                        }
                        let s = d.sel.as_ref().unwrap();
                        d.drag = Some(Drag::Move { gx: at.0 - s.x, gy: at.1 - s.y });
                        return;
                    }
                }
                d.drop_sel();
                d.drag = Some(if tool == Tool::Select { Drag::Marquee { a: at, b: at } } else { Drag::Lasso { pts: vec![at] } });
            }
            Tool::Hand => {
                let d = &mut self.docs[i];
                d.drag = Some(Drag::Pan { mx: m.0, my: m.1, sx: d.sx, sy: d.sy });
            }
            Tool::Text => {
                self.commit_text(i);
                let f = self.font();
                let d = &mut self.docs[i];
                d.drop_sel();
                d.text = Some(TextEd { x: at.0, y: at.1 - f.baseline + 2, s: String::new() });
            }
            Tool::Bucket => {
                let d = &mut self.docs[i];
                d.drop_sel();
                if d.img.get(at.0, at.1) >> 24 != 0 {
                    d.push_undo();
                    flood(&mut d.img, at.0, at.1, &p);
                    d.touch();
                }
            }
            Tool::Picker => {
                let c = self.docs[i].img.get(at.0, at.1);
                if c >> 24 != 0 {
                    if mods.alt || mods.shift {
                        self.p.bg = c;
                    } else {
                        self.p.fg = c;
                    }
                }
            }
            Tool::Zoom => {
                let d = &mut self.docs[i];
                Self::zoom_step(d, !(mods.alt || mods.shift), v.view, m.0, m.1);
            }
            Tool::Pencil | Tool::Brush | Tool::Eraser | Tool::Spray => {
                let d = &mut self.docs[i];
                d.drop_sel();
                d.push_undo();
                let pencil = if d.img.get(at.0, at.1) == p.fg { p.bg } else { p.fg };
                let img = &mut d.img;
                if tool == Tool::Spray {
                    spray(img, &p, &mut self.rng, at);
                } else {
                    stroke(tool, &p, v.z, at, at, pencil, &mut |x, y, c| set(img, x, y, c));
                }
                d.touch();
                d.drag = Some(Drag::Stroke { last: at, pencil });
            }
            _ => {
                // Lines and shapes.
                let d = &mut self.docs[i];
                d.drop_sel();
                d.drag = Some(Drag::Figure { a: at, b: at });
            }
        }
        let _ = cx;
    }

    #[allow(clippy::too_many_arguments)]
    fn update(d: &mut Doc, tool: Tool, p: &Paint, rng: &mut u64, v: Vw, m: (i32, i32), at: (i32, i32), shift: bool) {
        match d.drag.as_mut() {
            Some(Drag::Stroke { last, pencil }) => {
                let img = &mut d.img;
                if tool == Tool::Spray {
                    spray(img, p, rng, at);
                } else if *last != at {
                    stroke(tool, p, v.z, *last, at, *pencil, &mut |x, y, c| set(img, x, y, c));
                }
                *last = at;
            }
            Some(Drag::Figure { a, b }) => *b = if shift { constrain(tool, *a, at) } else { at },
            Some(Drag::Marquee { a, b }) => *b = if shift { constrain(Tool::Box, *a, at) } else { at },
            Some(Drag::Lasso { pts }) => {
                if pts.last() != Some(&at) {
                    pts.push(at);
                }
            }
            Some(Drag::Move { gx, gy }) => {
                let (gx, gy) = (*gx, *gy);
                if let Some(s) = d.sel.as_mut() {
                    s.x = at.0 - gx;
                    s.y = at.1 - gy;
                }
            }
            Some(Drag::Pan { mx, my, sx, sy }) => {
                d.sx = *sx - (m.0 - *mx);
                d.sy = *sy - (m.1 - *my);
            }
            None => {}
        }
    }

    fn finish(d: &mut Doc, tool: Tool, p: &Paint) {
        let bounds = Rect::new(0, 0, d.img.w, d.img.h);
        match d.drag.take() {
            Some(Drag::Figure { a, b }) => {
                d.push_undo();
                let img = &mut d.img;
                draw_figure(tool, a, b, p, &mut |x, y, c| set(img, x, y, c));
                d.touch();
            }
            Some(Drag::Marquee { a, b }) => {
                let r = span(a, b).intersect(&bounds);
                d.sel = (a != b && !r.is_empty()).then(|| Sel { x: r.x, y: r.y, w: r.w, h: r.h, mask: None, float: None });
            }
            Some(Drag::Lasso { pts }) => {
                if pts.len() < 3 {
                    return;
                }
                let x0 = pts.iter().map(|p| p.0).min().unwrap();
                let x1 = pts.iter().map(|p| p.0).max().unwrap();
                let y0 = pts.iter().map(|p| p.1).min().unwrap();
                let y1 = pts.iter().map(|p| p.1).max().unwrap();
                let r = Rect::new(x0, y0, x1 - x0 + 1, y1 - y0 + 1).intersect(&bounds);
                if r.is_empty() {
                    return;
                }
                let m = polygon_mask(&pts, r);
                if m.iter().any(|&b| b) {
                    d.sel = Some(Sel { x: r.x, y: r.y, w: r.w, h: r.h, mask: Some(m), float: None });
                }
            }
            _ => {}
        }
    }

    fn keys_ui(&mut self, ui: &mut Ui, i: usize) {
        if self.docs[i].text.is_some() {
            let d = &mut self.docs[i];
            let t = d.text.as_mut().unwrap();
            let mut changed = false;
            if ui.key(Key::Backspace) {
                t.s.pop();
                changed = true;
            }
            if ui.key(Key::Enter) {
                t.s.push('\n');
                changed = true;
            }
            let typed = ui.typed();
            if !typed.is_empty() {
                t.s.push_str(&typed);
                changed = true;
            }
            if ui.key(Key::Escape) {
                self.commit_text(i);
                changed = true;
            }
            if changed {
                ui.changed();
            }
            return;
        }
        let bg = self.p.bg;
        if ui.key(Key::Escape) {
            self.docs[i].drop_sel();
            ui.changed();
        }
        if ui.key(Key::Backspace) || ui.key(Key::Delete) {
            self.clear_sel(i);
            ui.changed();
        }
        let step = if ui.mods().shift { 8 } else { 1 };
        for (k, dx, dy) in [(Key::Left, -step, 0), (Key::Right, step, 0), (Key::Up, 0, -step), (Key::Down, 0, step)] {
            if self.docs[i].sel.is_some() && ui.key(k) {
                let d = &mut self.docs[i];
                if d.sel.as_ref().unwrap().float.is_none() {
                    d.push_undo();
                    d.lift(false, bg);
                }
                let s = d.sel.as_mut().unwrap();
                s.x += dx;
                s.y += dy;
                ui.changed();
            }
        }
        for k in ui.keys() {
            if k.mods.cmd() || k.mods.alt {
                continue;
            }
            if let Key::Char(c) = k.key {
                let c = c.to_ascii_lowercase();
                if c == 'x' {
                    std::mem::swap(&mut self.p.fg, &mut self.p.bg);
                    ui.changed();
                } else if c == 'd' {
                    self.p.fg = BLACK;
                    self.p.bg = WHITE;
                    ui.changed();
                } else if let Some(&t) = TOOLS.iter().find(|t| t.key() == Some(c)) {
                    // Pressing a shape's key again switches it to filled.
                    let t = if self.tool == t && t.is_shape() {
                        TOOLS[TOOLS.iter().position(|&x| x == t).unwrap() + 1]
                    } else {
                        t
                    };
                    self.set_tool(t);
                    ui.changed();
                }
            }
        }
    }
}

/// Spray paint: a scatter of pattern dots around the pointer.
fn spray(img: &mut Image, p: &Paint, rng: &mut u64, at: (i32, i32)) {
    let r = 9;
    for _ in 0..14 {
        let v = xorshift(rng);
        let (a, b) = ((v % (2 * r + 1) as u64) as i32 - r, ((v >> 16) % (2 * r + 1) as u64) as i32 - r);
        if a * a + b * b <= r * r {
            set(img, at.0 + a, at.1 + b, p.at(at.0 + a, at.1 + b));
        }
    }
}

/// Marching ants around a screen rectangle.
fn ants(c: &mut Canvas, r: Rect, phase: i32) {
    if r.w <= 0 || r.h <= 0 {
        return;
    }
    let col = |n: i32| if (n + phase).rem_euclid(8) < 4 { BLACK } else { WHITE };
    let (x0, y0, x1, y1) = (r.x, r.y, r.right() - 1, r.bottom() - 1);
    for x in x0..=x1 {
        c.put_raw(x, y0, col(x - x0));
        c.put_raw(x, y1, col(x1 - x));
    }
    for y in y0..=y1 {
        c.put_raw(x0, y, col(y1 - y));
        c.put_raw(x1, y, col(y - y0));
    }
}

impl App for Easel {
    fn ui(&mut self, ui: &mut Ui) {
        let Some(i) = self.idx(ui.win) else { return };
        let (w, h) = (ui.w, ui.h);
        self.tools_ui(ui, i, h - PH);
        self.palette_ui(ui, Rect::new(0, h - PH, w, PH));
        self.keys_ui(ui, i);
        self.canvas_ui(ui, i, Rect::new(TW, 0, w - TW, h - PH));
    }

    fn menus(&mut self, win: WinId) -> Vec<Menu> {
        let d = self.idx(win).map(|i| &self.docs[i]);
        let dirty = d.map(|d| d.dirty()).unwrap_or(false);
        let has_path = d.map(|d| d.path.is_some()).unwrap_or(false);
        let has_sel = d.map(|d| d.sel.is_some()).unwrap_or(false);
        let can_undo = d.map(|d| !d.undo.is_empty() || d.text.is_some()).unwrap_or(false);
        let can_redo = d.map(|d| !d.redo.is_empty()).unwrap_or(false);
        let zoom = d.map(|d| d.zoom).unwrap_or(1);
        let grid = d.map(|d| d.grid).unwrap_or(true);
        let (face, size, st) = (self.face, self.size, self.style);
        vec![
            Menu::new(
                "File",
                vec![
                    MenuItem::new("f.new", "New").key("N"),
                    MenuItem::new("f.open", "Open…").key("O"),
                    MenuItem::sep(),
                    MenuItem::new("f.close", "Close").key("W"),
                    MenuItem::new("f.save", "Save").key("S").enabled(dirty || !has_path),
                    MenuItem::new("f.save_as", "Save As…").key("shift+S"),
                    MenuItem::new("f.revert", "Revert").enabled(dirty && has_path),
                    MenuItem::sep(),
                    MenuItem::new("f.reveal", "Show in Seeker").enabled(has_path),
                    MenuItem::sep(),
                    MenuItem::new("f.quit", "Quit").key("Q"),
                ],
            ),
            Menu::new(
                "Edit",
                vec![
                    MenuItem::new("edit.undo", "Undo").key("Z").enabled(can_undo),
                    MenuItem::new("edit.redo", "Redo").key("shift+Z").enabled(can_redo),
                    MenuItem::sep(),
                    MenuItem::new("edit.cut", "Cut").key("X").enabled(has_sel),
                    MenuItem::new("edit.copy", "Copy").key("C").enabled(has_sel),
                    MenuItem::new("edit.paste", "Paste").key("V"),
                    MenuItem::new("edit.clear", "Clear").enabled(has_sel),
                    MenuItem::new("edit.select_all", "Select All").key("A"),
                    MenuItem::sep(),
                    MenuItem::new("e.fill", "Fill with Pattern"),
                    MenuItem::new("e.invert", "Invert"),
                    MenuItem::new("e.trace", "Trace Edges"),
                    MenuItem::sep(),
                    MenuItem::new("e.fliph", "Flip Horizontal"),
                    MenuItem::new("e.flipv", "Flip Vertical"),
                    MenuItem::new("e.rotl", "Rotate Left").key("["),
                    MenuItem::new("e.rotr", "Rotate Right").key("]"),
                    MenuItem::sep(),
                    MenuItem::new("e.size", "Picture Size…"),
                ],
            ),
            Menu::new(
                "View",
                vec![
                    MenuItem::new("v.in", "Zoom In").key("=").enabled(zoom < 16),
                    MenuItem::new("v.out", "Zoom Out").key("-").enabled(zoom > 1),
                    MenuItem::new("v.actual", "Actual Size").key("0").enabled(zoom != 1),
                    MenuItem::sep(),
                    MenuItem::new("v.grid", "Show Pixel Grid (4× and up)").checked(grid),
                ],
            ),
            Menu::new(
                "Text",
                vec![
                    MenuItem::new("", "Font").sub(FACES.iter().map(|f| MenuItem::new(&format!("t.face:{}", f.1), f.2).checked(f.0 == face)).collect()),
                    MenuItem::new("", "Size").sub(sizes(face).iter().map(|&s| MenuItem::new(&format!("t.size:{s}"), &format!("{s} Point")).checked(s == size)).collect()),
                    MenuItem::sep(),
                    MenuItem::new("t.plain", "Plain Text").checked(!st.bold && !st.italic && !st.underline),
                    MenuItem::new("t.bold", "Bold").key("B").checked(st.bold),
                    MenuItem::new("t.italic", "Italic").key("I").checked(st.italic),
                    MenuItem::new("t.underline", "Underline").key("U").checked(st.underline),
                ],
            ),
            Menu::new("Help", vec![MenuItem::new("help.about", "About Easel…")]),
        ]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        let i = self.idx(win);
        let (fg, bg) = (self.p.fg, self.p.bg);
        let view = {
            let (w, h) = cx.size(win);
            Self::view_of(w, h)
        };
        let centre = (view.x + view.w / 2, view.y + view.h / 2);
        match (id, i) {
            ("f.new", _) => {
                self.new_doc(cx, None, Image::filled(NEW_W, NEW_H, WHITE));
            }
            ("f.open", _) => {
                let dir = i.and_then(|i| self.docs[i].path.as_ref().and_then(|p| p.parent().map(|p| p.to_path_buf()))).or_else(|| Some(platinum::theme::home().join("Pictures")).filter(|p| p.is_dir()));
                cx.ask_open(i.map(|i| self.docs[i].win), "open", dir);
            }
            ("f.close" | "file.close", Some(i)) => {
                self.try_close(cx, i);
            }
            ("f.save", Some(i)) => self.save(cx, i, false),
            ("f.save_as", Some(i)) => self.save(cx, i, true),
            ("f.revert", Some(i)) => {
                let name = self.docs[i].title();
                cx.alert(Some(win), &format!("revert:{win}"), "caution", &format!("Revert to the last saved version of “{name}”?"), "Your changes since then will be lost.", &["Revert", "Cancel"]);
            }
            ("f.reveal", Some(i)) => {
                if let Some(p) = self.docs[i].path.clone() {
                    let exe = neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or("neoos9".into());
                    let _ = neoui::xdg::spawn(&[exe, "seeker".into(), p.to_string_lossy().to_string()], None);
                }
            }
            ("f.quit" | "app.quit", _) => {
                self.quitting = true;
                self.continue_quit(cx);
            }
            ("edit.undo", Some(i)) => self.undo(i),
            ("edit.redo", Some(i)) => self.redo(i),
            ("edit.copy", Some(i)) => {
                self.copy(cx, i);
            }
            ("edit.cut", Some(i)) => {
                if self.copy(cx, i) {
                    self.clear_sel(i);
                }
            }
            ("edit.paste", Some(i)) => self.paste(cx, i),
            ("edit.clear", Some(i)) => self.clear_sel(i),
            ("edit.select_all", Some(i)) => self.select_all(i),
            ("e.fill", Some(i)) => {
                let p = self.p;
                self.transform(i, |img| {
                    let mut o = img.clone();
                    for y in 0..o.h {
                        for x in 0..o.w {
                            let k = (y * o.w + x) as usize;
                            if o.px[k] >> 24 >= 128 {
                                o.px[k] = p.at(x, y);
                            }
                        }
                    }
                    o
                });
            }
            ("e.invert", Some(i)) => self.transform(i, invert),
            ("e.trace", Some(i)) => self.transform(i, |img| trace_edges(img, fg, bg)),
            ("e.fliph", Some(i)) => self.transform(i, flip_h),
            ("e.flipv", Some(i)) => self.transform(i, flip_v),
            ("e.rotl", Some(i)) => self.transform(i, |img| rotate(img, false)),
            ("e.rotr", Some(i)) => self.transform(i, |img| rotate(img, true)),
            ("e.size", Some(i)) => {
                let d = &self.docs[i];
                cx.ask_text(Some(win), &format!("size:{win}"), "Picture size in pixels (width × height):", &format!("{} × {}", d.img.w, d.img.h), "OK");
            }
            ("v.in", Some(i)) => Self::zoom_step(&mut self.docs[i], true, view, centre.0, centre.1),
            ("v.out", Some(i)) => Self::zoom_step(&mut self.docs[i], false, view, centre.0, centre.1),
            ("v.actual", Some(i)) => Self::zoom_to(&mut self.docs[i], 1, view, centre.0, centre.1),
            ("v.grid", Some(i)) => self.docs[i].grid = !self.docs[i].grid,
            ("t.plain", _) => self.style = Style::default(),
            ("t.bold", _) => self.style.bold = !self.style.bold,
            ("t.italic", _) => self.style.italic = !self.style.italic,
            ("t.underline", _) => self.style.underline = !self.style.underline,
            (id, _) if id.starts_with("t.face:") => {
                if let Some(f) = FACES.iter().find(|f| Some(f.1) == id.strip_prefix("t.face:")) {
                    self.face = f.0;
                    let s = sizes(f.0);
                    if !s.contains(&self.size) {
                        self.size = *s.iter().min_by_key(|&&v| (v - self.size).abs()).unwrap_or(&12);
                    }
                }
            }
            (id, _) if id.starts_with("t.size:") => {
                if let Some(n) = id.strip_prefix("t.size:").and_then(|n| n.parse().ok()) {
                    self.size = n;
                }
            }
            _ => {
                common_menu(cx, win, id, "Easel", ABOUT);
            }
        }
        cx.redraw_all();
    }

    fn close(&mut self, cx: &mut Cx, win: WinId) {
        match self.idx(win) {
            Some(i) => {
                self.try_close(cx, i);
            }
            None => cx.close(win),
        }
    }

    fn alert_result(&mut self, cx: &mut Cx, tag: &str, button: usize) {
        if let Some(w) = tag.strip_prefix("close:").and_then(|w| w.parse::<WinId>().ok()) {
            let Some(i) = self.idx(w) else { return };
            match button {
                0 => {
                    self.docs[i].closing = true;
                    self.save(cx, i, false);
                }
                2 => {
                    self.docs.remove(i);
                    cx.close(w);
                    self.continue_quit(cx);
                }
                _ => self.quitting = false,
            }
        } else if let Some(w) = tag.strip_prefix("revert:").and_then(|w| w.parse::<WinId>().ok()) {
            if button == 0 {
                if let Some(i) = self.idx(w) {
                    if let Some(img) = self.docs[i].path.clone().and_then(|p| super::media::load_picture(&p)) {
                        let d = &mut self.docs[i];
                        d.push_undo();
                        d.img = flatten(img);
                        d.sel = None;
                        d.text = None;
                        d.version += 1;
                        d.saved = d.version;
                    }
                }
            }
        }
        cx.redraw_all();
    }

    fn file_result(&mut self, cx: &mut Cx, tag: &str, path: Option<PathBuf>) {
        if tag == "open" {
            if let Some(p) = path {
                self.open(cx, &p);
            }
            return;
        }
        if let Some(w) = tag.strip_prefix("save:").and_then(|w| w.parse::<WinId>().ok()) {
            let Some(i) = self.idx(w) else { return };
            match path {
                Some(p) => self.write(cx, i, &p),
                None => {
                    self.docs[i].closing = false;
                    self.quitting = false;
                }
            }
        }
        cx.redraw_all();
    }

    fn text_result(&mut self, cx: &mut Cx, tag: &str, text: Option<String>) {
        let Some(w) = tag.strip_prefix("size:").and_then(|w| w.parse::<WinId>().ok()) else { return };
        let (Some(i), Some(t)) = (self.idx(w), text) else { return };
        let n: Vec<i32> = t.split(|c: char| !c.is_ascii_digit()).filter_map(|s| s.parse().ok()).collect();
        let (Some(&nw), Some(&nh)) = (n.first(), n.get(1)) else {
            cx.beep();
            return;
        };
        if !(1..=10000).contains(&nw) || !(1..=10000).contains(&nh) {
            cx.alert(Some(w), "err", "stop", "That size isn't possible.", "Pictures can be from 1 to 10000 pixels wide and high.", &["OK"]);
            return;
        }
        self.settle(i);
        let bg = self.p.bg;
        let d = &mut self.docs[i];
        d.push_undo();
        let mut n = Image::filled(nw, nh, bg);
        stamp(&mut n, &d.img, 0, 0);
        d.img = n;
        d.touch();
        cx.redraw_all();
    }
}
