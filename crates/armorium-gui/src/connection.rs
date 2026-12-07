//! The headset connection as the window shows it: opening the device for
//! the worker thread, the state of each device in the sidebar, the
//! Reconnect / Restart as Administrator buttons.

use crate::app::{
    toast, App, Toast, STATE_CONNECTED, STATE_DEMO, STATE_LOST, STATE_NOT_CONNECTED, STATUS_APP,
};
#[cfg(windows)]
use crate::elevate;
use crate::ui::AppWindow;
use crate::worker;
use crate::worker::{Command, Status};
use armorium_core::Result;
#[cfg(windows)]
use armorium_devices::rog_theta71;
use armorium_devices::rog_theta71::ThetaLighting;
use slint::{ComponentHandle, Model};
use std::rc::Rc;
use std::sync::mpsc::Sender;
#[cfg(windows)]
use std::time::Duration;

/// Argument a restarted Armorium gets: the old one may still hold the
/// headset for a moment, so opening it is retried.
pub(crate) const RESTARTED: &str = "--restarted";

/// Reconnect, and restart as Administrator (RtsUapx needs it) or out of
/// the demo.
pub(crate) fn connection(ui: &AppWindow, app: &Rc<App>, tx: &Sender<Command>) {
    ui.on_reconnect({
        let (weak, tx) = (ui.as_weak(), tx.clone());
        move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_toast_kind(0);
            }
            let _ = tx.send(Command::Refresh);
        }
    });
    ui.on_restart_admin({
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            if let Some(ui) = weak.upgrade() {
                restart_as_admin(&ui, &app);
            }
        }
    });
}

/// Starts Armorium again as Administrator and with the headset (without
/// `--demo`); this one closes once Windows has started the new one.
#[cfg(windows)]
pub(crate) fn restart_as_admin(ui: &AppWindow, _app: &App) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let weak = ui.as_weak();
    // Windows asks for permission (UAC) meanwhile: not on the UI thread.
    std::thread::spawn(move || {
        let started = elevate::run_as_admin(&exe, RESTARTED);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if started {
                let _ = slint::quit_event_loop();
            } else if let Some(app) = STATUS_APP.with(|a| a.borrow().clone()) {
                toast(&ui, &app, Toast::NotRestarted, "");
            }
        });
    });
}

/// Only Windows needs Administrator rights for the headset.
#[cfg(not(windows))]
pub(crate) fn restart_as_admin(_ui: &AppWindow, _app: &App) {}

#[cfg(windows)]
pub(crate) fn open(demo: bool, restarted: bool) -> Result<ThetaLighting> {
    if demo {
        return Ok(ThetaLighting::new(Box::new(worker::Demo)));
    }
    // Right after a restart the old Armorium may still hold the headset:
    // try for up to 3 s.
    const RESTART_TRIES: u32 = 6;
    const RESTART_PAUSE: Duration = Duration::from_millis(500);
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

#[cfg(not(windows))]
pub(crate) fn open(demo: bool, _restarted: bool) -> Result<ThetaLighting> {
    if demo {
        return Ok(ThetaLighting::new(Box::new(worker::Demo)));
    }
    Err(armorium_core::Error::NotImplemented(
        "USB back end for this OS (only Windows so far); try --demo",
    ))
}

/// `backend` in the window: 0 demo, 1 RtsUapx, 2 none on this OS.
pub(crate) fn backend(demo: bool) -> i32 {
    if demo {
        0
    } else if cfg!(windows) {
        1
    } else {
        2
    }
}

pub(crate) fn show_status(ui: &AppWindow, status: Status) {
    let Some(app) = STATUS_APP.with(|a| a.borrow().clone()) else {
        return;
    };
    let state = match status {
        Status::Connected if app.demo => STATE_DEMO,
        Status::Connected => {
            ui.set_needs_admin(false);
            STATE_CONNECTED
        }
        Status::Unavailable(e) => {
            // The back end's message may already say what to do.
            let needs_admin = e.contains("denied") || e.contains("os error 5");
            ui.set_needs_admin(needs_admin);
            let kind = if needs_admin && !e.contains("Administrator") {
                Toast::NeedsAdmin
            } else {
                Toast::NotConnected
            };
            toast(ui, &app, kind, &e);
            STATE_NOT_CONNECTED
        }
        Status::Failed(e) => {
            toast(ui, &app, Toast::ConnectionLost, &e);
            STATE_LOST
        }
        Status::Saved => {
            toast(ui, &app, Toast::Saved, "");
            return;
        }
    };
    set_device_state(&app, state);
}

/// The worker drives the Theta, the first device.
pub(crate) fn set_device_state(app: &App, state: i32) {
    if let Some(mut d) = app.devices.row_data(0) {
        d.state = state;
        app.devices.set_row_data(0, d);
    }
}
