//! Colour correction for the Theta's LEDs.
//!
//! The ENE controllers drive the LEDs linearly and the green LEDs are much
//! brighter than the red ones, so raw sRGB-style values look wrong: `FF8000`
//! shows as yellow, `FFFF00` as lime, `00FF80` as turquoise. Each channel is
//! therefore mapped as `out = 255 * gain * (in / 255) ^ gamma`.
//!
//! [`ColorCorrection::THETA`] was matched by eye on a real headset
//! (firmware 0034, 2026-12-03) over five rounds of test colours: orange,
//! yellow, purple, sky blue, white and pink look right; spring green
//! (`00FF80`) stays turquoise, which seems to be the green LED's own hue.

use armorium_core::Rgb;

/// Per-channel gain and gamma, in `R, G, B` order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorCorrection {
    /// Brightness of each channel at full input, 0.0-1.0.
    pub gain: [f32; 3],
    /// Exponent applied to the normalised input of each channel.
    pub gamma: [f32; 3],
}

impl ColorCorrection {
    /// No correction: values go to the controllers as given (what ASUS
    /// sends).
    pub const NONE: Self = Self {
        gain: [1.0, 1.0, 1.0],
        gamma: [1.0, 1.0, 1.0],
    };

    /// Tuned for the ROG Theta 7.1 by eye (see the module docs).
    pub const THETA: Self = Self {
        gain: [1.0, 0.45, 0.55],
        gamma: [2.2, 1.3, 2.2],
    };

    /// The value to send for `color`.
    pub fn apply(&self, color: Rgb) -> Rgb {
        let ch = |i: usize, v: u8| -> u8 {
            if v == 0 {
                return 0;
            }
            let x = f32::from(v) / 255.0;
            let out = 255.0 * self.gain[i] * x.powf(self.gamma[i]);
            out.round().clamp(0.0, 255.0) as u8
        };
        Rgb::new(ch(0, color.r), ch(1, color.g), ch(2, color.b))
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
    fn non_zero_input_stays_monotonic() {
        let t = ColorCorrection::THETA;
        let mut last = 0;
        for v in 0..=255u8 {
            let g = t.apply(Rgb::new(0, v, 0)).g;
            assert!(g >= last);
            last = g;
        }
    }
}
