//! The Network control panel (`neoos9 panel network [--join SSID]`): Wi-Fi
//! networks with a password dialog, wired connections and addresses, all
//! through NetworkManager's `nmcli`, off the UI thread.

use crate::apps::output;
use neoui::{App, Cx, Key, Menu, TextBuf, Ui, WinId, WinKind, WindowSpec};
use platinum::{font, gray, icons, widgets, Image, Rect, BLACK, WHITE};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default)]
pub struct Wifi {
    pub ssid: String,
    pub signal: i32,
    pub secure: bool,
    pub in_use: bool,
    pub known: bool,
}

#[derive(Clone, Debug, Default)]
struct Device {
    name: String,
    kind: String,
    state: String,
    conn: String,
    addr: String,
}

/// Split an `nmcli -t` line on unescaped colons.
fn fields(l: &str) -> Vec<String> {
    let mut v = vec![String::new()];
    let mut esc = false;
    for ch in l.chars() {
        if esc {
            v.last_mut().unwrap().push(ch);
            esc = false;
        } else if ch == '\\' {
            esc = true;
        } else if ch == ':' {
            v.push(String::new());
        } else {
            v.last_mut().unwrap().push(ch);
        }
    }
    v
}

pub fn available() -> bool {
    neoui::xdg::which("nmcli").is_some()
}

fn known_wifi() -> Vec<String> {
    output("nmcli", &["-t", "-f", "NAME,TYPE", "connection", "show"]).lines().map(fields).filter(|f| f.len() >= 2 && f[1].contains("wireless")).map(|f| f[0].clone()).collect()
}

/// Wi-Fi networks in range, strongest first (one row per name).
pub fn wifi_list(rescan: bool) -> Vec<Wifi> {
    let known = known_wifi();
    let mut v: Vec<Wifi> = vec![];
    let args = ["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "device", "wifi", "list", "--rescan", if rescan { "yes" } else { "no" }];
    for f in output("nmcli", &args).lines().map(fields) {
        if f.len() < 4 || f[1].is_empty() {
            continue;
        }
        let w = Wifi { in_use: f[0].trim() == "*", ssid: f[1].clone(), signal: f[2].parse().unwrap_or(0), secure: !f[3].trim().is_empty() && f[3].trim() != "--", known: known.contains(&f[1]) };
        match v.iter_mut().find(|o| o.ssid == w.ssid) {
            Some(o) => {
                o.in_use |= w.in_use;
                o.signal = o.signal.max(w.signal);
            }
            None => v.push(w),
        }
    }
    v.sort_by_key(|w| (!w.in_use, -w.signal));
    v
}

pub fn wifi_on() -> Option<bool> {
    let r = output("nmcli", &["radio", "wifi"]);
    let r = r.trim();
    (!r.is_empty()).then(|| r == "enabled")
}

fn devices() -> Vec<Device> {
    let mut v = vec![];
    for f in output("nmcli", &["-t", "-f", "DEVICE,TYPE,STATE,CONNECTION", "device"]).lines().map(fields) {
        if f.len() < 4 || !matches!(f[1].as_str(), "wifi" | "ethernet") {
            continue;
        }
        let addr = if f[2] == "connected" {
            output("nmcli", &["-t", "-f", "IP4.ADDRESS", "device", "show", &f[0]]).lines().filter_map(|l| l.split_once(':').map(|x| x.1.split('/').next().unwrap_or("").to_string())).next().unwrap_or_default()
        } else {
            String::new()
        };
        v.push(Device { name: f[0].clone(), kind: f[1].clone(), state: f[2].clone(), conn: f[3].clone(), addr });
    }
    v
}

fn nm(args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new("nmcli").args(args).stdin(std::process::Stdio::null()).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::new())
    } else {
        let e = String::from_utf8_lossy(&out.stderr).trim().replace("Error: ", "");
        Err(if e.is_empty() { "NetworkManager couldn't do that.".into() } else { e })
    }
}

/// Join a network (a known one, or a new one with `password`).
pub fn join(ssid: &str, password: Option<&str>) -> Result<String, String> {
    let r = match password {
        None if known_wifi().iter().any(|k| k == ssid) => nm(&["connection", "up", "id", ssid]),
        None => nm(&["device", "wifi", "connect", ssid]),
        Some(p) => nm(&["device", "wifi", "connect", ssid, "password", p]),
    };
    r.map(|_| format!("Connected to “{ssid}”."))
}

#[derive(Default)]
struct Shared {
    wifi: Vec<Wifi>,
    radio: Option<bool>,
    devs: Vec<Device>,
    busy: Option<String>,
    status: String,
    /// A secured network that needs its password (after a failed join).
    ask: Option<String>,
}

