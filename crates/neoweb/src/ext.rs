//! Chrome extensions in WebKit: their files at chrome-extension://ID/, the
//! chrome.* API stand-in (shim.js) in their pages and in a script world of
//! their own next to their content scripts, their background pages (the
//! `--exthost` process), script injection, and their declarativeNetRequest
//! rules turned into WebKit content filters.
//!
//! Messages between extension contexts go through the browser: JS posts to
//! the "neoos9ext" handler, this prints `ext JSON`; the browser answers with
//! `ext JSON` lines on stdin, which `deliver` hands to the page.

use crate::{cache_dir, data_dir, emit};
use gtk::prelude::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use webkit2gtk::*;
use webkit2gtk::SettingsExt as _;

pub fn ext_root() -> PathBuf {
    data_dir().join("extensions")
}

pub fn ext_data(id: &str) -> PathBuf {
    data_dir().join("extdata").join(id)
}

pub fn read_json(p: &Path) -> Option<Value> {
    std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok())
}

/// Enabled extensions: (id, folder, manifest).
pub fn enabled() -> Vec<(String, PathBuf, Value)> {
    let mut v = vec![];
    if let Ok(rd) = std::fs::read_dir(ext_root()) {
        for e in rd.flatten() {
            let d = e.path();
            if d.join(".disabled").exists() {
                continue;
            }
            if let Some(m) = read_json(&d.join("manifest.json")) {
                v.push((e.file_name().to_string_lossy().to_string(), d, m));
            }
        }
    }
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

fn messages(dir: &Path, m: &Value) -> Value {
    let loc = m["default_locale"].as_str().unwrap_or("en").to_string();
    let lang = std::env::var("LANG").unwrap_or_default().split('.').next().unwrap_or("").to_string();
    let mut l = json!({});
    for c in [loc.as_str(), "en", "en_US", lang.split('_').next().unwrap_or(""), lang.as_str()] {
        if c.is_empty() {
            continue;
        }
        if let Some(Value::Object(o)) = read_json(&dir.join("_locales").join(c).join("messages.json")) {
            for (k, v) in o {
                l[k] = v;
            }
        }
    }
    l
}

pub fn shim(id: &str, dir: &Path, m: &Value, ctx: &str) -> String {
    let s = |v: &str| Value::String(v.into()).to_string();
    include_str!("shim.js").replace("__M__", &m.to_string()).replace("__L__", &messages(dir, m).to_string()).replace("__ID__", &s(id)).replace("__CTX__", &s(ctx))
}

pub fn world(id: &str) -> String {
    format!("neoos9ext-{id}")
}

/// The page a background runs in.
pub fn background_url(id: &str, m: &Value) -> Option<String> {
    let b = &m["background"];
    if let Some(p) = b["page"].as_str() {
        return Some(format!("chrome-extension://{id}/{}", p.trim_start_matches('/')));
    }
    if b["scripts"].is_array() || b["service_worker"].is_string() {
        return Some(format!("chrome-extension://{id}/_neoos9/background.html"));
    }
    None
}

fn background_html(m: &Value) -> String {
    let b = &m["background"];
    let mut s = String::from("<!DOCTYPE html><meta charset=utf-8><title>background</title>\n");
    if let Some(sw) = b["service_worker"].as_str() {
        let module = b["type"].as_str() == Some("module");
        s += &format!("<script{} src=\"/{}\"></script>\n", if module { " type=module" } else { "" }, sw.trim_start_matches('/'));
    } else if let Some(a) = b["scripts"].as_array() {
        for x in a.iter().filter_map(|x| x.as_str()) {
            s += &format!("<script src=\"/{}\"></script>\n", x.trim_start_matches('/'));
        }
    }
    s
}

fn mime(file: &Path) -> &'static str {
    match file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default().as_str() {
        "html" | "htm" => "text/html",
        "js" | "mjs" => "text/javascript",
        "css" => "text/css",
        "json" => "application/json",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "gif" => "image/gif",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "txt" => "text/plain",
        _ => "application/octet-stream",
    }
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Serve installed extensions' files at chrome-extension://ID/path.
pub fn scheme(ctx: &WebContext) {
    ctx.register_uri_scheme("chrome-extension", |req| {
        let uri = req.uri().map(|u| u.to_string()).unwrap_or_default();
        let rest = uri.trim_start_matches("chrome-extension://");
        let rest = rest.split(['?', '#']).next().unwrap_or("");
        let (id, path) = rest.split_once('/').unwrap_or((rest, ""));
        let path = unescape(if path.is_empty() { "index.html" } else { path });
        let root = ext_root().join(id);
        let ok = !id.is_empty() && !id.contains("..") && !path.split('/').any(|c| c == "..");
        let body = if !ok {
            None
        } else if path == "_neoos9/background.html" {
            read_json(&root.join("manifest.json")).map(|m| (background_html(&m).into_bytes(), "text/html"))
        } else {
            let file = root.join(&path);
            std::fs::read(&file).ok().map(|b| (b, mime(&file)))
        };
        match body {
            Some((bytes, mime)) => {
                let len = bytes.len() as i64;
                let stream = gtk::gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(bytes));
                req.finish(&stream, len, Some(mime));
            }
            None => {
                let mut e = glib::Error::new(gtk::gio::IOErrorEnum::NotFound, &format!("{path} isn't part of this extension"));
                req.finish_error(&mut e);
            }
        }
    });
    if let Some(sm) = ctx.security_manager() {
        sm.register_uri_scheme_as_secure("chrome-extension");
        sm.register_uri_scheme_as_cors_enabled("chrome-extension");
    }
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

fn patterns(v: &Value) -> Vec<String> {
    let mut m = strs(v);
    if m.iter().any(|x| x == "<all_urls>") || m.iter().any(|x| x == "*://*/*") {
        m.retain(|x| x != "<all_urls>" && x != "*://*/*");
        m.extend(["http://*/*".into(), "https://*/*".into(), "file:///*".into()]);
    }
    // WebKit's patterns take "*" only as a whole scheme for http(s).
    let mut out = vec![];
    for p in m {
        if let Some(r) = p.strip_prefix("*://") {
            out.push(format!("http://{r}"));
            out.push(format!("https://{r}"));
        } else {
            out.push(p);
        }
    }
    out
}

/// One content script entry (manifest or registered).
fn add_content(ucm: &UserContentManager, id: &str, dir: &Path, c: &Value) {
    let allow_s = patterns(if c["matches"].is_array() { &c["matches"] } else { &Value::Null });
    if allow_s.is_empty() {
        return;
    }
    let block_s = patterns(if c["exclude_matches"].is_array() { &c["exclude_matches"] } else { &c["excludeMatches"] });
    let allow: Vec<&str> = allow_s.iter().map(|s| s.as_str()).collect();
    let block: Vec<&str> = block_s.iter().map(|s| s.as_str()).collect();
    let all = c["all_frames"].as_bool().or(c["allFrames"].as_bool()).unwrap_or(false);
    let frames = if all { UserContentInjectedFrames::AllFrames } else { UserContentInjectedFrames::TopFrame };
    let run = c["run_at"].as_str().or(c["runAt"].as_str()).unwrap_or("document_idle");
    let time = if run == "document_start" { UserScriptInjectionTime::Start } else { UserScriptInjectionTime::End };
    let main = c["world"].as_str().map(|w| w.eq_ignore_ascii_case("main")).unwrap_or(false);
    let w = world(id);
    for css in strs(&c["css"]) {
        if let Ok(src) = std::fs::read_to_string(dir.join(css.trim_start_matches('/'))) {
            ucm.add_style_sheet(&UserStyleSheet::new(&src, frames, UserStyleLevel::User, &allow, &block));
        }
    }
    for js in strs(&c["js"]) {
        if let Ok(src) = std::fs::read_to_string(dir.join(js.trim_start_matches('/'))) {
            let src = format!("{src}\n//# sourceURL=chrome-extension://{id}/{}", js.trim_start_matches('/'));
            if main {
                ucm.add_script(&UserScript::new(&src, frames, time, &allow, &block));
            } else {
                ucm.add_script(&UserScript::for_world(&src, frames, time, &w, &allow, &block));
            }
        }
    }
}

/// Put the enabled extensions into a view's content manager. `ctx` is what
/// the view is: "page" (a browser window), "popup" or "bg".
pub fn load(ucm: &UserContentManager, ctx: &str) {
    ucm.remove_all_scripts();
    ucm.remove_all_style_sheets();
    ucm.register_script_message_handler("neoos9ext");
    let web: [&str; 3] = ["http://*/*", "https://*/*", "file:///*"];
    for (id, dir, m) in enabled() {
        // Its own pages.
        ucm.add_script(&UserScript::new(&shim(&id, &dir, &m, ctx), UserContentInjectedFrames::AllFrames, UserScriptInjectionTime::Start, &[], &[]));
        if ctx != "page" {
            continue;
        }
        // Its world in web pages: the API for its content scripts.
        let w = world(&id);
        ucm.register_script_message_handler_in_world("neoos9ext", &w);
        ucm.add_script(&UserScript::for_world(&shim(&id, &dir, &m, "content"), UserContentInjectedFrames::AllFrames, UserScriptInjectionTime::Start, &w, &web, &[]));
        if let Some(cs) = m["content_scripts"].as_array() {
            for c in cs {
                add_content(ucm, &id, &dir, c);
            }
        }
        if let Some(Value::Array(reg)) = read_json(&ext_data(&id).join("registered.json")) {
            for c in reg {
                add_content(ucm, &id, &dir, &c);
            }
        }
    }
}

/// Pass the page's extension messages to the browser.
pub fn connect(ucm: &UserContentManager) {
    ucm.connect_script_message_received(Some("neoos9ext"), |_, r| {
        use javascriptcore::ValueExt;
        if let Some(t) = r.js_value().map(|v| v.to_str().to_string()) {
            emit("ext", &t);
        }
    });
}

fn js_value_json(v: &javascriptcore::Value) -> Value {
    use javascriptcore::ValueExt;
    if v.is_undefined() || v.is_null() {
        return Value::Null;
    }
    v.to_json(0).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)
}

