use gpui::{ClipboardItem, KeyDownEvent};

/// Outcome of handling a key event on a text field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKeyAction {
    /// Text or cursor changed.
    Changed,
    /// User pressed Enter on a single-line field (commit/submit).
    Submit,
    /// User pressed Escape (unfocus input).
    Cancel,
    /// User pressed Tab / Shift-Tab.
    Tab(bool),
    /// Key was not consumed.
    Ignored,
}

/// Lightweight cross-platform UTF-8 text buffer + char-index cursor for GPUI inputs.
#[derive(Debug, Clone, Default)]
pub struct TextFieldBuffer {
    pub value: String,
    pub cursor: usize, // character offset (0..=chars().count())
    pub multiline: bool,
}

impl TextFieldBuffer {
    pub fn single_line(value: impl Into<String>) -> Self {
        let s = value.into();
        let len = s.chars().count();
        Self {
            value: s,
            cursor: len,
            multiline: false,
        }
    }

    pub fn multi_line(value: impl Into<String>) -> Self {
        let s = value.into();
        let len = s.chars().count();
        Self {
            value: s,
            cursor: len,
            multiline: true,
        }
    }

    pub fn set_value(&mut self, value: impl Into<String>) {
        self.value = value.into();
        self.cursor = self.value.chars().count();
    }

    pub fn clear(&mut self) {
        self.value.clear();
        self.cursor = 0;
    }

    pub fn insert_str(&mut self, s: &str) {
        let byte_idx = self.char_to_byte(self.cursor);
        self.value.insert_str(byte_idx, s);
        self.cursor += s.chars().count();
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

    pub fn handle_key(
        &mut self,
        event: &KeyDownEvent,
        clipboard_text: Option<String>,
        write_clipboard: impl FnOnce(ClipboardItem),
    ) -> TextKeyAction {
        let ks = &event.keystroke;
        let cmd = ks.modifiers.platform || ks.modifiers.control;
        let key = ks.key.as_str();

        if cmd {
            match key {
                "c" => {
                    write_clipboard(ClipboardItem::new_string(self.value.clone()));
                    return TextKeyAction::Changed;
                }
                "x" => {
                    write_clipboard(ClipboardItem::new_string(self.value.clone()));
                    self.clear();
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
                    // Move cursor to end (quick select-all clear with backspace/delete if desired)
                    self.cursor = self.char_len();
                    return TextKeyAction::Changed;
                }
                "backspace" => {
                    self.clear();
                    return TextKeyAction::Changed;
                }
                _ => return TextKeyAction::Ignored,
            }
        }

        match key {
            "escape" => return TextKeyAction::Cancel,
            "tab" => return TextKeyAction::Tab(ks.modifiers.shift),
            "enter" => {
                if self.multiline && !ks.modifiers.shift {
                    self.insert_str("\n");
                    return TextKeyAction::Changed;
                }
                return TextKeyAction::Submit;
            }
            "backspace" => {
                if self.cursor > 0 {
                    let end = self.char_to_byte(self.cursor);
                    let start = self.char_to_byte(self.cursor - 1);
                    self.value.replace_range(start..end, "");
                    self.cursor -= 1;
                    return TextKeyAction::Changed;
                }
                return TextKeyAction::Changed;
            }
            "delete" => {
                if self.cursor < self.char_len() {
                    let start = self.char_to_byte(self.cursor);
                    let end = self.char_to_byte(self.cursor + 1);
                    self.value.replace_range(start..end, "");
                    return TextKeyAction::Changed;
                }
                return TextKeyAction::Changed;
            }
            "left" => {
                self.cursor = self.cursor.saturating_sub(1);
                return TextKeyAction::Changed;
            }
            "right" => {
                self.cursor = (self.cursor + 1).min(self.char_len());
                return TextKeyAction::Changed;
            }
            "home" => {
                self.cursor = 0;
                return TextKeyAction::Changed;
            }
            "end" => {
                self.cursor = self.char_len();
                return TextKeyAction::Changed;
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

    /// Return text with a subtle `|` caret inserted when `focused` is true.
    pub fn display_with_caret(&self, focused: bool) -> String {
        if !focused {
            return self.value.clone();
        }
        let byte_idx = self.char_to_byte(self.cursor.min(self.char_len()));
        let mut out = String::with_capacity(self.value.len() + 1);
        out.push_str(&self.value[..byte_idx]);
        out.push('|');
        out.push_str(&self.value[byte_idx..]);
        out
    }
}
