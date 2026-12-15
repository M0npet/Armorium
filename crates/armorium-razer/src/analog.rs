//! Analog keyboards (Huntsman V3 Pro): actuation point, Rapid Trigger and
//! Snap Tap (command class `0x02`).
//!
//! The numbers and byte layouts were read from Razer Synapse 4's device
//! module for the Huntsman V3 Pro TKL and checked against a USB capture
//! (December 2026). Distances travel as big-endian `u16` with
//! [`PER_MM`] units per millimetre. Every setting is kept per on-board
//! profile.

use crate::report::Report;

/// Units per millimetre of key travel (0.1 mm = 1638).
pub const PER_MM: f32 = 16_380.0;

/// Key ID that means "every key" in [`set_actuation`].
pub const ALL_KEYS: u8 = 0xFF;

/// Keys one actuation message carries.
pub const ACTUATION_KEYS: usize = 15;
/// Keys one Rapid Trigger message carries.
pub const RAPID_KEYS: usize = 13;

/// Shortest and longest actuation point (mm).
pub const ACTUATION_MM: (f32, f32) = (0.1, 4.0);
/// Smallest and largest Rapid Trigger distance (mm).
pub const RAPID_MM: (f32, f32) = (0.1, 1.0);

/// Millimetres → device units.
pub fn to_raw(mm: f32) -> u16 {
    (mm * PER_MM).round().clamp(0.0, f32::from(u16::MAX)) as u16
}

/// Device units → millimetres (to 0.01 mm).
pub fn to_mm(raw: u16) -> f32 {
    (f32::from(raw) / PER_MM * 100.0).round() / 100.0
}

/// `0x02/0x19`: the key goes down at `mm` and comes back up 0.1 mm
/// higher, for each `(key, mm)` (at most [`ACTUATION_KEYS`]).
///
/// # Panics
///
/// When `keys` is empty or too long.
pub fn set_actuation(profile: u8, keys: &[(u8, f32)]) -> Report {
    assert!(
        !keys.is_empty() && keys.len() <= ACTUATION_KEYS,
        "1-15 keys"
    );
    let mut args = vec![0, profile];
    for &(key, mm) in keys {
        args.push(key);
        args.extend_from_slice(&to_raw((mm - 0.1).max(0.0)).to_be_bytes());
        args.extend_from_slice(&to_raw(mm).to_be_bytes());
    }
    Report::new(0x02, 0x19, args.len() as u8).with_args(&args)
}

/// `0x02/0x99`: actuation points of `keys` (at most [`ACTUATION_KEYS`]).
/// Each key gets a 5-byte slot that the answer fills in.
///
/// # Panics
///
/// When `keys` is empty or too long.
pub fn get_actuation(profile: u8, keys: &[u8]) -> Report {
    assert!(
        !keys.is_empty() && keys.len() <= ACTUATION_KEYS,
        "1-15 keys"
    );
    let mut args = vec![0u8; 2 + 5 * keys.len()];
    args[1] = profile;
    for (i, &k) in keys.iter().enumerate() {
        args[2 + 5 * i] = k;
    }
    Report::new(0x02, 0x99, args.len() as u8).with_args(&args)
}

/// Actuation answer: `(key, press mm, release mm)` for each key.
pub fn actuation(a: &Report) -> Vec<(u8, f32, f32)> {
    slots(a, 5)
        .map(|s| {
            let release = u16::from_be_bytes([s[1], s[2]]);
            let press = u16::from_be_bytes([s[3], s[4]]);
            (s[0], to_mm(press), to_mm(release))
        })
        .collect()
}

/// Rapid Trigger of one key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rapid {
    /// Key ID.
    pub key: u8,
    /// On or off.
    pub on: bool,
    /// Travel up that releases the key again (mm).
    pub up: f32,
    /// Travel down that presses it again (mm).
    pub down: f32,
}

