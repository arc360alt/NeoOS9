//! A software canvas of ARGB8888 pixels, with clipping and a translation
//! origin so widgets can draw in local coordinates.

/// 0xAARRGGBB.
pub type Color = u32;

/// Mac 8-bit system palette greys are multiples of 0x111111.
pub const fn gray(n: u32) -> Color {
    0xFF00_0000 | (n * 0x0011_1111)
}
pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
    0xFF00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32
}
pub const fn rgb_hex(v: u32) -> Color {
    0xFF00_0000 | (v & 0xFF_FFFF)
}
pub const BLACK: Color = gray(0);
pub const WHITE: Color = gray(15);

static DARK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Dark mode ("Graphite Night"): drawing colours are remapped as they're
/// drawn, so every Platinum surface and line turns dark without each
/// widget knowing. Images (icons, pictures, patterns) are left alone.
/// Outline fonts are anti-aliased only at or above this pixel size
/// (Appearance ▸ Fonts; i32::MAX = never, as on a 1999 screen).
static SMOOTH_MIN: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(12);
pub fn set_smooth_min(px: i32) {
    SMOOTH_MIN.store(px, std::sync::atomic::Ordering::Relaxed);
}
pub fn smooth_min() -> i32 {
    SMOOTH_MIN.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_dark(on: bool) {
    DARK.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn is_dark() -> bool {
    DARK.load(std::sync::atomic::Ordering::Relaxed)
}

/// The colour actually drawn for `c` (only opaque colours change, so
/// translucent shadows stay dark).
#[inline]
pub fn ink(c: Color) -> Color {
    if c >> 24 != 255 || !is_dark() {
        return c;
    }
    let (r, g, b) = ((c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF);
    // Dark "ink" greys (text, outlines) turn light; light surface greys
    // turn dark but keep their order, so bevels still look raised.
    let grey = |v: u32| -> u32 {
        if v <= 0x88 {
            0xD8 - v * 0x68 / 0x88
        } else {
            0x1E + (v.max(0x99) - 0x99) * 0x46 / 0x66
        }
    };
    let spread = r.max(g).max(b) - r.min(g).min(b);
    if spread <= 0x18 {
        let v = grey(luma(c));
        // Keep a faint tint.
        let t = |ch: u32| (v as i32 + (ch as i32 - luma(c) as i32) / 2).clamp(0, 255) as u32;
        return 0xFF00_0000 | t(r) << 16 | t(g) << 8 | t(b);
    }
    // Light colours (highlights, tints) are dimmed; strong ones stay.
    let l = luma(c);
    if l > 0xA0 {
        let f = grey(l) + 0x28;
        let sc = |ch: u32| (ch * f / l).min(255);
        return 0xFF00_0000 | sc(r) << 16 | sc(g) << 8 | sc(b);
    }
    c
}

pub fn alpha(c: Color) -> u32 {
    c >> 24
}

/// Blend `src` (straight alpha) over `dst` (opaque).
#[inline]
pub fn blend(dst: Color, src: Color) -> Color {
    let a = src >> 24;
    if a == 255 {
        return src;
    }
    if a == 0 {
        return dst;
    }
    let ia = 255 - a;
    let r = (((src >> 16) & 0xFF) * a + ((dst >> 16) & 0xFF) * ia) / 255;
    let g = (((src >> 8) & 0xFF) * a + ((dst >> 8) & 0xFF) * ia) / 255;
    let b = ((src & 0xFF) * a + (dst & 0xFF) * ia) / 255;
    0xFF00_0000 | r << 16 | g << 8 | b
}

/// Mix two opaque colours, `t` in 0..=255 (0 = a).
pub fn mix(a: Color, b: Color, t: u32) -> Color {
    let it = 255 - t;
    let r = (((a >> 16) & 0xFF) * it + ((b >> 16) & 0xFF) * t) / 255;
    let g = (((a >> 8) & 0xFF) * it + ((b >> 8) & 0xFF) * t) / 255;
    let bl = ((a & 0xFF) * it + (b & 0xFF) * t) / 255;
    0xFF00_0000 | r << 16 | g << 8 | bl
}

/// Perceived brightness 0..255.
pub fn luma(c: Color) -> u32 {
    (((c >> 16) & 0xFF) * 299 + ((c >> 8) & 0xFF) * 587 + (c & 0xFF) * 114) / 1000
}

/// Black or white, whichever reads on `bg`.
pub fn ink_for(bg: Color) -> Color {
    if luma(bg) < 128 {
        WHITE
    } else {
        BLACK
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = self.right().min(o.right());
        let y1 = self.bottom().min(o.bottom());
        Rect::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0))
    }
    pub fn intersects(&self, o: &Rect) -> bool {
        let r = self.intersect(o);
        r.w > 0 && r.h > 0
    }
    pub fn inset(&self, d: i32) -> Rect {
        Rect::new(self.x + d, self.y + d, self.w - 2 * d, self.h - 2 * d)
    }
    pub fn offset(&self, dx: i32, dy: i32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    pub fn union(&self, o: &Rect) -> Rect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        let x0 = self.x.min(o.x);
        let y0 = self.y.min(o.y);
        let x1 = self.right().max(o.right());
        let y1 = self.bottom().max(o.bottom());
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }
}

/// An image with straight (non-premultiplied) alpha.
#[derive(Clone, Debug, Default)]
pub struct Image {
    pub w: i32,
    pub h: i32,
    pub px: Vec<Color>,
}

impl Image {
    pub fn new(w: i32, h: i32) -> Image {
        Image { w, h, px: vec![0; (w.max(0) * h.max(0)) as usize] }
    }
    pub fn filled(w: i32, h: i32, c: Color) -> Image {
        Image { w, h, px: vec![c; (w.max(0) * h.max(0)) as usize] }
    }
    pub fn get(&self, x: i32, y: i32) -> Color {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return 0;
        }
        self.px[(y * self.w + x) as usize]
    }

    /// Decode a PNG (any colour type) into straight ARGB.
    pub fn from_png(bytes: &[u8]) -> Option<Image> {
        let mut dec = png::Decoder::new(bytes);
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = dec.read_info().ok()?;
        let mut buf = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).ok()?;
        let (w, h) = (info.width as i32, info.height as i32);
        let mut img = Image::new(w, h);
        let ch = match info.color_type {
            png::ColorType::Grayscale => 1,
            png::ColorType::GrayscaleAlpha => 2,
            png::ColorType::Rgb => 3,
            png::ColorType::Rgba => 4,
            png::ColorType::Indexed => 3,
        };
        for y in 0..h as usize {
            let row = &buf[y * info.line_size..];
            for x in 0..w as usize {
                let p = &row[x * ch..];
                let c = match ch {
                    1 => 0xFF00_0000 | (p[0] as u32) * 0x01_0101,
                    2 => (p[1] as u32) << 24 | (p[0] as u32) * 0x01_0101,
                    3 => rgb(p[0], p[1], p[2]),
                    _ => (p[3] as u32) << 24 | (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32,
                };
                img.px[y * w as usize + x] = c;
            }
        }
        Some(img)
    }

    pub fn load_png(path: &std::path::Path) -> Option<Image> {
        Image::from_png(&std::fs::read(path).ok()?)
    }

    /// Area-averaging (box filter) resize; good for shrinking app icons.
    pub fn resized(&self, nw: i32, nh: i32) -> Image {
        if nw == self.w && nh == self.h {
            return self.clone();
        }
        let mut out = Image::new(nw, nh);
        if self.w == 0 || self.h == 0 || nw <= 0 || nh <= 0 {
            return out;
        }
        if nw > self.w || nh > self.h {
            // Upscale: nearest neighbour keeps pixel art crisp.
            for y in 0..nh {
                for x in 0..nw {
                    out.px[(y * nw + x) as usize] = self.get(x * self.w / nw, y * self.h / nh);
                }
            }
            return out;
        }
        for y in 0..nh {
            let sy0 = y * self.h / nh;
            let sy1 = ((y + 1) * self.h / nh).max(sy0 + 1);
            for x in 0..nw {
                let sx0 = x * self.w / nw;
                let sx1 = ((x + 1) * self.w / nw).max(sx0 + 1);
                let (mut a, mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32, 0u32);
                for sy in sy0..sy1 {
                    for sx in sx0..sx1 {
                        let p = self.get(sx, sy);
                        let pa = p >> 24;
                        a += pa;
                        r += ((p >> 16) & 0xFF) * pa;
                        g += ((p >> 8) & 0xFF) * pa;
                        b += (p & 0xFF) * pa;
                        n += 1;
                    }
                }
                let c = if a == 0 {
                    0
                } else {
                    (a / n) << 24 | (r / a) << 16 | (g / a) << 8 | (b / a)
                };
                out.px[(y * nw + x) as usize] = c;
            }
        }
        out
    }

    /// The selected-icon look: every opaque pixel darkened halfway to black.
    pub fn darkened(&self) -> Image {
        let mut out = self.clone();
        for p in out.px.iter_mut() {
            let a = *p & 0xFF00_0000;
            let c = (*p >> 1) & 0x007F_7F7F;
            *p = a | c;
        }
        out
    }

    /// Half see-through and greyed: something not available yet (an
    /// unmounted disk).
    pub fn faded(&self) -> Image {
        let mut out = self.tinted(0xFFBBBBBB, 110);
        for p in out.px.iter_mut() {
            let a = (*p >> 24) / 2;
            *p = (a << 24) | (*p & 0xFF_FFFF);
        }
        out
    }

    /// Tinted towards `c` by `t`/255, keeping alpha.
    pub fn tinted(&self, c: Color, t: u32) -> Image {
        let mut out = self.clone();
        for p in out.px.iter_mut() {
            let a = *p & 0xFF00_0000;
            *p = a | (mix(*p | 0xFF00_0000, c, t) & 0xFF_FFFF);
        }
        out
    }

    /// A 50% grey dither over the image: the Mac "open" or "disabled" look.
    pub fn ghosted(&self) -> Image {
        let mut out = self.clone();
        for y in 0..self.h {
            for x in 0..self.w {
                let i = (y * self.w + x) as usize;
                if (x + y) % 2 == 0 && out.px[i] >> 24 != 0 {
                    out.px[i] = mix(out.px[i] | 0xFF00_0000, WHITE, 160);
                }
            }
        }
        out
    }
}

