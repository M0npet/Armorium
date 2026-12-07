//! Realtek USB-audio "Extension Unit" command channel.
//!
//! Realtek USB audio bridges (ALC4020 and relatives) accept vendor commands
//! through a USB Audio Class **Extension Unit** whose `wExtensionCode` is
//! `0x0BDA` (Realtek's USB vendor ID). Every command is an ordinary UAC
//! class request on endpoint 0, so no vendor `bRequest` is involved:
//!
//! | Step     | `bmRequestType` | `bRequest`     | `wValue` | Data stage        |
//! |----------|-----------------|----------------|----------|-------------------|
//! | command  | `0x21`          | `0x01` `SET_CUR` | `0x0A00` | 8-byte command    |
//! | data out | `0x21`          | `0x01` `SET_CUR` | `0x0B00` | 8-byte chunks     |
//! | data in  | `0xA1`          | `0x81` `GET_CUR` | `0x0B00` | 8-byte chunks     |
//!
//! `wIndex` is `(unit_id << 8) | audio_control_interface`.
//!
//! The 8-byte command is `[group, opcode, p0 (LE u16), len (LE u16), 0, 0]`.
//! Bit `0x40` of the opcode marks a read. Data longer than one chunk is sent
//! as several `SET_CUR` requests; the last chunk is padded with zeros.
//!
//! The layout was taken from a static analysis of Realtek's `R2Clib64.dll`
//! as shipped with ASUS Armoury Crate (class `CExtUnit`). Only the I²C
//! "super write" path is implemented. It is **not** confirmed on hardware:
//! a USB capture showed that ASUS's software drives the ROG Theta 7.1
//! lighting with vendor requests instead (see `docs/devices/rog-theta-7.1.md`),
//! and the Theta's firmware stalls this path. Reads are left out until
//! their data layout is confirmed.

use armorium_core::{ControlRequest, Direction, Error, Recipient, RequestType, Result, Transport};

/// `wExtensionCode` that identifies a Realtek command Extension Unit.
pub const REALTEK_EXTENSION_CODE: u16 = 0x0BDA;

/// UAC1 `SET_CUR`.
pub const SET_CUR: u8 = 0x01;
/// UAC1 `GET_CUR`.
pub const GET_CUR: u8 = 0x81;
/// UAC1 `GET_LEN` (returns the chunk size, 2 bytes LE).
pub const GET_LEN: u8 = 0x85;

/// Control selector of the 8-byte command.
pub const CS_COMMAND: u8 = 0x0A;
/// Control selector of the data chunks.
pub const CS_DATA: u8 = 0x0B;

/// Size of one data chunk. Realtek's library can ask the device with
/// [`GET_LEN`]; 8 is its default and what the ROG Theta 7.1 uses.
pub const CHUNK: usize = 8;

/// Command group used by every opcode below.
pub const GROUP: u8 = 0x00;
/// Write to the bridge's XDATA memory.
pub const OP_XDATA_WRITE: u8 = 0x82;
/// Read from the bridge's XDATA memory.
pub const OP_XDATA_READ: u8 = 0xC2;
/// I²C "super" write: register address + data in one transaction.
pub const OP_I2C_SUPER_WRITE: u8 = 0xB2;
/// I²C "super" read.
pub const OP_I2C_SUPER_READ: u8 = 0xF2;

/// Largest data block one I²C super write accepts.
pub const I2C_MAX_DATA: usize = 0x3C;
/// Size of the I²C header in front of the data (`[0, addr_len, reg…]`).
const I2C_HEADER: usize = 8;

/// One Realtek command Extension Unit.
///
/// The unit does not own the transport, so one transport can be shared
/// with other protocols of the same device.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ExtUnit {
    /// `bUnitID` of the Extension Unit (from the AudioControl descriptors).
    pub unit_id: u8,
    /// Number of the AudioControl interface the unit belongs to.
    pub interface: u8,
}

impl ExtUnit {
    /// Describes the unit `unit_id` on AudioControl interface `interface`.
    pub const fn new(unit_id: u8, interface: u8) -> Self {
        Self { unit_id, interface }
    }

    /// `wIndex` of every request to this unit.
    pub const fn w_index(&self) -> u16 {
        ((self.unit_id as u16) << 8) | self.interface as u16
    }

    fn set_cur(self, selector: u8) -> ControlRequest {
        ControlRequest {
            direction: Direction::Out,
            request_type: RequestType::Class,
            recipient: Recipient::Interface,
            request: SET_CUR,
            value: u16::from(selector) << 8,
            index: self.w_index(),
        }
    }

    /// Sends one 8-byte command.
    ///
    /// # Errors
    ///
    /// Whatever the transport returns for the `SET_CUR` request.
    pub fn command<T: Transport + ?Sized>(
        &self,
        t: &mut T,
        opcode: u8,
        p0: u16,
        len: u16,
    ) -> Result<()> {
        let p = p0.to_le_bytes();
        let l = len.to_le_bytes();
        let cmd = [GROUP, opcode, p[0], p[1], l[0], l[1], 0, 0];
        t.control_out(self.set_cur(CS_COMMAND), &cmd)
    }

    /// Sends `data` as zero-padded [`CHUNK`]-byte pieces.
    ///
    /// # Errors
    ///
    /// Whatever the transport returns; pieces sent before the failure stay
    /// sent.
    pub fn write_data<T: Transport + ?Sized>(&self, t: &mut T, data: &[u8]) -> Result<()> {
        for piece in data.chunks(CHUNK) {
            let mut chunk = [0u8; CHUNK];
            chunk[..piece.len()].copy_from_slice(piece);
            t.control_out(self.set_cur(CS_DATA), &chunk)?;
        }
        Ok(())
    }

