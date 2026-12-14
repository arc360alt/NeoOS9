//! Connect to Server (`neoos9 connect [URL]`): mount a network share
//! (smb://, sftp://, ftp://, dav://, nfs://…) through GVFS, open it in
//! Seeker, and remember it in Recent Servers.

use neoui::{App, Cx, Key, ListRow, ListState, Menu, MenuItem, TextBuf, Ui, WinId, WinKind, WindowSpec};
use platinum::{font, icons, theme, Rect, BLACK};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

fn recent_path() -> std::path::PathBuf {
    theme::config_dir().join("recent-servers")
}

pub fn recent() -> Vec<String> {
    std::fs::read_to_string(recent_path()).unwrap_or_default().lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
}

fn remember(url: &str) {
    let mut v = recent();
    v.retain(|u| u != url);
    v.insert(0, url.to_string());
    v.truncate(10);
    let _ = std::fs::create_dir_all(theme::config_dir());
    let _ = std::fs::write(recent_path(), v.join("\n") + "\n");
}

/// The NeoOS menu's Recent Servers submenu.
pub fn menu_items() -> Vec<MenuItem> {
    let mut v: Vec<MenuItem> = recent().iter().map(|u| MenuItem::new(&format!("mb.server:{u}"), u).icon(icons::icon("network-disk", 16))).collect();
    if !v.is_empty() {
        v.push(MenuItem::sep());
    }
    v.push(MenuItem::new("mb.server:", "Connect to Server…"));
    v
}

pub fn open(url: Option<&str>) {
    let exe = neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "neoos9".into());
    let mut a = vec![exe, "connect".into()];
    a.extend(url.filter(|u| !u.is_empty()).map(String::from));
    let _ = neoui::xdg::spawn(&a, None);
}

/// Add smb:// when there's no scheme.
fn normalize(u: &str) -> String {
    let u = u.trim();
    if u.contains("://") { u.to_string() } else { format!("smb://{}", u.trim_start_matches('/')) }
}

/// The folder GVFS mounted it at.
fn local_path(url: &str) -> Option<String> {
    let out = Command::new("gio").args(["info", url]).stderr(Stdio::null()).output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().find_map(|l| l.trim().strip_prefix("local path:").map(|p| p.trim().to_string()))
}

/// Mount; Err((needs_password, message)).
fn mount(url: &str, user: &str, password: Option<&str>) -> Result<(), (bool, String)> {
    let mut c = Command::new("gio").args(["mount", url]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| (false, e.to_string()))?;
    if let Some(mut i) = c.stdin.take() {
        if let Some(p) = password {
            // gio asks for user (and for SMB the domain) before the password.
            let smb = url.starts_with("smb://");
            let _ = if smb { write!(i, "{user}\n\n{p}\n") } else { write!(i, "{p}\n") };
        }
    }
    let out = c.wait_with_output().map_err(|e| (false, e.to_string()))?;
    let err = String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    if out.status.success() || err.contains("already mounted") {
        return Ok(());
    }
    let needs = err.contains("Password") || err.contains("password") || err.contains("User [") || err.contains("Permission denied");
    let msg = err.lines().filter(|l| !l.contains("[") && !l.trim().is_empty() && !l.contains("Password:")).last().unwrap_or("The server couldn't be reached.").trim().replace("gio: ", "");
    Err((needs, msg))
}

struct Dlg {
    win: WinId,
    addr: TextBuf,
    user: TextBuf,
    pass: TextBuf,
    ask_pw: bool,
    list: ListState,
    focused: bool,
    state: Arc<Mutex<(Option<String>, String)>>,
}

pub fn run(args: Vec<String>) {
    let url = args.first().cloned();
    let icon = icons::icon("network-disk", 32).unwrap_or_else(|| icons::icon_or_doc("application", 32));
    neoui::run("Connect to Server", "NeoOS9-Connect", Some(icon), move |cx| {
        let (sw, sh) = cx.x.screen_size();
        let (sw, sh) = (sw / cx.scale, sh / cx.scale);
        let win = cx.open_window(WindowSpec::new("Connect to Server", 440, 330).kind(WinKind::Dialog).fixed().at((sw - 440) / 2, (sh - 330) / 3));
        let user = std::env::var("USER").unwrap_or_default();
        let mut d = Dlg { win, addr: TextBuf::new(url.as_deref().unwrap_or("smb://")), user: TextBuf::new(&user), pass: TextBuf::new(""), ask_pw: false, list: ListState::default(), focused: false, state: Arc::new(Mutex::new((None, String::new()))) };
        if url.is_some() {
            d.connect(cx);
        }
        d
    });
}

