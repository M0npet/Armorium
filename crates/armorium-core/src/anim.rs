//! Lighting animations driven from the PC.
//!
//! An [`Animation`] is a pure function of time: [`Animation::frame`] gives
//! the colour of every LED at `t` seconds, from each LED's position
//! (`0.0` = leftmost, `1.0` = rightmost, see [`Lighting::led_positions`]).
//! A front end calls it at a steady rate (about 30 frames/s is smooth on the
//! ROG Theta) and sends the result with [`Lighting::set_leds`].
//!
//! Colours are produced in plain RGB; any per-device correction is applied
//! by the driver afterwards.
//!
//! [`Lighting::led_positions`]: crate::Lighting::led_positions
//! [`Lighting::set_leds`]: crate::Lighting::set_leds

use crate::Rgb;
use std::f32::consts::TAU;

/// Lowest brightness of [`Animation::Breathe`] (before device correction).
const BREATHE_FLOOR: f32 = 0.3;

/// Share of a [`Animation::Strobe`] period the flash stays on.
const STROBE_ON: f32 = 0.18;
/// Lowest brightness of [`Animation::Flicker`].
const FLICKER_FLOOR: f32 = 0.35;
/// Chance that a [`Animation::Starry`] zone sparkles in a given period.
const STARRY_CHANCE: f32 = 0.7;
/// Brightness of the [`Animation::Starry`] background colour.
const STARRY_BACKGROUND: f32 = 0.12;

/// Names accepted by the CLI and config files, in display order.
pub const NAMES: &[&str] = &[
    "breathe", "rainbow", "wave", "cycle", "strobe", "flicker", "starry",
];

/// A built-in animation.
#[derive(Clone, Debug, PartialEq)]
pub enum Animation {
    /// One colour fading in and out.
    Breathe {
        /// The colour at full brightness.
        color: Rgb,
        /// Seconds per breath.
        period: f32,
    },
    /// Hue going round the colour wheel.
    Rainbow {
        /// Seconds per turn of the wheel.
        period: f32,
        /// Hue difference between the leftmost and the rightmost LED, in
        /// turns (0.0 = all LEDs the same colour).
        spread: f32,
    },
    /// Two colours flowing between left and right: the left side shows `a`
    /// while the right side shows `b`, then they swap.
    Wave {
        /// First colour.
        a: Rgb,
        /// Second colour.
        b: Rgb,
        /// Seconds for a full left-right-left swing.
        period: f32,
    },
    /// All LEDs fading through a list of colours.
    Cycle {
        /// The colours, in order (at least one).
        colors: Vec<Rgb>,
        /// Seconds spent going from one colour to the next.
        period: f32,
    },
    /// Short flashes of one colour, all LEDs together.
    Strobe {
        /// The flash colour.
        color: Rgb,
        /// Seconds from one flash to the next.
        period: f32,
    },
    /// Uneven flicker like a candle; LEDs at different positions flicker
    /// independently.
    Flicker {
        /// The colour at full brightness.
        color: Rgb,
        /// Seconds between changes of the flicker.
        period: f32,
    },
    /// Sparkles of one colour popping up at random on a dim background;
    /// LEDs at different positions sparkle independently.
    Starry {
        /// The sparkle colour.
        color: Rgb,
        /// The background colour (shown dimmed).
        background: Rgb,
        /// Seconds per sparkle slot: each LED sparkles at most once per
        /// slot, at a random moment.
        period: f32,
    },
}

