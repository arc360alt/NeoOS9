//! The Platinum pointer cursors (arrow, I-beam, pointing hand, wristwatch…)
//! as pixel art, plus an Xcursor theme writer so other programs use them.
//!
//! Art: 'B' black, 'W' white, '.' clear. Every black pixel gets a white
//! outline automatically (4-neighbour), as on the classic Mac.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shape {
    Arrow,
    IBeam,
    Hand,
    Watch,
    Cross,
    Move,
    HResize,
    VResize,
    Nwse,
    Nesw,
    Forbidden,
    Copy,
    Help,
}

pub struct CursorImage {
    pub w: i32,
    pub h: i32,
    pub hot_x: i32,
    pub hot_y: i32,
    /// Premultiplied ARGB.
    pub px: Vec<u32>,
}

const ARROW: &[&str] = &[
    "W...........",
    "WW..........",
    "WBW.........",
    "WBBW........",
    "WBBBW.......",
    "WBBBBW......",
    "WBBBBBW.....",
    "WBBBBBBW....",
    "WBBBBBBBW...",
    "WBBBBBBBBW..",
    "WBBBBBWWWWW.",
    "WBBWBBW.....",
    "WBW.WBBW....",
    "WW..WBBW....",
    "W....WBBW...",
    ".....WBBW...",
    "......WW....",
];

const IBEAM: &[&str] = &[
    "BBB.BBB", "...B...", "...B...", "...B...", "...B...", "...B...", "...B...", "...B...", "...B...", "...B...", "...B...", "...B...", "...B...", "...B...", "BBB.BBB",
];

const HAND: &[&str] = &[
    ".....BB.........",
    "....BWWB........",
    "....BWWB........",
    "....BWWB........",
    "....BWWBBB......",
    "....BWWBWWBBB...",
    "....BWWBWWBWWBB.",
    ".BB.BWWBWWBWWBWB",
    "BWWBBWWWWWWWWBWB",
    "BWWWBWWWWWWWWWWB",
    ".BWWWWWWWWWWWWWB",
    "..BWWWWWWWWWWWWB",
    "..BWWWWWWWWWWWB.",
    "...BWWWWWWWWWWB.",
    "....BWWWWWWWWB..",
    ".....BWWWWWWWB..",
    ".....BBBBBBBBB..",
];

const WATCH: &[&str] = &[
    "....BBBBBBB....",
    "....BWBWBWB....",
    "....BBBBBBB....",
    "..BBWWWWWWWBB..",
    ".BWWWWWBWWWWWB.",
    ".BWWWWWBWWWWWB.",
    "BWWWWWWBWWWWWWB",
    "BWWWWWWBBBBWWWBB",
    "BWWWWWWWWWWWWWB",
    ".BWWWWWWWWWWWB.",
    ".BWWWWWWWWWWWB.",
    "..BBWWWWWWWBB..",
    "....BBBBBBB....",
    "....BWBWBWB....",
    "....BBBBBBB....",
];

const CROSS: &[&str] = &[
    ".......B.......",
    ".......B.......",
    ".......B.......",
    ".......B.......",
    ".......B.......",
    ".......B.......",
    "...............",
    "BBBBBB...BBBBBB",
    "...............",
    ".......B.......",
    ".......B.......",
    ".......B.......",
    ".......B.......",
    ".......B.......",
    ".......B.......",
];

const MOVE: &[&str] = &[
    ".......B.......",
    "......BBB......",
    ".....BBBBB.....",
    ".......B.......",
    ".......B.......",
    "..B....B....B..",
    ".BB....B....BB.",
    "BBBBBBBBBBBBBBB",
    ".BB....B....BB.",
    "..B....B....B..",
    ".......B.......",
    ".......B.......",
    ".....BBBBB.....",
    "......BBB......",
    ".......B.......",
];

const HRESIZE: &[&str] = &["...B.......B...", "..BB.......BB..", ".BBBBBBBBBBBBB.", "BBBBBBBBBBBBBBB", ".BBBBBBBBBBBBB.", "..BB.......BB..", "...B.......B..."];

const NWSE: &[&str] = &[
    "BBBBB......",
    "BBBB.......",
    "BBB........",
    "BB.B.......",
    "B...B......",
    ".....B.....",
    "......B...B",
    ".......B.BB",
    "........BBB",
    ".......BBBB",
    "......BBBBB",
];

const HELP: &[&str] = &[
    "W...........",
    "WW..........",
    "WBW.........",
    "WBBW........",
    "WBBBW.......",
    "WBBBBW......",
    "WBBBBBW.....",
    "WBBBBBBW....",
    "WBBBBBBBW...",
    "WBBBBBBBBW..",
    "WBBBBBWWWWW.",
    "WBBWBBW.....",
    "WBW.WBBW....",
    "WW..WBBW....",
    "W....WBBW...",
    ".....WBBW...",
    "......WW....",
];

