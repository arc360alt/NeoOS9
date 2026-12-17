//! Disk Utility: see the disks and their volumes, mount and eject them,
//! check a volume for problems (First Aid) and erase a disk or volume.
//! Reads lsblk; mounting goes through udisks; checking and erasing run as
//! root after asking for your password.

use super::{common_menu, file_menu_close_quit, help_menu};
use neoui::{App, Cx, Key, ListRow, ListState, Menu, TextBuf, Ui, WinId, WindowSpec};
use platinum::{font, icons, Image, Rect, BLACK};
use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
struct Dev {
    path: String,
    name: String,
    size: u64,
    disk: bool,
    fstype: String,
    label: String,
    mount: String,
    model: String,
    removable: bool,
    tran: String,
    used: Option<u64>,
    avail: Option<u64>,
    /// The disk this partition is on (the device itself for disks).
    parent: String,
}

fn human(n: u64) -> String {
    let u = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1000.0 && i < u.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 { format!("{n} B") } else { format!("{v:.1} {}", u[i]) }
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}
fn n(v: &Value, k: &str) -> Option<u64> {
    let x = v.get(k)?;
    x.as_u64().or_else(|| x.as_str().and_then(|s| s.parse().ok()))
}
fn b(v: &Value, k: &str) -> bool {
    v.get(k).map(|x| x.as_bool().unwrap_or(x.as_str() == Some("1") || x.as_u64() == Some(1))).unwrap_or(false)
}

fn scan() -> Vec<Dev> {
    let out = Command::new("lsblk").args(["-J", "-b", "-o", "NAME,PATH,SIZE,TYPE,FSTYPE,LABEL,MOUNTPOINT,MODEL,RM,FSAVAIL,FSUSED,TRAN"]).stdin(Stdio::null()).stderr(Stdio::null()).output();
    let Ok(out) = out else { return vec![] };
    let Ok(j) = serde_json::from_slice::<Value>(&out.stdout) else { return vec![] };
    let mut v = vec![];
    fn walk(x: &Value, parent: &str, v: &mut Vec<Dev>) {
        let ty = s(x, "type");
        if ty == "loop" || ty == "zram" || ty == "ram" {
            return;
        }
        let path = s(x, "path");
        let disk = ty == "disk" || ty == "rom";
        let parent = if disk { path.clone() } else { parent.to_string() };
        v.push(Dev {
            name: s(x, "name"),
            size: n(x, "size").unwrap_or(0),
            disk,
            fstype: s(x, "fstype"),
            label: s(x, "label"),
            mount: s(x, "mountpoint"),
            model: s(x, "model").trim().to_string(),
            removable: b(x, "rm"),
            tran: s(x, "tran"),
            used: n(x, "fsused"),
            avail: n(x, "fsavail"),
            parent: parent.clone(),
            path,
        });
        if let Some(ch) = x.get("children").and_then(|c| c.as_array()) {
            for c in ch {
                walk(c, &parent, v);
            }
        }
    }
    for d in j.get("blockdevices").and_then(|b| b.as_array()).cloned().unwrap_or_default() {
        walk(&d, "", &mut v);
    }
    v
}

/// Mounted somewhere the running system needs.
fn is_system(d: &Dev) -> bool {
    d.fstype == "swap" || d.mount == "[SWAP]" || ["/", "/boot", "/boot/efi", "/efi", "/home", "/usr", "/var"].contains(&d.mount.as_str())
}

/// Run as root with the password; stdout and stderr together.
fn sudo_output(password: &str, args: &[&str]) -> Result<String, String> {
    let mut c = Command::new("sudo").args(["-k", "-S", "-p", ""]).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    if let Some(mut i) = c.stdin.take() {
        let _ = writeln!(i, "{password}");
    }
    let o = c.wait_with_output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr);
    if text.contains("incorrect password") || (text.contains("Sorry, try again") && !o.status.success()) {
        return Err("Sorry, that password isn't right.".into());
    }
    if o.status.success() { Ok(text) } else { Err(text) }
}

