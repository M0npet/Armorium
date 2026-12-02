//! I²C over USB for the Theta's Realtek ALC4020 bridge.
//!
//! ASUS's software reaches the headset's I²C bus through Realtek's UAC
//! Extension Unit command channel ([`armorium_proto::rtk_xu`]): class
//! `SET_CUR` requests to Extension Unit `0x19` on AudioControl interface 0
//! (`wIndex = 0x1900`). See `docs/devices/rog-theta-7.1.md`.

use armorium_core::{Error, Result, Transport};
use armorium_proto::{i2c::I2cBus, rtk_xu::ExtUnit};

/// The Theta's Realtek Extension Unit (`bUnitID 0x19`, `wExtensionCode
/// 0x0BDA`) on AudioControl interface 0, from its configuration descriptor.
pub const THETA_EXT_UNIT: ExtUnit = ExtUnit::new(0x19, 0);

/// [`I2cBus`] over the Theta's Realtek Extension Unit.
///
/// An SMBus `command` maps to a one-byte register address of an I²C super
/// write, which is how ASUS's lighting library drives the ENE controllers.
pub struct UsbI2cBus {
    transport: Box<dyn Transport>,
}

impl UsbI2cBus {
    /// Wraps a transport opened on the Theta.
    pub fn new(transport: Box<dyn Transport>) -> Self {
        Self { transport }
    }
}

impl I2cBus for UsbI2cBus {
    fn write(&mut self, addr: u8, command: u8, data: &[u8]) -> Result<()> {
        THETA_EXT_UNIT.i2c_write(self.transport.as_mut(), addr, &[command], data)
    }

    fn read(&mut self, _addr: u8, _command: u8, _buf: &mut [u8]) -> Result<()> {
        // The command for a read is known (opcode 0xF2), but how the reply
        // is laid out in the GET_CUR chunks is not confirmed yet.
        Err(Error::NotImplemented(
            "ROG Theta 7.1 I2C read (reply layout not confirmed)",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use armorium_core::ControlRequest;
    use std::{cell::RefCell, rc::Rc};

    type Log = Rc<RefCell<Vec<(u16, Vec<u8>)>>>;

    struct Recorder(Log);

    impl Transport for Recorder {
        fn control_out(&mut self, r: ControlRequest, data: &[u8]) -> Result<()> {
            assert_eq!(r.bm_request_type(), 0x21);
            assert_eq!(r.index, 0x1900);
            self.0.borrow_mut().push((r.value, data.to_vec()));
            Ok(())
        }

        fn control_in(&mut self, _r: ControlRequest, _b: &mut [u8]) -> Result<usize> {
            unreachable!()
        }
    }

    #[test]
    fn ene_register_select_goes_through_the_ext_unit() {
        let log: Log = Rc::default();
        let mut bus = UsbI2cBus::new(Box::new(Recorder(log.clone())));
        // ENE "select register 0x8021" on the controller at 0xCC.
        bus.write(0xCC, 0x00, &[0x80, 0x21]).unwrap();
        assert_eq!(
            *log.borrow(),
            vec![
                (0x0A00, vec![0x00, 0xB2, 0xCC, 0x00, 0x0A, 0x00, 0, 0]),
                (0x0B00, vec![0x00, 0x01, 0x00, 0, 0, 0, 0, 0]),
                (0x0B00, vec![0x80, 0x21, 0, 0, 0, 0, 0, 0]),
            ]
        );
    }

    #[test]
    fn read_is_not_implemented() {
        let mut bus = UsbI2cBus::new(Box::new(Recorder(Rc::default())));
        assert!(matches!(
            bus.read(0xCC, 0x01, &mut [0]),
            Err(Error::NotImplemented(_))
        ));
    }
}
