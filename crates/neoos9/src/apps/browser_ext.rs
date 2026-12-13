//! Voyager's half of the extension platform: it routes messages between an
//! extension's background (in the `--exthost` helper), its menus, options
//! pages and content scripts (in the window helpers), and answers the
//! chrome.* calls that need the browser: tabs, windows, storage, script
//! injection, blocking rules and the toolbar button.
//!
//! Each helper is a "proc": a window's helper is its window id, the host
//! is HOST and menus are numbered from POPUP0. Messages are JSON objects;
//! `w` says which side of a page they're for ("p" the extension's own page,
//! "c" its content-script world, "*" both).

use super::*;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::process::{Child, ChildStdin};

pub const HOST: u32 = 1;
const POPUP0: u32 = 100;

#[derive(Clone)]
struct Ep {
    proc: u32,
    w: String,
}

struct Pending {
    to: Ep,
    ext: String,
    id: Value,
    left: usize,
}

#[derive(Clone, Default)]
pub struct ActionState {
    pub badge: String,
    pub color: Option<Color>,
    pub title: Option<String>,
    pub popup: Option<String>,
    pub icon: Option<String>,
}

#[derive(Default)]
pub struct ExtRt {
    host: Option<(Child, ChildStdin)>,
    pub queue: Arc<Mutex<Vec<(u32, String)>>>,
    popups: HashMap<u32, ChildStdin>,
    next_popup: u32,
    pending: HashMap<String, Pending>,
    ports: HashMap<String, (Ep, Ep)>,
    session: HashMap<String, serde_json::Map<String, Value>>,
    pub action: HashMap<String, ActionState>,
    pub last_active: Option<WinId>,
    started: HashSet<String>,
    /// Messages for backgrounds that haven't loaded yet.
    held: HashMap<String, Vec<Value>>,
    seq: u64,
}

fn ext_data(id: &str) -> PathBuf {
    web_dir().join("extdata").join(id)
}

fn read_json(p: &std::path::Path) -> Option<Value> {
    std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok())
}

fn write_json(p: &std::path::Path, v: &Value) {
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, v.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, p);
    }
}

pub fn manifest(id: &str) -> Option<Value> {
    read_json(&ext_dir().join(id).join("manifest.json"))
}

/// Enabled extensions' ids.
pub fn enabled_ids() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(ext_dir())
        .map(|rd| rd.flatten().filter(|e| !e.path().join(".disabled").exists() && e.path().join("manifest.json").is_file()).map(|e| e.file_name().to_string_lossy().to_string()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// "*://*.example.com/*" style match patterns.
fn pattern_match(pat: &str, url: &str) -> bool {
    if pat == "<all_urls>" {
        return url.starts_with("http") || url.starts_with("file:");
    }
    let mut re = String::from("^");
    for ch in pat.chars() {
        match ch {
            '*' => re.push_str(".*"),
            c => re.push_str(&regex_escape(c)),
        }
    }
    re.push('$');
    simple_match(&re, url)
}

fn regex_escape(c: char) -> String {
    if ".+?()[]{}|^$\\".contains(c) {
        format!("\\{c}")
    } else {
        c.to_string()
    }
}

/// A tiny matcher for "^literal.*literal$" patterns.
fn simple_match(re: &str, s: &str) -> bool {
    let body = re.trim_start_matches('^').trim_end_matches('$');
    let parts: Vec<String> = body.split(".*").map(|p| p.replace('\\', "")).collect();
    let mut pos = 0;
    for (i, p) in parts.iter().enumerate() {
        if i == 0 {
            if !s.starts_with(p.as_str()) {
                return false;
            }
            pos = p.len();
        } else if i == parts.len() - 1 {
            return s.len() >= pos + p.len() && s.ends_with(p.as_str());
        } else if let Some(f) = s[pos..].find(p.as_str()) {
            pos += f + p.len();
        } else {
            return false;
        }
    }
    parts.len() > 1 || pos == s.len()
}

fn css_color(v: &Value) -> Option<Color> {
    if let Some(a) = v.as_array() {
        let n: Vec<u8> = a.iter().filter_map(|x| x.as_u64().map(|x| x.min(255) as u8)).collect();
        if n.len() >= 3 {
            return Some(rgb(n[0], n[1], n[2]));
        }
    }
    let s = v.as_str()?.trim_start_matches('#');
    let h = |i: usize, l: usize| u8::from_str_radix(&s[i..i + l], 16).ok();
    match s.len() {
        6 | 8 => Some(rgb(h(0, 2)?, h(2, 2)?, h(4, 2)?)),
        3 => Some(rgb(h(0, 1)? * 17, h(1, 1)? * 17, h(2, 1)? * 17)),
        _ => Some(rgb(0xD9, 0x30, 0x25)),
    }
}

impl ExtRt {
    pub fn new() -> ExtRt {
        // Session rules end with the browser.
        for id in enabled_ids() {
            let _ = std::fs::remove_file(ext_data(&id).join("dnr-session.json"));
        }
        ExtRt { next_popup: POPUP0, ..Default::default() }
    }

    fn rid(&mut self) -> String {
        self.seq += 1;
        format!("r{}", self.seq)
    }

    pub fn host_running(&self) -> bool {
        self.host.is_some()
    }

    /// Start (or restart) the background host.
    pub fn start_host(&mut self, waker: Option<neoui::Waker>) {
        self.stop_host();
        if enabled_ids().is_empty() {
            return;
        }
        let Some(h) = helper() else { return };
        let child = Command::new(h).arg("--exthost").env("GDK_BACKEND", "x11").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
        let Ok(mut c) = child else { return };
        let (Some(i), Some(o)) = (c.stdin.take(), c.stdout.take()) else { return };
        let q = self.queue.clone();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(o).lines() {
                let Ok(l) = line else { break };
                if !l.starts_with("ext ") {
                    if std::env::var_os("NEOOS9_DEBUG").is_some() {
                        eprintln!("[exthost] {l}");
                    }
                    continue;
                }
                q.lock().unwrap().push((HOST, l));
                if let Some(w) = &waker {
                    w.wake();
                }
            }
        });
        self.host = Some((c, i));
        self.started.clear();
        self.held.clear();
    }

    /// Close extension menus (a click elsewhere in the browser).
    pub fn close_popups(&mut self) {
        for i in self.popups.values_mut() {
            let _ = writeln!(i, "quit");
            let _ = i.flush();
        }
    }

    pub fn stop_host(&mut self) {
        if let Some((mut c, mut i)) = self.host.take() {
            let _ = writeln!(i, "quit");
            let _ = i.flush();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(300));
                let _ = c.kill();
                let _ = c.wait();
            });
        }
        // Their ports and waiting calls are gone too.
        self.ports.retain(|_, (a, b)| a.proc != HOST && b.proc != HOST);
    }

    /// A menu helper: its stdout goes to the queue (and window news to
    /// `shared`); returns its proc number.
    pub fn add_popup(&mut self, mut c: Child, shared: Arc<Mutex<Shared>>, waker: neoui::Waker) -> u32 {
        let n = self.next_popup;
        self.next_popup += 1;
        if let Some(i) = c.stdin.take() {
            self.popups.insert(n, i);
        }
        let q = self.queue.clone();
        if let Some(out) = c.stdout.take() {
            std::thread::spawn(move || {
                for line in std::io::BufReader::new(out).lines() {
                    let Ok(l) = line else { break };
                    if l.starts_with("newwin ") {
                        shared.lock().unwrap().lines.push(l);
                    } else if l.starts_with("ext ") {
                        q.lock().unwrap().push((n, l));
                    }
                    waker.wake();
                }
                let _ = c.wait();
                q.lock().unwrap().push((n, "gone".into()));
                waker.wake();
            });
        }
        n
    }
}

