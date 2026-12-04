//! The graphic equaliser of one device: ten bands from 31 Hz to 16 kHz,
//! a preamp and an on/off switch. Each device keeps its own (see
//! [`crate::settings::Settings::eq`]).
//!
//! The Theta has no equaliser in hardware (see docs), so on Windows these
//! values are meant for Equalizer APO, scoped to the device's output. This
//! module is only the data: no I/O.

/// Centre frequencies of the bands, in Hz.
pub const FREQS: [u32; 10] = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];

/// Number of bands.
pub const BANDS: usize = FREQS.len();

/// Gain range of a band and of the preamp, in dB.
pub const MAX_DB: f32 = 12.0;

/// Built-in presets, in the order the window shows them: Flat, Bass boost,
/// Voice, Treble, Footsteps.
pub const PRESETS: [[f32; BANDS]; 5] = [
    [0.0; BANDS],
    [6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [-3.0, -2.0, -1.0, 0.0, 2.0, 3.0, 3.0, 2.0, 0.0, -1.0],
    [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 4.0, 5.0, 6.0],
    [-4.0, -3.0, -2.0, -1.0, 0.0, 1.0, 3.0, 4.0, 3.0, 0.0],
];

/// Equaliser settings of one device.
#[derive(Clone, Debug, PartialEq)]
pub struct EqState {
    /// Whether the equaliser is applied.
    pub on: bool,
    /// Gain before the bands, -12..0 dB, to leave headroom for boosts.
    pub preamp: f32,
    /// Gain of each band, -12..12 dB.
    pub gains: [f32; BANDS],
}

impl Default for EqState {
    fn default() -> Self {
        Self {
            on: false,
            preamp: 0.0,
            gains: [0.0; BANDS],
        }
    }
}

/// Rounds to half a decibel and clamps to `lo..=hi`.
fn step(db: f32, lo: f32, hi: f32) -> f32 {
    ((db * 2.0).round() / 2.0).clamp(lo, hi)
}

impl EqState {
    /// The preset these gains match, or -1 for custom gains.
    pub fn preset(&self) -> i32 {
        PRESETS
            .iter()
            .position(|p| *p == self.gains)
            .map_or(-1, |i| i as i32)
    }

    /// Loads preset `index` and sets the preamp so the loudest boost can't
    /// clip. Unknown indexes are ignored.
    pub fn apply_preset(&mut self, index: usize) {
        let Some(p) = PRESETS.get(index) else { return };
        self.gains = *p;
        let peak = p.iter().copied().fold(0.0, f32::max);
        self.preamp = -peak;
    }

    /// Sets band `i` (ignored when out of range).
    pub fn set_band(&mut self, i: usize, db: f32) {
        if let Some(g) = self.gains.get_mut(i) {
            *g = step(db, -MAX_DB, MAX_DB);
        }
    }

    /// Sets the preamp.
    pub fn set_preamp(&mut self, db: f32) {
        self.preamp = step(db, -MAX_DB, 0.0);
    }

    /// One line for the settings file: `on,preamp,g1,...,g10`.
    pub fn to_text(&self) -> String {
        let mut parts = vec![u8::from(self.on).to_string(), self.preamp.to_string()];
        parts.extend(self.gains.iter().map(f32::to_string));
        parts.join(",")
    }

    /// Reads [`to_text`](Self::to_text); `None` when the line is damaged.
    pub fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.split(',').map(str::trim).collect();
        if parts.len() != 2 + BANDS {
            return None;
        }
        let num = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite());
        let mut eq = Self {
            on: parts[0] == "1",
            ..Self::default()
        };
        eq.set_preamp(num(parts[1])?);
        for (i, p) in parts[2..].iter().enumerate() {
            eq.set_band(i, num(p)?);
        }
        Some(eq)
    }
}

/// How a band's frequency is printed: `31`, `500`, `1k`, `16k`.
pub fn freq_label(hz: u32) -> String {
    if hz >= 1000 {
        format!("{}k", hz / 1000)
    } else {
        hz.to_string()
    }
}

/// The response as path commands in a 1000 x 240 box (+12 dB at the top,
/// -12 dB at the bottom): a smooth curve through the band centres,
/// running flat to both edges.
pub fn curve(gains: &[f32; BANDS]) -> String {
    let col = 1000.0 / BANDS as f32;
    let pts: Vec<(f32, f32)> = gains
        .iter()
        .enumerate()
        .map(|(i, g)| ((i as f32 + 0.5) * col, 120.0 - g * 10.0))
        .collect();
    let at = |i: isize| pts[i.clamp(0, BANDS as isize - 1) as usize];
    let mut d = format!("M0 {:.1} L{:.1} {:.1}", pts[0].1, pts[0].0, pts[0].1);
    for i in 0..BANDS as isize - 1 {
        // Catmull-Rom through the points, written as cubic Beziers.
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        let c1 = (p1.0 + (p2.0 - p0.0) / 6.0, p1.1 + (p2.1 - p0.1) / 6.0);
        let c2 = (p2.0 - (p3.0 - p1.0) / 6.0, p2.1 - (p3.1 - p1.1) / 6.0);
        d += &format!(
            " C{:.1} {:.1} {:.1} {:.1} {:.1} {:.1}",
            c1.0, c1.1, c2.0, c2.1, p2.0, p2.1
        );
    }
    let last = pts[BANDS - 1];
    d += &format!(" L1000 {:.1}", last.1);
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_recognised_and_leave_headroom() {
        let mut eq = EqState::default();
        assert_eq!(eq.preset(), 0);
        eq.apply_preset(1);
        assert_eq!(eq.preset(), 1);
        assert_eq!(eq.preamp, -6.0);
        eq.set_band(3, 2.3);
        assert_eq!(eq.gains[3], 2.5);
        assert_eq!(eq.preset(), -1);
        eq.apply_preset(99);
        assert_eq!(eq.gains[3], 2.5);
        for p in PRESETS {
            assert!(p.iter().all(|g| g.abs() <= MAX_DB));
        }
    }

    #[test]
    fn bands_and_preamp_are_clamped() {
        let mut eq = EqState::default();
        eq.set_band(0, 40.0);
        eq.set_band(1, -40.0);
        eq.set_band(BANDS, 5.0);
        eq.set_preamp(3.0);
        assert_eq!(eq.gains[0], 12.0);
        assert_eq!(eq.gains[1], -12.0);
        assert_eq!(eq.preamp, 0.0);
    }

    #[test]
    fn text_round_trip() {
        let mut eq = EqState {
            on: true,
            ..EqState::default()
        };
        eq.apply_preset(4);
        eq.set_band(9, -1.5);
        assert_eq!(EqState::parse(&eq.to_text()), Some(eq));
        assert_eq!(EqState::parse("1,0,1,2"), None);
        assert_eq!(EqState::parse("1,0,a,0,0,0,0,0,0,0,0,0"), None);
        assert_eq!(EqState::parse("1,NaN,0,0,0,0,0,0,0,0,0,0"), None);
    }

    #[test]
    fn labels_and_curve() {
        let labels: Vec<String> = FREQS.iter().map(|&f| freq_label(f)).collect();
        assert_eq!(labels[0], "31");
        assert_eq!(labels[5], "1k");
        assert_eq!(labels[9], "16k");
        let flat = curve(&[0.0; BANDS]);
        assert!(flat.starts_with("M0 120.0 L50.0 120.0"));
        assert!(flat.ends_with("L1000 120.0"));
        assert_eq!(flat.matches('C').count(), BANDS - 1);
        assert!(curve(&PRESETS[1]).starts_with("M0 60.0"));
    }
}