/// A message from the browser for this view's extension contexts.
pub fn deliver(view: &WebView, m: &Value) {
    let k = m["k"].as_str().unwrap_or("");
    let ext = m["ext"].as_str().unwrap_or("").to_string();
    if k == "exec" {
        // scripting.executeScript and friends: run, await, answer.
        let rid = m["rid"].clone();
        let code = m["code"].as_str().unwrap_or("").to_string();
        let w = if m["world"].as_str() == Some("MAIN") { None } else { Some(world(&ext)) };
        view.call_async_javascript_function(&code, None, w.as_deref(), None, None::<&gtk::gio::Cancellable>, move |r| {
            let out = match r {
                Ok(v) => json!({"k": "execret", "rid": rid, "val": js_value_json(&v)}),
                Err(e) => json!({"k": "execret", "rid": rid, "err": e.message()}),
            };
            emit("ext", &out.to_string());
        });
        return;
    }
    let script = format!("globalThis.__neoos9ext_recv && globalThis.__neoos9ext_recv({m})");
    let w = m["w"].as_str().unwrap_or("p");
    if w == "c" || w == "*" {
        view.evaluate_javascript(&script, Some(&world(&ext)), None, None::<&gtk::gio::Cancellable>, |_| {});
    }
    if w == "p" || w == "*" {
        view.evaluate_javascript(&script, None, None, None::<&gtk::gio::Cancellable>, |_| {});
    }
}

