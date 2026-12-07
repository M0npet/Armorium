//! The Lighting tab: reading and showing the [`LightState`], the colour
//! widgets, the live preview of the zones, "Music" mode's output, and
//! turning the lighting off while nobody can see it (screen off, locked,
//! asleep).

use crate::app::{
    minimized, save_settings, toast, App, Toast, DEVICES, LIGHT_DEVICE, TAB_LIGHTING,
};
use crate::model::{LightState, Mode};
use crate::ui::AppWindow;
use crate::worker::Command;
use crate::{model, music, power, profiles, settings};
use armorium_core::{anim, Rgb};
use slint::{Color, ComponentHandle, ModelRc, SharedString, TimerMode, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

/// What the preview timer last put on screen.
#[derive(Default)]
pub(crate) struct Preview {
    pub(crate) tick: u32,
    /// Ticks in a row with nothing new to show.
    pub(crate) quiet: u32,
    pub(crate) zones: Option<(Rgb, Rgb)>,
    pub(crate) halo: Option<(Rgb, Rgb)>,
    pub(crate) accent: Option<Rgb>,
}

/// Turns the lighting off while nobody can see it (the device's Device tab):
/// screen off, PC locked or asleep. The state itself doesn't change, and
/// nothing is stored in the headset for it.
pub(crate) fn away(ui: &AppWindow, app: &Rc<App>, tx: &Sender<Command>) {
    show_device_settings(ui, app);
    // Tell the device thread when the answer to "dark?" changes.
    let decide = {
        let (app, tx) = (app.clone(), tx.clone());
        Rc::new(move || {
            let s = app.settings.borrow().device(LIGHT_DEVICE);
            let mut a = app.away.borrow_mut();
            let dark = (s.off_screen && a.screen_off)
                || (s.off_lock && a.locked)
                || (s.off_sleep && a.asleep);
            if dark != a.dark {
                a.dark = dark;
                let _ = tx.send(Command::Blank(dark));
                drop(a);
                sync_music(&app);
            }
        })
    };
    ui.on_away_changed({
        let (weak, app, decide) = (ui.as_weak(), app.clone(), decide.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            {
                let id = DEVICES[ui.get_device() as usize].id;
                let mut all = app.settings.borrow_mut();
                let s = all.device_mut(id);
                s.off_screen = ui.get_off_screen();
                s.off_lock = ui.get_off_lock();
                s.off_sleep = ui.get_off_sleep();
            }
            save_settings(&ui, &app);
            decide();
        }
    });
    let weak = ui.as_weak();
    power::watch(move |event| {
        let _ = weak.upgrade_in_event_loop(move |_| {
            AWAY.with(|f| {
                if let Some(f) = f.borrow().as_ref() {
                    f(event);
                }
            });
        });
    });
    let (app, tx) = (app.clone(), tx.clone());
    AWAY.with(|f| {
        *f.borrow_mut() = Some(Box::new(move |event| {
            {
                let mut a = app.away.borrow_mut();
                match event {
                    power::Event::ScreenOff => a.screen_off = true,
                    power::Event::ScreenOn => a.screen_off = false,
                    power::Event::Locked => a.locked = true,
                    power::Event::Unlocked => a.locked = false,
                    power::Event::Sleep => a.asleep = true,
                    power::Event::Wake => a.asleep = false,
                }
            }
            decide();
            if event == power::Event::Wake {
                // The headset may have reset (or come back on USB) while
                // the PC slept: the device thread shows the lighting at
                // once and reopens the headset if needed.
                let _ = tx.send(Command::Wake);
            }
        }));
    });
}

/// Listens to the music only while the lighting follows it and can be
/// seen.
pub(crate) fn sync_music(app: &App) {
    let s = app
        .settings
        .borrow()
        .device(LIGHT_DEVICE)
        .light
        .unwrap_or_default();
    let on = s.is_music() && !app.away.borrow().dark;
    app.music.borrow_mut().set(on, s.speed);
}

/// Shows the selected device's own settings (its Device tab).
pub(crate) fn show_device_settings(ui: &AppWindow, app: &App) {
    let s = app
        .settings
        .borrow()
        .device(DEVICES[ui.get_device() as usize].id);
    ui.set_correction(s.correction);
    ui.set_off_screen(s.off_screen);
    ui.set_off_lock(s.off_lock);
    ui.set_off_sleep(s.off_sleep);
}

/// Handles a [`power::Event`] on the UI thread.
pub(crate) type AwayHandler = Box<dyn Fn(power::Event)>;

thread_local! {
    /// The handler set up by [`away`].
    pub(crate) static AWAY: RefCell<Option<AwayHandler>> = const { RefCell::new(None) };
}

/// Lighting → Music: which output it listens to.
pub(crate) fn music_output(ui: &AppWindow, app: &Rc<App>) {
    show_music_outputs(ui, app);
    ui.on_music_outputs_refresh({
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            if let Some(ui) = weak.upgrade() {
                show_music_outputs(&ui, &app);
            }
        }
    });
    ui.on_music_output_picked({
        let (weak, app) = (ui.as_weak(), app.clone());
        move |i| {
            let Some(ui) = weak.upgrade() else { return };
            let id = usize::try_from(i - 1)
                .ok()
                .and_then(|i| app.music_ids.borrow().get(i).cloned())
                .unwrap_or_default();
            app.music.borrow().set_output(&id);
            app.settings.borrow_mut().music_output = id;
            save_settings(&ui, &app);
        }
    });
}

