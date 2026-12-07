//! Armorium's sound engine for Windows.
//!
//! Windows runs every sound for an output through a chain of *audio
//! processing objects* (APOs) inside `audiodg.exe`. This DLL is one: the
//! installer in the app puts its CLSID in the effect slot of one output
//! (the headset), and from then on all the sound that goes to that output
//! passes through [`armorium_eq::Processor`] and the effects. A second
//! class of the same DLL does the same for a microphone with the voice
//! chain of `armorium-voice`.
//!
//! The app talks to the engine through a text file: the installer stores
//! its path in the output's effect properties (see
//! [`armorium_eq::engine`]); the engine watches the file and picks up
//! changes within a fraction of a second, without touching the audio
//! thread with I/O.
//!
//! Everything here is Windows-only; on other systems the crate is empty.

#[cfg(windows)]
#[allow(unsafe_code)]
mod aggregate;
#[cfg(windows)]
#[allow(unsafe_code)]
mod apo;
#[cfg(windows)]
mod trace;
