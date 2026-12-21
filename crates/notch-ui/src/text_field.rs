//! A one-line text field's state: text, cursor and the editing keys.
//!
//! The island receives the compositor's UTF-8 key events (`wl_keyboard`), so
//! Latin text and the layout's own characters arrive ready. IME composition
//! (`text-input-v3`) is wired in the platform; this field is the piece every
//! typed page shares.

/// A single-line field, capped so a pasted wall of text cannot grow forever.
#[derive(Clone, Debug, PartialEq)]
pub struct TextField {
    text: String,
    /// The cursor, in characters (not bytes).
    cursor: usize,
    max: usize,
    preedit: String,
    preedit_cursor: usize,
}

impl Default for TextField {
    fn default() -> Self {
        Self::new(2048)
    }
}

impl TextField {
    pub fn new(max: usize) -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            max,
            preedit: String::new(),
            preedit_cursor: 0,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn set_text(&mut self, text: &str) {
        self.text.clear();
        self.cursor = 0;
        self.preedit.clear();
        self.preedit_cursor = 0;
        self.insert(text);
        self.cursor = self.len();
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.preedit.clear();
        self.preedit_cursor = 0;
    }

    /// Insert what was typed at the cursor; control characters are dropped
    /// (the compositor also sends them for shortcuts).
    pub fn insert(&mut self, typed: &str) -> bool {
        let typed: String = typed.chars().filter(|ch| !ch.is_control()).collect();
        if typed.is_empty() {
            return false;
        }
        let room = self.max.saturating_sub(self.len());
        if room == 0 {
            return false;
        }
        let typed: String = typed.chars().take(room).collect();
        let at = self.byte_at(self.cursor);
        self.text.insert_str(at, &typed);
        self.cursor += typed.chars().count();
        true
    }

    pub fn preedit(&self) -> &str {
        &self.preedit
    }

    pub fn is_composing(&self) -> bool {
        !self.preedit.is_empty()
    }

    pub fn set_preedit(&mut self, text: &str, cursor_begin: i32, _cursor_end: i32) -> bool {
        let text: String = text.chars().filter(|ch| !ch.is_control()).collect();
        let cursor = if cursor_begin < 0 {
            text.chars().count()
        } else {
            let mut byte = (cursor_begin as usize).min(text.len());
            while byte > 0 && !text.is_char_boundary(byte) {
                byte -= 1;
            }
            text[..byte].chars().count()
        };
        if self.preedit == text && self.preedit_cursor == cursor {
            return false;
        }
        self.preedit = text;
        self.preedit_cursor = cursor;
        true
    }

    pub fn clear_preedit(&mut self) -> bool {
        if self.preedit.is_empty() {
            return false;
        }
        self.preedit.clear();
        self.preedit_cursor = 0;
        true
    }

    pub fn composed(&self) -> (String, usize) {
        if self.preedit.is_empty() {
            return (self.text.clone(), self.cursor);
        }
        let at = self.byte_at(self.cursor);
        let mut shown = String::with_capacity(self.text.len() + self.preedit.len());
        shown.push_str(&self.text[..at]);
        shown.push_str(&self.preedit);
        shown.push_str(&self.text[at..]);
        let preedit_chars = self.preedit.chars().count();
        (shown, self.cursor + self.preedit_cursor.min(preedit_chars))
    }

    pub fn preedit_range(&self) -> Option<(usize, usize)> {
        if self.preedit.is_empty() {
            None
        } else {
            Some((self.cursor, self.cursor + self.preedit.chars().count()))
        }
    }

    pub fn cursor_byte(&self) -> usize {
        self.byte_at(self.cursor)
    }

    pub fn delete_surrounding(&mut self, before: u32, after: u32) -> bool {
        let cursor = self.cursor_byte();
        let mut from = cursor.saturating_sub(before as usize);
        while from < cursor && !self.text.is_char_boundary(from) {
            from += 1;
        }
        let mut to = cursor.saturating_add(after as usize).min(self.text.len());
        while to > cursor && !self.text.is_char_boundary(to) {
            to -= 1;
        }
        if from >= to {
            return false;
        }
        self.text.replace_range(from..to, "");
        self.cursor = self.text[..from].chars().count();
        true
    }

    pub fn backspace(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        let start = self.byte_at(self.cursor - 1);
        let end = self.byte_at(self.cursor);
        self.text.replace_range(start..end, "");
        self.cursor -= 1;
        true
    }

    pub fn backspace_word(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        let chars: Vec<char> = self.text.chars().collect();
        let mut start = self.cursor.min(chars.len());
        while start > 0 && chars[start - 1].is_whitespace() {
            start -= 1;
        }
        while start > 0 && !chars[start - 1].is_whitespace() {
            start -= 1;
        }
        let from = self.byte_at(start);
        let to = self.byte_at(self.cursor);
        self.text.replace_range(from..to, "");
        self.cursor = start;
        true
    }

    pub fn delete(&mut self) -> bool {
        if self.cursor >= self.len() {
            return false;
        }
        let start = self.byte_at(self.cursor);
        let end = self.byte_at(self.cursor + 1);
        self.text.replace_range(start..end, "");
        true
    }

    pub fn left(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        self.cursor -= 1;
        true
    }

    pub fn right(&mut self) -> bool {
        if self.cursor >= self.len() {
            return false;
        }
        self.cursor += 1;
        true
    }

    pub fn home(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        self.cursor = 0;
        true
    }

    pub fn end(&mut self) -> bool {
        if self.cursor >= self.len() {
            return false;
        }
        self.cursor = self.len();
        true
    }

