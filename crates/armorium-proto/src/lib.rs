//! # armorium-proto
//!
//! Protocols of chips that show up in many devices. A chip protocol is
//! written once against a tiny bus trait (for example [`i2c::I2cBus`]) and
//! then reused by every device that contains that chip, whatever the path
//! from the PC to the chip looks like.
//!
//! Example: the ROG Theta 7.1 reaches its ENE lighting controllers through
//! USB → Realtek 8051 → I²C. Its driver implements [`i2c::I2cBus`] with
//! [`rtk_xu::ExtUnit`] (Realtek's UAC Extension Unit command channel);
//! [`ene::EneController`] does the rest.

pub mod ene;
pub mod i2c;
pub mod rtk_xu;