    /// Writes `data` to register `reg` of the I²C chip at `slave`.
    ///
    /// * `slave` – 8-bit (shifted) address, as Realtek's library takes it.
    /// * `reg` – register address, 1 to 4 bytes, most significant first.
    /// * `data` – at most [`I2C_MAX_DATA`] bytes.
    ///
    /// This does not select an I²C bus: on the ROG Theta 7.1 ASUS's software
    /// passes "bus 2", for which Realtek's library writes nothing to XDATA.
    ///
    /// # Errors
    ///
    /// [`Error::Protocol`] when `reg` is not 1 to 4 bytes or `data` is longer
    /// than [`I2C_MAX_DATA`]; otherwise whatever the transport returns.
    pub fn i2c_write<T: Transport + ?Sized>(
        &self,
        t: &mut T,
        slave: u8,
        reg: &[u8],
        data: &[u8],
    ) -> Result<()> {
        if reg.is_empty() || reg.len() > 4 {
            return Err(Error::Protocol(format!(
                "I2C register address must be 1..=4 bytes, got {}",
                reg.len()
            )));
        }
        if data.len() > I2C_MAX_DATA {
            return Err(Error::Protocol(format!(
                "I2C write of {} bytes exceeds the {I2C_MAX_DATA}-byte limit",
                data.len()
            )));
        }
        let mut buf = vec![0u8; I2C_HEADER + data.len()];
        buf[1] = reg.len() as u8;
        buf[2..2 + reg.len()].copy_from_slice(reg);
        buf[I2C_HEADER..].copy_from_slice(data);

        self.command(t, OP_I2C_SUPER_WRITE, u16::from(slave), buf.len() as u16)?;
        self.write_data(t, &buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records every OUT transfer as `(bmRequestType, bRequest, wValue, wIndex, data)`.
    #[derive(Default)]
    struct Recorder(Vec<(u8, u8, u16, u16, Vec<u8>)>);

    impl Transport for Recorder {
        fn control_out(&mut self, r: ControlRequest, data: &[u8]) -> Result<()> {
            self.0.push((
                r.bm_request_type(),
                r.request,
                r.value,
                r.index,
                data.to_vec(),
            ));
            Ok(())
        }

        fn control_in(&mut self, _r: ControlRequest, _buf: &mut [u8]) -> Result<usize> {
            unreachable!("no reads in these tests")
        }
    }

    const THETA: ExtUnit = ExtUnit::new(0x19, 0);

    #[test]
    fn theta_w_index_is_0x1900() {
        assert_eq!(THETA.w_index(), 0x1900);
    }

    /// The exact sequence from docs/devices/rog-theta-7.1.md:
    /// ENE `0xCC`, register `0x01` ← `0x05`.
    #[test]
    fn i2c_write_matches_reference_sequence() {
        let mut t = Recorder::default();
        THETA.i2c_write(&mut t, 0xCC, &[0x01], &[0x05]).unwrap();
        assert_eq!(
            t.0,
            vec![
                (
                    0x21,
                    0x01,
                    0x0A00,
                    0x1900,
                    vec![0x00, 0xB2, 0xCC, 0x00, 0x09, 0x00, 0, 0]
                ),
                (
                    0x21,
                    0x01,
                    0x0B00,
                    0x1900,
                    vec![0x00, 0x01, 0x01, 0, 0, 0, 0, 0]
                ),
                (0x21, 0x01, 0x0B00, 0x1900, vec![0x05, 0, 0, 0, 0, 0, 0, 0]),
            ]
        );
    }

    #[test]
    fn two_byte_payload_and_long_register() {
        let mut t = Recorder::default();
        THETA
            .i2c_write(&mut t, 0xCE, &[0x12, 0x34], &[0x80, 0x21])
            .unwrap();
        assert_eq!(t.0[0].4, vec![0x00, 0xB2, 0xCE, 0x00, 0x0A, 0x00, 0, 0]);
        assert_eq!(t.0[1].4, vec![0x00, 0x02, 0x12, 0x34, 0, 0, 0, 0]);
        assert_eq!(t.0[2].4, vec![0x80, 0x21, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn rejects_bad_sizes_without_touching_the_bus() {
        let mut t = Recorder::default();
        assert!(THETA.i2c_write(&mut t, 0xCC, &[], &[1]).is_err());
        assert!(THETA.i2c_write(&mut t, 0xCC, &[0; 5], &[1]).is_err());
        assert!(THETA
            .i2c_write(&mut t, 0xCC, &[0], &[0; I2C_MAX_DATA + 1])
            .is_err());
        assert!(t.0.is_empty());
    }

    #[test]
    fn max_block_is_split_into_chunks() {
        let mut t = Recorder::default();
        THETA
            .i2c_write(&mut t, 0xCC, &[0x03], &[0xAA; I2C_MAX_DATA])
            .unwrap();
        // 1 command + ceil((8 + 60) / 8) = 9 data chunks.
        assert_eq!(t.0.len(), 1 + 9);
        assert_eq!(
            t.0.last().unwrap().4,
            vec![0xAA, 0xAA, 0xAA, 0xAA, 0, 0, 0, 0]
        );
    }
}
