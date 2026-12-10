//! Your own hotkeys (Settings → Tray and startup, Windows): turning a key
//! press caught in the window into a label (`Ctrl+Alt+F9`) and a label
//! into what `RegisterHotKey` needs.
//!
//! Labels are what the settings keep, so they stay readable. Letters are
//! the key's place on a US keyboard, as Windows names keys: with a
//! Ukrainian layout the key with "ь" on it is M.

use std::sync::Mutex;

/// `MOD_ALT`, `MOD_CONTROL`, `MOD_SHIFT`, `MOD_WIN` of `RegisterHotKey`.
pub const ALT: u32 = 1;
/// See [`ALT`].
pub const CONTROL: u32 = 2;
/// See [`ALT`].
pub const SHIFT: u32 = 4;
/// See [`ALT`].
pub const WIN: u32 = 8;

/// Named keys: label, Windows virtual key, Slint's character for it.
const NAMED: [(&str, u32, char); 12] = [
    ("Space", 0x20, ' '),
    ("PageUp", 0x21, '\u{F72C}'),
    ("PageDown", 0x22, '\u{F72D}'),
    ("End", 0x23, '\u{F72B}'),
    ("Home", 0x24, '\u{F729}'),
    ("Left", 0x25, '\u{F702}'),
    ("Up", 0x26, '\u{F700}'),
    ("Right", 0x27, '\u{F703}'),
    ("Down", 0x28, '\u{F701}'),
    ("Insert", 0x2D, '\u{F727}'),
    ("Delete", 0x2E, '\u{7F}'),
    ("Pause", 0x13, '\u{F730}'),
];

/// Ukrainian and Russian letters → the Latin letter on the same key.
const CYRILLIC: [(char, char); 38] = [
    ('й', 'q'),
    ('ц', 'w'),
    ('у', 'e'),
    ('к', 'r'),
    ('е', 't'),
    ('н', 'y'),
    ('г', 'u'),
    ('ш', 'i'),
    ('щ', 'o'),
    ('з', 'p'),
    ('ф', 'a'),
    ('і', 's'),
    ('ы', 's'),
    ('в', 'd'),
    ('а', 'f'),
    ('п', 'g'),
    ('р', 'h'),
    ('о', 'j'),
    ('л', 'k'),
    ('д', 'l'),
    ('я', 'z'),
    ('ч', 'x'),
    ('с', 'c'),
    ('м', 'v'),
    ('и', 'b'),
    ('т', 'n'),
    ('ь', 'm'),
    ('х', '['),
    ('ї', ']'),
    ('ъ', ']'),
    ('ж', ';'),
    ('є', '\''),
    ('э', '\''),
    ('б', ','),
    ('ю', '.'),
    ('ґ', '`'),
    ('ё', '`'),
    ('.', '/'),
];

/// The key part of a label (`M`, `7`, `F9`, `Home`) for Slint's key text,
/// if it can be a hotkey.
fn key_name(text: &str) -> Option<String> {
    let mut chars = text.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let lower = c.to_lowercase().next().unwrap_or(c);
    let c = CYRILLIC
        .iter()
        .find(|(cy, _)| *cy == lower)
        .map_or(lower, |(_, latin)| *latin);
    if c.is_ascii_alphanumeric() {
        return Some(c.to_ascii_uppercase().to_string());
    }
    // F1..F24 are U+F704..U+F71B in Slint.
    let code = c as u32;
    if (0xF704..=0xF71B).contains(&code) {
        return Some(format!("F{}", code - 0xF704 + 1));
    }
    NAMED.iter().find(|n| n.2 == c).map(|n| n.0.to_string())
}

/// The label for a key pressed in the window (`text` as Slint gives it),
/// or `None` if it can't be a hotkey: a modifier on its own, or a key
/// without Ctrl, Alt or Win (that would steal normal typing).
pub fn from_key(text: &str, ctrl: bool, alt: bool, shift: bool, win: bool) -> Option<String> {
    label(&key_name(text)?, ctrl, alt, shift, win)
}

/// The label for a key named as labels name it (`M`, `F9`, `Home`) and
/// the modifiers held with it, or `None` if it can't be a hotkey (see
/// [`from_key`]).
pub fn label(key: &str, ctrl: bool, alt: bool, shift: bool, win: bool) -> Option<String> {
    if !(ctrl || alt || win) {
        return None;
    }
    virtual_key(key)?;
    let mut label = String::new();
    for (on, name) in [(ctrl, "Ctrl"), (alt, "Alt"), (shift, "Shift"), (win, "Win")] {
        if on {
            label += name;
            label += "+";
        }
    }
    Some(label + key)
}

/// Modifiers (`MOD_*`) and the virtual key of a label.
pub fn parse(label: &str) -> Option<(u32, u32)> {
    let mut mods = 0;
    let mut vk = None;
    for part in label.split('+') {
        match part.trim() {
            "Ctrl" => mods |= CONTROL,
            "Alt" => mods |= ALT,
            "Shift" => mods |= SHIFT,
            "Win" => mods |= WIN,
            key if vk.is_none() => vk = Some(virtual_key(key)?),
            _ => return None,
        }
    }
    (mods & (CONTROL | ALT | WIN) != 0).then_some((mods, vk?))
}

