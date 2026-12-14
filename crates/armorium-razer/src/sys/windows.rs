//! Windows: HID collections through `hid.dll` (`HidD_SetFeature` /
//! `HidD_GetFeature`). No Administrator rights and no driver of our own.
//!
//! Measured on Windows 11 with Razer Synapse 4 installed: the feature
//! report lives on the collection `MI_00` of the `DeathAdder` V3 Pro receiver
//! (a mouse collection, which Windows lets us open only with access 0 —
//! enough for feature reports) and on `MI_03` of the Huntsman V3 Pro TKL.
//! Both report a 91-byte feature report (report ID + 90). The Seiren V3
//! Chroma uses report ID 7 on `MI_03` (`COL02`, page 0xFF53, a 64-byte
//! feature report with the ID).

#![allow(unsafe_code)]

use super::Candidate;
use crate::device::VID;
use crate::link::Link;
use crate::report::{Frame, Report};
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{addr_of, null, null_mut},
};
use windows_sys::{
    core::GUID,
    Win32::{
        Devices::{
            DeviceAndDriverInstallation::{
                SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
                SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
                SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
            },
            HumanInterfaceDevice::{
                HidD_FreePreparsedData, HidD_GetFeature, HidD_GetHidGuid, HidD_GetPreparsedData,
                HidD_SetFeature, HidP_GetCaps, HIDP_CAPS, HIDP_STATUS_SUCCESS,
            },
        },
        Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
    },
};

/// Every HID collection of a Razer device.
pub(super) fn candidates() -> io::Result<Vec<Candidate>> {
    let mut guid = GUID::from_u128(0);
    // SAFETY: writes one GUID into `guid`.
    unsafe { HidD_GetHidGuid(&mut guid) };
    let needle = format!("vid_{VID:04x}&pid_");
    Ok(interface_paths(&guid)?
        .into_iter()
        .filter_map(|path| {
            let lower = path.to_lowercase();
            let at = lower.find(&needle)? + needle.len();
            let pid = u16::from_str_radix(lower.get(at..at + 4)?, 16).ok()?;
            // `&mi_03`; single-interface devices have none.
            let interface = lower
                .find("&mi_")
                .and_then(|i| lower.get(i + 4..i + 6))
                .and_then(|s| u8::from_str_radix(s, 16).ok())
                .unwrap_or(0);
            Some(Candidate {
                pid,
                interface,
                path,
            })
        })
        .collect())
}

/// Opens `path` if its collection has the feature report `frame` uses.
pub(super) fn open_path(path: &str, frame: Frame) -> io::Result<Box<dyn Link>> {
    // Keyboard and mouse collections are held by Windows; access 0 still
    // allows feature reports.
    let handle =
        create_file(path, GENERIC_READ | GENERIC_WRITE).or_else(|_| create_file(path, 0))?;
    if feature_len(&handle)? != frame.wire_len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not the collection with Razer's feature report",
        ));
    }
    Ok(Box::new(Hid(handle, frame)))
}

struct Hid(OwnedHandle, Frame);

impl Link for Hid {
    fn send(&mut self, request: &Report) -> io::Result<()> {
        let buf = self
            .1
            .encode(request)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "request too long"))?;
        // SAFETY: `buf` is valid for its length for the whole call.
        let ok = unsafe {
            HidD_SetFeature(
                self.0.as_raw_handle(),
                buf.as_ptr().cast(),
                buf.len() as u32,
            )
        };
        if ok {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    fn receive(&mut self) -> io::Result<Report> {
        let mut buf = vec![0u8; self.1.wire_len()];
        buf[0] = self.1.report_id();
        // SAFETY: `buf` is writable for its length; byte 0 (the report ID)
        // says which report to read.
        let ok = unsafe {
            HidD_GetFeature(
                self.0.as_raw_handle(),
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
            )
        };
        if !ok {
            return Err(io::Error::last_os_error());
        }
        Ok(self.1.decode(&buf))
    }
}

fn feature_len(handle: &OwnedHandle) -> io::Result<usize> {
    let mut data = 0;
    // SAFETY: `data` receives a preparsed-data pointer owned by hid.dll,
    // freed below; `caps` is a plain struct HidP_GetCaps fills in.
    unsafe {
        if !HidD_GetPreparsedData(handle.as_raw_handle(), &mut data) {
            return Err(io::Error::last_os_error());
        }
        let mut caps = HIDP_CAPS::default();
        let status = HidP_GetCaps(data, &mut caps);
        HidD_FreePreparsedData(data);
        if status != HIDP_STATUS_SUCCESS {
            return Err(io::Error::other(format!("HidP_GetCaps 0x{status:08X}")));
        }
        Ok(usize::from(caps.FeatureReportByteLength))
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn create_file(path: &str, access: u32) -> io::Result<OwnedHandle> {
    let name = wide(path);
    // SAFETY: `name` is a NUL-terminated UTF-16 string that outlives the
    // call; the other pointers are null, which CreateFileW accepts.
    let h = unsafe {
        CreateFileW(
            name.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `h` is a valid handle that nothing else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}

/// Device paths of every present interface of class `class`.
fn interface_paths(class: &GUID) -> io::Result<Vec<String>> {
    // SAFETY: plain SetupAPI enumeration. Every structure passed in has its
    // cbSize set; the detail buffer is u64-backed (aligned) and as large as
    // SetupAPI asked for; the device info set is destroyed before return.
    unsafe {
        let set = SetupDiGetClassDevsW(
            class,
            null(),
            null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if set == INVALID_HANDLE_VALUE as isize {
            return Err(io::Error::last_os_error());
        }
        let mut paths = Vec::new();
        for index in 0.. {
            let mut data = SP_DEVICE_INTERFACE_DATA {
                cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..Default::default()
            };
            if SetupDiEnumDeviceInterfaces(set, null(), class, index, &mut data) == 0 {
                break;
            }
            let mut required = 0u32;
            SetupDiGetDeviceInterfaceDetailW(set, &data, null_mut(), 0, &mut required, null_mut());
            if required < 8 {
                continue;
            }
            let mut storage = vec![0u64; (required as usize).div_ceil(8)];
            let detail = storage
                .as_mut_ptr()
                .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(
                set,
                &data,
                detail,
                required,
                null_mut(),
                null_mut(),
            ) == 0
            {
                continue;
            }
            let start = addr_of!((*detail).DevicePath).cast::<u16>();
            let offset = start as usize - detail as usize;
            let max = (required as usize - offset) / 2;
            let chars = std::slice::from_raw_parts(start, max);
            let end = chars.iter().position(|&c| c == 0).unwrap_or(max);
            paths.push(String::from_utf16_lossy(&chars[..end]));
        }
        SetupDiDestroyDeviceInfoList(set);
        Ok(paths)
    }
}
