//! Settings → Updates: the version, "Check now", "Update now" and the
//! daily automatic check. Talking to GitHub, downloading and checking the
//! installer is [`crate::release`].

#[cfg(windows)]
use crate::app::toast;
use crate::app::{notify, save_settings, App, Toast, STATUS_APP};
use crate::release;
use crate::ui::AppWindow;
use slint::{ComponentHandle, Timer, TimerMode};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

/// Update states in the window (`update-state`).
pub(crate) const UPDATE_LATEST: i32 = 2;
pub(crate) const UPDATE_AVAILABLE: i32 = 3;
pub(crate) const UPDATE_FAILED: i32 = 5;

/// Settings → Updates: looking for a new version (by hand, or once a day)
/// and, on Windows, installing it.
pub(crate) fn updates(ui: &AppWindow, app: &Rc<App>) {
    ui.set_can_self_update(cfg!(windows));
    ui.set_update_auto(app.settings.borrow().update_auto);
    ui.on_update_check({
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            if let Some(ui) = weak.upgrade() {
                check_for_update(&ui, &app, false);
            }
        }
    });
    ui.on_update_auto_changed({
        let (weak, app) = (ui.as_weak(), app.clone());
        move |on| {
            let Some(ui) = weak.upgrade() else { return };
            app.settings.borrow_mut().update_auto = on;
            save_settings(&ui, &app);
        }
    });
    ui.on_update_page({
        let app = app.clone();
        move || {
            let page = app
                .release
                .borrow()
                .as_ref()
                .map(|r| r.page.clone())
                .filter(|p| !p.is_empty())
                .unwrap_or_else(release::releases_page);
            release::open_page(&page);
        }
    });
    ui.on_update_install({
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            if let Some(ui) = weak.upgrade() {
                install_update(&ui, &app);
            }
        }
    });
    // Once a day, a while after start (not while signing in).
    let auto = Timer::default();
    auto.start(TimerMode::Repeated, Duration::from_secs(3600), {
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            if let Some(ui) = weak.upgrade() {
                auto_check(&ui, &app);
            }
        }
    });
    Timer::single_shot(Duration::from_secs(30), {
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            if let Some(ui) = weak.upgrade() {
                auto_check(&ui, &app);
            }
        }
    });
    // The repeated timer lives as long as the window.
    UPDATE_TIMER.with(|t| *t.borrow_mut() = Some(auto));
}

thread_local! {
    /// The once-a-day update timer (kept alive here).
    pub(crate) static UPDATE_TIMER: RefCell<Option<Timer>> = const { RefCell::new(None) };
}

pub(crate) fn auto_check(ui: &AppWindow, app: &Rc<App>) {
    let s = app.settings.borrow();
    if app.demo || !s.update_auto || !release::due(s.update_last, release::now()) {
        return;
    }
    drop(s);
    check_for_update(ui, app, true);
}

/// Asks GitHub (not on the UI thread). `quiet`: an automatic check, which
/// only speaks up when there is something new.
pub(crate) fn check_for_update(ui: &AppWindow, app: &Rc<App>, quiet: bool) {
    if !quiet {
        ui.set_update_state(1);
    }
    app.settings.borrow_mut().update_last = release::now();
    save_settings(ui, app);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = release::check();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let Some(app) = STATUS_APP.with(|a| a.borrow().clone()) else {
                return;
            };
            match result {
                Ok(Some(r)) => {
                    ui.set_update_version(r.version.clone().into());
                    ui.set_update_state(UPDATE_AVAILABLE);
                    notify(&ui, &app, Toast::UpdateAvailable, &r.version, true);
                    *app.release.borrow_mut() = Some(r);
                }
                Ok(None) => ui.set_update_state(UPDATE_LATEST),
                Err(e) if !quiet => {
                    ui.set_update_error(e.into());
                    ui.set_update_state(UPDATE_FAILED);
                }
                Err(_) => {}
            }
        });
    });
}

/// Downloads the new installer, checks it and starts it; Armorium then
/// quits so the installer can replace it.
#[cfg(windows)]
pub(crate) fn install_update(ui: &AppWindow, _app: &App) {
    let Some(app) = STATUS_APP.with(|a| a.borrow().clone()) else {
        return;
    };
    let Some(release) = app.release.borrow().clone() else {
        return;
    };
    ui.set_update_progress(0.0);
    ui.set_update_state(4);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let mut shown = -1i64;
        let result = release::download(&release, |done, total| {
            let pct = (done * 100).checked_div(total).unwrap_or(0) as i64;
            if pct != shown {
                shown = pct;
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    ui.set_update_progress(pct as f32 / 100.0);
                });
            }
        })
        .and_then(|path| release::run_installer(&path));
        let _ = weak.upgrade_in_event_loop(move |ui| match result {
            Ok(()) => {
                ui.set_update_state(6);
                // The installer waits for this Armorium to end.
                Timer::single_shot(Duration::from_millis(800), || {
                    let _ = slint::quit_event_loop();
                });
            }
            Err(e) => {
                ui.set_update_error(e.clone().into());
                ui.set_update_state(UPDATE_FAILED);
                if let Some(app) = STATUS_APP.with(|a| a.borrow().clone()) {
                    toast(&ui, &app, Toast::UpdateFailed, &e);
                }
            }
        });
    });
}

/// Elsewhere the release page offers the new version.
#[cfg(not(windows))]
pub(crate) fn install_update(_ui: &AppWindow, app: &App) {
    if let Some(r) = app.release.borrow().as_ref() {
        release::open_page(&r.page);
    }
}