// ---- declarativeNetRequest as WebKit content filters ---------------------------

fn wk_types(t: &str) -> &'static [&'static str] {
    match t {
        "main_frame" => &["document"],
        "stylesheet" => &["style-sheet"],
        "script" => &["script"],
        "image" => &["image"],
        "font" => &["font"],
        "media" => &["media"],
        "xmlhttprequest" | "websocket" | "ping" | "csp_report" | "other" | "object" | "webtransport" | "webbundle" => &["raw"],
        _ => &[],
    }
}

/// A DNR urlFilter as a WebKit url-filter regex.
fn url_filter_regex(f: &str) -> Option<String> {
    if !f.is_ascii() {
        return None;
    }
    let mut s = f;
    let mut out = String::new();
    if let Some(r) = s.strip_prefix("||") {
        out.push_str("^[^:]+://+([^:/]+\\.)?");
        s = r;
    } else if let Some(r) = s.strip_prefix('|') {
        out.push('^');
        s = r;
    }
    let end = s.ends_with('|') && !s.ends_with("\\|");
    if end {
        s = &s[..s.len() - 1];
    }
    let chars: Vec<char> = s.chars().collect();
    for (i, ch) in chars.iter().enumerate() {
        match ch {
            '*' => out.push_str(".*"),
            '^' => {
                if i + 1 < chars.len() {
                    out.push_str("[^a-zA-Z0-9_.%-]");
                }
            }
            '.' | '+' | '?' | '{' | '}' | '(' | ')' | '[' | ']' | '\\' | '$' | '|' => {
                out.push('\\');
                out.push(*ch);
            }
            c => out.push(*c),
        }
    }
    if end {
        out.push('$');
    }
    if out.is_empty() {
        out = ".*".into();
    }
    Some(out)
}