/// A drawing surface.
pub struct Canvas {
    pub w: i32,
    pub h: i32,
    pub px: Vec<Color>,
    /// Translation applied to every drawing call.
    pub ox: i32,
    pub oy: i32,
    /// Clip rectangle in device coordinates.
    pub clip: Rect,
    stack: Vec<(i32, i32, Rect)>,
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Canvas {
        let w = w.max(1);
        let h = h.max(1);
        Canvas { w, h, px: vec![gray(0xD); (w * h) as usize], ox: 0, oy: 0, clip: Rect::new(0, 0, w, h), stack: vec![] }
    }

    pub fn resize(&mut self, w: i32, h: i32) {
        let w = w.max(1);
        let h = h.max(1);
        if w != self.w || h != self.h {
            self.w = w;
            self.h = h;
            self.px = vec![gray(0xD); (w * h) as usize];
        }
        self.ox = 0;
        self.oy = 0;
        self.clip = Rect::new(0, 0, w, h);
        self.stack.clear();
    }

    /// Save origin and clip; translate by (dx, dy) and clip to `r` (local).
    pub fn push(&mut self, r: Rect) {
        self.stack.push((self.ox, self.oy, self.clip));
        let dev = r.offset(self.ox, self.oy);
        self.clip = self.clip.intersect(&dev);
        self.ox = dev.x;
        self.oy = dev.y;
    }
    /// Save and clip to `r` (local) without translating.
    pub fn push_clip(&mut self, r: Rect) {
        self.stack.push((self.ox, self.oy, self.clip));
        let dev = r.offset(self.ox, self.oy);
        self.clip = self.clip.intersect(&dev);
    }
    pub fn pop(&mut self) {
        if let Some((x, y, c)) = self.stack.pop() {
            self.ox = x;
            self.oy = y;
            self.clip = c;
        }
    }

