//! AirPods: battery levels, the listening mode (noise cancellation,
//! transparency, adaptive) and Conversation Awareness, shown in the menu
//! bar or the Control Strip.
//!
//! AirPods speak Apple's accessory protocol (AAP) over an L2CAP channel
//! (PSM 0x1001) once they are connected for sound through BlueZ. The packets
//! here follow the protocol as documented by the LibrePods project
//! (github.com/kavishdevar/librepods): a handshake, a request for
//! notifications, then battery, ear and noise control reports in, control
//! commands out. Spatial audio isn't offered: it's done by Apple's own
//! devices, not the AirPods.

use neoui::MenuItem;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const PSM: u16 = 0x1001;
const HANDSHAKE: &[u8] = &[0x00, 0x00, 0x04, 0x00, 0x01, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
const SET_FEATURES: &[u8] = &[0x04, 0x00, 0x04, 0x00, 0x4D, 0x00, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
const NOTIFICATIONS: &[u8] = &[0x04, 0x00, 0x04, 0x00, 0x0F, 0x00, 0xFF, 0xFF, 0xFF, 0xFF];
/// Prefix of a control command: then its id, value and three zero bytes.
const CONTROL: &[u8] = &[0x04, 0x00, 0x04, 0x00, 0x09, 0x00];
const BATTERY: &[u8] = &[0x04, 0x00, 0x04, 0x00, 0x04, 0x00];
const EARS: &[u8] = &[0x04, 0x00, 0x04, 0x00, 0x06, 0x00];
const ID_NOISE: u8 = 0x0D;
const ID_CONVERSATION: u8 = 0x28;

/// Listening modes, as the AirPods number them.
pub const MODES: &[(u8, &str)] = &[(1, "Off"), (3, "Transparency"), (4, "Adaptive"), (2, "Noise Cancellation")];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Level {
    pub pct: u8,
    pub charging: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Pods {
    pub mac: String,
    pub name: String,
    /// The model's product id (from the device's modalias), 0 if unknown.
    pub product: u16,
    /// Talking AAP (otherwise only connected for sound).
    pub linked: bool,
    pub left: Option<Level>,
    pub right: Option<Level>,
    pub case: Option<Level>,
    /// AirPods Max and other single-battery models.
    pub single: Option<Level>,
    pub mode: Option<u8>,
    pub conversation: Option<bool>,
    /// In the ear: (left, right).
    pub in_ear: (bool, bool),
}

impl Pods {
    pub fn model(&self) -> &'static str {
        match self.product {
            0x2002 | 0x200F | 0x2013 => "AirPods",
            0x2019 | 0x201B => "AirPods 4",
            0x200E => "AirPods Pro",
            0x2014 | 0x2024 => "AirPods Pro 2",
            0x200A | 0x201F => "AirPods Max",
            // A model newer than this table (AirPods Pro 3 and later): go
            // by the name the AirPods give themselves.
            _ => {
                let n = self.name.to_lowercase();
                if n.contains("max") {
                    "AirPods Max"
                } else if n.contains("pro") {
                    "AirPods Pro"
                } else {
                    "AirPods"
                }
            }
        }
    }
    /// Models this table knows that lack a feature; anything newer is
    /// assumed to have everything the latest AirPods Pro have.
    fn known(&self) -> bool {
        matches!(self.product, 0x2002 | 0x200F | 0x2013 | 0x2019 | 0x201B | 0x200E | 0x2014 | 0x2024 | 0x200A | 0x201F)
    }
    /// Noise cancellation (and so the listening modes).
    pub fn has_anc(&self) -> bool {
        !matches!(self.product, 0x2002 | 0x200F | 0x2013 | 0x2019)
    }
    /// Adaptive audio.
    pub fn has_adaptive(&self) -> bool {
        matches!(self.product, 0x2014 | 0x2024 | 0x201B) || !self.known()
    }
    pub fn has_conversation(&self) -> bool {
        matches!(self.product, 0x2014 | 0x2024 | 0x201B) || !self.known()
    }
}

struct Shared {
    pods: Option<Pods>,
    /// The AAP socket, for commands.
    fd: i32,
}

fn shared() -> &'static Mutex<Shared> {
    static S: OnceLock<Mutex<Shared>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(Shared { pods: None, fd: -1 }))
}

