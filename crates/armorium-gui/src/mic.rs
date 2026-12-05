//! The Microphone tab: the voice chain of the selected device (settings in
//! the engine's file, `%ProgramData%\Armorium\eq\<device>-mic.txt`, shared
//! with `armorium mic`), and Windows' side of the microphone — level, mute,
//! a live input meter and the engine on the microphone.
//!
//! The meter only runs while the tab is open and the window isn't
//! minimised; it redraws one small bar.

use crate::endpoint::{self as sys, ENGINE_BUSY, ENGINE_OFF, ENGINE_ON, ENGINE_UNAVAILABLE};
use crate::ui::AppWindow;
use crate::{minimized, save_failed, App, DEVICES, TAB_MIC};
use armorium_voice::VoiceState;
use slint::{ComponentHandle, Timer, TimerMode};
use std::{cell::RefCell, rc::Rc, time::Duration};

/// Settings id of the selected device.
fn device_id(ui: &AppWindow) -> &'static str {
    DEVICES[ui.get_device() as usize].id
}

/// The selected device's voice chain settings.
fn selected(ui: &AppWindow) -> VoiceState {
    armorium_engine::read_voice_settings(device_id(ui)).unwrap_or_default()
}

/// Puts the selected device's voice chain on the tab.
pub fn show(ui: &AppWindow) {
    let v = selected(ui);
    ui.set_mic_on(v.on);
    ui.set_mic_preset(v.preset());
    ui.set_mic_denoise(f32::from(v.denoise));
    ui.set_mic_gate(v.gate);
    ui.set_mic_gate_db(v.gate_db);
    ui.set_mic_low_cut(v.low_cut);
    ui.set_mic_clarity(v.clarity);
    ui.set_mic_compressor(f32::from(v.compressor));
    ui.set_mic_gain(v.gain);
}

/// What the tab keeps between timer ticks.
#[derive(Default)]
struct Live {
    /// The tab was open on the last tick.
    open: bool,
    /// Windows' id of the selected device's microphone.
    input: Option<String>,
    meter: Option<sys::Meter>,
    /// Ticks until the next try to start the meter.
    retry: u32,
}

