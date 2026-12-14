//! Microphone settings of the Seiren V3 Chroma (command class `0x08`).
//!
//! Read from Razer Synapse 4's modules for the Seiren V3 Chroma (product
//! 1391), December 2026. Every command starts with the profile (Synapse
//! always uses [`PROFILE`]). What is *not* here, because Synapse does it
//! through its audio driver DLL and not through these messages: headphone
//! volume, mic monitoring level, sample rate. Noise gate and "radio voice"
//! EQ are Synapse's own software processing.

use crate::report::Report;

/// The profile Synapse writes to.
pub const PROFILE: u8 = 1;

/// One of the "advanced gain" processors (Synapse turns on at most one of
/// the first two).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Input {
    /// Analog gain limiter.
    Limiter = 0,
    /// Automatic gain control.
    AutoGain = 1,
    /// Noise gate.
    NoiseGate = 2,
}

/// What the front dial turns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Dial {
    /// Headphone volume.
    Headphone = 0,
    /// Microphone gain.
    MicGain = 1,
}

/// `0x08/0x17`: microphone gain.
pub fn set_gain(value: u8) -> Report {
    Report::new(0x08, 0x17, 2).with_args(&[PROFILE, value])
}

/// `0x08/0x97`: microphone gain.
pub fn get_gain() -> Report {
    Report::new(0x08, 0x97, 2).with_args(&[PROFILE])
}

/// `0x08/0x08`: mute.
pub fn set_mute(on: bool) -> Report {
    Report::new(0x08, 0x08, 2).with_args(&[PROFILE, u8::from(on)])
}

/// `0x08/0x88`: mute.
pub fn get_mute() -> Report {
    Report::new(0x08, 0x88, 2).with_args(&[PROFILE])
}

/// `0x08/0x15`: high-pass filter.
pub fn set_high_pass(on: bool) -> Report {
    Report::new(0x08, 0x15, 2).with_args(&[PROFILE, u8::from(on)])
}

/// `0x08/0x95`: high-pass filter.
pub fn get_high_pass() -> Report {
    Report::new(0x08, 0x95, 2).with_args(&[PROFILE])
}

/// `0x08/0x14`: peaking indicator (the ring flashes when too loud).
pub fn set_peak(on: bool) -> Report {
    Report::new(0x08, 0x14, 2).with_args(&[PROFILE, u8::from(on)])
}

/// `0x08/0x94`: peaking indicator.
pub fn get_peak() -> Report {
    Report::new(0x08, 0x94, 2).with_args(&[PROFILE])
}

/// `0x08/0x16`: one input processor on or off.
pub fn set_input(which: Input, on: bool) -> Report {
    Report::new(0x08, 0x16, 3).with_args(&[PROFILE, which as u8, u8::from(on)])
}

/// `0x08/0x96`: one input processor.
pub fn get_input(which: Input) -> Report {
    Report::new(0x08, 0x96, 3).with_args(&[PROFILE, which as u8])
}

/// `0x08/0x18`: what the dial turns.
pub fn set_dial(dial: Dial) -> Report {
    Report::new(0x08, 0x18, 2).with_args(&[PROFILE, dial as u8])
}

/// `0x08/0x98`: what the dial turns.
pub fn get_dial() -> Report {
    Report::new(0x08, 0x98, 2).with_args(&[PROFILE])
}

/// The value of a two-byte answer (`profile, value`).
pub fn value(a: &Report) -> u8 {
    a.args()[1]
}

/// The state in a [`get_input`] answer (`profile, processor, state`).
pub fn input(a: &Report) -> bool {
    a.args()[2] != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts() {
        let r = set_gain(48);
        assert_eq!((r.class(), r.id(), r.size()), (0x08, 0x17, 2));
        assert_eq!(value(&r), 48);
        let r = set_input(Input::AutoGain, true);
        assert_eq!(r.args()[..3], [1, 1, 1]);
        assert!(input(&r));
        assert_eq!(set_dial(Dial::MicGain).args()[..2], [1, 1]);
        assert_eq!(get_mute().id(), 0x88);
    }
}
