//! neoos9-webview: one WebKitGTK web view inside an XEmbed plug, for NeoOS
//! 9's browser. The browser window (drawn by NeoOS) owns the toolbar and
//! the status bar and embeds this view in a socket window.
//!
//! usage: neoos9-webview <socket window id> [url]
//!
//! Commands, one per line on stdin:
//!   load URL | back | forward | reload | stop | zoom FACTOR
//!   find TEXT | findnext | findprev | findclear | print | source
//!   edit Copy|Cut|Paste|SelectAll|Undo | kbd 0|1 | quit
//! Events, one per line on stdout:
//!   plug XID | title T | uri U | progress P | loading 0|1 | nav BACK FWD
//!   hover URL | secure 0|1 | focus | newwin URL | status TEXT
//!   key PRESS KEYCODE STATE (a key that belongs to the browser window)

use gtk::prelude::*;
use std::io::{BufRead, Write};
use std::sync::mpsc;
use webkit2gtk::*;
use webkit2gtk::{PrintOperationExt as _, SettingsExt as _};

mod ext;


/// The browser's own ⌘-keys (the rest, like ⌘C, are the page's).
const OWN_KEYS: &[char] = &['n', 'l', 'o', 'w', 'p', 'q', 'r', '.', '=', '+', '-', '0', 'u', '[', ']', 'd', 'f', 'g', 'h', ',', 'j'];

pub fn emit(kind: &str, text: &str) {
    let clean: String = text.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect();
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "{kind} {clean}");
    let _ = o.flush();
}

pub fn data_dir() -> std::path::PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into())).join(".local/share"));
    base.join("neoos9/web")
}

pub fn cache_dir() -> std::path::PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into())).join(".cache"));
    base.join("neoos9/web")
}

static DL_DIR: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

fn downloads_dir() -> std::path::PathBuf {
    if let Some(d) = DL_DIR.lock().unwrap().clone().filter(|d| d.is_dir()) {
        return d;
    }
    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()));
    let d = home.join("Downloads");
    if d.is_dir() {
        d
    } else {
        home
    }
}

/// A free name in the Downloads folder.
fn download_path(name: &str) -> std::path::PathBuf {
    let dir = downloads_dir();
    let name = std::path::Path::new(name).file_name().map(|n| n.to_string_lossy().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| "download".into());
    let mut p = dir.join(&name);
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.clone(), String::new()),
    };
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{stem} {n}{ext}"));
        n += 1;
    }
    p
}

