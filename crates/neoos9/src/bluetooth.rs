//! Bluetooth: the control panel (`neoos9 panel bluetooth`) and the helpers
//! the Control Strip module uses. Everything goes through `bluetoothctl`
//! (BlueZ), run off the UI thread.

use crate::apps::output;
use neoui::{App, Cx, ListRow, ListState, Menu, MenuItem, Ui, WinId, WindowSpec};
use platinum::{icons, Image, Rect};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default)]
pub struct Dev {
    pub mac: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
}

pub fn available() -> bool {
    neoui::xdg::which("bluetoothctl").is_some()
}

/// Some(on) when there is a Bluetooth adapter.
pub fn powered() -> Option<bool> {
    let out = output("bluetoothctl", &["show"]);
    let line = out.lines().find(|l| l.trim_start().starts_with("Powered:"))?;
    Some(line.contains("yes"))
}

fn macs(args: &[&str]) -> Vec<(String, String)> {
    output("bluetoothctl", args)
        .lines()
        .filter_map(|l| {
            let mut f = l.splitn(3, ' ');
            (f.next()? == "Device").then_some(())?;
            let mac = f.next()?.to_string();
            let name = f.next().unwrap_or("").trim().to_string();
            Some((mac, name))
        })
        .collect()
}

/// Known and nearby devices, paired ones first.
pub fn devices() -> Vec<Dev> {
    let mut paired = macs(&["devices", "Paired"]);
    if paired.is_empty() {
        paired = macs(&["paired-devices"]);
    }
    let connected = macs(&["devices", "Connected"]);
    let mut v: Vec<Dev> = macs(&["devices"])
        .into_iter()
        .map(|(mac, name)| {
            let p = paired.iter().any(|d| d.0 == mac);
            let c = if connected.is_empty() { p && output("bluetoothctl", &["info", &mac]).contains("Connected: yes") } else { connected.iter().any(|d| d.0 == mac) };
            Dev { name: if name.is_empty() { mac.clone() } else { name }, mac, paired: p, connected: c }
        })
        .collect();
    v.sort_by_key(|d| (!d.connected, !d.paired, d.name.to_lowercase()));
    v
}

/// Run a bluetoothctl command; Err with what it said when it failed.
pub fn ctl(args: &[&str]) -> Result<(), String> {
    let out = std::process::Command::new("bluetoothctl").args(args).stdin(std::process::Stdio::null()).output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    let failed = !out.status.success() || text.contains("Failed") || text.contains("not available") || text.contains("org.bluez.Error");
    if failed {
        let why = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("bluetoothctl failed").trim().to_string();
        Err(why)
    } else {
        Ok(())
    }
}

/// Connect, pairing (and trusting) first if needed.
pub fn connect(d: &Dev) -> Result<(), String> {
    if !d.paired {
        ctl(&["pair", &d.mac])?;
        let _ = ctl(&["trust", &d.mac]);
    }
    ctl(&["connect", &d.mac])
}

#[derive(Default)]
struct Shared {
    powered: Option<bool>,
    devs: Vec<Dev>,
    busy: Option<String>,
    status: String,
}

struct Panel {
    win: WinId,
    sh: Arc<Mutex<Shared>>,
    list: ListState,
    icon: Image,
}

pub fn run() {
    let icon = icons::icon("ext-bluetooth", 32).unwrap_or_else(|| icons::icon_or_doc("application", 32));
    neoui::run("Bluetooth", "NeoOS9-Panel-bluetooth", Some(icon.clone()), move |cx| {
        let win = cx.open_window(WindowSpec::new("Bluetooth", 420, 340).fixed().at(160, 80).icon(Some(icon.clone())));
        let p = Panel { win, sh: Arc::new(Mutex::new(Shared::default())), list: ListState::default(), icon };
        p.job(cx, "Looking for Bluetooth…", |_| Ok(String::new()));
        p
    });
}