/// The connected AirPods, if any.
pub fn current() -> Option<Pods> {
    shared().lock().unwrap().pods.clone()
}

/// Watch for AirPods in the background; `changed` runs when anything about
/// them changes (from that thread).
pub fn start(changed: impl Fn() + Send + Sync + 'static) {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() || !crate::bluetooth::available() {
        return;
    }
    let changed = Arc::new(changed);
    std::thread::spawn(move || loop {
        match find() {
            Some(p) => {
                let mac = p.mac.clone();
                set(Some(p));
                changed();
                session(&mac, &*changed);
                // Still connected for sound but AAP failed or ended: show
                // what we know and try again in a while.
                std::thread::sleep(Duration::from_secs(8));
                if find().map(|q| q.mac) != Some(mac) {
                    set(None);
                    changed();
                }
            }
            None => {
                if shared().lock().unwrap().pods.is_some() {
                    set(None);
                    changed();
                }
                std::thread::sleep(Duration::from_secs(6));
            }
        }
    });
}

fn set(p: Option<Pods>) {
    shared().lock().unwrap().pods = p;
}

fn update(f: impl FnOnce(&mut Pods)) {
    if let Some(p) = shared().lock().unwrap().pods.as_mut() {
        f(p);
    }
}

/// Connected AirPods, by asking BlueZ: an Apple device (vendor 0x004C)
/// offering the AirPods' accessory service.
fn find() -> Option<Pods> {
    let devs = crate::bluetooth::devices();
    for d in devs.into_iter().filter(|d| d.connected) {
        let info = crate::apps::output("bluetoothctl", &["info", &d.mac]);
        let lower = info.to_lowercase();
        let apple = lower.contains("bluetooth:v004c");
        let aap = lower.contains("74ec2172-0bad-4d01-8f77-997b2be0722a");
        if !(apple || aap) || !(aap || lower.contains("airpods")) {
            continue;
        }
        let product = lower.split("bluetooth:v004cp").nth(1).and_then(|r| u16::from_str_radix(r.get(0..4)?, 16).ok()).unwrap_or(0);
        return Some(Pods { mac: d.mac, name: d.name, product, ..Default::default() });
    }
    None
}

#[repr(C)]
struct SockaddrL2 {
    family: u16,
    psm: u16,
    bdaddr: [u8; 6],
    cid: u16,
    addr_type: u8,
}

/// An L2CAP connection to `mac` on the AAP channel.
fn open(mac: &str) -> Option<i32> {
    let mut b = [0u8; 6];
    let parts: Vec<u8> = mac.split(':').filter_map(|h| u8::from_str_radix(h, 16).ok()).collect();
    if parts.len() != 6 {
        return None;
    }
    // BlueZ wants the address bytes backwards.
    for (i, v) in parts.iter().rev().enumerate() {
        b[i] = *v;
    }
    unsafe {
        let fd = libc::socket(31 /* AF_BLUETOOTH */, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0 /* BTPROTO_L2CAP */);
        if fd < 0 {
            return None;
        }
        let addr = SockaddrL2 { family: 31, psm: PSM.to_le(), bdaddr: b, cid: 0, addr_type: 0 };
        if libc::connect(fd, &addr as *const SockaddrL2 as *const libc::sockaddr, std::mem::size_of::<SockaddrL2>() as u32) != 0 {
            libc::close(fd);
            return None;
        }
        // Wake up now and then to notice the AirPods leaving.
        let tv = libc::timeval { tv_sec: 3, tv_usec: 0 };
        libc::setsockopt(fd, libc::SOL_SOCKET, libc::SO_RCVTIMEO, &tv as *const _ as *const libc::c_void, std::mem::size_of::<libc::timeval>() as u32);
        Some(fd)
    }
}

fn send(fd: i32, data: &[u8]) -> bool {
    unsafe { libc::write(fd, data.as_ptr() as *const libc::c_void, data.len()) == data.len() as isize }
}