fn virtual_key(key: &str) -> Option<u32> {
    if let [c] = key.as_bytes() {
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            return Some(u32::from(*c));
        }
    }
    if let Some(n) = key.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
        if (1..=24).contains(&n) {
            return Some(0x70 + n - 1);
        }
    }
    NAMED.iter().find(|n| n.0 == key).map(|n| n.1)
}

/// The two hotkeys as the tray registers them: id, modifiers, virtual key,
/// label (1 = microphone, 2 = next profile).
pub type Keys = [(i32, u32, u32, String); 2];

static KEYS: Mutex<Option<Keys>> = Mutex::new(None);

/// Sets the hotkeys from their labels; a label that can't be used keeps
/// its default. Returns the labels in use.
pub fn set(mic: &str, profile: &str) -> (String, String) {
    use crate::settings::{DEFAULT_HOTKEY_MIC, DEFAULT_HOTKEY_PROFILE};
    let pick = |label: &str, default: &str| {
        if parse(label).is_some() {
            label.to_string()
        } else {
            default.to_string()
        }
    };
    let (m, p) = (
        pick(mic, DEFAULT_HOTKEY_MIC),
        pick(profile, DEFAULT_HOTKEY_PROFILE),
    );
    let entry = |id, label: &str| {
        let (mods, vk) = parse(label).unwrap_or((CONTROL | ALT, u32::from(b'M')));
        (id, mods, vk, label.to_string())
    };
    if let Ok(mut k) = KEYS.lock() {
        *k = Some([entry(1, &m), entry(2, &p)]);
    }
    (m, p)
}

/// The hotkeys in use (the defaults until [`set`] is called).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn current() -> Keys {
    if let Some(k) = KEYS.lock().ok().and_then(|k| k.clone()) {
        return k;
    }
    [
        (1, CONTROL | ALT, u32::from(b'M'), "Ctrl+Alt+M".into()),
        (2, CONTROL | ALT, u32::from(b'P'), "Ctrl+Alt+P".into()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_presses_become_labels() {
        assert_eq!(
            from_key("m", true, true, false, false).as_deref(),
            Some("Ctrl+Alt+M")
        );
        assert_eq!(
            from_key("M", true, false, true, false).as_deref(),
            Some("Ctrl+Shift+M")
        );
        assert_eq!(
            from_key("\u{F70C}", false, true, false, false).as_deref(),
            Some("Alt+F9")
        );
        assert_eq!(
            from_key("\u{F729}", true, false, false, true).as_deref(),
            Some("Ctrl+Win+Home")
        );
        assert_eq!(
            from_key("7", true, true, true, false).as_deref(),
            Some("Ctrl+Alt+Shift+7")
        );
        // A Ukrainian layout: the key with "ь" is M.
        assert_eq!(
            from_key("ь", true, true, false, false).as_deref(),
            Some("Ctrl+Alt+M")
        );
        assert_eq!(
            from_key("І", true, true, false, false).as_deref(),
            Some("Ctrl+Alt+S")
        );
    }

    #[test]
    fn named_keys_become_labels() {
        assert_eq!(
            label("M", true, true, false, false).as_deref(),
            Some("Ctrl+Alt+M")
        );
        assert_eq!(
            label("F9", false, true, true, false).as_deref(),
            Some("Alt+Shift+F9")
        );
        assert_eq!(
            label("PageUp", false, false, false, true).as_deref(),
            Some("Win+PageUp")
        );
        assert_eq!(label("M", false, false, true, false), None);
        assert_eq!(label("Enter", true, false, false, false), None);
        assert_eq!(label("m", true, false, false, false), None);
    }

    #[test]
    fn refuses_what_cant_be_a_hotkey() {
        assert_eq!(from_key("m", false, false, true, false), None);
        assert_eq!(from_key("\u{0011}", true, false, false, false), None);
        assert_eq!(from_key("", true, false, false, false), None);
        assert_eq!(from_key("ab", true, false, false, false), None);
    }

    #[test]
    fn labels_become_virtual_keys() {
        assert_eq!(parse("Ctrl+Alt+M"), Some((CONTROL | ALT, 0x4D)));
        assert_eq!(parse("Alt+F9"), Some((ALT, 0x78)));
        assert_eq!(parse("Ctrl+Win+Home"), Some((CONTROL | WIN, 0x24)));
        assert_eq!(parse("Ctrl+Shift+7"), Some((CONTROL | SHIFT, 0x37)));
        assert_eq!(parse("Shift+M"), None);
        assert_eq!(parse("Ctrl+Alt"), None);
        assert_eq!(parse("Ctrl+M+P"), None);
        assert_eq!(parse("Ctrl+F25"), None);
        assert_eq!(parse(""), None);
        // Every label a key press gives can be registered.
        for t in ["m", "\u{F704}", "\u{F71B}", " ", "\u{7F}", "\u{F730}", "9"] {
            let l = from_key(t, true, false, false, false).unwrap();
            assert!(parse(&l).is_some(), "{l}");
        }
    }

    #[test]
    fn bad_labels_fall_back_to_the_defaults() {
        let (m, p) = set("Ctrl+Alt+F9", "nonsense");
        assert_eq!((m.as_str(), p.as_str()), ("Ctrl+Alt+F9", "Ctrl+Alt+P"));
        assert_eq!(current()[0].2, 0x78);
        set("Ctrl+Alt+M", "Ctrl+Alt+P");
    }
}