/// Formats Erase offers (only those whose tools are installed).
const FORMATS: [(&str, &str, &str); 4] = [("Linux (ext4)", "ext4", "mkfs.ext4"), ("MS-DOS (FAT32)", "vfat", "mkfs.fat"), ("ExFAT", "exfat", "mkfs.exfat"), ("Windows (NTFS)", "ntfs", "mkfs.ntfs")];

fn formats() -> Vec<(&'static str, &'static str, &'static str)> {
    FORMATS.iter().copied().filter(|f| neoui::xdg::which(f.2).is_some() || std::path::Path::new(&format!("/usr/bin/{}", f.2)).exists() || std::path::Path::new(&format!("/sbin/{}", f.2)).exists()).collect()
}

fn clean_label(name: &str, fs: &str) -> String {
    let mut l: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == ' ' || *c == '-' || *c == '_').collect();
    if fs == "vfat" {
        l = l.to_uppercase();
        l.truncate(11);
    } else {
        l.truncate(16);
    }
    if l.trim().is_empty() { "UNTITLED".into() } else { l }
}

/// The shell script that erases `d` as `fs`.
fn erase_script(d: &Dev, devs: &[Dev], fs: &str, label: &str) -> String {
    let mkfs = |dev: &str| match fs {
        "ext4" => format!("mkfs.ext4 -F -L '{label}' {dev}"),
        "vfat" => format!("mkfs.fat -F 32 -n '{label}' {dev}"),
        "exfat" => format!("mkfs.exfat -n '{label}' {dev}"),
        _ => format!("mkfs.ntfs -f -L '{label}' {dev}"),
    };
    let mut sc = String::from("set -e\n");
    // Unmount everything on it first.
    for x in devs.iter().filter(|x| (x.parent == d.path || x.path == d.path) && !x.mount.is_empty()) {
        sc += &format!("umount {} || true\n", x.path);
    }
    if d.disk {
        // A fresh partition table with one partition filling the disk.
        let ty = if fs == "ext4" { "L" } else { "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7" };
        let part = if d.path.chars().last().map(|c| c.is_ascii_digit()).unwrap_or(false) { format!("{}p1", d.path) } else { format!("{}1", d.path) };
        sc += &format!("wipefs -a {dev}\nprintf 'label: gpt\\n,,{ty}\\n' | sfdisk --quiet {dev}\nudevadm settle || sleep 2\n{}\n", mkfs(&part), dev = d.path);
    } else {
        sc += &format!("wipefs -a {}\n{}\n", d.path, mkfs(&d.path));
    }
    sc
}

enum Sheet {
    None,
    Erase { name: TextBuf, fmt: usize },
    Password { what: String, script: Vec<String>, pass: TextBuf, msg: String },
}

pub struct DiskUtil {
    win: WinId,
    devs: Vec<Dev>,
    list: ListState,
    sheet: Sheet,
    /// The last First Aid / Erase result.
    report: Option<String>,
    busy: Arc<Mutex<Option<(String, Option<Result<String, String>>)>>>,
    icons: (Image, Image, Image),
}

pub fn run() {
    neoui::run("Disk Utility", "NeoOS9-DiskUtility", icons::icon("app-disksetup", 32), |cx| {
        let win = cx.open_window(WindowSpec::new("Disk Utility", 620, 420).min(520, 340).at(150, 90));
        cx.set_timer(3000);
        DiskUtil { win, devs: scan(), list: ListState { selected: Some(0), top: 0 }, sheet: Sheet::None, report: None, busy: Arc::new(Mutex::new(None)), icons: (icons::icon_or_doc("disk", 16), icons::icon_or_doc("floppy", 16), icons::icon_or_doc("optical", 16)) }
    });
}

impl DiskUtil {
    fn run_root(&mut self, cx: &Cx, what: String, args: Vec<String>, password: String) {
        *self.busy.lock().unwrap() = Some((what, None));
        let busy = self.busy.clone();
        let waker = cx.waker(self.win);
        std::thread::spawn(move || {
            let a: Vec<&str> = args.iter().map(String::as_str).collect();
            let r = sudo_output(&password, &a);
            if let Some(b) = busy.lock().unwrap().as_mut() {
                b.1 = Some(r);
            }
            waker.wake();
        });
    }

