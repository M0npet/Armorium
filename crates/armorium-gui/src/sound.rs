//! The Sound tab: the equaliser of the selected device, the effects after
//! it, the output volume, the engine on the output and the output's sample
//! rate / bit depth. Effects are stored in the engine's settings file
//! (second line, shared with `armorium sound`).

use crate::app::{
    minimized, save_failed, save_settings, toast, App, Toast, DEVICES, STATUS_APP, TAB_EQUALIZER,
};
use crate::endpoint::{self as sys, ENGINE_BUSY, ENGINE_OFF, ENGINE_ON, ENGINE_UNAVAILABLE};
use crate::eq::{self, EqState};
use crate::ui::AppWindow;
use crate::{mic, profiles};
use armorium_engine::OutFormat;
use armorium_eq::SoundState;
use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};
use std::{cell::RefCell, rc::Rc, time::Duration};

fn device_id(ui: &AppWindow) -> &'static str {
    DEVICES[ui.get_device() as usize].id
}

fn selected(ui: &AppWindow) -> SoundState {
    armorium_engine::read_sound(device_id(ui)).unwrap_or_default()
}

/// Puts the selected device's effects on the tab.
pub fn show(ui: &AppWindow) {
    let s = selected(ui);
    ui.set_fx_bass(s.bass);
    ui.set_fx_clarity(s.clarity);
    ui.set_fx_compressor(f32::from(s.compressor));
    ui.set_fx_surround(s.surround);
    ui.set_fx_reverb(i32::from(s.reverb));
    let model = ui.get_fx_channels();
    if model.row_count() == s.channels.len() {
        for (i, g) in s.channels.iter().enumerate() {
            model.set_row_data(i, *g);
        }
    } else {
        ui.set_fx_channels(ModelRc::new(VecModel::from(s.channels.to_vec())));
    }
}

thread_local! {
    /// The formats in the list after "Driver default".
    static FORMATS: RefCell<Vec<OutFormat>> = const { RefCell::new(Vec::new()) };
}

/// "24 bit, 48000 Hz" in the window's language.
fn format_label(ui: &AppWindow, f: OutFormat) -> slint::SharedString {
    format!("{} {}, {} Hz", f.bits, ui.get_bit_word(), f.rate).into()
}

/// Reads the formats of output `id` in the background and puts them in
/// the list (empty list: the row hides).
fn load_formats(ui: &AppWindow, id: String) {
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let found = sys::formats(&id);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let (list, now) = found.unwrap_or_default();
            let mut names = Vec::with_capacity(list.len() + 1);
            if !list.is_empty() {
                names.push(ui.get_format_default_label());
                names.extend(list.iter().map(|&f| format_label(&ui, f)));
            }
            let index = now
                .and_then(|n| list.iter().position(|&f| f == n))
                .map_or(-1, |i| i as i32 + 1);
            FORMATS.with(|f| *f.borrow_mut() = list);
            ui.set_out_formats(ModelRc::new(VecModel::from(names)));
            ui.set_out_format(index);
            ui.set_out_format_busy(false);
        });
    });
}

/// Windows' id of the selected device's output, found when the tab opens.
#[derive(Default)]
struct Live {
    open: bool,
    output: Option<String>,
    /// The output's channel meters while the tab is open.
    meters: Option<Meters>,
}

/// How often the channel meters are read while the tab is open.
const METER_TICK: Duration = Duration::from_millis(50);
/// Quietest level the meters show, dBFS (the bottom of the bar).
const METER_FLOOR_DB: f32 = -60.0;
/// How far a bar may fall per tick (full height in about a second).
const METER_FALL: f32 = 0.05;

/// The output's per-channel meter and the timer that reads it.
struct Meters {
    _timer: Timer,
}

/// A peak (0..1 linear) on the bar's scale: 0 at [`METER_FLOOR_DB`], 1 at
/// 0 dBFS.
fn meter_level(peak: f32) -> f32 {
    if peak <= 0.0 {
        return 0.0;
    }
    let db = 20.0 * peak.log10();
    ((db - METER_FLOOR_DB) / -METER_FLOOR_DB).clamp(0.0, 1.0)
}

/// Starts reading the channel meters of output `id` onto the tab; `None`
/// when the output has no meter.
fn start_meters(ui: &AppWindow, id: &str) -> Option<Meters> {
    let mut meter = sys::OutputMeter::open(id).ok()?;
    let shown = Rc::new(VecModel::<f32>::default());
    ui.set_out_peaks(ModelRc::from(shown.clone()));
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, METER_TICK, move || {
        let peaks = meter.channels();
        if shown.row_count() != peaks.len() {
            shown.set_vec(vec![0.0; peaks.len()]);
        }
        for (i, &p) in peaks.iter().enumerate() {
            let old = shown.row_data(i).unwrap_or(0.0);
            // Rise at once, fall smoothly; steps of 1/50 so a steady
            // level doesn't redraw.
            let new = (meter_level(p).max(old - METER_FALL) * 50.0).round() / 50.0;
            if (new - old).abs() > f32::EPSILON {
                shown.set_row_data(i, new);
            }
        }
    });
    Some(Meters { _timer: timer })
}