/// Fills Lighting → Music's list of outputs (the default one first).
pub(crate) fn show_music_outputs(ui: &AppWindow, app: &App) {
    let outputs = music::outputs();
    let wanted = app.settings.borrow().music_output.clone();
    let mut names = vec![ui.get_default_output_label()];
    names.extend(outputs.iter().map(|(_, n)| SharedString::from(n.as_str())));
    let index = outputs
        .iter()
        .position(|(id, _)| *id == wanted)
        .map_or(0, |i| i + 1);
    *app.music_ids.borrow_mut() = outputs.into_iter().map(|(id, _)| id).collect();
    ui.set_music_outputs(ModelRc::new(VecModel::from(names)));
    ui.set_music_output(index as i32);
}

pub(crate) fn read_state(ui: &AppWindow) -> LightState {
    LightState {
        mode: Mode::from_index(ui.get_mode()),
        primary: rgb(ui.get_primary()),
        secondary: rgb(ui.get_secondary()),
        speed: ui.get_speed(),
        brightness: ui.get_brightness(),
        power: ui.get_power(),
    }
}

pub(crate) fn show_state(ui: &AppWindow, s: &LightState) {
    ui.set_mode(s.mode.index());
    ui.set_primary(color(s.primary));
    ui.set_secondary(color(s.secondary));
    ui.set_speed(s.speed);
    ui.set_brightness(s.brightness);
    ui.set_power(s.power);
    sync_color_widgets(ui, s);
}

/// Hex field and hue bar show the colour being edited.
pub(crate) fn sync_color_widgets(ui: &AppWindow, s: &LightState) {
    let c = if ui.get_slot() == 0 {
        s.primary
    } else {
        s.secondary
    };
    ui.set_hex_text(model::to_hex(c).into());
    if c.r != c.g || c.g != c.b {
        ui.set_hue(model::hue(c));
    }
}

pub(crate) fn set_slot_color(ui: &AppWindow, c: Color) {
    if ui.get_slot() == 0 {
        ui.set_primary(c);
    } else {
        ui.set_secondary(c);
    }
}

pub(crate) fn color(c: Rgb) -> Color {
    Color::from_rgb_u8(c.r, c.g, c.b)
}

pub(crate) fn rgb(c: Color) -> Rgb {
    Rgb::new(c.red(), c.green(), c.blue())
}

