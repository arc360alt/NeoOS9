//! Text editing model shared by single-line fields and multi-line editors.

use platinum::font::Font;

#[derive(Clone, Debug, Default)]
pub struct TextBuf {
    pub text: String,
    /// Caret (byte index).
    pub cursor: usize,
    /// Selection anchor; equal to `cursor` when nothing is selected.
    pub anchor: usize,
    /// Horizontal scroll for single-line fields (pixels).
    pub scroll_x: i32,
    /// Vertical scroll for editors (pixels).
    pub scroll_y: i32,
    /// Remembered x for up/down movement.
    pub goal_x: Option<i32>,
    undo: Vec<(String, usize, usize)>,
    redo: Vec<(String, usize, usize)>,
    /// Bumped on every change; lets owners notice edits.
    pub version: u64,
    pub multiline: bool,
    pub max_len: Option<usize>,
    /// Set when the caret moved and should be scrolled into view.
    pub reveal: bool,
}

impl TextBuf {
    pub fn new(s: &str) -> TextBuf {
        TextBuf { text: s.to_string(), cursor: s.len(), anchor: s.len(), ..Default::default() }
    }
    pub fn multiline(s: &str) -> TextBuf {
        TextBuf { text: s.to_string(), multiline: true, ..Default::default() }
    }

    pub fn set(&mut self, s: &str) {
        self.text = s.to_string();
        self.cursor = self.cursor.min(self.text.len());
        while !self.text.is_char_boundary(self.cursor) {
            self.cursor -= 1;
        }
        self.anchor = self.cursor;
        self.version += 1;
    }

