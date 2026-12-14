//! # armorium-razer
//!
//! Razer keyboards and mice in Armorium.
//!
//! Razer devices are configured with one kind of message: a 90-byte HID
//! *feature report* (report ID 0). The host writes a request with
//! `SET_REPORT`, waits, and reads the answer back with `GET_REPORT` from the
//! same interface. The layout, the checksum and the command numbers are
//! facts about the hardware; they were checked against the public
//! documentation of the `OpenRazer` project and measured on real devices. No
//! code or tables were copied: everything here is written for Armorium
//! under its MIT licence.
//!
//! * [`report`] — the 90-byte message, its checksum and status codes.
//! * [`command`] — requests (lighting, DPI, polling rate, battery, sleep,
//!   game mode, macro LED) and readers for the answers.
//! * [`device`] — the devices Armorium knows and their quirks
//!   (transaction ID, interface, wait time, features).
//! * [`link`] — the request/answer exchange, with a dry-run link that only
//!   prints.
//! * [`open`] — finds and opens connected devices (Windows and Linux).

pub mod command;
pub mod device;
pub mod link;
pub mod report;
mod sys;

pub use device::{Feature, Kind, Model, MODELS};
pub use link::{exchange, DryRun, Error, Link};
pub use report::{Report, Status};
pub use sys::{open, Found};