/// Wires the Lighting tab: every edit there ends in `state-changed()`,
/// which sends the new state to the headset, keeps it in `state` and saves
/// it a moment after the last change.
pub(crate) fn wire(
    ui: &AppWindow,
    app: &Rc<App>,
    state: &Rc<RefCell<LightState>>,
    tx: &Sender<Command>,
) {
    // Every edit on the Lighting tab ends in state-changed().
    let update = {
        let (weak, app, state, tx) = (ui.as_weak(), app.clone(), state.clone(), tx.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let s = read_state(&ui);
            sync_color_widgets(&ui, &s);
            let _ = tx.send(Command::Apply(s.clone()));
            app.settings.borrow_mut().device_mut(LIGHT_DEVICE).light = Some(s.clone());
            *state.borrow_mut() = s;
            wake_preview(&app);
            sync_music(&app);
            profiles::changed(&ui);
            // Slider drags change the state many times a second: save once
            // they settle.
            let (weak, app2) = (ui.as_weak(), app.clone());
            app.light_timer.start(
                TimerMode::SingleShot,
                Duration::from_millis(800),
                move || {
                    if let Some(ui) = weak.upgrade() {
                        save_settings(&ui, &app2);
                    }
                },
            );
        }
    };
    let update = Rc::new(update);
    ui.on_state_changed({
        let update = update.clone();
        move || update()
    });
    ui.on_color_picked({
        let (weak, update) = (ui.as_weak(), update.clone());
        move |c| {
            if let Some(ui) = weak.upgrade() {
                set_slot_color(&ui, c);
                update();
            }
        }
    });
    ui.on_hue_picked({
        let (weak, update) = (ui.as_weak(), update.clone());
        move |h| {
            if let Some(ui) = weak.upgrade() {
                set_slot_color(&ui, color(anim::hsv(h, 1.0, 1.0)));
                update();
            }
        }
    });
    ui.on_hex_entered({
        let (weak, app) = (ui.as_weak(), app.clone());
        move |text| {
            let Some(ui) = weak.upgrade() else { return };
            match model::parse_hex(&text) {
                Some(c) => {
                    set_slot_color(&ui, color(c));
                    ui.set_toast_kind(0);
                    update();
                }
                None => toast(&ui, &app, Toast::BadHex, &text),
            }
        }
    });
    ui.on_save_default({
        let (weak, app, state, tx) = (ui.as_weak(), app.clone(), state.clone(), tx.clone());
        move || {
            let s = state.borrow();
            let c = anim::scale(s.primary, s.brightness);
            let _ = tx.send(Command::SaveDefault(c));
            if let Some(ui) = weak.upgrade() {
                toast(&ui, &app, Toast::Saving, &model::to_hex(c));
            }
        }
    });
    ui.on_correction_changed({
        let (weak, app, tx) = (ui.as_weak(), app.clone(), tx.clone());
        move |on| {
            let Some(ui) = weak.upgrade() else { return };
            let id = DEVICES[ui.get_device() as usize].id;
            app.settings.borrow_mut().device_mut(id).correction = on;
            save_settings(&ui, &app);
            if id == LIGHT_DEVICE {
                let _ = tx.send(Command::Correction(on));
            }
        }
    });
}

/// Lets profiles save and load the lighting: loading one is like an edit
/// on the Lighting tab.
pub(crate) fn profile_hook(
    app: &Rc<App>,
    state: &Rc<RefCell<LightState>>,
    tx: &Sender<Command>,
) -> profiles::LightHook {
    profiles::LightHook {
        get: Box::new({
            let state = state.clone();
            move || settings::light_text(&state.borrow())
        }),
        // Like an edit on the Lighting tab, from a profile.
        set: Box::new({
            let (app, state, tx) = (app.clone(), state.clone(), tx.clone());
            move |ui, text| {
                let Some(s) = settings::parse_light(text) else {
                    return;
                };
                show_state(ui, &s);
                let _ = tx.send(Command::Apply(s.clone()));
                app.settings.borrow_mut().device_mut(LIGHT_DEVICE).light = Some(s.clone());
                *state.borrow_mut() = s;
                wake_preview(&app);
                sync_music(&app);
                save_settings(ui, &app);
            }
        }),
    }
}

