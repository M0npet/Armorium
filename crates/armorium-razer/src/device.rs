//! The Razer devices Armorium knows and how each one wants to be talked to.
//!
//! Every model differs in three ways that are not visible from outside:
//!
//! * **transaction ID** — byte 1 of the request. Newer devices answer only
//!   to `0x1F`; older commands on the same keyboard still use `0xFF`. A
//!   wrong ID gives "no answer" (status 4), as measured on the `DeathAdder` V3
//!   Pro with `0xFF`.
//! * **interface** — which USB interface carries the 90-byte feature
//!   report (on Windows: the `MI_xx` HID collection whose feature report is
//!   91 bytes with the report ID).
//! * **wait** — how long the device needs between the request and the
//!   answer. Wireless receivers need much longer.
//!
//! Only models checked on real hardware are marked `checked`; the others
//! follow the same public facts but nobody has tried them with Armorium.

use crate::report::{Frame, Report};
use std::time::Duration;

/// Razer's USB vendor ID.
pub const VID: u16 = 0x1532;

/// What a device is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Keyboard.
    Keyboard,
    /// Mouse (wired, or through its receiver).
    Mouse,
    /// USB microphone.
    Microphone,
}

/// Something a model can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    /// Key backlight: effects, brightness and custom frames.
    Lighting,
    /// DPI.
    Dpi,
    /// DPI stages.
    DpiStages,
    /// Polling rate 125 / 500 / 1000 Hz.
    PollRate,
    /// Battery level and charging.
    Battery,
    /// Sleep after a time without use.
    Idle,
    /// Low-battery warning level.
    LowBattery,
    /// Game mode (and its LED).
    GameMode,
    /// Macro-recording LED.
    MacroLed,
    /// Analog keys: actuation point, Rapid Trigger, Snap Tap.
    Analog,
    /// Mouse sensor lift-off and landing distance.
    Tracking,
    /// Microphone gain, mute, filters and indicators.
    Mic,
}

/// One model.
#[derive(Debug)]
pub struct Model {
    /// USB product ID.
    pub pid: u16,
    /// Name shown to people.
    pub name: &'static str,
    /// Keyboard or mouse.
    pub kind: Kind,
    /// Transaction ID for the newer command classes (lighting `0x0F`,
    /// profiles `0x05`, and every command on mice).
    pub tid: u8,
    /// Transaction ID for the older classes on keyboards (`0x00` device
    /// info, `0x03` single LEDs); equals `tid` on mice.
    pub tid_legacy: u8,
    /// USB interface with the feature report.
    pub interface: u8,
    /// Time between request and answer.
    pub wait: Duration,
    /// What it can do.
    pub features: &'static [Feature],
    /// Highest DPI (0 when there is no sensor).
    pub dpi_max: u16,
    /// Key matrix rows and columns (0 when there is none).
    pub matrix: (u8, u8),
    /// How the message is framed on the wire.
    pub frame: Frame,
    /// Whether Armorium was tried on this model.
    pub checked: bool,
}

impl Model {
    /// Whether the model has `feature`.
    pub fn has(&self, feature: Feature) -> bool {
        self.features.contains(&feature)
    }

    /// `request` with this model's transaction ID and checksum.
    pub fn seal(&self, request: Report) -> Report {
        let tid = match request.class() {
            0x0F | 0x05 | 0x02 => self.tid,
            _ => self.tid_legacy,
        };
        request.sealed(tid)
    }

    /// USB ID as `1532:XXXX`.
    pub fn usb_id(&self) -> String {
        format!("{VID:04X}:{:04X}", self.pid)
    }
}

const HUNTSMAN_V3_PRO: &[Feature] = &[
    Feature::Lighting,
    Feature::GameMode,
    Feature::MacroLed,
    Feature::Analog,
];
const DEATHADDER_V3_PRO: &[Feature] = &[
    Feature::Dpi,
    Feature::DpiStages,
    Feature::PollRate,
    Feature::Battery,
    Feature::Idle,
    Feature::LowBattery,
    Feature::Tracking,
];
const SEIREN_V3_CHROMA: &[Feature] = &[Feature::Mic];

/// Keyboards of the Huntsman V3 Pro family: interface 3, 0x1F / 0xFF.
const fn huntsman(pid: u16, name: &'static str, cols: u8, checked: bool) -> Model {
    Model {
        pid,
        name,
        kind: Kind::Keyboard,
        tid: 0x1F,
        tid_legacy: 0xFF,
        interface: 3,
        wait: Duration::from_micros(600),
        features: HUNTSMAN_V3_PRO,
        dpi_max: 0,
        matrix: (6, cols),
        frame: Frame::Long,
        checked,
    }
}

/// `DeathAdder` V3 Pro, wired or through its receiver: interface 0, 0x1F.
const fn deathadder(pid: u16, name: &'static str, checked: bool) -> Model {
    Model {
        pid,
        name,
        kind: Kind::Mouse,
        tid: 0x1F,
        tid_legacy: 0x1F,
        interface: 0,
        wait: Duration::from_millis(31),
        features: DEATHADDER_V3_PRO,
        dpi_max: 35_000,
        matrix: (0, 0),
        frame: Frame::Long,
        checked,
    }
}

/// Seiren V3 Chroma: interface 3, the short frame (report ID 7). Synapse
/// counts the transaction ID 0..=31; 0x1F is one of them.
const fn seiren(pid: u16, name: &'static str, checked: bool) -> Model {
    Model {
        pid,
        name,
        kind: Kind::Microphone,
        tid: 0x1F,
        tid_legacy: 0x1F,
        interface: 3,
        wait: Duration::from_millis(10),
        features: SEIREN_V3_CHROMA,
        dpi_max: 0,
        matrix: (0, 0),
        frame: Frame::Short,
        checked,
    }
}

/// Every model Armorium knows.
pub static MODELS: &[Model] = &[
    huntsman(0x02A6, "Razer Huntsman V3 Pro", 22, false),
    huntsman(0x02A7, "Razer Huntsman V3 Pro TKL", 22, true),
    deathadder(0x00B6, "Razer DeathAdder V3 Pro (wired)", false),
    deathadder(0x00B7, "Razer DeathAdder V3 Pro (receiver)", true),
    deathadder(0x00C2, "Razer DeathAdder V3 Pro (wired)", false),
    deathadder(0x00C3, "Razer DeathAdder V3 Pro (receiver)", false),
    seiren(0x056F, "Razer Seiren V3 Chroma", false),
];

/// The model with USB product ID `pid`.
pub fn find(pid: u16) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.pid == pid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command;

    #[test]
    fn ids_are_unique() {
        for (i, m) in MODELS.iter().enumerate() {
            assert!(MODELS[i + 1..].iter().all(|o| o.pid != m.pid), "{}", m.name);
        }
    }

    #[test]
    fn keyboard_uses_two_transaction_ids() {
        let kb = find(0x02A7).unwrap();
        assert_eq!(kb.seal(command::get_profile()).transaction(), 0x1F);
        assert_eq!(kb.seal(command::get_firmware()).transaction(), 0xFF);
        let mouse = find(0x00B7).unwrap();
        assert_eq!(mouse.seal(command::get_firmware()).transaction(), 0x1F);
    }
}