struct Panel {
    win: WinId,
    sh: Arc<Mutex<Shared>>,
    sel: Option<String>,
    top: i32,
    join: Option<(WinId, String, TextBuf, bool, bool)>,
    icon: Image,
}

pub fn run(args: Vec<String>) {
    let join = args.iter().position(|a| a == "--join").and_then(|i| args.get(i + 1)).cloned();
    let icon = icons::icon("ext-ethernet", 32).unwrap_or_else(|| icons::icon_or_doc("application", 32));
    neoui::run("Network", "NeoOS9-Panel-network", Some(icon.clone()), move |cx| {
        let win = cx.open_window(WindowSpec::new("Network", 460, 400).fixed().at(150, 70).icon(Some(icon.clone())));
        let mut p = Panel { win, sh: Arc::new(Mutex::new(Shared::default())), sel: None, top: 0, join: None, icon };
        if !available() {
            return p;
        }
        p.job(cx, "Looking for networks…", true, |_| Ok(String::new()));
        if let Some(ssid) = join {
            p.sel = Some(ssid.clone());
            p.open_join(cx, &ssid);
        }
        p
    });
}

impl Panel {
    fn job(&self, cx: &Cx, what: &str, rescan: bool, f: impl FnOnce(&Shared) -> Result<String, String> + Send + 'static) {
        {
            let mut s = self.sh.lock().unwrap();
            if s.busy.is_some() {
                return;
            }
            s.busy = Some(what.into());
        }
        let sh = self.sh.clone();
        let waker = cx.waker(self.win);
        std::thread::spawn(move || {
            let r = f(&Shared::default());
            let (wifi, radio, devs) = (wifi_list(rescan), wifi_on(), devices());
            let mut s = sh.lock().unwrap();
            s.wifi = wifi;
            s.radio = radio;
            s.devs = devs;
            s.busy = None;
            match r {
                Ok(m) => s.status = m,
                Err(e) => {
                    if e.contains("Secrets were required") || e.contains("password") || e.contains("802-11-wireless-security") {
                        s.status = "That network needs a password.".into();
                    } else {
                        s.status = e;
                    }
                }
            }
            drop(s);
            waker.wake();
        });
    }

    fn open_join(&mut self, cx: &mut Cx, ssid: &str) {
        if let Some((w, ..)) = self.join.take() {
            cx.close(w);
        }
        let jw = cx.open_window(WindowSpec::new("Join Network", 380, 150).kind(WinKind::Dialog).fixed().transient(self.win));
        self.join = Some((jw, ssid.to_string(), TextBuf::new(""), false, false));
    }

    fn connect(&mut self, cx: &mut Cx, w: &Wifi) {
        if w.secure && !w.known {
            self.open_join(cx, &w.ssid);
        } else {
            let ssid = w.ssid.clone();
            self.job(cx, &format!("Joining “{}”…", w.ssid), false, move |_| join(&ssid, None));
        }
    }

    fn join_ui(&mut self, ui: &mut Ui) {
        let Some((jw, ssid, pass, show, focused)) = self.join.as_mut() else { return };
        let jw = *jw;
        if let Some(k) = icons::icon("ext-wifi", 32) {
            ui.image(&k, 16, 14);
        }
        let f = font::system();
        let msg = format!("The network “{ssid}” needs a password.");
        for (i, l) in f.wrap(&msg, ui.w - 80).iter().enumerate().take(2) {
            f.draw(ui.c, 62, 26 + i as i32 * 16, l, BLACK);
        }
        ui.label(62, 70, "Password:");
        let r = Rect::new(140, 55, ui.w - 156, 22);
        if !*focused {
            ui.focus_field(r);
            *focused = true;
        }
        let resp = ui.text_field_ex(r, pass, true, !*show);
        ui.checkbox(140, 84, "Show password", show);
        let ok = !pass.text.is_empty();
        if ui.button(Rect::new(ui.w - 186, ui.h - 32, 80, 20), "Cancel") || ui.key(Key::Escape) {
            ui.cx.close(jw);
            self.join = None;
            return;
        }
        if ui.button_ex(Rect::new(ui.w - 96, ui.h - 32, 80, 20), "Join", true, ok) || (resp.enter && ok) {
            let (ssid, pw) = (ssid.clone(), pass.text.clone());
            ui.cx.close(jw);
            self.join = None;
            let cx = &mut *ui.cx;
            self.job(cx, &format!("Joining “{ssid}”…"), false, move |_| join(&ssid, Some(&pw)));
        }
    }
}

/// Signal strength as four bars.
fn bars(c: &mut platinum::Canvas, x: i32, y: i32, signal: i32, ink: u32) {
    let n = ((signal + 12) / 25).clamp(1, 4);
    for i in 0..4 {
        let h = 3 + i * 2;
        let r = Rect::new(x + i * 4, y + 10 - h, 3, h);
        if i < n {
            c.fill(r, ink);
        } else {
            c.outline(r, gray(9));
        }
    }
}

