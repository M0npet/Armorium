//! Linux: `/dev/hidraw*` with the `HIDIOCSFEATURE` / `HIDIOCGFEATURE`
//! ioctls.

#![allow(unsafe_code)]

use super::Candidate;
use crate::device::VID;
use crate::link::Link;
use crate::report::{Report, LEN};
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::fd::AsRawFd,
    path::Path,
};

/// `_IOC(_IOC_READ | _IOC_WRITE, 'H', nr, len)`.
const fn ioc(nr: u32, len: u32) -> u32 {
    (3 << 30) | (len << 16) | ((b'H' as u32) << 8) | nr
}

/// Report ID + report.
const BUF: usize = LEN + 1;
const SET_FEATURE: u32 = ioc(0x06, BUF as u32);
const GET_FEATURE: u32 = ioc(0x07, BUF as u32);

/// Every hidraw node of a Razer device, with its USB interface number.
pub(super) fn candidates() -> io::Result<Vec<Candidate>> {
    let mut list = Vec::new();
    for entry in fs::read_dir("/sys/class/hidraw")? {
        let entry = entry?;
        let dev = entry.path().join("device");
        let Ok(uevent) = fs::read_to_string(dev.join("uevent")) else {
            continue;
        };
        // HID_ID=0003:00001532:000002A7 (bus:vendor:product).
        let Some(id) = uevent.lines().find_map(|l| l.strip_prefix("HID_ID=")) else {
            continue;
        };
        let mut parts = id.split(':').skip(1);
        let vid = parts.next().and_then(|v| u32::from_str_radix(v, 16).ok());
        let pid = parts.next().and_then(|p| u32::from_str_radix(p, 16).ok());
        if vid != Some(u32::from(VID)) {
            continue;
        }
        let Some(pid) = pid.and_then(|p| u16::try_from(p).ok()) else {
            continue;
        };
        // The HID device sits inside its USB interface directory.
        let interface = fs::canonicalize(&dev)
            .ok()
            .and_then(|p| p.parent().map(|p| p.join("bInterfaceNumber")))
            .and_then(|p| read_hex(&p))
            .unwrap_or(0);
        list.push(Candidate {
            pid,
            interface,
            path: format!("/dev/{}", entry.file_name().to_string_lossy()),
        });
    }
    Ok(list)
}

fn read_hex(path: &Path) -> Option<u8> {
    u8::from_str_radix(fs::read_to_string(path).ok()?.trim(), 16).ok()
}

pub(super) fn open_path(path: &str) -> io::Result<Box<dyn Link>> {
    let file = OpenOptions::new().read(true).write(true).open(path)?;
    Ok(Box::new(Hidraw(file)))
}

struct Hidraw(File);

impl Hidraw {
    // The request's C type differs between C libraries, hence `as _`.
    #[allow(clippy::cast_lossless)]
    fn ioctl(&self, request: u32, buf: &mut [u8; BUF]) -> io::Result<()> {
        // SAFETY: `buf` is valid for BUF bytes, the length encoded in
        // `request`; the kernel reads or writes at most that much.
        let r = unsafe { libc::ioctl(self.0.as_raw_fd(), request as _, buf.as_mut_ptr()) };
        if r < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

impl Link for Hidraw {
    fn send(&mut self, request: &Report) -> io::Result<()> {
        let mut buf = [0u8; BUF];
        buf[1..].copy_from_slice(&request.0);
        self.ioctl(SET_FEATURE, &mut buf)
    }

    fn receive(&mut self) -> io::Result<Report> {
        let mut buf = [0u8; BUF];
        self.ioctl(GET_FEATURE, &mut buf)?;
        let mut r = [0u8; LEN];
        r.copy_from_slice(&buf[1..]);
        Ok(Report(r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Values from <linux/hidraw.h> for a 91-byte buffer.
    #[test]
    fn ioctl_numbers() {
        assert_eq!(SET_FEATURE, 0xC05B_4806);
        assert_eq!(GET_FEATURE, 0xC05B_4807);
    }
}
