//! The text of a one-line field while it is typed in: the caret, keys that
//! move it, selecting everything, copying and pasting.

use crate::clipboard;
use crate::ui::{Input, Key};

/// What the user did to the field this frame, besides editing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    /// Enter: keep the text.
    Enter,
    /// Escape: drop it.
    Escape,
}

/// A line of text being edited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    /// The text so far.
    pub text: String,
    /// Where the caret is, in characters from the start.
    caret: usize,
    /// Everything is selected (Ctrl+A): typing replaces it.
    all: bool,
}

impl TextEdit {
    /// Starts editing `text`, the caret at its end.
    pub fn new(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            caret: text.chars().count(),
            all: false,
        }
    }

    /// Where the caret is, in characters.
    pub fn caret(&self) -> usize {
        self.caret
    }

    /// Puts the caret before character `i` (a click), unselecting.
    pub fn set_caret(&mut self, i: usize) {
        self.caret = i.min(self.len());
        self.all = false;
    }

    /// Selects everything (a double click).
    pub fn select_all(&mut self) {
        self.all = true;
    }

    /// The text before the caret (to measure where to draw it).
    pub fn before_caret(&self) -> &str {
        &self.text[..self.byte(self.caret)]
    }

    /// Everything is selected.
    pub fn all_selected(&self) -> bool {
        self.all && !self.text.is_empty()
    }

    fn len(&self) -> usize {
        self.text.chars().count()
    }

    /// The byte where character `i` starts.
    fn byte(&self, i: usize) -> usize {
        self.text
            .char_indices()
            .nth(i)
            .map_or(self.text.len(), |(b, _)| b)
    }

    /// Removes the selection, if there is one; true when it did.
    fn drop_selection(&mut self) -> bool {
        let had = self.all_selected();
        if self.all {
            if had {
                self.text.clear();
                self.caret = 0;
            }
            self.all = false;
        }
        had
    }

    /// Puts `s` at the caret (over the selection), keeping to `max`
    /// characters.
    fn insert(&mut self, s: &str, max: usize) {
        self.drop_selection();
        let room = max.saturating_sub(self.len());
        let s: String = s.chars().take(room).collect();
        let at = self.byte(self.caret);
        self.text.insert_str(at, &s);
        self.caret += s.chars().count();
    }

    /// Takes this frame's keys and typing. `keep` decides what a typed or
    /// pasted character becomes (`None` drops it); the text keeps to `max`
    /// characters. Enter or Escape, when pressed.
    pub fn apply(
        &mut self,
        input: &Input,
        max: usize,
        keep: impl Fn(char) -> Option<char>,
    ) -> Option<Done> {
        let mut done = None;
        for stroke in input.strokes.iter().filter(|s| s.ctrl && !s.alt) {
            match stroke.key.as_str() {
                "A" => self.all = true,
                "C" if self.all_selected() => {
                    clipboard::set(&self.text);
                }
                "X" if self.all_selected() => {
                    clipboard::set(&self.text);
                    self.drop_selection();
                }
                "V" => {
                    if let Some(s) = clipboard::get() {
                        let s: String = s
                            .chars()
                            .map(|c| if c.is_control() { ' ' } else { c })
                            .filter_map(&keep)
                            .collect();
                        self.insert(s.trim(), max);
                    }
                }
                _ => {}
            }
        }
        let typed: String = input
            .typed
            .chars()
            .filter(|c| !c.is_control())
            .filter_map(&keep)
            .collect();
        if !typed.is_empty() {
            self.insert(&typed, max);
        }
        for key in &input.keys {
            match key {
                Key::Enter => done = Some(Done::Enter),
                Key::Escape => done = Some(Done::Escape),
                Key::Backspace => {
                    if !self.drop_selection() && self.caret > 0 {
                        self.caret -= 1;
                        let at = self.byte(self.caret);
                        self.text.remove(at);
                    }
                }
                Key::Delete => {
                    if !self.drop_selection() && self.caret < self.len() {
                        let at = self.byte(self.caret);
                        self.text.remove(at);
                    }
                }
                Key::Left => {
                    self.caret = if self.all_selected() {
                        0
                    } else {
                        self.caret.saturating_sub(1)
                    };
                    self.all = false;
                }
                Key::Right => {
                    self.caret = if self.all_selected() {
                        self.len()
                    } else {
                        (self.caret + 1).min(self.len())
                    };
                    self.all = false;
                }
                Key::Home => {
                    self.caret = 0;
                    self.all = false;
                }
                Key::End => {
                    self.caret = self.len();
                    self.all = false;
                }
                Key::Up | Key::Down | Key::PageUp | Key::PageDown => {}
            }
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Stroke;

    fn keys(keys: &[Key]) -> Input {
        Input {
            keys: keys.to_vec(),
            ..Input::default()
        }
    }

    fn typed(s: &str) -> Input {
        Input {
            typed: s.to_owned(),
            ..Input::default()
        }
    }

    fn ctrl(key: &str) -> Input {
        Input {
            strokes: vec![Stroke {
                key: key.to_owned(),
                ctrl: true,
                alt: false,
                shift: false,
                win: false,
            }],
            ..Input::default()
        }
    }

    #[test]
    fn caret_moves_and_edits_in_the_middle() {
        let any = Some;
        let mut e = TextEdit::new("cs2.exe");
        assert_eq!(e.caret(), 7);
        e.apply(&keys(&[Key::Home, Key::Right, Key::Right]), 120, any);
        e.apply(&typed("X"), 120, any);
        assert_eq!(e.text, "csX2.exe");
        e.apply(&keys(&[Key::Backspace, Key::Delete]), 120, any);
        assert_eq!((e.text.as_str(), e.caret()), ("cs.exe", 2));
        e.apply(&keys(&[Key::End, Key::Right, Key::Delete]), 120, any);
        assert_eq!((e.text.as_str(), e.caret()), ("cs.exe", 6));
        e.apply(&keys(&[Key::Home, Key::Left, Key::Backspace]), 120, any);
        assert_eq!((e.text.as_str(), e.caret()), ("cs.exe", 0));
    }

    #[test]
    fn non_ascii_text() {
        let mut e = TextEdit::new("Профіль");
        e.apply(&keys(&[Key::Left, Key::Backspace]), 120, Some);
        assert_eq!(e.text, "Профіь");
        assert_eq!(e.before_caret(), "Профі");
    }

    #[test]
    fn select_all_then_type_or_delete() {
        let mut e = TextEdit::new("Profile 1");
        e.apply(&ctrl("A"), 120, Some);
        assert!(e.all_selected());
        e.apply(&typed("Game"), 120, Some);
        assert_eq!((e.text.as_str(), e.caret()), ("Game", 4));
        e.apply(&ctrl("A"), 120, Some);
        e.apply(&keys(&[Key::Left]), 120, Some);
        assert_eq!((e.caret(), e.all_selected()), (0, false));
        e.apply(&ctrl("A"), 120, Some);
        e.apply(&keys(&[Key::Backspace]), 120, Some);
        assert_eq!(e.text, "");
    }

    #[test]
    fn filter_and_length() {
        let hex = |c: char| c.is_ascii_hexdigit().then(|| c.to_ascii_uppercase());
        let mut e = TextEdit::new("");
        e.apply(&typed("ff0g0aa77"), 6, hex);
        assert_eq!(e.text, "FF00AA");
        assert_eq!(e.apply(&keys(&[Key::Enter]), 6, hex), Some(Done::Enter));
    }
}