impl Animation {
    /// The machine name (one of [`NAMES`]).
    pub fn name(&self) -> &'static str {
        match self {
            Self::Breathe { .. } => "breathe",
            Self::Rainbow { .. } => "rainbow",
            Self::Wave { .. } => "wave",
            Self::Cycle { .. } => "cycle",
            Self::Strobe { .. } => "strobe",
            Self::Flicker { .. } => "flicker",
            Self::Starry { .. } => "starry",
        }
    }

    /// Default speed, in seconds per period, for each animation.
    pub fn default_period(name: &str) -> f32 {
        match name {
            "breathe" => 4.0,
            "rainbow" => 8.0,
            "wave" => 3.0,
            "strobe" => 0.5,
            "flicker" => 0.12,
            "starry" => 0.9,
            _ => 2.0,
        }
    }

    /// Colours of the LEDs at `positions` after `t` seconds.
    pub fn frame(&self, t: f32, positions: &[f32]) -> Vec<Rgb> {
        positions.iter().map(|&x| self.color_at(t, x)).collect()
    }

    /// Colour of an LED at position `x` (0.0-1.0) after `t` seconds.
    pub fn color_at(&self, t: f32, x: f32) -> Rgb {
        match self {
            Self::Breathe { color, period } => {
                // Never fully dark, so it reads as breathing, not blinking,
                // and stays clear of the coarse steps of 8-bit LEDs near 0.
                let k = BREATHE_FLOOR + (1.0 - BREATHE_FLOOR) * wave01(t / period.max(0.05));
                scale(*color, k)
            }
            Self::Rainbow { period, spread } => {
                let hue = (t / period.max(0.05) + x * spread).rem_euclid(1.0);
                hsv(hue, 1.0, 1.0)
            }
            Self::Wave { a, b, period } => {
                // Left and right are half a swing apart.
                let m = wave01(t / period.max(0.05) + x * 0.5);
                lerp(*a, *b, m)
            }
            Self::Cycle { colors, period } => {
                let n = colors.len();
                if n == 0 {
                    return Rgb::new(0, 0, 0);
                }
                let pos = (t / period.max(0.05)).max(0.0);
                let i = pos.floor() as usize % n;
                let f = smoothstep(pos.fract());
                lerp(colors[i], colors[(i + 1) % n], f)
            }
            Self::Strobe { color, period } => {
                let on = (t / period.max(0.05)).rem_euclid(1.0) < STROBE_ON;
                if on {
                    *color
                } else {
                    Rgb::new(0, 0, 0)
                }
            }
            Self::Flicker { color, period } => {
                // Two layers of value noise: slow swells and quick jitter.
                let seed = zone_seed(x);
                let p = (t / period.max(0.02)).max(0.0);
                let n = 0.7 * noise(p, seed) + 0.3 * noise(p * 2.7, seed ^ 0x9E37);
                scale(*color, FLICKER_FLOOR + (1.0 - FLICKER_FLOOR) * n)
            }
            Self::Starry {
                color,
                background,
                period,
            } => {
                let seed = zone_seed(x);
                let p = (t / period.max(0.05)).max(0.0);
                let slot = p.floor();
                // A sparkle can start late in one slot and fade in the next.
                let k = sparkle(p, slot, seed).max(sparkle(p, slot - 1.0, seed));
                lerp(scale(*background, STARRY_BACKGROUND), *color, k)
            }
        }
    }
}

/// A different seed for each LED position (0.0-1.0).
fn zone_seed(x: f32) -> u32 {
    (x.clamp(0.0, 1.0) * 1024.0).round() as u32
}

/// A fixed pseudo-random number in 0.0-1.0 for `(a, b)` (SplitMix32-style).
fn hash01(a: u32, b: u32) -> f32 {
    let mut z = a.wrapping_mul(0x9E37_79B9) ^ b.wrapping_mul(0x85EB_CA6B);
    z = (z ^ (z >> 16)).wrapping_mul(0x7FEB_352D);
    z = (z ^ (z >> 15)).wrapping_mul(0x846C_A68B);
    z ^= z >> 16;
    (z >> 8) as f32 / (1u32 << 24) as f32
}

/// Smooth value noise in 0.0-1.0 along `p` (new random value every 1.0).
fn noise(p: f32, seed: u32) -> f32 {
    let i = p.floor();
    let a = hash01(i as u32, seed);
    let b = hash01(i as u32 + 1, seed);
    a + (b - a) * smoothstep(p - i)
}

