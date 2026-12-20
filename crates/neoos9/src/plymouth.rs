//! The Plymouth boot screen: `neoos9 plymouth-theme DIR` writes a script
//! theme that shows the same Platinum "Welcome to NeoOS" box as the session's
//! startup screen, over the desktop pattern, with Plymouth's boot progress in
//! its bar, so the boot flows straight into the extensions parade. Pictures
//! are made at 1× and 2× (for large screens) with the real Platinum drawing.

use platinum::{font, gray, icons, theme, widgets, Canvas, Rect, Settings, BLACK, WHITE};
use std::path::Path;

/// The welcome box, as in extensions::run_splash.
const BW: i32 = 380;
const BH: i32 = 200;
/// The progress bar inside it.
const BAR_X: i32 = 28;
const BAR_Y: i32 = 150;

fn upscale(c: &Canvas, n: i32) -> Canvas {
    let mut o = Canvas::new(c.w * n, c.h * n);
    for y in 0..o.h {
        for x in 0..o.w {
            o.px[(y * o.w + x) as usize] = c.px[((y / n) * c.w + x / n) as usize];
        }
    }
    o
}

fn write(c: &Canvas, dir: &Path, name: &str) -> std::io::Result<()> {
    for n in [1, 2] {
        let file = if n == 1 { format!("{name}.png") } else { format!("{name}@2.png") };
        crate::login::save(&upscale(c, n), &dir.join(file))?;
    }
    Ok(())
}

fn welcome_box(s: &Settings, status: &str) -> Canvas {
    // The box plus its 2-pixel drop shadow; the corners outside are clear.
    let mut c = Canvas::new(BW + 2, BH + 2);
    c.px.iter_mut().for_each(|p| *p = 0);
    let b = Rect::new(0, 0, BW, BH);
    c.fill(b.offset(2, 2), gray(3));
    c.fill(b, gray(0xD));
    c.outline(b, BLACK);
    c.bevel(b.inset(1), WHITE, gray(9));
    c.image(&icons::logo(64), b.x + 28, b.y + 30);
    font::sized(font::Face::SansBold, 26).draw(&mut c, b.x + 112, b.y + 66, "NeoOS 9", BLACK);
    font::system().draw(&mut c, b.x + 114, b.y + 88, "Welcome to NeoOS.", BLACK);
    font::views().draw(&mut c, b.x + BAR_X, b.y + 140, status, BLACK);
    widgets::progress(&mut c, b.x + BAR_X, b.y + BAR_Y, BW - 2 * BAR_X, 0.0, &s.accent());
    c
}

/// A one-pixel-wide column of the filled bar, stretched by the script.
fn bar_fill(s: &Settings) -> Canvas {
    let mut c = Canvas::new(40, 14);
    widgets::progress(&mut c, 2, 2, 36, 1.0, &s.accent());
    let mut o = Canvas::new(1, 10);
    for y in 0..10 {
        o.px[y as usize] = c.px[((3 + y) * c.w + 20) as usize] | 0xFF00_0000;
    }
    o
}

/// The disk-unlock dialog: a small Platinum box with a password field.
fn password_box() -> Canvas {
    let (w, h) = (300, 96);
    let mut c = Canvas::new(w + 2, h + 2);
    c.px.iter_mut().for_each(|p| *p = 0);
    let b = Rect::new(0, 0, w, h);
    c.fill(b.offset(2, 2), gray(3));
    c.fill(b, gray(0xD));
    c.outline(b, BLACK);
    c.bevel(b.inset(1), WHITE, gray(9));
    c.image(&icons::icon_or_doc("cp-keychain", 32), 16, 16);
    font::system().draw(&mut c, 60, 30, "Enter the password to", BLACK);
    font::system().draw(&mut c, 60, 46, "unlock this disk:", BLACK);
    widgets::edit_frame(&mut c, Rect::new(60, 58, w - 76, 22));
    c.fill(Rect::new(60, 58, w - 76, 22), WHITE);
    widgets::edit_frame(&mut c, Rect::new(60, 58, w - 76, 22));
    c
}

fn bullet() -> Canvas {
    let mut c = Canvas::new(7, 7);
    c.px.iter_mut().for_each(|p| *p = 0);
    for y in 0..7 {
        for x in 0..7 {
            let (dx, dy) = (x * 2 - 6, y * 2 - 6);
            if dx * dx + dy * dy <= 40 {
                c.put(x, y, BLACK);
            }
        }
    }
    c
}

const SCRIPT: &str = r#"# NeoOS 9 boot screen (made by `neoos9 plymouth-theme`).
sw = Window.GetWidth();
sh = Window.GetHeight();
sfx = "";
k = 1;
if (sw >= 2560 && sh >= 1440) { sfx = "@2"; k = 2; }

Window.SetBackgroundTopColor(0.40, 0.40, 0.60);
Window.SetBackgroundBottomColor(0.40, 0.40, 0.60);

tile = Image("pattern" + sfx + ".png");
bg = Sprite(tile.Tile(sw, sh));
bg.SetZ(-100);
WALLPAPER

box_img = Image("box" + sfx + ".png");
bx = Math.Int((sw - BW * k) / 2);
by = Math.Int((sh - BH * k) / 2) - 30 * k;
box = Sprite(box_img);
box.SetPosition(bx, by, 10);

