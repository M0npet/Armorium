//! RtsUapx IOCTL interface (reverse-engineered, x64).
//!
//! The driver is opened as `\\.\RtsUapx`. Every IOCTL is `METHOD_BUFFERED`
//! and takes a 0x28-byte input buffer:
//!
//! | IOCTL      | What   | Input                                                         | Output        |
//! |------------|--------|---------------------------------------------------------------|---------------|
//! | `0x222C4C` | Open   | `+0x08` handle of the device's KS audio interface             | `+0x10` token |
//! | `0x222C48` | Submit | `+0x10` token, `+0x18` pointer to a URB, `+0x20` timeout (ms) | —             |
//! | `0x222C44` | Close  | `+0x10` token                                                 | —             |
//!
//! Submit takes a pointer to a URB in the caller's memory and hands it to
//! the USB stack below the audio driver. The URB is the x64 layout of
//! `_URB_CONTROL_VENDOR_OR_CLASS_REQUEST` (0x88 bytes):
//!
//! | Offset | Field                                                  |
//! |--------|--------------------------------------------------------|
//! | `0x00` | `Length` (u16) = 0x88                                  |
//! | `0x02` | `Function` (u16), see [`urb_function`]                 |
//! | `0x04` | `Status` (u32, USBD status, filled in by the stack)    |
//! | `0x20` | `TransferFlags` (u32)                                  |
//! | `0x24` | `TransferBufferLength` (u32, updated with bytes moved) |
//! | `0x28` | `TransferBuffer` (pointer)                             |
//! | `0x80` | 8 setup bytes, see [`setup_bytes`]                     |

use armorium_core::{ControlRequest, Direction, Error, Recipient, RequestType, Result};

/// IOCTL that closes a token.
pub const IOCTL_CLOSE: u32 = 0x0022_2C44;
/// IOCTL that submits a URB.
pub const IOCTL_SUBMIT: u32 = 0x0022_2C48;
/// IOCTL that opens a device and returns a token.
pub const IOCTL_OPEN: u32 = 0x0022_2C4C;

/// Size of every IOCTL input (and the Open output) buffer.
pub const IOCTL_BUFFER_LEN: usize = 0x28;
/// Size of a control-transfer URB on x64.
pub const URB_LEN: usize = 0x88;
/// Submit timeout in milliseconds (what Realtek's library uses).
pub const SUBMIT_TIMEOUT_MS: u32 = 5000;

/// `USBD_TRANSFER_DIRECTION_IN`.
pub const TRANSFER_DIRECTION_IN: u32 = 0x1;
/// `USBD_SHORT_TRANSFER_OK`.
pub const SHORT_TRANSFER_OK: u32 = 0x2;

/// Offset of the USBD status in a URB.
pub const URB_STATUS: usize = 0x04;
/// Offset of the transfer length in a URB.
pub const URB_BUFFER_LEN: usize = 0x24;
/// Offset of the transfer buffer pointer in a URB.
pub const URB_BUFFER_PTR: usize = 0x28;

/// URB function code for a vendor or class control request.
///
/// # Errors
///
/// [`Error::NotImplemented`] for standard requests: RtsUapx is only used
/// here for vendor and class requests.
pub fn urb_function(req: &ControlRequest) -> Result<u16> {
    let base = match req.request_type {
        RequestType::Vendor => 0x17, // URB_FUNCTION_VENDOR_DEVICE
        RequestType::Class => 0x1A,  // URB_FUNCTION_CLASS_DEVICE
        RequestType::Standard => {
            return Err(Error::NotImplemented(
                "standard USB requests through RtsUapx",
            ))
        }
    };
    let offset = match req.recipient {
        Recipient::Device => 0,
        Recipient::Interface => 1,
        Recipient::Endpoint => 2,
    };
    Ok(base + offset)
}

/// The 8 bytes at URB offset `0x80`: `[bmRequestType, bRequest, wValue LE,
/// wIndex LE, 0, 0]`. This is exactly what Realtek's library fills in (the
/// USB stack derives `wLength` from the transfer length itself).
pub fn setup_bytes(req: &ControlRequest) -> [u8; 8] {
    let v = req.value.to_le_bytes();
    let i = req.index.to_le_bytes();
    [
        req.bm_request_type(),
        req.request,
        v[0],
        v[1],
        i[0],
        i[1],
        0,
        0,
    ]
}

/// Builds a control-transfer URB. `buffer` is the address of the data
/// stage (0 when there is none) and `len` its size.
///
/// # Errors
///
/// As [`urb_function`].
pub fn build_urb(req: &ControlRequest, len: u32, buffer: u64) -> Result<[u8; URB_LEN]> {
    let mut urb = [0u8; URB_LEN];
    urb[0x00..0x02].copy_from_slice(&(URB_LEN as u16).to_le_bytes());
    urb[0x02..0x04].copy_from_slice(&urb_function(req)?.to_le_bytes());
    let flags = match req.direction {
        Direction::Out => 0,
        Direction::In => TRANSFER_DIRECTION_IN | SHORT_TRANSFER_OK,
    };
    urb[0x20..0x24].copy_from_slice(&flags.to_le_bytes());
    urb[URB_BUFFER_LEN..URB_BUFFER_LEN + 4].copy_from_slice(&len.to_le_bytes());
    urb[URB_BUFFER_PTR..URB_BUFFER_PTR + 8].copy_from_slice(&buffer.to_le_bytes());
    urb[0x80..0x88].copy_from_slice(&setup_bytes(req));
    Ok(urb)
}