fn grid(art: &[&str]) -> Vec<Vec<u8>> {
    let w = art.iter().map(|r| r.len()).max().unwrap_or(0);
    art.iter().map(|r| {
        let mut v: Vec<u8> = r.bytes().collect();
        v.resize(w, b'.');
        v
    }).collect()
}

fn forbidden() -> Vec<Vec<u8>> {
    let n = 15;
    let mut g = vec![vec![b'.'; n]; n];
    let c = 7.0f32;
    for (y, row) in g.iter_mut().enumerate() {
        for (x, px) in row.iter_mut().enumerate() {
            let (dx, dy) = (x as f32 - c, y as f32 - c);
            let d = (dx * dx + dy * dy).sqrt();
            let ring = (5.0..=7.2).contains(&d);
            let slash = d < 5.5 && (dx - dy).abs() <= 1.0;
            if ring || slash {
                *px = b'B';
            } else if d < 5.0 {
                *px = b'W';
            }
        }
    }
    g
}

fn copy_badge(mut g: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    let badge = ["BBBBBBB", "BWWBWWB", "BWWBWWB", "BBBBBBB", "BWWBWWB", "BWWBWWB", "BBBBBBB"];
    let (ox, oy) = (9usize, 10usize);
    let w = (ox + 7).max(g[0].len());
    let h = (oy + 7).max(g.len());
    for row in g.iter_mut() {
        row.resize(w, b'.');
    }
    g.resize(h, vec![b'.'; w]);
    for (y, r) in badge.iter().enumerate() {
        for (x, ch) in r.bytes().enumerate() {
            g[oy + y][ox + x] = ch;
        }
    }
    g
}

fn question_badge(mut g: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    let q = [".BBB.", "B...B", "....B", "...B.", "..B..", ".....", "..B.."];
    let (ox, oy) = (11usize, 0usize);
    let w = (ox + 5).max(g[0].len());
    for row in g.iter_mut() {
        row.resize(w, b'.');
    }
    for (y, r) in q.iter().enumerate() {
        for (x, ch) in r.bytes().enumerate() {
            if ch == b'B' {
                g[oy + y][ox + x] = b'B';
            }
        }
    }
    g
}

fn transpose(g: &[Vec<u8>]) -> Vec<Vec<u8>> {
    let (h, w) = (g.len(), g[0].len());
    (0..w).map(|x| (0..h).map(|y| g[y][x]).collect()).collect()
}

fn mirror(g: &[Vec<u8>]) -> Vec<Vec<u8>> {
    g.iter().map(|r| r.iter().rev().copied().collect()).collect()
}

/// The art and hot spot of a shape (before padding).
fn art(shape: Shape) -> (Vec<Vec<u8>>, i32, i32) {
    match shape {
        Shape::Arrow => (grid(ARROW), 1, 1),
        Shape::IBeam => (grid(IBEAM), 3, 8),
        Shape::Hand => (grid(HAND), 5, 0),
        Shape::Watch => (grid(WATCH), 7, 7),
        Shape::Cross => (grid(CROSS), 7, 7),
        Shape::Move => (grid(MOVE), 7, 7),
        Shape::HResize => (grid(HRESIZE), 7, 3),
        Shape::VResize => (transpose(&grid(HRESIZE)), 3, 7),
        Shape::Nwse => (grid(NWSE), 5, 5),
        Shape::Nesw => (mirror(&grid(NWSE)), 5, 5),
        Shape::Forbidden => (forbidden(), 7, 7),
        Shape::Copy => (copy_badge(grid(ARROW)), 1, 1),
        Shape::Help => (question_badge(grid(HELP)), 1, 1),
    }
}

/// Render a shape at an integer scale.
pub fn image(shape: Shape, scale: i32) -> CursorImage {
    let s = scale.max(1);
    let (g, hx, hy) = art(shape);
    // Pad by one pixel for the outline.
    let (w, h) = (g[0].len() as i32 + 2, g.len() as i32 + 2);
    let at = |x: i32, y: i32| -> u8 {
        if x < 1 || y < 1 || x > w - 2 || y > h - 2 {
            b'.'
        } else {
            g[(y - 1) as usize][(x - 1) as usize]
        }
    };
    let mut cells = vec![0u32; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let c = at(x, y);
            let v = match c {
                b'B' => 0xFF00_0000,
                b'W' => 0xFFFF_FFFF,
                _ => {
                    let near = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)].iter().any(|&(a, b)| at(a, b) == b'B');
                    if near {
                        0xFFFF_FFFF
                    } else {
                        0
                    }
                }
            };
            cells[(y * w + x) as usize] = v;
        }
    }
    let (sw, sh) = (w * s, h * s);
    let mut px = vec![0u32; (sw * sh) as usize];
    for y in 0..sh {
        for x in 0..sw {
            px[(y * sw + x) as usize] = cells[((y / s) * w + x / s) as usize];
        }
    }
    CursorImage { w: sw, h: sh, hot_x: (hx + 1) * s, hot_y: (hy + 1) * s, px }
}

