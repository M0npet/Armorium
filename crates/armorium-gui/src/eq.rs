//! The graphic equaliser of one device: ten bands from 31 Hz to 16 kHz,
//! a preamp and an on/off switch. Each device keeps its own (see
//! [`crate::settings::Settings::eq`]).
//!
//! The settings themselves live in `armorium-eq`, shared with the sound
//! engine (`armorium-apo`); this module adds what only the window needs.

pub use armorium_eq::{EqState, BANDS, FREQS};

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
    use armorium_eq::PRESETS;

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