/// Brightness (0.0-1.0) of the sparkle that may start in `slot` at
/// position `p`: quick rise, slower fall, about 0.9 slot long.
fn sparkle(p: f32, slot: f32, seed: u32) -> f32 {
    if slot < 0.0 {
        return 0.0;
    }
    let s = slot as u32;
    if hash01(s, seed ^ 0x51ED) >= STARRY_CHANCE {
        return 0.0;
    }
    let start = slot + 0.6 * hash01(s, seed ^ 0xA5A5);
    let u = p - start;
    if !(0.0..0.9).contains(&u) {
        return 0.0;
    }
    if u < 0.1 {
        u / 0.1
    } else {
        let f = 1.0 - (u - 0.1) / 0.8;
        f * f
    }
}

/// 0 → 1 → 0 over one unit of `phase`, smooth at both ends (cosine).
fn wave01(phase: f32) -> f32 {
    0.5 - 0.5 * (TAU * phase).cos()
}

fn smoothstep(f: f32) -> f32 {
    let f = f.clamp(0.0, 1.0);
    f * f * (3.0 - 2.0 * f)
}

fn channel(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

/// `c` with every channel multiplied by `k` (0.0-1.0).
pub fn scale(c: Rgb, k: f32) -> Rgb {
    let k = k.clamp(0.0, 1.0);
    Rgb::new(
        channel(f32::from(c.r) * k),
        channel(f32::from(c.g) * k),
        channel(f32::from(c.b) * k),
    )
}

/// The colour `t` of the way from `a` to `b` (0.0-1.0).
pub fn lerp(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| channel(f32::from(x) + (f32::from(y) - f32::from(x)) * t);
    Rgb::new(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b))
}

