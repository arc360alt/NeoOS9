//! The DBus half of the system tray: the freedesktop StatusNotifierItem
//! protocol (KDE's, used by AppIndicator, Electron, Qt and most current
//! applications), with menus from com.canonical.dbusmenu.
//!
//! NeoOS becomes the session's StatusNotifierWatcher (or, if another program
//! already is, a host registered with it). A worker thread keeps the list of
//! items and their icons up to date and pokes the menu bar through X when
//! something changed; the menu bar draws the icons and handles clicks.

use neoui::MenuItem;
use platinum::Image;
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Header;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedValue, Value};

const ITEM: &str = "org.kde.StatusNotifierItem";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const MENU: &str = "com.canonical.dbusmenu";

/// One application's tray item, as the menu bar sees it.
#[derive(Clone, Debug)]
pub struct Item {
    pub key: String,
    pub service: String,
    pub path: String,
    #[allow(dead_code)]
    pub title: String,
    /// The icon at its natural size (the menu bar scales it).
    pub icon: Option<Image>,
    pub menu: Option<String>,
    pub item_is_menu: bool,
    /// "Passive" items are hidden.
    pub status: String,
}

impl Item {
    pub fn visible(&self) -> bool {
        self.status != "Passive"
    }
}

enum Ev {
    Add(String, String),
    Changed(String, String),
    Gone(String, String),
}

pub struct Sni {
    conn: Connection,
    pub items: Arc<Mutex<Vec<Item>>>,
}

/// Split "service/path" (or a bare service) as watchers list items.
fn split_entry(s: &str) -> (String, String) {
    match s.find('/') {
        Some(i) => (s[..i].to_string(), s[i..].to_string()),
        None => (s.to_string(), "/StatusNotifierItem".to_string()),
    }
}

struct Watcher {
    items: Arc<Mutex<Vec<String>>>,
    tx: Mutex<Sender<Ev>>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(&self, service: &str, #[zbus(header)] hdr: Header<'_>, #[zbus(signal_emitter)] em: SignalEmitter<'_>) {
        let sender = hdr.sender().map(|s| s.to_string()).unwrap_or_default();
        // AppIndicator passes an object path; others a bus name.
        let (svc, path) = if service.starts_with('/') { (sender, service.to_string()) } else { (service.to_string(), "/StatusNotifierItem".to_string()) };
        let key = format!("{svc}{path}");
        {
            let mut items = self.items.lock().unwrap();
            if !items.contains(&key) {
                items.push(key.clone());
            }
        }
        let _ = self.tx.lock().unwrap().send(Ev::Add(svc, path));
        let _ = Self::status_notifier_item_registered(&em, &key).await;
    }

    async fn register_status_notifier_host(&self, _service: &str) {}

    #[zbus(property)]
    async fn registered_status_notifier_items(&self) -> Vec<String> {
        self.items.lock().unwrap().clone()
    }

