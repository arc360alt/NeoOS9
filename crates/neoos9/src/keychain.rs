//! Keychain: saved passwords. Website and other passwords live in the
//! desktop's Secret Service (GNOME Keyring, KWallet…) over DBus, the same
//! store browsers and other programs use; Wi-Fi passwords come from
//! NetworkManager. The control panel lists them, shows a password when
//! asked, and adds, changes and deletes them.

use neoui::{ListRow, ListState, TextBuf, Ui};
use platinum::{font, icons, Rect};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use zbus::blocking::Connection;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

const DEST: &str = "org.freedesktop.secrets";
const SERVICE: &str = "org.freedesktop.Secret.Service";
const ITEM: &str = "org.freedesktop.Secret.Item";
const DEFAULT: &str = "/org/freedesktop/secrets/aliases/default";

#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub path: String,
    pub label: String,
    pub attrs: HashMap<String, String>,
}

impl Entry {
    /// The account name, from the attributes programs commonly use.
    pub fn account(&self) -> String {
        for k in ["username", "user", "account", "login", "username_value"] {
            if let Some(v) = self.attrs.get(k).filter(|v| !v.is_empty()) {
                return v.clone();
            }
        }
        String::new()
    }
    pub fn site(&self) -> String {
        for k in ["url", "origin_url", "server", "service", "signon_realm"] {
            if let Some(v) = self.attrs.get(k).filter(|v| !v.is_empty()) {
                return v.clone();
            }
        }
        String::new()
    }
}

struct Secrets {
    conn: Connection,
    session: OwnedObjectPath,
}

fn err(e: impl std::fmt::Display) -> String {
    let s = e.to_string();
    if s.contains("ServiceUnknown") || s.contains("was not provided") {
        "No keyring is running (install GNOME Keyring or KWallet).".into()
    } else {
        s
    }
}

impl Secrets {
    fn open() -> Result<Secrets, String> {
        // A keyring that never answers (or one D-Bus can't start) must not
        // leave the panel saying "Opening…" forever.
        let conn = zbus::blocking::connection::Builder::session()
            .map_err(err)?
            .method_timeout(std::time::Duration::from_secs(15))
            .build()
            .map_err(err)?;
        let r = conn
            .call_method(Some(DEST), "/org/freedesktop/secrets", Some(SERVICE), "OpenSession", &("plain", Value::from("")))
            .map_err(|e| {
                if e.to_string().to_lowercase().contains("timed out") {
                    "The keyring didn't answer. Is GNOME Keyring or KWallet working?".to_string()
                } else {
                    err(e)
                }
            })?;
        let (_, session): (OwnedValue, OwnedObjectPath) = r.body().deserialize().map_err(err)?;
        Ok(Secrets { conn, session })
    }

    /// Unlock objects, answering the keyring's own password prompt if it
    /// asks.
    fn unlock(&self, paths: &[OwnedObjectPath]) -> Result<(), String> {
        if paths.is_empty() {
            return Ok(());
        }
        let r = self.conn.call_method(Some(DEST), "/org/freedesktop/secrets", Some(SERVICE), "Unlock", &(paths,)).map_err(err)?;
        let (_, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) = r.body().deserialize().map_err(err)?;
        self.prompt(&prompt)
    }

    fn prompt(&self, prompt: &OwnedObjectPath) -> Result<(), String> {
        if prompt.as_str() == "/" {
            return Ok(());
        }
        let rule = format!("type='signal',interface='org.freedesktop.Secret.Prompt',member='Completed',path='{}'", prompt.as_str());
        let rule = zbus::MatchRule::try_from(rule.as_str()).map_err(err)?;
        let it = zbus::blocking::MessageIterator::for_match_rule(rule, &self.conn, Some(4)).map_err(err)?;
        self.conn.call_method(Some(DEST), prompt.as_str(), Some("org.freedesktop.Secret.Prompt"), "Prompt", &("",)).map_err(err)?;
        for m in it.flatten() {
            if let Ok((dismissed, _)) = m.body().deserialize::<(bool, OwnedValue)>() {
                return if dismissed { Err("The keyring stayed locked.".into()) } else { Ok(()) };
            }
        }
        Err("No answer from the keyring.".into())
    }

