//! Colour correction for the Theta's LEDs.
//!
//! The ENE controllers drive the LEDs linearly and the green LEDs are much
//! brighter than the red ones, so raw sRGB-style values look wrong: `FF8000`
//! shows as yellow, `FFFF00` as lime, `00FF80` as turquoise.
//!
//! A colour is split into its hue at full brightness and its brightness
//! (the largest channel). The full-brightness colour is mapped channel by
//! channel as `gain * x ^ gamma`; the brightness goes through one gamma for
//! all channels. Keeping the two apart means a colour fading out (breathing)
//! keeps its hue instead of drifting towards green.
//!
//! [`ColorCorrection::THETA`] was matched by eye on a real headset
//! (firmware 0034, 2026-12-03) over five rounds of test colours: orange,
//! yellow, purple, sky blue, white and pink look right; spring green
//! (`00FF80`) stays turquoise, which seems to be the green LED's own hue.

use armorium_core::Rgb;

/// Per-channel gain and gamma (`R, G, B` order) plus a brightness gamma.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorCorrection {
    /// Brightness of each channel at full input, 0.0-1.0.
    pub gain: [f32; 3],
    /// Exponent for each channel of the full-brightness colour.
    pub gamma: [f32; 3],
    /// Exponent for the brightness (the largest channel), same for all.
    pub brightness_gamma: f32,
}

impl ColorCorrection {
    /// No correction: values go to the controllers as given (what ASUS
    /// sends).
    pub const NONE: Self = Self {
        gain: [1.0, 1.0, 1.0],
        gamma: [1.0, 1.0, 1.0],
        brightness_gamma: 1.0,
    };

    /// Tuned for the ROG Theta 7.1 by eye (see the module docs).
    pub const THETA: Self = Self {
        gain: [1.0, 0.45, 0.55],
        gamma: [2.2, 1.3, 2.2],
        brightness_gamma: 2.2,
    };

    /// The value to send for `color`.
    pub fn apply(&self, color: Rgb) -> Rgb {
        let out = self.apply_exact(color).map(to_u8);
        Rgb::new(out[0], out[1], out[2])
    }

    /// The value to send for `color` before rounding, `R, G, B` in
    /// 0.0-255.0. Animations use it to dither between neighbouring levels.
    pub fn apply_exact(&self, color: Rgb) -> [f32; 3] {
        let input = [color.r, color.g, color.b].map(f32::from);
        let peak = input.iter().copied().fold(0.0, f32::max);
        if peak == 0.0 {
            return [0.0; 3];
        }
        let level = (peak / 255.0).powf(self.brightness_gamma);
        [0, 1, 2].map(|i| {
            // The channel at full brightness, 0.0-1.0.
            let x = input[i] / peak;
            let v = if x == 0.0 {
                0.0
            } else {
                self.gain[i] * x.powf(self.gamma[i])
            };
            (255.0 * v * level).clamp(0.0, 255.0)
        })
    }
}

