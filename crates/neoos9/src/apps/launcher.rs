//! Launcher: a window of big buttons for favourite programs.

use super::{common_menu, read_state, write_state};
use crate::catalog;
use neoui::xdg::{self, DesktopEntry};
use neoui::{App, Cx, ListRow, ListState, Menu, MenuItem, Ui, WinId, WindowSpec};
use platinum::widgets as pw;
use platinum::{font, icons, Image, Rect, BLACK, WHITE};

struct Entry {
    key: String,
    name: String,
    icon: Image,
}

pub struct Launcher {
    win: WinId,
    entries: Vec<Entry>,
    picker: Option<(WinId, ListState)>,
    apps: Vec<DesktopEntry>,
    app_icons: Vec<Image>,
}

const CELL_W: i32 = 76;
const CELL_H: i32 = 62;

pub fn run() {
    neoui::run("Launcher", "NeoOS9-Launcher", icons::icon("applications-folder", 32), |cx| {
        let mut l = Launcher { win: 0, entries: vec![], picker: None, apps: xdg::applications(), app_icons: vec![] };
        let keys: Vec<String> = match read_state("launcher") {
            Some(t) => t.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect(),
            None => {
                let mut v: Vec<String> = ["builtin:seeker", "builtin:scribe", "builtin:calculator", "builtin:stickies"].iter().map(|s| s.to_string()).collect();
                for want in ["firefox", "chromium", "google-chrome", "org.gnome.Terminal", "org.kde.konsole", "xfce4-terminal", "code", "vlc", "gimp", "libreoffice-writer"] {
                    if let Some(e) = l.apps.iter().find(|e| e.id.trim_end_matches(".desktop") == want) {
                        v.push(format!("app:{}", e.id));
                    }
                }
                v
            }
        };
        for k in keys {
            l.add_key(&k);
        }
        let cols = 5;
        let rows = ((l.entries.len() as i32 + cols - 1) / cols).max(1);
        l.win = cx.open_window(WindowSpec::new("Launcher", cols * CELL_W + 16, rows * CELL_H + 16).min(CELL_W + 16, CELL_H + 16).at(70, 420).icon(icons::icon("applications-folder", 32)));
        l
    });
}

impl Launcher {
    fn add_key(&mut self, k: &str) {
        let entry = if let Some(id) = k.strip_prefix("builtin:") {
            catalog::find(id).map(|b| Entry { key: k.into(), name: b.name.into(), icon: catalog::icon(b, 32) })
        } else if let Some(id) = k.strip_prefix("app:") {
            self.apps.iter().find(|e| e.id == id).map(|e| Entry { key: k.into(), name: e.name.clone(), icon: e.icon_image(32).unwrap_or_else(|| icons::icon_or_doc("application", 32)) })
        } else {
            None
        };
        if let Some(e) = entry {
            if !self.entries.iter().any(|x| x.key == e.key) {
                self.entries.push(e);
            }
        }
    }

    fn save(&self) {
        write_state("launcher", &self.entries.iter().map(|e| e.key.as_str()).collect::<Vec<_>>().join("\n"));
    }

    fn launch(&self, k: &str) {
        if let Some(id) = k.strip_prefix("builtin:") {
            catalog::launch(id);
        } else if let Some(id) = k.strip_prefix("app:") {
            if let Some(e) = self.apps.iter().find(|e| e.id == id) {
                let _ = e.launch(&[]);
                xdg::record_recent(&e.id);
            }
        }
    }

    fn open_picker(&mut self, cx: &mut Cx) {
        if let Some((w, _)) = &self.picker {
            cx.activate(*w);
            return;
        }
        if self.app_icons.is_empty() {
            self.app_icons = self.apps.iter().map(|e| e.icon_image(16).unwrap_or_else(|| icons::icon_or_doc("application", 16))).collect();
        }
        let (x, y) = cx.centered(Some(self.win), 320, 360);
        let w = cx.open_window(WindowSpec::new("Add to Launcher", 320, 360).at(x, y).fixed().transient(self.win));
        self.picker = Some((w, ListState::default()));
    }