fn regex_ok(r: &str) -> bool {
    r.is_ascii() && !r.contains('|') && !r.contains('{') && !r.contains("(?") && !["\\d", "\\w", "\\s", "\\b", "\\D", "\\W", "\\S", "\\B"].iter().any(|x| r.contains(x)) && !r.chars().zip(r.chars().skip(1)).any(|(a, b)| a == '\\' && b.is_ascii_digit())
}

fn domain_list(v: &Value) -> Vec<String> {
    strs(v).into_iter().filter(|d| d.is_ascii()).map(|d| format!("*{}", d.to_lowercase())).collect()
}

/// DNR rules → WebKit content-blocker rules (blocks first, then the
/// exceptions, which only undo earlier rules in WebKit).
pub fn convert(rules: &[Value]) -> (Vec<Value>, Vec<Value>) {
    let mut blocks: Vec<(i64, Value)> = vec![];
    let mut allows: Vec<(i64, Value)> = vec![];
    const ALL: [&str; 7] = ["image", "style-sheet", "script", "font", "raw", "svg-document", "media"];
    for r in rules {
        let a = r["action"]["type"].as_str().unwrap_or("");
        let action = match a {
            "block" => "block",
            "allow" | "allowAllRequests" => "ignore-previous-rules",
            "upgradeScheme" => "make-https",
            _ => continue,
        };
        let c = &r["condition"];
        if c["tabIds"].is_array() || c["excludedTabIds"].is_array() || c["requestMethods"].is_array() || c["excludedRequestDomains"].is_array() || c["responseHeaders"].is_array() {
            continue;
        }
        let prio = r["priority"].as_i64().unwrap_or(1);
        // What it matches.
        let mut filters: Vec<String> = vec![];
        let base = if let Some(re) = c["regexFilter"].as_str() {
            if !regex_ok(re) {
                continue;
            }
            Some(re.to_string())
        } else if let Some(f) = c["urlFilter"].as_str() {
            match url_filter_regex(f) {
                Some(x) => Some(x),
                None => continue,
            }
        } else {
            None
        };
        let req_domains = strs(&c["requestDomains"]);
        if a == "allowAllRequests" {
            // Everything on the matching sites.
            let mut doms = domain_list(&c["requestDomains"]);
            doms.extend(domain_list(&c["initiatorDomains"]));
            if doms.is_empty() {
                if let Some(b) = &base {
                    allows.push((prio, json!({"trigger": {"url-filter": ".*", "if-top-url": [b]}, "action": {"type": action}})));
                }
                continue;
            }
            allows.push((prio, json!({"trigger": {"url-filter": ".*", "if-domain": doms}, "action": {"type": action}})));
            continue;
        }
        if !req_domains.is_empty() {
            for d in req_domains.iter().filter(|d| d.is_ascii()) {
                let dre = format!("^[^:]+://+([^:/]+\\.)?{}[:/]", d.to_lowercase().replace('.', "\\."));
                filters.push(match &base {
                    Some(b) => format!("{dre}.*{}", b.trim_start_matches('^')),
                    None => dre,
                });
            }
        } else {
            filters.push(base.unwrap_or_else(|| ".*".into()));
        }
        // Resource types.
        let mut types: Vec<String> = vec![];
        let mut sub_frame = false;
        if c["resourceTypes"].is_array() {
            for t in strs(&c["resourceTypes"]) {
                if t == "sub_frame" {
                    sub_frame = true;
                }
                types.extend(wk_types(&t).iter().map(|s| s.to_string()));
            }
        } else {
            let ex = strs(&c["excludedResourceTypes"]);
            let ex_wk: Vec<&str> = ex.iter().flat_map(|t| wk_types(t).iter().copied()).collect();
            types = ALL.iter().filter(|t| !ex_wk.contains(t)).map(|s| s.to_string()).collect();
        }
        types.sort();
        types.dedup();
        let mut trig = serde_json::Map::new();
        if c["isUrlFilterCaseSensitive"].as_bool() == Some(true) {
            trig.insert("url-filter-is-case-sensitive".into(), json!(true));
        }
        match c["domainType"].as_str() {
            Some("firstParty") => {
                trig.insert("load-type".into(), json!(["first-party"]));
            }
            Some("thirdParty") => {
                trig.insert("load-type".into(), json!(["third-party"]));
            }
            _ => {}
        }
        let mut ifd = domain_list(&c["initiatorDomains"]);
        ifd.extend(domain_list(&c["domains"]));
        let mut unl = domain_list(&c["excludedInitiatorDomains"]);
        unl.extend(domain_list(&c["excludedDomains"]));
        if !ifd.is_empty() {
            trig.insert("if-domain".into(), json!(ifd));
        } else if !unl.is_empty() {
            trig.insert("unless-domain".into(), json!(unl));
        }
        let list = if action == "block" || action == "make-https" { &mut blocks } else { &mut allows };
        for f in &filters {
            if !types.is_empty() {
                let mut t = trig.clone();
                t.insert("url-filter".into(), json!(f));
                t.insert("resource-type".into(), json!(types));
                list.push((prio, json!({"trigger": t, "action": {"type": action}})));
            }
            if sub_frame {
                let mut t = trig.clone();
                t.insert("url-filter".into(), json!(f));
                t.insert("resource-type".into(), json!(["document"]));
                t.insert("load-context".into(), json!(["child-frame"]));
                list.push((prio, json!({"trigger": t, "action": {"type": action}})));
            }
        }
    }
    blocks.sort_by_key(|b| b.0);
    allows.sort_by_key(|b| b.0);
    (blocks.into_iter().map(|x| x.1).collect(), allows.into_iter().map(|x| x.1).collect())
}

