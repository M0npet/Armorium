//! The 90-byte message every Razer request and answer uses.
//!
//! | Byte  | Field                                                     |
//! |-------|-----------------------------------------------------------|
//! | 0     | status: 0 in a request, the result in an answer           |
//! | 1     | transaction ID (device specific, see [`crate::device`])   |
//! | 2–3   | remaining packets, big-endian (0 for single messages)     |
//! | 4     | protocol type, always 0                                   |
//! | 5     | data size: how many argument bytes the command uses       |
//! | 6     | command class                                             |
//! | 7     | command ID; the top bit set means "read" (device → host)  |
//! | 8–87  | arguments                                                 |
//! | 88    | checksum: XOR of bytes 2 to 87                            |
//! | 89    | reserved, 0                                               |
//!
//! The checksum range was confirmed on hardware (Huntsman V3 Pro TKL and
//! `DeathAdder` V3 Pro, December 2026): every answer's byte 88 equals the XOR
//! of its bytes 2..=87.

use std::fmt;

/// Length of a report, without the HID report ID.
pub const LEN: usize = 90;
/// Number of argument bytes.
pub const ARGS: usize = 80;

const STATUS: usize = 0;
const TRANSACTION: usize = 1;
const SIZE: usize = 5;
const CLASS: usize = 6;
const ID: usize = 7;
const ARG0: usize = 8;
const CRC: usize = 88;

/// Result byte of an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// 0: a request that has not been handled.
    New,
    /// 1: the device is still working on it; read again.
    Busy,
    /// 2: done.
    Ok,
    /// 3: the device refused it (bad arguments).
    Failed,
    /// 4: no answer (for example, a wireless device that is asleep).
    Timeout,
    /// 5: this device does not know the command.
    NotSupported,
    /// Anything else.
    Other(u8),
}

impl From<u8> for Status {
    fn from(b: u8) -> Self {
        match b {
            0 => Self::New,
            1 => Self::Busy,
            2 => Self::Ok,
            3 => Self::Failed,
            4 => Self::Timeout,
            5 => Self::NotSupported,
            other => Self::Other(other),
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::New => f.write_str("not handled"),
            Self::Busy => f.write_str("busy"),
            Self::Ok => f.write_str("ok"),
            Self::Failed => f.write_str("refused"),
            Self::Timeout => f.write_str("no answer (asleep or out of range?)"),
            Self::NotSupported => f.write_str("not supported by this device"),
            Self::Other(b) => write!(f, "status 0x{b:02X}"),
        }
    }
}

/// How a model carries the message over USB.
///
/// Most devices use [`Frame::Long`]: report ID 0, the 90 bytes above. The
/// Seiren V3 Chroma microphone uses [`Frame::Short`]: report ID 7, 63
/// bytes — the same header, 54 argument bytes (8–61), and the checksum in
/// byte 62 as the XOR of bytes 0–61 (the transaction ID included). Taken
/// from Razer Synapse 4's device module for the Seiren (`reportId` 7;
/// Synapse pads to 64 bytes, but Windows reports a 64-byte feature report
/// with the ID, so the last, always-zero byte is left out), December 2026.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    /// Report ID 0, 90 bytes.
    Long,
    /// Report ID 7, 63 bytes.
    Short,
}

/// Bytes of a [`Frame::Short`] message.
const SHORT_LEN: usize = 63;
/// Where its checksum sits.
const SHORT_CRC: usize = 62;

impl Frame {
    /// HID report ID.
    pub fn report_id(self) -> u8 {
        match self {
            Self::Long => 0,
            Self::Short => 7,
        }
    }

    /// Bytes on the wire, the report ID included.
    pub fn wire_len(self) -> usize {
        match self {
            Self::Long => LEN + 1,
            Self::Short => SHORT_LEN + 1,
        }
    }

    /// Argument bytes a message can carry.
    pub fn max_args(self) -> usize {
        match self {
            Self::Long => ARGS,
            Self::Short => SHORT_CRC - ARG0,
        }
    }

    /// The bytes to send: report ID, then the message. `None` when the
    /// request uses more argument bytes than this frame carries.
    pub fn encode(self, r: &Report) -> Option<Vec<u8>> {
        if usize::from(r.size()) > self.max_args() {
            return None;
        }
        Some(match self {
            Self::Long => std::iter::once(0).chain(r.0).collect(),
            Self::Short => {
                let mut b = vec![0u8; SHORT_LEN + 1];
                b[0] = self.report_id();
                b[1..=SHORT_CRC].copy_from_slice(&r.0[..SHORT_CRC]);
                b[1 + SHORT_CRC] = b[1..=SHORT_CRC].iter().fold(0, |a, x| a ^ x);
                b
            }
        })
    }

    /// The message in `wire` (report ID first), as a [`Report`].
    pub fn decode(self, wire: &[u8]) -> Report {
        let mut r = [0u8; LEN];
        let n = match self {
            Self::Long => LEN,
            Self::Short => SHORT_CRC,
        };
        let body = wire.get(1..).unwrap_or_default();
        let n = n.min(body.len());
        r[..n].copy_from_slice(&body[..n]);
        Report(r)
    }
}

