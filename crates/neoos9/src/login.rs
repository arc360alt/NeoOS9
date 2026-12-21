//! The login screen: an SDDM theme in the Platinum style.
//!
//! `neoos9 login-theme DIR` writes the theme: every picture (desktop
//! pattern, menu bar, the login window with its labels and fields, buttons,
//! messages, session names) is drawn here by the real Platinum code, and a
//! small QML file places them and handles typing and clicks. `install.sh`
//! puts it in /usr/share/sddm/themes/neoos9 and makes it SDDM's theme.

use platinum::frame::{self, FrameState, Part, Style};
use platinum::{font, gray, icons, widgets, Canvas, Rect, BLACK, WHITE};
use std::path::Path;

const W: i32 = 420;
const H: i32 = 286;
const FIELD_X: i32 = 176;
const FIELD_W: i32 = 210;
const NAME_Y: i32 = 98;
const PASS_Y: i32 = 130;
const FIELD_H: i32 = 22;
const BTN_Y: i32 = H - 40;

pub(crate) fn save(c: &Canvas, path: &Path) -> std::io::Result<()> {
    let mut rgba = Vec::with_capacity(c.px.len() * 4);
    for &p in &c.px {
        let a = (p >> 24) & 0xFF;
        // Canvas pixels are opaque unless we cleared them to 0.
        let a = if p == 0 { 0 } else if a == 0 { 0xFF } else { a };
        rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, a as u8]);
    }
    let f = std::fs::File::create(path)?;
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), c.w as u32, c.h as u32);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    let mut w = e.write_header().map_err(std::io::Error::other)?;
    w.write_image_data(&rgba).map_err(std::io::Error::other)?;
    Ok(())
}

fn image_canvas(img: &platinum::Image) -> Canvas {
    let mut c = Canvas::new(img.w, img.h);
    c.image(img, 0, 0);
    c
}

/// The desktop as Seeker draws it: the pattern, with the desktop picture
/// (if there is one) over it, placed as chosen in Appearance.
pub(crate) fn desktop_picture(s: &platinum::Settings, w: i32, h: i32) -> platinum::Image {
    let (w, h) = (w.max(1), h.max(1));
    let mut c = Canvas::new(w, h);
    let pat = platinum::theme::pattern(s.pattern_id());
    c.tile(&pat, Rect::new(0, 0, w, h), 0, 0);
    if let Some(img) = s.wallpaper().and_then(|p| neoui::xdg::load_image(&p, w.min(h))) {
        match s.wallpaper_mode() {
            "tile" => c.tile(&img, Rect::new(0, 0, w, h), 0, 0),
            "center" => c.image(&img, (w - img.w) / 2, (h - img.h) / 2),
            "stretch" => c.image_scaled(&img, Rect::new(0, 0, w, h)),
            "fit" => {
                let k = (w as f32 / img.w as f32).min(h as f32 / img.h as f32);
                let (iw, ih) = ((img.w as f32 * k) as i32, (img.h as f32 * k) as i32);
                c.image_scaled(&img, Rect::new((w - iw) / 2, (h - ih) / 2, iw, ih));
            }
            _ => {
                let k = (w as f32 / img.w as f32).max(h as f32 / img.h as f32);
                let (iw, ih) = ((img.w as f32 * k).ceil() as i32, (img.h as f32 * k).ceil() as i32);
                c.image_scaled(&img, Rect::new((w - iw) / 2, (h - ih) / 2, iw, ih));
            }
        }
    }
    platinum::Image { w, h, px: c.px }
}