/// WebKit takes at most 150,000 rules per list; exceptions only undo
/// rules in their own list, so each part carries all of them.
const CHUNK: usize = 120_000;

fn chunk_id(id: &str, n: usize) -> String {
    if n == 0 {
        id.to_string()
    } else {
        format!("{id}#{n}")
    }
}

fn chunk_count(id: &str) -> usize {
    std::fs::read_to_string(ext_data(id).join("dnr-chunks")).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(1)
}

/// All of an extension's active DNR rules, and a fingerprint of them.
pub fn dnr_rules(id: &str, dir: &Path, m: &Value) -> (Vec<Value>, String) {
    let mut rules = vec![];
    let mut stamp = format!("{}|", m["version"].as_str().unwrap_or(""));
    let res = m["declarative_net_request"]["rule_resources"].as_array().cloned().unwrap_or_default();
    let chosen: Option<Vec<String>> = read_json(&ext_data(id).join("dnr-enabled.json")).map(|v| strs(&v));
    for r in res {
        let rid = r["id"].as_str().unwrap_or("").to_string();
        let on = match &chosen {
            Some(c) => c.contains(&rid),
            None => r["enabled"].as_bool().unwrap_or(false),
        };
        if !on {
            continue;
        }
        stamp += &format!("{rid},");
        if let Some(Value::Array(a)) = r["path"].as_str().and_then(|p| read_json(&dir.join(p.trim_start_matches('/')))) {
            rules.extend(a);
        }
    }
    for f in ["dnr-dynamic.json", "dnr-session.json"] {
        let p = ext_data(id).join(f);
        if let Some(Value::Array(a)) = read_json(&p) {
            stamp += &format!("{f}:{}:{};", a.len(), std::fs::metadata(&p).and_then(|m| m.modified()).map(|t| format!("{t:?}")).unwrap_or_default());
            rules.extend(a);
        }
    }
    (rules, stamp)
}

fn store() -> *mut ffi::WebKitUserContentFilterStore {
    thread_local! {
        static STORE: *mut ffi::WebKitUserContentFilterStore = {
            let p = cache_dir().join("filters");
            let _ = std::fs::create_dir_all(&p);
            let c = std::ffi::CString::new(p.to_string_lossy().to_string()).unwrap();
            unsafe { ffi::webkit_user_content_filter_store_new(c.as_ptr()) }
        };
    }
    STORE.with(|s| *s)
}