/// An extension's menu: a borderless window under its toolbar button that
/// fits its page and goes away on a click outside or Escape.
/// `--popup RIGHT TOP URL SCREEN_W SCREEN_H`.
fn popup(args: &[String]) {
    let right: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(400);
    let top: i32 = args.get(3).and_then(|a| a.parse().ok()).unwrap_or(100);
    let url = args.get(4).cloned().unwrap_or_default();
    if gtk::init().is_err() {
        std::process::exit(1);
    }
    let mgr = WebsiteDataManager::builder().base_data_directory(data_dir().to_string_lossy().to_string()).base_cache_directory(cache_dir().to_string_lossy().to_string()).build();
    let ctx = WebContext::with_website_data_manager(&mgr);
    ext::scheme(&ctx);
    let ucm = UserContentManager::new();
    ext::load(&ucm, "popup");
    ext::connect(&ucm);
    ucm.register_script_message_handler("neoos9");
    // Report the page's natural size (the body shrink-wrapped).
    let measure = r#"(() => { let last = '';
      const m = () => { const b = document.body; if (!b) return; const d = b.style.display; b.style.display = 'inline-block';
        const cs = getComputedStyle(b); const mw = parseFloat(cs.marginLeft) + parseFloat(cs.marginRight), mh = parseFloat(cs.marginTop) + parseFloat(cs.marginBottom);
        const w = Math.ceil(b.offsetWidth + mw), h = Math.ceil(b.offsetHeight + mh); b.style.display = d;
        const s = w + ' ' + h; if (s !== last) { last = s; window.webkit.messageHandlers.neoos9.postMessage(s); } };
      m(); new ResizeObserver(m).observe(document.documentElement); new MutationObserver(m).observe(document.documentElement, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ['class', 'hidden'] });
      setTimeout(m, 300); setTimeout(m, 1000); })();"#;
    ucm.add_script(&UserScript::new(measure, UserContentInjectedFrames::TopFrame, UserScriptInjectionTime::End, &[], &[]));
    let view = WebView::builder().web_context(&ctx).user_content_manager(&ucm).build();
    if let Some(s) = webkit2gtk::WebViewExt::settings(&view) {
        s.set_allow_file_access_from_file_urls(true);
        s.set_allow_universal_access_from_file_urls(true);
        s.set_enable_write_console_messages_to_stdout(std::env::var("NEOOS9_DEBUG").is_ok());
        s.set_hardware_acceleration_policy(HardwareAccelerationPolicy::Never);
    }
    view.set_cors_allowlist(&["http://*/*", "https://*/*"]);
    // Answers from the browser for the menu's API calls.
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(l) = line else { break };
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    let pv = view.clone();
    glib::timeout_add_local(std::time::Duration::from_millis(10), move || {
        while let Ok(l) = rx.try_recv() {
            if let Some(j) = l.strip_prefix("ext ").and_then(|a| serde_json::from_str::<serde_json::Value>(a).ok()) {
                ext::deliver(&pv, &j);
            } else if l == "quit" {
                gtk::main_quit();
            }
        }
        glib::ControlFlow::Continue
    });
    let win = gtk::Window::new(gtk::WindowType::Popup);
    win.set_default_size(25, 25);
    win.add(&view);
    let sw: i32 = args.get(5).and_then(|a| a.parse().ok()).unwrap_or(1920);
    let sh: i32 = args.get(6).and_then(|a| a.parse().ok()).unwrap_or(1080);
    let place = move |w: &gtk::Window, pw: i32, ph: i32| {
        let (pw, ph) = ((pw + 2).clamp(25, 800), (ph + 2).clamp(25, 600));
        if let Some(c) = w.child() {
            c.set_size_request(pw, ph);
        }
        w.set_size_request(pw, ph);
        w.resize(pw, ph);
        w.move_((right - pw).clamp(0, (sw - pw).max(0)), top.clamp(0, (sh - ph).max(0)));
        w.queue_draw();
    };
    // Drawn off-screen until the page says how big it is.
    view.set_size_request(800, 600);
    win.resize(800, 600);
    win.move_(-4000, -4000);
    win.show_all();
    let shown = std::rc::Rc::new(std::cell::Cell::new(false));
    let (w2, sh2) = (win.clone(), shown.clone());
    ucm.connect_script_message_received(Some("neoos9"), move |_, r| {
        use javascriptcore::ValueExt;
        let Some(t) = r.js_value().map(|v| v.to_str().to_string()) else { return };
        let n: Vec<i32> = t.split(' ').filter_map(|x| x.parse().ok()).collect();
        if let [w, h] = n[..] {
            place(&w2, w, h);
            if !sh2.get() {
                sh2.set(true);
                grab(&w2);
            }
        }
    });
    // Pages that never report a size still show.
    let (w3, sh3) = (win.clone(), shown.clone());
    glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
        if !sh3.get() {
            sh3.set(true);
            place(&w3, 360, 120);
            grab(&w3);
        }
    });
    fn grab(w: &gtk::Window) {
        // The pointer may still be held by the click that opened us: retry.
        let w = w.clone();
        let tries = std::rc::Rc::new(std::cell::Cell::new(0));
        glib::timeout_add_local(std::time::Duration::from_millis(50), move || {
            tries.set(tries.get() + 1);
            if let (Some(gw), Some(seat)) = (w.window(), gtk::gdk::Display::default().and_then(|d| d.default_seat())) {
                if seat.grab(&gw, gtk::gdk::SeatCapabilities::ALL, true, None, None, None) == gtk::gdk::GrabStatus::Success {
                    return glib::ControlFlow::Break;
                }
            }
            if tries.get() > 40 {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }
    win.connect_button_press_event(|w, ev| {
        let (rx, ry) = ev.root();
        let (ox, oy) = w.position();
        let (ww, wh) = w.size();
        if rx < ox as f64 || ry < oy as f64 || rx >= (ox + ww) as f64 || ry >= (oy + wh) as f64 {
            gtk::main_quit();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    win.connect_key_press_event(|_, ev| {
        if ev.keyval() == gtk::gdk::keys::constants::Escape {
            gtk::main_quit();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    win.connect_grab_broken_event(|_, _| {
        gtk::main_quit();
        glib::Propagation::Proceed
    });
    view.connect_close(|_| gtk::main_quit());
    // Links and new tabs from the menu open in the browser.
    view.connect_create(|_, action| {
        if let Some(uri) = action.clone().request().and_then(|r| r.uri()) {
            emit("newwin", &uri);
        }
        gtk::main_quit();
        None
    });
    view.load_uri(&url);
    gtk::main();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|a| a == "--popup").unwrap_or(false) {
        return popup(&args);
    }
    if args.get(1).map(|a| a == "--exthost").unwrap_or(false) {
        return ext::host();
    }
    let Some(socket) = args.get(1).and_then(|s| s.parse::<u64>().ok()) else {
        eprintln!("usage: neoos9-webview <socket window id> [url]");
        std::process::exit(2);
    };
    let first = args.get(2).cloned();
    if let Ok(d) = std::env::var("NEOOS9_DL_DIR") {
        *DL_DIR.lock().unwrap() = Some(d.into());
    }
    if gtk::init().is_err() {
        eprintln!("neoos9-webview: GTK could not start");
        std::process::exit(1);
    }

    // Cookies and site data persist across windows and sessions.
    let _ = std::fs::create_dir_all(data_dir());
    let mgr = WebsiteDataManager::builder().base_data_directory(data_dir().to_string_lossy().to_string()).base_cache_directory(cache_dir().to_string_lossy().to_string()).build();
    let ctx = WebContext::with_website_data_manager(&mgr);
    ext::scheme(&ctx);
    if let Some(cm) = mgr.cookie_manager() {
        cm.set_persistent_storage(&data_dir().join("cookies.sqlite").to_string_lossy(), CookiePersistentStorage::Sqlite);
    }
    ctx.set_favicon_database_directory(Some(&cache_dir().join("icons").to_string_lossy()));
    // Downloads: reported as "dl start|prog|done|fail ID …"; "dlcancel ID" stops one.
    let downloads: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<u32, Download>>> = Default::default();
    let next_id = std::rc::Rc::new(std::cell::Cell::new(1u32));
    let dls = downloads.clone();
    ctx.connect_download_started(move |_, dl| {
        let id = next_id.get();
        next_id.set(id + 1);
        dls.borrow_mut().insert(id, dl.clone());
        dl.connect_decide_destination(move |d, suggested| {
            let p = download_path(suggested);
            d.set_destination(&format!("file://{}", p.to_string_lossy()));
            let url = d.request().and_then(|r| r.uri()).map(|u| u.to_string()).unwrap_or_default();
            emit("dl", &format!("start {id} {}\t{url}", p.to_string_lossy()));
            true
        });
        let last = std::rc::Rc::new(std::cell::Cell::new(std::time::Instant::now()));
        dl.connect_received_data(move |d, _| {
            if last.get().elapsed().as_millis() > 250 {
                last.set(std::time::Instant::now());
                let total = d.response().map(|r| r.content_length()).unwrap_or(0);
                emit("dl", &format!("prog {id} {:.4} {} {}", d.estimated_progress(), d.received_data_length(), total));
            }
        });
        let dls2 = dls.clone();
        dl.connect_finished(move |_| {
            emit("dl", &format!("done {id}"));
            dls2.borrow_mut().remove(&id);
        });
        dl.connect_failed(move |_, e| emit("dl", &format!("fail {id} {}", e.message())));
    });

    let ucm = UserContentManager::new();
    ext::load(&ucm, "page");
    ext::connect(&ucm);
    ext::dnr_load_all(&ucm);
    let view = WebView::builder().web_context(&ctx).user_content_manager(&ucm).build();
    if let Some(s) = webkit2gtk::WebViewExt::settings(&view) {
        s.set_enable_javascript(std::env::var("NEOOS9_JS").map(|v| v != "0").unwrap_or(true));
        s.set_enable_developer_extras(true);
        s.set_enable_smooth_scrolling(true);
        s.set_enable_write_console_messages_to_stdout(std::env::var("NEOOS9_DEBUG").is_ok());
        if first.as_deref().map(|u| u.starts_with("chrome-extension://")).unwrap_or(false) {
            view.set_cors_allowlist(&["http://*/*", "https://*/*"]);
        }
    }

    view.connect_title_notify(|v| emit("title", v.title().as_deref().unwrap_or("")));
    view.connect_uri_notify(|v| emit("uri", v.uri().as_deref().unwrap_or("")));
    view.connect_estimated_load_progress_notify(|v| emit("progress", &format!("{:.3}", v.estimated_load_progress())));
    view.connect_is_loading_notify(|v| emit("loading", if v.is_loading() { "1" } else { "0" }));
    view.connect_load_changed(|v, ev| {
        emit("nav", &format!("{} {}", v.can_go_back() as u8, v.can_go_forward() as u8));
        if ev == LoadEvent::Committed {
            let secure = v.uri().map(|u| u.starts_with("https:")).unwrap_or(false) && v.tls_info().map(|(_, f)| f.is_empty()).unwrap_or(false);
            emit("secure", if secure { "1" } else { "0" });
        }
    });
    view.connect_load_failed(|_, _, uri, err| {
        emit("status", &format!("Couldn't open {uri}: {}", err.message()));
        false
    });
    view.connect_mouse_target_changed(|_, hit, _| {
        let link = if hit.context_is_link() { hit.link_uri().map(|s| s.to_string()).unwrap_or_default() } else { String::new() };
        emit("hover", &link);
    });
    // Links that want a new window go to a new browser window.
    view.connect_create(|_, action| {
        let a = action.clone();
        if let Some(uri) = a.request().and_then(|r| r.uri()) {
            emit("newwin", &uri);
        }
        None
    });
    // Things WebKit can't show are downloaded.
    view.connect_decide_policy(|_, decision, ty| {
        match ty {
            PolicyDecisionType::Response => {
                if let Some(r) = decision.downcast_ref::<ResponsePolicyDecision>() {
                    if !r.is_mime_type_supported() {
                        r.download();
                        return true;
                    }
                }
            }
            PolicyDecisionType::NewWindowAction => {
                if let Some(n) = decision.downcast_ref::<NavigationPolicyDecision>() {
                    if let Some(uri) = n.navigation_action().and_then(|a| a.request()).and_then(|r| r.uri()) {
                        emit("newwin", &uri);
                        n.ignore();
                        return true;
                    }
                }
            }
            _ => {}
        }
        false
    });
    // File inputs: NeoOS's own Open dialog, in the browser window.
    let chooser: std::rc::Rc<std::cell::RefCell<Option<FileChooserRequest>>> = Default::default();
    let ch = chooser.clone();
    view.connect_run_file_chooser(move |_, req| {
        if let Some(old) = ch.borrow_mut().take() {
            old.cancel();
        }
        let types: Vec<String> = req.mime_types().iter().map(|m| m.to_string()).collect();
        emit("choose", &format!("{} {}", req.selects_multiple() as u8, types.join(",")));
        *ch.borrow_mut() = Some(req.clone());
        true
    });
    // Clicking into the page gives it the keyboard.
    view.connect_button_press_event(|_, _| {
        emit("focus", "");
        glib::Propagation::Proceed
    });

    let plug = gtk::Plug::new(socket as _);
    plug.add(&view);
    // X sends keys to the window under the pointer, so this view gets them
    // directly while the mouse is over it. Keys that belong to the browser
    // (its ⌘-shortcuts, or everything while its Location field is typing)
    // go back to it; keys it forwards to us arrive as synthetic events and
    // go to the page.
    let kbd = std::rc::Rc::new(std::cell::Cell::new(true));
    let gate = |kbd: std::rc::Rc<std::cell::Cell<bool>>, press: bool| {
        move |_: &gtk::Plug, ev: &gtk::gdk::EventKey| {
            if ev.is_send_event() {
                return glib::Propagation::Proceed;
            }
            let st = ev.state();
            let cmd = st.intersects(gtk::gdk::ModifierType::CONTROL_MASK | gtk::gdk::ModifierType::SUPER_MASK | gtk::gdk::ModifierType::MOD4_MASK);
            let ch = ev.keyval().to_lower().to_unicode().unwrap_or('\0');
            if (cmd && OWN_KEYS.contains(&ch)) || !kbd.get() {
                emit("key", &format!("{} {} {}", press as u8, ev.hardware_keycode(), st.bits()));
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        }
    };
    plug.connect_key_press_event(gate(kbd.clone(), true));
    plug.connect_key_release_event(gate(kbd.clone(), false));
    plug.connect_destroy(|_| gtk::main_quit());
    plug.show_all();
    emit("plug", &plug.id().to_string());

    if let Some(u) = first {
        view.load_uri(&u);
    }

    // Commands from the browser window.
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(l) = line else { break };
            if tx.send(l).is_err() {
                break;
            }
        }
        let _ = tx.send("quit".into());
    });
    let v = view.clone();
    let kb = kbd.clone();
    let dls = downloads.clone();
    let mgr2 = mgr.clone();
    let ch = chooser.clone();
    glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
        while let Ok(l) = rx.try_recv() {
            let (cmd, arg) = l.split_once(' ').unwrap_or((l.as_str(), ""));
            match cmd {
                "load" => v.load_uri(arg),
                "back" => v.go_back(),
                "download" => {
                    let _ = v.download_uri(arg);
                }
                "forward" => v.go_forward(),
                "reload" => v.reload(),
                "stop" => v.stop_loading(),
                "zoom" => v.set_zoom_level(arg.parse().unwrap_or(1.0)),
                "edit" => v.execute_editing_command(arg),
                "kbd" => kb.set(arg == "1"),
                "exts" => {
                    ext::load(&ucm, "page");
                    ext::dnr_load_all(&ucm);
                }
                "ext" => {
                    if let Ok(j) = serde_json::from_str::<serde_json::Value>(arg) {
                        match j["k"].as_str() {
                            Some("dnrload") => ext::dnr_load(&ucm, j["ext"].as_str().unwrap_or("")),
                            Some("reloadexts") => ext::load(&ucm, "page"),
                            _ => ext::deliver(&v, &j),
                        }
                    }
                }
                "chosen" => {
                    if let Some(req) = ch.borrow_mut().take() {
                        let files: Vec<&str> = arg.split('\t').filter(|f| !f.is_empty()).collect();
                        if files.is_empty() {
                            req.cancel();
                        } else {
                            req.select_files(&files);
                        }
                    }
                }
                "dldir" => *DL_DIR.lock().unwrap() = Some(arg.into()),
                "js" => {
                    if let Some(s) = webkit2gtk::WebViewExt::settings(&v) {
                        s.set_enable_javascript(arg == "1");
                    }
                }
                "dlcancel" => {
                    if let Some(d) = arg.parse().ok().and_then(|id: u32| dls.borrow_mut().remove(&id)) {
                        d.cancel();
                    }
                }
                "cleardata" => {
                    mgr2.clear(WebsiteDataTypes::ALL, glib::TimeSpan::from_seconds(0), None::<&gtk::gio::Cancellable>, |_| emit("status", "Cookies and site data were cleared."));
                }
                "find" | "findnext" | "findprev" | "findclear" => {
                    if let Some(fc) = v.find_controller() {
                        match cmd {
                            "find" => fc.search(arg, (FindOptions::CASE_INSENSITIVE | FindOptions::WRAP_AROUND).bits(), 1000),
                            "findnext" => fc.search_next(),
                            "findprev" => fc.search_previous(),
                            _ => fc.search_finish(),
                        }
                    }
                }
                "print" => {
                    let op = webkit2gtk::PrintOperation::new(&v);
                    op.run_dialog(None::<&gtk::Window>);
                }
                "source" => {
                    if let Some(u) = v.uri() {
                        if !u.starts_with("view-source:") {
                            emit("newwin", &format!("view-source:{u}"));
                        }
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
    gtk::main();
}