/// The desktop across several displays (`mons`, in the same units as w×h):
/// the desktop picture placed on each display by itself, not stretched over
/// all of them.
pub(crate) fn desktop_screens(s: &platinum::Settings, w: i32, h: i32, mons: &[platinum::Rect]) -> platinum::Image {
    let full = platinum::Rect::new(0, 0, w, h);
    let mons: Vec<platinum::Rect> = mons.iter().map(|m| m.intersect(&full)).filter(|m| !m.is_empty()).collect();
    if mons.len() < 2 {
        return desktop_picture(s, w, h);
    }
    // The pattern everywhere (gaps between displays of different sizes).
    let mut c = Canvas::new(w, h);
    let pat = platinum::theme::pattern(s.pattern_id());
    let (pw, ph) = (pat.w.max(1), pat.h.max(1));
    for y in (0..h).step_by(ph as usize) {
        for x in (0..w).step_by(pw as usize) {
            c.image(&pat, x, y);
        }
    }
    let mut made: Vec<((i32, i32), platinum::Image)> = vec![];
    for m in &mons {
        if !made.iter().any(|(sz, _)| *sz == (m.w, m.h)) {
            made.push(((m.w, m.h), desktop_picture(s, m.w, m.h)));
        }
        let img = &made.iter().find(|(sz, _)| *sz == (m.w, m.h)).unwrap().1;
        c.image(img, m.x, m.y);
    }
    platinum::Image { w, h, px: c.px }
}

/// The login theme's own folder for the user's desktop: made (and given to
/// the user) when the theme is installed, so the login screen can follow
/// the desktop without asking for a password each time.
pub(crate) fn user_dir() -> std::path::PathBuf {
    std::env::var_os("NEOOS9_LOGIN_DESKTOP_DIR").map(std::path::PathBuf::from).unwrap_or_else(|| Path::new(crate::updater::THEME_DIR).join("desktop"))
}

fn writable(p: &Path) -> bool {
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_encoded_bytes()) else { return false };
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

/// Give the login screen the desktop's pattern and picture (`w`×`h`: the
/// main display, in Platinum pixels). Does nothing until the login theme
/// has a folder for it.
pub(crate) fn sync_desktop(s: &platinum::Settings, w: i32, h: i32) {
    let dir = user_dir();
    if !dir.is_dir() || !writable(&dir) {
        return;
    }
    let wall = s.wallpaper().filter(|p| p.exists());
    let stamp = wall.as_ref().and_then(|p| std::fs::metadata(p).ok()).and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    let key = format!("{}|{}|{stamp}|{}|{w}x{h}", s.pattern_id(), wall.as_ref().map(|p| p.display().to_string()).unwrap_or_default(), s.wallpaper_mode());
    if std::fs::read_to_string(dir.join("key")).ok().as_deref() == Some(key.as_str()) {
        return;
    }
    let put = |name: &str, c: &Canvas| -> bool {
        let tmp = dir.join(format!(".{name}.tmp"));
        save(c, &tmp).is_ok() && std::fs::rename(&tmp, dir.join(name)).is_ok()
    };
    let mut ok = put("pattern.png", &image_canvas(&platinum::theme::pattern(s.pattern_id())));
    if wall.is_some() {
        ok &= put("background.png", &image_canvas(&desktop_picture(s, w, h)));
    } else {
        let _ = std::fs::remove_file(dir.join("background.png"));
    }
    if ok {
        let _ = std::fs::write(dir.join("key"), key);
    }
}

/// `sync_desktop` for the main display, with the saved settings.
pub(crate) fn sync_desktop_now() {
    let s = platinum::Settings::load();
    let Ok(x) = neoui::X::connect() else { return };
    let m = x.primary_monitor();
    let sc = s.scale();
    sync_desktop(&s, m.w / sc, m.h / sc);
}

/// Text on a transparent background, as an image.
fn text(t: &str, f: &font::Font, color: u32) -> Canvas {
    let w = f.width(t).max(1) + 2;
    let h = 18;
    let mut c = Canvas::new(w, h);
    c.px.iter_mut().for_each(|p| *p = 0);
    f.draw(&mut c, 0, 13, t, color | 0xFF00_0000);
    c
}

