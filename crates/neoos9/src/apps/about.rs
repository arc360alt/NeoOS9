//! About This Computer, and the System Profiler.

use super::{common_menu, output};
use crate::fsops;
use neoui::{App, Cx, Menu, Ui, WinId, WindowSpec};
use platinum::widgets as pw;
use platinum::{font, gray, icons, Rect, BLACK, WHITE};
use std::collections::HashMap;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn read(p: &str) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

/// (total, available, swap total, swap free) in bytes.
pub fn meminfo() -> (u64, u64, u64, u64) {
    let t = read("/proc/meminfo");
    let get = |k: &str| t.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) * 1024;
    (get("MemTotal:"), get("MemAvailable:"), get("SwapTotal:"), get("SwapFree:"))
}

pub fn os_name() -> String {
    let t = read("/etc/os-release");
    t.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|v| v.trim_matches('"').to_string()).unwrap_or_else(|| "Linux".into())
}

pub fn cpu_model() -> String {
    let t = read("/proc/cpuinfo");
    t.lines().find(|l| l.starts_with("model name") || l.starts_with("Hardware") || l.starts_with("Model")).and_then(|l| l.split_once(':')).map(|(_, v)| v.trim().to_string()).unwrap_or_else(|| std::env::consts::ARCH.to_string())
}

pub fn cpu_count() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
}

fn uptime() -> String {
    let secs = read("/proc/uptime").split_whitespace().next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) as u64;
    let (d, h, m) = (secs / 86400, secs / 3600 % 24, secs / 60 % 60);
    if d > 0 {
        format!("{d} day{}, {h}:{m:02}", if d == 1 { "" } else { "s" })
    } else {
        format!("{h}:{m:02}")
    }
}

fn kernel() -> String {
    read("/proc/sys/kernel/osrelease").trim().to_string()
}

fn hostname() -> String {
    read("/proc/sys/kernel/hostname").trim().to_string()
}

fn gb(b: u64) -> String {
    let g = b as f64 / 1_073_741_824.0;
    if g >= 1.0 {
        format!("{g:.1} GB")
    } else {
        format!("{} MB", b / 1_048_576)
    }
}

/// Memory per program (summed by command name), largest first.
fn programs() -> Vec<(String, u64)> {
    let mut m: HashMap<String, u64> = HashMap::new();
    let page = 4096u64;
    let uid = unsafe { libc::getuid() };
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let base = e.path();
            use std::os::unix::fs::MetadataExt;
            if std::fs::metadata(&base).map(|m| m.uid() != uid).unwrap_or(true) {
                continue;
            }
            let comm = std::fs::read_to_string(base.join("comm")).unwrap_or_default().trim().to_string();
            let rss = std::fs::read_to_string(base.join("statm")).ok().and_then(|s| s.split_whitespace().nth(1).and_then(|v| v.parse::<u64>().ok())).unwrap_or(0) * page;
            if rss > 0 && !comm.is_empty() {
                *m.entry(comm).or_default() += rss;
            }
        }
    }
    let mut v: Vec<(String, u64)> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    v
}

pub struct About {
    progs: Vec<(String, u64)>,
    mem: (u64, u64, u64, u64),
    profiler: bool,
    tab: usize,
    cache: HashMap<usize, Vec<(String, String)>>,
}

pub fn run(profiler: bool) {
    let (name, class, icon) = if profiler { ("System Profiler", "NeoOS9-Profiler", "ext-chip") } else { ("About This Computer", "NeoOS9-About", "neo-logo") };
    neoui::run(name, class, icons::icon(icon, 32), move |cx| {
        if profiler {
            cx.open_window(WindowSpec::new("System Profiler", 520, 400).min(400, 300).at(120, 70));
        } else {
            cx.open_window(WindowSpec::new("About This Computer", 480, 300).fixed().at(140, 80));
        }
        cx.set_timer(2000);
        About { progs: programs(), mem: meminfo(), profiler, tab: 0, cache: HashMap::new() }
    });
}