/// Wires the tab's callbacks and starts its timer.
pub fn wire(ui: &AppWindow, app: &Rc<App>, timer: &Timer) {
    show(ui);
    let live = Rc::new(RefCell::new(Live::default()));

    let edit = {
        let (weak, app) = (ui.as_weak(), app.clone());
        Rc::new(move |f: &dyn Fn(&mut VoiceState)| {
            let Some(ui) = weak.upgrade() else { return };
            let mut v = selected(&ui);
            f(&mut v);
            if let Err(e) = armorium_engine::write_voice_settings(device_id(&ui), &v) {
                save_failed(&ui, &app, &e.to_string());
            }
            show(&ui);
            crate::profiles::changed(&ui);
        })
    };
    ui.on_mic_toggled({
        let edit = edit.clone();
        move |on| edit(&|v| v.on = on)
    });
    ui.on_mic_preset_picked({
        let edit = edit.clone();
        move |i| edit(&|v| v.apply_preset(i as usize))
    });
    ui.on_mic_changed(move |field, x| {
        edit(&|v| match field {
            0 => v.set_denoise(x.round() as i32),
            1 => v.gate = x != 0.0,
            2 => v.set_gate_db(x),
            3 => v.low_cut = x != 0.0,
            4 => v.set_clarity(x),
            5 => v.set_compressor(x.round() as i32),
            6 => v.set_gain(x),
            _ => {}
        })
    });

    ui.on_mic_level_changed({
        let (weak, live) = (ui.as_weak(), live.clone());
        move |level| {
            let Some(ui) = weak.upgrade() else { return };
            if let Some(id) = live.borrow().input.as_deref() {
                if sys::set_level(id, level).is_ok() {
                    ui.set_mic_level(level);
                }
            }
        }
    });
    ui.on_mic_mute_toggled({
        let (weak, live) = (ui.as_weak(), live.clone());
        move |mute| {
            let Some(ui) = weak.upgrade() else { return };
            if let Some(id) = live.borrow().input.as_deref() {
                if sys::set_mute(id, mute).is_err() {
                    ui.set_mic_mute(!mute);
                }
            }
        }
    });

    let engine = {
        let (weak, live) = (ui.as_weak(), live.clone());
        Rc::new(move |install: bool| {
            let Some(ui) = weak.upgrade() else { return };
            let Some(id) = live.borrow().input.clone() else {
                return;
            };
            ui.set_mic_engine(ENGINE_BUSY);
            // The meter holds the microphone open: let it go first.
            live.borrow_mut().meter = None;
            sys::switch_engine(&ui, id, device_id(&ui), install, |ui| {
                refresh(ui, None);
            });
        })
    };
    ui.on_mic_install({
        let engine = engine.clone();
        move || engine(true)
    });
    ui.on_mic_remove(move || engine(false));

    // 15 ticks a second while the tab is open: the input meter, and a
    // fresh look at Windows' side whenever the tab opens.
    timer.start(TimerMode::Repeated, Duration::from_millis(66), {
        let weak = ui.as_weak();
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let open = ui.get_section() == 0 && ui.get_tab() == TAB_MIC && !minimized(&ui);
            let mut l = live.borrow_mut();
            if open && !l.open {
                l.input = refresh(&ui, Some(device_id(&ui)));
                l.retry = 0;
            }
            if !open && l.open {
                l.meter = None;
                ui.set_mic_peak(0.0);
            }
            l.open = open;
            // (Re)start the meter, also after the engine was switched; a
            // microphone that can't be opened is tried again every 2 s.
            if open && l.meter.is_none() && ui.get_mic_engine() != ENGINE_BUSY {
                if l.retry == 0 {
                    l.meter = l.input.as_deref().and_then(|id| sys::Meter::start(id).ok());
                    l.retry = 30;
                } else {
                    l.retry -= 1;
                }
            }
            if let Some(m) = &l.meter {
                let peak = (m.peak() * 50.0).round() / 50.0;
                if (ui.get_mic_peak() - peak).abs() > f32::EPSILON {
                    ui.set_mic_peak(peak);
                }
            }
        }
    });
}

/// Reads Windows' side of the selected device's microphone into the tab
/// and returns its id. `device` limits the search to that device; `None`
/// keeps the selected one.
fn refresh(ui: &AppWindow, device: Option<&str>) -> Option<String> {
    let device = device.unwrap_or_else(|| device_id(ui));
    let pattern = DEVICES
        .iter()
        .find(|d| d.id == device)
        .and_then(|d| d.audio);
    let found = pattern.and_then(|p| sys::find(p, true));
    ui.set_mic_found(found.is_some());
    let Some(id) = found else {
        ui.set_mic_engine(ENGINE_UNAVAILABLE);
        return None;
    };
    if let Some((level, mute)) = sys::level(&id) {
        ui.set_mic_level(level);
        ui.set_mic_mute(mute);
    }
    match sys::engine(&id) {
        Some((on, effect)) => {
            ui.set_mic_engine(if on { ENGINE_ON } else { ENGINE_OFF });
            ui.set_mic_effect(effect);
        }
        None => ui.set_mic_engine(ENGINE_UNAVAILABLE),
    }
    Some(id)
}

/// Whether the microphone whose device name contains `pattern` is muted
/// (`None`: Windows doesn't have it). Any thread (the tray menu).
pub fn muted(pattern: &str) -> Option<bool> {
    let id = sys::find(pattern, true)?;
    sys::level(&id).map(|(_, mute)| mute)
}

/// Mutes or unmutes the selected device's microphone (tray and hotkey)
/// and shows it on the tab. The new state, or `None` without a
/// microphone.
pub fn toggle_mute(ui: &AppWindow) -> Option<bool> {
    let pattern = DEVICES[ui.get_device() as usize].audio?;
    let id = sys::find(pattern, true)?;
    let mute = !sys::level(&id)?.1;
    sys::set_mute(&id, mute).ok()?;
    ui.set_mic_mute(mute);
    Some(mute)
}