fn button_img(label: &str, w: i32, default: bool, pressed: bool) -> Canvas {
    let ring = if default { 4 } else { 0 };
    let mut c = Canvas::new(w + 2 * ring, 20 + 2 * ring);
    c.clear(gray(0xD));
    widgets::button(&mut c, Rect::new(ring, ring, w, 20), label, default, pressed, true);
    c
}

/// File-name-safe version of a name, as the QML computes it too.
fn slug(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect()
}

fn session_names() -> Vec<String> {
    let mut v = vec![];
    for d in ["/usr/share/xsessions", "/usr/share/wayland-sessions", "/usr/local/share/xsessions"] {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            if let Ok(t) = std::fs::read_to_string(e.path()) {
                if let Some(n) = t.lines().find_map(|l| l.strip_prefix("Name=")) {
                    v.push(n.trim().to_string());
                }
            }
        }
    }
    v.push("NeoOS 9".into());
    v.sort();
    v.dedup();
    v
}

/// The user's interface size, for the login screen. Under sudo (install.sh)
/// it's read from the user who ran it, not root.
fn ui_scale() -> String {
    let user = std::env::var("SUDO_USER").ok().filter(|_| unsafe { libc::getuid() } == 0);
    if let Some(u) = user {
        let home = std::ffi::CString::new(u.clone()).ok().and_then(|c| unsafe {
            let pw = libc::getpwnam(c.as_ptr());
            (!pw.is_null()).then(|| std::ffi::CStr::from_ptr((*pw).pw_dir).to_string_lossy().to_string())
        });
        let home = home.unwrap_or(format!("/home/{u}"));
        let text = std::fs::read_to_string(Path::new(&home).join(".config/neoos9/settings.conf")).unwrap_or_default();
        return text.lines().find_map(|l| l.strip_prefix("scale=")).map(|v| v.trim().to_string()).unwrap_or_else(|| "1".into());
    }
    platinum::Settings::load().scale().setting()
}