    #[zbus(property)]
    async fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    async fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(em: &SignalEmitter<'_>, service: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(em: &SignalEmitter<'_>, service: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_registered(em: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// Start the watcher and host. `poke` is called (from another thread) when
/// the items change.
pub fn start(poke: impl Fn() + Send + 'static) -> Option<Sni> {
    let conn = match Connection::session() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("neoos9: no DBus session bus, so only XEmbed tray icons will show ({e})");
            return None;
        }
    };
    let (tx, rx) = channel::<Ev>();
    let keys = Arc::new(Mutex::new(vec![]));
    let watcher = Watcher { items: keys.clone(), tx: Mutex::new(tx.clone()) };
    let served = conn.object_server().at("/StatusNotifierWatcher", watcher).unwrap_or(false);
    let own = served && conn.request_name(WATCHER).is_ok();
    let host = format!("org.kde.StatusNotifierHost-{}", std::process::id());
    let _ = conn.request_name(host.as_str());
    if own {
        let _ = conn.emit_signal(None::<&str>, "/StatusNotifierWatcher", WATCHER, "StatusNotifierHostRegistered", &());
    } else {
        // Another desktop's watcher is running: be a host of it.
        eprintln!("neoos9: another StatusNotifierWatcher is running; showing its items");
        let _ = conn.object_server().remove::<Watcher, _>("/StatusNotifierWatcher");
        let _ = conn.call_method(Some(WATCHER), "/StatusNotifierWatcher", Some(WATCHER), "RegisterStatusNotifierHost", &(host.as_str(),));
        if let Ok(m) = conn.call_method(Some(WATCHER), "/StatusNotifierWatcher", Some("org.freedesktop.DBus.Properties"), "Get", &(WATCHER, "RegisteredStatusNotifierItems")) {
            if let Ok(v) = m.body().deserialize::<OwnedValue>() {
                if let Ok(list) = Vec::<String>::try_from(v) {
                    for e in list {
                        let (s, p) = split_entry(&e);
                        let _ = tx.send(Ev::Add(s, p));
                    }
                }
            }
        }
        let c2 = conn.clone();
        let tx2 = tx.clone();
        std::thread::spawn(move || {
            let rule = format!("type='signal',interface='{WATCHER}',member='StatusNotifierItemRegistered'");
            let Ok(it) = MessageIterator::for_match_rule(rule.as_str(), &c2, None) else { return };
            for m in it.flatten() {
                if let Ok(e) = m.body().deserialize::<String>() {
                    let (s, p) = split_entry(&e);
                    let _ = tx2.send(Ev::Add(s, p));
                }
            }
        });
    }
    // Items' own change signals.
    {
        let c2 = conn.clone();
        let tx2 = tx.clone();
        std::thread::spawn(move || {
            let rule = format!("type='signal',interface='{ITEM}'");
            let Ok(it) = MessageIterator::for_match_rule(rule.as_str(), &c2, None) else { return };
            for m in it.flatten() {
                let h = m.header();
                if let (Some(s), Some(p)) = (h.sender(), h.path()) {
                    let _ = tx2.send(Ev::Changed(s.to_string(), p.to_string()));
                }
            }
        });
    }
    // Applications going away.
    {
        let c2 = conn.clone();
        let tx2 = tx.clone();
        std::thread::spawn(move || {
            let rule = "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged'";
            let Ok(it) = MessageIterator::for_match_rule(rule, &c2, None) else { return };
            for m in it.flatten() {
                if let Ok((name, old, new)) = m.body().deserialize::<(String, String, String)>() {
                    if new.is_empty() {
                        let _ = tx2.send(Ev::Gone(name, old));
                    }
                }
            }
        });
    }
    let items = Arc::new(Mutex::new(Vec::<Item>::new()));
    let shared = items.clone();
    let c2 = conn.clone();
    std::thread::spawn(move || {
        // (item, owner's unique name)
        let mut list: Vec<(Item, String)> = vec![];
        while let Ok(ev) = rx.recv() {
            let mut changed = false;
            match ev {
                Ev::Add(svc, path) => {
                    let key = format!("{svc}{path}");
                    if !list.iter().any(|(i, _)| i.key == key) {
                        let owner = if svc.starts_with(':') { svc.clone() } else { name_owner(&c2, &svc).unwrap_or_else(|| svc.clone()) };
                        if let Some(it) = fetch(&c2, &svc, &path) {
                            list.push((it, owner));
                            changed = true;
                        }
                    }
                }
                Ev::Changed(sender, path) => {
                    for (it, owner) in list.iter_mut() {
                        if *owner == sender && it.path == path {
                            if let Some(n) = fetch(&c2, &it.service, &it.path) {
                                *it = n;
                                changed = true;
                            }
                        }
                    }
                }
                Ev::Gone(name, old) => {
                    let before = list.len();
                    list.retain(|(it, owner)| *owner != old && it.service != name);
                    if list.len() != before {
                        changed = true;
                        let live: Vec<String> = list.iter().map(|(i, _)| i.key.clone()).collect();
                        let mut k = keys.lock().unwrap();
                        let gone: Vec<String> = k.iter().filter(|x| !live.contains(x)).cloned().collect();
                        k.retain(|x| live.contains(x));
                        for g in gone {
                            let _ = c2.emit_signal(None::<&str>, "/StatusNotifierWatcher", WATCHER, "StatusNotifierItemUnregistered", &(g.as_str(),));
                        }
                    }
                }
            }
            if changed {
                *shared.lock().unwrap() = list.iter().map(|(i, _)| i.clone()).collect();
                poke();
            }
        }
    });
    Some(Sni { conn, items })
}

fn name_owner(conn: &Connection, name: &str) -> Option<String> {
    let m = conn.call_method(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"), "GetNameOwner", &(name,)).ok()?;
    m.body().deserialize::<String>().ok()
}

fn get_str(p: &HashMap<String, OwnedValue>, k: &str) -> String {
    p.get(k).and_then(|v| String::try_from(v.try_clone().ok()?).ok()).unwrap_or_default()
}

fn get_path(p: &HashMap<String, OwnedValue>, k: &str) -> Option<String> {
    let v = p.get(k)?;
    match &**v {
        Value::ObjectPath(o) => Some(o.to_string()),
        Value::Str(s) => Some(s.to_string()),
        _ => None,
    }
}

fn get_bool(p: &HashMap<String, OwnedValue>, k: &str) -> bool {
    p.get(k).and_then(|v| bool::try_from(&**v).ok()).unwrap_or(false)
}

type Pixmaps = Vec<(i32, i32, Vec<u8>)>;

fn get_pixmaps(p: &HashMap<String, OwnedValue>, k: &str) -> Pixmaps {
    p.get(k).and_then(|v| Pixmaps::try_from(v.try_clone().ok()?).ok()).unwrap_or_default()
}

/// The best of an item's ARGB pixmaps for about 32 pixels.
fn from_pixmaps(px: &Pixmaps) -> Option<Image> {
    let best = px.iter().filter(|(w, h, d)| *w > 0 && *h > 0 && d.len() >= (*w * *h * 4) as usize).min_by_key(|(w, _, _)| if *w >= 32 { *w - 32 } else { (32 - *w) * 4 })?;
    let (w, h, d) = best;
    let mut img = Image::new(*w, *h);
    for (i, c) in d.chunks_exact(4).take((*w * *h) as usize).enumerate() {
        img.px[i] = u32::from_be_bytes([c[0], c[1], c[2], c[3]]);
    }
    Some(img)
}

fn from_name(name: &str, theme_path: &str) -> Option<Image> {
    if name.is_empty() {
        return None;
    }
    if name.starts_with('/') {
        return neoui::xdg::load_icon_file(Path::new(name), 32);
    }
    if !theme_path.is_empty() {
        if let Some(p) = find_in(Path::new(theme_path), name, 0) {
            if let Some(i) = neoui::xdg::load_icon_file(&p, 32) {
                return Some(i);
            }
        }
    }
    neoui::xdg::find_icon(name, 32)
}

fn find_in(dir: &Path, name: &str, depth: u32) -> Option<std::path::PathBuf> {
    if depth > 4 {
        return None;
    }
    for ext in ["png", "svg"] {
        let p = dir.join(format!("{name}.{ext}"));
        if p.is_file() {
            return Some(p);
        }
    }
    let mut subs: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    // Bigger sizes first ("32x32" before "16x16").
    subs.sort_by_key(|p| std::cmp::Reverse(p.file_name().and_then(|n| n.to_str()).and_then(|n| n.split('x').next()?.parse::<i32>().ok()).unwrap_or(0)));
    subs.iter().find_map(|d| find_in(d, name, depth + 1))
}

fn fetch(conn: &Connection, svc: &str, path: &str) -> Option<Item> {
    let m = conn.call_method(Some(svc), path, Some("org.freedesktop.DBus.Properties"), "GetAll", &(ITEM,)).ok()?;
    let p: HashMap<String, OwnedValue> = m.body().deserialize().ok()?;
    let status = get_str(&p, "Status");
    let theme = get_str(&p, "IconThemePath");
    let attention = status == "NeedsAttention";
    let icon = (if attention { from_name(&get_str(&p, "AttentionIconName"), &theme).or_else(|| from_pixmaps(&get_pixmaps(&p, "AttentionIconPixmap"))) } else { None })
        .or_else(|| from_name(&get_str(&p, "IconName"), &theme))
        .or_else(|| from_pixmaps(&get_pixmaps(&p, "IconPixmap")));
    let mut title = get_str(&p, "Title");
    if title.is_empty() {
        title = get_str(&p, "Id");
    }
    Some(Item {
        key: format!("{svc}{path}"),
        service: svc.to_string(),
        path: path.to_string(),
        title,
        icon,
        menu: get_path(&p, "Menu").filter(|m| m != "/"),
        item_is_menu: get_bool(&p, "ItemIsMenu"),
        status: if status.is_empty() { "Active".into() } else { status },
    })
}

/// Run `f` on another thread, giving up after `ms` (a hung application must
/// not freeze the menu bar).
fn with_timeout<T: Send + 'static>(ms: u64, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(Duration::from_millis(ms)).ok()
}

type Layout = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

fn clean_label(s: &str) -> String {
    // "_File" marks a mnemonic; "__" is a real underscore.
    s.replace("__", "\u{0}").replace('_', "").replace('\u{0}', "_")
}

fn to_items(children: &[OwnedValue]) -> Vec<MenuItem> {
    let mut out = vec![];
    for c in children {
        let Ok(v) = c.try_clone() else { continue };
        let Ok((id, props, kids)) = Layout::try_from(v) else { continue };
        if props.contains_key("visible") && !get_bool(&props, "visible") {
            continue;
        }
        if get_str(&props, "type") == "separator" {
            out.push(MenuItem::sep());
            continue;
        }
        let enabled = !props.contains_key("enabled") || get_bool(&props, "enabled");
        let mut it = MenuItem::new(&format!("sni:{id}"), &clean_label(&get_str(&props, "label"))).enabled(enabled);
        let toggle = get_str(&props, "toggle-type");
        if !toggle.is_empty() {
            let on = props.get("toggle-state").and_then(|v| i32::try_from(&**v).ok()).unwrap_or(0) == 1;
            it = it.checked(on);
        }
        let icon_name = get_str(&props, "icon-name");
        let icon = if !icon_name.is_empty() {
            neoui::xdg::find_icon(&icon_name, 16)
        } else {
            props.get("icon-data").and_then(|v| Vec::<u8>::try_from(v.try_clone().ok()?).ok()).and_then(|b| Image::from_png(&b)).map(|i| if i.w != 16 { i.resized(16, 16) } else { i })
        };
        if icon.is_some() {
            it = it.icon(icon);
        }
        if !kids.is_empty() || get_str(&props, "children-display") == "submenu" {
            it = it.sub(to_items(&kids));
        }
        out.push(it);
    }
    // No separators at the ends or doubled.
    let mut clean: Vec<MenuItem> = vec![];
    for it in out {
        let sep = it.label.is_empty() && it.id.is_empty() && it.submenu.is_none();
        if sep && clean.last().map(|l: &MenuItem| l.label.is_empty() && l.id.is_empty() && l.submenu.is_none()).unwrap_or(true) {
            continue;
        }
        clean.push(it);
    }
    while clean.last().map(|l| l.label.is_empty() && l.id.is_empty() && l.submenu.is_none()).unwrap_or(false) {
        clean.pop();
    }
    clean
}

impl Sni {
    pub fn visible(&self) -> Vec<Item> {
        self.items.lock().unwrap().iter().filter(|i| i.visible()).cloned().collect()
    }

