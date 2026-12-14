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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        let labels: Vec<String> = FREQS.iter().map(|&f| freq_label(f)).collect();
        assert_eq!(labels[0], "31");
        assert_eq!(labels[5], "1k");
        assert_eq!(labels[9], "16k");
    }
}
