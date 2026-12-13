//! Immediate-mode UI: each frame the app calls widget functions, which
//! draw themselves and report interaction.

use crate::app::{Cx, WinId};
use platinum::sound::Ui as Snd;
use crate::text::{layout_lines, line_of, TextBuf};
use crate::x::{Key, KeyEvent, Mods};
use platinum::font::{self, Font};
use platinum::menu::MenuItem;
use platinum::widgets::{self as w, SbPart};
use platinum::{gray, Canvas, Color, Image, Rect, BLACK, WHITE};
use std::time::Instant;

pub type Id = u64;

#[derive(Default, Debug)]
pub struct Input {
    pub mx: i32,
    pub my: i32,
    pub root_x: i32,
    pub root_y: i32,
    pub mods: Mods,
    pub down: bool,
    pub pressed: bool,
    pub released: bool,
    pub clicks: u32,
    pub press_x: i32,
    pub press_y: i32,
    pub right_pressed: bool,
    pub middle_pressed: bool,
    pub scroll: i32,
    pub scroll_x: i32,
    pub keys: Vec<(KeyEvent, bool)>,
}

impl Input {
    pub fn clear_transient(&mut self) {
        self.pressed = false;
        self.released = false;
        self.right_pressed = false;
        self.middle_pressed = false;
        self.scroll = 0;
        self.scroll_x = 0;
        self.keys.clear();
    }
}

pub struct WinState {
    pub input: Input,
    pub active: Option<Id>,
    pub focus: Option<Id>,
    pub(crate) focus_order: Vec<Id>,
    pub(crate) tab: Option<bool>,
    pub(crate) pending_edit: Option<String>,
    pub(crate) caret_on: bool,
    pub(crate) caret_since: Instant,
    pub(crate) caret_visible_needed: bool,
    pub wants_motion: bool,
    pub focused: bool,
    pub(crate) drag_off: i32,
    pub(crate) autofocus_done: bool,
    pub(crate) repeat_at: Option<Instant>,
    /// A scroll bar sound repeating while it scrolls, and when it last moved.
    pub(crate) scroll_snd: Option<(Snd, Instant)>,
    /// Areas with their own pointer shape (text fields get the I-beam).
    pub(crate) cursor_rects: Vec<(Rect, platinum::cursors::Shape)>,
    pub(crate) cur_shape: Option<platinum::cursors::Shape>,
}

impl Default for WinState {
    fn default() -> Self {
        WinState {
            input: Input { mx: -10000, my: -10000, ..Default::default() },
            active: None,
            focus: None,
            focus_order: vec![],
            tab: None,
            pending_edit: None,
            caret_on: true,
            caret_since: Instant::now(),
            caret_visible_needed: false,
            wants_motion: false,
            focused: true,
            drag_off: 0,
            autofocus_done: false,
            repeat_at: None,
            scroll_snd: None,
            cursor_rects: vec![],
            cur_shape: None,
        }
    }
}

#[derive(Default, Debug, Clone, Copy)]
pub struct FieldResp {
    pub changed: bool,
    pub enter: bool,
    pub focused: bool,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct ListResp {
    pub clicked: Option<usize>,
    pub activated: Option<usize>,
    pub changed: bool,
}

#[derive(Default, Debug, Clone)]
pub struct ListState {
    pub selected: Option<usize>,
    pub top: i32,
}

pub struct ListRow<'a> {
    pub text: &'a str,
    pub icon: Option<&'a Image>,
    pub enabled: bool,
}

pub struct Ui<'a> {
    pub c: &'a mut Canvas,
    pub cx: &'a mut Cx,
    pub st: &'a mut WinState,
    pub win: WinId,
    pub w: i32,
    pub h: i32,
    again: bool,
    order: Vec<Id>,
    editors: Vec<Id>,
    pub bg: Color,
    /// Background of text editors (white by default).
    pub paper: Color,
}