pub fn write_theme(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let sys = font::system();
    let small = font::views();

    // The desktop and the menu bar.
    save(&image_canvas(&platinum::theme::pattern("neo-emboss")), &dir.join("pattern.png"))?;
    let bar_h = platinum::menu::BAR_H;
    let mut bar = Canvas::new(64, bar_h);
    bar.clear(gray(0xD));
    bar.hline(0, 63, bar_h - 1, BLACK);
    bar.hline(0, 63, 0, WHITE);
    save(&bar, &dir.join("menubar.png"))?;
    let mut logo = Canvas::new(40, bar_h - 1);
    logo.clear(gray(0xD));
    logo.hline(0, 39, 0, WHITE);
    logo.image(&icons::logo(16), 14, (bar_h - 1 - 16) / 2);
    save(&logo, &dir.join("menubar-logo.png"))?;

    // The login window.
    let st = FrameState { style: Style::Dialog, w: W, h: H, active: true, collapsed: false, has_close: false, has_zoom: false, has_collapse: false, has_grow: false, pressed: Part::None, title: "Welcome to NeoOS" };
    let mut c = Canvas::new(W + frame::SHADOW, H + frame::SHADOW);
    c.px.iter_mut().for_each(|p| *p = 0);
    frame::paint(&mut c, &st, 0);
    // paint() fills the shadow corner area with bg (0 = clear); the face:
    let m = frame::margins(Style::Dialog);
    c.fill(Rect::new(m.left, m.top, W - m.left - m.right, H - m.top - m.bottom), gray(0xD));
    c.image(&icons::logo(64), 26, m.top + 18);
    sys.draw(&mut c, 110, m.top + 30, "Welcome to NeoOS 9", BLACK);
    let mut y = m.top + 48;
    for l in small.wrap("Enter your name and password, then click Log In.", W - 140) {
        small.draw(&mut c, 110, y, &l, BLACK);
        y += 13;
    }
    let label_r = |c: &mut Canvas, t: &str, fy: i32| {
        let w = sys.width(t);
        sys.draw(c, FIELD_X - 10 - w, fy + 15, t, BLACK);
    };
    label_r(&mut c, "Name:", NAME_Y);
    label_r(&mut c, "Password:", PASS_Y);
    widgets::edit_frame(&mut c, Rect::new(FIELD_X, NAME_Y, FIELD_W, FIELD_H));
    widgets::edit_frame(&mut c, Rect::new(FIELD_X, PASS_Y, FIELD_W, FIELD_H));
    widgets::separator(&mut c, m.left + 12, W - m.right - 12, BTN_Y - 14);
    save(&c, &dir.join("window.png"))?;

    // The focus ring around a field.
    let ac = platinum::Settings::load().accent();
    let mut ring = Canvas::new(FIELD_W + 8, FIELD_H + 8);
    ring.px.iter_mut().for_each(|p| *p = 0);
    widgets::focus_ring(&mut ring, Rect::new(4, 4, FIELD_W, FIELD_H), &ac, 0);
    // Keep only the ring (the field itself is drawn in window.png).
    for yy in 2..FIELD_H + 6 {
        for xx in 2..FIELD_W + 6 {
            if (4..FIELD_H + 4).contains(&yy) && (4..FIELD_W + 4).contains(&xx) {
                ring.px[(yy * ring.w + xx) as usize] = 0;
            }
        }
    }
    save(&ring, &dir.join("focus.png"))?;

    // Buttons, normal and pressed.
    for (id, label, def) in [("login", "Log In", true), ("restart", "Restart", false), ("shutdown", "Shut Down", false), ("sleep", "Sleep", false)] {
        let w = widgets::button_width(label).max(76);
        save(&button_img(label, w, def, false), &dir.join(format!("btn-{id}.png")))?;
        save(&button_img(label, w, def, true), &dir.join(format!("btn-{id}-down.png")))?;
    }
    // The session popup: one picture per installed session.
    let pw = 170;
    for n in session_names() {
        let mut p = Canvas::new(pw, 20);
        p.clear(gray(0xD));
        widgets::popup_button(&mut p, Rect::new(0, 0, pw, 20), &n, false, true);
        save(&p, &dir.join(format!("session-{}.png", slug(&n))))?;
        let mut p = Canvas::new(pw, 20);
        p.clear(gray(0xD));
        widgets::popup_button(&mut p, Rect::new(0, 0, pw, 20), &n, true, true);
        save(&p, &dir.join(format!("session-{}-down.png", slug(&n))))?;
        // Its line in the menu, normal and highlighted.
        save(&text(&n, sys, 0x000000), &dir.join(format!("item-{}.png", slug(&n))))?;
        save(&text(&n, sys, 0xFFFFFF), &dir.join(format!("item-{}-hi.png", slug(&n))))?;
    }
    // The check mark beside the chosen session.
    for (name, col) in [("check.png", BLACK), ("check-hi.png", WHITE)] {
        let mut ck = Canvas::new(12, 16);
        ck.px.iter_mut().for_each(|p| *p = 0);
        let col = col | 0xFF00_0000;
        for d in 0..2 {
            ck.line(2, 8 + d, 4, 10 + d, col);
            ck.line(4, 10 + d, 9, 4 + d, col);
        }
        save(&ck, &dir.join(name))?;
    }
    let mut p = Canvas::new(pw, 20);
    p.clear(gray(0xD));
    widgets::popup_button(&mut p, Rect::new(0, 0, pw, 20), "", false, true);
    save(&p, &dir.join("session-blank.png"))?;
    // Messages.
    save(&text("Sorry, that name or password is incorrect. Try again.", small, 0xCC0000), &dir.join("msg-wrong.png"))?;
    save(&text("Logging in…", small, 0x000000), &dir.join("msg-busy.png"))?;
    save(&text("Session:", sys, 0x000000), &dir.join("lbl-session.png"))?;

    let qml = MAIN_QML
        .replace("@W@", &(W + frame::SHADOW).to_string())
        .replace("@H@", &(H + frame::SHADOW).to_string())
        .replace("@FX@", &FIELD_X.to_string())
        .replace("@FW@", &FIELD_W.to_string())
        .replace("@FH@", &FIELD_H.to_string())
        .replace("@NY@", &NAME_Y.to_string())
        .replace("@PY@", &PASS_Y.to_string())
        .replace("@BY@", &BTN_Y.to_string())
        .replace("@BAR@", &bar_h.to_string())
        .replace("@ML@", &m.left.to_string())
        .replace("@ACCENT@", &format!("#{:06x}", ac.dark & 0xFFFFFF));
    std::fs::write(dir.join("Main.qml"), qml)?;
    std::fs::write(
        dir.join("metadata.desktop"),
        "[SddmGreeterTheme]\nName=NeoOS 9\nDescription=The NeoOS 9 Platinum login screen\nAuthor=NeoOS\nType=sddm-theme\nVersion=1.0\nMainScript=Main.qml\nConfigFile=theme.conf\nTheme-Id=neoos9\nTheme-API=2.0\nQtVersion=6\n",
    )?;
    std::fs::write(dir.join("theme.conf"), format!("[General]\nuiScale={}\n", ui_scale()))?;
    Ok(())
}

