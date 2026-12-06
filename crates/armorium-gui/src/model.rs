//! What the Lighting page shows, as plain data: no UI, no I/O, so it can be
//! unit-tested and shared by the preview and the device thread.

use armorium_core::{
    anim::{self, Animation},
    Rgb,
};

/// Default colour: red, like the ROG logo.
pub const ROG_RED: Rgb = Rgb::new(255, 0, 0);

/// The modes driven from the PC, in UI order (index 0-7): Static, then
/// the [`anim::NAMES`] animations in their order. The window has its own
/// translated names for them (`mode-label` in ui/names.slint).
pub const PC_MODES: [&str; 8] = [
    "Static", "Breathe", "Rainbow", "Wave", "Cycle", "Strobe", "Flicker", "Starry",
];

/// The headset's own effects (`raw` 2-14), shown after the PC modes.
pub const HW_FIRST: u8 = 2;
/// The last of the headset's own effects.
pub const HW_LAST: u8 = 14;

/// UI index of [`Mode::Music`]: after the headset's effects, so the
/// indexes stored in older settings and profiles keep their meaning.
pub const MUSIC_INDEX: i32 = PC_MODES.len() as i32 + (HW_LAST - HW_FIRST) as i32 + 1;

/// Colours offered as one-click swatches.
pub const SWATCHES: [Rgb; 9] = [
    ROG_RED,
    Rgb::new(255, 106, 0),
    Rgb::new(255, 208, 0),
    Rgb::new(0, 255, 64),
    Rgb::new(0, 208, 255),
    Rgb::new(0, 64, 255),
    Rgb::new(155, 0, 255),
    Rgb::new(255, 42, 138),
    Rgb::new(255, 255, 255),
];

/// A lighting mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// One colour, sent from the PC.
    Static,
    /// A PC-driven animation, by its [`anim::NAMES`] name.
    Anim(&'static str),
    /// One of the headset's own effects (`raw` value 2-14).
    Hardware(u8),
    /// Follows what the PC plays (see `music.rs`), driven from the PC.
    Music,
}

impl Mode {
    /// The mode at `index` in the UI: [`PC_MODES`] first, then the
    /// hardware effects in order. Out-of-range indexes give `Static`.
    pub fn from_index(index: i32) -> Self {
        let pc = PC_MODES.len() as i32;
        let hw = i32::from(HW_LAST - HW_FIRST) + 1;
        match index {
            i if (1..pc).contains(&i) => Self::Anim(anim::NAMES[i as usize - 1]),
            i if (pc..pc + hw).contains(&i) => Self::Hardware(HW_FIRST + (i - pc) as u8),
            MUSIC_INDEX => Self::Music,
            _ => Self::Static,
        }
    }

    /// The inverse of [`from_index`](Self::from_index).
    pub fn index(self) -> i32 {
        match self {
            Self::Static => 0,
            Self::Anim(name) => anim::NAMES
                .iter()
                .position(|n| *n == name)
                .map_or(0, |i| i as i32 + 1),
            Self::Hardware(raw) => PC_MODES.len() as i32 + i32::from(raw - HW_FIRST),
            Self::Music => MUSIC_INDEX,
        }
    }
}

/// Everything the user set on the Lighting page.
#[derive(Clone, Debug, PartialEq)]
pub struct LightState {
    /// Selected mode.
    pub mode: Mode,
    /// Main colour.
    pub primary: Rgb,
    /// Second colour (Wave, Cycle; Music when loud).
    pub secondary: Rgb,
    /// Speed slider, 0.0-1.0; 0.5 is the animation's default speed. For
    /// Music: how fast the light falls back after a sound.
    pub speed: f32,
    /// Brightness slider, 0.0-1.0.
    pub brightness: f32,
    /// Lighting on.
    pub power: bool,
}

impl Default for LightState {
    fn default() -> Self {
        Self {
            mode: Mode::Static,
            primary: ROG_RED,
            secondary: Rgb::new(0, 64, 255),
            speed: 0.5,
            brightness: 1.0,
            power: true,
        }
    }
}

/// How much faster than default the speed slider makes animations:
/// x0.25 at the left end, x1 in the middle, x4 at the right end.
pub fn speed_multiplier(speed: f32) -> f32 {
    2f32.powf((speed.clamp(0.0, 1.0) - 0.5) * 4.0)
}