fn hash_id(r: Rect, salt: u64) -> Id {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ salt;
    for v in [r.x, r.y, r.w, r.h] {
        h ^= v as u32 as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

impl<'a> Ui<'a> {
    pub fn new(c: &'a mut Canvas, cx: &'a mut Cx, st: &'a mut WinState, win: WinId, w: i32, h: i32) -> Ui<'a> {
        st.caret_visible_needed = false;
        st.cursor_rects.clear();
        st.wants_motion = false;
        Ui { c, cx, st, win, w, h, again: false, order: vec![], editors: vec![], bg: w::DIALOG_BG, paper: WHITE }
    }

    /// Called by the runtime after the app's ui(); true means "draw again".
    pub fn finish(mut self) -> bool {
        // Keyboard focus traversal.
        if let Some(fwd) = self.st.tab.take() {
            let order = &self.order;
            if !order.is_empty() {
                let cur = self.st.focus.and_then(|f| order.iter().position(|&o| o == f));
                let n = order.len();
                let next = match cur {
                    Some(i) => {
                        if fwd {
                            (i + 1) % n
                        } else {
                            (i + n - 1) % n
                        }
                    }
                    None => 0,
                };
                self.st.focus = Some(order[next]);
                self.st.pending_edit = Some("edit.select_all".into());
                self.again = true;
            }
        }
        // Drop focus held by widgets that no longer exist.
        if let Some(f) = self.st.focus {
            if !self.order.contains(&f) && !self.order.is_empty() {
                self.st.focus = None;
            }
        }
        if !self.st.autofocus_done {
            self.st.autofocus_done = true;
            if self.st.focus.is_none() {
                if let Some(&first) = self.order.first() {
                    self.st.focus = Some(first);
                    if !self.editors.contains(&first) {
                        self.st.pending_edit = Some("edit.select_all".into());
                    }
                    self.again = true;
                }
            }
        }
        if self.st.input.released {
            self.st.active = None;
        }
        self.st.focus_order = std::mem::take(&mut self.order);
        self.again
    }

    /// Ask for another frame right away (state changed while drawing).
    pub fn changed(&mut self) {
        self.again = true;
    }

    /// Draw again after `ms` (animations, auto-repeat).
    pub fn frame_in(&mut self, ms: u64) {
        let w = self.win;
        self.cx.redraw_in(w, ms);
    }

    pub fn id(&self, r: Rect, salt: u64) -> Id {
        hash_id(r.offset(self.c.ox, self.c.oy), salt)
    }

    // ---- input queries -------------------------------------------------------

    pub fn mouse(&self) -> (i32, i32) {
        (self.st.input.mx - self.c.ox, self.st.input.my - self.c.oy)
    }
    pub fn input(&self) -> &Input {
        &self.st.input
    }
    pub fn mods(&self) -> Mods {
        self.st.input.mods
    }
    pub fn hover(&self, r: Rect) -> bool {
        let (x, y) = self.mouse();
        r.contains(x, y) && self.c.local_clip().contains(x, y)
    }
    pub fn pressed_in(&self, r: Rect) -> bool {
        self.st.input.pressed && self.hover(r)
    }
    pub fn right_pressed_in(&self, r: Rect) -> bool {
        self.st.input.right_pressed && self.hover(r)
    }
    pub fn double_clicked_in(&self, r: Rect) -> bool {
        self.st.input.pressed && self.st.input.clicks >= 2 && self.hover(r)
    }
    pub fn clicks(&self) -> u32 {
        self.st.input.clicks
    }
    pub fn mouse_down(&self) -> bool {
        self.st.input.down
    }
    pub fn released(&self) -> bool {
        self.st.input.released
    }
    pub fn pressed(&self) -> bool {
        self.st.input.pressed
    }
    pub fn scroll(&self) -> i32 {
        self.st.input.scroll
    }
    pub fn take_scroll(&mut self, r: Rect) -> i32 {
        if self.hover(r) && self.st.input.scroll != 0 {
            let s = self.st.input.scroll;
            self.st.input.scroll = 0;
            s
        } else {
            0
        }
    }
    pub fn window_focused(&self) -> bool {
        self.st.focused
    }
    pub fn want_motion(&mut self) {
        self.st.wants_motion = true;
    }

    /// Press/release theme sounds for a control.
    fn click_sounds(&self, r: Rect, enabled: bool, clicked: bool, press: Snd, release: Snd) {
        if enabled && self.pressed_in(r) {
            platinum::sound::ui(press);
        }
        if clicked {
            platinum::sound::ui(release);
        }
    }

    /// Generic click handling: true on release inside after a press inside.
    pub fn clicked(&mut self, r: Rect, salt: u64) -> bool {
        let id = self.id(r, salt);
        if self.pressed_in(r) {
            self.st.active = Some(id);
            self.again = true;
        }
        let hit = self.st.active == Some(id) && self.st.input.released && self.hover(r);
        if hit {
            self.again = true;
        }
        hit
    }
    /// Is a press held on this rect (for drawing the pressed look)?
    pub fn held(&self, r: Rect, salt: u64) -> bool {
        self.st.active == Some(self.id(r, salt)) && self.st.input.down && self.hover(r)
    }

    /// Unconsumed key presses.
    pub fn keys(&self) -> Vec<KeyEvent> {
        self.st.input.keys.iter().filter(|k| !k.1).map(|k| k.0.clone()).collect()
    }
    /// Consume a press of `k` (no command modifier).
    pub fn key(&mut self, k: Key) -> bool {
        for e in self.st.input.keys.iter_mut() {
            if !e.1 && e.0.key == k && !e.0.mods.cmd() {
                e.1 = true;
                return true;
            }
        }
        false
    }
    /// Consume typed characters.
    pub fn typed(&mut self) -> String {
        let mut s = String::new();
        for e in self.st.input.keys.iter_mut() {
            if !e.1 {
                if let Some(c) = e.0.text {
                    if !c.is_control() {
                        s.push(c);
                        e.1 = true;
                    }
                }
            }
        }
        s
    }
    /// Take a pending Edit-menu command not handled by a text field.
    pub fn edit_command(&mut self) -> Option<String> {
        if self.st.focus.is_none() {
            self.st.pending_edit.take()
        } else {
            None
        }
    }

    // ---- drawing helpers -----------------------------------------------------

    pub fn fill(&mut self, r: Rect, c: Color) {
        self.c.fill(r, c);
    }
    pub fn label(&mut self, x: i32, baseline: i32, text: &str) {
        font::system().draw(self.c, x, baseline, text, BLACK);
    }
    pub fn label_color(&mut self, x: i32, baseline: i32, text: &str, c: Color) {
        font::system().draw(self.c, x, baseline, text, c);
    }
    pub fn small(&mut self, x: i32, baseline: i32, text: &str) {
        font::views().draw(self.c, x, baseline, text, BLACK);
    }
    pub fn small_color(&mut self, x: i32, baseline: i32, text: &str, c: Color) {
        font::views().draw(self.c, x, baseline, text, c);
    }
    pub fn label_bold(&mut self, x: i32, baseline: i32, text: &str) {
        font::system().draw_styled(self.c, x, baseline, text, BLACK, font::Style { bold: true, ..Default::default() });
    }
    pub fn label_right(&mut self, right: i32, baseline: i32, text: &str) {
        let f = font::system();
        f.draw(self.c, right - f.width(text), baseline, text, BLACK);
    }
    pub fn label_centered(&mut self, cx: i32, baseline: i32, text: &str) {
        font::system().draw_centered(self.c, cx, baseline, text, BLACK);
    }
    /// Word-wrapped text in a rectangle; returns the height used.
    pub fn text_box(&mut self, r: Rect, text: &str, f: &Font, color: Color) -> i32 {
        let lines = f.wrap(text, r.w);
        let lh = f.height;
        for (i, l) in lines.iter().enumerate() {
            f.draw(self.c, r.x, r.y + f.baseline + i as i32 * lh, l, color);
        }
        lines.len() as i32 * lh
    }
    pub fn image(&mut self, img: &Image, x: i32, y: i32) {
        self.c.image(img, x, y);
    }
    pub fn group(&mut self, r: Rect, title: &str) {
        let bg = self.bg;
        w::group_box(self.c, r, title, bg);
    }
    pub fn separator(&mut self, x0: i32, x1: i32, y: i32) {
        w::separator(self.c, x0, x1, y);
    }
    pub fn progress(&mut self, x: i32, y: i32, wd: i32, frac: f32) {
        let ac = self.cx.accent;
        w::progress(self.c, x, y, wd, frac, &ac);
    }

    // ---- buttons -----------------------------------------------------------

    pub fn button(&mut self, r: Rect, label: &str) -> bool {
        self.button_ex(r, label, false, true)
    }
    /// The default button: drawn with its ring; Return or Enter clicks it.
    pub fn default_button(&mut self, r: Rect, label: &str) -> bool {
        let k = self.key(Key::Enter);
        self.button_ex(r, label, true, true) || k
    }
    /// A Cancel button: Escape (or ⌘.) clicks it.
    pub fn cancel_button(&mut self, r: Rect, label: &str) -> bool {
        let k = self.key(Key::Escape);
        self.button_ex(r, label, false, true) || k
    }
    pub fn button_ex(&mut self, r: Rect, label: &str, default: bool, enabled: bool) -> bool {
        let r = Rect::new(r.x, r.y, r.w, w::BUTTON_H);
        let clicked = enabled && self.clicked(r, 1);
        let held = enabled && self.held(r, 1);
        self.click_sounds(r, enabled, clicked, Snd::ButtonPress, Snd::ButtonRelease);
        w::button(self.c, r, label, default, held, enabled);
        clicked
    }
    pub fn bevel(&mut self, r: Rect, label: &str) -> bool {
        let clicked = self.clicked(r, 2);
        let held = self.held(r, 2);
        self.click_sounds(r, true, clicked, Snd::ButtonPress, Snd::BevelRelease);
        w::bevel_button_label(self.c, r, label, held, true);
        clicked
    }
    /// A bevel button showing an icon (and optional label below/right).
    pub fn icon_button(&mut self, r: Rect, icon: &Image, label: &str, selected: bool) -> bool {
        let clicked = self.clicked(r, 3);
        let held = self.held(r, 3) || selected;
        self.click_sounds(r, true, clicked, Snd::ButtonPress, Snd::BevelRelease);
        w::bevel_button(self.c, r, held);
        let ix = r.x + (r.w - icon.w) / 2;
        let iy = if label.is_empty() { r.y + (r.h - icon.h) / 2 } else { r.y + 5 };
        self.c.image(icon, ix, iy);
        if !label.is_empty() {
            let f = font::views();
            let t = f.truncate(label, r.w - 4);
            f.draw_centered(self.c, r.x + r.w / 2, r.bottom() - 6, &t, if held { WHITE } else { BLACK });
        }
        clicked
    }

    pub fn checkbox(&mut self, x: i32, y: i32, label: &str, v: &mut bool) -> bool {
        self.checkbox_ex(x, y, label, v, true)
    }
    pub fn checkbox_ex(&mut self, x: i32, y: i32, label: &str, v: &mut bool, enabled: bool) -> bool {
        let tw = font::system().width(label);
        let r = Rect::new(x, y - 2, w::CHECK_LABEL_X + tw + 2, 16);
        let clicked = enabled && self.clicked(r, 4);
        let held = enabled && self.held(r, 4);
        self.click_sounds(r, enabled, clicked, Snd::CheckPress, Snd::CheckRelease);
        if clicked {
            *v = !*v;
        }
        w::checkbox(self.c, x, y, if *v { w::Check::On } else { w::Check::Off }, held, enabled, label);
        clicked
    }
    /// A radio button; true when clicked.
    pub fn radio(&mut self, x: i32, y: i32, label: &str, on: bool) -> bool {
        let tw = font::system().width(label);
        let r = Rect::new(x, y - 2, w::CHECK_LABEL_X + tw + 2, 16);
        let clicked = self.clicked(r, 5);
        let held = self.held(r, 5);
        self.click_sounds(r, true, clicked, Snd::RadioPress, Snd::RadioRelease);
        w::radio(self.c, x, y, on, held, true, label);
        clicked
    }
    /// A group of radio buttons stacked vertically.
    pub fn radio_group(&mut self, x: i32, y: i32, spacing: i32, labels: &[&str], sel: &mut usize) -> bool {
        let mut changed = false;
        for (i, l) in labels.iter().enumerate() {
            if self.radio(x, y + i as i32 * spacing, l, *sel == i) && *sel != i {
                *sel = i;
                changed = true;
            }
        }
        changed
    }

    pub fn slider(&mut self, x: i32, y: i32, wd: i32, steps: i32, v: &mut i32) -> bool {
        let r = Rect::new(x, y, wd, w::SLIDER_H);
        let id = self.id(r, 6);
        if self.pressed_in(r) {
            self.st.active = Some(id);
            platinum::sound::ui(Snd::SliderPress);
        } else if self.st.active == Some(id) && self.st.input.released {
            platinum::sound::ui(Snd::SliderRelease);
        }
        let mut changed = false;
        if self.st.active == Some(id) && (self.st.input.down || self.st.input.pressed) {
            let (mx, _) = self.mouse();
            let nv = w::slider_value_at(x, wd, steps, mx);
            if nv != *v {
                *v = nv;
                changed = true;
                self.again = true;
            }
        }
        let ac = self.cx.accent;
        w::slider(self.c, x, y, wd, steps, *v, true, &ac, true);
        changed
    }

    // ---- text ------------------------------------------------------------------

    fn handle_edit_cmd(&mut self, buf: &mut TextBuf, editable: bool) -> bool {
        let Some(cmd) = self.st.pending_edit.take() else { return false };
        match cmd.as_str() {
            "edit.copy" => {
                if buf.has_selection() {
                    let s = buf.selected().to_string();
                    self.cx.set_clipboard(&s);
                }
                false
            }
            "edit.cut" if editable => {
                if buf.has_selection() {
                    let s = buf.selected().to_string();
                    self.cx.set_clipboard(&s);
                    buf.backspace(false);
                    true
                } else {
                    false
                }
            }
            "edit.paste" if editable => {
                let s = self.cx.clipboard();
                if !s.is_empty() {
                    buf.insert(&s);
                    true
                } else {
                    false
                }
            }
            "edit.clear" if editable => {
                if buf.has_selection() {
                    buf.backspace(false);
                    true
                } else {
                    false
                }
            }
            "edit.select_all" => {
                buf.select_all();
                false
            }
            "edit.undo" if editable => {
                buf.undo();
                true
            }
            "edit.redo" if editable => {
                buf.redo();
                true
            }
            _ => false,
        }
    }

    /// Process keys for a focused buffer. Returns (changed, enter).
    fn edit_keys(&mut self, buf: &mut TextBuf, lines: &[(usize, usize)], f: &Font, page: i32, editable: bool) -> (bool, bool) {
        let mut changed = false;
        let mut enter = false;
        let n = self.st.input.keys.len();
        for i in 0..n {
            if self.st.input.keys[i].1 {
                continue;
            }
            let ke = self.st.input.keys[i].0.clone();
            let m = ke.mods;
            let consumed = match ke.key {
                Key::Left => {
                    buf.left(m.shift, m.alt || m.ctrl);
                    true
                }
                Key::Right => {
                    buf.right(m.shift, m.alt || m.ctrl);
                    true
                }
                Key::Up if buf.multiline => {
                    if m.cmd() {
                        buf.doc_start(m.shift)
                    } else {
                        buf.vertical(-1, m.shift, lines, f)
                    }
                    true
                }
                Key::Down if buf.multiline => {
                    if m.cmd() {
                        buf.doc_end(m.shift)
                    } else {
                        buf.vertical(1, m.shift, lines, f)
                    }
                    true
                }
                Key::PageUp if buf.multiline => {
                    buf.vertical(-page, m.shift, lines, f);
                    true
                }
                Key::PageDown if buf.multiline => {
                    buf.vertical(page, m.shift, lines, f);
                    true
                }
                Key::Home => {
                    if m.cmd() {
                        buf.doc_start(m.shift)
                    } else {
                        buf.home(m.shift, lines)
                    }
                    true
                }
                Key::End => {
                    if m.cmd() {
                        buf.doc_end(m.shift)
                    } else {
                        buf.end(m.shift, lines)
                    }
                    true
                }
                Key::Backspace if editable => {
                    buf.backspace(m.alt || m.ctrl);
                    changed = true;
                    true
                }
                Key::Delete if editable => {
                    buf.delete_forward(m.alt || m.ctrl);
                    changed = true;
                    true
                }
                Key::Enter => {
                    if buf.multiline && editable {
                        buf.insert("\n");
                        changed = true;
                        true
                    } else {
                        enter = true;
                        false
                    }
                }
                Key::Tab => {
                    if buf.multiline && editable && !m.ctrl {
                        buf.insert("\t");
                        changed = true;
                    } else {
                        self.st.tab = Some(!m.shift);
                    }
                    true
                }
                _ => {
                    if let Some(c) = ke.text {
                        if editable && !c.is_control() {
                            buf.insert(c.encode_utf8(&mut [0; 4]));
                            changed = true;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                }
            };
            if consumed {
                self.st.input.keys[i].1 = true;
                self.again = true;
            }
        }
        (changed, enter)
    }

    /// A single-line edit text field (22 px tall by Platinum's measure).
    pub fn text_field(&mut self, r: Rect, buf: &mut TextBuf) -> FieldResp {
        self.text_field_ex(r, buf, true, false)
    }
    pub fn password_field(&mut self, r: Rect, buf: &mut TextBuf) -> FieldResp {
        self.text_field_ex(r, buf, true, true)
    }
    pub fn text_field_ex(&mut self, r: Rect, buf: &mut TextBuf, editable: bool, password: bool) -> FieldResp {
        let f = font::system();
        let id = self.id(r, 7);
        self.order.push(id);
        if editable {
            let cr = r.offset(self.c.ox, self.c.oy);
            self.st.cursor_rects.push((cr, platinum::cursors::Shape::IBeam));
        }
        let mut resp = FieldResp::default();
        let inner = Rect::new(r.x + 4, r.y + 3, r.w - 8, r.h - 6);
        let shown: String = if password { "•".repeat(buf.text.chars().count()) } else { buf.text.clone() };
        let to_index = |shown: &str, buf: &TextBuf, px: i32| -> usize {
            let si = f.index_at(shown, px);
            if password {
                let n = shown[..si].chars().count();
                buf.text.char_indices().nth(n).map(|(i, _)| i).unwrap_or(buf.text.len())
            } else {
                si
            }
        };
        if self.pressed_in(r) {
            self.st.focus = Some(id);
            self.st.active = Some(id);
            let (mx, _) = self.mouse();
            let i = to_index(&shown, buf, mx - inner.x + buf.scroll_x);
            if self.st.input.clicks >= 3 {
                buf.select_all();
            } else if self.st.input.clicks == 2 {
                buf.select_word(i);
            } else {
                buf.cursor = i;
                if !self.st.input.mods.shift {
                    buf.anchor = i;
                }
            }
            self.again = true;
        } else if self.st.active == Some(id) && self.st.input.down {
            let (mx, _) = self.mouse();
            buf.cursor = to_index(&shown, buf, mx - inner.x + buf.scroll_x);
        }
        let focused = self.st.focus == Some(id);
        resp.focused = focused;
        if focused {
            let v0 = buf.version;
            if self.handle_edit_cmd(buf, editable) {
                resp.changed = true;
            }
            let (changed, enter) = self.edit_keys(buf, &[], f, 1, editable);
            resp.changed |= changed || buf.version != v0;
            resp.enter = enter;
            self.st.caret_visible_needed = self.st.focused;
        }
        // Keep the caret visible.
        let shown: String = if password { "•".repeat(buf.text.chars().count()) } else { buf.text.clone() };
        let ci = if password { shown.char_indices().nth(buf.text[..buf.cursor].chars().count()).map(|(i, _)| i).unwrap_or(shown.len()) } else { buf.cursor };
        let cx_px = f.offset_of(&shown, ci);
        if cx_px - buf.scroll_x > inner.w - 2 {
            buf.scroll_x = cx_px - inner.w + 2;
        }
        if cx_px < buf.scroll_x {
            buf.scroll_x = cx_px;
        }
        if f.width(&shown) < inner.w {
            buf.scroll_x = 0;
        }
        w::edit_frame(self.c, r);
        if focused && self.st.focused {
            let ac = self.cx.accent;
            let bg = self.bg;
            w::focus_ring(self.c, r, &ac, bg);
        }
        self.c.push_clip(inner);
        let base_x = inner.x - buf.scroll_x;
        let baseline = r.y + (r.h + 8) / 2;
        if buf.has_selection() && focused {
            let (a, b) = buf.sel_range();
            let (sa, sb) = if password {
                let na = buf.text[..a].chars().count();
                let nb = buf.text[..b].chars().count();
                (shown.char_indices().nth(na).map(|x| x.0).unwrap_or(shown.len()), shown.char_indices().nth(nb).map(|x| x.0).unwrap_or(shown.len()))
            } else {
                (a, b)
            };
            let x0 = base_x + f.offset_of(&shown, sa);
            let x1 = base_x + f.offset_of(&shown, sb);
            let hl = if self.st.focused { self.cx.highlight } else { gray(0xD) };
            self.c.fill(Rect::new(x0, inner.y, x1 - x0, inner.h), hl);
        }
        let col = if editable { BLACK } else { gray(6) };
        f.draw(self.c, base_x, baseline, &shown, col);
        if focused && !buf.has_selection() && self.st.focused && self.st.caret_on {
            self.c.vline(base_x + cx_px - 1, inner.y + 1, inner.bottom() - 2, BLACK);
        }
        self.c.pop();
        resp
    }

    /// Give a text field keyboard focus by its rectangle.
    pub fn focus_field(&mut self, r: Rect) {
        self.st.focus = Some(self.id(r, 7));
    }
    pub fn has_focus(&self) -> bool {
        self.st.focus.is_some()
    }
    pub fn clear_focus(&mut self) {
        self.st.focus = None;
    }

    /// A multi-line editor with a vertical scroll bar. Returns true when
    /// the text changed.
    pub fn text_editor(&mut self, r: Rect, buf: &mut TextBuf, f: &Font, editable: bool, wrap: bool) -> bool {
        self.text_editor_tinted(r, buf, f, editable, wrap, &[])
    }

    /// A text editor whose text is coloured by `tints`: sorted,
    /// non-overlapping byte ranges (start, end, colour) of `buf.text`.
    pub fn text_editor_tinted(&mut self, r: Rect, buf: &mut TextBuf, f: &Font, editable: bool, wrap: bool, tints: &[(usize, usize, Color)]) -> bool {
        let id = self.id(r, 8);
        self.order.push(id);
        self.editors.push(id);
        let sbw = w::SB;
        let text_r = Rect::new(r.x + 4, r.y + 2, r.w - sbw - 6, r.h - 4);
        let cr = Rect::new(r.x, r.y, r.w - sbw, r.h).offset(self.c.ox, self.c.oy);
        self.st.cursor_rects.push((cr, platinum::cursors::Shape::IBeam));
        let lh = f.height;
        let lines = layout_lines(&buf.text, f, text_r.w - 2, wrap);
        let content_h = lines.len() as i32 * lh;
        let page = (text_r.h / lh).max(1);
        let mut changed = false;
        let focused = self.st.focus == Some(id);
        // Mouse.
        let pos_at = |buf: &TextBuf, mx: i32, my: i32, lines: &[(usize, usize)]| -> usize {
            let li = ((my - text_r.y + buf.scroll_y) / lh).clamp(0, lines.len() as i32 - 1) as usize;
            let (s, e) = lines[li];
            s + f.index_at(&buf.text[s..e], mx - text_r.x)
        };
        if self.pressed_in(text_r.inset(-2)) {
            self.st.focus = Some(id);
            self.st.active = Some(id);
            let (mx, my) = self.mouse();
            let i = pos_at(buf, mx, my, &lines);
            if self.st.input.clicks >= 3 {
                let li = line_of(&lines, i);
                buf.anchor = lines[li].0;
                buf.cursor = lines[li].1;
            } else if self.st.input.clicks == 2 {
                buf.select_word(i);
            } else {
                buf.cursor = i;
                if !self.st.input.mods.shift {
                    buf.anchor = i;
                }
            }
            buf.goal_x = None;
            self.again = true;
        } else if self.st.active == Some(id) && self.st.input.down {
            let (mx, my) = self.mouse();
            let inp = &self.st.input;
            let moved = (mx - inp.press_x).abs() > 2 || (my - inp.press_y).abs() > 2;
            if inp.clicks < 2 || moved {
                let p = pos_at(buf, mx, my, &lines);
                if inp.clicks == 2 {
                    // After a double click, drag by whole words.
                    let (ws, we) = buf.word_at(p);
                    buf.cursor = if p >= buf.anchor { we } else { ws };
                } else if inp.clicks < 2 {
                    buf.cursor = p;
                }
            }
            buf.reveal = true;
            // Auto-scroll while dragging outside.
            if my < text_r.y || my > text_r.bottom() {
                self.frame_in(50);
            }
        }
        if focused {
            let v0 = buf.version;
            changed |= self.handle_edit_cmd(buf, editable);
            let (c2, _) = self.edit_keys(buf, &lines, f, page, editable);
            changed |= c2 || buf.version != v0;
            self.st.caret_visible_needed = self.st.focused;
        }
        let lines = if changed { layout_lines(&buf.text, f, text_r.w - 2, wrap) } else { lines };
        let content_h = if changed { lines.len() as i32 * lh } else { content_h };
        let max_scroll = (content_h - text_r.h).max(0);
        let sc = self.take_scroll(r);
        if sc != 0 {
            buf.scroll_y += sc * lh * 3;
        }
        if buf.reveal {
            buf.reveal = false;
            let li = line_of(&lines, buf.cursor) as i32;
            let cy = li * lh;
            if cy < buf.scroll_y {
                buf.scroll_y = cy;
            }
            if cy + lh > buf.scroll_y + text_r.h {
                buf.scroll_y = cy + lh - text_r.h;
            }
        }
        buf.scroll_y = buf.scroll_y.clamp(0, max_scroll);
        // Draw.
        let paper = self.paper;
        self.c.fill(Rect::new(r.x, r.y, r.w - sbw + 1, r.h), paper);
        self.c.push_clip(Rect::new(r.x, r.y, r.w - sbw, r.h));
        let first = (buf.scroll_y / lh).max(0) as usize;
        let (sa, sb) = buf.sel_range();
        let hl = if self.st.focused && focused { self.cx.highlight } else { gray(0xD) };
        for (k, &(s, e)) in lines.iter().enumerate().skip(first) {
            let y = text_r.y + k as i32 * lh - buf.scroll_y;
            if y > r.bottom() {
                break;
            }
            if buf.has_selection() && sb > s && sa <= e {
                let a = sa.max(s);
                let b = sb.min(e);
                let x0 = text_r.x + f.offset_of(&buf.text[s..e], a - s);
                let mut x1 = text_r.x + f.offset_of(&buf.text[s..e], b - s);
                if sb > e {
                    x1 = text_r.right();
                }
                self.c.fill(Rect::new(x0, y, (x1 - x0).max(1), lh), hl);
            }
            let line = &buf.text[s..e];
            if tints.is_empty() || changed {
                f.draw(self.c, text_r.x, y + f.baseline, line, BLACK);
            } else {
                let mut pos = s;
                let first_t = tints.partition_point(|t| t.1 <= s);
                for &(ts, te, col) in &tints[first_t..] {
                    if ts >= e {
                        break;
                    }
                    let (a, b) = (ts.max(pos), te.min(e));
                    if a > pos && buf.text.is_char_boundary(a) {
                        f.draw(self.c, text_r.x + f.offset_of(line, pos - s), y + f.baseline, &buf.text[pos..a], BLACK);
                        pos = a;
                    }
                    if b > pos && buf.text.is_char_boundary(b) {
                        f.draw(self.c, text_r.x + f.offset_of(line, pos - s), y + f.baseline, &buf.text[pos..b], col);
                        pos = b;
                    }
                }
                if pos < e {
                    f.draw(self.c, text_r.x + f.offset_of(line, pos - s), y + f.baseline, &buf.text[pos..e], BLACK);
                }
            }
        }
        if focused && !buf.has_selection() && self.st.focused && self.st.caret_on {
            let li = line_of(&lines, buf.cursor);
            let (s, e) = lines[li];
            let cxp = text_r.x + f.offset_of(&buf.text[s..e], buf.cursor.min(e) - s);
            let y = text_r.y + li as i32 * lh - buf.scroll_y;
            self.c.vline(cxp - 1, y + 1, y + lh - 2, BLACK);
        }
        self.c.pop();
        // Frame and scroll bar.
        self.c.outline(r, BLACK);
        let mut v = buf.scroll_y;
        if self.scrollbar(Rect::new(r.right() - sbw, r.y, sbw, r.h), true, &mut v, max_scroll, text_r.h, lh) {
            buf.scroll_y = v;
        }
        changed
    }

    // ---- scroll bars, lists ----------------------------------------------------

    /// A scroll bar. `value` ranges 0..=max; `page` is the visible amount;
    /// arrows move by `step`. Returns true when the value changed.
    pub fn scrollbar(&mut self, r: Rect, vertical: bool, value: &mut i32, max: i32, page: i32, step: i32) -> bool {
        let id = self.id(r, 9);
        let len = if vertical { r.h } else { r.w };
        let smart = self.cx.settings.smart_scrolling();
        let g = w::scroll_geom(len, *value, max, page, smart);
        let (mx, my) = self.mouse();
        let along = if vertical { my - r.y } else { mx - r.x };
        let old = *value;
        let mut pressed_part = SbPart::None;
        if self.pressed_in(r) {
            self.st.active = Some(id ^ 0x5b);
            let part = g.hit(along);
            // The thumb sounds while it moves (below).
            if part != SbPart::Thumb {
                platinum::sound::ui(if matches!(part, SbPart::Dec | SbPart::Inc) { Snd::ArrowPress } else { Snd::TrackPress });
            }
            if part == SbPart::Thumb {
                self.st.drag_off = along - g.thumb0;
            }
            self.st.repeat_at = Some(Instant::now() + std::time::Duration::from_millis(300));
            self.step_part(part, value, max, page, step);
            self.st.drag_off = if part == SbPart::Thumb { along - g.thumb0 } else { -1 };
        }
        if self.st.active == Some(id ^ 0x5b) && self.st.input.released && self.st.drag_off < 0 && matches!(g.hit(along), SbPart::Dec | SbPart::Inc) {
            platinum::sound::ui(Snd::ArrowRelease);
        }
        let mine = self.st.active == Some(id ^ 0x5b);
        if mine && self.st.input.down {
            if self.st.drag_off >= 0 {
                let before = *value;
                *value = g.value_for(along - self.st.drag_off, max);
                pressed_part = SbPart::Thumb;
                if *value != before {
                    self.scroll_sound(Snd::ThumbPress);
                }
                self.frame_in(60);
            } else {
                let part = g.hit(along);
                pressed_part = part;
                if let Some(t) = self.st.repeat_at {
                    if Instant::now() >= t && part != SbPart::Thumb {
                        let before = *value;
                        self.step_part(part, value, max, page, step);
                        self.st.repeat_at = Some(Instant::now() + std::time::Duration::from_millis(50));
                        if *value != before {
                            self.scroll_sound(if matches!(part, SbPart::Dec | SbPart::Inc) { Snd::ArrowPress } else { Snd::TrackPress });
                        }
                    }
                }
                self.frame_in(50);
            }
            // Stopped scrolling (held still, or at the end): stop the sound.
            if let Some((snd, t)) = self.st.scroll_snd {
                if t.elapsed() > std::time::Duration::from_millis(140) {
                    platinum::sound::ui_loop(snd, false);
                    self.st.scroll_snd = None;
                }
            }
        } else if mine || !self.st.input.down {
            if let Some((snd, _)) = self.st.scroll_snd.take() {
                platinum::sound::ui_loop(snd, false);
            }
        }
        *value = (*value).clamp(0, max.max(0));
        let g = w::scroll_geom(len, *value, max, page, smart);
        let ac = self.cx.accent;
        let active = self.st.focused;
        w::scrollbar(self.c, r, vertical, &g, pressed_part, active, &ac);
        if *value != old {
            self.again = true;
        }
        *value != old
    }

    /// Keep a scroll bar sound going while the value keeps changing.
    fn scroll_sound(&mut self, snd: Snd) {
        if let Some((old, _)) = self.st.scroll_snd {
            if old != snd {
                platinum::sound::ui_loop(old, false);
            }
        }
        platinum::sound::ui_loop(snd, true);
        self.st.scroll_snd = Some((snd, Instant::now()));
    }

    fn step_part(&mut self, part: SbPart, value: &mut i32, max: i32, page: i32, step: i32) {
        match part {
            SbPart::Dec => *value -= step,
            SbPart::Inc => *value += step,
            SbPart::PageDec => *value -= (page - step).max(step),
            SbPart::PageInc => *value += (page - step).max(step),
            _ => {}
        }
        *value = (*value).clamp(0, max.max(0));
    }

    /// A list box with an optional icon per row.
    pub fn list(&mut self, r: Rect, rows: &[ListRow], st: &mut ListState) -> ListResp {
        let id = self.id(r, 10);
        self.order.push(id);
        let mut resp = ListResp::default();
        let rh = if rows.iter().any(|r| r.icon.is_some()) { 18 } else { w::LIST_ROW_H };
        let sbw = w::SB;
        let inner = Rect::new(r.x + 1, r.y + 1, r.w - sbw - 1, r.h - 2);
        let visible = (inner.h / rh).max(1);
        let n = rows.len() as i32;
        let max_top = (n - visible).max(0);
        let sc = self.take_scroll(r);
        st.top = (st.top + sc * 3).clamp(0, max_top);
        if self.pressed_in(inner) {
            self.st.focus = Some(id);
            let (_, my) = self.mouse();
            let i = st.top + (my - inner.y) / rh;
            if i >= 0 && i < n && rows[i as usize].enabled {
                let i = i as usize;
                if st.selected != Some(i) {
                    resp.changed = true;
                }
                st.selected = Some(i);
                resp.clicked = Some(i);
                if self.st.input.clicks >= 2 {
                    resp.activated = Some(i);
                }
                self.again = true;
            }
        }
        let focused = self.st.focus == Some(id);
        if focused {
            let mut moved = None;
            if self.key(Key::Up) {
                moved = Some(st.selected.map(|s| s.saturating_sub(1)).unwrap_or(0));
            }
            if self.key(Key::Down) {
                moved = Some(st.selected.map(|s| (s + 1).min(rows.len().saturating_sub(1))).unwrap_or(0));
            }
            if self.key(Key::Home) {
                moved = Some(0);
            }
            if self.key(Key::End) {
                moved = Some(rows.len().saturating_sub(1));
            }
            let t = self.typed();
            if let Some(c) = t.chars().next() {
                let lc = c.to_lowercase().to_string();
                if let Some(i) = rows.iter().position(|r| r.text.to_lowercase().starts_with(&lc)) {
                    moved = Some(i);
                }
            }
            if let Some(m) = moved {
                if !rows.is_empty() {
                    st.selected = Some(m);
                    resp.clicked = Some(m);
                    resp.changed = true;
                    let m = m as i32;
                    if m < st.top {
                        st.top = m;
                    }
                    if m >= st.top + visible {
                        st.top = m - visible + 1;
                    }
                }
            }
        }
        // Draw.
        let ac = self.cx.accent;
        if focused && self.st.focused {
            let bg = self.bg;
            w::focus_ring(self.c, r, &ac, bg);
        }
        self.c.outline(r, BLACK);
        self.c.fill(inner, WHITE);
        self.c.push_clip(inner);
        let f = font::system();
        for k in 0..=visible {
            let i = st.top + k;
            if i >= n {
                break;
            }
            let row = &rows[i as usize];
            let y = inner.y + k * rh;
            let sel = st.selected == Some(i as usize);
            if sel {
                let hl = if self.st.focused { self.cx.highlight } else { gray(0xD) };
                self.c.fill(Rect::new(inner.x, y, inner.w, rh), hl);
            }
            let mut tx = inner.x + 3;
            if let Some(ic) = row.icon {
                self.c.image(ic, tx, y + (rh - ic.h) / 2);
                tx += ic.w + 4;
            }
            let col = if !row.enabled {
                gray(8)
            } else if sel {
                platinum::canvas::ink_for(self.cx.highlight)
            } else {
                BLACK
            };
            let t = f.truncate(row.text, inner.right() - tx - 2);
            f.draw(self.c, tx, y + rh / 2 + 5, &t, col);
        }
        self.c.pop();
        let mut top = st.top;
        if self.scrollbar(Rect::new(r.right() - sbw, r.y, sbw, r.h), true, &mut top, max_top, visible, 1) {
            st.top = top;
        }
        resp
    }

    // ---- pop-up menus and tabs ---------------------------------------------------

    /// A pop-up menu button. Returns true when the choice changed.
    pub fn popup(&mut self, r: Rect, options: &[String], sel: &mut usize) -> bool {
        let r = Rect::new(r.x, r.y, r.w, w::POPUP_H);
        let id = self.id(r, 11);
        let mut changed = false;
        let pressed = self.pressed_in(r);
        let text = options.get(*sel).cloned().unwrap_or_default();
        w::popup_button(self.c, r, &text, pressed, true);
        if pressed {
            platinum::sound::ui(Snd::PopupPress);
            self.st.active = Some(id);
            let items: Vec<MenuItem> = options.iter().enumerate().map(|(i, o)| MenuItem::new(&i.to_string(), o).checked(i == *sel)).collect();
            let s = self.cx.scale;
            let (ox, oy) = self.cx.x.root_origin(self.win);
            let item_y = platinum::menu::item_rect(&items, r.w, *sel).y;
            let rx = ox + (r.x + self.c.ox) * s;
            let ry = oy + (r.y + self.c.oy + 2 - item_y) * s;
            let opts = crate::menutrack::TrackOpts {
                x: rx,
                // Above the screen top is fine: long menus scroll to keep
                // the chosen item under the pointer.
                y: ry,
                min_w: r.w,
                bar: None,
                hilite: Some(*sel),
                accent: self.cx.accent,
                scale: s,
                blinks: self.cx.settings.menu_blinks(),
                held: true,
                sticky: true,
            };
            if let crate::menutrack::TrackResult::Chosen(p) = crate::menutrack::track(&self.cx.x, &items, opts) {
                if let Some(&i) = p.first() {
                    if i != *sel {
                        *sel = i;
                        changed = true;
                    }
                }
            }
            platinum::sound::ui(Snd::PopupRelease);
            self.st.active = None;
            self.st.input.down = false;
            self.again = true;
        }
        changed
    }

    /// A pop-up of string slices.
    pub fn popup_str(&mut self, r: Rect, options: &[&str], sel: &mut usize) -> bool {
        let v: Vec<String> = options.iter().map(|s| s.to_string()).collect();
        self.popup(r, &v, sel)
    }

    /// A tab control over `r`; returns the pane rectangle.
    pub fn tabs(&mut self, r: Rect, labels: &[&str], sel: &mut usize) -> Rect {
        if self.st.input.pressed {
            let (mx, my) = self.mouse();
            if let Some(i) = w::tabs_hit(r, labels, mx, my) {
                platinum::sound::ui(Snd::TabPress);
                if *sel != i {
                    platinum::sound::ui(Snd::TabRelease);
                    *sel = i;
                    self.again = true;
                    self.st.focus = None;
                }
            }
        }
        w::tabs(self.c, r, labels, *sel);
        self.bg = gray(0xE);
        w::tabs_pane(r)
    }

    /// Show a contextual menu if the user right-clicked in `r`.
    pub fn context_menu(&mut self, r: Rect, items: &[MenuItem]) -> Option<String> {
        if !self.right_pressed_in(r) {
            return None;
        }
        self.st.input.right_pressed = false;
        let (rx, ry) = (self.st.input.root_x, self.st.input.root_y);
        let res = self.cx.popup_menu(items, rx, ry);
        self.again = true;
        res
    }

    /// Show a menu at a root point now.
    pub fn popup_menu_at(&mut self, items: &[MenuItem], rx: i32, ry: i32) -> Option<String> {
        let r = self.cx.popup_menu(items, rx, ry);
        self.again = true;
        self.st.input.down = false;
        r
    }

    /// The pointer's root position (physical).
    pub fn root_mouse(&self) -> (i32, i32) {
        (self.st.input.root_x, self.st.input.root_y)
    }

    /// Root position (physical) of a local point.
    pub fn to_root(&self, x: i32, y: i32) -> (i32, i32) {
        let (ox, oy) = self.cx.x.root_origin(self.win);
        let s = self.cx.scale;
        (ox + (x + self.c.ox) * s, oy + (y + self.c.oy) * s)
    }

    /// End a mouse press as if released (after a nested loop took it).
    /// Show `shape` as the pointer over `r`.
    pub fn cursor_rect(&mut self, r: Rect, shape: platinum::cursors::Shape) {
        let cr = r.offset(self.c.ox, self.c.oy);
        self.st.cursor_rects.push((cr, shape));
    }

    pub fn cancel_press(&mut self) {
        self.st.input.down = false;
        self.st.active = None;
    }

    /// A placard: the raised strip Finder windows use for their header.
    pub fn placard(&mut self, r: Rect, text: &str) {
        w::raised(self.c, r, gray(0xD));
        self.c.hline(r.x, r.right() - 1, r.bottom() - 1, gray(0xA));
        font::views().draw_centered(self.c, r.x + r.w / 2, r.y + r.h / 2 + 4, text, BLACK);
    }

    pub fn accent(&self) -> platinum::Accent {
        self.cx.accent
    }
    pub fn highlight(&self) -> Color {
        self.cx.highlight
    }
}