    pub fn has_selection(&self) -> bool {
        self.cursor != self.anchor
    }
    pub fn sel_range(&self) -> (usize, usize) {
        (self.cursor.min(self.anchor), self.cursor.max(self.anchor))
    }
    pub fn selected(&self) -> &str {
        let (a, b) = self.sel_range();
        &self.text[a..b]
    }
    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
    }

    fn snapshot(&mut self) {
        self.undo.push((self.text.clone(), self.cursor, self.anchor));
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn undo(&mut self) {
        if let Some((t, c, a)) = self.undo.pop() {
            self.redo.push((std::mem::take(&mut self.text), self.cursor, self.anchor));
            self.text = t;
            self.cursor = c;
            self.anchor = a;
            self.version += 1;
            self.reveal = true;
        }
    }
    pub fn redo(&mut self) {
        if let Some((t, c, a)) = self.redo.pop() {
            self.undo.push((std::mem::take(&mut self.text), self.cursor, self.anchor));
            self.text = t;
            self.cursor = c;
            self.anchor = a;
            self.version += 1;
            self.reveal = true;
        }
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn delete_selection(&mut self) -> bool {
        if !self.has_selection() {
            return false;
        }
        let (a, b) = self.sel_range();
        self.text.replace_range(a..b, "");
        self.cursor = a;
        self.anchor = a;
        self.version += 1;
        true
    }

    pub fn insert(&mut self, s: &str) {
        let s: String = if self.multiline { s.replace("\r\n", "\n") } else { s.replace(['\n', '\r'], " ") };
        // Group consecutive typing into one undo step per word.
        let boundary = s.len() != 1 || s.starts_with(' ') || self.has_selection() || self.undo.is_empty();
        if boundary {
            self.snapshot();
        }
        self.delete_selection();
        if let Some(max) = self.max_len {
            if self.text.chars().count() + s.chars().count() > max {
                return;
            }
        }
        self.text.insert_str(self.cursor, &s);
        self.cursor += s.len();
        self.anchor = self.cursor;
        self.goal_x = None;
        self.version += 1;
        self.reveal = true;
    }

    fn prev_boundary(&self, i: usize) -> usize {
        let mut j = i.saturating_sub(1);
        while j > 0 && !self.text.is_char_boundary(j) {
            j -= 1;
        }
        j
    }
    fn next_boundary(&self, i: usize) -> usize {
        let mut j = (i + 1).min(self.text.len());
        while j < self.text.len() && !self.text.is_char_boundary(j) {
            j += 1;
        }
        j
    }
    fn word_left(&self, i: usize) -> usize {
        let b = self.text[..i].trim_end_matches(|c: char| !c.is_alphanumeric());
        let b2 = b.trim_end_matches(|c: char| c.is_alphanumeric());
        b2.len()
    }
    fn word_right(&self, i: usize) -> usize {
        let rest = &self.text[i..];
        let skip = rest.len() - rest.trim_start_matches(|c: char| !c.is_alphanumeric()).len();
        let rest2 = &rest[skip..];
        let word = rest2.len() - rest2.trim_start_matches(|c: char| c.is_alphanumeric()).len();
        i + skip + word
    }

    pub fn backspace(&mut self, word: bool) {
        self.snapshot();
        if self.delete_selection() {
            return;
        }
        if self.cursor == 0 {
            return;
        }
        let start = if word { self.word_left(self.cursor) } else { self.prev_boundary(self.cursor) };
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
        self.anchor = start;
        self.version += 1;
        self.reveal = true;
    }

    pub fn delete_forward(&mut self, word: bool) {
        self.snapshot();
        if self.delete_selection() {
            return;
        }
        if self.cursor >= self.text.len() {
            return;
        }
        let end = if word { self.word_right(self.cursor) } else { self.next_boundary(self.cursor) };
        self.text.replace_range(self.cursor..end, "");
        self.version += 1;
        self.reveal = true;
    }

    fn move_to(&mut self, i: usize, extend: bool) {
        self.cursor = i.min(self.text.len());
        if !extend {
            self.anchor = self.cursor;
        }
        self.reveal = true;
    }

    pub fn left(&mut self, extend: bool, word: bool) {
        if self.has_selection() && !extend {
            let (a, _) = self.sel_range();
            self.move_to(a, false);
        } else {
            let i = if word { self.word_left(self.cursor) } else { self.prev_boundary(self.cursor) };
            self.move_to(i, extend);
        }
        self.goal_x = None;
    }
    pub fn right(&mut self, extend: bool, word: bool) {
        if self.has_selection() && !extend {
            let (_, b) = self.sel_range();
            self.move_to(b, false);
        } else {
            let i = if word { self.word_right(self.cursor) } else { self.next_boundary(self.cursor) };
            self.move_to(i, extend);
        }
        self.goal_x = None;
    }
    pub fn home(&mut self, extend: bool, lines: &[(usize, usize)]) {
        let i = if self.multiline { lines.get(line_of(lines, self.cursor)).map(|l| l.0).unwrap_or(0) } else { 0 };
        self.move_to(i, extend);
        self.goal_x = None;
    }
    pub fn end(&mut self, extend: bool, lines: &[(usize, usize)]) {
        let i = if self.multiline { lines.get(line_of(lines, self.cursor)).map(|l| l.1).unwrap_or(self.text.len()) } else { self.text.len() };
        self.move_to(i, extend);
        self.goal_x = None;
    }
    pub fn doc_start(&mut self, extend: bool) {
        self.move_to(0, extend);
    }
    pub fn doc_end(&mut self, extend: bool) {
        self.move_to(self.text.len(), extend);
    }

    /// Move the caret by `delta` visual lines.
    pub fn vertical(&mut self, delta: i32, extend: bool, lines: &[(usize, usize)], f: &Font) {
        if lines.is_empty() {
            return;
        }
        let li = line_of(lines, self.cursor);
        let (ls, _) = lines[li];
        let x = self.goal_x.unwrap_or_else(|| f.width(&self.text[ls..self.cursor]));
        let target = li as i32 + delta;
        let i = if target < 0 {
            0
        } else if target as usize >= lines.len() {
            self.text.len()
        } else {
            let (s, e) = lines[target as usize];
            s + f.index_at(&self.text[s..e], x)
        };
        self.move_to(i, extend);
        self.goal_x = Some(x);
    }

    /// Select the word around byte `i` (double click).
    pub fn select_word(&mut self, i: usize) {
        let (start, end) = self.word_at(i);
        self.anchor = start;
        self.cursor = end;
    }

    /// The word around byte `i`: (start, end).
    pub fn word_at(&self, i: usize) -> (usize, usize) {
        let i = i.min(self.text.len());
        let is_w = |c: char| c.is_alphanumeric() || c == '_';
        let start = self.text[..i].char_indices().rev().take_while(|(_, c)| is_w(*c)).last().map(|(j, _)| j).unwrap_or(i);
        let end = self.text[i..].char_indices().take_while(|(_, c)| is_w(*c)).last().map(|(j, c)| i + j + c.len_utf8()).unwrap_or(i);
        (start, end)
    }
}

/// Visual lines for `text` wrapped at `width` pixels: (start, end) byte
/// ranges, `end` excluding the newline.
pub fn layout_lines(text: &str, f: &Font, width: i32, wrap: bool) -> Vec<(usize, usize)> {
    let mut out = vec![];
    let mut start = 0;
    for para in text.split('\n') {
        let pend = start + para.len();
        if !wrap || f.width(para) <= width {
            out.push((start, pend));
        } else {
            let mut ls = start;
            let mut w = 0;
            let mut last_space: Option<usize> = None;
            let mut i = start;
            for c in para.chars() {
                let cw = f.width(c.encode_utf8(&mut [0; 4]));
                if w + cw > width && i > ls {
                    let brk = match last_space {
                        Some(sp) if sp > ls => sp,
                        _ => i,
                    };
                    out.push((ls, brk));
                    ls = brk;
                    w = f.width(&text[ls..i]);
                    last_space = None;
                }
                w += cw;
                i += c.len_utf8();
                if c == ' ' {
                    last_space = Some(i);
                }
            }
            out.push((ls, pend));
        }
        start = pend + 1;
    }
    if out.is_empty() {
        out.push((0, 0));
    }
    out
}

/// The visual line containing byte `i` (a caret at a wrap point belongs to
/// the following line).
pub fn line_of(lines: &[(usize, usize)], i: usize) -> usize {
    for (k, &(s, e)) in lines.iter().enumerate() {
        let next_start = lines.get(k + 1).map(|l| l.0);
        if i >= s && (i < e || (i == e && next_start != Some(e))) {
            return k;
        }
        if i == e && next_start == Some(e) {
            continue;
        }
    }
    lines.len().saturating_sub(1)
}
