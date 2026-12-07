//! The boundary between driver code and the operating system.
//!
//! Drivers only ever call [`Transport`]. Platform back ends (libusb, hidapi,
//! a vendor kernel driver, ...) implement it, and tests implement it with a
//! recorder. This is what keeps drivers portable across Windows, Linux and
//! macOS.

use crate::Result;

/// Direction of a USB control transfer, seen from the host.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Direction {
    /// Host to device (OUT).
    Out,
    /// Device to host (IN).
    In,
}

/// The "type" bits of `bmRequestType`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RequestType {
    /// Standard USB request.
    Standard,
    /// USB class request (e.g. USB Audio).
    Class,
    /// Vendor-specific request. Most device configuration uses these.
    Vendor,
}

/// The "recipient" bits of `bmRequestType`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Recipient {
    /// The device itself.
    Device,
    /// An interface (`index` holds the interface number).
    Interface,
    /// An endpoint (`index` holds the endpoint address).
    Endpoint,
}

/// A USB control request on endpoint 0, without its data stage.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ControlRequest {
    /// Transfer direction.
    pub direction: Direction,
    /// Standard / class / vendor.
    pub request_type: RequestType,
    /// Who the request is addressed to.
    pub recipient: Recipient,
    /// `bRequest`.
    pub request: u8,
    /// `wValue`.
    pub value: u16,
    /// `wIndex`.
    pub index: u16,
}

impl ControlRequest {
    /// Encodes the `bmRequestType` byte exactly as it appears on the wire
    /// (and in a USBPcap / Wireshark capture).
    pub fn bm_request_type(&self) -> u8 {
        let dir = match self.direction {
            Direction::Out => 0x00,
            Direction::In => 0x80,
        };
        let ty = match self.request_type {
            RequestType::Standard => 0x00,
            RequestType::Class => 0x20,
            RequestType::Vendor => 0x40,
        };
        let rcpt = match self.recipient {
            Recipient::Device => 0x00,
            Recipient::Interface => 0x01,
            Recipient::Endpoint => 0x02,
        };
        dir | ty | rcpt
    }
}

/// A channel to one physical device.
pub trait Transport {
    /// Sends an OUT control transfer with `data` as its data stage.
    ///
    /// # Errors
    ///
    /// [`Error::Transport`](crate::Error::Transport) when the backend could not deliver the request
    /// (device unplugged, access denied, driver missing or the device stalled).
    fn control_out(&mut self, req: ControlRequest, data: &[u8]) -> Result<()>;

    /// Performs an IN control transfer, filling `buf`. Returns the number of
    /// bytes the device actually sent.
    ///
    /// # Errors
    ///
    /// [`Error::Transport`](crate::Error::Transport) when the backend could not complete the request,
    /// for the same reasons as [`control_out`](Self::control_out).
    fn control_in(&mut self, req: ControlRequest, buf: &mut [u8]) -> Result<usize>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vendor_out_to_device_is_0x40() {
        let req = ControlRequest {
            direction: Direction::Out,
            request_type: RequestType::Vendor,
            recipient: Recipient::Device,
            request: 0,
            value: 0,
            index: 0,
        };
        assert_eq!(req.bm_request_type(), 0x40);
    }

    #[test]
    fn class_in_to_interface_is_0xa1() {
        let req = ControlRequest {
            direction: Direction::In,
            request_type: RequestType::Class,
            recipient: Recipient::Interface,
            request: 0,
            value: 0,
            index: 0,
        };
        assert_eq!(req.bm_request_type(), 0xA1);
    }
}