pub fn run(args: Vec<String>) {
    let Some(dir) = args.first() else {
        eprintln!("usage: neoos9 login-theme DIR");
        std::process::exit(2);
    };
    if let Err(e) = write_theme(Path::new(dir)) {
        eprintln!("neoos9 login-theme: {e}");
        std::process::exit(1);
    }
}

const MAIN_QML: &str = r##"// NeoOS 9 login screen (written by `neoos9 login-theme`).
import QtQuick 2.0

Rectangle {
    id: root
    color: "#6666cc"
    // Platinum pixels are doubled (tripled…) on big screens.
    // The interface size chosen in NeoOS (Appearance ▸ Options); without
    // one, pixels are doubled (tripled…) on big screens.
    property real px: Number(config.uiScale) > 0 ? Number(config.uiScale) : Math.max(1, Math.floor(Math.min(width / 1024, height / 720)))
    property int sessionIndex: sessionModel.lastIndex >= 0 ? sessionModel.lastIndex : 0
    property bool busy: false
    property bool wrong: false
    property bool menuOpen: false
    property string font1: "Charcoal, ChicagoFLF, Chicago, Geneva, DejaVu Sans"

    function slug(s) { return s.toLowerCase().replace(/[^a-z0-9]/g, "_") }
    function sessionName(i, n) {
        // n (the count) makes bindings update once the sessions are loaded.
        if (n === 0) return ""
        var it = sessionNames.itemAt(i)
        return it ? it.sname : ""
    }
    function doLogin() {
        if (busy || nameField.text.length === 0) return
        busy = true
        wrong = false
        sddm.login(nameField.text, passField.text, sessionIndex)
    }

    Repeater { id: sessionNames; model: sessionModel; delegate: Item { property string sname: model.name } }

    Connections {
        target: sddm
        function onLoginFailed() {
            busy = false
            wrong = true
            passField.text = ""
            passField.forceActiveFocus()
        }
        function onLoginSucceeded() { busy = true }
    }

    Item {
        id: screen
        width: root.width / root.px
        height: root.height / root.px
        scale: root.px
        transformOrigin: Item.TopLeft

        // The desktop: its pattern and picture, kept up to date by NeoOS in
        // desktop/ (the pattern from when the theme was made otherwise).
        Image { id: userPattern; source: "desktop/pattern.png"; visible: false; cache: false }
        Image { anchors.fill: parent; source: userPattern.status === Image.Ready ? "desktop/pattern.png" : "pattern.png"; fillMode: Image.Tile; smooth: false; cache: false }
        Image { anchors.fill: parent; source: "desktop/background.png"; fillMode: Image.PreserveAspectCrop; smooth: true; cache: false; visible: status === Image.Ready }

        // The menu bar: the NeoOS logo and a clock.
        Image { x: 0; y: 0; width: parent.width; height: @BAR@; source: "menubar.png"; fillMode: Image.Stretch; smooth: false }
        Image { x: 0; y: 0; source: "menubar-logo.png"; smooth: false }
        Text {
            id: clock
            anchors.right: parent.right; anchors.rightMargin: 14
            y: 0; height: @BAR@ - 1
            verticalAlignment: Text.AlignVCenter
            font.family: root.font1; font.pixelSize: 12; font.bold: true
            text: Qt.formatTime(new Date(), "h:mm AP")
            Timer { interval: 1000; running: true; repeat: true; onTriggered: clock.text = Qt.formatTime(new Date(), "h:mm AP") }
        }

        // The login window.
        Item {
            id: win
            width: @W@; height: @H@
            x: Math.round((screen.width - width) / 2)
            y: Math.round((screen.height - height) / 2.6)
            Image { source: "window.png"; smooth: false }

            Image { x: @FX@ - 4; y: (nameField.activeFocus ? @NY@ : @PY@) - 4; source: "focus.png"; smooth: false; visible: nameField.activeFocus || passField.activeFocus }

            TextInput {
                id: nameField
                x: @FX@ + 4; y: @NY@ + 3; width: @FW@ - 8; height: @FH@ - 6
                clip: true
                font.family: root.font1; font.pixelSize: 12
                verticalAlignment: TextInput.AlignVCenter
                selectByMouse: true
                selectionColor: "#ccccff"; selectedTextColor: "black"
                text: userModel.lastUser
                KeyNavigation.tab: passField
                Keys.onReturnPressed: passField.forceActiveFocus()
                Keys.onEnterPressed: passField.forceActiveFocus()
            }
            TextInput {
                id: passField
                x: @FX@ + 4; y: @PY@ + 3; width: @FW@ - 8; height: @FH@ - 6
                clip: true
                echoMode: TextInput.Password
                passwordCharacter: "•"
                font.family: root.font1; font.pixelSize: 12
                verticalAlignment: TextInput.AlignVCenter
                KeyNavigation.tab: nameField
                Keys.onReturnPressed: root.doLogin()
                Keys.onEnterPressed: root.doLogin()
                Component.onCompleted: if (nameField.text.length > 0) forceActiveFocus(); else nameField.forceActiveFocus()
            }

            Image { x: @FX@; y: @PY@ + 30; source: "msg-wrong.png"; smooth: false; visible: root.wrong }
            Image { x: @FX@; y: @PY@ + 30; source: "msg-busy.png"; smooth: false; visible: root.busy }

            // Session popup (click it for the menu of sessions).
            Image { x: @ML@ + 16; y: @BY@ - 50; source: "lbl-session.png"; smooth: false }
            Item {
                id: sessionPopup
                x: @FX@; y: @BY@ - 52; width: 170; height: 20
                property string img: "session-" + root.slug(root.sessionName(root.sessionIndex, sessionNames.count)) + (sessionMouse.pressed ? "-down" : "") + ".png"
                Image { id: sessImg; source: sessionPopup.img; smooth: false }
                Image { source: "session-blank.png"; smooth: false; visible: sessImg.status !== Image.Ready
                    Text { x: 8; y: 3; font.family: root.font1; font.pixelSize: 12; text: root.sessionName(root.sessionIndex, sessionNames.count) }
                }
                MouseArea { id: sessionMouse; anchors.fill: parent
                    onPressed: if (sessionNames.count > 0) root.menuOpen = true }
            }

            // Buttons.
            Row {
                x: @ML@ + 14; y: @BY@
                spacing: 10
                Image {
                    source: restartMouse.pressed ? "btn-restart-down.png" : "btn-restart.png"; smooth: false
                    visible: sddm.canReboot
                    MouseArea { id: restartMouse; anchors.fill: parent; onClicked: sddm.reboot() }
                }
                Image {
                    source: shutdownMouse.pressed ? "btn-shutdown-down.png" : "btn-shutdown.png"; smooth: false
                    visible: sddm.canPowerOff
                    MouseArea { id: shutdownMouse; anchors.fill: parent; onClicked: sddm.powerOff() }
                }
            }
            Image {
                id: loginBtn
                x: @W@ - 1 - @ML@ - 14 - width + 4; y: @BY@ - 4
                source: loginMouse.pressed ? "btn-login-down.png" : "btn-login.png"; smooth: false
                MouseArea { id: loginMouse; anchors.fill: parent; onClicked: root.doLogin() }
            }
        }

        // The session menu, Mac OS style: it opens over the pop-up button
        // with the chosen session where the button was.
        MouseArea { anchors.fill: parent; visible: root.menuOpen; onPressed: root.menuOpen = false }
        Rectangle {
            id: sessMenu
            visible: root.menuOpen
            property int rowH: 18
            width: 200
            height: sessionNames.count * rowH + 2
            x: win.x + @FX@ - 2
            y: Math.max(@BAR@ + 2, Math.min(screen.height - height - 4, win.y + @BY@ - 52 + 1 - root.sessionIndex * rowH - 1))
            color: "#dddddd"
            border.color: "black"
            Rectangle { x: 3; y: 3; z: -1; width: parent.width; height: parent.height; color: "#444444" }
            Column {
                x: 1; y: 1
                Repeater {
                    model: sessionModel
                    delegate: Item {
                        width: sessMenu.width - 2; height: sessMenu.rowH
                        property bool hi: itemMouse.containsMouse
                        Rectangle { anchors.fill: parent; color: "@ACCENT@"; visible: parent.hi }
                        Image { x: 3; y: 1; smooth: false; visible: index === root.sessionIndex; source: parent.hi ? "check-hi.png" : "check.png" }
                        Image { id: itemImg; x: 18; y: 1; smooth: false; source: "item-" + root.slug(model.name) + (parent.hi ? "-hi" : "") + ".png" }
                        Text { x: 18; y: 2; visible: itemImg.status !== Image.Ready; text: model.name; color: parent.hi ? "white" : "black"; font.family: root.font1; font.pixelSize: 12; font.bold: true }
                        MouseArea { id: itemMouse; anchors.fill: parent; hoverEnabled: true
                            onReleased: { root.sessionIndex = index; root.menuOpen = false } }
                    }
                }
            }
        }
    }
}
"##;