fn lock(c: &mut platinum::Canvas, x: i32, y: i32, ink: u32) {
    c.outline(Rect::new(x + 1, y, 5, 5), ink);
    c.fill(Rect::new(x, y + 4, 7, 6), ink);
}

impl App for Panel {
    fn ui(&mut self, ui: &mut Ui) {
        if self.join.as_ref().map(|j| j.0) == Some(ui.win) {
            self.join_ui(ui);
            return;
        }
        let w = ui.w;
        ui.image(&self.icon, 16, 12);
        if !available() {
            ui.label_bold(60, 26, "NetworkManager isn't running");
            ui.small(60, 42, "This panel needs NetworkManager (nmcli). Install and start it,");
            ui.small(60, 54, "then open Network again.");
            return;
        }
        let (wifi, radio, devs, busy, status) = {
            let s = self.sh.lock().unwrap();
            (s.wifi.clone(), s.radio, s.devs.clone(), s.busy.clone(), s.status.clone())
        };
        let idle = busy.is_none();
        if !idle {
            // Poll too: a wake sent before the window is mapped can be lost.
            ui.cx.redraw_in(self.win, 250);
        }
        let current = wifi.iter().find(|n| n.in_use).map(|n| n.ssid.clone());
        ui.label_bold(60, 26, &match (radio, &current) {
            (Some(false), _) => "Wi-Fi: Off".to_string(),
            (_, Some(s)) => format!("Wi-Fi: {s}"),
            (None, _) => "No Wi-Fi".to_string(),
            _ => "Wi-Fi: Not Connected".to_string(),
        });
        ui.small(60, 42, "Choose a network to join.");
        if let Some(on) = radio {
            if ui.button_ex(Rect::new(w - 126, 14, 110, 20), if on { "Turn Wi-Fi Off" } else { "Turn Wi-Fi On" }, false, idle) {
                let a = if on { "off" } else { "on" };
                self.job(ui.cx, "Switching…", false, move |_| nm(&["radio", "wifi", a]));
            }
        }
        // The network list.
        let box_r = Rect::new(16, 56, w - 32, 168);
        widgets::edit_frame(ui.c, box_r);
        let inner = box_r.inset(2);
        let rh = 20;
        let rows = (inner.h / rh) as usize;
        let max_top = wifi.len().saturating_sub(rows) as i32;
        let d = ui.take_scroll(box_r);
        self.top = (self.top - d).clamp(0, max_top);
        let list_w = if max_top > 0 { inner.w - 16 } else { inner.w };
        let ac = ui.accent();
        let mut activated = None;
        ui.c.push_clip(inner);
        for (i, n) in wifi.iter().enumerate().skip(self.top as usize).take(rows + 1) {
            let r = Rect::new(inner.x, inner.y + (i as i32 - self.top) * rh, list_w, rh);
            let sel = self.sel.as_deref() == Some(&n.ssid);
            let ink = if sel { WHITE } else { BLACK };
            if sel {
                ui.c.fill(r, ac.dark);
            }
            if n.in_use {
                for (k, (dx, dy)) in [(0, 4), (1, 5), (2, 6), (3, 5), (4, 4), (5, 3), (6, 2), (7, 1)].iter().enumerate() {
                    let _ = k;
                    ui.c.fill(Rect::new(r.x + 6 + dx, r.y + 6 + dy, 2, 2), ink);
                }
            }
            font::system().draw(ui.c, r.x + 22, r.y + 15, &font::system().truncate(&n.ssid, r.w - 90), ink);
            if n.secure {
                lock(ui.c, r.right() - 46, r.y + 5, if sel { WHITE } else { gray(4) });
            }
            bars(ui.c, r.right() - 26, r.y + 5, n.signal, ink);
            if ui.pressed_in(r) {
                self.sel = Some(n.ssid.clone());
                if ui.clicks() >= 2 {
                    activated = Some(n.clone());
                }
            }
        }
        ui.c.pop();
        if max_top > 0 {
            let mut t = self.top;
            if ui.scrollbar(Rect::new(inner.right() - 16, inner.y, 16, inner.h), true, &mut t, max_top, rows as i32, 1) {
                self.top = t;
            }
        }
        if wifi.is_empty() {
            ui.small(inner.x + 10, inner.y + 20, if radio == Some(false) { "Wi-Fi is off." } else if busy.is_some() { "Searching…" } else { "No networks found." });
        }
        let seln = self.sel.as_ref().and_then(|s| wifi.iter().find(|n| &n.ssid == s)).cloned();
        let by = box_r.bottom() + 8;
        if ui.button_ex(Rect::new(16, by, 84, 20), "Search", false, idle && radio == Some(true)) {
            self.job(ui.cx, "Searching…", true, |_| Ok(String::new()));
        }
        let joined = seln.as_ref().map(|n| n.in_use).unwrap_or(false);
        if ui.button_ex(Rect::new(w - 196, by, 90, 20), if joined { "Disconnect" } else { "Join" }, true, idle && seln.is_some()) {
            if let Some(n) = seln.clone() {
                if joined {
                    let dev = devs.iter().find(|d| d.kind == "wifi" && d.state == "connected").map(|d| d.name.clone()).unwrap_or_default();
                    self.job(ui.cx, "Disconnecting…", false, move |_| nm(&["device", "disconnect", &dev]));
                } else {
                    let cx = &mut *ui.cx;
                    self.connect(cx, &n);
                }
            }
        }
        if let Some(n) = activated.filter(|n| !n.in_use && idle) {
            let cx = &mut *ui.cx;
            self.connect(cx, &n);
        }
        if ui.button_ex(Rect::new(w - 100, by, 84, 20), "Forget", false, idle && seln.as_ref().map(|n| n.known).unwrap_or(false)) {
            if let Some(n) = seln {
                self.job(ui.cx, "Forgetting…", false, move |_| nm(&["connection", "delete", "id", &n.ssid]).map(|_| format!("“{}” was forgotten.", n.ssid)));
            }
        }
        // Connections.
        let gy = by + 32;
        ui.group(Rect::new(16, gy, w - 32, 76), "Connections");
        let f = font::views();
        let mut y = gy + 24;
        for d in devs.iter().take(3) {
            let kind = if d.kind == "wifi" { "Wi-Fi" } else { "Ethernet" };
            let st = if d.state == "connected" { format!("{}{}", d.conn, if d.addr.is_empty() { String::new() } else { format!(" — {}", d.addr) }) } else { d.state.replace('-', " ") };
            f.draw(ui.c, 28, y, &format!("{kind} ({})", d.name), BLACK);
            f.draw(ui.c, 170, y, &f.truncate(&st, w - 200), gray(3));
            y += 15;
        }
        if devs.is_empty() {
            f.draw(ui.c, 28, y, "No network hardware found.", gray(3));
        }
        let msg = busy.unwrap_or(status);
        ui.small(16, ui.h - 14, &f.truncate(&msg, w - 170));
        let editors = ["nm-connection-editor", "cmst", "connman-gtk"];
        let ed = editors.iter().find(|e| neoui::xdg::which(e).is_some());
        if ui.button_ex(Rect::new(w - 136, ui.h - 30, 120, 20), "Advanced…", false, ed.is_some()) {
            if let Some(e) = ed {
                let _ = neoui::xdg::spawn(&[e.to_string()], None);
            }
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![crate::apps::file_menu_close_quit(), neoui::std_menus::edit(false, false, true), crate::apps::help_menu("Network")]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        crate::apps::common_menu(cx, win, id, "Network", "Join Wi-Fi networks and see your connections.");
    }

    fn close(&mut self, cx: &mut Cx, win: WinId) {
        if self.join.as_ref().map(|j| j.0) == Some(win) {
            self.join = None;
            cx.close(win);
        } else {
            cx.quit();
        }
    }
}

// ---- Control Strip -------------------------------------------------------------------------

/// The Wi-Fi networks part of the Network module's menu.
pub fn strip_items() -> Vec<platinum::menu::MenuItem> {
    use platinum::menu::MenuItem;
    if wifi_on() != Some(true) {
        return vec![];
    }
    let mut v = vec![MenuItem::sep()];
    for n in wifi_list(false).into_iter().take(8) {
        let label = format!("{}{}", n.ssid, if n.secure && !n.known { "…" } else { "" });
        v.push(MenuItem::new(&format!("cs.join:{}", n.ssid), &label).checked(n.in_use));
    }
    v
}

/// `cs.join:SSID`: known or open networks join right away; others open the
/// panel's password dialog.
pub fn strip_command(id: &str) -> bool {
    let Some(ssid) = id.strip_prefix("cs.join:") else { return false };
    let ssid = ssid.to_string();
    std::thread::spawn(move || {
        let n = wifi_list(false).into_iter().find(|n| n.ssid == ssid);
        if n.as_ref().map(|n| n.in_use).unwrap_or(false) {
            return;
        }
        if n.as_ref().map(|n| n.secure && !n.known).unwrap_or(false) {
            let mut a = crate::catalog::argv("panel:network");
            a.push("--join".into());
            a.push(ssid);
            let _ = neoui::xdg::spawn(&a, None);
        } else if let Err(e) = join(&ssid, None) {
            crate::apps::notify("Network", "ext-wifi", "Couldn't join the network", &e);
        }
    });
    true
}