/// Wires the effects, volume and engine controls and starts the timer
/// that notices when the tab opens.
pub fn wire(ui: &AppWindow, app: &Rc<App>, timer: &Timer) {
    ui.set_fx_names(ModelRc::new(VecModel::from(
        armorium_eq::sound::CHANNEL_NAMES
            .iter()
            .map(|&n| slint::SharedString::from(n))
            .collect::<Vec<_>>(),
    )));
    show(ui);
    wire_effects(ui, app);
    let live = Rc::new(RefCell::new(Live::default()));
    wire_windows_side(ui, &live);
    start_timer(ui, timer, live);
}

/// The effects and the per-channel gains, written to the engine's
/// settings file.
fn wire_effects(ui: &AppWindow, app: &Rc<App>) {
    let edit = {
        let (weak, app) = (ui.as_weak(), app.clone());
        Rc::new(move |f: &dyn Fn(&mut SoundState)| {
            let Some(ui) = weak.upgrade() else { return };
            let mut s = selected(&ui);
            f(&mut s);
            if let Err(e) = armorium_engine::write_sound(device_id(&ui), &s) {
                save_failed(&ui, &app, &e.to_string());
            }
            show(&ui);
            crate::profiles::changed(&ui);
        })
    };
    ui.on_fx_changed({
        let edit = edit.clone();
        move |field, x| {
            edit(&|s| match field {
                0 => s.set_bass(x),
                1 => s.set_clarity(x),
                2 => s.set_compressor(x.round() as i32),
                3 => s.surround = x != 0.0,
                4 => s.set_reverb(x.round() as i32),
                5 => *s = SoundState::default(),
                _ => {}
            });
        }
    });
    ui.on_fx_channel_changed(move |i, db| edit(&|s| s.set_channel(i as usize, db)));
}

/// What Windows keeps for the output: volume, mute, its format, and
/// whether the sound engine is installed on it.
fn wire_windows_side(ui: &AppWindow, live: &Rc<RefCell<Live>>) {
    ui.on_out_volume_changed({
        let (weak, live) = (ui.as_weak(), live.clone());
        move |level| {
            let Some(ui) = weak.upgrade() else { return };
            if let Some(id) = live.borrow().output.as_deref() {
                if sys::set_level(id, level).is_ok() {
                    ui.set_out_volume(level);
                }
            }
        }
    });
    ui.on_out_mute_toggled({
        let (weak, live) = (ui.as_weak(), live.clone());
        move |mute| {
            let Some(ui) = weak.upgrade() else { return };
            if let Some(id) = live.borrow().output.as_deref() {
                if sys::set_mute(id, mute).is_err() {
                    ui.set_out_mute(!mute);
                }
            }
        }
    });
    let engine = {
        let (weak, live) = (ui.as_weak(), live.clone());
        Rc::new(move |install: bool| {
            let Some(ui) = weak.upgrade() else { return };
            let Some(id) = live.borrow().output.clone() else {
                return;
            };
            ui.set_out_engine(ENGINE_BUSY);
            sys::switch_engine(&ui, id, device_id(&ui), install, |ui| {
                refresh(ui);
            });
        })
    };
    ui.on_out_format_picked({
        let (weak, live) = (ui.as_weak(), live.clone());
        move |i| {
            let Some(ui) = weak.upgrade() else { return };
            let Some(id) = live.borrow().output.clone() else {
                return;
            };
            // 0 = the driver's default, then the list.
            let pick = if i <= 0 {
                None
            } else {
                FORMATS.with(|f| f.borrow().get(i as usize - 1).copied())
            };
            ui.set_out_format_busy(true);
            let weak = ui.as_weak();
            std::thread::spawn(move || {
                let r = sys::set_format(&id, pick);
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    if let Err(e) = r {
                        if let Some(app) = STATUS_APP.with(|a| a.borrow().clone()) {
                            toast(&ui, &app, Toast::FormatFailed, &e);
                        }
                    }
                    load_formats(&ui, id);
                });
            });
        }
    });
    ui.on_out_install({
        let engine = engine.clone();
        move || engine(true)
    });
    ui.on_out_remove(move || engine(false));
}