type FilterCb = Box<dyn FnOnce(*mut ffi::WebKitUserContentFilter)>;

unsafe extern "C" fn filter_saved(src: *mut glib::gobject_ffi::GObject, res: *mut gtk::gio::ffi::GAsyncResult, data: glib::ffi::gpointer) {
    let cb: Box<FilterCb> = Box::from_raw(data as *mut FilterCb);
    let mut err: *mut glib::ffi::GError = std::ptr::null_mut();
    let f = ffi::webkit_user_content_filter_store_save_finish(src as *mut _, res, &mut err);
    if !err.is_null() {
        let msg = std::ffi::CStr::from_ptr((*err).message).to_string_lossy().to_string();
        eprintln!("neoos9-webview: content filter: {msg}");
        glib::ffi::g_error_free(err);
    }
    cb(f);
}

unsafe extern "C" fn filter_loaded(src: *mut glib::gobject_ffi::GObject, res: *mut gtk::gio::ffi::GAsyncResult, data: glib::ffi::gpointer) {
    let cb: Box<FilterCb> = Box::from_raw(data as *mut FilterCb);
    let mut err: *mut glib::ffi::GError = std::ptr::null_mut();
    let f = ffi::webkit_user_content_filter_store_load_finish(src as *mut _, res, &mut err);
    if !err.is_null() {
        glib::ffi::g_error_free(err);
    }
    cb(f);
}

/// Compile an extension's rules into the filter store (in the host), then
/// tell the browser so its windows load it.
pub fn dnr_compile(id: &str, dir: &Path, m: &Value, force: bool) {
    let (rules, stamp) = dnr_rules(id, dir, m);
    let stamp_file = ext_data(id).join("dnr-stamp");
    if !force && std::fs::read_to_string(&stamp_file).ok().as_deref() == Some(stamp.as_str()) {
        return;
    }
    let (blocks, allows) = convert(&rules);
    let room = CHUNK.saturating_sub(allows.len()).max(1000);
    let mut parts: Vec<Vec<Value>> = blocks.chunks(room).map(|c| c.iter().cloned().chain(allows.iter().cloned()).collect()).collect();
    if parts.is_empty() {
        parts.push(if allows.is_empty() { vec![json!({"trigger": {"url-filter": "^neoos9-never:"}, "action": {"type": "block"}})] } else { allows.clone() });
    }
    let total = parts.len();
    let n_rules = blocks.len() + allows.len();
    let left = std::rc::Rc::new(std::cell::Cell::new(total));
    let ok = std::rc::Rc::new(std::cell::Cell::new(true));
    let _ = std::fs::create_dir_all(ext_data(id));
    let _ = std::fs::write(ext_data(id).join("dnr-chunks"), total.to_string());
    for (n, part) in parts.into_iter().enumerate() {
        let bytes = glib::Bytes::from_owned(Value::Array(part).to_string().into_bytes());
        let id_s = id.to_string();
        let stamp = stamp.clone();
        let (left, ok) = (left.clone(), ok.clone());
        let cid = std::ffi::CString::new(chunk_id(id, n)).unwrap();
        let cb: FilterCb = Box::new(move |f| {
            if f.is_null() {
                ok.set(false);
            } else {
                unsafe { ffi::webkit_user_content_filter_unref(f) };
            }
            left.set(left.get() - 1);
            if left.get() == 0 && ok.get() {
                let _ = std::fs::write(ext_data(&id_s).join("dnr-stamp"), &stamp);
                emit("ext", &json!({"k": "dnrready", "ext": id_s, "rules": n_rules}).to_string());
            }
        });
        unsafe {
            use glib::translate::ToGlibPtr;
            let b: *mut glib::ffi::GBytes = bytes.to_glib_none().0;
            ffi::webkit_user_content_filter_store_save(store(), cid.as_ptr(), b, std::ptr::null_mut(), Some(filter_saved), Box::into_raw(Box::new(cb)) as glib::ffi::gpointer);
        }
    }
}

/// Use an extension's compiled filter in this view (replacing the old one).
pub fn dnr_load(ucm: &UserContentManager, id: &str) {
    for n in 0..8 {
        ucm.remove_filter_by_id(&chunk_id(id, n));
    }
    for n in 0..chunk_count(id) {
        load_chunk(ucm, &chunk_id(id, n));
    }
}