impl Browser {
    fn ext_send(&mut self, proc: u32, m: &Value) {
        if proc == HOST {
            let e = m["ext"].as_str().unwrap_or("");
            if !e.is_empty() && !self.ext.started.contains(e) {
                let has_bg = manifest(e).map(|m| m["background"].is_object()).unwrap_or(false);
                if has_bg && self.ext.host.is_some() {
                    let h = self.ext.held.entry(e.to_string()).or_default();
                    if h.len() < 2000 {
                        h.push(m.clone());
                    }
                }
                if has_bg || m["k"].as_str() != Some("dnrcompile") {
                    return;
                }
            }
        }
        let line = format!("ext {m}");
        if std::env::var_os("NEOOS9_DEBUG").is_some() {
            eprintln!("-> {proc} {}", line.chars().take(220).collect::<String>());
        }
        if proc == HOST {
            if let Some((_, i)) = self.ext.host.as_mut() {
                let _ = writeln!(i, "{line}");
                let _ = i.flush();
            }
        } else if proc >= POPUP0 && proc < POPUP0 + 1_000_000 && self.ext.popups.contains_key(&proc) {
            if let Some(i) = self.ext.popups.get_mut(&proc) {
                let _ = writeln!(i, "{line}");
                let _ = i.flush();
            }
        } else {
            self.send(proc, &line);
        }
    }

    fn ret(&mut self, to: &Ep, ext: &str, id: &Value, r: Result<Value, String>) {
        let m = match r {
            Ok(v) => json!({"k": "ret", "ext": ext, "w": to.w, "id": id, "val": v}),
            Err(e) => json!({"k": "ret", "ext": ext, "w": to.w, "id": id, "err": e}),
        };
        self.ext_send(to.proc, &m);
    }

    pub fn tab_info(&self, win: WinId) -> Value {
        let Some(p) = self.idx(win).map(|i| &self.pages[i]) else { return Value::Null };
        json!({
            "id": win, "index": 0, "windowId": win, "active": true, "highlighted": true, "selected": true,
            "pinned": false, "audible": false, "discarded": false, "autoDiscardable": true, "incognito": false,
            "mutedInfo": {"muted": false}, "url": p.url.text, "title": if p.title.is_empty() { p.url.text.clone() } else { p.title.clone() },
            "status": if p.loading { "loading" } else { "complete" }, "favIconUrl": "",
            "width": p.sock_rect.w, "height": p.sock_rect.h, "groupId": -1, "openerTabId": Value::Null,
        })
    }

    fn window_info(&self, win: WinId, populate: bool) -> Value {
        let mut w = json!({"id": win, "focused": self.ext.last_active == Some(win), "type": "normal", "state": "normal", "incognito": false, "alwaysOnTop": false, "top": 0, "left": 0});
        if populate {
            w["tabs"] = json!([self.tab_info(win)]);
        }
        w
    }

    fn active_tab(&self) -> Option<WinId> {
        self.ext.last_active.filter(|w| self.idx(*w).is_some()).or_else(|| self.pages.first().map(|p| p.win))
    }