    fn udisks(&mut self, cx: &mut Cx, args: &[&str]) {
        let o = Command::new("udisksctl").args(args).stdin(Stdio::null()).output();
        match o {
            Ok(o) if o.status.success() => {}
            Ok(o) => {
                let e = String::from_utf8_lossy(&o.stderr).to_string();
                let win = self.win;
                cx.alert(Some(win), "err", "stop", "Disk Utility couldn't do that.", e.lines().last().unwrap_or(""), &["OK"]);
            }
            Err(_) => {
                let win = self.win;
                cx.alert(Some(win), "err", "stop", "udisks isn't installed.", "Install udisks2 to mount and eject disks.", &["OK"]);
            }
        }
        self.devs = scan();
    }
}

impl App for DiskUtil {
    fn tick(&mut self, cx: &mut Cx) {
        if matches!(self.sheet, Sheet::None) && self.busy.lock().unwrap().is_none() {
            let sel = self.list.selected.and_then(|i| self.devs.get(i)).map(|d| d.path.clone());
            self.devs = scan();
            if let Some(p) = sel {
                self.list.selected = self.devs.iter().position(|d| d.path == p).or(Some(0));
            }
            cx.redraw(self.win);
        }
        cx.set_timer(3000);
    }

    fn ui(&mut self, ui: &mut Ui) {
        let (w, h) = (ui.w, ui.h);
        // A finished root job.
        let done = {
            let mut b = self.busy.lock().unwrap();
            if b.as_ref().map(|b| b.1.is_some()).unwrap_or(false) { b.take() } else { None }
        };
        if let Some((what, Some(r))) = done {
            match r {
                Err(e) if e.contains("password isn't right") => {
                    if let Sheet::Password { msg, pass, .. } = &mut self.sheet {
                        *msg = e;
                        pass.set("");
                    }
                }
                r => {
                    self.sheet = Sheet::None;
                    let text = match r { Ok(t) => format!("{what}: done.\n\n{t}"), Err(t) => format!("{what}: there was a problem.\n\n{t}") };
                    self.report = Some(text);
                    self.devs = scan();
                }
            }
        }
        let busy = self.busy.lock().unwrap().as_ref().map(|b| b.0.clone());
        // The disks and volumes.
        let lw = 230;
        let texts: Vec<String> = self.devs.iter().map(|d| {
            if d.disk {
                let m = if d.model.is_empty() { d.name.clone() } else { d.model.clone() };
                format!("{m} ({})", human(d.size))
            } else {
                let l = if d.label.is_empty() { d.name.clone() } else { d.label.clone() };
                format!("    {l}")
            }
        }).collect();
        let (di, fi, oi) = (&self.icons.0, &self.icons.1, &self.icons.2);
        let rows: Vec<ListRow> = self.devs.iter().zip(&texts).map(|(d, t)| {
            let ic = if d.tran == "usb" || d.removable { fi } else if d.name.starts_with("sr") { oi } else { di };
            ListRow { text: t, icon: Some(ic), enabled: true }
        }).collect();
        let before = self.list.selected;
        ui.list(Rect::new(10, 10, lw, h - 20), &rows, &mut self.list);
        if self.list.selected != before {
            self.report = None;
        }
        let Some(d) = self.list.selected.and_then(|i| self.devs.get(i)).cloned() else {
            ui.small(lw + 24, 30, "No disks found.");
            return;
        };
        // Details.
        let x = lw + 24;
        let ic = if d.tran == "usb" || d.removable { icons::icon("floppy", 32) } else { icons::icon("disk", 32) };
        if let Some(i) = ic {
            ui.image(&i, x, 12);
        }
        let title = if d.disk { if d.model.is_empty() { d.name.clone() } else { d.model.clone() } } else if d.label.is_empty() { d.name.clone() } else { d.label.clone() };
        font::system().draw(ui.c, x + 44, 26, &font::system().truncate(&title, w - x - 60), BLACK);
        ui.small(x + 44, 42, &format!("{} — {}", d.path, human(d.size)));
        let mut lines: Vec<(String, String)> = vec![];
        lines.push(("Kind".into(), if d.disk { format!("{} disk", if d.removable || d.tran == "usb" { "Removable" } else { "Internal" }) } else { "Volume".into() }));
        if !d.tran.is_empty() {
            lines.push(("Connection".into(), d.tran.to_uppercase()));
        }
        if !d.fstype.is_empty() {
            lines.push(("Format".into(), d.fstype.clone()));
        }
        lines.push(("Mounted at".into(), if d.mount.is_empty() { "Not mounted".into() } else { d.mount.clone() }));
        if let (Some(u), Some(a)) = (d.used, d.avail) {
            lines.push(("Used".into(), human(u)));
            lines.push(("Available".into(), human(a)));
        }
        let mut y = 72;
        if self.report.is_none() {
            for (k, v) in &lines {
                ui.label_bold(x, y, &format!("{k}:"));
                ui.label(x + 100, y, &font::system().truncate(v, w - x - 110));
                y += 20;
            }
            if let (Some(u), Some(a)) = (d.used, d.avail) {
                let frac = u as f32 / (u + a).max(1) as f32;
                ui.progress(x, y, w - x - 16, frac);
                y += 24;
            }
        } else if let Some(r) = &self.report {
            ui.group(Rect::new(x, 60, w - x - 12, h - 110), "Results");
            let f = font::views();
            let mut yy = 84;
            for l in r.lines().flat_map(|l| f.wrap(l, w - x - 36)).take(((h - 130 - 24) / 13).max(1) as usize) {
                ui.small(x + 12, yy, &l);
                yy += 13;
            }
        }
        let _ = y;
        // Actions.
        let by = h - 34;
        let idle = busy.is_none() && matches!(self.sheet, Sheet::None);
        let mountable = !d.fstype.is_empty() && d.fstype != "swap" && !d.disk || (d.disk && !d.fstype.is_empty());
        let win = self.win;
        if d.mount.is_empty() {
            if ui.button_ex(Rect::new(x, by, 84, 20), "Mount", false, idle && mountable) {
                self.udisks(ui.cx, &["mount", "-b", &d.path]);
            }
        } else if ui.button_ex(Rect::new(x, by, 84, 20), "Unmount", false, idle && !is_system(&d)) {
            self.udisks(ui.cx, &["unmount", "-b", &d.path]);
        }
        let disk = self.devs.iter().find(|x| x.path == d.parent).cloned().unwrap_or(d.clone());
        if ui.button_ex(Rect::new(x + 92, by, 70, 20), "Eject", false, idle && (disk.removable || disk.tran == "usb")) {
            for v in self.devs.clone().iter().filter(|v| v.parent == disk.path && !v.mount.is_empty()) {
                let _ = Command::new("udisksctl").args(["unmount", "-b", &v.path]).stdin(Stdio::null()).output();
            }
            self.udisks(ui.cx, &["power-off", "-b", &disk.path]);
        }
        if ui.button_ex(Rect::new(x + 170, by, 84, 20), "First Aid", false, idle && !d.disk && !d.fstype.is_empty() && d.fstype != "swap") {
            let what = format!("First Aid on {}", if d.label.is_empty() { &d.name } else { &d.label });
            self.sheet = Sheet::Password { what, script: vec!["fsck".into(), "-n".into(), d.path.clone()], pass: TextBuf::new(""), msg: String::new() };
        }
        let system = self.devs.iter().any(|v| (v.parent == d.path || v.path == d.path) && is_system(v)) || is_system(&d);
        if ui.button_ex(Rect::new(w - 96, by, 84, 20), "Erase…", false, idle && !system && !formats().is_empty()) {
            self.sheet = Sheet::Erase { name: TextBuf::new("Untitled"), fmt: 0 };
        }
        if system {
            ui.small(x, by - 8, "This disk holds the running system, so it can't be erased.");
        }
        // Sheets: erase options, then the password.
        let sheet_r = Rect::new(x - 4, h - 150, w - x - 4, 110);
        let mut next: Option<Sheet> = None;
        let mut start: Option<(String, Vec<String>, String)> = None;
        match &mut self.sheet {
            Sheet::None => {}
            Sheet::Erase { name, fmt } => {
                ui.c.fill(sheet_r, platinum::gray(0xD));
                ui.c.outline(sheet_r, BLACK);
                let what = if d.disk { "Erase the whole disk (all its volumes):" } else { "Erase this volume:" };
                ui.label_bold(sheet_r.x + 10, sheet_r.y + 18, what);
                ui.label(sheet_r.x + 10, sheet_r.y + 44, "Name:");
                ui.text_field(Rect::new(sheet_r.x + 70, sheet_r.y + 28, 150, 22), name);
                ui.label(sheet_r.x + 10, sheet_r.y + 72, "Format:");
                let fm = formats();
                let opts: Vec<String> = fm.iter().map(|f| f.0.to_string()).collect();
                ui.popup(Rect::new(sheet_r.x + 70, sheet_r.y + 57, 150, 20), &opts, fmt);
                if ui.button(Rect::new(sheet_r.right() - 170, sheet_r.bottom() - 28, 76, 20), "Cancel") || ui.key(Key::Escape) {
                    next = Some(Sheet::None);
                } else if ui.button_ex(Rect::new(sheet_r.right() - 86, sheet_r.bottom() - 28, 76, 20), "Erase", true, true) {
                    let fs = fm[(*fmt).min(fm.len() - 1)].1;
                    let label = clean_label(&name.text, fs);
                    let script = erase_script(&d, &self.devs, fs, &label);
                    ui.cx.alert(Some(win), "confirm-erase", "caution", &format!("Erase “{title}”?"), "Everything on it will be lost for good. This can't be undone.", &["Cancel", "Erase"]);
                    next = Some(Sheet::Password { what: format!("Erasing {title}"), script: vec!["sh".into(), "-c".into(), script], pass: TextBuf::new(""), msg: "confirm".into() });
                }
            }
            Sheet::Password { what, script, pass, msg } => {
                if msg != "confirm" {
                    ui.c.fill(sheet_r, platinum::gray(0xD));
                    ui.c.outline(sheet_r, BLACK);
                    ui.label_bold(sheet_r.x + 10, sheet_r.y + 18, &format!("{what} needs your password."));
                    ui.label(sheet_r.x + 10, sheet_r.y + 48, "Password:");
                    let pr = Rect::new(sheet_r.x + 84, sheet_r.y + 32, 160, 22);
                    ui.focus_field(pr);
                    let enter = ui.password_field(pr, pass).enter;
                    ui.small(sheet_r.x + 10, sheet_r.y + 72, &msg.clone());
                    if let Some(b) = &busy {
                        ui.small(sheet_r.x + 10, sheet_r.bottom() - 12, &format!("{b}…"));
                        ui.cx.redraw_in(win, 300);
                    }
                    if ui.button_ex(Rect::new(sheet_r.right() - 170, sheet_r.bottom() - 28, 76, 20), "Cancel", false, busy.is_none()) || ui.key(Key::Escape) {
                        next = Some(Sheet::None);
                    } else if (ui.button_ex(Rect::new(sheet_r.right() - 86, sheet_r.bottom() - 28, 76, 20), "OK", true, busy.is_none()) || enter) && busy.is_none() {
                        start = Some((what.clone(), script.clone(), pass.text.clone()));
                        msg.clear();
                    }
                }
            }
        }
        if let Some(n) = next {
            self.sheet = n;
        }
        if let Some((wt, sc, pw)) = start {
            let cx = &*ui.cx;
            self.run_root(cx, wt, sc, pw);
        }
    }

    fn alert_result(&mut self, _cx: &mut Cx, tag: &str, button: usize) {
        if tag == "confirm-erase" {
            if button == 1 {
                if let Sheet::Password { msg, .. } = &mut self.sheet {
                    msg.clear();
                }
            } else {
                self.sheet = Sheet::None;
            }
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![file_menu_close_quit(), neoui::std_menus::edit(false, false, true), help_menu("Disk Utility")]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        common_menu(cx, win, id, "Disk Utility", "Mount, check and erase disks.");
    }
}