impl Dlg {
    fn connect(&mut self, cx: &Cx) {
        let url = normalize(&self.addr.text);
        if url.len() <= "smb://".len() {
            return;
        }
        let (user, pw) = (self.user.text.clone(), self.ask_pw.then(|| self.pass.text.clone()));
        *self.state.lock().unwrap() = (Some(format!("Connecting to {url}…")), String::new());
        let st = self.state.clone();
        let waker = cx.waker(self.win);
        std::thread::spawn(move || {
            let r = mount(&url, &user, pw.as_deref());
            let mut s = st.lock().unwrap();
            s.0 = None;
            match r {
                Ok(()) => {
                    remember(&url);
                    match local_path(&url) {
                        Some(p) => {
                            let exe = neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "neoos9".into());
                            let _ = neoui::xdg::spawn(&[exe, "seeker".into(), p], None);
                            s.1 = "done".into();
                        }
                        None => s.1 = "Connected, but the share has no local folder to open.".into(),
                    }
                }
                Err((true, _)) => s.1 = "password".into(),
                Err((false, m)) => s.1 = m,
            }
            drop(s);
            waker.wake();
        });
    }
}

impl App for Dlg {
    fn ui(&mut self, ui: &mut Ui) {
        let w = ui.w;
        let (busy, result) = self.state.lock().unwrap().clone();
        if result == "done" {
            ui.cx.quit();
            return;
        }
        if result == "password" && !self.ask_pw {
            self.ask_pw = true;
            self.state.lock().unwrap().1 = "Enter your name and password for this server.".into();
        }
        if let Some(i) = icons::icon("network-disk", 32) {
            ui.image(&i, 16, 14);
        }
        font::system().draw(ui.c, 62, 26, "Connect to a file server", BLACK);
        ui.small(62, 42, "smb://server/share, sftp://host/folder, ftp://, dav://, nfs://");
        ui.label(16, 72, "Address:");
        let ar = Rect::new(96, 56, w - 112, 22);
        if !self.focused {
            ui.focus_field(ar);
            self.focused = true;
        }
        let r1 = ui.text_field(ar, &mut self.addr);
        let mut enter = r1.enter;
        let mut y = 90;
        if self.ask_pw {
            ui.label(16, y + 16, "Name:");
            ui.text_field(Rect::new(96, y, 160, 22), &mut self.user);
            ui.label(16, y + 44, "Password:");
            enter |= ui.password_field(Rect::new(96, y + 28, 160, 22), &mut self.pass).enter;
            y += 60;
        }
        ui.label(16, y + 14, "Recent Servers:");
        let rec = recent();
        let rows: Vec<ListRow> = rec.iter().map(|u| ListRow { text: u, icon: None, enabled: true }).collect();
        let lr = Rect::new(16, y + 22, w - 32, (ui.h - 50 - (y + 22)).max(40));
        let resp = ui.list(lr, &rows, &mut self.list);
        if resp.changed || resp.clicked.is_some() {
            if let Some(u) = self.list.selected.and_then(|i| rec.get(i)) {
                self.addr.set(u);
            }
        }
        if resp.activated.is_some() {
            enter = true;
        }
        let msg = busy.clone().unwrap_or(if result == "password" { String::new() } else { result });
        ui.small(16, ui.h - 38, &font::views().truncate(&msg, w - 32));
        let idle = busy.is_none();
        if ui.button(Rect::new(w - 196, ui.h - 30, 84, 20), "Cancel") || ui.key(Key::Escape) {
            ui.cx.quit();
            return;
        }
        if (ui.button_ex(Rect::new(w - 102, ui.h - 30, 86, 20), "Connect", true, idle) || enter) && idle {
            let cx = &*ui.cx;
            self.connect(cx);
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![crate::apps::file_menu_close_quit(), neoui::std_menus::edit(false, false, true)]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        crate::apps::common_menu(cx, win, id, "Connect to Server", "Open shared folders on other computers.");
    }
}