impl LightState {
    /// The PC-driven animation, if the mode is one.
    pub fn animation(&self) -> Option<Animation> {
        let Mode::Anim(name) = self.mode else {
            return None;
        };
        let period = Animation::default_period(name) / speed_multiplier(self.speed);
        Some(match name {
            "breathe" => Animation::Breathe {
                color: self.primary,
                period,
            },
            "rainbow" => Animation::Rainbow {
                period,
                spread: 0.25,
            },
            "wave" => Animation::Wave {
                a: self.primary,
                b: self.secondary,
                period,
            },
            "strobe" => Animation::Strobe {
                color: self.primary,
                period,
            },
            "flicker" => Animation::Flicker {
                color: self.primary,
                period,
            },
            "starry" => Animation::Starry {
                color: self.primary,
                background: self.secondary,
                period,
            },
            _ => Animation::Cycle {
                colors: vec![self.primary, self.secondary],
                period,
            },
        })
    }

    /// Whether the PC has to keep sending frames.
    pub fn is_animated(&self) -> bool {
        self.power && matches!(self.mode, Mode::Anim(_) | Mode::Music)
    }

    /// Whether the lighting follows the music now.
    pub fn is_music(&self) -> bool {
        self.power && self.mode == Mode::Music
    }

    /// Colours of LEDs at `positions` after `t` seconds, as the PC sends
    /// them; `music` is the loudness of the left and right channel
    /// (0.0-1.0) for [`Mode::Music`]: LEDs left of the middle follow the
    /// left one. Quiet is dim colour 1, loud is bright colour 2. For a
    /// hardware effect (which runs in the headset) this is only a stand-in
    /// for the preview: the main colour.
    pub fn colors_at(&self, t: f32, positions: &[f32], music: [f32; 2]) -> Vec<Rgb> {
        if !self.power {
            return vec![Rgb::new(0, 0, 0); positions.len()];
        }
        let colors = match (self.mode, self.animation()) {
            (Mode::Anim(_), Some(a)) => a.frame(t, positions),
            (Mode::Music, _) => positions
                .iter()
                .map(|&x| {
                    let level = music[usize::from(x >= 0.5)].clamp(0.0, 1.0);
                    anim::scale(
                        anim::lerp(self.primary, self.secondary, level),
                        0.08 + 0.92 * level,
                    )
                })
                .collect(),
            _ => vec![self.primary; positions.len()],
        };
        if matches!(self.mode, Mode::Hardware(_)) {
            return colors;
        }
        colors
            .into_iter()
            .map(|c| anim::scale(c, self.brightness))
            .collect()
    }
}

/// Parses `RRGGBB`, `#RRGGBB` or `RGB` (any case, spaces ignored).
pub fn parse_hex(text: &str) -> Option<Rgb> {
    let s: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let s = s.strip_prefix('#').unwrap_or(&s);
    if !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    match s.len() {
        6 => Some(Rgb::new(byte(0)?, byte(2)?, byte(4)?)),
        3 => {
            let d = |i: usize| u8::from_str_radix(&s[i..=i], 16).ok().map(|v| v * 17);
            Some(Rgb::new(d(0)?, d(1)?, d(2)?))
        }
        _ => None,
    }
}

/// `RRGGBB`, upper case.
pub fn to_hex(c: Rgb) -> String {
    format!("{:02X}{:02X}{:02X}", c.r, c.g, c.b)
}

/// Hue of `c` in turns (0.0-1.0); 0.0 for greys.
pub fn hue(c: Rgb) -> f32 {
    let [r, g, b] = [c.r, c.g, c.b].map(|v| f32::from(v) / 255.0);
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    if d == 0.0 {
        return 0.0;
    }
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h / 6.0
}