    /// Left click. False when the item has no action of its own (show its
    /// menu instead).
    pub fn activate(&self, it: &Item, x: i32, y: i32) -> bool {
        let c = self.conn.clone();
        let (s, p) = (it.service.clone(), it.path.clone());
        with_timeout(600, move || c.call_method(Some(s.as_str()), p.as_str(), Some(ITEM), "Activate", &(x, y)).is_ok()).unwrap_or(true)
    }

    pub fn secondary_activate(&self, it: &Item, x: i32, y: i32) {
        let c = self.conn.clone();
        let (s, p) = (it.service.clone(), it.path.clone());
        std::thread::spawn(move || {
            let _ = c.call_method(Some(s.as_str()), p.as_str(), Some(ITEM), "SecondaryActivate", &(x, y));
        });
    }

    /// Ask the application to show its own menu (items without a dbusmenu).
    pub fn context_menu(&self, it: &Item, x: i32, y: i32) {
        let c = self.conn.clone();
        let (s, p) = (it.service.clone(), it.path.clone());
        std::thread::spawn(move || {
            let _ = c.call_method(Some(s.as_str()), p.as_str(), Some(ITEM), "ContextMenu", &(x, y));
        });
    }

    pub fn scroll(&self, it: &Item, delta: i32) {
        let c = self.conn.clone();
        let (s, p) = (it.service.clone(), it.path.clone());
        std::thread::spawn(move || {
            let _ = c.call_method(Some(s.as_str()), p.as_str(), Some(ITEM), "Scroll", &(delta, "vertical"));
        });
    }

