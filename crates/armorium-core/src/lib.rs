//! # armorium-core
//!
//! The device model shared by every Armorium driver and every front end
//! (the command line and the desktop app).
//!
//! The idea is the same as in Razer Synapse or OpenRGB, but kept small:
//!
//! * A [`DeviceDriver`] knows *which* USB devices it supports and how to
//!   [`open`](DeviceDriver::open) one.
//! * An opened [`Device`] says which [`Capability`]s it has and hands out
//!   a trait object per capability (for example [`Lighting`]).
//! * Drivers never touch the operating system directly: they talk to the
//!   hardware through a [`Transport`], so the same driver code runs on
//!   Windows, Linux and macOS, and can be unit-tested with a fake transport.
//!
//! This crate has no dependencies and performs no I/O.

pub mod anim;
mod error;
mod transport;

pub use error::{Error, Result};
pub use transport::{ControlRequest, Direction, Recipient, RequestType, Transport};

use std::fmt;

/// A USB vendor/product ID pair, e.g. `0B05:18A9` for the ROG Theta 7.1.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct UsbId {
    /// USB vendor ID (`0x0B05` is ASUSTek).
    pub vid: u16,
    /// USB product ID.
    pub pid: u16,
}

impl UsbId {
    /// Builds a `UsbId` in a `const` context, so drivers can declare
    /// their supported IDs as constants.
    pub const fn new(vid: u16, pid: u16) -> Self {
        Self { vid, pid }
    }
}

impl fmt::Display for UsbId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04X}:{:04X}", self.vid, self.pid)
    }
}

/// A feature a device can offer. Front ends use this list to decide which
/// pages / commands to show.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Capability {
    /// RGB lighting (see [`Lighting`]).
    Lighting,
    /// Hardware equaliser inside the device (not yet modelled).
    Equalizer,
    /// Hardware output gain / volume (not yet modelled).
    Gain,
}

/// Static description of a device model, shown to the user.
#[derive(Clone, Debug)]
pub struct DeviceInfo {
    /// Human-readable model name, e.g. `"ROG Theta 7.1"`.
    pub name: &'static str,
    /// The USB ID the device was opened with.
    pub usb_id: UsbId,
}

/// One lighting mode a device supports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LightingMode {
    /// Stable machine name used by the CLI and config files, e.g. `"static"`.
    pub id: &'static str,
    /// Raw value the firmware expects for this mode.
    pub raw: u8,
}

/// An RGB colour, 8 bits per channel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rgb {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
}

impl Rgb {
    /// Builds a colour from its three channels.
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

/// RGB lighting control.
pub trait Lighting {
    /// Modes this device accepts.
    fn modes(&self) -> &[LightingMode];

    /// Switches to `mode` and applies it immediately.
    ///
    /// # Errors
    ///
    /// [`Error::Protocol`] for a mode this device does not have, and
    /// whatever the transport returns when the write fails.
    fn set_mode(&mut self, mode: &LightingMode) -> Result<()>;

    /// Restores the device's default effect.
    ///
    /// # Errors
    ///
    /// Whatever the transport returns when the write fails.
    fn reset(&mut self) -> Result<()>;

    /// Turns the lighting off.
    ///
    /// # Errors
    ///
    /// Whatever the transport returns when the write fails.
    fn off(&mut self) -> Result<()>;

    /// Sets one colour for every LED. With `save`, the device keeps it
    /// after a power cycle. Devices without colour control return
    /// [`Error::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`Error::NotImplemented`] on devices without colour control (the
    /// default), otherwise whatever the transport returns.
    fn set_color(&mut self, color: Rgb, save: bool) -> Result<()> {
        let _ = (color, save);
        Err(Error::NotImplemented("colour control on this device"))
    }

    /// Number of individually addressable LEDs (0 if the device can only
    /// show one colour at a time).
    fn led_count(&self) -> usize {
        0
    }

    /// Where each LED sits, from `0.0` (leftmost) to `1.0` (rightmost), in
    /// the order of [`set_leds`](Self::set_leds). Animations use it to move
    /// colour across the device; the default spreads the LEDs evenly.
    fn led_positions(&self) -> Vec<f32> {
        let n = self.led_count();
        (0..n)
            .map(|i| {
                if n > 1 {
                    i as f32 / (n - 1) as f32
                } else {
                    0.5
                }
            })
            .collect()
    }

    /// Shows one colour per LED (`colors.len()` must equal
    /// [`led_count`](Self::led_count)), without saving. Meant for frames of
    /// animations driven from the PC, so it should be as short as the
    /// device allows.
    ///
    /// # Errors
    ///
    /// [`Error::NotImplemented`] on devices without per-LED control (the
    /// default), [`Error::Protocol`] when `colors` has the wrong length, and
    /// whatever the transport returns.
    fn set_leds(&mut self, colors: &[Rgb]) -> Result<()> {
        let _ = colors;
        Err(Error::NotImplemented("per-LED colours on this device"))
    }
}

/// An opened, ready-to-use device.
///
/// Capability accessors return `None` by default, so a driver only overrides
/// what its hardware actually supports.
pub trait Device {
    /// What this device is.
    fn info(&self) -> &DeviceInfo;

    /// Every capability this device implements.
    fn capabilities(&self) -> &[Capability];

    /// Lighting control, if the device has any.
    fn lighting(&mut self) -> Option<&mut dyn Lighting> {
        None
    }
}

/// Knows how to recognise and open one family of devices.
///
/// Drivers are registered in `armorium-devices`; adding a device means
/// writing one type that implements this trait (see `CONTRIBUTING.md`).
pub trait DeviceDriver: Sync {
    /// Short unique name, used on the command line, e.g. `"rog-theta-7.1"`.
    fn name(&self) -> &'static str;

    /// USB IDs this driver handles.
    fn supported_ids(&self) -> &'static [UsbId];

    /// Opens the device behind `transport`.
    ///
    /// # Errors
    ///
    /// Whatever the driver hits while talking to the device for the first
    /// time: usually [`Error::Transport`] or [`Error::Protocol`].
    fn open(&self, usb_id: UsbId, transport: Box<dyn Transport>) -> Result<Box<dyn Device>>;
}