/// UI accent for the colour the lighting shows: the same hue at full
/// brightness, so it stays readable while breathing; ROG red when the
/// lighting is dark.
pub fn accent(c: Rgb) -> Rgb {
    let peak = c.r.max(c.g).max(c.b);
    if peak < 8 {
        return ROG_RED;
    }
    let k = 255.0 / f32::from(peak);
    let up = |v: u8| (f32::from(v) * k).round().min(255.0) as u8;
    Rgb::new(up(c.r), up(c.g), up(c.b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_indexes_round_trip() {
        for i in 0..PC_MODES.len() as i32 + 13 {
            assert_eq!(Mode::from_index(i).index(), i);
        }
        assert_eq!(Mode::from_index(1), Mode::Anim("breathe"));
        assert_eq!(Mode::from_index(7), Mode::Anim("starry"));
        assert_eq!(Mode::from_index(8), Mode::Hardware(HW_FIRST));
        assert_eq!(PC_MODES.len(), anim::NAMES.len() + 1);
        for (i, name) in anim::NAMES.iter().enumerate() {
            let s = LightState {
                mode: Mode::Anim(name),
                ..LightState::default()
            };
            assert_eq!(s.animation().map(|a| a.name()), Some(*name));
            assert_eq!(PC_MODES[i + 1].to_lowercase(), *name);
            assert_eq!(s.mode.index(), i as i32 + 1);
        }
        assert_eq!(Mode::from_index(20), Mode::Hardware(14));
        assert_eq!(MUSIC_INDEX, 21);
        assert_eq!(Mode::from_index(21), Mode::Music);
        assert_eq!(Mode::Music.index(), 21);
        assert_eq!(Mode::from_index(22), Mode::Static);
        assert_eq!(Mode::from_index(-1), Mode::Static);
    }

    #[test]
    fn music_follows_each_channel_on_its_cup() {
        let s = LightState {
            mode: Mode::Music,
            secondary: Rgb::new(0, 0, 255),
            ..LightState::default()
        };
        assert!(s.is_animated() && s.is_music());
        let c = s.colors_at(0.0, &[0.0, 0.0, 1.0, 1.0], [0.0, 1.0]);
        // Quiet left: dim colour 1; loud right: full colour 2.
        assert_eq!(c[0], c[1]);
        assert!(c[0].r > 0 && c[0].r < 40 && c[0].b == 0);
        assert_eq!(c[2], Rgb::new(0, 0, 255));
        let off = LightState {
            power: false,
            ..s.clone()
        };
        assert!(!off.is_music());
    }

    #[test]
    fn hex_parsing() {
        assert_eq!(parse_hex("FF8000"), Some(Rgb::new(255, 128, 0)));
        assert_eq!(parse_hex(" #ff8000 "), Some(Rgb::new(255, 128, 0)));
        assert_eq!(parse_hex("f80"), Some(Rgb::new(255, 136, 0)));
        assert_eq!(parse_hex("GG0000"), None);
        assert_eq!(parse_hex("FF80"), None);
        assert_eq!(parse_hex("Ж00000"), None);
        assert_eq!(to_hex(Rgb::new(255, 128, 0)), "FF8000");
    }

    #[test]
    fn speed_slider_spans_quarter_to_four_times() {
        assert!((speed_multiplier(0.0) - 0.25).abs() < 1e-6);
        assert!((speed_multiplier(0.5) - 1.0).abs() < 1e-6);
        assert!((speed_multiplier(1.0) - 4.0).abs() < 1e-6);
    }

    #[test]
    fn static_colour_follows_brightness_and_power() {
        let mut s = LightState {
            brightness: 0.5,
            ..LightState::default()
        };
        assert_eq!(
            s.colors_at(0.0, &[0.0, 1.0], [0.0; 2]),
            vec![Rgb::new(128, 0, 0); 2]
        );
        s.power = false;
        assert_eq!(s.colors_at(0.0, &[0.0], [0.0; 2]), vec![Rgb::new(0, 0, 0)]);
        assert!(!s.is_animated());
    }

    #[test]
    fn animations_use_the_speed_slider() {
        let s = LightState {
            mode: Mode::Anim("breathe"),
            speed: 1.0,
            ..LightState::default()
        };
        assert!(s.is_animated());
        match s.animation() {
            Some(Animation::Breathe { period, .. }) => assert!((period - 1.0).abs() < 1e-6),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn hue_and_accent() {
        assert!((hue(Rgb::new(255, 0, 0))).abs() < 1e-6);
        assert!((hue(Rgb::new(0, 255, 0)) - 1.0 / 3.0).abs() < 1e-6);
        assert!((hue(Rgb::new(0, 0, 255)) - 2.0 / 3.0).abs() < 1e-6);
        assert_eq!(accent(Rgb::new(64, 32, 0)), Rgb::new(255, 128, 0));
        assert_eq!(accent(Rgb::new(0, 0, 0)), ROG_RED);
    }
}