/// Talk to the AirPods until the link drops.
fn session(mac: &str, changed: &dyn Fn()) {
    let Some(fd) = open(mac) else { return };
    if !(send(fd, HANDSHAKE) && send(fd, SET_FEATURES) && send(fd, NOTIFICATIONS)) {
        unsafe { libc::close(fd) };
        return;
    }
    shared().lock().unwrap().fd = fd;
    update(|p| p.linked = true);
    changed();
    let mut buf = [0u8; 1024];
    let mut quiet = 0;
    loop {
        let n = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
        if n == 0 {
            break;
        }
        if n < 0 {
            let e = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
            if e == libc::EAGAIN || e == libc::EWOULDBLOCK || e == libc::EINTR {
                // Still there? (Gone from BlueZ: stop.)
                quiet += 1;
                if quiet % 10 == 0 && find().map(|p| p.mac) != Some(mac.to_string()) {
                    break;
                }
                continue;
            }
            break;
        }
        quiet = 0;
        if parse(&buf[..n as usize]) {
            changed();
        }
    }
    let mut sh = shared().lock().unwrap();
    sh.fd = -1;
    if let Some(p) = sh.pods.as_mut() {
        p.linked = false;
    }
    drop(sh);
    unsafe { libc::close(fd) };
    changed();
}

/// Take in a packet from the AirPods; true if something changed.
fn parse(p: &[u8]) -> bool {
    if let Some(rest) = p.strip_prefix(BATTERY) {
        let n = *rest.first().unwrap_or(&0) as usize;
        let mut levels = vec![];
        for k in 0..n {
            let Some(c) = rest.get(1 + k * 5..1 + k * 5 + 5) else { break };
            // Status 4: that part isn't connected.
            let lv = (c[3] != 4 && c[2] <= 100).then_some(Level { pct: c[2], charging: c[3] == 1 });
            levels.push((c[0], lv));
        }
        update(|pods| {
            for (kind, lv) in levels {
                match kind {
                    0x01 => pods.single = lv,
                    0x02 => pods.right = lv,
                    0x04 => pods.left = lv,
                    0x08 => pods.case = lv,
                    _ => {}
                }
            }
        });
        return true;
    }
    if let Some(rest) = p.strip_prefix(CONTROL) {
        let (Some(&id), Some(&v)) = (rest.first(), rest.get(1)) else { return false };
        match id {
            ID_NOISE if (1..=4).contains(&v) => update(|pods| pods.mode = Some(v)),
            ID_CONVERSATION if v == 1 || v == 2 => update(|pods| pods.conversation = Some(v == 1)),
            _ => return false,
        }
        return true;
    }
    if let Some(rest) = p.strip_prefix(EARS) {
        if rest.len() >= 2 {
            update(|pods| pods.in_ear = (rest[0] == 0, rest[1] == 0));
            return true;
        }
    }
    false
}

fn control(id: u8, v: u8) -> bool {
    let fd = shared().lock().unwrap().fd;
    if fd < 0 {
        return false;
    }
    let mut pkt = CONTROL.to_vec();
    pkt.extend_from_slice(&[id, v, 0, 0, 0]);
    send(fd, &pkt)
}

fn level_text(l: &Level) -> String {
    format!("{}%{}", l.pct, if l.charging { " (charging)" } else { "" })
}

/// The AirPods menu (the Control Strip module and the menu bar icon).
pub fn menu() -> Vec<MenuItem> {
    let head = |t: &str| MenuItem::new("", t).enabled(false);
    let Some(p) = current() else {
        return vec![head("No AirPods Connected"), MenuItem::sep(), MenuItem::new("mb.builtin:panel:bluetooth", "Bluetooth…")];
    };
    let mut v = vec![head(&p.name)];
    let mut parts = vec![];
    if let Some(l) = &p.single {
        parts.push(format!("Battery {}", level_text(l)));
    }
    if let Some(l) = &p.left {
        parts.push(format!("Left {}", level_text(l)));
    }
    if let Some(l) = &p.right {
        parts.push(format!("Right {}", level_text(l)));
    }
    for t in parts {
        v.push(head(&format!("    {t}")));
    }
    if let Some(l) = &p.case {
        v.push(head(&format!("    Case {}", level_text(l))));
    }
    if !p.linked {
        v.push(head("    (Connecting to the AirPods' controls…)"));
    }
    if p.has_anc() {
        v.push(MenuItem::sep());
        v.push(head("Listening Mode"));
        for &(m, label) in MODES {
            if m == 4 && !p.has_adaptive() {
                continue;
            }
            v.push(MenuItem::new(&format!("ap.mode:{m}"), label).checked(p.mode == Some(m)).enabled(p.linked));
        }
    }
    if p.has_conversation() {
        v.push(MenuItem::sep());
        v.push(head("Conversation Awareness"));
        v.push(MenuItem::new("ap.ca:0", "Off").checked(p.conversation == Some(false)).enabled(p.linked));
        v.push(MenuItem::new("ap.ca:1", "On").checked(p.conversation == Some(true)).enabled(p.linked));
    }
    v.push(MenuItem::sep());
    v.push(MenuItem::new(&format!("ap.disconnect:{}", p.mac), &format!("Disconnect {}", p.model())));
    v.push(MenuItem::new("mb.builtin:panel:bluetooth", "Bluetooth…"));
    v
}