/// Rounds a channel value to a byte.
pub(crate) fn to_u8(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

/// Channels below this value are rounded, not dithered: one step there is
/// a large relative change, and toggling it every frame flickers visibly
/// (seen on hardware at 16-20; at 64 a step is ~1.5 % and invisible).
pub const DITHER_MIN: f32 = 64.0;

/// Temporal dithering: carries each channel's rounding error into the next
/// frame, so a slow fade alternates between neighbouring levels instead of
/// stepping (the Theta's corrected orange has only ~47 levels of green).
#[derive(Clone, Debug, Default)]
pub struct Dither {
    error: Vec<[f32; 3]>,
}

impl Dither {
    /// Rounds `exact` (one `R, G, B` per LED, 0.0-255.0) for this frame.
    pub fn next(&mut self, exact: &[[f32; 3]]) -> Vec<Rgb> {
        self.error.resize(exact.len(), [0.0; 3]);
        exact
            .iter()
            .zip(&mut self.error)
            .map(|(v, err)| {
                let out = [0, 1, 2].map(|i| {
                    if v[i] < DITHER_MIN {
                        // At 1-2 levels a one-step toggle doubles the
                        // brightness and reads as flicker: just round.
                        err[i] = 0.0;
                        return to_u8(v[i]);
                    }
                    let want = v[i] + err[i];
                    let got = to_u8(want);
                    // Keep the error small so a jump does not smear.
                    err[i] = (want - f32::from(got)).clamp(-1.0, 1.0);
                    got
                });
                Rgb::new(out[0], out[1], out[2])
            })
            .collect()
    }
}

impl Default for ColorCorrection {
    fn default() -> Self {
        Self::THETA
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn none_leaves_colours_alone() {
        for c in [
            Rgb::new(0, 128, 255),
            Rgb::new(1, 2, 3),
            Rgb::new(255, 255, 255),
            Rgb::new(200, 13, 77),
        ] {
            assert_eq!(ColorCorrection::NONE.apply(c), c);
        }
    }

    #[test]
    fn theta_values_match_the_hardware_tests() {
        let t = ColorCorrection::THETA;
        assert_eq!(t.apply(Rgb::new(0, 0, 0)), Rgb::new(0, 0, 0));
        assert_eq!(t.apply(Rgb::new(255, 255, 255)), Rgb::new(255, 115, 140));
        // Orange: green near 0x2A-0x30, which looked orange on the headset.
        assert_eq!(t.apply(Rgb::new(255, 128, 0)), Rgb::new(255, 47, 0));
        assert_eq!(t.apply(Rgb::new(255, 255, 0)), Rgb::new(255, 115, 0));
        // Purple keeps red at about 0x38 against a halved blue.
        assert_eq!(t.apply(Rgb::new(128, 0, 255)), Rgb::new(56, 0, 140));
    }

    #[test]
    fn dimming_keeps_the_hue() {
        let t = ColorCorrection::THETA;
        // Half-bright orange: same G/R ratio as full orange (47/255).
        assert_eq!(t.apply(Rgb::new(128, 64, 0)), Rgb::new(56, 10, 0));
        let full = t.apply(Rgb::new(255, 128, 0));
        let want = f32::from(full.g) / f32::from(full.r);
        for k in [254u8, 200, 150, 100] {
            let c = t.apply(Rgb::new(k, k / 2, 0));
            let ratio = f32::from(c.g) / f32::from(c.r);
            assert!((ratio - want).abs() < 0.03, "{k}: {c:?}");
        }
    }

    #[test]
    fn dither_averages_to_the_exact_value() {
        let mut d = Dither::default();
        let mut sum = 0u32;
        for _ in 0..8 {
            let f = d.next(&[[80.5, 130.25, 200.0]]);
            assert_eq!(f[0].b, 200);
            sum += u32::from(f[0].r) + 1000 * u32::from(f[0].g);
        }
        // R: 8 * 80.5 = 644; G: 8 * 130.25 = 1042.
        assert_eq!(sum, 644 + 1000 * 1042);
    }

    #[test]
    fn dim_channels_are_not_dithered() {
        let mut d = Dither::default();
        for _ in 0..8 {
            assert_eq!(d.next(&[[1.5, 3.4, 20.5]])[0], Rgb::new(2, 3, 21));
        }
    }

    #[test]
    fn exact_rounds_to_apply() {
        let t = ColorCorrection::THETA;
        for c in [
            Rgb::new(255, 128, 0),
            Rgb::new(30, 15, 0),
            Rgb::new(9, 200, 77),
        ] {
            let e = t.apply_exact(c).map(to_u8);
            assert_eq!(Rgb::new(e[0], e[1], e[2]), t.apply(c));
        }
    }

    #[test]
    fn brightness_ramp_is_monotonic() {
        let t = ColorCorrection::THETA;
        let mut last = Rgb::new(0, 0, 0);
        for v in 0..=255u8 {
            let c = t.apply(Rgb::new(v, v, v));
            assert!(c.r >= last.r && c.g >= last.g && c.b >= last.b);
            last = c;
        }
    }
}