    /// Extension pages (menus, options) open in this browser, for messages.
    fn ext_page_procs(&self, ext: &str) -> Vec<u32> {
        let pre = format!("chrome-extension://{ext}/");
        let mut v: Vec<u32> = self.pages.iter().filter(|p| p.url.text.starts_with(&pre)).map(|p| p.win).collect();
        v.extend(self.ext.popups.keys().copied());
        v
    }

    /// An event for every extension's background and pages.
    pub fn ext_event(&mut self, ev: &str, args: Value) {
        if !self.ext.host_running() {
            return;
        }
        for id in enabled_ids() {
            let m = json!({"k": "ev", "ext": id, "w": "p", "ev": ev, "args": args});
            self.ext_send(HOST, &m);
            for p in self.ext_page_procs(&id) {
                self.ext_send(p, &m);
            }
        }
    }

    pub fn ext_tab_closed(&mut self, win: WinId) {
        let gone: Vec<String> = self.ext.ports.iter().filter(|(_, (a, b))| a.proc == win || b.proc == win).map(|(k, _)| k.clone()).collect();
        for k in gone {
            if let Some((a, b)) = self.ext.ports.remove(&k) {
                let other = if a.proc == win { b } else { a };
                for id in enabled_ids() {
                    self.ext_send(other.proc, &json!({"k": "portclose", "ext": id, "w": other.w, "port": k}));
                }
            }
        }
        self.ext_event("tabs.onRemoved", json!([win, {"windowId": win, "isWindowClosing": true}]));
        self.ext_event("windows.onRemoved", json!([win]));
    }

    /// Handle the queue from the host and the menus.
    pub fn ext_pump(&mut self, cx: &mut Cx) {
        let items = std::mem::take(&mut *self.ext.queue.lock().unwrap());
        for (proc, line) in items {
            if line == "gone" {
                self.ext.popups.remove(&proc);
                continue;
            }
            if let Some(j) = line.strip_prefix("ext ").and_then(|t| serde_json::from_str::<Value>(t).ok()) {
                self.ext_msg(cx, proc, j);
            }
        }
    }

    fn sender(&self, from: u32, m: &Value) -> Value {
        let ext = m["ext"].as_str().unwrap_or("");
        let url = m["url"].as_str().unwrap_or("");
        let origin = url.split('/').take(3).collect::<Vec<_>>().join("/");
        let mut s = json!({"id": ext, "url": url, "origin": origin, "frameId": 0, "documentId": "0", "documentLifecycle": "active"});
        if self.idx(from).is_some() {
            s["tab"] = self.tab_info(from);
        }
        s
    }

    /// One message from a helper.
    pub fn ext_msg(&mut self, cx: &mut Cx, from: u32, m: Value) {
        if std::env::var_os("NEOOS9_DEBUG").is_some() {
            eprintln!("<- {from} {}", m.to_string().chars().take(220).collect::<String>());
        }
        let k = m["k"].as_str().unwrap_or("").to_string();
        let ext = m["ext"].as_str().unwrap_or("").to_string();
        let w = m["w"].as_str().unwrap_or("p").to_string();
        let me = Ep { proc: from, w: w.clone() };
        match k.as_str() {
            "call" => {
                let id = m["id"].clone();
                let api = m["api"].as_str().unwrap_or("").to_string();
                let args = m["args"].as_array().cloned().unwrap_or_default();
                let r = self.ext_call(cx, from, &me, &ext, &api, &args, &m);
                if let Some(r) = r {
                    self.ret(&me, &ext, &id, r);
                }
            }
            "reply" => {
                let rid = m["rid"].as_str().unwrap_or("").to_string();
                let none = m["none"].as_bool().unwrap_or(false);
                let done = match self.ext.pending.get_mut(&rid) {
                    Some(p) if none => {
                        p.left = p.left.saturating_sub(1);
                        p.left == 0
                    }
                    Some(_) => true,
                    None => false,
                };
                if done {
                    if let Some(p) = self.ext.pending.remove(&rid) {
                        let v = if none { Value::Null } else { m["val"].clone() };
                        self.ret(&p.to.clone(), &p.ext, &p.id, Ok(v));
                    }
                }
            }
            "execret" => {
                let rid = m["rid"].as_str().unwrap_or("").to_string();
                if let Some(p) = self.ext.pending.remove(&rid) {
                    let r = match m.get("err") {
                        Some(Value::String(e)) => Err(e.clone()),
                        _ => Ok(json!([{"frameId": 0, "documentId": "0", "result": m["val"]}])),
                    };
                    // MV2 tabs.executeScript answers with the bare results.
                    let r = if p.left == 2 { r.map(|v| json!([v[0]["result"]])) } else { r };
                    self.ret(&p.to.clone(), &p.ext, &p.id, r);
                }
            }
            "portmsg" | "portclose" => {
                let port = m["port"].as_str().unwrap_or("").to_string();
                let Some((a, b)) = self.ext.ports.get(&port).cloned() else { return };
                let other = if a.proc == from && a.w == w { b } else { a };
                let mut f = json!({"k": k, "ext": ext, "w": other.w, "port": port});
                if k == "portmsg" {
                    f["msg"] = m["msg"].clone();
                } else {
                    self.ext.ports.remove(&port);
                }
                self.ext_send(other.proc, &f);
            }
            "dnrready" => {
                for p in self.pages.iter().map(|p| p.win).collect::<Vec<_>>() {
                    self.ext_send(p, &json!({"k": "dnrload", "ext": ext}));
                }
            }
            "bgready" => {
                if !self.ext.started.insert(ext.clone()) {
                    return;
                }
                for h in self.ext.held.remove(&ext).unwrap_or_default() {
                    self.ext_send(HOST, &h);
                }
                let ver = manifest(&ext).and_then(|m| m["version"].as_str().map(String::from)).unwrap_or_default();
                let vf = ext_data(&ext).join("installed-version");
                let old = std::fs::read_to_string(&vf).ok();
                let m = if old.as_deref() != Some(ver.as_str()) {
                    let _ = std::fs::create_dir_all(ext_data(&ext));
                    let _ = std::fs::write(&vf, &ver);
                    let mut d = json!({"reason": if old.is_none() { "install" } else { "update" }});
                    if let Some(o) = old {
                        d["previousVersion"] = json!(o);
                    }
                    json!({"k": "ev", "ext": ext, "w": "p", "ev": "runtime.onInstalled", "args": [d]})
                } else {
                    json!({"k": "ev", "ext": ext, "w": "p", "ev": "runtime.onStartup", "args": []})
                };
                self.ext_send(HOST, &m);
            }
            _ => {}
        }
    }