/// The preview's frame time while something moves: 30 fps, like the
/// headset.
const PREVIEW_FRAME: Duration = Duration::from_millis(33);
/// The preview's tick while nothing moves (static colour, or the window
/// minimised or hidden): only to notice what changes without an edit, such
/// as the window coming back.
const PREVIEW_IDLE: Duration = Duration::from_millis(250);
/// Frames with nothing new before the preview slows down to
/// [`PREVIEW_IDLE`].
const PREVIEW_SETTLE: u32 = 30;

/// Back to full speed at once: the lighting was just changed.
pub(crate) fn wake_preview(app: &App) {
    if app.preview.interval() != PREVIEW_FRAME {
        app.preview.set_interval(PREVIEW_FRAME);
    }
}

/// Starts the live preview of the zones on `app.preview`.
///
/// The preview follows the same animation as the headset at 30 fps; it is
/// small, so redrawing it is cheap. The window glow covers the whole window:
/// it stays on the main colour unless Settings → Appearance asks it to follow
/// the animation (then at 10 fps), and the accent colour (buttons, sliders,
/// plates) stays on the main colour instead of flickering with the
/// animation: every change of those repaints the whole window. Nothing is
/// set when it hasn't changed. While nothing moves (a static colour, or the
/// window minimised or hidden) the timer ticks 4 times a second instead of
/// 30, so the app doesn't keep the CPU awake; an edit speeds it up again
/// ([`wake_preview`]).
pub(crate) fn start_preview(
    ui: &AppWindow,
    app: &Rc<App>,
    state: &Rc<RefCell<LightState>>,
    epoch: Instant,
) {
    app.preview.start(TimerMode::Repeated, PREVIEW_FRAME, {
        let (weak, state, app) = (ui.as_weak(), state.clone(), app.clone());
        let mut last = Preview::default();
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let changed =
                !minimized(&ui) && draw_preview(&ui, &app, &state.borrow(), epoch, &mut last);
            let moving = changed || (state.borrow().is_animated() && !minimized(&ui));
            last.quiet = if moving {
                0
            } else {
                last.quiet.saturating_add(1)
            };
            let wanted = if last.quiet >= PREVIEW_SETTLE {
                PREVIEW_IDLE
            } else {
                PREVIEW_FRAME
            };
            if app.preview.interval() != wanted {
                app.preview.set_interval(wanted);
            }
        }
    });
}

/// One preview frame; `true` when something new was shown.
fn draw_preview(
    ui: &AppWindow,
    app: &App,
    s: &LightState,
    epoch: Instant,
    last: &mut Preview,
) -> bool {
    let mut changed = false;
    let t = epoch.elapsed().as_secs_f32();
    let c = s.colors_at(t, &[0.0, 1.0], music::LEVELS.get());
    let zones = (c[0], c[1]);
    last.tick = last.tick.wrapping_add(1);
    // Off the Lighting tab only the small headset in the sidebar shows the
    // zones: 10 fps is plenty there.
    let full_rate = ui.get_tab() == TAB_LIGHTING;
    if last.zones != Some(zones) && (full_rate || last.tick.is_multiple_of(3)) {
        ui.set_zone_l(color(c[0]));
        ui.set_zone_r(color(c[1]));
        last.zones = Some(zones);
        changed = true;
    }
    let halo = if s.is_animated() && !app.settings.borrow().glow_anim {
        let still = anim::scale(s.primary, s.brightness);
        (still, still)
    } else {
        zones
    };
    if (last.tick.is_multiple_of(3) || last.halo.is_none()) && last.halo != Some(halo) {
        ui.set_halo_l(color(halo.0));
        ui.set_halo_r(color(halo.1));
        last.halo = Some(halo);
        changed = true;
    }
    let accent = model::accent(if s.power {
        s.primary
    } else {
        Rgb::new(0, 0, 0)
    });
    if last.accent != Some(accent) {
        ui.set_accent(color(accent));
        last.accent = Some(accent);
        changed = true;
    }
    changed
}
