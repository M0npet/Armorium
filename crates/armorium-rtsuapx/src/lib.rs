//! # armorium-rtsuapx
//!
//! Windows back end that sends USB control requests through **RtsUapx**,
//! Realtek's filter driver for its USB audio bridges.
//!
//! On Windows, `usbaudio.sys` owns USB audio devices and gives applications
//! no way to send vendor or class control requests. Realtek's software
//! solves that with RtsUapx, a kernel driver **signed by Microsoft**, so it
//! loads with Secure Boot on and needs no test-signing. Armorium does not
//! ship the driver: it uses the copy already installed on the machine (ASUS
//! Armoury Crate installs it as the `RtsUapx` service).
//!
//! * [`wire`] — the driver's IOCTL interface, as plain byte layouts. Pure
//!   and testable on every OS.
//! * `RtsUapx` (Windows only) — an [`armorium_core::Transport`] over it.
//!   Needs Administrator rights: `\\.\RtsUapx` only admits SYSTEM and
//!   Administrators.

pub mod wire;

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::RtsUapx;