/// `0x02/0x1A`: Rapid Trigger for each key (at most [`RAPID_KEYS`]).
///
/// # Panics
///
/// When `keys` is empty or too long.
pub fn set_rapid(profile: u8, keys: &[Rapid]) -> Report {
    assert!(!keys.is_empty() && keys.len() <= RAPID_KEYS, "1-13 keys");
    let mut args = vec![0, profile];
    for r in keys {
        args.extend_from_slice(&[r.key, u8::from(r.on)]);
        args.extend_from_slice(&to_raw(r.up).to_be_bytes());
        args.extend_from_slice(&to_raw(r.down).to_be_bytes());
    }
    Report::new(0x02, 0x1A, args.len() as u8).with_args(&args)
}

/// `0x02/0x9A`: Rapid Trigger of `keys`, 6-byte slots.
///
/// # Panics
///
/// When `keys` is empty or too long.
pub fn get_rapid(profile: u8, keys: &[u8]) -> Report {
    assert!(!keys.is_empty() && keys.len() <= RAPID_KEYS, "1-13 keys");
    let mut args = vec![0u8; 2 + 6 * keys.len()];
    args[1] = profile;
    for (i, &k) in keys.iter().enumerate() {
        args[2 + 6 * i] = k;
    }
    Report::new(0x02, 0x9A, args.len() as u8).with_args(&args)
}

/// Rapid Trigger answer.
pub fn rapid(a: &Report) -> Vec<Rapid> {
    slots(a, 6)
        .map(|s| Rapid {
            key: s[0],
            on: s[1] != 0,
            up: to_mm(u16::from_be_bytes([s[2], s[3]])),
            down: to_mm(u16::from_be_bytes([s[4], s[5]])),
        })
        .collect()
}

/// `0x02/0x20`: continuous Rapid Trigger (reset only when the key is let
/// all the way up) on or off.
pub fn set_continuous(profile: u8, on: bool) -> Report {
    Report::new(0x02, 0x20, 2).with_args(&[profile, u8::from(on)])
}

/// `0x02/0xA0`: continuous Rapid Trigger.
pub fn get_continuous(profile: u8) -> Report {
    Report::new(0x02, 0xA0, 2).with_args(&[profile])
}

/// Continuous Rapid Trigger answer.
pub fn continuous(a: &Report) -> bool {
    a.args()[1] != 0
}

/// `0x02/0x21`: Snap Tap — of two keys held together only the last one
/// pressed counts (what Synapse shows as "Snap Tap" for A/D).
pub fn set_snap_tap(profile: u8, on: bool, first: u8, second: u8) -> Report {
    Report::new(0x02, 0x21, 4).with_args(&[profile, u8::from(on), first, second])
}

/// `0x02/0xA1`: Snap Tap.
pub fn get_snap_tap(profile: u8) -> Report {
    Report::new(0x02, 0xA1, 4).with_args(&[profile])
}

/// Snap Tap answer: `(on, first key, second key)`.
pub fn snap_tap(a: &Report) -> (bool, u8, u8) {
    let b = a.args();
    (b[1] != 0, b[2], b[3])
}

/// The per-key slots of an answer (after its two header bytes).
fn slots(a: &Report, width: usize) -> impl Iterator<Item = &[u8]> {
    let used = usize::from(a.size()).min(a.args().len());
    a.args()[2.min(used)..used].chunks_exact(width)
}

/// Razer's key IDs (not HID codes) on the Huntsman V3 Pro, by name.
const KEYS: &[(&str, u8)] = &[
    ("esc", 110),
    ("f1", 112),
    ("f2", 113),
    ("f3", 114),
    ("f4", 115),
    ("f5", 116),
    ("f6", 117),
    ("f7", 118),
    ("f8", 119),
    ("f9", 120),
    ("f10", 121),
    ("f11", 122),
    ("f12", 123),
    ("prtsc", 124),
    ("scrlk", 125),
    ("pause", 126),
    ("`", 1),
    ("1", 2),
    ("2", 3),
    ("3", 4),
    ("4", 5),
    ("5", 6),
    ("6", 7),
    ("7", 8),
    ("8", 9),
    ("9", 10),
    ("0", 11),
    ("-", 12),
    ("=", 13),
    ("backspace", 15),
    ("tab", 16),
    ("q", 17),
    ("w", 18),
    ("e", 19),
    ("r", 20),
    ("t", 21),
    ("y", 22),
    ("u", 23),
    ("i", 24),
    ("o", 25),
    ("p", 26),
    ("[", 27),
    ("]", 28),
    ("\\", 29),
    ("caps", 30),
    ("a", 31),
    ("s", 32),
    ("d", 33),
    ("f", 34),
    ("g", 35),
    ("h", 36),
    ("j", 37),
    ("k", 38),
    ("l", 39),
    (";", 40),
    ("'", 41),
    ("enter", 43),
    ("lshift", 44),
    ("z", 46),
    ("x", 47),
    ("c", 48),
    ("v", 49),
    ("b", 50),
    ("n", 51),
    ("m", 52),
    (",", 53),
    (".", 54),
    ("/", 55),
    ("rshift", 57),
    ("lctrl", 58),
    ("lwin", 127),
    ("lalt", 60),
    ("space", 61),
    ("ralt", 62),
    ("menu", 129),
    ("rctrl", 64),
    ("ins", 75),
    ("del", 76),
    ("home", 80),
    ("end", 81),
    ("pgup", 85),
    ("pgdn", 86),
    ("left", 79),
    ("up", 83),
    ("down", 84),
    ("right", 89),
];