    fn storage(&mut self, ext: &str, area: &str, op: &str, args: &[Value]) -> Result<Value, String> {
        let file = ext_data(ext).join(format!("storage-{area}.json"));
        let mut data: serde_json::Map<String, Value> = if area == "session" {
            self.ext.session.get(ext).cloned().unwrap_or_default()
        } else {
            read_json(&file).and_then(|v| v.as_object().cloned()).unwrap_or_default()
        };
        let a0 = args.first().cloned().unwrap_or(Value::Null);
        let mut changes = serde_json::Map::new();
        let out = match op {
            "get" => {
                let mut r = serde_json::Map::new();
                match &a0 {
                    Value::Null => r = data.clone(),
                    Value::String(k) => {
                        if let Some(v) = data.get(k) {
                            r.insert(k.clone(), v.clone());
                        }
                    }
                    Value::Array(ks) => {
                        for k in ks.iter().filter_map(|k| k.as_str()) {
                            if let Some(v) = data.get(k) {
                                r.insert(k.into(), v.clone());
                            }
                        }
                    }
                    Value::Object(d) => {
                        for (k, def) in d {
                            r.insert(k.clone(), data.get(k).cloned().unwrap_or_else(|| def.clone()));
                        }
                    }
                    _ => {}
                }
                return Ok(Value::Object(r));
            }
            "getKeys" => return Ok(json!(data.keys().collect::<Vec<_>>())),
            "getBytesInUse" => return Ok(json!(Value::Object(data).to_string().len())),
            "set" => {
                if let Value::Object(items) = a0 {
                    for (k, v) in items {
                        let mut ch = json!({"newValue": v});
                        if let Some(o) = data.insert(k.clone(), v) {
                            ch["oldValue"] = o;
                        }
                        changes.insert(k, ch);
                    }
                }
                Value::Null
            }
            "remove" => {
                let keys: Vec<String> = match a0 {
                    Value::String(s) => vec![s],
                    Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
                    _ => vec![],
                };
                for k in keys {
                    if let Some(o) = data.remove(&k) {
                        changes.insert(k, json!({"oldValue": o}));
                    }
                }
                Value::Null
            }
            "clear" => {
                for (k, o) in std::mem::take(&mut data) {
                    changes.insert(k, json!({"oldValue": o}));
                }
                Value::Null
            }
            _ => return Err(format!("storage.{area}.{op} isn't supported")),
        };
        if area == "session" {
            self.ext.session.insert(ext.into(), data);
        } else if area != "managed" {
            write_json(&file, &Value::Object(data));
        }
        if !changes.is_empty() {
            let m = json!({"k": "ev", "ext": ext, "w": "*", "ev": "storage.onChanged", "args": [Value::Object(changes), area]});
            self.ext_send(HOST, &m);
            for p in self.pages.iter().map(|p| p.win).collect::<Vec<_>>() {
                self.ext_send(p, &m);
            }
            for p in self.ext.popups.keys().copied().collect::<Vec<_>>() {
                self.ext_send(p, &m);
            }
        }
        Ok(out)
    }

    fn ext_file(ext: &str, f: &str) -> Option<String> {
        std::fs::read_to_string(ext_dir().join(ext).join(f.trim_start_matches('/'))).ok()
    }

    /// Run code in a tab and answer the call when it's done (MV2 flag:
    /// bare results).
    fn exec_in(&mut self, tab: Option<WinId>, to: &Ep, ext: &str, id: &Value, code: String, world: &str, mv2: bool) -> Option<Result<Value, String>> {
        let Some(tab) = tab.filter(|t| self.idx(*t).is_some()) else { return Some(Err("No tab with that id.".into())) };
        let rid = self.ext.rid();
        self.ext.pending.insert(rid.clone(), Pending { to: to.clone(), ext: ext.into(), id: id.clone(), left: if mv2 { 2 } else { 1 } });
        self.ext_send(tab, &json!({"k": "exec", "ext": ext, "rid": rid, "code": code, "world": world}));
        None
    }

    fn resolve_url(ext: &str, u: &str) -> String {
        if u.contains("://") || u.starts_with("about:") || u.starts_with("data:") {
            u.to_string()
        } else {
            format!("chrome-extension://{ext}/{}", u.trim_start_matches('/'))
        }
    }

