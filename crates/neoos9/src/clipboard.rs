//! Clipboard history: the menu bar watches the clipboard (through XFIXES)
//! and keeps the last things copied; `neoos9 clipboard` lists them in a
//! classic window, to copy any of them again.

use neoui::{App, Cx, ListRow, ListState, Menu, MenuItem, TextBuf, Ui, WinId, WindowSpec};
use platinum::{font, gray, icons, Rect, BLACK, WHITE};
use std::path::PathBuf;
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;

/// How many clippings are kept.
const KEEP: usize = 50;
/// Bigger copies than this aren't kept.
const MAX_LEN: usize = 200_000;

fn path() -> PathBuf {
    platinum::theme::data_dir().join("clipboard-history.json")
}

/// The clippings, newest first: (unix time, text).
pub fn history() -> Vec<(i64, String)> {
    std::fs::read_to_string(path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save(h: &[(i64, String)]) {
    let _ = std::fs::create_dir_all(platinum::theme::data_dir());
    let tmp = path().with_extension("tmp");
    if std::fs::write(&tmp, serde_json::to_string(h).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(tmp, path());
    }
}

fn add(text: String) {
    if text.trim().is_empty() || text.len() > MAX_LEN {
        return;
    }
    let mut h = history();
    h.retain(|(_, t)| *t != text);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    h.insert(0, (now, text));
    h.truncate(KEEP);
    save(&h);
}

/// Start watching the clipboard (in the menu bar), on a connection and
/// thread of its own.
pub fn watch() {
    std::thread::spawn(|| {
        let Ok((c, n)) = x11rb::connect(None) else { return };
        let root = c.setup().roots[n].root;
        let atom = |name: &str| c.intern_atom(false, name.as_bytes()).ok().and_then(|r| r.reply().ok()).map(|r| r.atom).unwrap_or(0);
        let (clip, utf8, targets, prop, incr) = (atom("CLIPBOARD"), atom("UTF8_STRING"), atom("TARGETS"), atom("_NEOOS9_CLIPHIST"), atom("INCR"));
        // Password managers mark secrets so clipboard managers leave them.
        let secret = atom("x-kde-passwordManagerHint");
        let Ok(win) = c.generate_id() else { return };
        if c.create_window(0, win, root, -10, -10, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new()).is_err() {
            return;
        }
        if c.xfixes_query_version(5, 0).ok().and_then(|r| r.reply().ok()).is_none() {
            return;
        }
        let _ = c.xfixes_select_selection_input(win, clip, SelectionEventMask::SET_SELECTION_OWNER);
        let _ = c.flush();
        loop {
            let Ok(ev) = c.wait_for_event() else { return };
            match ev {
                Event::XfixesSelectionNotify(e) if e.owner != 0 && e.owner != win => {
                    if !platinum::Settings::load().bool_or("clipboard-history", true) {
                        continue;
                    }
                    // First what it offers (to skip secrets), then the text.
                    let _ = c.convert_selection(win, clip, targets, prop, e.selection_timestamp);
                    let _ = c.flush();
                }
                Event::SelectionNotify(e) if e.requestor == win && e.property != x11rb::NONE => {
                    let Some(r) = c.get_property(true, win, prop, AtomEnum::ANY, 0, (MAX_LEN / 4 + 1) as u32).ok().and_then(|r| r.reply().ok()) else { continue };
                    if r.type_ == incr {
                        continue;
                    }
                    if e.target == targets {
                        let offered: Vec<u32> = r.value32().map(|v| v.collect()).unwrap_or_default();
                        if offered.contains(&secret) || !offered.contains(&utf8) {
                            continue;
                        }
                        let _ = c.convert_selection(win, clip, utf8, prop, e.time);
                        let _ = c.flush();
                    } else if e.target == utf8 && r.bytes_after == 0 {
                        add(String::from_utf8_lossy(&r.value).to_string());
                    }
                }
                _ => {}
            }
        }
    });
}

// ---- the window ------------------------------------------------------------------

pub struct History {
    win: WinId,
    items: Vec<(i64, String)>,
    list: ListState,
    stamp: Option<std::time::SystemTime>,
    preview: TextBuf,
}

fn stamp() -> Option<std::time::SystemTime> {
    std::fs::metadata(path()).and_then(|m| m.modified()).ok()
}

/// When a clipping was copied: the time today, else the date.
fn short_time(t: i64) -> String {
    let tm = |t: i64| {
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let tt = t as libc::time_t;
        unsafe {
            libc::localtime_r(&tt, &mut tm);
        }
        tm
    };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let (a, b) = (tm(t), tm(now));
    if a.tm_yday == b.tm_yday && a.tm_year == b.tm_year {
        let h = a.tm_hour % 12;
        format!("{:>2}:{:02} {}", if h == 0 { 12 } else { h }, a.tm_min, if a.tm_hour < 12 { "AM" } else { "PM" })
    } else {
        format!("{}/{}", a.tm_mon + 1, a.tm_mday)
    }
}

/// One line for the list.
fn first_line(t: &str) -> String {
    let l = t.trim().lines().next().unwrap_or("").trim().to_string();
    if t.trim().lines().count() > 1 { format!("{l} …") } else { l }
}

pub fn run() {
    neoui::run("Clipboard History", "NeoOS9-ClipboardHistory", icons::icon("clipping", 32), |cx| {
        let win = cx.open_window(WindowSpec::new("Clipboard History", 340, 360).min(260, 240).at(160, 90));
        cx.set_timer(1000);
        let items = history();
        let mut h = History { win, list: ListState { selected: (!items.is_empty()).then_some(0), top: 0 }, items, stamp: stamp(), preview: TextBuf::multiline("") };
        h.show_selected();
        h
    });
}

impl History {
    fn show_selected(&mut self) {
        let t = self.list.selected.and_then(|i| self.items.get(i)).map(|x| x.1.clone()).unwrap_or_default();
        self.preview = TextBuf::multiline(&t);
    }

    fn copy(&mut self, cx: &mut Cx) {
        if let Some((_, t)) = self.list.selected.and_then(|i| self.items.get(i)).cloned() {
            cx.set_clipboard(&t);
        }
    }

    fn delete(&mut self) {
        let Some(i) = self.list.selected else { return };
        if i < self.items.len() {
            self.items.remove(i);
            save(&self.items);
            self.stamp = stamp();
            self.list.selected = if self.items.is_empty() { None } else { Some(i.min(self.items.len() - 1)) };
            self.show_selected();
        }
    }
}

impl App for History {
    fn ui(&mut self, ui: &mut Ui) {
        let (w, h) = (ui.w, ui.h);
        ui.fill(Rect::new(0, 0, w, h), gray(0xD));
        let s = ui.cx.settings.clone();
        let mut on = s.bool_or("clipboard-history", true);
        if ui.checkbox(10, 9, "Remember what I copy", &mut on) {
            crate::apps::change_settings(ui.cx, |s| s.set_bool("clipboard-history", on));
        }
        // The clippings.
        let list_h = (h - 36 - 110 - 40).max(60);
        let lr = Rect::new(10, 34, w - 20, list_h);
        let labels: Vec<String> = self.items.iter().map(|(t, x)| format!("{}  {}", short_time(*t), first_line(x))).collect();
        let icon = icons::icon("clipping", 16);
        let rows: Vec<ListRow> = labels.iter().map(|l| ListRow { text: l, icon: icon.as_ref(), enabled: true }).collect();
        let before = self.list.selected;
        let r = ui.list(lr, &rows, &mut self.list);
        if self.list.selected != before {
            self.show_selected();
        }
        if r.activated.is_some() {
            self.copy(ui.cx);
        }
        if self.items.is_empty() {
            let f = font::views();
            f.draw_centered(ui.c, lr.x + lr.w / 2, lr.y + lr.h / 2, if on { "Things you copy will appear here." } else { "Clipboard history is turned off." }, gray(6));
        }
        // The whole clipping.
        let pr = Rect::new(10, lr.bottom() + 8, w - 20, 110);
        ui.c.fill(pr, WHITE);
        ui.text_editor(pr, &mut self.preview, font::views(), false, true);
        ui.c.outline(pr.inset(-1), BLACK);
        let by = h - 30;
        let sel = self.list.selected.is_some();
        if ui.button_ex(Rect::new(w - 90, by, 80, 20), "Copy", true, sel) {
            self.copy(ui.cx);
        }
        if ui.button_ex(Rect::new(w - 180, by, 80, 20), "Delete", false, sel) {
            self.delete();
        }
        if ui.button_ex(Rect::new(10, by, 90, 20), "Clear All", false, !self.items.is_empty()) {
            self.items.clear();
            save(&self.items);
            self.stamp = stamp();
            self.list.selected = None;
            self.show_selected();
        }
    }

    fn tick(&mut self, cx: &mut Cx) {
        let st = stamp();
        if st != self.stamp {
            self.stamp = st;
            let sel_text = self.list.selected.and_then(|i| self.items.get(i)).map(|x| x.1.clone());
            self.items = history();
            // Keep the selection on the same clipping.
            self.list.selected = sel_text.and_then(|t| self.items.iter().position(|x| x.1 == t)).or((!self.items.is_empty()).then_some(0));
            self.show_selected();
            cx.redraw(self.win);
        }
        // With the window closed, stay only while holding the clipboard.
        if !cx.windows().contains(&self.win) && !cx.owns_clipboard() {
            cx.quit();
        }
        cx.set_timer(1000);
    }

    fn persistent(&self) -> bool {
        true
    }

    fn menus(&mut self, _win: WinId) -> Vec<Menu> {
        let mut edit = neoui::std_menus::edit(false, self.list.selected.is_some(), false);
        edit.items.push(MenuItem::sep());
        edit.items.push(MenuItem::new("ch.delete", "Delete Clipping").enabled(self.list.selected.is_some()));
        edit.items.push(MenuItem::new("ch.clear", "Clear All"));
        vec![crate::apps::file_menu_close_quit(), edit, crate::apps::help_menu("Clipboard History")]
    }

    fn menu(&mut self, cx: &mut Cx, win: WinId, id: &str) {
        match id {
            "edit.copy" => self.copy(cx),
            "ch.delete" => self.delete(),
            "ch.clear" => {
                self.items.clear();
                save(&self.items);
                self.list.selected = None;
                self.show_selected();
            }
            "app.quit" => {
                if cx.owns_clipboard() {
                    cx.close(win);
                } else {
                    cx.quit();
                }
            }
            _ => {
                crate::apps::common_menu(cx, win, id, "Clipboard History", "The last 50 things you copied. Double-click a clipping (or click Copy) to put it back on the clipboard. Secrets marked by password managers aren't kept.");
            }
        }
        cx.redraw_all();
    }

    fn close(&mut self, cx: &mut Cx, win: WinId) {
        cx.close(win);
        if !cx.owns_clipboard() {
            cx.quit();
        }
    }
}