    fn search(&self, attrs: &HashMap<&str, &str>) -> Result<Vec<OwnedObjectPath>, String> {
        let r = self.conn.call_method(Some(DEST), "/org/freedesktop/secrets", Some(SERVICE), "SearchItems", &(attrs,)).map_err(err)?;
        let (mut unlocked, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = r.body().deserialize().map_err(err)?;
        if !locked.is_empty() {
            self.unlock(&locked)?;
            unlocked.extend(locked);
        }
        Ok(unlocked)
    }

    fn entry(&self, p: &OwnedObjectPath) -> Option<Entry> {
        let r = self.conn.call_method(Some(DEST), p.as_str(), Some("org.freedesktop.DBus.Properties"), "GetAll", &(ITEM,)).ok()?;
        let props: HashMap<String, OwnedValue> = r.body().deserialize().ok()?;
        let label = props.get("Label").and_then(|v| String::try_from(v.try_clone().ok()?).ok()).unwrap_or_default();
        let attrs = props.get("Attributes").and_then(|v| HashMap::<String, String>::try_from(v.try_clone().ok()?).ok()).unwrap_or_default();
        Some(Entry { path: p.as_str().to_string(), label, attrs })
    }

    fn secret(&self, path: &str) -> Result<String, String> {
        let p = OwnedObjectPath::try_from(path).map_err(err)?;
        self.unlock(std::slice::from_ref(&p))?;
        let r = self.conn.call_method(Some(DEST), path, Some(ITEM), "GetSecret", &(&self.session,)).map_err(err)?;
        let (_, _, value, _): (OwnedObjectPath, Vec<u8>, Vec<u8>, String) = r.body().deserialize().map_err(err)?;
        Ok(String::from_utf8_lossy(&value).to_string())
    }

    fn create(&self, label: &str, attrs: &HashMap<String, String>, secret: &str) -> Result<(), String> {
        let col = OwnedObjectPath::try_from(DEFAULT).map_err(err)?;
        self.unlock(std::slice::from_ref(&col))?;
        let mut props: HashMap<&str, Value> = HashMap::new();
        props.insert("org.freedesktop.Secret.Item.Label", Value::from(label));
        props.insert("org.freedesktop.Secret.Item.Attributes", Value::from(attrs.clone()));
        let sec = (ObjectPath::from(&self.session), Vec::<u8>::new(), secret.as_bytes().to_vec(), "text/plain");
        let r = self.conn.call_method(Some(DEST), DEFAULT, Some("org.freedesktop.Secret.Collection"), "CreateItem", &(props, sec, true)).map_err(err)?;
        let (_, prompt): (OwnedObjectPath, OwnedObjectPath) = r.body().deserialize().map_err(err)?;
        self.prompt(&prompt)
    }

    fn delete(&self, path: &str) -> Result<(), String> {
        let r = self.conn.call_method(Some(DEST), path, Some(ITEM), "Delete", &()).map_err(err)?;
        let prompt: OwnedObjectPath = r.body().deserialize().map_err(err)?;
        self.prompt(&prompt)
    }
}

/// Every saved password (without the passwords themselves).
fn list() -> Result<Vec<Entry>, String> {
    let s = Secrets::open()?;
    let mut v: Vec<Entry> = s.search(&HashMap::new())?.iter().filter_map(|p| s.entry(p)).collect();
    v.sort_by_key(|e| e.label.to_lowercase());
    Ok(v)
}

/// Saved Wi-Fi networks (NetworkManager).
fn wifi_list() -> Vec<String> {
    crate::apps::output("nmcli", &["-t", "-f", "NAME,TYPE", "connection", "show"])
        .lines()
        .filter_map(|l| l.rsplit_once(':'))
        .filter(|(_, t)| *t == "802-11-wireless")
        .map(|(n, _)| n.replace("\\:", ":"))
        .collect()
}

fn wifi_password(name: &str) -> Result<String, String> {
    let o = std::process::Command::new("nmcli").args(["-s", "-g", "802-11-wireless-security.psk", "connection", "show", name]).stdin(std::process::Stdio::null()).output().map_err(err)?;
    let p = String::from_utf8_lossy(&o.stdout).trim().to_string();
    if !o.status.success() {
        return Err(String::from_utf8_lossy(&o.stderr).trim().to_string());
    }
    if p.is_empty() {
        Err("This network has no saved password (or it's kept by another program).".into())
    } else {
        Ok(p)
    }
}

// ---- the control panel ---------------------------------------------------------------

#[derive(Default)]
struct Shared {
    entries: Option<Result<Vec<Entry>, String>>,
    wifi: Vec<String>,
    /// A password fetched for showing: (entry path or Wi-Fi name, password).
    shown: Option<(String, Result<String, String>)>,
    /// A change finished: Err with why it didn't work.
    saved: Option<Result<(), String>>,
    busy: bool,
}

pub struct Panel {
    sh: Arc<Mutex<Shared>>,
    list: ListState,
    wlist: ListState,
    name: TextBuf,
    account: TextBuf,
    site: TextBuf,
    pass: TextBuf,
    /// Editing a new entry rather than the selected one.
    adding: bool,
    loaded_sel: Option<String>,
    waker: Option<neoui::x::Waker>,
    pub tab: usize,
}

impl Default for Panel {
    fn default() -> Panel {
        Panel { sh: Default::default(), list: ListState::default(), wlist: ListState::default(), name: TextBuf::new(""), account: TextBuf::new(""), site: TextBuf::new(""), pass: TextBuf::new(""), adding: false, loaded_sel: None, waker: None, tab: 0 }
    }
}

impl Panel {
    /// Load the lists (off the UI thread).
    fn reload(&mut self) {
        let sh = self.sh.clone();
        let w = self.waker.clone();
        sh.lock().unwrap().busy = true;
        std::thread::spawn(move || {
            let e = list();
            let wifi = wifi_list();
            let mut g = sh.lock().unwrap();
            g.entries = Some(e);
            g.wifi = wifi;
            g.busy = false;
            drop(g);
            if let Some(w) = w {
                w.wake();
            }
        });
    }