/// Reads a little-endian u32 from a URB.
///
/// # Panics
///
/// When `offset + 4` is past the end of the URB.
pub fn urb_u32(urb: &[u8; URB_LEN], offset: usize) -> u32 {
    u32::from_le_bytes(std::array::from_fn(|i| urb[offset + i]))
}

/// Input of [`IOCTL_OPEN`]: the KS interface handle at `+0x08`.
pub fn open_input(device_handle: u64) -> [u8; IOCTL_BUFFER_LEN] {
    let mut b = [0u8; IOCTL_BUFFER_LEN];
    b[0x08..0x10].copy_from_slice(&device_handle.to_le_bytes());
    b
}

/// Token returned in the output of [`IOCTL_OPEN`] (`0` means failure).
pub fn open_token(output: &[u8; IOCTL_BUFFER_LEN]) -> u64 {
    u64::from_le_bytes(std::array::from_fn(|i| output[0x10 + i]))
}

/// Input of [`IOCTL_SUBMIT`].
pub fn submit_input(token: u64, urb: u64) -> [u8; IOCTL_BUFFER_LEN] {
    let mut b = [0u8; IOCTL_BUFFER_LEN];
    b[0x10..0x18].copy_from_slice(&token.to_le_bytes());
    b[0x18..0x20].copy_from_slice(&urb.to_le_bytes());
    b[0x20..0x24].copy_from_slice(&SUBMIT_TIMEOUT_MS.to_le_bytes());
    b
}

/// Input of [`IOCTL_CLOSE`].
pub fn close_input(token: u64) -> [u8; IOCTL_BUFFER_LEN] {
    let mut b = [0u8; IOCTL_BUFFER_LEN];
    b[0x10..0x18].copy_from_slice(&token.to_le_bytes());
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vendor_out(request: u8, value: u16, index: u16) -> ControlRequest {
        ControlRequest {
            direction: Direction::Out,
            request_type: RequestType::Vendor,
            recipient: Recipient::Device,
            request,
            value,
            index,
        }
    }

    /// Theta I²C write as captured from ASUS's software: function 0x17,
    /// flags 0, setup tail `40 3E 66 00 00 02 00 00`.
    #[test]
    fn theta_i2c_write_urb() {
        let urb = build_urb(&vendor_out(0x3E, 0x66, 0x0200), 3, 0x1122_3344_5566_7788).unwrap();
        assert_eq!(&urb[0..4], &[0x88, 0x00, 0x17, 0x00]);
        assert_eq!(urb_u32(&urb, URB_STATUS), 0);
        assert_eq!(urb_u32(&urb, 0x20), 0);
        assert_eq!(urb_u32(&urb, URB_BUFFER_LEN), 3);
        assert_eq!(
            &urb[URB_BUFFER_PTR..URB_BUFFER_PTR + 8],
            &0x1122_3344_5566_7788u64.to_le_bytes()
        );
        assert_eq!(&urb[0x80..], &[0x40, 0x3E, 0x66, 0, 0, 0x02, 0, 0]);
        assert!(urb[0x08..0x20].iter().all(|&b| b == 0));
        assert!(urb[0x30..0x80].iter().all(|&b| b == 0));
    }

    #[test]
    fn in_and_class_requests() {
        let req = ControlRequest {
            direction: Direction::In,
            request_type: RequestType::Class,
            recipient: Recipient::Interface,
            request: 0x81,
            value: 0x0B00,
            index: 0x1900,
        };
        let urb = build_urb(&req, 8, 0).unwrap();
        assert_eq!(u16::from_le_bytes([urb[2], urb[3]]), 0x1B);
        assert_eq!(urb_u32(&urb, 0x20), 3);
        assert_eq!(&urb[0x80..], &[0xA1, 0x81, 0x00, 0x0B, 0x00, 0x19, 0, 0]);
    }

    #[test]
    fn standard_requests_are_refused() {
        let mut req = vendor_out(6, 0x0100, 0);
        req.request_type = RequestType::Standard;
        assert!(build_urb(&req, 0, 0).is_err());
    }

    #[test]
    fn ioctl_buffers() {
        assert_eq!(&open_input(0xAB)[0x08..0x10], &0xABu64.to_le_bytes());
        let s = submit_input(7, 0x1000);
        assert_eq!(&s[0x10..0x18], &7u64.to_le_bytes());
        assert_eq!(&s[0x18..0x20], &0x1000u64.to_le_bytes());
        assert_eq!(&s[0x20..0x24], &5000u32.to_le_bytes());
        assert_eq!(&close_input(9)[0x10..0x18], &9u64.to_le_bytes());
        let mut out = [0u8; IOCTL_BUFFER_LEN];
        out[0x10] = 0x42;
        assert_eq!(open_token(&out), 0x42);
    }
}
