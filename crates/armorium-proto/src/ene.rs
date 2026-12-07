//! ENE RGB controller ("ASUS Aura SMBus") protocol.
//!
//! ENE controllers expose a 16-bit register space through two 8-bit SMBus
//! commands:
//!
//! | SMBus command | Meaning                                         |
//! |---------------|-------------------------------------------------|
//! | `0x00`        | write the 16-bit register address (high, low)   |
//! | `0x01`        | read / write one byte at that register          |
//! | `0x02`        | write two bytes at that register                |
//! | `0x03`        | block write: `[len, bytes…]`, auto-incrementing |
//!
//! This is the same scheme OpenRGB documents for ASUS Aura motherboard,
//! GPU and DRAM controllers. The register numbers below are the ones seen
//! in ASUS's headset lighting library for the ROG Theta 7.1; other devices
//! may use more of the register space.

use crate::i2c::I2cBus;
use armorium_core::Result;

/// SMBus command that selects a 16-bit register.
pub const CMD_ADDRESS: u8 = 0x00;
/// SMBus command that reads or writes the selected register.
pub const CMD_DATA: u8 = 0x01;
/// SMBus command that writes two bytes at the selected register.
pub const CMD_WORD: u8 = 0x02;
/// SMBus block write starting at the selected register.
pub const CMD_BLOCK: u8 = 0x03;

/// Direct-control switch.
pub const REG_DIRECT: u16 = 0x8020;

/// Current lighting mode / effect.
pub const REG_MODE: u16 = 0x8021;
/// Effect speed / direction (written with [`CMD_WORD`] / [`CMD_DATA`]).
pub const REG_SPEED: u16 = 0x8022;
/// Writing `1` latches pending changes.
pub const REG_APPLY: u16 = 0x802F;
/// Writing `2` restores the default effect; `3`, `0x55`, `0xAA` store the
/// current setting in the controller.
pub const REG_EFFECT_RESET: u16 = 0x80A0;
/// Configuration block stored together with the setting.
pub const REG_SAVE_CONFIG: u16 = 0x80A1;
/// First colour register; each LED takes three bytes.
pub const REG_COLORS: u16 = 0x8160;

/// One ENE controller at a fixed address on an [`I2cBus`].
pub struct EneController<'bus, B: I2cBus + ?Sized> {
    bus: &'bus mut B,
    addr: u8,
}

impl<'bus, B: I2cBus + ?Sized> EneController<'bus, B> {
    /// Wraps the controller at `addr` on `bus`.
    pub fn new(bus: &'bus mut B, addr: u8) -> Self {
        Self { bus, addr }
    }

    /// Selects the 16-bit register the next data command works on.
    ///
    /// # Errors
    ///
    /// Whatever the underlying [`I2cBus`] returns.
    pub fn select(&mut self, reg: u16) -> Result<()> {
        self.bus.write(self.addr, CMD_ADDRESS, &reg.to_be_bytes())
    }

    /// Writes one byte at the selected register.
    ///
    /// # Errors
    ///
    /// Whatever the underlying [`I2cBus`] returns.
    pub fn write_byte(&mut self, value: u8) -> Result<()> {
        self.bus.write(self.addr, CMD_DATA, &[value])
    }

    /// Writes two bytes at the selected register.
    ///
    /// # Errors
    ///
    /// Whatever the underlying [`I2cBus`] returns.
    pub fn write_word(&mut self, value: [u8; 2]) -> Result<()> {
        self.bus.write(self.addr, CMD_WORD, &value)
    }

    /// Block write of `data` starting at the selected register. The
    /// controller advances the register itself, so consecutive blocks
    /// continue where the previous one ended.
    ///
    /// # Errors
    ///
    /// Whatever the underlying [`I2cBus`] returns, including a refusal of
    /// blocks longer than the bus can carry.
    pub fn write_block(&mut self, data: &[u8]) -> Result<()> {
        let mut buf = Vec::with_capacity(data.len() + 1);
        buf.push(data.len() as u8);
        buf.extend_from_slice(data);
        self.bus.write(self.addr, CMD_BLOCK, &buf)
    }

    /// Writes one byte to a 16-bit register.
    ///
    /// # Errors
    ///
    /// Whatever the underlying [`I2cBus`] returns.
    pub fn write_reg(&mut self, reg: u16, value: u8) -> Result<()> {
        self.select(reg)?;
        self.write_byte(value)
    }

    /// Reads one byte from a 16-bit register.
    ///
    /// # Errors
    ///
    /// Whatever the underlying [`I2cBus`] returns.
    pub fn read_reg(&mut self, reg: u16) -> Result<u8> {
        self.bus.write(self.addr, CMD_ADDRESS, &reg.to_be_bytes())?;
        let mut buf = [0u8; 1];
        self.bus.read(self.addr, CMD_DATA, &mut buf)?;
        Ok(buf[0])
    }

    /// Selects a mode and applies it.
    ///
    /// # Errors
    ///
    /// Whatever the underlying [`I2cBus`] returns.
    pub fn set_mode(&mut self, raw_mode: u8) -> Result<()> {
        self.write_reg(REG_MODE, raw_mode)?;
        self.apply()
    }

    /// Latches pending register changes.
    ///
    /// # Errors
    ///
    /// Whatever the underlying [`I2cBus`] returns.
    pub fn apply(&mut self) -> Result<()> {
        self.write_reg(REG_APPLY, 1)
    }

    /// Restores the controller's default effect.
    ///
    /// # Errors
    ///
    /// Whatever the underlying [`I2cBus`] returns.
    pub fn reset_effect(&mut self) -> Result<()> {
        self.write_reg(REG_EFFECT_RESET, 2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i2c::MockBus;

    #[test]
    fn write_reg_sends_address_then_value() {
        let mut bus = MockBus::default();
        EneController::new(&mut bus, 0xCC)
            .write_reg(REG_MODE, 5)
            .unwrap();
        assert_eq!(
            bus.writes,
            vec![
                (0xCC, CMD_ADDRESS, vec![0x80, 0x21]),
                (0xCC, CMD_DATA, vec![5])
            ]
        );
    }

    #[test]
    fn set_mode_applies() {
        let mut bus = MockBus::default();
        EneController::new(&mut bus, 0xCE).set_mode(1).unwrap();
        let regs: Vec<_> = bus
            .writes
            .iter()
            .filter(|w| w.1 == CMD_ADDRESS)
            .map(|w| u16::from_be_bytes([w.2[0], w.2[1]]))
            .collect();
        assert_eq!(regs, vec![REG_MODE, REG_APPLY]);
    }

    #[test]
    fn block_write_is_length_prefixed() {
        let mut bus = MockBus::default();
        EneController::new(&mut bus, 0xCC)
            .write_block(&[1, 2, 0])
            .unwrap();
        assert_eq!(bus.writes, vec![(0xCC, CMD_BLOCK, vec![3, 1, 2, 0])]);
    }

    #[test]
    fn read_reg_returns_bus_byte() {
        let mut bus = MockBus::default();
        bus.read_queue.push_back(0x42);
        let v = EneController::new(&mut bus, 0xCC)
            .read_reg(REG_MODE)
            .unwrap();
        assert_eq!(v, 0x42);
    }
}
