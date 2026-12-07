//! Armorium outside its window: the tray icon and its menu, start at
//! sign-in, the global hotkeys (mute the microphone, next profile) and the
//! notifications shown while the window is hidden.

use crate::app::{notify, save_settings, toast, App, Toast, DEVICES, STATUS_APP};
use crate::ui::AppWindow;
use crate::window::{close_window, show_window};
use crate::{autostart, hotkey, mic, settings, tray};
use slint::{ComponentHandle, Model};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The tray icon and its menu, hotkeys, closing to the tray and starting
/// with Windows (Settings → Tray and startup).
pub(crate) fn tray_and_startup(ui: &AppWindow, app: &Rc<App>, start_hidden: bool) {
    // The user's own hotkeys, before the tray registers them.
    show_hotkeys(ui, app);
    let weak = ui.as_weak();
    let t = tray::spawn(
        Arc::new(Mutex::new(tray::Shared::default())),
        mic::muted,
        app.settings.borrow().hotkeys,
        // At sign-in the panel may come up after Armorium.
        Duration::from_secs(if start_hidden { 20 } else { 0 }),
        move |e| {
            let _ = weak.upgrade_in_event_loop(move |ui| tray_event(&ui, e));
        },
    );
    ui.set_platform(if cfg!(windows) {
        0
    } else if cfg!(target_os = "linux") {
        1
    } else {
        2
    });
    ui.set_can_tray(t.as_ref().is_some_and(|t| t.has_icon()));
    ui.set_can_hotkeys(t.is_some());
    ui.set_can_autostart(autostart::AVAILABLE);
    *app.tray.borrow_mut() = t;
    sync_tray(ui);
    ui.set_close_to_tray(app.settings.borrow().close_to_tray);
    ui.set_hotkeys(app.settings.borrow().hotkeys);
    wire_closing(ui, app);
    wire_hotkeys(ui, app);
    wire_autostart(ui);
}

/// The window's close button, Alt+F4 and "Close to tray".
fn wire_closing(ui: &AppWindow, app: &Rc<App>) {
    ui.on_close_window({
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            if let Some(ui) = weak.upgrade() {
                close_window(&ui, &app);
            }
        }
    });
    // Alt+F4 and the taskbar's "Close window".
    ui.window().on_close_requested({
        let app = app.clone();
        move || {
            if !to_tray(&app) {
                let _ = slint::quit_event_loop();
            }
            slint::CloseRequestResponse::HideWindow
        }
    });
    ui.on_close_to_tray_changed({
        let (weak, app) = (ui.as_weak(), app.clone());
        move |on| {
            let Some(ui) = weak.upgrade() else { return };
            app.settings.borrow_mut().close_to_tray = on;
            save_settings(&ui, &app);
        }
    });
}

/// Hotkeys on/off, a new key combination, "Reset".
fn wire_hotkeys(ui: &AppWindow, app: &Rc<App>) {
    ui.on_hotkeys_changed({
        let (weak, app) = (ui.as_weak(), app.clone());
        move |on| {
            let Some(ui) = weak.upgrade() else { return };
            if let Some(t) = app.tray.borrow().as_ref() {
                t.hotkeys(on);
            }
            app.settings.borrow_mut().hotkeys = on;
            save_settings(&ui, &app);
        }
    });

    ui.on_hotkey_captured({
        let (weak, app) = (ui.as_weak(), app.clone());
        move |which, text, ctrl, alt, shift, win| {
            let Some(ui) = weak.upgrade() else {
                return false;
            };
            let Some(label) = hotkey::from_key(&text, ctrl, alt, shift, win) else {
                // A modifier on its own: keep listening.
                return false;
            };
            {
                let mut s = app.settings.borrow_mut();
                if which == 1 {
                    s.hotkey_mic = label;
                } else {
                    s.hotkey_profile = label;
                }
            }
            apply_hotkeys(&ui, &app);
            true
        }
    });
    ui.on_hotkeys_reset({
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            {
                let mut s = app.settings.borrow_mut();
                s.hotkey_mic = settings::DEFAULT_HOTKEY_MIC.into();
                s.hotkey_profile = settings::DEFAULT_HOTKEY_PROFILE.into();
            }
            apply_hotkeys(&ui, &app);
        }
    });
}