    fn bg(&self, f: impl FnOnce(&Arc<Mutex<Shared>>) + Send + 'static) {
        let sh = self.sh.clone();
        let w = self.waker.clone();
        sh.lock().unwrap().busy = true;
        std::thread::spawn(move || {
            f(&sh);
            sh.lock().unwrap().busy = false;
            if let Some(w) = w {
                w.wake();
            }
        });
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        if self.waker.is_none() {
            self.waker = Some(ui.cx.waker(ui.win));
            self.reload();
        }
        if let Some(w) = &self.waker {
            w.clear();
        }
        let (w, h) = (ui.w, ui.h);
        let mut tab = self.tab;
        let pane = ui.tabs(Rect::new(10, 10, w - 20, h - 20), &["Passwords", "Wi-Fi"], &mut tab);
        if tab != self.tab {
            self.tab = tab;
            self.sh.lock().unwrap().shown = None;
        }
        let saved = self.sh.lock().unwrap().saved.take();
        if let Some(r) = saved {
            match r {
                Ok(()) => {
                    self.adding = false;
                    self.loaded_sel = None;
                    self.reload();
                }
                Err(e) => {
                    let win = ui.win;
                    ui.cx.alert(Some(win), "kc", "caution", "The keychain couldn't be changed.", &e, &["OK"]);
                }
            }
        }
        if self.tab == 0 {
            self.passwords(ui, pane);
        } else {
            self.wifi(ui, pane);
        }
    }