/// Carry out an AirPods menu command; false when it isn't one.
pub fn command(id: &str) -> bool {
    if let Some(m) = id.strip_prefix("ap.mode:").and_then(|m| m.parse::<u8>().ok()) {
        if control(ID_NOISE, m) {
            update(|p| p.mode = Some(m));
        }
    } else if let Some(v) = id.strip_prefix("ap.ca:") {
        let on = v == "1";
        if control(ID_CONVERSATION, if on { 1 } else { 2 }) {
            update(|p| p.conversation = Some(on));
        }
    } else if let Some(mac) = id.strip_prefix("ap.disconnect:") {
        let mac = mac.to_string();
        std::thread::spawn(move || {
            let _ = crate::bluetooth::ctl(&["disconnect", &mac]);
        });
    } else {
        return false;
    }
    true
}

/// The AirPods icon, drawn at 16 pixels: two white earbuds, stems down.
pub fn draw_icon(c: &mut platinum::Canvas, x: i32, y: i32) {
    use platinum::{BLACK, WHITE};
    for (bx, stem) in [(x + 1, x + 2), (x + 9, x + 11)] {
        // The bud, rounded.
        c.fill(platinum::Rect::new(bx + 1, y + 2, 4, 5), WHITE);
        c.hline(bx + 1, bx + 4, y + 1, BLACK);
        c.hline(bx + 1, bx + 4, y + 7, BLACK);
        c.vline(bx, y + 2, y + 6, BLACK);
        c.vline(bx + 5, y + 2, y + 6, BLACK);
        // The stem, toward the outside.
        c.fill(platinum::Rect::new(stem + 1, y + 7, 1, 7), WHITE);
        c.vline(stem, y + 7, y + 14, BLACK);
        c.vline(stem + 2, y + 7, y + 14, BLACK);
        c.put(stem + 1, y + 14, BLACK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets() {
        set(Some(Pods { mac: "AA:BB:CC:DD:EE:FF".into(), product: 0x2014, ..Default::default() }));
        // Battery: right 90 charging, left 85, case 40, then a disconnected part.
        let b = [0x04, 0x00, 0x04, 0x00, 0x04, 0x00, 0x04, 0x02, 0x01, 90, 0x01, 0x01, 0x04, 0x01, 85, 0x02, 0x01, 0x08, 0x01, 40, 0x02, 0x01, 0x01, 0x01, 0, 0x04, 0x01];
        assert!(parse(&b));
        let p = current().unwrap();
        assert_eq!(p.right, Some(Level { pct: 90, charging: true }));
        assert_eq!(p.left, Some(Level { pct: 85, charging: false }));
        assert_eq!(p.case, Some(Level { pct: 40, charging: false }));
        assert_eq!(p.single, None);
        // Noise control: transparency; conversation awareness off.
        assert!(parse(&[0x04, 0x00, 0x04, 0x00, 0x09, 0x00, 0x0D, 0x03, 0, 0, 0]));
        assert!(parse(&[0x04, 0x00, 0x04, 0x00, 0x09, 0x00, 0x28, 0x02, 0, 0, 0]));
        let p = current().unwrap();
        assert_eq!(p.mode, Some(3));
        assert_eq!(p.conversation, Some(false));
        assert!(!parse(&[0x04, 0x00, 0x04, 0x00, 0x09, 0x00, 0x0D, 0x09, 0, 0, 0]));
        let m = menu();
        assert!(m.iter().any(|i| i.id == "ap.mode:3" && i.checked));
        assert!(m.iter().any(|i| i.id == "ap.mode:4"));
        assert_eq!(p.model(), "AirPods Pro 2");
    }
}
