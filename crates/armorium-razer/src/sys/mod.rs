//! Finding and opening Razer devices.

use crate::device::{self, Model};
use crate::link::Link;
use std::io;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

/// A connected device Armorium knows.
pub struct Found {
    /// Its model.
    pub model: &'static Model,
    /// Operating-system path of the interface (for messages).
    pub path: String,
    /// The open interface.
    pub link: Box<dyn Link>,
}

/// One HID interface of a Razer device, before it is matched to a model.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
struct Candidate {
    pid: u16,
    interface: u8,
    path: String,
}

/// Opens every connected device from [`device::MODELS`], one entry per
/// device (the interface that carries the feature report).
///
/// On Windows no Administrator rights are needed. On Linux the user needs
/// read/write access to `/dev/hidraw*` (a udev rule).
///
/// # Errors
///
/// When the system's device list cannot be read. A device that cannot be
/// opened is left out.
pub fn open() -> io::Result<Vec<Found>> {
    let mut found = Vec::new();
    for c in candidates()? {
        let Some(model) = device::find(c.pid) else {
            continue;
        };
        if c.interface != model.interface || found.iter().any(|f: &Found| f.model.pid == c.pid) {
            continue;
        }
        if let Ok(link) = open_path(&c.path, model.frame) {
            found.push(Found {
                model,
                path: c.path,
                link,
            });
        }
    }
    Ok(found)
}

#[cfg(windows)]
use windows::{candidates, open_path};

#[cfg(target_os = "linux")]
use linux::{candidates, open_path};

#[cfg(not(any(windows, target_os = "linux")))]
#[allow(clippy::unnecessary_wraps)]
fn candidates() -> io::Result<Vec<Candidate>> {
    Ok(Vec::new())
}

#[cfg(not(any(windows, target_os = "linux")))]
fn open_path(_: &str, _: crate::report::Frame) -> io::Result<Box<dyn Link>> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}