/// Four ticks a second, only to notice the tab opening: then Windows'
/// side is read again and the channel meters run until it closes.
fn start_timer(ui: &AppWindow, timer: &Timer, live: Rc<RefCell<Live>>) {
    timer.start(TimerMode::Repeated, Duration::from_millis(250), {
        let weak = ui.as_weak();
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let open = ui.get_section() == 0 && ui.get_tab() == TAB_EQUALIZER && !minimized(&ui);
            let mut l = live.borrow_mut();
            if open && !l.open {
                l.output = refresh(&ui);
                match l.output.clone() {
                    Some(id) => {
                        l.meters = start_meters(&ui, &id);
                        load_formats(&ui, id);
                    }
                    None => ui.set_out_formats(ModelRc::default()),
                }
            }
            if !open && l.open {
                l.meters = None;
                ui.set_out_peaks(ModelRc::default());
            }
            l.open = open;
        }
    });
}

/// Reads Windows' side of the selected device's output into the tab and
/// returns its id.
fn refresh(ui: &AppWindow) -> Option<String> {
    let device = device_id(ui);
    let pattern = DEVICES
        .iter()
        .find(|d| d.id == device)
        .and_then(|d| d.audio);
    let found = pattern.and_then(|p| sys::find(p, false));
    ui.set_out_found(found.is_some());
    let Some(id) = found else {
        ui.set_out_engine(ENGINE_UNAVAILABLE);
        return None;
    };
    if let Some((level, mute)) = sys::level(&id) {
        ui.set_out_volume(level);
        ui.set_out_mute(mute);
    }
    match sys::engine(&id) {
        Some((on, effect)) => {
            ui.set_out_engine(if on { ENGINE_ON } else { ENGINE_OFF });
            ui.set_out_effect(effect);
        }
        None => ui.set_out_engine(ENGINE_UNAVAILABLE),
    }
    Some(id)
}

/// The equaliser of the selected device: what the sound engine reads
/// (shared with `armorium eq`), or what older versions kept in the app's
/// settings.
pub(crate) fn selected_eq(ui: &AppWindow, app: &App) -> EqState {
    let id = DEVICES[ui.get_device() as usize].id;
    armorium_engine::read_settings(id).unwrap_or_else(|| {
        app.settings
            .borrow()
            .eq
            .get(id)
            .cloned()
            .unwrap_or_default()
    })
}

/// Shows the selected device's live sound settings on the Sound and
/// Microphone tabs (after picking a device or loading a profile).
pub(crate) fn show_audio(ui: &AppWindow, app: &App) {
    show_eq(ui, app);
    mic::show(ui);
    mic::show_monitor(ui, app);
    show(ui);
}

pub(crate) fn show_eq(ui: &AppWindow, app: &App) {
    let e = selected_eq(ui, app);
    for (i, g) in e.gains.iter().enumerate() {
        app.eq_gains.set_row_data(i, *g);
    }
    ui.set_eq_on(e.on);
    ui.set_eq_preamp(e.preamp);
    ui.set_eq_preset(e.preset());
    ui.set_eq_curve(eq::curve(&e.gains).into());
}

/// Edits on the Equalizer tab: change the selected device's equaliser,
/// show it and save it.
pub(crate) fn equalizer(ui: &AppWindow, app: &Rc<App>) {
    let edit = {
        let (weak, app) = (ui.as_weak(), app.clone());
        Rc::new(move |f: &dyn Fn(&mut EqState)| {
            let Some(ui) = weak.upgrade() else { return };
            let mut e = selected_eq(&ui, &app);
            f(&mut e);
            let id = DEVICES[ui.get_device() as usize].id;
            if let Err(err) = armorium_engine::write_settings(id, &e) {
                save_failed(&ui, &app, &err.to_string());
            }
            app.settings.borrow_mut().eq.insert(id.to_string(), e);
            show_eq(&ui, &app);
            profiles::changed(&ui);
            save_settings(&ui, &app);
        })
    };
    ui.on_eq_band_changed({
        let edit = edit.clone();
        move |i, db| edit(&|e| e.set_band(i as usize, db))
    });
    ui.on_eq_preset_picked({
        let edit = edit.clone();
        move |i| edit(&|e| e.apply_preset(i as usize))
    });
    ui.on_eq_toggled({
        let edit = edit.clone();
        move |on| edit(&|e| e.on = on)
    });
    ui.on_eq_preamp_changed(move |db| edit(&|e| e.set_preamp(db)));
}

#[cfg(test)]
mod tests {
    use super::meter_level;

    #[test]
    fn meter_scale() {
        assert!(meter_level(0.0).abs() < f32::EPSILON);
        assert!((meter_level(1.0) - 1.0).abs() < 1e-6);
        // -30 dBFS is half way up, -60 dBFS and below the bottom.
        assert!((meter_level(10f32.powf(-1.5)) - 0.5).abs() < 1e-4);
        assert!(meter_level(1e-4).abs() < f32::EPSILON);
    }
}
