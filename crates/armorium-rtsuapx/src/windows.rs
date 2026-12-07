//! [`Transport`] over `\\.\RtsUapx` (Windows only).

#![allow(unsafe_code)]

use crate::wire::{
    self, IOCTL_BUFFER_LEN, IOCTL_CLOSE, IOCTL_OPEN, IOCTL_SUBMIT, URB_BUFFER_LEN, URB_LEN,
    URB_STATUS,
};
use armorium_core::{ControlRequest, Error, Result, Transport, UsbId};
use std::{
    ffi::c_void,
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{addr_of, null, null_mut},
};
use windows_sys::{
    core::GUID,
    Win32::{
        Devices::DeviceAndDriverInstallation::{
            SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
            SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
            SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
        },
        Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
        System::IO::DeviceIoControl,
    },
};

/// `KSCATEGORY_AUDIO`: RtsUapx opens a device through its kernel-streaming
/// audio interface (the HID interface is refused).
const KSCATEGORY_AUDIO: GUID = GUID::from_u128(0x6994ad04_93ef_11d0_a3cc_00a0c9223196);

const DRIVER_PATH: &str = r"\\.\RtsUapx";

/// The URB lives in our memory and the driver reads it through a pointer,
/// so keep it 8-byte aligned like the native structure.
#[repr(C, align(8))]
struct Urb([u8; URB_LEN]);

/// A device opened through RtsUapx. Closing happens on drop.
pub struct RtsUapx {
    token: u64,
    // Kept open while the token is in use. Field order: the driver handle
    // is closed last.
    _device: OwnedHandle,
    driver: OwnedHandle,
}

impl RtsUapx {
    /// Opens the first KS audio interface of `id` that RtsUapx accepts.
    ///
    /// Needs Administrator rights and the `RtsUapx` service running.
    ///
    /// # Errors
    ///
    /// [`Error::Transport`] when `\\.\RtsUapx` cannot be opened (not
    /// Administrator, or the service is not running), the audio interfaces
    /// cannot be listed, or none of `id`'s interfaces is accepted (device
    /// unplugged).
    pub fn open(id: UsbId) -> Result<Self> {
        let driver = create_file(DRIVER_PATH, GENERIC_READ | GENERIC_WRITE).map_err(|e| {
            Error::Transport(format!(
                "cannot open {DRIVER_PATH}: {e}. Run as Administrator; the RtsUapx \
                 service (installed by ASUS Armoury Crate) must be running"
            ))
        })?;

        let needle = format!("vid_{:04x}&pid_{:04x}", id.vid, id.pid);
        let paths = interface_paths(&KSCATEGORY_AUDIO)
            .map_err(|e| Error::Transport(format!("listing audio interfaces: {e}")))?;
        for path in paths.iter().filter(|p| p.to_lowercase().contains(&needle)) {
            let Ok(device) = create_file(path, 0) else {
                continue;
            };
            let mut out = [0u8; IOCTL_BUFFER_LEN];
            let input = wire::open_input(device.as_raw_handle() as u64);
            if ioctl(&driver, IOCTL_OPEN, &input, &mut out).is_ok() {
                let token = wire::open_token(&out);
                if token != 0 {
                    return Ok(Self {
                        token,
                        _device: device,
                        driver,
                    });
                }
            }
        }
        Err(Error::Transport(format!(
            "no audio interface of {id} was accepted by RtsUapx (is the device plugged in?)"
        )))
    }

    fn submit(&mut self, req: &ControlRequest, data: &mut [u8]) -> Result<usize> {
        let len = u32::try_from(data.len())
            .map_err(|_| Error::Protocol("control transfer too long".into()))?;
        let buffer = if data.is_empty() {
            0
        } else {
            data.as_mut_ptr() as u64
        };
        let mut urb = Urb(wire::build_urb(req, len, buffer)?);
        let input = wire::submit_input(self.token, urb.0.as_mut_ptr() as u64);
        let sent = ioctl(&self.driver, IOCTL_SUBMIT, &input, &mut []);
        let status = wire::urb_u32(&urb.0, URB_STATUS);
        sent.map_err(|e| Error::Transport(format!("RtsUapx submit: {e} (USBD 0x{status:08X})")))?;
        if status != 0 {
            return Err(Error::Transport(format!(
                "control request {:02X}/{:02X} failed, USBD status 0x{status:08X}",
                req.bm_request_type(),
                req.request
            )));
        }
        Ok(wire::urb_u32(&urb.0, URB_BUFFER_LEN) as usize)
    }
}

impl Transport for RtsUapx {
    fn control_out(&mut self, req: ControlRequest, data: &[u8]) -> Result<()> {
        let mut copy = data.to_vec();
        self.submit(&req, &mut copy).map(|_| ())
    }

    fn control_in(&mut self, req: ControlRequest, buf: &mut [u8]) -> Result<usize> {
        let n = self.submit(&req, buf)?;
        Ok(n.min(buf.len()))
    }
}

impl Drop for RtsUapx {
    fn drop(&mut self) {
        let _ = ioctl(
            &self.driver,
            IOCTL_CLOSE,
            &wire::close_input(self.token),
            &mut [],
        );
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

fn ioctl(
    h: &OwnedHandle,
    code: u32,
    input: &[u8; IOCTL_BUFFER_LEN],
    output: &mut [u8],
) -> io::Result<()> {
    let mut returned = 0u32;
    let out_ptr = if output.is_empty() {
        null_mut()
    } else {
        output.as_mut_ptr().cast::<c_void>()
    };
    // SAFETY: both buffers are valid for the sizes passed; the call is
    // synchronous (no OVERLAPPED). For IOCTL_SUBMIT the input carries
    // pointers to a URB and a data buffer that the caller keeps alive and
    // unaliased until this returns.
    let ok = unsafe {
        DeviceIoControl(
            h.as_raw_handle(),
            code,
            input.as_ptr().cast(),
            IOCTL_BUFFER_LEN as u32,
            out_ptr,
            output.len() as u32,
            &mut returned,
            null_mut(),
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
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
