//! The headset as the window sees it: opening it for the device thread,
//! what the other threads tell the window, the state shown next to the
//! device's name, and starting again as Administrator.

use std::sync::mpsc::Sender;

use armorium_core::Result;
#[cfg(windows)]
use armorium_devices::rog_theta71;
use armorium_devices::rog_theta71::ThetaLighting;
use armorium_ui::{Color, Waker};

use crate::power;
use crate::widgets::palette as p;
use crate::worker::{self, Status};

/// Argument a restarted Armorium gets: the old one may still hold the
/// headset for a moment, so opening it is retried.
pub const RESTARTED: &str = "--restarted";

/// What the other threads tell the window (each sender wakes it up).
pub enum Msg {
    /// From the device thread.
    Status(Status),
    /// The screen, the session or the PC went away or came back.
    Power(power::Event),
    /// Whether Windows started the copy that runs as Administrator.
    Restarted(bool),
    /// The sound engine was switched on (`install`) or off on the output
    /// (the microphone when `capture`), or why not.
    Engine {
        capture: bool,
        install: bool,
        result: std::result::Result<(), String>,
    },
    /// An output's formats and the one it has now; `failed` is why the
    /// format asked for wasn't set.
    Formats {
        list: Vec<armorium_engine::OutFormat>,
        now: Option<armorium_engine::OutFormat>,
        failed: Option<String>,
    },
    /// The program whose window is in front now (its full path; empty for
    /// none).
    Front(String),
    /// Something about the driver or the firmware (the Device tab).
    Setup(crate::device_tab::News),
    /// Whether Armorium starts at sign-in, and why switching that failed.
    Autostart { on: bool, error: Option<String> },
    /// The tray's menu or a hotkey asks for something.
    Tray(crate::tray::Event),
    /// Something about a new version of Armorium (Settings).
    Update(crate::settings_page::News),
    /// From the Razer thread.
    Razer(crate::razer::News),
}

/// The headset's connection, as shown next to its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Connecting,
    Connected,
    Lost,
    NotConnected,
    Demo,
}

impl Link {
    /// The English text (the key of its translation).
    pub fn label(self) -> &'static str {
        match self {
            Self::Connecting => "Connecting",
            Self::Connected => "Connected",
            Self::Lost => "Connection lost",
            Self::NotConnected => "Not connected",
            Self::Demo => "Demo: the headset isn't used",
        }
    }

    /// The colour of the dot before it.
    pub fn color(self) -> Color {
        match self {
            Self::Connecting => p::FAINT,
            Self::Connected => p::OK,
            Self::Lost => p::BAD,
            Self::NotConnected => p::WARN,
            Self::Demo => p::DEMO,
        }
    }
}

/// Opens the headset (runs on the device thread).
#[cfg(windows)]
pub fn open(demo: bool, restarted: bool) -> Result<ThetaLighting> {
    // Right after a restart the old Armorium may still hold the headset:
    // try for up to 3 s.
    const RESTART_TRIES: u32 = 6;
    const RESTART_PAUSE: std::time::Duration = std::time::Duration::from_millis(500);
    if demo {
        return Ok(ThetaLighting::new(Box::new(worker::Demo)));
    }
    let tries = if restarted { RESTART_TRIES } else { 1 };
    let mut result = armorium_rtsuapx::RtsUapx::open(rog_theta71::IDS[0]);
    for _ in 1..tries {
        if result.is_ok() {
            break;
        }
        std::thread::sleep(RESTART_PAUSE);
        result = armorium_rtsuapx::RtsUapx::open(rog_theta71::IDS[0]);
    }
    Ok(ThetaLighting::new(Box::new(result?)))
}

/// Opens the headset (runs on the device thread).
#[cfg(not(windows))]
pub fn open(demo: bool, _restarted: bool) -> Result<ThetaLighting> {
    if demo {
        return Ok(ThetaLighting::new(Box::new(worker::Demo)));
    }
    Err(armorium_core::Error::NotImplemented(
        "USB back end for this OS (only Windows so far); try --demo",
    ))
}

/// Whether this Armorium may use the headset: on Windows that takes
/// Administrator rights (RtsUapx).
pub fn is_admin() -> bool {
    #[cfg(windows)]
    return crate::elevate::is_admin();
    #[cfg(not(windows))]
    true
}

/// Starts Armorium again as Administrator and with the headset (without
/// the demo); `true` once Windows started it. Blocks while Windows asks
/// for permission (UAC).
#[cfg(windows)]
pub fn run_elevated() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let args: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| a != crate::DEMO)
        .collect();
    crate::elevate::run_as_admin(
        &exe,
        &crate::elevate::restart_args(&args, RESTARTED, RESTARTED),
    )
}

/// Only Windows needs Administrator rights for the headset.
#[cfg(not(windows))]
pub fn run_elevated() -> bool {
    false
}

/// [`run_elevated`] off the window's thread; the window hears how it
/// went as [`Msg::Restarted`].
pub fn restart_as_admin(tx: &Sender<Msg>, waker: &Waker) {
    let (tx, waker) = (tx.clone(), waker.clone());
    std::thread::spawn(move || {
        let _ = tx.send(Msg::Restarted(run_elevated()));
        waker.wake();
    });
}