fill_img = Image("fill" + sfx + ".png");
fill = Sprite();
fill.SetPosition(bx + (BAR_X + 1) * k, by + (BAR_Y + 1) * k, 11);
inner = (BW - 2 * BAR_X - 2) * k;
shown = 0;

fun progress_cb(duration, progress) {
    # Never go backwards, and keep a little in hand for the desktop.
    p = progress * 0.9;
    if (p > global.shown) {
        global.shown = p;
        w = Math.Int(inner * p);
        if (w >= 1) { fill.SetImage(fill_img.Scale(w, 10 * k)); }
    }
}
Plymouth.SetBootProgressFunction(progress_cb);

# Disk unlock.
pw_img = Image("password" + sfx + ".png");
bullet_img = Image("bullet" + sfx + ".png");
pw = Sprite();
nbul = 0;

fun hide_password() {
    pw.SetOpacity(0);
    i = 0;
    while (i < global.nbul) { global.bullets[i].SetOpacity(0); i = i + 1; }
}

fun password_cb(prompt, count) {
    pw.SetImage(pw_img);
    px = Math.Int((sw - pw_img.GetWidth()) / 2);
    py = by + BH * k + 20 * k;
    pw.SetPosition(px, py, 20);
    pw.SetOpacity(1);
    room = Math.Int((300 - 84) / 9);
    i = 0;
    while (i < room) {
        if (i >= global.nbul) {
            global.bullets[i] = Sprite(bullet_img);
            global.bullets[i].SetPosition(px + (66 + i * 9) * k, py + 66 * k, 21);
            global.nbul = i + 1;
        }
        if (i < count) { global.bullets[i].SetOpacity(1); } else { global.bullets[i].SetOpacity(0); }
        i = i + 1;
    }
}
Plymouth.SetDisplayPasswordFunction(password_cb);
Plymouth.SetDisplayNormalFunction(hide_password);
"#;

pub fn run(args: Vec<String>) {
    let Some(dir) = args.first() else {
        eprintln!("usage: neoos9 plymouth-theme DIR   (e.g. /usr/share/plymouth/themes/neoos9)");
        std::process::exit(2);
    };
    let dir = Path::new(dir);
    if let Err(e) = write_theme(dir) {
        eprintln!("neoos9: could not write the boot screen to {}: {e}", dir.display());
        std::process::exit(1);
    }
}

fn write_theme(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let s = Settings::load();
    let pat = theme::pattern(s.pattern_id());
    let mut tile = Canvas::new(pat.w.max(1), pat.h.max(1));
    tile.image(&pat, 0, 0);
    write(&tile, dir, "pattern")?;
    write(&welcome_box(&s, "Starting Up…"), dir, "box")?;
    write(&bar_fill(&s), dir, "fill")?;
    write(&password_box(), dir, "password")?;
    write(&bullet(), dir, "bullet")?;
    // The desktop picture, over the pattern, placed as on the desktop.
    let wall = s.wallpaper().and_then(|p| neoui::xdg::load_image(&p, 2048)).map(|img| {
        let k = (2560.0 / img.w.max(img.h) as f32).min(1.0);
        if k < 1.0 {
            img.resized((img.w as f32 * k) as i32, (img.h as f32 * k) as i32)
        } else {
            img
        }
    });
    let wall_script = match &wall {
        Some(img) => {
            let mut c = Canvas::new(img.w, img.h);
            c.image(img, 0, 0);
            crate::login::save(&c, &dir.join("wallpaper.png"))?;
            let place = match s.wallpaper_mode() {
                "tile" => "wi = wall.Tile(sw, sh);",
                "center" => "wi = wall;",
                "stretch" => "wi = wall.Scale(sw, sh);",
                "fit" => "f = Math.Min(sw / iw, sh / ih); wi = wall.Scale(Math.Int(iw * f), Math.Int(ih * f));",
                _ => "f = Math.Max(sw / iw, sh / ih); wi = wall.Scale(Math.Int(iw * f) + 1, Math.Int(ih * f) + 1);",
            };
            format!("wall = Image(\"wallpaper.png\");\niw = wall.GetWidth();\nih = wall.GetHeight();\n{place}\nwsp = Sprite(wi);\nwsp.SetPosition(Math.Int((sw - wi.GetWidth()) / 2), Math.Int((sh - wi.GetHeight()) / 2), -90);\n")
        }
        None => {
            let _ = std::fs::remove_file(dir.join("wallpaper.png"));
            String::new()
        }
    };
    let script = SCRIPT.replace("WALLPAPER", &wall_script).replace("BW", &BW.to_string()).replace("BH", &BH.to_string()).replace("BAR_X", &BAR_X.to_string()).replace("BAR_Y", &BAR_Y.to_string());
    std::fs::write(dir.join("neoos9.script"), script)?;
    let d = dir.display();
    std::fs::write(
        dir.join("neoos9.plymouth"),
        format!("[Plymouth Theme]\nName=NeoOS 9\nDescription=The Platinum \"Welcome to NeoOS\" startup box\nModuleName=script\n\n[script]\nImageDir={d}\nScriptFile={d}/neoos9.script\n"),
    )?;
    Ok(())
}