    fn picker_ui(&mut self, ui: &mut Ui) {
        let (w, h) = (ui.w, ui.h);
        ui.label(14, 22, "Choose an application to add:");
        let mut names: Vec<String> = catalog::BUILTINS.iter().filter(|b| b.kind != catalog::Kind::Panel && b.id != "about").map(|b| b.name.to_string()).collect();
        let nb = names.len();
        names.extend(self.apps.iter().map(|e| e.name.clone()));
        let bicons: Vec<Image> = catalog::BUILTINS.iter().filter(|b| b.kind != catalog::Kind::Panel && b.id != "about").map(|b| catalog::icon(b, 16)).collect();
        let rows: Vec<ListRow> = names.iter().enumerate().map(|(i, n)| ListRow { text: n, icon: Some(if i < nb { &bicons[i] } else { &self.app_icons[i - nb] }), enabled: true }).collect();
        let Some((_, st)) = self.picker.as_mut() else { return };
        let r = ui.list(Rect::new(14, 32, w - 28, h - 76), &rows, st);
        let sel = st.selected;
        let add = ui.default_button(Rect::new(w - 90, h - 34, 76, 20), "Add") || r.activated.is_some();
        let cancel = ui.cancel_button(Rect::new(w - 176, h - 34, 76, 20), "Cancel");
        if add {
            if let Some(i) = sel {
                let key = if i < nb {
                    let b = catalog::BUILTINS.iter().filter(|b| b.kind != catalog::Kind::Panel && b.id != "about").nth(i).unwrap();
                    format!("builtin:{}", b.id)
                } else {
                    format!("app:{}", self.apps[i - nb].id)
                };
                self.add_key(&key);
                self.save();
                ui.cx.redraw(self.win);
            }
        }
        if add || cancel {
            let (pw, _) = self.picker.take().unwrap();
            ui.cx.close(pw);
        }
    }
}

impl App for Launcher {
    fn ui(&mut self, ui: &mut Ui) {
        if self.picker.as_ref().map(|p| p.0) == Some(ui.win) {
            self.picker_ui(ui);
            return;
        }
        let (w, _h) = (ui.w, ui.h);
        let cols = ((w - 16) / CELL_W).max(1);
        let f = font::views();
        let mut remove = None;
        let mut launch = None;
        for (i, e) in self.entries.iter().enumerate() {
            let r = Rect::new(8 + (i as i32 % cols) * CELL_W, 8 + (i as i32 / cols) * CELL_H, CELL_W - 4, CELL_H - 4);
            let held = ui.held(r, i as u64);
            pw::bevel_button(ui.c, r, held);
            let img = if held { e.icon.darkened() } else { e.icon.clone() };
            ui.c.image(&img, r.x + r.w / 2 - 16, r.y + 6);
            let name = f.truncate_middle(&e.name, r.w - 6);
            f.draw_centered(ui.c, r.x + r.w / 2, r.bottom() - 8, &name, if held { WHITE } else { BLACK });
            if ui.clicked(r, i as u64) {
                launch = Some(e.key.clone());
            }
            if ui.right_pressed_in(r) {
                let (rx, ry) = ui.root_mouse();
                let items = vec![MenuItem::new("open", "Open"), MenuItem::new("remove", "Remove from Launcher")];
                match ui.popup_menu_at(&items, rx, ry).as_deref() {
                    Some("open") => launch = Some(e.key.clone()),
                    Some("remove") => remove = Some(i),
                    _ => {}
                }
            }
        }
        if self.entries.is_empty() {
            ui.label(12, 30, "Choose Add Application… from the File menu.");
        }
        if let Some(k) = launch {
            self.launch(&k);
        }
        if let Some(i) = remove {
            self.entries.remove(i);
            self.save();
            ui.changed();
        }
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        vec![
            Menu::new("File", vec![MenuItem::new("l.add", "Add Application…").key("N"), MenuItem::sep(), MenuItem::new("file.close", "Close Window").key("W"), MenuItem::new("app.quit", "Quit").key("Q")]),
            neoui::std_menus::edit_disabled(),
            super::help_menu("Launcher"),
        ]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        match id {
            "l.add" => self.open_picker(cx),
            "file.close" => self.close(cx, win),
            _ => {
                common_menu(cx, win, id, "Launcher", "Click a button to open its program. Choose Add Application… to add more, and right-click (or Control-click) a button to remove it.");
            }
        }
    }

    fn close(&mut self, cx: &mut Cx, win: WinId) {
        if self.picker.as_ref().map(|p| p.0) == Some(win) {
            self.picker = None;
            cx.close(win);
        } else {
            cx.quit();
        }
    }
}