/// One request or answer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Report(pub [u8; LEN]);

impl Report {
    /// A request for `class`/`id` that uses `size` argument bytes (all 0).
    pub fn new(class: u8, id: u8, size: u8) -> Self {
        let mut b = [0u8; LEN];
        b[SIZE] = size;
        b[CLASS] = class;
        b[ID] = id;
        Self(b)
    }

    /// The same request with `args` at the start of the arguments.
    ///
    /// # Panics
    ///
    /// When `args` is longer than [`ARGS`] (a bug in the caller).
    #[must_use]
    pub fn with_args(mut self, args: &[u8]) -> Self {
        assert!(args.len() <= ARGS, "too many arguments");
        self.0[ARG0..ARG0 + args.len()].copy_from_slice(args);
        self
    }

    /// The same request with transaction ID `tid` and its checksum set:
    /// ready to send.
    #[must_use]
    pub fn sealed(mut self, tid: u8) -> Self {
        self.0[TRANSACTION] = tid;
        self.0[CRC] = self.checksum();
        self
    }

    /// XOR of bytes 2..=87.
    pub fn checksum(&self) -> u8 {
        self.0[2..CRC].iter().fold(0, |a, b| a ^ b)
    }

    /// The checksum byte as sent or received.
    pub fn crc(&self) -> u8 {
        self.0[CRC]
    }

    /// Result of an answer.
    pub fn status(&self) -> Status {
        self.0[STATUS].into()
    }

    /// Transaction ID.
    pub fn transaction(&self) -> u8 {
        self.0[TRANSACTION]
    }

    /// Command class.
    pub fn class(&self) -> u8 {
        self.0[CLASS]
    }

    /// Command ID.
    pub fn id(&self) -> u8 {
        self.0[ID]
    }

    /// Number of argument bytes in use.
    pub fn size(&self) -> u8 {
        self.0[SIZE]
    }

    /// The 80 argument bytes.
    pub fn args(&self) -> &[u8] {
        &self.0[ARG0..CRC]
    }

    /// Whether this answer belongs to `request` (same class and command).
    ///
    /// Another program (Razer Synapse) can talk to the same interface, and
    /// then the device hands back *its* answers; those must be ignored.
    pub fn answers(&self, request: &Report) -> bool {
        self.class() == request.class() && self.id() == request.id()
    }
}

impl fmt::Debug for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// Header in words, then the used argument bytes in hex.
impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "class {:02X} cmd {:02X} tid {:02X} size {:02X} crc {:02X} args",
            self.class(),
            self.id(),
            self.transaction(),
            self.size(),
            self.crc()
        )?;
        let used = usize::from(self.size()).min(ARGS);
        for b in &self.args()[..used] {
            write!(f, " {b:02X}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An answer captured from a `DeathAdder` V3 Pro (firmware 1.01): the
    /// device's own checksum matches bytes 2..=87.
    #[test]
    fn checksum_matches_a_real_answer() {
        let r = Report::new(0x00, 0x81, 0x02).with_args(&[0x01, 0x01]);
        let mut answer = r.sealed(0x1F);
        answer.0[0] = 0x02;
        assert_eq!(answer.crc(), 0x83);
        assert_eq!(answer.checksum(), 0x83);
        assert_eq!(answer.status(), Status::Ok);
    }

    #[test]
    fn seal_sets_tid_and_crc() {
        let r = Report::new(0x0F, 0x04, 0x03)
            .with_args(&[0x01, 0x05, 0xFF])
            .sealed(0x1F);
        assert_eq!(r.0[..9], [0, 0x1F, 0, 0, 0, 0x03, 0x0F, 0x04, 0x01]);
        assert_eq!(r.crc(), 0x03 ^ 0x0F ^ 0x04 ^ 0x01 ^ 0x05 ^ 0xFF);
    }

    #[test]
    fn short_frame_for_the_seiren() {
        let r = Report::new(0x08, 0x97, 0x02).with_args(&[1]).sealed(0x1F);
        let w = Frame::Short.encode(&r).unwrap();
        assert_eq!(w.len(), 64);
        assert_eq!(w[..10], [7, 0, 0x1F, 0, 0, 0, 2, 0x08, 0x97, 1]);
        // XOR of bytes 0..=61 of the message: tid, size, class, cmd, arg.
        assert_eq!(w[63], 0x1F ^ 2 ^ 0x08 ^ 0x97 ^ 1);
        let back = Frame::Short.decode(&w);
        assert_eq!((back.class(), back.id(), back.args()[0]), (0x08, 0x97, 1));
        let big = Report::new(0x02, 0x19, 0x50);
        assert!(Frame::Short.encode(&big).is_none());
        assert_eq!(Frame::Long.encode(&big).unwrap().len(), 91);
    }

    #[test]
    fn foreign_answers_are_not_ours() {
        let ours = Report::new(0x00, 0x81, 0x02);
        let synapse_frame = Report::new(0x0F, 0x03, 0x47);
        assert!(!synapse_frame.answers(&ours));
        assert!(ours.answers(&ours));
    }
}