    /// The clip in local coordinates.
    pub fn local_clip(&self) -> Rect {
        self.clip.offset(-self.ox, -self.oy)
    }

    #[inline]
    pub fn put(&mut self, x: i32, y: i32, c: Color) {
        self.put_raw(x, y, ink(c));
    }

    /// `put` without dark-mode remapping (for colours already mapped).
    #[inline]
    pub fn put_raw(&mut self, x: i32, y: i32, c: Color) {
        let x = x + self.ox;
        let y = y + self.oy;
        if self.clip.contains(x, y) {
            let i = (y * self.w + x) as usize;
            self.px[i] = if c >> 24 == 255 { c } else { blend(self.px[i], c) };
        }
    }

    #[inline]
    pub fn get(&self, x: i32, y: i32) -> Color {
        let x = x + self.ox;
        let y = y + self.oy;
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return 0;
        }
        self.px[(y * self.w + x) as usize]
    }

    pub fn fill(&mut self, r: Rect, c: Color) {
        let c = ink(c);
        let d = r.offset(self.ox, self.oy).intersect(&self.clip);
        if d.is_empty() {
            return;
        }
        let opaque = c >> 24 == 255;
        for y in d.y..d.bottom() {
            let row = (y * self.w) as usize;
            let s = &mut self.px[row + d.x as usize..row + d.right() as usize];
            if opaque {
                s.fill(c);
            } else {
                for p in s.iter_mut() {
                    *p = blend(*p, c);
                }
            }
        }
    }

    pub fn clear(&mut self, c: Color) {
        self.px.fill(ink(c));
    }

    /// Fill inclusive corners (x0,y0)-(x1,y1).
    pub fn fill_xy(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: Color) {
        self.fill(Rect::new(x0, y0, x1 - x0 + 1, y1 - y0 + 1), c);
    }
    pub fn hline(&mut self, x0: i32, x1: i32, y: i32, c: Color) {
        if x1 >= x0 {
            self.fill(Rect::new(x0, y, x1 - x0 + 1, 1), c);
        }
    }
    pub fn vline(&mut self, x: i32, y0: i32, y1: i32, c: Color) {
        if y1 >= y0 {
            self.fill(Rect::new(x, y0, 1, y1 - y0 + 1), c);
        }
    }
    /// One-pixel outline of inclusive corners.
    pub fn outline_xy(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: Color) {
        self.hline(x0, x1, y0, c);
        self.hline(x0, x1, y1, c);
        self.vline(x0, y0, y1, c);
        self.vline(x1, y0, y1, c);
    }
    pub fn outline(&mut self, r: Rect, c: Color) {
        if !r.is_empty() {
            self.outline_xy(r.x, r.y, r.right() - 1, r.bottom() - 1, c);
        }
    }
    /// Raised bevel: light top/left, dark bottom/right, inclusive corners.
    pub fn bevel(&mut self, r: Rect, hi: Color, lo: Color) {
        let (x0, y0, x1, y1) = (r.x, r.y, r.right() - 1, r.bottom() - 1);
        self.hline(x0, x1 - 1, y0, hi);
        self.vline(x0, y0, y1 - 1, hi);
        self.hline(x0 + 1, x1, y1, lo);
        self.vline(x1, y0 + 1, y1, lo);
    }

    /// Dotted (50%) rectangle outline: Mac marquee / drag outline.
    pub fn dotted_outline(&mut self, r: Rect, c: Color) {
        let (x0, y0, x1, y1) = (r.x, r.y, r.right() - 1, r.bottom() - 1);
        for x in x0..=x1 {
            if (x + y0) % 2 == 0 {
                self.put(x, y0, c);
            }
            if (x + y1) % 2 == 0 {
                self.put(x, y1, c);
            }
        }
        for y in y0..=y1 {
            if (x0 + y) % 2 == 0 {
                self.put(x0, y, c);
            }
            if (x1 + y) % 2 == 0 {
                self.put(x1, y, c);
            }
        }
    }

    pub fn line(&mut self, mut x0: i32, mut y0: i32, x1: i32, y1: i32, c: Color) {
        let dx = (x1 - x0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let dy = -(y1 - y0).abs();
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        loop {
            self.put(x0, y0, c);
            if x0 == x1 && y0 == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x0 += sx;
            }
            if e2 <= dx {
                err += dx;
                y0 += sy;
            }
        }
    }

    pub fn fill_ellipse(&mut self, r: Rect, c: Color) {
        let cx = r.x as f32 + r.w as f32 / 2.0;
        let cy = r.y as f32 + r.h as f32 / 2.0;
        let rx = r.w as f32 / 2.0;
        let ry = r.h as f32 / 2.0;
        for y in r.y..r.bottom() {
            let dy = (y as f32 + 0.5 - cy) / ry;
            if dy.abs() > 1.0 {
                continue;
            }
            let half = rx * (1.0 - dy * dy).sqrt();
            let xa = (cx - half).round() as i32;
            let xb = (cx + half).round() as i32;
            self.hline(xa, xb - 1, y, c);
        }
    }

    pub fn ellipse(&mut self, r: Rect, c: Color) {
        let cx = r.x as f32 + (r.w - 1) as f32 / 2.0;
        let cy = r.y as f32 + (r.h - 1) as f32 / 2.0;
        let rx = (r.w - 1) as f32 / 2.0;
        let ry = (r.h - 1) as f32 / 2.0;
        let n = ((rx + ry) * 4.0) as i32 + 8;
        let mut last = (i32::MIN, i32::MIN);
        for i in 0..=n {
            let t = i as f32 / n as f32 * std::f32::consts::TAU;
            let p = ((cx + rx * t.cos()).round() as i32, (cy + ry * t.sin()).round() as i32);
            if p != last {
                self.put(p.0, p.1, c);
                last = p;
            }
        }
    }

    /// Draw an image at (x, y) with alpha blending.
    pub fn image(&mut self, img: &Image, x: i32, y: i32) {
        let dst = Rect::new(x + self.ox, y + self.oy, img.w, img.h).intersect(&self.clip);
        if dst.is_empty() {
            return;
        }
        for dy in dst.y..dst.bottom() {
            let sy = dy - (y + self.oy);
            for dx in dst.x..dst.right() {
                let sx = dx - (x + self.ox);
                let s = img.px[(sy * img.w + sx) as usize];
                let a = s >> 24;
                if a == 0 {
                    continue;
                }
                let i = (dy * self.w + dx) as usize;
                self.px[i] = if a == 255 { s } else { blend(self.px[i], s) };
            }
        }
    }

    /// Fill an image's opaque shape with a single colour (masks, outlines).
    pub fn image_mask(&mut self, img: &Image, x: i32, y: i32, c: Color) {
        for sy in 0..img.h {
            for sx in 0..img.w {
                if img.px[(sy * img.w + sx) as usize] >> 24 > 127 {
                    self.put(x + sx, y + sy, c);
                }
            }
        }
    }

    /// Tile an image over a rectangle, anchored at the rectangle's origin
    /// plus (ax, ay).
    pub fn tile(&mut self, img: &Image, r: Rect, ax: i32, ay: i32) {
        if img.w <= 0 || img.h <= 0 {
            return;
        }
        let d = r.offset(self.ox, self.oy).intersect(&self.clip);
        for y in d.y..d.bottom() {
            let sy = (y - self.oy - ay).rem_euclid(img.h);
            let row = (y * self.w) as usize;
            for x in d.x..d.right() {
                let sx = (x - self.ox - ax).rem_euclid(img.w);
                let s = img.px[(sy * img.w + sx) as usize];
                self.px[row + x as usize] = blend(self.px[row + x as usize], s);
            }
        }
    }

    /// Scale an image into a rectangle (nearest neighbour; good enough for
    /// desktop pictures, which are scaled once and cached by callers).
    pub fn image_scaled(&mut self, img: &Image, r: Rect) {
        if img.w <= 0 || img.h <= 0 || r.is_empty() {
            return;
        }
        let d = r.offset(self.ox, self.oy).intersect(&self.clip);
        for y in d.y..d.bottom() {
            let sy = ((y - self.oy - r.y) as i64 * img.h as i64 / r.h as i64) as i32;
            let row = (y * self.w) as usize;
            for x in d.x..d.right() {
                let sx = ((x - self.ox - r.x) as i64 * img.w as i64 / r.w as i64) as i32;
                let s = img.get(sx, sy);
                self.px[row + x as usize] = blend(self.px[row + x as usize], s);
            }
        }
    }

    /// Copy a region of the canvas into an Image (device coordinates).
    pub fn snapshot(&self, r: Rect) -> Image {
        let mut img = Image::new(r.w, r.h);
        for y in 0..r.h {
            for x in 0..r.w {
                let (sx, sy) = (r.x + x, r.y + y);
                if sx >= 0 && sy >= 0 && sx < self.w && sy < self.h {
                    img.px[(y * r.w + x) as usize] = self.px[(sy * self.w + sx) as usize];
                }
            }
        }
        img
    }

    /// Invert colours in a rectangle (used for text carets and blinking).
    pub fn invert(&mut self, r: Rect) {
        let d = r.offset(self.ox, self.oy).intersect(&self.clip);
        for y in d.y..d.bottom() {
            for x in d.x..d.right() {
                let i = (y * self.w + x) as usize;
                self.px[i] = 0xFF00_0000 | (!self.px[i] & 0xFF_FFFF);
            }
        }
    }
}
