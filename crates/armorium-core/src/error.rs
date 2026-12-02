//! The one error type used across Armorium.

use std::fmt;

/// Shorthand for `Result<T, armorium_core::Error>`.
pub type Result<T> = std::result::Result<T, Error>;

/// Everything that can go wrong when talking to a device.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The transport (USB, HID, ...) failed. The string is a human-readable
    /// message from the backend.
    Transport(String),
    /// The device answered, but with something we did not expect.
    Protocol(String),
    /// The feature exists in the model but has not been reverse-engineered
    /// or implemented yet. The string says what is missing.
    NotImplemented(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Transport(msg) => write!(f, "transport error: {msg}"),
            Error::Protocol(msg) => write!(f, "protocol error: {msg}"),
            Error::NotImplemented(what) => write!(f, "not implemented yet: {what}"),
        }
    }
}

impl std::error::Error for Error {}