    fn passwords(&mut self, ui: &mut Ui, pane: Rect) {
        let (px, py, pw) = (pane.x + 12, pane.y + 12, pane.w - 24);
        let (entries, busy, shown) = {
            let g = self.sh.lock().unwrap();
            (g.entries.clone(), g.busy, g.shown.clone())
        };
        let entries = match entries {
            None => {
                ui.small(px, py + 14, "Opening the keychain…");
                return;
            }
            Some(Err(e)) => {
                for (k, l) in font::views().wrap(&e, pw).iter().enumerate() {
                    ui.small(px, py + 14 + k as i32 * 14, l);
                }
                return;
            }
            Some(Ok(v)) => v,
        };
        let lr = Rect::new(px, py, pw, 130);
        let labels: Vec<String> = entries.iter().map(|e| {
            let a = e.account();
            if a.is_empty() { e.label.clone() } else { format!("{} — {a}", e.label) }
        }).collect();
        let icon = icons::icon("cp-keychain", 16);
        let rows: Vec<ListRow> = labels.iter().map(|l| ListRow { text: l, icon: icon.as_ref(), enabled: true }).collect();
        ui.list(lr, &rows, &mut self.list);
        let sel = self.list.selected.and_then(|i| entries.get(i)).cloned();
        // Fill the fields from the selection when it changes.
        let sel_path = sel.as_ref().map(|e| e.path.clone());
        if sel_path != self.loaded_sel && !self.adding {
            self.loaded_sel = sel_path.clone();
            let e = sel.clone().unwrap_or_default();
            self.name = TextBuf::new(&e.label);
            self.account = TextBuf::new(&e.account());
            self.site = TextBuf::new(&e.site());
            self.pass = TextBuf::new("");
            self.sh.lock().unwrap().shown = None;
        }
        let mut y = lr.bottom() + 12;
        let fx = px + 80;
        let fw = pw - 80;
        ui.label(px, y + 14, "Name:");
        ui.text_field(Rect::new(fx, y, fw, 20), &mut self.name);
        y += 26;
        ui.label(px, y + 14, "Website:");
        ui.text_field(Rect::new(fx, y, fw, 20), &mut self.site);
        y += 26;
        ui.label(px, y + 14, "Account:");
        ui.text_field(Rect::new(fx, y, fw, 20), &mut self.account);
        y += 26;
        ui.label(px, y + 14, "Password:");
        // The stored password shows only when asked for; typing here sets
        // a new one.
        let revealed = match (&shown, &sel_path) {
            (Some((p, Ok(v))), Some(sp)) if p == sp => Some(v.clone()),
            _ => None,
        };
        if let Some(v) = &revealed {
            if self.pass.text.is_empty() {
                self.pass = TextBuf::new(v);
            }
            ui.text_field(Rect::new(fx, y, fw - 90, 20), &mut self.pass);
        } else {
            ui.password_field(Rect::new(fx, y, fw - 90, 20), &mut self.pass);
        }
        let can_show = sel.is_some() && !self.adding && !busy;
        if ui.button_ex(Rect::new(px + pw - 84, y, 84, 20), "Show", false, can_show && revealed.is_none()) {
            let path = sel_path.clone().unwrap_or_default();
            self.bg(move |sh| {
                let r = Secrets::open().and_then(|s| s.secret(&path));
                sh.lock().unwrap().shown = Some((path, r));
            });
        }
        if let Some((_, Err(e))) = &shown {
            ui.small(fx, y + 34, &font::views().truncate(e, fw));
        }
        let by = pane.bottom() - 30;
        if ui.button_ex(Rect::new(px, by, 70, 20), "Add", false, !busy) {
            self.adding = true;
            self.list.selected = None;
            self.loaded_sel = None;
            self.name = TextBuf::new("");
            self.account = TextBuf::new("");
            self.site = TextBuf::new("");
            self.pass = TextBuf::new("");
        }
        if ui.button_ex(Rect::new(px + 78, by, 70, 20), "Delete", false, sel.is_some() && !self.adding && !busy) {
            let path = sel_path.clone().unwrap_or_default();
            self.bg(move |sh| {
                let r = Secrets::open().and_then(|s| s.delete(&path));
                sh.lock().unwrap().saved = Some(r);
            });
            self.list.selected = None;
        }
        if ui.button_ex(Rect::new(px + 156, by, 110, 20), "Copy Password", false, revealed.is_some() || !self.pass.text.is_empty()) {
            let t = if self.pass.text.is_empty() { revealed.clone().unwrap_or_default() } else { self.pass.text.clone() };
            ui.cx.set_secret_clipboard(&t);
        }
        // Save: a new entry, or the selected one changed (a new password
        // only when one was typed).
        let can_save = !busy && !self.name.text.trim().is_empty() && (self.adding && !self.pass.text.is_empty() || sel.is_some());
        if ui.button_ex(Rect::new(px + pw - 80, by, 80, 20), "Save", true, can_save) {
            let label = self.name.text.trim().to_string();
            let mut attrs = sel.as_ref().map(|e| e.attrs.clone()).unwrap_or_default();
            if self.adding {
                attrs.insert("neoos9".into(), "password".into());
            }
            let site = self.site.text.trim().to_string();
            let acct = self.account.text.trim().to_string();
            if !site.is_empty() || attrs.contains_key("url") {
                attrs.insert("url".into(), site);
            }
            if !acct.is_empty() || attrs.contains_key("username") {
                attrs.insert("username".into(), acct);
            }
            let old = (!self.adding).then(|| sel_path.clone()).flatten();
            let typed = self.pass.text.clone();
            let keep = revealed.clone();
            self.bg(move |sh| {
                let r = Secrets::open().and_then(|s| {
                    // The password: what was typed, or else the stored one.
                    let secret = if !typed.is_empty() {
                        typed
                    } else if let Some(k) = keep {
                        k
                    } else if let Some(p) = &old {
                        s.secret(p)?
                    } else {
                        String::new()
                    };
                    if let Some(p) = &old {
                        s.delete(p)?;
                    }
                    s.create(&label, &attrs, &secret)
                });
                sh.lock().unwrap().saved = Some(r);
            });
        }
        if busy {
            ui.small(px + 274, by + 14, "Working…");
        }
    }

