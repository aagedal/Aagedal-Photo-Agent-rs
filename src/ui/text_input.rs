use gpui::{ClipboardItem, KeyDownEvent};
use std::cell::RefCell;

thread_local! {
    /// Cocoa-style kill buffer shared by every text field (⌃K / ⌃Y on macOS).
    static KILL_BUFFER: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Outcome of handling a key event on a text field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKeyAction {
    /// Text content was modified.
    Changed,
    /// Cursor position, selection, or clipboard copy occurred without modifying text content.
    CursorMoved,
    /// User pressed Enter on a single-line field (or Cmd/Ctrl+Enter on any field).
    Submit,
    /// User pressed Cmd/Ctrl+Enter (Save & Next in Caption Workspace).
    SubmitAndNext { expand_vars: bool },
    /// User pressed Escape (unfocus input).
    Cancel,
    /// User pressed Tab / Shift-Tab.
    Tab(bool),
    /// Key was not consumed.
    Ignored,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TextSnapshot {
    value: String,
    cursor: usize,
    anchor: Option<usize>,
}

/// Full-featured cross-platform UTF-8 text buffer for GPUI inputs supporting:
/// - True selection (`anchor` + `cursor`), `Shift+Arrows/Home/End`, `Cmd/Ctrl+A` select-all
/// - Word navigation & deletion (`Alt/Ctrl+Left/Right/Backspace/Delete`)
/// - Multiline `Up`/`Down` navigation
/// - Selection-aware Copy/Cut/Paste
/// - Per-field Undo/Redo (`Cmd/Ctrl+Z` / `Cmd/Ctrl+Shift+Z`)
/// - Password masking & segment rendering for crisp selection highlight + caret
#[derive(Debug, Clone, Default)]
pub struct TextFieldBuffer {
    pub value: String,
    pub cursor: usize, // character offset (0..=chars().count())
    pub anchor: Option<usize>,
    pub multiline: bool,
    undo_stack: Vec<TextSnapshot>,
    redo_stack: Vec<TextSnapshot>,
}

impl TextFieldBuffer {
    pub fn single_line(value: impl Into<String>) -> Self {
        let s = value.into();
        let len = s.chars().count();
        Self {
            value: s,
            cursor: len,
            anchor: None,
            multiline: false,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn multi_line(value: impl Into<String>) -> Self {
        let s = value.into();
        let len = s.chars().count();
        Self {
            value: s,
            cursor: len,
            anchor: None,
            multiline: true,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn set_value(&mut self, value: impl Into<String>) {
        self.value = value.into();
        self.cursor = self.value.chars().count();
        self.anchor = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    pub fn clear(&mut self) {
        if !self.value.is_empty() {
            self.push_undo();
        }
        self.value.clear();
        self.cursor = 0;
        self.anchor = None;
    }

    pub fn select_all(&mut self) {
        let len = self.char_len();
        if len > 0 {
            self.anchor = Some(0);
            self.cursor = len;
        } else {
            self.anchor = None;
            self.cursor = 0;
        }
    }

    pub fn selected_range(&self) -> Option<(usize, usize)> {
        let a = self.anchor?;
        if a == self.cursor {
            None
        } else {
            Some((a.min(self.cursor), a.max(self.cursor)))
        }
    }

    pub fn selected_text(&self) -> Option<&str> {
        let (s, e) = self.selected_range()?;
        let bs = self.char_to_byte(s);
        let be = self.char_to_byte(e);
        Some(&self.value[bs..be])
    }

    fn push_undo(&mut self) {
        let snap = TextSnapshot {
            value: self.value.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
        };
        if self.undo_stack.last() != Some(&snap) {
            self.undo_stack.push(snap);
            if self.undo_stack.len() > 64 {
                self.undo_stack.remove(0);
            }
            self.redo_stack.clear();
        }
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack.push(TextSnapshot {
            value: self.value.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
        });
        self.value = prev.value;
        self.cursor = prev.cursor.min(self.char_len());
        self.anchor = prev.anchor.map(|a| a.min(self.char_len()));
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack.push(TextSnapshot {
            value: self.value.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
        });
        self.value = next.value;
        self.cursor = next.cursor.min(self.char_len());
        self.anchor = next.anchor.map(|a| a.min(self.char_len()));
        true
    }

    fn delete_selection_internal(&mut self) -> bool {
        let Some((s, e)) = self.selected_range() else {
            return false;
        };
        let bs = self.char_to_byte(s);
        let be = self.char_to_byte(e);
        self.value.replace_range(bs..be, "");
        self.cursor = s;
        self.anchor = None;
        true
    }

    pub fn insert_str(&mut self, s: &str) {
        self.push_undo();
        self.delete_selection_internal();
        let byte_idx = self.char_to_byte(self.cursor);
        self.value.insert_str(byte_idx, s);
        self.cursor += s.chars().count();
        self.anchor = None;
    }

    /// Replace any trailing `{partial` token right before the cursor (for inline `{` variable autocomplete).
    pub fn replace_active_brace_token(&mut self, replacement: &str) -> bool {
        let byte_cursor = self.char_to_byte(self.cursor);
        let prefix = &self.value[..byte_cursor];
        let Some(open_byte) = prefix.rfind('{') else {
            return false;
        };
        if prefix[open_byte..].contains('}') {
            return false;
        }
        self.push_undo();
        let open_char = self.value[..open_byte].chars().count();
        self.value.replace_range(open_byte..byte_cursor, replacement);
        self.cursor = open_char + replacement.chars().count();
        self.anchor = None;
        true
    }

    /// If the cursor is currently inside an unclosed `{partial`, return `Some(partial)`.
    pub fn active_brace_prefix(&self) -> Option<&str> {
        let byte_cursor = self.char_to_byte(self.cursor);
        let prefix = &self.value[..byte_cursor];
        let open_byte = prefix.rfind('{')?;
        let after = &prefix[open_byte + 1..];
        if after.contains('}') || after.contains('\n') || after.contains(' ') {
            return None;
        }
        Some(after)
    }

    /// UTF-8 byte offset of the caret in `value` (`cursor` is a character offset).
    pub fn cursor_byte(&self) -> usize {
        self.char_to_byte(self.cursor)
    }

    /// Undo-aware replacement of the whole value, placing the caret at `sel_end_byte` and
    /// selecting `[sel_start_byte..sel_end_byte)` when non-empty (byte offsets into `new_value`).
    pub fn replace_value_with_selection(
        &mut self,
        new_value: String,
        sel_start_byte: usize,
        sel_end_byte: usize,
    ) {
        let end_byte = sel_end_byte.min(new_value.len());
        let start_byte = sel_start_byte.min(end_byte);
        if !new_value.is_char_boundary(start_byte) || !new_value.is_char_boundary(end_byte) {
            return;
        }
        self.push_undo();
        let start = new_value[..start_byte].chars().count();
        let end = new_value[..end_byte].chars().count();
        self.value = new_value;
        self.cursor = end;
        self.anchor = (start != end).then_some(start);
    }

    fn char_to_byte(&self, char_idx: usize) -> usize {
        self.value
            .char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(self.value.len())
    }

    fn char_len(&self) -> usize {
        self.value.chars().count()
    }

    fn prev_word_boundary(&self, from: usize) -> usize {
        if from == 0 {
            return 0;
        }
        let chars: Vec<char> = self.value.chars().collect();
        let mut i = from.min(chars.len());
        while i > 0 && !chars[i - 1].is_alphanumeric() {
            i -= 1;
        }
        while i > 0 && chars[i - 1].is_alphanumeric() {
            i -= 1;
        }
        i
    }

    fn next_word_boundary(&self, from: usize) -> usize {
        let chars: Vec<char> = self.value.chars().collect();
        let len = chars.len();
        let mut i = from.min(len);
        while i < len && !chars[i].is_alphanumeric() {
            i += 1;
        }
        while i < len && chars[i].is_alphanumeric() {
            i += 1;
        }
        i
    }

    fn move_cursor(&mut self, target: usize, extend_selection: bool) {
        let clamped = target.min(self.char_len());
        if extend_selection {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
            self.cursor = clamped;
            if self.anchor == Some(self.cursor) {
                self.anchor = None;
            }
        } else {
            self.cursor = clamped;
            self.anchor = None;
        }
    }

    fn move_vertical(&mut self, delta: isize, extend_selection: bool) {
        let chars: Vec<char> = self.value.chars().collect();
        // Build line start char indices
        let mut starts = vec![0usize];
        for (idx, &ch) in chars.iter().enumerate() {
            if ch == '\n' {
                starts.push(idx + 1);
            }
        }
        let cur_line = starts
            .iter()
            .rposition(|&s| s <= self.cursor)
            .unwrap_or(0);
        let col = self.cursor - starts[cur_line];
        let target_line = (cur_line as isize + delta).clamp(0, starts.len() as isize - 1) as usize;
        if target_line == cur_line {
            let dest = if delta < 0 { 0 } else { chars.len() };
            self.move_cursor(dest, extend_selection);
            return;
        }
        let line_start = starts[target_line];
        let line_end = if target_line + 1 < starts.len() {
            starts[target_line + 1] - 1 // exclude '\n'
        } else {
            chars.len()
        };
        let dest = (line_start + col).min(line_end);
        self.move_cursor(dest, extend_selection);
    }

    /// Character index of the start of the line containing `at`.
    fn line_start(&self, at: usize) -> usize {
        let chars: Vec<char> = self.value.chars().collect();
        let mut i = at.min(chars.len());
        while i > 0 && chars[i - 1] != '\n' {
            i -= 1;
        }
        i
    }

    /// Character index of the end of the line containing `at` (before its newline).
    fn line_end(&self, at: usize) -> usize {
        let chars: Vec<char> = self.value.chars().collect();
        let mut i = at.min(chars.len());
        while i < chars.len() && chars[i] != '\n' {
            i += 1;
        }
        i
    }

    /// Removes characters `[start, end)` with one undo step. Returns whether anything changed.
    fn delete_char_range(&mut self, start: usize, end: usize) -> bool {
        let end = end.min(self.char_len());
        if start >= end {
            return false;
        }
        self.push_undo();
        let bs = self.char_to_byte(start);
        let be = self.char_to_byte(end);
        self.value.replace_range(bs..be, "");
        self.cursor = start;
        self.anchor = None;
        true
    }

    /// Cocoa's standard Control-key bindings (`StandardKeyBinding.dict`) on macOS. Every
    /// ⌃+letter is consumed so it never reaches an app command while typing.
    fn handle_cocoa_control_key(
        &mut self,
        key: &str,
        shift: bool,
        alt: bool,
        write_clipboard: impl FnOnce(ClipboardItem),
    ) -> TextKeyAction {
        if alt {
            return TextKeyAction::Ignored;
        }
        match key {
            // ⌃A / ⌃E: beginning / end of line (paragraph).
            "a" => {
                let t = self.line_start(self.cursor);
                self.move_cursor(t, shift);
                TextKeyAction::CursorMoved
            }
            "e" => {
                let t = self.line_end(self.cursor);
                self.move_cursor(t, shift);
                TextKeyAction::CursorMoved
            }
            // ⌃B / ⌃F: back / forward one character.
            "b" => {
                self.move_cursor(self.cursor.saturating_sub(1), shift);
                TextKeyAction::CursorMoved
            }
            "f" => {
                self.move_cursor((self.cursor + 1).min(self.char_len()), shift);
                TextKeyAction::CursorMoved
            }
            // ⌃P / ⌃N: previous / next line.
            "p" => {
                if self.multiline {
                    self.move_vertical(-1, shift);
                } else {
                    self.move_cursor(0, shift);
                }
                TextKeyAction::CursorMoved
            }
            "n" => {
                if self.multiline {
                    self.move_vertical(1, shift);
                } else {
                    self.move_cursor(self.char_len(), shift);
                }
                TextKeyAction::CursorMoved
            }
            // ⌃D: delete forward. ⌃H: delete backward.
            "d" => {
                if self.selected_range().is_some() {
                    self.push_undo();
                    self.delete_selection_internal();
                } else {
                    self.delete_char_range(self.cursor, self.cursor + 1);
                }
                TextKeyAction::Changed
            }
            "h" => {
                if self.selected_range().is_some() {
                    self.push_undo();
                    self.delete_selection_internal();
                } else if self.cursor > 0 {
                    self.delete_char_range(self.cursor - 1, self.cursor);
                }
                TextKeyAction::Changed
            }
            // ⌃K: kill to the end of the line (or the newline itself at line end) into the
            // kill buffer. ⌃Y: yank it back.
            "k" => {
                let end = self.line_end(self.cursor);
                let end = if end == self.cursor && end < self.char_len() { end + 1 } else { end };
                let bs = self.char_to_byte(self.cursor);
                let be = self.char_to_byte(end);
                let killed = self.value[bs..be].to_string();
                if !killed.is_empty() {
                    KILL_BUFFER.with(|k| *k.borrow_mut() = killed);
                    self.delete_char_range(self.cursor, end);
                }
                TextKeyAction::Changed
            }
            "y" => {
                let text = KILL_BUFFER.with(|k| k.borrow().clone());
                if !text.is_empty() {
                    let clean = if self.multiline { text } else { text.replace('\n', " ") };
                    self.insert_str(&clean);
                }
                TextKeyAction::Changed
            }
            // ⌃T: transpose the characters around the caret.
            "t" => {
                let len = self.char_len();
                if len >= 2 && self.cursor > 0 {
                    let pos = if self.cursor >= len { len - 1 } else { self.cursor };
                    let mut chars: Vec<char> = self.value.chars().collect();
                    self.push_undo();
                    chars.swap(pos - 1, pos);
                    self.value = chars.into_iter().collect();
                    self.cursor = (pos + 1).min(len);
                    self.anchor = None;
                }
                TextKeyAction::Changed
            }
            // ⌃O: open a line after the caret (multi-line fields only).
            "o" => {
                if self.multiline {
                    let at = self.cursor;
                    self.insert_str("\n");
                    self.cursor = at;
                }
                TextKeyAction::Changed
            }
            // ⌃V: page down; with one line, the end of the text.
            "v" => {
                self.move_cursor(self.char_len(), shift);
                TextKeyAction::CursorMoved
            }
            // ⌃C / ⌃X / ⌃Z and other letters do nothing in Cocoa text, but stay consumed.
            k if k.chars().count() == 1 && k.chars().all(char::is_alphabetic) => {
                let _ = write_clipboard;
                TextKeyAction::CursorMoved
            }
            _ => TextKeyAction::Ignored,
        }
    }

    pub fn handle_key(
        &mut self,
        event: &KeyDownEvent,
        clipboard_text: Option<String>,
        write_clipboard: impl FnOnce(ClipboardItem),
    ) -> TextKeyAction {
        let ks = &event.keystroke;
        // Canonical modifiers: `cmd` is ⌘ on macOS and Ctrl elsewhere; `ctrl` is ⌃ on macOS
        // (Super elsewhere). Control is never treated as Command on macOS.
        let mods = crate::keyboard::canonical_modifiers(&ks.modifiers);
        let cmd = mods.command();
        let ctrl = mods.control();
        let alt = mods.option();
        let shift = mods.shift();
        let key = ks.key.as_str();
        let mac = cfg!(target_os = "macos");

        // ⌘↩ submits and advances (Cmd/Ctrl+Shift+Enter: Save, Expand & Next). On macOS ⌃↩
        // is SwiftUI's default Save & Next; the caption workspace routes ⌃⌥↩ (Write & Next)
        // before the field sees it.
        if key == "enter" && (cmd || (mac && ctrl)) {
            return TextKeyAction::SubmitAndNext { expand_vars: shift };
        }

        // Cocoa's Control-key text bindings (macOS). While a text field owns input, every
        // ⌃+letter stays with the field and never reaches app commands.
        if mac && ctrl && !cmd {
            return self.handle_cocoa_control_key(key, shift, alt, write_clipboard);
        }

        if cmd && !ctrl {
            match key {
                "c" => {
                    // Like Cocoa: Copy with no selection does nothing.
                    if let Some(text) = self.selected_text().map(str::to_string) {
                        write_clipboard(ClipboardItem::new_string(text));
                    }
                    return TextKeyAction::CursorMoved;
                }
                "x" => {
                    // Like Cocoa: Cut with no selection does nothing.
                    let Some(sel) = self.selected_text().map(|s| s.to_string()) else {
                        return TextKeyAction::CursorMoved;
                    };
                    write_clipboard(ClipboardItem::new_string(sel));
                    self.push_undo();
                    self.delete_selection_internal();
                    return TextKeyAction::Changed;
                }
                "v" => {
                    if let Some(text) = clipboard_text {
                        let clean = if self.multiline {
                            text
                        } else {
                            text.replace(['\r', '\n'], " ")
                        };
                        self.insert_str(&clean);
                        return TextKeyAction::Changed;
                    }
                    return TextKeyAction::Ignored;
                }
                "a" => {
                    self.select_all();
                    return TextKeyAction::CursorMoved;
                }
                "z" if !shift => {
                    self.undo();
                    return TextKeyAction::Changed;
                }
                "z" if shift => {
                    self.redo();
                    return TextKeyAction::Changed;
                }
                "y" if !mac => {
                    self.redo();
                    return TextKeyAction::Changed;
                }
                "left" => {
                    let target = if mac {
                        self.line_start(self.cursor)
                    } else {
                        self.prev_word_boundary(self.cursor)
                    };
                    self.move_cursor(target, shift);
                    return TextKeyAction::CursorMoved;
                }
                "right" => {
                    let target = if mac {
                        self.line_end(self.cursor)
                    } else {
                        self.next_word_boundary(self.cursor)
                    };
                    self.move_cursor(target, shift);
                    return TextKeyAction::CursorMoved;
                }
                "up" if mac => {
                    self.move_cursor(0, shift);
                    return TextKeyAction::CursorMoved;
                }
                "down" if mac => {
                    self.move_cursor(self.char_len(), shift);
                    return TextKeyAction::CursorMoved;
                }
                "backspace" => {
                    if self.selected_range().is_some() {
                        self.push_undo();
                        self.delete_selection_internal();
                    } else if mac {
                        // ⌘⌫ deletes to the beginning of the line (Cocoa).
                        let start = self.line_start(self.cursor);
                        self.delete_char_range(start, self.cursor);
                    } else {
                        // Ctrl+Backspace on Linux/Windows = delete previous word
                        let start_ch = self.prev_word_boundary(self.cursor);
                        self.delete_char_range(start_ch, self.cursor);
                    }
                    return TextKeyAction::Changed;
                }
                "delete" => {
                    if self.selected_range().is_some() {
                        self.push_undo();
                        self.delete_selection_internal();
                    } else if mac {
                        // ⌘⌦ deletes to the end of the line (Cocoa).
                        let end = self.line_end(self.cursor);
                        self.delete_char_range(self.cursor, end);
                    } else {
                        let end_ch = self.next_word_boundary(self.cursor);
                        self.delete_char_range(self.cursor, end_ch);
                    }
                    return TextKeyAction::Changed;
                }
                _ => return TextKeyAction::Ignored,
            }
        }
        if cmd || ctrl {
            // Any other ⌘/⌃ (Ctrl/Super) combination is not text input.
            return TextKeyAction::Ignored;
        }

        // Alt/Option word navigation & deletion (macOS + Linux standard)
        if alt {
            match key {
                "left" => {
                    let target = self.prev_word_boundary(self.cursor);
                    self.move_cursor(target, shift);
                    return TextKeyAction::CursorMoved;
                }
                "right" => {
                    let target = self.next_word_boundary(self.cursor);
                    self.move_cursor(target, shift);
                    return TextKeyAction::CursorMoved;
                }
                "backspace" => {
                    if self.selected_range().is_some() {
                        self.push_undo();
                        self.delete_selection_internal();
                    } else {
                        let start_ch = self.prev_word_boundary(self.cursor);
                        if start_ch < self.cursor {
                            self.push_undo();
                            let bs = self.char_to_byte(start_ch);
                            let be = self.char_to_byte(self.cursor);
                            self.value.replace_range(bs..be, "");
                            self.cursor = start_ch;
                        }
                    }
                    return TextKeyAction::Changed;
                }
                "delete" => {
                    if self.selected_range().is_some() {
                        self.push_undo();
                        self.delete_selection_internal();
                    } else {
                        let end_ch = self.next_word_boundary(self.cursor);
                        if end_ch > self.cursor {
                            self.push_undo();
                            let bs = self.char_to_byte(self.cursor);
                            let be = self.char_to_byte(end_ch);
                            self.value.replace_range(bs..be, "");
                        }
                    }
                    return TextKeyAction::Changed;
                }
                _ => {}
            }
        }

        match key {
            "escape" => return TextKeyAction::Cancel,
            "tab" => return TextKeyAction::Tab(shift),
            "enter" => {
                if self.multiline && !shift {
                    self.insert_str("\n");
                    return TextKeyAction::Changed;
                }
                return TextKeyAction::Submit;
            }
            "backspace" => {
                if self.selected_range().is_some() {
                    self.push_undo();
                    self.delete_selection_internal();
                } else if self.cursor > 0 {
                    self.push_undo();
                    let end = self.char_to_byte(self.cursor);
                    let start = self.char_to_byte(self.cursor - 1);
                    self.value.replace_range(start..end, "");
                    self.cursor -= 1;
                }
                return TextKeyAction::Changed;
            }
            "delete" => {
                if self.selected_range().is_some() {
                    self.push_undo();
                    self.delete_selection_internal();
                } else if self.cursor < self.char_len() {
                    self.push_undo();
                    let start = self.char_to_byte(self.cursor);
                    let end = self.char_to_byte(self.cursor + 1);
                    self.value.replace_range(start..end, "");
                }
                return TextKeyAction::Changed;
            }
            "left" => {
                if !shift && let Some((s, _)) = self.selected_range() {
                    self.move_cursor(s, false);
                } else {
                    self.move_cursor(self.cursor.saturating_sub(1), shift);
                }
                return TextKeyAction::CursorMoved;
            }
            "right" => {
                if !shift && let Some((_, e)) = self.selected_range() {
                    self.move_cursor(e, false);
                } else {
                    self.move_cursor((self.cursor + 1).min(self.char_len()), shift);
                }
                return TextKeyAction::CursorMoved;
            }
            "up" if self.multiline => {
                self.move_vertical(-1, shift);
                return TextKeyAction::CursorMoved;
            }
            "down" if self.multiline => {
                self.move_vertical(1, shift);
                return TextKeyAction::CursorMoved;
            }
            "home" => {
                self.move_cursor(0, shift);
                return TextKeyAction::CursorMoved;
            }
            "end" => {
                self.move_cursor(self.char_len(), shift);
                return TextKeyAction::CursorMoved;
            }
            _ => {}
        }

        if let Some(ch) = &ks.key_char
            && !ch.is_empty()
            && !ch.chars().all(|c| c.is_control())
        {
            self.insert_str(ch);
            return TextKeyAction::Changed;
        }

        if key == "space" {
            self.insert_str(" ");
            return TextKeyAction::Changed;
        }

        TextKeyAction::Ignored
    }

    /// Return text with a caret inserted (or `[selected]` indicator when selection is active).
    pub fn display_with_caret(&self, focused: bool) -> String {
        self.display_formatted(focused, false)
    }

    /// Return password-masked (`•`) text with caret when focused.
    pub fn display_masked_with_caret(&self, focused: bool) -> String {
        self.display_formatted(focused, true)
    }

    /// Split into `(before, selected, after)` segments for highlighted rendering.
    pub fn display_segments(&self, masked: bool) -> (String, String, String) {
        let len = self.char_len();
        let text: String = if masked {
            "•".repeat(len)
        } else {
            self.value.clone()
        };
        let char_to_b = |s: &str, ci: usize| -> usize {
            s.char_indices().nth(ci).map(|(b, _)| b).unwrap_or(s.len())
        };
        if let Some((s, e)) = self.selected_range() {
            let bs = char_to_b(&text, s);
            let be = char_to_b(&text, e);
            (
                text[..bs].to_string(),
                text[bs..be].to_string(),
                text[be..].to_string(),
            )
        } else {
            let bc = char_to_b(&text, self.cursor.min(len));
            (text[..bc].to_string(), String::new(), text[bc..].to_string())
        }
    }

    fn display_formatted(&self, focused: bool, masked: bool) -> String {
        let len = self.char_len();
        let text: String = if masked {
            "•".repeat(len)
        } else {
            self.value.clone()
        };
        if !focused {
            return text;
        }
        let char_to_b = |s: &str, ci: usize| -> usize {
            s.char_indices().nth(ci).map(|(b, _)| b).unwrap_or(s.len())
        };
        if let Some((s, e)) = self.selected_range() {
            let bs = char_to_b(&text, s);
            let be = char_to_b(&text, e);
            format!("{}[{}]{}", &text[..bs], &text[bs..be], &text[be..])
        } else {
            let bc = char_to_b(&text, self.cursor.min(len));
            let mut out = String::with_capacity(text.len() + 3);
            out.push_str(&text[..bc]);
            out.push('▏');
            out.push_str(&text[bc..]);
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(source: &str) -> KeyDownEvent {
        let os = if cfg!(target_os = "macos") {
            gpui::OperatingSystem::Mac
        } else {
            gpui::OperatingSystem::Linux
        };
        KeyDownEvent {
            keystroke: gpui::Keystroke::parse_with_os(source, os).unwrap(),
            is_held: false,
            prefer_character_input: false,
        }
    }

    #[test]
    fn copy_and_cut_without_selection_do_nothing() {
        let mut buf = TextFieldBuffer::single_line("Oslo");
        let mut wrote = false;
        let copy = if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" };
        let cut = if cfg!(target_os = "macos") { "cmd-x" } else { "ctrl-x" };
        assert_eq!(buf.handle_key(&key(copy), None, |_| wrote = true), TextKeyAction::CursorMoved);
        assert!(!wrote);
        assert_eq!(buf.handle_key(&key(cut), None, |_| wrote = true), TextKeyAction::CursorMoved);
        assert!(!wrote);
        assert_eq!(buf.value, "Oslo");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn cocoa_control_bindings_edit_text_and_stay_in_the_field() {
        let mut buf = TextFieldBuffer::single_line("hello world");
        // ⌃A / ⌃E move to the line edges.
        assert_eq!(buf.handle_key(&key("ctrl-a"), None, |_| {}), TextKeyAction::CursorMoved);
        assert_eq!(buf.cursor, 0);
        assert_eq!(buf.handle_key(&key("ctrl-e"), None, |_| {}), TextKeyAction::CursorMoved);
        assert_eq!(buf.cursor, 11);
        // ⌃B, ⌃H delete backward; ⌃D forward.
        buf.handle_key(&key("ctrl-b"), None, |_| {});
        assert_eq!(buf.cursor, 10);
        buf.handle_key(&key("ctrl-h"), None, |_| {});
        assert_eq!(buf.value, "hello word");
        buf.handle_key(&key("ctrl-d"), None, |_| {});
        assert_eq!(buf.value, "hello wor");
        // ⌃K kills to the end of the line; ⌃Y yanks it back.
        buf.handle_key(&key("ctrl-a"), None, |_| {});
        buf.handle_key(&key("ctrl-f"), None, |_| {});
        buf.handle_key(&key("ctrl-k"), None, |_| {});
        assert_eq!(buf.value, "h");
        buf.handle_key(&key("ctrl-y"), None, |_| {});
        assert_eq!(buf.value, "hello wor");
        // ⌃T transposes.
        let mut t = TextFieldBuffer::single_line("ab");
        t.handle_key(&key("ctrl-t"), None, |_| {});
        assert_eq!(t.value, "ba");
        // Other ⌃ letters are consumed without editing (they never reach app commands).
        assert_ne!(t.handle_key(&key("ctrl-s"), None, |_| {}), TextKeyAction::Ignored);
        assert_eq!(t.value, "ba");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn command_backspace_deletes_to_line_start() {
        let mut buf = TextFieldBuffer::multi_line("first\nsecond");
        buf.handle_key(&key("cmd-backspace"), None, |_| {});
        assert_eq!(buf.value, "first\n");
    }

    #[test]
    fn select_all_replace_and_undo_redo_work() {
        let mut buf = TextFieldBuffer::single_line("Oslo, Norway");
        buf.select_all();
        assert_eq!(buf.selected_text(), Some("Oslo, Norway"));

        buf.insert_str("Bergen");
        assert_eq!(buf.value, "Bergen");
        assert_eq!(buf.selected_range(), None);

        assert!(buf.undo());
        assert_eq!(buf.value, "Oslo, Norway");
        assert!(buf.redo());
        assert_eq!(buf.value, "Bergen");
    }

    #[test]
    fn word_boundaries_and_brace_autocomplete_work() {
        let mut buf = TextFieldBuffer::single_line("Press {dateCap");
        assert_eq!(buf.active_brace_prefix(), Some("dateCap"));
        assert!(buf.replace_active_brace_token("{dateCaptured:YYYY-MM-DD}"));
        assert_eq!(buf.value, "Press {dateCaptured:YYYY-MM-DD}");
        assert_eq!(buf.active_brace_prefix(), None);

        let prev = buf.prev_word_boundary(buf.value.chars().count());
        assert!(prev < buf.value.chars().count());
    }

    #[test]
    fn multiline_vertical_navigation_moves_between_lines() {
        let mut buf = TextFieldBuffer::multi_line("Line one\nLine two");
        assert_eq!(buf.cursor, 17);
        buf.move_vertical(-1, false);
        assert_eq!(buf.cursor, 8);
        buf.move_vertical(1, true);
        assert_eq!(buf.selected_range(), Some((8, 17)));
    }

    #[test]
    fn cursor_byte_and_selection_replacement_are_utf8_safe() {
        let mut buf = TextFieldBuffer::single_line("Støre {da");
        // `cursor` counts characters; `cursor_byte` accounts for the two-byte `ø`.
        assert_eq!(buf.cursor, 9);
        assert_eq!(buf.cursor_byte(), 10);

        let text = "Støre {date:FORMAT}".to_string();
        let start = text.find("FORMAT").unwrap();
        buf.replace_value_with_selection(text, start, start + "FORMAT".len());
        assert_eq!(buf.selected_text(), Some("FORMAT"));
        assert_eq!(buf.selected_range(), Some((12, 18)));

        assert!(buf.undo());
        assert_eq!(buf.value, "Støre {da");
    }
}
