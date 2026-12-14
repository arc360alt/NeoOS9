//! Printing through CUPS: the Print dialog (`neoos9 print FILE [--title T]
//! [--delete]`), which apps open with `print_text` / `print_file`, and the
//! Printers control panel (`neoos9 panel printers`).

use crate::apps::output;
use neoui::{App, Cx, Key, ListRow, ListState, Menu, TextBuf, Ui, WinId, WinKind, WindowSpec};
use platinum::{font, icons, Rect, BLACK};
use std::path::{Path, PathBuf};

pub fn available() -> bool {
    neoui::xdg::which("lp").is_some() && neoui::xdg::which("lpstat").is_some()
}

/// Printers: (name, status text, default?).
pub fn printers() -> Vec<(String, String, bool)> {
    let def = output("lpstat", &["-d"]).split(':').nth(1).map(|s| s.trim().to_string()).unwrap_or_default();
    let mut v = vec![];
    for l in output("lpstat", &["-p"]).lines() {
        let Some(rest) = l.strip_prefix("printer ") else { continue };
        let name = rest.split_whitespace().next().unwrap_or("").to_string();
        let status = if rest.contains("disabled") {
            "Stopped"
        } else if rest.contains("printing") {
            "Printing"
        } else {
            "Ready"
        };
        v.push((name.clone(), status.to_string(), name == def));
    }
    v
}

fn exe() -> String {
    neoui::xdg::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| "neoos9".into())
}

/// Open the Print dialog for a file.
pub fn print_file(path: &Path, title: &str) {
    let _ = neoui::xdg::spawn(&[exe(), "print".into(), path.to_string_lossy().to_string(), "--title".into(), title.into()], None);
}

/// Open the Print dialog for some text (written to a temporary file the
/// dialog removes).
pub fn print_text(title: &str, text: &str) {
    let dir = std::env::temp_dir().join(format!("neoos9-print-{}", unsafe { libc::getuid() }));
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join(format!("{}-{}.txt", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)));
    if std::fs::write(&p, text).is_ok() {
        let _ = neoui::xdg::spawn(&[exe(), "print".into(), p.to_string_lossy().to_string(), "--title".into(), title.into(), "--delete".into()], None);
    }
}

fn lp_err(out: std::io::Result<std::process::Output>) -> Result<(), String> {
    let out = out.map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().replace("lp: ", ""))
    }
}

// ---- the Print dialog --------------------------------------------------------------------------

struct Dialog {
    win: WinId,
    file: PathBuf,
    title: String,
    delete: bool,
    printers: Vec<(String, String, bool)>,
    sel: usize,
    copies: TextBuf,
    all: usize,
    from: TextBuf,
    to: TextBuf,
    error: String,
}