impl About {
    fn about_ui(&mut self, ui: &mut Ui) {
        let w = ui.w;
        let f = font::system();
        ui.fill(Rect::new(0, 0, w, ui.h), WHITE);
        ui.image(&icons::logo(64), 20, 14);
        // The big "NeoOS 9" wordmark.
        let big = "NeoOS 9";
        let mut x = 100;
        for ch in big.chars() {
            let s = ch.to_string();
            // Draw at 2x by scaling a tiny canvas.
            let cw = f.width(&s);
            let mut c = platinum::Canvas::new(cw.max(1), 18);
            c.clear(WHITE);
            f.draw(&mut c, 0, 14, &s, BLACK);
            let img = platinum::Image { w: c.w, h: c.h, px: c.px.clone() };
            ui.c.image_scaled(&img, Rect::new(x, 16, cw * 2, 36));
            x += cw * 2;
        }
        let small = font::views();
        small.draw(ui.c, 102, 66, &format!("Version {VERSION}  ·  {}", os_name()), BLACK);
        small.draw(ui.c, 102, 80, &format!("Built-in Memory: {}   Virtual Memory: {}", gb(self.mem.0), if self.mem.2 > 0 { gb(self.mem.2) } else { "Off".into() }), BLACK);
        small.draw(ui.c, 102, 94, &format!("Largest Unused Block: {}", gb(self.mem.1)), BLACK);
        ui.separator(12, w - 12, 106);
        // Memory used by each program, with bars.
        let top = 116;
        let used_max = self.progs.first().map(|p| p.1).unwrap_or(1).max(1);
        let rows = ((ui.h - top - 24) / 17).max(1) as usize;
        for (i, (name, rss)) in self.progs.iter().take(rows).enumerate() {
            let y = top + i as i32 * 17;
            let icon = icons::icon_or_doc("application", 16);
            ui.image(&icon, 14, y);
            small.draw(ui.c, 36, y + 12, &small.truncate(name, 150), BLACK);
            small.draw(ui.c, 196, y + 12, &format!("{} MB", rss / 1_048_576), BLACK);
            let bw = w - 270;
            let r = Rect::new(256, y + 3, bw, 10);
            ui.c.outline(r, BLACK);
            let filled = ((*rss as f64 / used_max as f64) * (bw - 2) as f64) as i32;
            let ac = ui.accent();
            ui.c.fill(Rect::new(r.x + 1, r.y + 1, filled.max(1), r.h - 2), ac.dark);
        }
        small.draw(ui.c, 14, ui.h - 8, "Memory used by your programs", gray(6));
        small.draw(ui.c, w - 14 - small.width("© the NeoOS 9 authors · GPL-3"), ui.h - 8, "© the NeoOS 9 authors · GPL-3", gray(6));
    }