    fn tab_arg(&self, from: u32, v: &Value) -> Option<WinId> {
        match v.as_u64() {
            Some(n) => Some(n as WinId),
            None => self.idx(from).map(|_| from).or_else(|| self.active_tab()),
        }
    }

    /// A chrome.* call; None when the answer comes later.
    #[allow(clippy::too_many_arguments)]
    fn ext_call(&mut self, cx: &mut Cx, from: u32, me: &Ep, ext: &str, api: &str, a: &[Value], m: &Value) -> Option<Result<Value, String>> {
        let a0 = a.first().cloned().unwrap_or(Value::Null);
        let a1 = a.get(1).cloned().unwrap_or(Value::Null);
        let id = m["id"].clone();
        if let Some(rest) = api.strip_prefix("storage.") {
            let (area, op) = rest.split_once('.').unwrap_or((rest, ""));
            return Some(self.storage(ext, area, op, a));
        }
        Some(match api {
            "runtime.sendMessage" => {
                let mut targets: Vec<Ep> = vec![];
                if from != HOST && self.ext.host_running() {
                    targets.push(Ep { proc: HOST, w: "p".into() });
                }
                for p in self.ext_page_procs(ext) {
                    if !(p == from && me.w == "p") {
                        targets.push(Ep { proc: p, w: "p".into() });
                    }
                }
                if targets.is_empty() {
                    return Some(Ok(Value::Null));
                }
                let rid = self.ext.rid();
                let sender = self.sender(from, m);
                self.ext.pending.insert(rid.clone(), Pending { to: me.clone(), ext: ext.into(), id, left: targets.len() });
                for t in targets {
                    self.ext_send(t.proc, &json!({"k": "dispatch", "ext": ext, "w": t.w, "rid": rid, "msg": a0, "sender": sender}));
                }
                return None;
            }
            "tabs.sendMessage" => {
                let Some(tab) = a0.as_u64().map(|t| t as WinId).filter(|t| self.idx(*t).is_some()) else {
                    return Some(Err("Could not establish connection. Receiving end does not exist.".into()));
                };
                let rid = self.ext.rid();
                let sender = self.sender(from, m);
                self.ext.pending.insert(rid.clone(), Pending { to: me.clone(), ext: ext.into(), id, left: 1 });
                self.ext_send(tab, &json!({"k": "dispatch", "ext": ext, "w": "c", "rid": rid, "msg": a1, "sender": sender}));
                return None;
            }
            "runtime.connect" | "tabs.connect" => {
                let port = m["port"].as_str().unwrap_or("").to_string();
                let (target, name) = if api == "tabs.connect" {
                    (a0.as_u64().map(|t| Ep { proc: t as u32, w: "c".into() }), a1["name"].clone())
                } else if from != HOST {
                    (Some(Ep { proc: HOST, w: "p".into() }), a0["name"].clone())
                } else {
                    (None, a0["name"].clone())
                };
                match target {
                    Some(t) => {
                        let sender = self.sender(from, m);
                        self.ext.ports.insert(port.clone(), (me.clone(), t.clone()));
                        self.ext_send(t.proc, &json!({"k": "connect", "ext": ext, "w": t.w, "port": port, "name": name, "sender": sender}));
                    }
                    None => self.ext_send(from, &json!({"k": "portclose", "ext": ext, "w": me.w, "port": port})),
                }
                Ok(Value::Null)
            }
            "tabs.query" => {
                let q = a0;
                let cur = if self.idx(from).is_some() && me.w == "c" { Some(from) } else { self.active_tab() };
                let mut out = vec![];
                for p in self.pages.iter().map(|p| p.win).collect::<Vec<_>>() {
                    if (q["currentWindow"].as_bool() == Some(true) || q["lastFocusedWindow"].as_bool() == Some(true)) && Some(p) != cur {
                        continue;
                    }
                    if let Some(wid) = q["windowId"].as_i64() {
                        if wid >= 0 && wid as u32 != p && !(wid == -2 && Some(p) == cur) {
                            continue;
                        }
                        if wid == -2 && Some(p) != cur {
                            continue;
                        }
                    }
                    let t = self.tab_info(p);
                    let urls: Vec<String> = match &q["url"] {
                        Value::String(s) => vec![s.clone()],
                        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
                        _ => vec![],
                    };
                    if !urls.is_empty() && !urls.iter().any(|u| pattern_match(u, t["url"].as_str().unwrap_or(""))) {
                        continue;
                    }
                    if let Some(st) = q["status"].as_str() {
                        if t["status"].as_str() != Some(st) {
                            continue;
                        }
                    }
                    out.push(t);
                }
                Ok(Value::Array(out))
            }
            "tabs.get" => match a0.as_u64().map(|t| t as WinId).filter(|t| self.idx(*t).is_some()) {
                Some(t) => Ok(self.tab_info(t)),
                None => Err(format!("No tab with id: {a0}.")),
            },
            "tabs.getCurrent" => Ok(if self.idx(from).is_some() { self.tab_info(from) } else { Value::Null }),
            "tabs.create" | "windows.create" => {
                let u = match &a0["url"] {
                    Value::String(s) => s.clone(),
                    Value::Array(a) => a.first().and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    _ => home_page(cx),
                };
                let url = Self::resolve_url(ext, &u);
                self.open(cx, &url);
                let w = self.pages.last().map(|p| p.win).unwrap_or(0);
                Ok(if api == "windows.create" { self.window_info(w, true) } else { self.tab_info(w) })
            }
            "tabs.update" => {
                let (t, props) = if a0.is_object() { (self.tab_arg(from, &Value::Null), a0) } else { (self.tab_arg(from, &a0), a1) };
                let Some(t) = t.filter(|t| self.idx(*t).is_some()) else { return Some(Err("No tab with that id.".into())) };
                if let Some(u) = props["url"].as_str() {
                    let u = Self::resolve_url(ext, u);
                    self.go(t, &u);
                }
                Ok(self.tab_info(t))
            }
            "tabs.remove" => {
                let ids: Vec<u32> = match &a0 {
                    Value::Array(a) => a.iter().filter_map(|x| x.as_u64().map(|x| x as u32)).collect(),
                    v => v.as_u64().map(|x| vec![x as u32]).unwrap_or_default(),
                };
                for t in ids {
                    if self.idx(t).is_some() {
                        self.close_page(cx, t);
                    }
                }
                Ok(Value::Null)
            }
            "tabs.reload" | "tabs.goBack" | "tabs.goForward" => {
                if let Some(t) = self.tab_arg(from, &a0) {
                    self.send(t, match api {
                        "tabs.reload" => "reload",
                        "tabs.goBack" => "back",
                        _ => "forward",
                    });
                }
                Ok(Value::Null)
            }
            "tabs.duplicate" => {
                let Some(t) = self.tab_arg(from, &a0).and_then(|t| self.idx(t)) else { return Some(Err("No tab with that id.".into())) };
                let u = self.pages[t].url.text.clone();
                self.open(cx, &u);
                let w = self.pages.last().map(|p| p.win).unwrap_or(0);
                Ok(self.tab_info(w))
            }
            "tabs.executeScript" | "tabs.insertCSS" | "tabs.removeCSS" => {
                let (t, d) = if a0.is_object() { (self.tab_arg(from, &Value::Null), a0) } else { (self.tab_arg(from, &a0), a1) };
                let src = d["code"].as_str().map(String::from).or_else(|| d["file"].as_str().and_then(|f| Self::ext_file(ext, f))).unwrap_or_default();
                let code = if api == "tabs.executeScript" {
                    format!("return (0, eval)({});", Value::String(src))
                } else {
                    css_code(&src, api == "tabs.removeCSS")
                };
                return self.exec_in(t, me, ext, &id, code, "ISOLATED", api == "tabs.executeScript");
            }
            "scripting.executeScript" => {
                let t = a0["target"]["tabId"].as_u64().map(|t| t as WinId);
                let world = a0["world"].as_str().unwrap_or("ISOLATED").to_string();
                let code = if let Some(f) = a0["func"].as_str().or(a0["function"].as_str()) {
                    format!("return await ({f})(...{});", if a0["args"].is_array() { a0["args"].to_string() } else { "[]".into() })
                } else {
                    let mut c = String::from("let __r;\n");
                    for f in a0["files"].as_array().cloned().unwrap_or_default().iter().filter_map(|f| f.as_str()) {
                        let src = Self::ext_file(ext, f).unwrap_or_default();
                        c += &format!("__r = (0, eval)({});\n", Value::String(format!("{src}\n//# sourceURL=chrome-extension://{ext}/{}", f.trim_start_matches('/'))));
                    }
                    c + "return __r;"
                };
                return self.exec_in(t, me, ext, &id, code, &world, false);
            }
            "scripting.insertCSS" | "scripting.removeCSS" => {
                let t = a0["target"]["tabId"].as_u64().map(|t| t as WinId);
                let mut css = a0["css"].as_str().unwrap_or("").to_string();
                for f in a0["files"].as_array().cloned().unwrap_or_default().iter().filter_map(|f| f.as_str()) {
                    css += &Self::ext_file(ext, f).unwrap_or_default();
                }
                return self.exec_in(t, me, ext, &id, css_code(&css, api == "scripting.removeCSS"), "ISOLATED", false);
            }
            "scripting.registerContentScripts" | "scripting.updateContentScripts" | "scripting.unregisterContentScripts" | "scripting.getRegisteredContentScripts" => {
                let file = ext_data(ext).join("registered.json");
                let mut list: Vec<Value> = read_json(&file).and_then(|v| v.as_array().cloned()).unwrap_or_default();
                let ids_of = |v: &Value| -> Option<Vec<String>> { v["ids"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()) };
                match api {
                    "scripting.getRegisteredContentScripts" => {
                        let ids = ids_of(&a0);
                        return Some(Ok(Value::Array(list.into_iter().filter(|s| ids.as_ref().map(|i| i.iter().any(|x| Some(x.as_str()) == s["id"].as_str())).unwrap_or(true)).collect())));
                    }
                    "scripting.unregisterContentScripts" => match ids_of(&a0) {
                        Some(ids) => list.retain(|s| !ids.iter().any(|x| Some(x.as_str()) == s["id"].as_str())),
                        None => list.clear(),
                    },
                    "scripting.registerContentScripts" => {
                        for s in a0.as_array().cloned().unwrap_or_default() {
                            if list.iter().any(|x| x["id"] == s["id"]) {
                                return Some(Err(format!("Duplicate script ID '{}'", s["id"].as_str().unwrap_or(""))));
                            }
                            list.push(s);
                        }
                    }
                    _ => {
                        for s in a0.as_array().cloned().unwrap_or_default() {
                            if let Some(x) = list.iter_mut().find(|x| x["id"] == s["id"]) {
                                if let (Some(o), Some(n)) = (x.as_object_mut(), s.as_object()) {
                                    for (k, v) in n {
                                        o.insert(k.clone(), v.clone());
                                    }
                                }
                            }
                        }
                    }
                }
                write_json(&file, &Value::Array(list));
                for p in self.pages.iter().map(|p| p.win).collect::<Vec<_>>() {
                    self.ext_send(p, &json!({"k": "reloadexts"}));
                }
                Ok(Value::Null)
            }
            "dnr.updateDynamicRules" | "dnr.updateSessionRules" => {
                let file = ext_data(ext).join(if api == "dnr.updateDynamicRules" { "dnr-dynamic.json" } else { "dnr-session.json" });
                let mut list: Vec<Value> = read_json(&file).and_then(|v| v.as_array().cloned()).unwrap_or_default();
                let rm: Vec<i64> = a0["removeRuleIds"].as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default();
                list.retain(|r| !rm.contains(&r["id"].as_i64().unwrap_or(-1)));
                for r in a0["addRules"].as_array().cloned().unwrap_or_default() {
                    if list.iter().any(|x| x["id"] == r["id"]) {
                        return Some(Err(format!("Rule with id {} does not have a unique ID.", r["id"])));
                    }
                    list.push(r);
                }
                write_json(&file, &Value::Array(list));
                self.ext_send(HOST, &json!({"k": "dnrcompile", "ext": ext}));
                Ok(Value::Null)
            }
            "dnr.getDynamicRules" | "dnr.getSessionRules" => {
                let file = ext_data(ext).join(if api == "dnr.getDynamicRules" { "dnr-dynamic.json" } else { "dnr-session.json" });
                let list: Vec<Value> = read_json(&file).and_then(|v| v.as_array().cloned()).unwrap_or_default();
                let ids: Option<Vec<i64>> = a0["ruleIds"].as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect());
                Ok(Value::Array(list.into_iter().filter(|r| ids.as_ref().map(|i| i.contains(&r["id"].as_i64().unwrap_or(-1))).unwrap_or(true)).collect()))
            }
            "dnr.getEnabledRulesets" => Ok(json!(enabled_rulesets(ext))),
            "dnr.updateEnabledRulesets" => {
                let mut on = enabled_rulesets(ext);
                for d in a0["disableRulesetIds"].as_array().cloned().unwrap_or_default().iter().filter_map(|x| x.as_str()) {
                    on.retain(|x| x != d);
                }
                for e in a0["enableRulesetIds"].as_array().cloned().unwrap_or_default().iter().filter_map(|x| x.as_str()) {
                    if !on.iter().any(|x| x == e) {
                        on.push(e.to_string());
                    }
                }
                write_json(&ext_data(ext).join("dnr-enabled.json"), &json!(on));
                self.ext_send(HOST, &json!({"k": "dnrcompile", "ext": ext}));
                Ok(Value::Null)
            }
            "action.setBadgeText" | "action.setBadgeBackgroundColor" | "action.setTitle" | "action.setPopup" | "action.setIcon" => {
                let st = self.ext.action.entry(ext.to_string()).or_default();
                match api {
                    "action.setBadgeText" => st.badge = a0["text"].as_str().unwrap_or("").to_string(),
                    "action.setBadgeBackgroundColor" => st.color = css_color(&a0["color"]),
                    "action.setTitle" => st.title = a0["title"].as_str().map(String::from),
                    "action.setPopup" => st.popup = a0["popup"].as_str().map(String::from),
                    _ => {
                        let p = match &a0["path"] {
                            Value::String(s) => Some(s.clone()),
                            Value::Object(o) => {
                                let mut best: Option<(i64, String)> = None;
                                for (k, v) in o {
                                    if let (Ok(n), Some(s)) = (k.parse::<i64>(), v.as_str()) {
                                        if best.as_ref().map(|b| (n - 32).abs() < (b.0 - 32).abs()).unwrap_or(true) {
                                            best = Some((n, s.to_string()));
                                        }
                                    }
                                }
                                best.map(|b| b.1)
                            }
                            _ => None,
                        };
                        if p.is_some() {
                            st.icon = p;
                        }
                        self.ext_cache = None;
                    }
                }
                for w in self.pages.iter().map(|p| p.win).collect::<Vec<_>>() {
                    cx.redraw(w);
                }
                Ok(Value::Null)
            }
            "action.getBadgeText" => Ok(json!(self.ext.action.get(ext).map(|s| s.badge.clone()).unwrap_or_default())),
            "action.getTitle" => Ok(json!(self.ext.action.get(ext).and_then(|s| s.title.clone()).or_else(|| manifest(ext).and_then(|m| m["action"]["default_title"].as_str().or(m["browser_action"]["default_title"].as_str()).map(String::from))).unwrap_or_default())),
            "action.getPopup" => Ok(json!(self.ext.action.get(ext).and_then(|s| s.popup.clone()).map(|p| Self::resolve_url(ext, &p)).unwrap_or_default())),
            "action.openPopup" => {
                self.want_popup = Some(ext.to_string());
                for w in self.pages.iter().map(|p| p.win).collect::<Vec<_>>() {
                    cx.redraw(w);
                }
                Ok(Value::Null)
            }
            "runtime.openOptionsPage" => {
                let Some(m) = manifest(ext) else { return Some(Err("No manifest.".into())) };
                match m["options_ui"]["page"].as_str().or(m["options_page"].as_str()) {
                    Some(p) => {
                        let u = Self::resolve_url(ext, p);
                        self.open(cx, &u);
                        Ok(Value::Null)
                    }
                    None => Err("This extension has no options page.".into()),
                }
            }
            "runtime.reload" => {
                let wk = self.pages.first().map(|p| p.waker.clone());
                self.ext.start_host(wk);
                Ok(Value::Null)
            }
            "runtime.getContexts" => Ok(json!([])),
            "management.getAll" | "management.get" => {
                let all: Vec<Value> = enabled_ids()
                    .into_iter()
                    .filter_map(|i| manifest(&i).map(|m| (i, m)))
                    .map(|(i, m)| json!({"id": i, "name": m["name"], "version": m["version"], "enabled": true, "type": "extension", "installType": "normal"}))
                    .collect();
                if api == "management.get" {
                    all.into_iter().find(|x| x["id"] == a0).ok_or_else(|| "No such extension.".to_string())
                } else {
                    Ok(Value::Array(all))
                }
            }
            "notifications.create" => {
                let o = if a0.is_object() { a0 } else { a1 };
                let _ = Command::new("notify-send").arg(o["title"].as_str().unwrap_or("")).arg(o["message"].as_str().unwrap_or("")).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
                Ok(json!("1"))
            }
            "downloads.download" => {
                if let (Some(u), Some(t)) = (a0["url"].as_str(), self.active_tab()) {
                    self.send(t, &format!("download {u}"));
                }
                Ok(json!(1))
            }
            "windows.getCurrent" => {
                let cur = if self.idx(from).is_some() { Some(from) } else { self.active_tab() };
                match cur {
                    Some(w) => Ok(self.window_info(w, a0["populate"].as_bool().unwrap_or(false))),
                    None => Err("No current window.".into()),
                }
            }
            "windows.get" => match a0.as_u64().map(|t| t as WinId).filter(|t| self.idx(*t).is_some()) {
                Some(w) => Ok(self.window_info(w, a1["populate"].as_bool().unwrap_or(false))),
                None => Err(format!("No window with id: {a0}.")),
            },
            "windows.getAll" => {
                let pop = a0["populate"].as_bool().unwrap_or(false);
                Ok(Value::Array(self.pages.iter().map(|p| p.win).collect::<Vec<_>>().into_iter().map(|w| self.window_info(w, pop)).collect()))
            }
            "windows.update" => Ok(a0.as_u64().map(|w| self.window_info(w as WinId, false)).unwrap_or(Value::Null)),
            "windows.remove" => {
                if let Some(w) = a0.as_u64().map(|w| w as WinId).filter(|w| self.idx(*w).is_some()) {
                    self.close_page(cx, w);
                }
                Ok(Value::Null)
            }
            "webNavigation.getFrame" => {
                let t = a0["tabId"].as_u64().map(|t| t as WinId).and_then(|t| self.idx(t));
                Ok(t.map(|i| json!({"url": self.pages[i].url.text, "frameId": 0, "parentFrameId": -1, "errorOccurred": false, "documentId": "0", "documentLifecycle": "active", "frameType": "outermost_frame"})).unwrap_or(Value::Null))
            }
            "webNavigation.getAllFrames" => {
                let t = a0["tabId"].as_u64().map(|t| t as WinId).and_then(|t| self.idx(t));
                Ok(t.map(|i| json!([{"url": self.pages[i].url.text, "frameId": 0, "parentFrameId": -1, "errorOccurred": false, "processId": 0}])).unwrap_or(Value::Null))
            }
            "contextMenus.create" | "contextMenus.update" | "contextMenus.remove" | "contextMenus.removeAll" | "offscreen.createDocument" => Ok(Value::Null),
            "tabs.captureVisibleTab" => Err("Capturing tabs isn't supported in Voyager.".into()),
            "runtime.sendNativeMessage" => Err("Native messaging isn't supported in Voyager.".into()),
            _ => Err(format!("{api} isn't supported in Voyager.")),
        })
    }
}