pub fn run_dialog(args: Vec<String>) {
    let Some(file) = args.first().map(PathBuf::from) else {
        eprintln!("usage: neoos9 print FILE [--title TITLE] [--delete]");
        std::process::exit(2);
    };
    let title = args.iter().position(|a| a == "--title").and_then(|i| args.get(i + 1)).cloned().unwrap_or_else(|| file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
    let delete = args.iter().any(|a| a == "--delete");
    let icon = icons::icon("printer", 32).unwrap_or_else(|| icons::icon_or_doc("application", 32));
    neoui::run("Print", "NeoOS9-Print", Some(icon), move |cx| {
        let (sw, sh) = cx.x.screen_size();
        let (sw, sh) = (sw / cx.scale, sh / cx.scale);
        let win = cx.open_window(WindowSpec::new("Print", 420, 230).kind(WinKind::Dialog).fixed().at((sw - 420) / 2, (sh - 230) / 3));
        let printers = if available() { printers() } else { vec![] };
        let sel = printers.iter().position(|p| p.2).unwrap_or(0);
        Dialog { win, file, title, delete, printers, sel, copies: TextBuf::new("1"), all: 0, from: TextBuf::new("1"), to: TextBuf::new("1"), error: String::new() }
    });
}

impl Dialog {
    fn finish(&self, cx: &mut Cx) {
        if self.delete {
            let _ = std::fs::remove_file(&self.file);
        }
        cx.quit();
    }

    fn print(&mut self) -> Result<(), String> {
        let (name, ..) = self.printers.get(self.sel).ok_or("Choose a printer.")?;
        let copies: u32 = self.copies.text.trim().parse().ok().filter(|&n| (1..=999).contains(&n)).ok_or("The number of copies must be between 1 and 999.")?;
        let mut cmd = std::process::Command::new("lp");
        cmd.args(["-d", name, "-n", &copies.to_string(), "-t", &self.title]);
        if self.all == 1 {
            let (a, b): (u32, u32) = (self.from.text.trim().parse().map_err(|_| "Check the page numbers.")?, self.to.text.trim().parse().map_err(|_| "Check the page numbers.")?);
            cmd.args(["-P", &format!("{}-{}", a.min(b), a.max(b))]);
        }
        cmd.arg(&self.file);
        lp_err(cmd.output())
    }
}

impl App for Dialog {
    fn ui(&mut self, ui: &mut Ui) {
        let w = ui.w;
        if let Some(i) = icons::icon("printer", 32) {
            ui.image(&i, 16, 14);
        }
        let f = font::system();
        f.draw(ui.c, 62, 26, &f.truncate(&format!("Print “{}”", self.title), w - 80), BLACK);
        if self.printers.is_empty() {
            ui.small(62, 46, if available() { "No printers are set up yet." } else { "Printing needs CUPS (the cups package)." });
            if ui.button_ex(Rect::new(w - 216, ui.h - 32, 110, 20), "Printers…", false, available()) {
                crate::catalog::launch("panel:printers");
                self.finish(ui.cx);
                return;
            }
            if ui.default_button(Rect::new(w - 96, ui.h - 32, 80, 20), "OK") || ui.key(Key::Escape) || ui.key(Key::Enter) {
                self.finish(ui.cx);
            }
            return;
        }
        ui.label(62, 62, "Printer:");
        let names: Vec<String> = self.printers.iter().map(|p| format!("{}{}", p.0.replace('_', " "), if p.1 == "Ready" { String::new() } else { format!(" ({})", p.1) })).collect();
        ui.popup(Rect::new(140, 48, w - 156, 20), &names, &mut self.sel);
        ui.label(62, 94, "Copies:");
        ui.text_field(Rect::new(140, 78, 50, 22), &mut self.copies);
        ui.label(62, 126, "Pages:");
        ui.radio_group(140, 114, 22, &["All", "From:"], &mut self.all);
        if self.all == 1 {
            ui.text_field(Rect::new(200, 132, 44, 22), &mut self.from);
            ui.label(252, 148, "to:");
            ui.text_field(Rect::new(276, 132, 44, 22), &mut self.to);
        }
        if !self.error.is_empty() {
            ui.small(16, ui.h - 46, &font::views().truncate(&self.error, w - 32));
        }
        if ui.button(Rect::new(w - 186, ui.h - 32, 80, 20), "Cancel") || ui.key(Key::Escape) {
            self.finish(ui.cx);
            return;
        }
        if ui.default_button(Rect::new(w - 96, ui.h - 32, 80, 20), "Print") || ui.key(Key::Enter) {
            match self.print() {
                Ok(()) => self.finish(ui.cx),
                Err(e) => self.error = e,
            }
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![crate::apps::file_menu_close_quit(), neoui::std_menus::edit(false, false, true)]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        if matches!(id, "app.quit" | "file.close") {
            self.finish(cx);
        } else {
            crate::apps::common_menu(cx, win, id, "Print", "");
        }
    }

    fn close(&mut self, cx: &mut Cx, _win: WinId) {
        self.finish(cx);
    }
}

// ---- the Printers control panel ---------------------------------------------------------------

struct Panel {
    printers: Vec<(String, String, bool)>,
    list: ListState,
    status: String,
}

pub fn run_panel() {
    let icon = icons::icon("printer", 32).unwrap_or_else(|| icons::icon_or_doc("application", 32));
    neoui::run("Printers", "NeoOS9-Panel-printers", Some(icon.clone()), move |cx| {
        cx.open_window(WindowSpec::new("Printers", 420, 300).fixed().at(160, 80).icon(Some(icon)));
        Panel { printers: if available() { printers() } else { vec![] }, list: ListState::default(), status: String::new() }
    });
}

impl App for Panel {
    fn ui(&mut self, ui: &mut Ui) {
        let w = ui.w;
        if let Some(i) = icons::icon("printer", 32) {
            ui.image(&i, 16, 12);
        }
        if !available() {
            ui.label_bold(60, 26, "Printing isn't set up");
            ui.small(60, 42, "Install CUPS (the cups package) and start its service,");
            ui.small(60, 54, "then open Printers again.");
            return;
        }
        ui.label_bold(60, 26, "Printers");
        ui.small(60, 42, "The default printer is used unless you choose another.");
        let texts: Vec<String> = self.printers.iter().map(|p| format!("{}{}  —  {}", p.0.replace('_', " "), if p.2 { " (default)" } else { "" }, p.1)).collect();
        let rows: Vec<ListRow> = texts.iter().map(|t| ListRow { text: t, icon: None, enabled: true }).collect();
        let lr = Rect::new(16, 56, w - 32, 140);
        ui.list(lr, &rows, &mut self.list);
        if self.printers.is_empty() {
            ui.small(lr.x + 10, lr.y + 20, "No printers yet. Click Add Printer…");
        }
        let sel = self.list.selected.and_then(|i| self.printers.get(i)).cloned();
        let by = lr.bottom() + 10;
        if ui.button_ex(Rect::new(16, by, 110, 20), "Make Default", false, sel.as_ref().map(|p| !p.2).unwrap_or(false)) {
            if let Some(p) = &sel {
                self.status = match lp_err(std::process::Command::new("lpoptions").args(["-d", &p.0]).output()) {
                    Ok(()) => format!("{} is now the default printer.", p.0.replace('_', " ")),
                    Err(e) => e,
                };
                self.printers = printers();
            }
        }
        if ui.button_ex(Rect::new(134, by, 120, 20), "Print Test Page", false, sel.is_some()) {
            if let Some(p) = &sel {
                let test = ["/usr/share/cups/data/testprint", "/usr/share/cups/data/default-testpage.pdf"].into_iter().find(|t| Path::new(t).exists());
                self.status = match test {
                    Some(t) => match lp_err(std::process::Command::new("lp").args(["-d", &p.0, "-t", "Test Page", t]).output()) {
                        Ok(()) => "The test page was sent.".into(),
                        Err(e) => e,
                    },
                    None => "CUPS's test page wasn't found.".into(),
                };
            }
        }
        if ui.button(Rect::new(w - 126, by, 110, 20), "Add Printer…") {
            if neoui::xdg::which("system-config-printer").is_some() {
                let _ = neoui::xdg::spawn(&["system-config-printer".to_string()], None);
            } else {
                let _ = neoui::xdg::spawn(&[exe(), "browser".into(), "http://localhost:631/admin".into()], None);
            }
        }
        if ui.button(Rect::new(w - 126, by + 28, 110, 20), "Print Queue…") {
            let _ = neoui::xdg::spawn(&[exe(), "browser".into(), "http://localhost:631/jobs".into()], None);
        }
        if ui.button(Rect::new(16, by + 28, 80, 20), "Refresh") {
            self.printers = printers();
        }
        ui.small(16, ui.h - 12, &font::views().truncate(&self.status, w - 32));
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![crate::apps::file_menu_close_quit(), neoui::std_menus::edit(false, false, true), crate::apps::help_menu("Printers")]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        crate::apps::common_menu(cx, win, id, "Printers", "Choose your default printer and add printers.");
    }
}