    fn rows_for(&mut self, tab: usize) -> Vec<(String, String)> {
        if let Some(v) = self.cache.get(&tab) {
            return v.clone();
        }
        let mut v: Vec<(String, String)> = vec![];
        match tab {
            0 => {
                v.push(("Desktop".into(), format!("NeoOS 9 version {VERSION}")));
                v.push(("Operating system".into(), os_name()));
                v.push(("Kernel".into(), kernel()));
                v.push(("Computer name".into(), hostname()));
                v.push(("User".into(), std::env::var("USER").unwrap_or_default()));
                v.push(("Time since startup".into(), uptime()));
                v.push(("Display server".into(), std::env::var("DISPLAY").map(|d| format!("X11 ({d})")).unwrap_or_default()));
                v.push(("Shell".into(), std::env::var("SHELL").unwrap_or_default()));
                v.push(("Language".into(), std::env::var("LANG").unwrap_or_default()));
                v.push(("Applications installed".into(), neoui::xdg::applications().len().to_string()));
            }
            1 => {
                v.push(("Processor".into(), cpu_model()));
                v.push(("Processor cores".into(), cpu_count().to_string()));
                v.push(("Architecture".into(), std::env::consts::ARCH.into()));
                let m = meminfo();
                v.push(("Built-in memory".into(), gb(m.0)));
                v.push(("Memory available".into(), gb(m.1)));
                v.push(("Swap".into(), format!("{} ({} free)", gb(m.2), gb(m.3))));
                let vendor = read("/sys/class/dmi/id/sys_vendor").trim().to_string();
                let product = read("/sys/class/dmi/id/product_name").trim().to_string();
                if !product.is_empty() {
                    v.push(("Model".into(), format!("{vendor} {product}").trim().to_string()));
                }
                for l in output("lspci", &[]).lines().filter(|l| l.contains("VGA") || l.contains("3D controller") || l.contains("Audio device") || l.contains("Network controller") || l.contains("Ethernet")) {
                    let (kind, rest) = l.split_once(": ").unwrap_or(("", l));
                    let kind = kind.split_whitespace().skip(1).collect::<Vec<_>>().join(" ");
                    v.push((kind, rest.to_string()));
                }
                if let Ok(rd) = std::fs::read_dir("/sys/class/power_supply") {
                    for e in rd.flatten() {
                        let p = e.path();
                        if let Ok(cap) = std::fs::read_to_string(p.join("capacity")) {
                            let st = std::fs::read_to_string(p.join("status")).unwrap_or_default();
                            v.push(("Battery".into(), format!("{}% ({})", cap.trim(), st.trim())));
                        }
                    }
                }
            }
            2 => {
                for vol in fsops::volumes() {
                    let (free, total) = fsops::disk_space(&vol.mount).unwrap_or((0, 0));
                    v.push((vol.name.clone(), format!("{} free of {} — {}", neoui::xdg::format_size(free), neoui::xdg::format_size(total), vol.mount.display())));
                }
                for l in output("lsblk", &["-dno", "NAME,SIZE,MODEL"]).lines() {
                    let mut it = l.split_whitespace();
                    let name = it.next().unwrap_or("").to_string();
                    let rest: Vec<&str> = it.collect();
                    if !name.starts_with("loop") && !name.starts_with("zram") {
                        v.push((format!("/dev/{name}"), rest.join(" ")));
                    }
                }
            }
            _ => {
                if let Ok(rd) = std::fs::read_dir("/sys/class/net") {
                    let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
                    names.sort();
                    let addrs = output("ip", &["-brief", "address"]);
                    for n in names {
                        let state = read(&format!("/sys/class/net/{n}/operstate")).trim().to_string();
                        let mac = read(&format!("/sys/class/net/{n}/address")).trim().to_string();
                        let ip = addrs.lines().find(|l| l.split_whitespace().next() == Some(&n)).map(|l| l.split_whitespace().skip(2).collect::<Vec<_>>().join("  ")).unwrap_or_default();
                        v.push((n, format!("{state}  {mac}  {ip}")));
                    }
                }
            }
        }
        self.cache.insert(tab, v.clone());
        v
    }

    fn profiler_ui(&mut self, ui: &mut Ui) {
        let (w, h) = (ui.w, ui.h);
        let mut tab = self.tab;
        let pane = ui.tabs(Rect::new(10, 10, w - 20, h - 20), &["System", "Hardware", "Storage", "Network"], &mut tab);
        if tab != self.tab {
            self.tab = tab;
            ui.changed();
        }
        let rows = self.rows_for(self.tab);
        let f = font::views();
        let kw = 150;
        let mut y = pane.y + 20;
        for (k, v) in rows {
            if y > pane.bottom() - 6 {
                break;
            }
            let kx = pane.x + 12 + kw - f.width(&k).min(kw);
            f.draw(ui.c, kx, y, &f.truncate(&k, kw), gray(3));
            let lines = f.wrap(&v, pane.w - kw - 36);
            for (i, l) in lines.iter().enumerate().take(3) {
                f.draw(ui.c, pane.x + 22 + kw, y + i as i32 * 13, l, BLACK);
            }
            y += lines.len().clamp(1, 3) as i32 * 13 + 5;
        }
        let _ = pw::SB;
    }
}

impl App for About {
    fn ui(&mut self, ui: &mut Ui) {
        if self.profiler {
            self.profiler_ui(ui);
        } else {
            self.about_ui(ui);
        }
    }

    fn tick(&mut self, cx: &mut Cx) {
        if !self.profiler {
            self.progs = programs();
            self.mem = meminfo();
            cx.redraw_all();
        }
        cx.set_timer(3000);
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        let mut v = vec![super::file_menu_close_quit(), neoui::std_menus::edit_disabled()];
        if self.profiler {
            v.push(Menu::new("View", vec![neoui::MenuItem::new("p.refresh", "Refresh").key("R")]));
        }
        v.push(super::help_menu(if self.profiler { "System Profiler" } else { "NeoOS 9" }));
        v
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        if id == "p.refresh" {
            self.cache.clear();
            cx.redraw_all();
            return;
        }
        let about = format!("NeoOS 9 version {VERSION}\n\nA desktop environment in the style of the classic Platinum interface, written in Rust. Inspired by ZacOS 9. Free software under the GNU GPL version 3.");
        common_menu(cx, win, id, "NeoOS 9", &about);
    }
}