/// Xcursor names (X11 and CSS) for each shape.
pub const NAMES: &[(Shape, &[&str])] = &[
    (Shape::Arrow, &["left_ptr", "default", "arrow", "top_left_arrow", "context-menu", "X_cursor", "right_ptr", "draft_large", "draft_small", "center_ptr", "pirate", "08e8e1c95fe2fc01f976f1e063a24ccd"]),
    (Shape::IBeam, &["xterm", "text", "ibeam", "vertical-text"]),
    (Shape::Hand, &["hand1", "hand2", "pointer", "pointing_hand", "grab", "grabbing", "openhand", "closedhand", "dnd-move", "dnd-link", "alias", "e29285e634086352946a0e7090d73106", "9d800788f1b08800ae810202380a0822", "fleur-hand"]),
    (Shape::Watch, &["watch", "wait", "progress", "left_ptr_watch", "half-busy", "clock", "3ecb610c1bf2410f44200f48c40d3599", "00000000000000020006000e7e9ffc3f"]),
    (Shape::Cross, &["crosshair", "cross", "tcross", "cell", "plus", "cross_reverse", "diamond_cross", "target", "dotbox", "icon", "color-picker", "zoom-in", "zoom-out"]),
    (Shape::Move, &["fleur", "move", "all-scroll", "size_all", "4498f0e0c1937ffe01fd06f973665830", "9081237383d90e509aa00f00170e968f"]),
    (Shape::HResize, &["sb_h_double_arrow", "h_double_arrow", "col-resize", "ew-resize", "e-resize", "w-resize", "size_hor", "right_side", "left_side", "split_h", "14fef782d02440884392942c11205230", "028006030e0e7ebffc7f7070c0600140"]),
    (Shape::VResize, &["sb_v_double_arrow", "v_double_arrow", "row-resize", "ns-resize", "n-resize", "s-resize", "size_ver", "top_side", "bottom_side", "split_v", "2870a09082c103050810ffdffffe0204", "00008160000006810000408080010102", "double_arrow"]),
    (Shape::Nwse, &["nwse-resize", "nw-resize", "se-resize", "size_fdiag", "top_left_corner", "bottom_right_corner", "c7088f0f3e6c8088236ef8e1e3e70000"]),
    (Shape::Nesw, &["nesw-resize", "ne-resize", "sw-resize", "size_bdiag", "top_right_corner", "bottom_left_corner", "fcf1c3c7cd4491d801f1e1c78f100000"]),
    (Shape::Forbidden, &["not-allowed", "no-drop", "crossed_circle", "forbidden", "circle", "dnd-none", "dnd-no-drop", "03b6e0fcb3499374a867c041f52298f0"]),
    (Shape::Copy, &["copy", "dnd-copy", "dnd-ask", "1081e37283d90000800003c07f3ef6bf", "6407b0e94181790501fd1e167b474872"]),
    (Shape::Help, &["question_arrow", "help", "whats_this", "left_ptr_help", "d9ce0ab605698f320427677b458ad60b", "5c6cd98b3f3ebcb1f9c7f1c204630408"]),
];

/// An Xcursor file holding the shape at scales 1–3 (nominal 16, 32, 48 px).
pub fn xcursor_file(shape: Shape) -> Vec<u8> {
    let imgs: Vec<(u32, CursorImage)> = (1..=3).map(|s| (16 * s as u32, image(shape, s))).collect();
    let n = imgs.len() as u32;
    let mut out = vec![];
    let put = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    out.extend_from_slice(b"Xcur");
    put(&mut out, 16);
    put(&mut out, 0x1_0000);
    put(&mut out, n);
    let mut pos = 16 + n * 12;
    for (size, img) in &imgs {
        put(&mut out, 0xfffd_0002);
        put(&mut out, *size);
        put(&mut out, pos);
        pos += 36 + (img.w * img.h * 4) as u32;
    }
    for (size, img) in &imgs {
        put(&mut out, 36);
        put(&mut out, 0xfffd_0002);
        put(&mut out, *size);
        put(&mut out, 1);
        put(&mut out, img.w as u32);
        put(&mut out, img.h as u32);
        put(&mut out, img.hot_x as u32);
        put(&mut out, img.hot_y as u32);
        put(&mut out, 0);
        for p in &img.px {
            put(&mut out, *p);
        }
    }
    out
}

/// Write the "NeoOS9" Xcursor theme into `dir` (…/icons/NeoOS9).
pub fn write_theme(dir: &std::path::Path) -> std::io::Result<()> {
    let cdir = dir.join("cursors");
    std::fs::create_dir_all(&cdir)?;
    std::fs::write(dir.join("index.theme"), "[Icon Theme]\nName=NeoOS9\nComment=Platinum pointer cursors\n")?;
    let mut done = std::collections::HashSet::new();
    for (shape, names) in NAMES {
        let data = xcursor_file(*shape);
        for name in names.iter() {
            if !done.insert(*name) {
                continue;
            }
            let p = cdir.join(name);
            let _ = std::fs::remove_file(&p);
            std::fs::write(&p, &data)?;
        }
    }
    Ok(())
}