/// "Start with Windows" (or with the desktop session on Linux).
fn wire_autostart(ui: &AppWindow) {
    // schtasks takes a moment: not on the UI thread.
    if autostart::AVAILABLE {
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let on = autostart::enabled();
            let _ = weak.upgrade_in_event_loop(move |ui| ui.set_autostart(on));
        });
    }
    ui.on_autostart_changed({
        let weak = ui.as_weak();
        move |on| {
            let weak = weak.clone();
            std::thread::spawn(move || {
                let r = autostart::set(on);
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    if let Err(e) = r {
                        ui.set_autostart(!on);
                        if let Some(app) = STATUS_APP.with(|a| a.borrow().clone()) {
                            toast(&ui, &app, Toast::AutostartFailed, &e);
                        }
                    }
                });
            });
        }
    });
}

/// Puts the saved hotkeys in use and on screen.
pub(crate) fn show_hotkeys(ui: &AppWindow, app: &App) {
    let (m, p) = {
        let s = app.settings.borrow();
        hotkey::set(&s.hotkey_mic, &s.hotkey_profile)
    };
    ui.set_hotkey_mic(m.into());
    ui.set_hotkey_profile(p.into());
}

/// After the user picked new keys: register them and save.
pub(crate) fn apply_hotkeys(ui: &AppWindow, app: &App) {
    show_hotkeys(ui, app);
    if app.settings.borrow().hotkeys {
        if let Some(t) = app.tray.borrow().as_ref() {
            t.hotkeys(true);
        }
    }
    save_settings(ui, app);
}

/// Whether the desktop shows Armorium's tray icon.
pub(crate) fn has_icon(app: &App) -> bool {
    app.tray.borrow().as_ref().is_some_and(|t| t.has_icon())
}

/// Whether closing the window only hides it in the tray.
pub(crate) fn to_tray(app: &App) -> bool {
    has_icon(app) && app.settings.borrow().close_to_tray
}

/// Gives the tray menu the selected device's profiles and the window's
/// language.
pub(crate) fn sync_tray(ui: &AppWindow) {
    let Some(app) = STATUS_APP.with(|a| a.borrow().clone()) else {
        return;
    };
    let tray = app.tray.borrow();
    let Some(t) = tray.as_ref() else { return };
    let labels = ui.get_tray_labels().iter().map(|s| s.to_string()).collect();
    let profiles = if ui.get_has_profiles() {
        ui.get_profile_names()
            .iter()
            .map(|s| s.to_string())
            .collect()
    } else {
        Vec::new()
    };
    let (active, mic) = (
        ui.get_profile_active(),
        DEVICES[ui.get_device() as usize].audio,
    );
    t.update(|s| {
        s.labels = labels;
        s.profiles = profiles;
        s.active = active;
        s.mic = mic;
    });
}

/// Does what the tray (menu or hotkey) asked for.
pub(crate) fn tray_event(ui: &AppWindow, e: tray::Event) {
    let Some(app) = STATUS_APP.with(|a| a.borrow().clone()) else {
        return;
    };
    match e {
        tray::Event::Show => show_window(ui, &app),
        tray::Event::Exit => {
            let _ = slint::quit_event_loop();
        }
        tray::Event::Profile(i) => ui.invoke_profile_load(i as i32),
        tray::Event::MuteMic => mute_mic(ui, &app, false),
        tray::Event::HotkeyMuteMic => mute_mic(ui, &app, true),
        tray::Event::HotkeyNextProfile => next_profile(ui, &app),
        tray::Event::HotkeyTaken(keys) => notify(ui, &app, Toast::HotkeyTaken, &keys, true),
        tray::Event::HotkeysUnavailable(why) => {
            notify(ui, &app, Toast::HotkeysUnavailable, &why, true);
        }
    }
}

/// Mutes or unmutes the selected device's microphone.
pub(crate) fn mute_mic(ui: &AppWindow, app: &App, hotkey: bool) {
    let kind = match mic::toggle_mute(ui) {
        Some(true) => Toast::MicMuted,
        Some(false) => Toast::MicOn,
        None => Toast::MicMissing,
    };
    notify(ui, app, kind, "", hotkey);
}

/// Loads the selected device's next profile (after the last, the first).
pub(crate) fn next_profile(ui: &AppWindow, app: &App) {
    let names = ui.get_profile_names();
    let n = if ui.get_has_profiles() {
        names.row_count()
    } else {
        0
    };
    if n == 0 {
        notify(ui, app, Toast::NoProfiles, "", true);
        return;
    }
    let next = (ui.get_profile_active() + 1).max(0) as usize % n;
    ui.invoke_profile_load(next as i32);
    let name = names.row_data(next).unwrap_or_default();
    notify(ui, app, Toast::ProfileLoaded, &name, true);
}
