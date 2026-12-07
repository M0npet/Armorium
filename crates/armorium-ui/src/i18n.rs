//! Translations: gettext `.po` files, looked up by the English text.

use std::collections::HashMap;

/// Translations of one language.
#[derive(Default)]
pub struct Catalog {
    texts: HashMap<String, String>,
}

impl Catalog {
    /// English: every text stays as written in the code.
    pub fn english() -> Self {
        Self::default()
    }

    /// Reads a `.po` file. Entries without a translation are skipped;
    /// plural forms and contexts are not supported (we don't use them).
    pub fn from_po(po: &str) -> Self {
        let mut texts = HashMap::new();
        let (mut id, mut text) = (String::new(), String::new());
        // Which string continuation lines belong to: 1 msgid, 2 msgstr.
        let mut part = 0;
        for line in po.lines().chain([""]) {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("msgid ") {
                id = unquote(rest);
                part = 1;
            } else if let Some(rest) = line.strip_prefix("msgstr ") {
                text = unquote(rest);
                part = 2;
            } else if line.starts_with('"') {
                match part {
                    1 => id.push_str(&unquote(line)),
                    2 => text.push_str(&unquote(line)),
                    _ => {}
                }
            } else {
                if part == 2 && !id.is_empty() && !text.is_empty() {
                    texts.insert(std::mem::take(&mut id), std::mem::take(&mut text));
                }
                part = 0;
            }
        }
        Self { texts }
    }

    /// The translation of `english`, or `english` itself.
    pub fn tr<'a>(&'a self, english: &'a str) -> &'a str {
        self.texts.get(english).map_or(english, String::as_str)
    }

    /// Like [`tr`](Self::tr), with `{}` replaced by `arg`.
    pub fn tr_arg(&self, english: &str, arg: &dyn std::fmt::Display) -> String {
        self.tr(english).replacen("{}", &arg.to_string(), 1)
    }
}

/// The text between the quotes of a `.po` string, escapes resolved.
fn unquote(s: &str) -> String {
    let s = s.trim();
    let s = s.strip_prefix('"').unwrap_or(s);
    let inner = s.strip_suffix('"').unwrap_or(s);
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_po_entries() {
        let c = Catalog::from_po(
            "msgid \"\"\nmsgstr \"Content-Type: text/plain\\n\"\n\n\
             msgid \"Speed\"\nmsgstr \"Швидкість\"\n\n\
             #: comment\nmsgid \"Effect {}\"\nmsgstr \"Ефект {}\"\n\n\
             msgid \"Long \"\n\"text\"\nmsgstr \"\"\n\"Довгий \\\"текст\\\"\"\n\n\
             msgid \"Empty\"\nmsgstr \"\"\n",
        );
        assert_eq!(c.tr("Speed"), "Швидкість");
        assert_eq!(c.tr_arg("Effect {}", &7), "Ефект 7");
        assert_eq!(c.tr("Long text"), "Довгий \"текст\"");
        assert_eq!(c.tr("Empty"), "Empty");
        assert_eq!(c.tr("Unknown"), "Unknown");
        assert_eq!(Catalog::english().tr("Speed"), "Speed");
    }
}