/// Every key ID of the Huntsman V3 Pro TKL layout (a full-size board has
/// more; those are left out until someone checks them).
pub fn keys() -> impl Iterator<Item = u8> {
    KEYS.iter().map(|&(_, id)| id)
}

/// Key ID for a key name (`w`, `space`, `lshift` …) or a number.
pub fn key(name: &str) -> Option<u8> {
    let lower = name.to_ascii_lowercase();
    KEYS.iter()
        .find(|(n, _)| *n == lower)
        .map(|&(_, id)| id)
        .or_else(|| lower.parse().ok())
}

/// Key name for a key ID (the number if it has none).
pub fn key_name(id: u8) -> String {
    KEYS.iter()
        .find(|&&(_, k)| k == id)
        .map_or_else(|| id.to_string(), |(n, _)| (*n).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units() {
        assert_eq!(to_raw(0.1), 1638);
        assert_eq!(to_raw(1.0), 16380);
        assert_eq!(to_raw(1.2), 19656);
        assert_eq!(to_raw(4.0), 65520);
        assert!((to_mm(19656) - 1.2).abs() < 1e-6);
    }

    #[test]
    fn actuation_layout_and_round_trip() {
        let r = set_actuation(1, &[(ALL_KEYS, 1.2)]);
        assert_eq!((r.class(), r.id(), r.size()), (0x02, 0x19, 7));
        // release 1.1 mm = 18018 = 0x4662, press 1.2 mm = 0x4CC8.
        assert_eq!(r.args()[..7], [0, 1, 0xFF, 0x46, 0x62, 0x4C, 0xC8]);
        assert_eq!(actuation(&r), vec![(0xFF, 1.2, 1.1)]);

        let g = get_actuation(1, &[18, 31]);
        assert_eq!(g.size(), 12);
        assert_eq!(g.args()[..12], [0, 1, 18, 0, 0, 0, 0, 31, 0, 0, 0, 0]);
    }

    #[test]
    fn rapid_layout_and_round_trip() {
        let k = Rapid {
            key: 31,
            on: true,
            up: 0.1,
            down: 0.3,
        };
        let r = set_rapid(2, &[k]);
        assert_eq!(r.size(), 8);
        assert_eq!(r.args()[..4], [0, 2, 31, 1]);
        assert_eq!(rapid(&r), vec![k]);
        assert_eq!(get_rapid(1, &[31, 33]).size(), 14);
    }

    #[test]
    fn snap_tap_matches_the_capture() {
        // Synapse sent `01 00 1F 21`: profile 1, off, A and D.
        let r = set_snap_tap(1, false, key("a").unwrap(), key("d").unwrap());
        assert_eq!(r.args()[..4], [1, 0, 0x1F, 0x21]);
        assert_eq!(snap_tap(&r), (false, 31, 33));
    }

    #[test]
    fn key_names() {
        assert_eq!(key("W"), Some(18));
        assert_eq!(key("space"), Some(61));
        assert_eq!(key("200"), Some(200));
        assert_eq!(key("nope"), None);
        assert_eq!(key_name(33), "d");
        assert_eq!(key_name(250), "250");
    }
}
