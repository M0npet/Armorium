//! What the whole window shares: the [`App`] state behind every callback,
//! the devices it knows ([`DEVICES`]), the tab and device-state codes the
//! `.slint` side uses, and the toasts (the messages at the bottom right).

use crate::settings::Settings;
use crate::ui::{AppWindow, DeviceEntry};
use crate::{music, release, tray};
use slint::{ComponentHandle, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

/// Tabs a device can have (the `tabs` of [`DeviceEntry`]).
pub(crate) const TAB_LIGHTING: i32 = 0;
pub(crate) const TAB_EQUALIZER: i32 = 1;
pub(crate) const TAB_DEVICE: i32 = 2;
pub(crate) const TAB_MIC: i32 = 3;

/// Messages at the bottom right (`toast-kind` in the window).
#[derive(Clone, Copy)]
pub(crate) enum Toast {
    BadHex = 1,
    Saving = 2,
    Saved = 3,
    SettingsNotSaved = 4,
    // Only Windows has backdrops that can fail.
    #[cfg_attr(not(windows), allow(dead_code))]
    BackdropUnavailable = 5,
    NotConnected = 6,
    NeedsAdmin = 7,
    ConnectionLost = 8,
    // Only Windows restarts as Administrator.
    #[cfg_attr(not(windows), allow(dead_code))]
    NotRestarted = 9,
    EngineOn = 10,
    EngineOff = 11,
    EngineFailed = 12,
    GameProfile = 13,
    GameClosed = 14,
    ProfileNameEmpty = 15,
    ProfileNameTaken = 16,
    ProfilesFull = 17,
    MicMuted = 18,
    MicOn = 19,
    ProfileLoaded = 20,
    HotkeyTaken = 21,
    AutostartFailed = 22,
    MicMissing = 23,
    NoProfiles = 24,
    HotkeysUnavailable = 25,
    DriverInstalled = 26,
    DriverFailed = 27,
    DriverRemoved = 28,
    DriverNotFound = 29,
    DriverNotInFile = 30,
    FirmwareUpdated = 31,
    FirmwareFailed = 32,
    NotAPackage = 33,
    UpdateAvailable = 34,
    // Only Windows installs updates itself.
    #[cfg_attr(not(windows), allow(dead_code))]
    UpdateFailed = 35,
    // Only Windows sets an output's format.
    #[cfg_attr(not(windows), allow(dead_code))]
    FormatFailed = 36,
}

/// Device states in the window (`DeviceEntry.state`).
pub(crate) const STATE_CONNECTED: i32 = 1;
pub(crate) const STATE_LOST: i32 = 2;
pub(crate) const STATE_NOT_CONNECTED: i32 = 3;
pub(crate) const STATE_DEMO: i32 = 4;

/// Why nobody can see the lighting right now.
#[derive(Default)]
pub(crate) struct Away {
    pub(crate) screen_off: bool,
    pub(crate) locked: bool,
    pub(crate) asleep: bool,
    /// What the device thread was last told.
    pub(crate) dark: bool,
}

/// A device the window knows about. Only the ROG Theta 7.1 for now; more
/// devices add an entry here and their tabs.
pub(crate) struct Device {
    /// Stable id, used as the settings key (`eq.<id>`).
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) tabs: &'static [i32],
    /// Part of the name Windows gives the device's audio endpoints (its
    /// output and microphone), if it has any.
    pub(crate) audio: Option<&'static str>,
}

/// The device the Lighting tab drives (the only one with lighting so far).
pub(crate) const LIGHT_DEVICE: &str = "rog-theta-71";

pub(crate) const DEVICES: [Device; 1] = [Device {
    id: "rog-theta-71",
    name: "ROG Theta 7.1",
    tabs: &[TAB_LIGHTING, TAB_EQUALIZER, TAB_MIC, TAB_DEVICE],
    audio: Some("ROG Theta"),
}];

/// What the window shares between its callbacks.
pub(crate) struct App {
    pub(crate) demo: bool,
    pub(crate) settings: RefCell<Settings>,
    pub(crate) devices: Rc<VecModel<DeviceEntry>>,
    pub(crate) eq_gains: Rc<VecModel<f32>>,
    pub(crate) toast_timer: Timer,
    /// Saves the lighting a moment after the last change.
    pub(crate) light_timer: Timer,
    /// Draws the zone colours in the preview (see
    /// [`crate::lighting::start_preview`]).
    pub(crate) preview: Timer,
    pub(crate) away: RefCell<Away>,
    /// The tray icon, while it exists (Windows).
    pub(crate) tray: RefCell<Option<tray::Tray>>,
    /// Listening to the music while the lighting follows it.
    pub(crate) music: RefCell<music::Capture>,
    /// Ids of the outputs in Lighting → Music's list (after "Default").
    pub(crate) music_ids: RefCell<Vec<String>>,
    /// A newer release, once found (Settings → Updates).
    pub(crate) release: RefCell<Option<release::Release>>,
}

/// Whether the window is minimised or hidden in the tray (nothing to draw
/// then).
pub(crate) fn minimized(ui: &AppWindow) -> bool {
    !ui.window().is_visible() || ui.window().is_minimized()
}

thread_local! {
    /// The app state for [`show_status`], which runs on the UI thread.
    pub(crate) static STATUS_APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

/// Shows message `kind` with `arg` and hides it after a while (errors stay
/// longer).
pub(crate) fn toast(ui: &AppWindow, app: &App, kind: Toast, arg: &str) {
    ui.set_toast_kind(kind as i32);
    ui.set_toast_arg(arg.into());
    let secs = match kind {
        Toast::Saving | Toast::FirmwareFailed => 30,
        Toast::Saved | Toast::BadHex => 5,
        _ => 12,
    };
    let weak = ui.as_weak();
    app.toast_timer.start(
        TimerMode::SingleShot,
        Duration::from_secs(secs),
        move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_toast_kind(0);
            }
        },
    );
}

/// Saves the settings, or says why it couldn't.
pub(crate) fn save_settings(ui: &AppWindow, app: &App) {
    if let Err(e) = app.settings.borrow().save() {
        save_failed(ui, app, &e.to_string());
    }
}

/// Says that settings couldn't be saved, and why.
pub(crate) fn save_failed(ui: &AppWindow, app: &App, why: &str) {
    toast(ui, app, Toast::SettingsNotSaved, why);
}

/// A message about something done from the tray or a hotkey: in the window,
/// and next to the tray icon when `outside` and the window is hidden.
pub(crate) fn notify(ui: &AppWindow, app: &App, kind: Toast, arg: &str, outside: bool) {
    toast(ui, app, kind, arg);
    if outside && !ui.window().is_visible() {
        if let Some(t) = app.tray.borrow().as_ref() {
            t.balloon(ui.invoke_toast_text().to_string());
        }
    }
}