/// HSV to RGB; `h` in turns (0.0-1.0), `s` and `v` 0.0-1.0.
pub fn hsv(h: f32, s: f32, v: f32) -> Rgb {
    let h = h.rem_euclid(1.0) * 6.0;
    let (s, v) = (s.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
    let i = h.floor();
    let f = h - i;
    let (p, q, u) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let (r, g, b) = match i as u8 % 6 {
        0 => (v, u, p),
        1 => (q, v, p),
        2 => (p, v, u),
        3 => (p, q, v),
        4 => (u, p, v),
        _ => (v, p, q),
    };
    Rgb::new(channel(r * 255.0), channel(g * 255.0), channel(b * 255.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgb = Rgb::new(255, 0, 0);
    const BLUE: Rgb = Rgb::new(0, 0, 255);
    const THETA: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

    #[test]
    fn hsv_primaries() {
        assert_eq!(hsv(0.0, 1.0, 1.0), RED);
        assert_eq!(hsv(1.0 / 3.0, 1.0, 1.0), Rgb::new(0, 255, 0));
        assert_eq!(hsv(2.0 / 3.0, 1.0, 1.0), BLUE);
        assert_eq!(hsv(1.0, 1.0, 1.0), RED);
        assert_eq!(hsv(0.5, 0.0, 1.0), Rgb::new(255, 255, 255));
    }

    #[test]
    fn lerp_and_scale_ends() {
        assert_eq!(lerp(RED, BLUE, 0.0), RED);
        assert_eq!(lerp(RED, BLUE, 1.0), BLUE);
        assert_eq!(lerp(RED, BLUE, 0.5), Rgb::new(128, 0, 128));
        assert_eq!(scale(RED, 0.5), Rgb::new(128, 0, 0));
    }

    #[test]
    fn breathe_peaks_mid_period_and_never_goes_dark() {
        let a = Animation::Breathe {
            color: RED,
            period: 4.0,
        };
        assert_eq!(a.frame(2.0, &THETA), vec![RED; 4]);
        let low = a.color_at(0.0, 0.0);
        assert_eq!(low, Rgb::new(77, 0, 0));
        assert_eq!(a.color_at(4.0, 0.0), low, "periodic");
    }

    #[test]
    fn wave_swaps_left_and_right() {
        let a = Animation::Wave {
            a: RED,
            b: BLUE,
            period: 2.0,
        };
        assert_eq!(a.frame(0.0, &THETA), vec![RED, RED, BLUE, BLUE]);
        assert_eq!(a.frame(1.0, &THETA), vec![BLUE, BLUE, RED, RED]);
    }

    #[test]
    fn rainbow_spread_offsets_the_right_side() {
        let a = Animation::Rainbow {
            period: 6.0,
            spread: 0.5,
        };
        let f = a.frame(0.0, &THETA);
        assert_eq!(f[0], RED);
        assert_eq!(f[2], Rgb::new(0, 255, 255));
        // A third of the way round after a third of the period.
        assert_eq!(a.color_at(2.0, 0.0), Rgb::new(0, 255, 0));
    }

    #[test]
    fn cycle_reaches_each_colour_and_wraps() {
        let green = Rgb::new(0, 255, 0);
        let a = Animation::Cycle {
            colors: vec![RED, green, BLUE],
            period: 1.0,
        };
        assert_eq!(a.color_at(0.0, 0.0), RED);
        assert_eq!(a.color_at(1.0, 0.5), green);
        assert_eq!(a.color_at(2.0, 1.0), BLUE);
        assert_eq!(a.color_at(3.0, 0.0), RED);
        assert_eq!(
            Animation::Cycle {
                colors: vec![],
                period: 1.0
            }
            .color_at(1.0, 0.0),
            Rgb::new(0, 0, 0)
        );
    }

    #[test]
    fn strobe_flashes_at_the_start_of_each_period() {
        let a = Animation::Strobe {
            color: RED,
            period: 1.0,
        };
        assert_eq!(a.frame(0.05, &THETA), vec![RED; 4]);
        assert_eq!(a.frame(0.5, &THETA), vec![Rgb::new(0, 0, 0); 4]);
        assert_eq!(a.color_at(3.1, 1.0), RED, "periodic");
    }

    #[test]
    fn flicker_stays_in_range_and_differs_between_sides() {
        let a = Animation::Flicker {
            color: RED,
            period: 0.1,
        };
        let floor = (255.0 * FLICKER_FLOOR).round() as u8;
        let mut differs = false;
        for i in 0..300 {
            let t = i as f32 / 30.0;
            let f = a.frame(t, &THETA);
            for c in &f {
                assert!(c.r >= floor - 1 && c.g == 0 && c.b == 0, "{c:?} at {t}");
            }
            assert_eq!(f[0], f[1], "same position, same colour");
            differs |= f[0] != f[2];
            assert_eq!(a.frame(t, &THETA), f, "deterministic");
        }
        assert!(differs);
    }

    #[test]
    fn starry_sparkles_on_a_dim_background() {
        let a = Animation::Starry {
            color: Rgb::new(255, 255, 255),
            background: BLUE,
            period: 1.0,
        };
        let dim = scale(BLUE, STARRY_BACKGROUND);
        let (mut bright, mut dark) = (0, 0);
        for i in 0..600 {
            let c = a.color_at(i as f32 / 30.0, 0.0);
            assert!(c.b >= dim.b, "never darker than the background");
            if c.r > 200 {
                bright += 1;
            }
            if c == dim {
                dark += 1;
            }
        }
        assert!(bright > 5 && dark > 100, "bright {bright}, dark {dark}");
        assert_eq!(a.color_at(0.0, 0.0), a.color_at(0.0, 0.0));
    }

    #[test]
    fn hash_and_noise_stay_in_range() {
        for i in 0..1000 {
            let h = hash01(i, 7);
            assert!((0.0..1.0).contains(&h));
            let n = noise(i as f32 * 0.37, 3);
            assert!((0.0..=1.0).contains(&n));
        }
    }

    #[test]
    fn names_round_trip() {
        for a in [
            Animation::Breathe {
                color: RED,
                period: 1.0,
            },
            Animation::Rainbow {
                period: 1.0,
                spread: 0.0,
            },
            Animation::Wave {
                a: RED,
                b: BLUE,
                period: 1.0,
            },
            Animation::Cycle {
                colors: vec![RED],
                period: 1.0,
            },
            Animation::Strobe {
                color: RED,
                period: 1.0,
            },
            Animation::Flicker {
                color: RED,
                period: 1.0,
            },
            Animation::Starry {
                color: RED,
                background: BLUE,
                period: 1.0,
            },
        ] {
            assert!(NAMES.contains(&a.name()));
        }
    }
}