fn load_chunk(ucm: &UserContentManager, id: &str) {
    let u = ucm.clone();
    let cid = std::ffi::CString::new(id).unwrap();
    let cb: FilterCb = Box::new(move |f| {
        if !f.is_null() {
            unsafe {
                use glib::translate::ToGlibPtr;
                let p: *mut ffi::WebKitUserContentManager = u.to_glib_none().0;
                ffi::webkit_user_content_manager_add_filter(p, f);
                ffi::webkit_user_content_filter_unref(f);
            }
        }
    });
    unsafe {
        ffi::webkit_user_content_filter_store_load(store(), cid.as_ptr(), std::ptr::null_mut(), Some(filter_loaded), Box::into_raw(Box::new(cb)) as glib::ffi::gpointer);
    }
}

pub fn dnr_load_all(ucm: &UserContentManager) {
    ucm.remove_all_filters();
    for (id, _, m) in enabled() {
        if m["declarative_net_request"].is_object() || ext_data(&id).join("dnr-dynamic.json").exists() {
            dnr_load(ucm, &id);
        }
    }
}

// ---- the background host -------------------------------------------------------

/// `--exthost`: every enabled extension's background page, each in a hidden
/// view, plus compiling their blocking rules. Commands on stdin:
/// `ext JSON` (delivered to the extension's background) and `quit`.
pub fn host() {
    if gtk::init().is_err() {
        std::process::exit(1);
    }
    let mgr = WebsiteDataManager::builder().base_data_directory(data_dir().to_string_lossy().to_string()).base_cache_directory(cache_dir().to_string_lossy().to_string()).build();
    let ctx = WebContext::with_website_data_manager(&mgr);
    scheme(&ctx);
    let mut views: std::collections::HashMap<String, WebView> = Default::default();
    let mut keep = vec![];
    for (id, dir, m) in enabled() {
        if m["declarative_net_request"].is_object() || ext_data(&id).join("dnr-dynamic.json").exists() {
            dnr_compile(&id, &dir, &m, false);
        }
        let Some(url) = background_url(&id, &m) else { continue };
        let ucm = UserContentManager::new();
        load(&ucm, "bg");
        connect(&ucm);
        let view = WebView::builder().web_context(&ctx).user_content_manager(&ucm).build();
        view.set_cors_allowlist(&["http://*/*", "https://*/*"]);
        if let Some(s) = webkit2gtk::WebViewExt::settings(&view) {
            s.set_enable_write_console_messages_to_stdout(std::env::var("NEOOS9_DEBUG").is_ok());
            s.set_allow_universal_access_from_file_urls(true);
        }
        let idc = id.clone();
        view.connect_load_changed(move |_, ev| {
            if ev == LoadEvent::Finished {
                emit("ext", &json!({"k": "bgready", "ext": idc}).to_string());
            }
        });
        let win = gtk::OffscreenWindow::new();
        win.set_default_size(800, 600);
        win.add(&view);
        win.show_all();
        view.load_uri(&url);
        views.insert(id, view);
        keep.push(win);
    }
    emit("ext", &json!({"k": "hostready"}).to_string());
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for l in std::io::stdin().lock().lines() {
            let Ok(l) = l else { break };
            if tx.send(l).is_err() {
                break;
            }
        }
        let _ = tx.send("quit".into());
    });
    glib::timeout_add_local(std::time::Duration::from_millis(10), move || {
        while let Ok(l) = rx.try_recv() {
            let (cmd, arg) = l.split_once(' ').unwrap_or((l.as_str(), ""));
            match cmd {
                "ext" => {
                    let Ok(m) = serde_json::from_str::<Value>(arg) else { continue };
                    let id = m["ext"].as_str().unwrap_or("");
                    if m["k"].as_str() == Some("dnrcompile") {
                        if let Some((id, dir, man)) = enabled().into_iter().find(|e| e.0 == id) {
                            dnr_compile(&id, &dir, &man, true);
                        }
                        continue;
                    }
                    if let Some(v) = views.get(id) {
                        deliver(v, &m);
                    }
                }
                "quit" => {
                    gtk::main_quit();
                    return glib::ControlFlow::Break;
                }
                _ => {}
            }
        }
        glib::ControlFlow::Continue
    });
    let _keep = keep;
    gtk::main();
}
