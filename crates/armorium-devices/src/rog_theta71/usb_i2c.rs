//! I²C over USB for the Theta's Realtek ALC4020 bridge.
//!
//! ASUS's software reaches the headset's I²C bus through vendor control
//! requests handled by the bridge firmware. The exact request numbers and
//! payload layout have not been captured yet (see
//! `docs/devices/rog-theta-7.1.md`), so both methods return
//! [`Error::NotImplemented`] instead of guessing — sending a wrong vendor
//! request to firmware is never a good idea.

use armorium_core::{Error, Result, Transport};
use armorium_proto::i2c::I2cBus;

const MISSING: &str = "ROG Theta 7.1 USB-to-I2C framing (needs a USB capture)";

/// [`I2cBus`] implemented with vendor control requests to the Theta.
pub struct UsbI2cBus {
    // Kept so the real implementation can use it once the framing is known.
    #[allow(dead_code)]
    transport: Box<dyn Transport>,
}

impl UsbI2cBus {
    /// Wraps a transport opened on the Theta.
    pub fn new(transport: Box<dyn Transport>) -> Self {
        Self { transport }
    }
}

impl I2cBus for UsbI2cBus {
    fn write(&mut self, _addr: u8, _command: u8, _data: &[u8]) -> Result<()> {
        Err(Error::NotImplemented(MISSING))
    }

    fn read(&mut self, _addr: u8, _command: u8, _buf: &mut [u8]) -> Result<()> {
        Err(Error::NotImplemented(MISSING))
    }
}