    /// The item's menu as Platinum menu items (empty if it has none).
    pub fn menu(&self, it: &Item) -> Vec<MenuItem> {
        let Some(mp) = it.menu.clone() else { return vec![] };
        let c = self.conn.clone();
        let s = it.service.clone();
        let layout = with_timeout(1500, move || {
            let _ = c.call_method(Some(s.as_str()), mp.as_str(), Some(MENU), "AboutToShow", &(0i32,));
            let m = c.call_method(Some(s.as_str()), mp.as_str(), Some(MENU), "GetLayout", &(0i32, -1i32, Vec::<String>::new())).ok()?;
            m.body().deserialize::<(u32, Layout)>().ok()
        })
        .flatten();
        match layout {
            Some((_, (_, _, kids))) => to_items(&kids),
            None => vec![],
        }
    }

    /// A menu item was chosen.
    pub fn menu_event(&self, it: &Item, id: &str) {
        let (Some(mp), Ok(id)) = (it.menu.clone(), id.trim_start_matches("sni:").parse::<i32>()) else { return };
        let c = self.conn.clone();
        let s = it.service.clone();
        std::thread::spawn(move || {
            let _ = c.call_method(Some(s.as_str()), mp.as_str(), Some(MENU), "Event", &(id, "clicked", Value::I32(0), 0u32));
        });
    }
}