fn enabled_rulesets(ext: &str) -> Vec<String> {
    if let Some(Value::Array(a)) = read_json(&ext_data(ext).join("dnr-enabled.json")) {
        return a.iter().filter_map(|x| x.as_str().map(String::from)).collect();
    }
    manifest(ext)
        .and_then(|m| m["declarative_net_request"]["rule_resources"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter(|r| r["enabled"].as_bool().unwrap_or(false))
        .filter_map(|r| r["id"].as_str().map(String::from))
        .collect()
}

/// Code that adds (or removes) a style sheet in a page.
fn css_code(css: &str, remove: bool) -> String {
    let key: u64 = css.bytes().fold(1469598103934665603u64, |h, b| (h ^ b as u64).wrapping_mul(1099511628211));
    if remove {
        format!("document.querySelectorAll('style[data-neoos9-css=\"{key}\"]').forEach(s => s.remove());")
    } else {
        format!("const s = document.createElement('style'); s.dataset.neoos9Css = '{key}'; s.textContent = {}; (document.head || document.documentElement).appendChild(s);", Value::String(css.into()))
    }
}

/// An event for one extension's background.
pub fn send_host_event(b: &mut Browser, ext: &str, ev: &str, args: Value) {
    b.ext_send(HOST, &json!({"k": "ev", "ext": ext, "w": "p", "ev": ev, "args": args}));
}