    pub fn len(&self) -> usize {
        self.text.chars().count()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// The window of at most `max_chars` characters that keeps the cursor in
    /// view, and the cursor's place inside it.
    pub fn visible(&self, max_chars: usize) -> (usize, &str, usize) {
        let len = self.len();
        if len <= max_chars {
            return (0, &self.text, self.cursor);
        }
        let max_chars = max_chars.max(1);
        // Show the text ending at the cursor when it is near the end, else
        // start a little before it.
        let start = self
            .cursor
            .saturating_sub(max_chars - 1)
            .min(len.saturating_sub(max_chars));
        let end = (start + max_chars).min(len);
        let start_byte = self.byte_at(start);
        let end_byte = self.byte_at(end);
        (start, &self.text[start_byte..end_byte], self.cursor - start)
    }

    pub fn visible_composed(&self, max_chars: usize) -> (usize, String, usize) {
        let (text, cursor) = self.composed();
        let chars: Vec<char> = text.chars().collect();
        let len = chars.len();
        let max_chars = max_chars.max(1);
        let start = if len <= max_chars {
            0
        } else {
            cursor
                .saturating_sub(max_chars - 1)
                .min(len.saturating_sub(max_chars))
        };
        let end = (start + max_chars).min(len);
        let visible: String = chars[start..end].iter().collect();
        (
            start,
            visible,
            cursor.saturating_sub(start).min(end - start),
        )
    }

    fn byte_at(&self, char_index: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_index)
            .map_or(self.text.len(), |(byte, _)| byte)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_and_deleting_keeps_the_cursor_right() {
        let mut field = TextField::default();
        field.insert("abc");
        assert_eq!(field.text(), "abc");
        assert_eq!(field.cursor(), 3);
        field.left();
        field.insert("X");
        assert_eq!(field.text(), "abXc");
        assert_eq!(field.cursor(), 3);
        assert!(field.backspace());
        assert_eq!(field.text(), "abc");
        assert!(field.delete());
        assert_eq!(field.text(), "ab");
        field.home();
        assert!(field.delete());
        assert_eq!(field.text(), "b");
        field.end();
        assert_eq!(field.cursor(), 1);
    }

    #[test]
    fn backspace_word_deletes_the_previous_word() {
        let mut field = TextField::default();
        field.set_text("hello world  ");
        assert!(field.backspace_word());
        assert_eq!(field.text(), "hello ");
        assert_eq!(field.cursor(), 6);
        assert!(field.backspace_word());
        assert_eq!(field.text(), "");
        assert!(!field.backspace_word());
        field.set_text("one two");
        field.home();
        field.right();
        field.right();
        field.right();
        field.right();
        assert!(field.backspace_word());
        assert_eq!(field.text(), "two");
        assert_eq!(field.cursor(), 0);
        field.set_text("foobar");
        field.home();
        field.right();
        field.right();
        field.right();
        assert!(field.backspace_word());
        assert_eq!(field.text(), "bar");
        assert_eq!(field.cursor(), 0);
    }

    #[test]
    fn control_characters_are_dropped_and_the_cap_holds() {
        let mut field = TextField::new(4);
        field.insert("a\nb\tc\u{7}d");
        assert_eq!(field.text(), "abcd");
        field.insert("e");
        assert_eq!(field.text(), "abcd");
        field.set_text("xy");
        assert_eq!(field.text(), "xy");
        assert_eq!(field.cursor(), 2);
    }

    #[test]
    fn preedit_sits_at_the_cursor_and_can_be_cleared() {
        let mut field = TextField::default();
        field.set_text("ab");
        assert!(field.set_preedit("にほん", 3, 6));
        assert!(field.is_composing());
        assert_eq!(field.preedit(), "にほん");
        let (shown, caret) = field.composed();
        assert_eq!(shown, "abにほん");
        assert_eq!(caret, 3);
        assert_eq!(field.preedit_range(), Some((2, 5)));
        assert!(field.clear_preedit());
        assert!(!field.is_composing());
        assert_eq!(field.composed(), ("ab".to_string(), 2));
        assert!(!field.clear_preedit());
    }

    #[test]
    fn deleting_around_the_cursor_uses_utf8_bytes_without_splitting() {
        let mut field = TextField::default();
        field.set_text("a日本b");
        field.left();
        field.left();
        assert_eq!(field.cursor_byte(), 4);
        assert!(field.delete_surrounding(3, 3));
        assert_eq!(field.text(), "ab");
        assert_eq!(field.cursor(), 1);
        assert!(!field.delete_surrounding(0, 0));
    }

    #[test]
    fn the_window_includes_the_preedit_at_the_cursor() {
        let mut field = TextField::default();
        field.set_text("abcd");
        field.left();
        field.left();
        field.set_preedit("日本", 3, 6);
        let (_, visible, cursor) = field.visible_composed(7);
        assert_eq!(visible, "ab日本cd");
        assert_eq!(cursor, 3);
        let (start, visible, cursor) = field.visible_composed(3);
        assert!(start > 0);
        assert_eq!(visible.chars().count(), 3);
        assert!(cursor <= 3);
    }

    #[test]
    fn the_window_keeps_the_cursor_visible() {
        let mut field = TextField::default();
        field.set_text("0123456789");
        let (start, visible, cursor) = field.visible(4);
        assert_eq!((start, visible, cursor), (6, "6789", 4));
        field.home();
        let (start, visible, cursor) = field.visible(4);
        assert_eq!((start, visible, cursor), (0, "0123", 0));
        field.set_text("abc");
        assert_eq!(field.visible(4), (0, "abc", 3));
    }
}