impl Panel {
    /// Run `f` in the background, then refresh the device list.
    fn job(&self, cx: &Cx, what: &str, f: impl FnOnce(&Shared) -> Result<String, String> + Send + 'static) -> bool {
        {
            let mut s = self.sh.lock().unwrap();
            if s.busy.is_some() {
                return false;
            }
            s.busy = Some(what.into());
        }
        let sh = self.sh.clone();
        let waker = cx.waker(self.win);
        std::thread::spawn(move || {
            let r = {
                let snapshot = {
                    let s = sh.lock().unwrap();
                    Shared { powered: s.powered, devs: s.devs.clone(), ..Default::default() }
                };
                f(&snapshot)
            };
            let (powered, devs) = (powered(), if available() { devices() } else { vec![] });
            let mut s = sh.lock().unwrap();
            s.powered = powered;
            s.devs = devs;
            s.busy = None;
            s.status = match r {
                Ok(m) => m,
                Err(e) => e,
            };
            drop(s);
            waker.wake();
        });
        true
    }
}

impl App for Panel {
    fn ui(&mut self, ui: &mut Ui) {
        let w = ui.w;
        let (powered, devs, busy, status) = {
            let s = self.sh.lock().unwrap();
            (s.powered, s.devs.clone(), s.busy.clone(), s.status.clone())
        };
        ui.image(&self.icon, 16, 14);
        if !available() {
            ui.label_bold(60, 28, "Bluetooth isn't set up");
            ui.small(60, 44, "Install BlueZ (the bluez and bluez-utils packages) and start the");
            ui.small(60, 56, "bluetooth service, then open this panel again.");
            return;
        }
        let state = match (powered, &busy) {
            (None, Some(_)) => "Bluetooth: …".to_string(),
            (None, None) => "No Bluetooth adapter was found.".to_string(),
            (Some(true), _) => "Bluetooth: On".into(),
            (Some(false), _) => "Bluetooth: Off".into(),
        };
        ui.label_bold(60, 28, &state);
        ui.small(60, 44, "Pair mice, keyboards, headphones and other devices.");
        let idle = busy.is_none();
        if !idle {
            // Poll too: a wake sent before the window is mapped can be lost.
            ui.cx.redraw_in(self.win, 250);
        }
        if let Some(on) = powered {
            if ui.button_ex(Rect::new(w - 126, 16, 110, 20), if on { "Turn Off" } else { "Turn On" }, false, idle) {
                let arg = if on { "off" } else { "on" };
                self.job(ui.cx, "Switching…", move |_| ctl(&["power", arg]).map(|_| String::new()));
            }
        }
        // Devices.
        let lr = Rect::new(16, 62, w - 32, 190);
        let texts: Vec<String> = devs
            .iter()
            .map(|d| {
                let st = if d.connected { "Connected" } else if d.paired { "Paired" } else { "" };
                if st.is_empty() { d.name.clone() } else { format!("{}  —  {st}", d.name) }
            })
            .collect();
        let rows: Vec<ListRow> = texts.iter().map(|t| ListRow { text: t, icon: None, enabled: true }).collect();
        let resp = ui.list(lr, &rows, &mut self.list);
        if devs.is_empty() && powered == Some(true) {
            ui.small(lr.x + 10, lr.y + 20, "No devices yet. Click Search for Devices,");
            ui.small(lr.x + 10, lr.y + 33, "with your device in pairing mode.");
        }
        let sel = self.list.selected.and_then(|i| devs.get(i)).cloned();
        let on = powered == Some(true);
        let by = lr.bottom() + 10;
        if ui.button_ex(Rect::new(16, by, 140, 20), "Search for Devices", false, idle && on) {
            self.job(ui.cx, "Searching for devices…", |_| ctl(&["--timeout", "12", "scan", "on"]).map(|_| String::new()).or(Ok(String::new())));
        }
        let (label, connect) = match &sel {
            Some(d) if d.connected => ("Disconnect", false),
            Some(d) if !d.paired => ("Pair", true),
            _ => ("Connect", true),
        };
        let act = resp.activated.is_some() && sel.as_ref().map(|d| !d.connected).unwrap_or(false);
        if ui.button_ex(Rect::new(w - 196, by, 90, 20), label, true, idle && on && sel.is_some()) || (act && idle && on) {
            if let Some(d) = sel.clone() {
                let what = if connect { format!("Connecting to {}…", d.name) } else { format!("Disconnecting {}…", d.name) };
                self.job(ui.cx, &what, move |_| if connect { connect_dev(&d) } else { ctl(&["disconnect", &d.mac]).map(|_| String::new()) });
            }
        }
        if ui.button_ex(Rect::new(w - 100, by, 84, 20), "Forget", false, idle && sel.as_ref().map(|d| d.paired).unwrap_or(false)) {
            if let Some(d) = sel {
                self.list.selected = None;
                self.job(ui.cx, "Forgetting…", move |_| ctl(&["remove", &d.mac]).map(|_| format!("{} was removed.", d.name)));
            }
        }
        let msg = busy.unwrap_or(status);
        for (i, l) in platinum::font::views().wrap(&msg, w - 32).iter().enumerate().take(2) {
            ui.small(16, by + 40 + i as i32 * 12, l);
        }
        if ui.button_ex(Rect::new(w - 100, ui.h - 30, 84, 20), "Refresh", false, idle) {
            self.job(ui.cx, "Refreshing…", |_| Ok(String::new()));
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![crate::apps::file_menu_close_quit(), neoui::std_menus::edit(false, false, true), crate::apps::help_menu("Bluetooth")]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        crate::apps::common_menu(cx, win, id, "Bluetooth", "Pair and connect Bluetooth devices.");
    }
}

fn connect_dev(d: &Dev) -> Result<String, String> {
    connect(d).map(|_| format!("{} is connected.", d.name))
}

// ---- the Control Strip module --------------------------------------------------------------

pub fn strip_menu() -> Vec<MenuItem> {
    let head = |t: &str| MenuItem::new("", t).enabled(false);
    let Some(on) = powered() else { return vec![head("No Bluetooth Adapter"), MenuItem::sep(), MenuItem::new("mb.builtin:panel:bluetooth", "Bluetooth…")] };
    let mut v = vec![head(if on { "Bluetooth: On" } else { "Bluetooth: Off" }), MenuItem::new(if on { "cs.bt:off" } else { "cs.bt:on" }, if on { "Turn Bluetooth Off" } else { "Turn Bluetooth On" })];
    if on {
        let devs: Vec<Dev> = devices().into_iter().filter(|d| d.paired).collect();
        if !devs.is_empty() {
            v.push(MenuItem::sep());
            for d in devs {
                v.push(MenuItem::new(&format!("cs.bt-{}:{}", if d.connected { "off" } else { "on" }, d.mac), &d.name).checked(d.connected));
            }
        }
    }
    v.push(MenuItem::sep());
    v.push(MenuItem::new("mb.builtin:panel:bluetooth", "Bluetooth…"));
    v
}

/// A strip command (`cs.bt…`); runs in the background.
pub fn strip_command(id: &str) -> bool {
    let id = id.to_string();
    if !id.starts_with("cs.bt") {
        return false;
    }
    std::thread::spawn(move || {
        let r = if let Some(a) = id.strip_prefix("cs.bt:") {
            ctl(&["power", a])
        } else if let Some(mac) = id.strip_prefix("cs.bt-on:") {
            ctl(&["connect", mac])
        } else if let Some(mac) = id.strip_prefix("cs.bt-off:") {
            ctl(&["disconnect", mac])
        } else {
            Ok(())
        };
        if let Err(e) = r {
            crate::apps::notify("Bluetooth", "ext-bluetooth", "Bluetooth", &e);
        }
    });
    true
}