    fn wifi(&mut self, ui: &mut Ui, pane: Rect) {
        let (px, py, pw) = (pane.x + 12, pane.y + 12, pane.w - 24);
        let (nets, shown, busy) = {
            let g = self.sh.lock().unwrap();
            (g.wifi.clone(), g.shown.clone(), g.busy)
        };
        if nets.is_empty() {
            ui.small(px, py + 14, if neoui::xdg::which("nmcli").is_some() { "No saved Wi-Fi networks." } else { "Wi-Fi passwords need NetworkManager (nmcli)." });
            return;
        }
        let lr = Rect::new(px, py, pw, pane.h - 110);
        let icon = icons::icon("ext-wifi", 16);
        let rows: Vec<ListRow> = nets.iter().map(|n| ListRow { text: n, icon: icon.as_ref(), enabled: true }).collect();
        ui.list(lr, &rows, &mut self.wlist);
        let sel = self.wlist.selected.and_then(|i| nets.get(i)).cloned();
        let y = lr.bottom() + 14;
        ui.label(px, y + 14, "Password:");
        let revealed = match (&shown, &sel) {
            (Some((n, r)), Some(s)) if n == s => Some(r.clone()),
            _ => None,
        };
        match &revealed {
            Some(Ok(p)) => ui.label_bold(px + 80, y + 14, p),
            Some(Err(e)) => ui.small(px + 80, y + 14, &font::views().truncate(e, pw - 80)),
            None => ui.small(px + 80, y + 14, "••••••••"),
        }
        let by = pane.bottom() - 30;
        if ui.button_ex(Rect::new(px, by, 120, 20), "Show Password", false, sel.is_some() && revealed.is_none() && !busy) {
            let name = sel.clone().unwrap_or_default();
            self.bg(move |sh| {
                let r = wifi_password(&name);
                sh.lock().unwrap().shown = Some((name, r));
            });
        }
        if ui.button_ex(Rect::new(px + 128, by, 110, 20), "Copy Password", false, matches!(revealed, Some(Ok(_)))) {
            if let Some(Ok(p)) = &revealed {
                ui.cx.set_secret_clipboard(p);
            }
        }
    }
}
