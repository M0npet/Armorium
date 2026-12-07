//! The Theta's USB → I²C path: Realtek vendor control requests.
//!
//! Captured from ASUS's own lighting stack on firmware 0034 (see
//! `docs/devices/rog-theta-7.1.md`). Every request is a vendor OUT request
//! to the device (`bmRequestType 0x40`):
//!
//! | What                   | `bRequest` | `wValue`        | `wIndex`  | Data           |
//! |------------------------|------------|-----------------|-----------|----------------|
//! | I²C write              | `0x3E`     | 7-bit slave     | `N << 8`  | `[reg, N bytes]` |
//! | "customer control" `n` | `0x6A`     | `n`             | `0`       | none           |

use armorium_core::{ControlRequest, Direction, Error, Recipient, RequestType, Result, Transport};
use armorium_proto::i2c::I2cBus;

/// `bRequest` of an I²C write.
pub const REQ_I2C_WRITE: u8 = 0x3E;
/// `bRequest` of Realtek's `USB_Customer_Control(n)`.
pub const REQ_CUSTOMER_CONTROL: u8 = 0x6A;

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

/// The Theta's control channel: I²C writes plus "customer control" calls.
pub struct VendorBus {
    transport: Box<dyn Transport>,
}

impl VendorBus {
    /// Wraps a transport opened on the Theta.
    pub fn new(transport: Box<dyn Transport>) -> Self {
        Self { transport }
    }

    /// Realtek's `USB_Customer_Control(n)`. ASUS's lighting library sends
    /// `3` before and `2` after every lighting session; what the firmware
    /// does with it is not known.
    ///
    /// # Errors
    ///
    /// Whatever the transport returns for the vendor request.
    pub fn customer_control(&mut self, n: u8) -> Result<()> {
        self.transport
            .control_out(vendor_out(REQ_CUSTOMER_CONTROL, n.into(), 0), &[])
    }
}

impl I2cBus for VendorBus {
    /// `addr` is the 8-bit (shifted) address, e.g. `0xCC`.
    fn write(&mut self, addr: u8, command: u8, data: &[u8]) -> Result<()> {
        let len = u8::try_from(data.len()).map_err(|_| {
            Error::Protocol(format!("I2C write of {} bytes is too long", data.len()))
        })?;
        let mut buf = Vec::with_capacity(data.len() + 1);
        buf.push(command);
        buf.extend_from_slice(data);
        let req = vendor_out(REQ_I2C_WRITE, (addr >> 1).into(), u16::from(len) << 8);
        self.transport.control_out(req, &buf)
    }

    fn read(&mut self, _addr: u8, _command: u8, _buf: &mut [u8]) -> Result<()> {
        // ASUS reads with OUT 0x40/0x3D followed by IN 0xC0/0x3D; the
        // layout is not mapped yet.
        Err(Error::NotImplemented("ROG Theta 7.1 I2C read"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rog_theta71::tests::{Log, Recorder};

    #[test]
    fn ene_select_register_on_0xcc() {
        let log = Log::default();
        let mut bus = VendorBus::new(Box::new(Recorder(log.clone())));
        bus.write(0xCC, 0x00, &[0x80, 0x21]).unwrap();
        assert_eq!(
            *log.borrow(),
            vec![(0x40, 0x3E, 0x0066, 0x0200, vec![0x00, 0x80, 0x21])]
        );
    }

    #[test]
    fn customer_control_has_no_data() {
        let log = Log::default();
        let mut bus = VendorBus::new(Box::new(Recorder(log.clone())));
        bus.customer_control(3).unwrap();
        assert_eq!(*log.borrow(), vec![(0x40, 0x6A, 3, 0, vec![])]);
    }

    #[test]
    fn read_is_not_implemented() {
        let mut bus = VendorBus::new(Box::new(Recorder(Log::default())));
        assert!(matches!(
            bus.read(0xCC, 0x01, &mut [0]),
            Err(Error::NotImplemented(_))
        ));
    }
}