/// `neoos9 export-art DIR`: the logo, the desktop pattern and some icons as
/// PNGs (for the website).
pub fn export_art(args: Vec<String>) {
    let Some(dir) = args.first().map(std::path::PathBuf::from) else {
        eprintln!("usage: neoos9 export-art DIR");
        std::process::exit(2);
    };
    let go = || -> std::io::Result<()> {
        std::fs::create_dir_all(&dir)?;
        for size in [16, 32, 64, 128] {
            save(&image_canvas(&platinum::icons::logo(size)), &dir.join(format!("logo-{size}.png")))?;
        }
        save(&image_canvas(&platinum::theme::pattern("neo-emboss")), &dir.join("pattern.png"))?;
        for name in [
            "app-calculator", "app-media", "app-terminal", "app-notepad", "app-jigsaw", "app-keytags", "cp-datetime", "cp-keychain",
            "cp-users", "cp-appearance", "applications-folder", "control-panels",
            "folder", "home-folder", "trash-empty", "system-folder", "channel-internet", "internet-location", "doc-text",
            "sf-favorites", "clipping", "doc-image", "doc-audio",
        ] {
            match platinum::icons::icon(name, 32) {
                Some(i) => save(&image_canvas(&i), &dir.join(format!("{name}.png")))?,
                None => eprintln!("no icon {name}"),
            }
        }
        Ok(())
    };
    if let Err(e) = go() {
        eprintln!("export-art: {e}");
        std::process::exit(1);
    }
}
