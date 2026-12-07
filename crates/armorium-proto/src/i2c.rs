//! A minimal SMBus-style I²C interface.
//!
//! Only the operations chip protocols in this crate need are included. A
//! device driver implements this trait over whatever reaches its I²C bus
//! (a USB vendor request, a motherboard SMBus controller, ...).

use armorium_core::Result;

/// SMBus-style access to one I²C bus.
///
/// Addresses are passed exactly as the device's vendor software uses them;
/// each implementation documents whether that is the 7-bit or the 8-bit
/// (shifted) form.
pub trait I2cBus {
    /// Writes `data` to `command` of the chip at `addr`
    /// (an SMBus "block write" without a length prefix).
    ///
    /// # Errors
    ///
    /// [`Error::Transport`](armorium_core::Error::Transport) when the bus
    /// could not carry the write, [`Error::Protocol`](armorium_core::Error::Protocol)
    /// when the data is longer than the bus allows.
    fn write(&mut self, addr: u8, command: u8, data: &[u8]) -> Result<()>;

    /// Reads `buf.len()` bytes from `command` of the chip at `addr`.
    ///
    /// # Errors
    ///
    /// [`Error::Transport`](armorium_core::Error::Transport) when the bus
    /// could not carry the read.
    fn read(&mut self, addr: u8, command: u8, buf: &mut [u8]) -> Result<()>;
}

/// An [`I2cBus`] that records every write and answers reads from a queue.
/// Use it to unit-test chip protocols without hardware.
#[derive(Default, Debug)]
pub struct MockBus {
    /// Every write as `(addr, command, data)`, in order.
    pub writes: Vec<(u8, u8, Vec<u8>)>,
    /// Bytes returned by the next reads, front first.
    pub read_queue: std::collections::VecDeque<u8>,
}

impl I2cBus for MockBus {
    fn write(&mut self, addr: u8, command: u8, data: &[u8]) -> Result<()> {
        self.writes.push((addr, command, data.to_vec()));
        Ok(())
    }

    fn read(&mut self, _addr: u8, _command: u8, buf: &mut [u8]) -> Result<()> {
        for b in buf.iter_mut() {
            *b = self.read_queue.pop_front().unwrap_or(0xFF);
        }
        Ok(())
    }
}
