//! The Microphone tab: the voice chain of the selected device (settings in
//! the engine's file, `%ProgramData%\Armorium\eq\<device>-mic.txt`, shared
//! with `armorium mic`), and Windows' side of the microphone — level, mute,
//! a live input meter and the engine on the microphone.
//!
//! The meter only runs while the tab is open and the window isn't
//! minimised; it redraws one small bar.

use crate::ui::AppWindow;
use crate::{minimized, save_failed, toast, App, Toast, DEVICES, TAB_MIC};
use armorium_voice::VoiceState;
use slint::{ComponentHandle, Timer, TimerMode};
use std::{cell::RefCell, rc::Rc, time::Duration};

/// `mic-engine` in the window.
const ENGINE_UNAVAILABLE: i32 = 0;
const ENGINE_OFF: i32 = 1;
const ENGINE_ON: i32 = 2;
const ENGINE_BUSY: i32 = 3;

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
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));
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
            // Restarting Windows Audio takes seconds: not on the UI thread.
            // The meter holds the microphone open, so let it go first.
            live.borrow_mut().meter = None;
            let device = device_id(&ui);
            let weak = ui.as_weak();
            let done = move |r: Result<(), String>| {
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    APP.with(|a| {
                        if let Some(app) = a.borrow().as_ref() {
                            match r {
                                Ok(()) if install => toast(&ui, app, Toast::MicOn, ""),
                                Ok(()) => toast(&ui, app, Toast::MicOff, ""),
                                Err(e) => toast(&ui, app, Toast::MicFailed, &e),
                            }
                        }
                    });
                    refresh(&ui, None);
                });
            };
            std::thread::spawn(move || {
                done(if install {
                    sys::install(&id, device)
                } else {
                    sys::remove(&id)
                })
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

thread_local! {
    /// The app, for the engine thread's answer on the UI thread.
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

/// Reads Windows' side of the selected device's microphone into the tab
/// and returns its id. `device` limits the search to that device; `None`
/// keeps the selected one.
fn refresh(ui: &AppWindow, device: Option<&str>) -> Option<String> {
    let device = device.unwrap_or_else(|| device_id(ui));
    let pattern = DEVICES.iter().find(|d| d.id == device).and_then(|d| d.mic);
    let found = pattern.and_then(sys::find);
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

/// Fortemedia's capture effect (ASUS AI noise cancelling), as installed by
/// Armoury Crate.
#[cfg_attr(not(windows), allow(dead_code))]
const FORTEMEDIA: &str = "{8608AE68-1680-4050-BED3-DCFFCC63E217}";

/// `mic-effect` in the window for the effect `clsid` in the slot.
#[cfg_attr(not(windows), allow(dead_code))]
fn effect_kind(clsid: Option<&str>) -> i32 {
    match clsid {
        None | Some("") => 0,
        Some(c) if c.eq_ignore_ascii_case(FORTEMEDIA) => 1,
        Some(_) => 2,
    }
}

#[cfg(windows)]
mod sys {
    use armorium_engine::volume;
    pub use volume::Meter;

    /// The active input whose device name contains `pattern`.
    pub fn find(pattern: &str) -> Option<String> {
        armorium_engine::find_inputs()
            .into_iter()
            .find(|o| o.active && o.device.contains(pattern))
            .map(|o| o.id)
    }

    pub fn level(id: &str) -> Option<(f32, bool)> {
        volume::get(id).ok()
    }

    pub fn set_level(id: &str, level: f32) -> std::io::Result<()> {
        volume::set_level(id, level)
    }

    pub fn set_mute(id: &str, mute: bool) -> std::io::Result<()> {
        volume::set_mute(id, mute)
    }

    /// Engine installed, and what the effect slot holds otherwise.
    pub fn engine(id: &str) -> Option<(bool, i32)> {
        let s = armorium_engine::status(id).ok()?;
        Some((s.installed, super::effect_kind(s.effect.as_deref())))
    }

    pub fn install(id: &str, device: &str) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let dll = exe.with_file_name(armorium_eq::engine::DLL_NAME);
        if !dll.exists() {
            return Err(format!("{} not found", dll.display()));
        }
        armorium_engine::install(id, device, &dll)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub fn remove(id: &str) -> Result<(), String> {
        armorium_engine::remove(id).map_err(|e| e.to_string())
    }
}

#[cfg(not(windows))]
mod sys {
    //! Other systems: no level, mute or engine yet (PipeWire later).

    pub struct Meter;

    impl Meter {
        pub fn start(_: &str) -> std::io::Result<Self> {
            Err(std::io::ErrorKind::Unsupported.into())
        }
        pub fn peak(&self) -> f32 {
            0.0
        }
    }

    pub fn find(_: &str) -> Option<String> {
        None
    }
    pub fn level(_: &str) -> Option<(f32, bool)> {
        None
    }
    pub fn set_level(_: &str, _: f32) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
    pub fn set_mute(_: &str, _: bool) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
    pub fn engine(_: &str) -> Option<(bool, i32)> {
        None
    }
    pub fn install(_: &str, _: &str) -> Result<(), String> {
        Err("Windows only".into())
    }
    pub fn remove(_: &str) -> Result<(), String> {
        Err("Windows only".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_kinds() {
        assert_eq!(effect_kind(None), 0);
        assert_eq!(effect_kind(Some("")), 0);
        assert_eq!(
            effect_kind(Some("{8608ae68-1680-4050-bed3-dcffcc63e217}")),
            1
        );
        assert_eq!(
            effect_kind(Some("{13AB3EBD-137E-4903-9D89-60BE8277FD17}")),
            2
        );
    }
}
