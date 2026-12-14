//! The Microphone tab: the headset's voice chain, Windows' side of the
//! microphone (level, mute, a live input meter, hearing yourself) and the
//! sound engine on it.
//!
//! The voice chain lives in the engine's settings file (shared with
//! `armorium mic`); level and mute are Windows' own. The meter only runs
//! while the tab shows; hearing yourself runs whenever it is switched on.

use std::time::{Duration, Instant};

use armorium_ui::{id, Align, Color, Rect, Ui};
use armorium_voice::{VoiceState, GATE_RANGE, MAX_CLARITY, MAX_GAIN};

use crate::endpoint as sys;
use crate::sound::{
    heading, note, note_height, number, Engine, AUDIO, DEVICE, DEVICE_NAME, GAP, ROW, ROW_GAP,
};
use crate::widgets::{self, onest, palette as p, tektur};
use crate::{Armorium, SIDE_W};

/// How often the input meter is read while the tab is open.
const METER_TICK: Duration = Duration::from_millis(66);
/// Pause before a microphone that didn't open is tried again.
const METER_RETRY: Duration = Duration::from_secs(2);
/// Steps of the input meter: it is drawn again only when it moves by one.
const METER_STEPS: f32 = 50.0;
/// Width of the value after a slider.
const VALUE_W: f32 = 76.0;

/// The tab's state.
pub struct Mic {
    voice: VoiceState,
    /// The tab is showing.
    open: bool,
    /// Windows' id of the headset's microphone, found when the tab opens.
    input: Option<String>,
    level: f32,
    mute: bool,
    engine: Engine,
    /// What the microphone uses without the engine ([`sys::effect_kind`]).
    effect: i32,
    meter: Option<sys::Meter>,
    /// When to try opening the meter (again).
    meter_due: Instant,
    /// The microphone's level on the meter, 0..1.
    peak: f32,
    /// When the meter was last read.
    metered: Instant,
    /// Hearing yourself: the microphone's id, the output's id, the stream.
    monitor: Option<(String, String, sys::Monitor)>,
    /// Height of the page in the last frame.
    content_h: f32,
}

impl Mic {
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            voice: saved_voice(),
            open: false,
            input: None,
            level: 0.0,
            mute: false,
            engine: Engine::Unavailable,
            effect: 0,
            meter: None,
            meter_due: now,
            peak: 0.0,
            metered: now,
            monitor: None,
            content_h: 0.0,
        }
    }
}

/// The headset's voice chain, as the sound engine reads it.
fn saved_voice() -> VoiceState {
    armorium_engine::read_voice_settings(DEVICE).unwrap_or_default()
}

/// One setting with a slider.
struct Setting<'a> {
    label: &'a str,
    /// Width of the name (and the switch after it).
    label_w: f32,
    value: f32,
    range: (f32, f32),
    unit: &'a str,
    enabled: bool,
}

/// A setting in row `r`: its name, a switch after it when the setting has
/// one, a slider, the value with its unit. `n` tells the tab's settings
/// apart. Gives the value the mouse asks for while it is held on the
/// slider, and whether the switch was flipped.
fn setting(
    ui: &mut Ui<'_>,
    n: usize,
    mut r: Rect,
    s: &Setting<'_>,
    switch: Option<&mut bool>,
    accent: Color,
) -> (Option<f32>, bool) {
    let mut name = r.take_left(s.label_w);
    let mut flipped = false;
    if let Some(on) = switch {
        let at = name.take_right(42.0);
        let at = Rect::new(at.x, r.y + (r.h - 24.0) / 2.0, 42.0, 24.0);
        flipped = widgets::toggle(ui, id("mic-switch", n), at, on, accent);
        name.take_right(8.0);
    }
    let ink = if s.enabled { p::TEXT } else { p::DIM };
    ui.label(name, s.label, onest(14.0, 400), ink, Align::Start);
    let shown = r.take_right(VALUE_W);
    let text = format!("{} {}", number(s.value), s.unit);
    ui.label(shown, &text, tektur(14.0, 400), p::DIM, Align::End);
    let bar = Rect::new(r.x + 16.0, r.y + (r.h - 22.0) / 2.0, r.w - 32.0, 22.0);
    let mut at = (s.value - s.range.0) / (s.range.1 - s.range.0);
    let moved = widgets::slider(ui, id("mic", n), bar, &mut at, s.enabled, accent);
    (
        moved.then_some(s.range.0 + at * (s.range.1 - s.range.0)),
        flipped,
    )
}

impl Armorium {
    /// Follows the tab opening and closing: Windows' side is read when it
    /// opens, and the input meter runs only while it shows.
    pub fn show_mic(&mut self, open: bool) {
        if open == self.mic.open {
            return;
        }
        self.mic.open = open;
        if open {
            // `armorium mic` may have changed it.
            self.mic.voice = saved_voice();
            self.refresh_input();
            // The headset may have come back since.
            self.sync_monitor();
        } else {
            self.mic.meter = None;
            self.mic.peak = 0.0;
        }
    }

    /// Mutes or unmutes the headset's microphone (the tray and its
    /// hotkey). The new state, or `None` without a microphone.
    pub fn toggle_mute(&mut self) -> Option<bool> {
        let id = sys::find(AUDIO, true)?;
        let mute = !sys::level(&id)?.1;
        sys::set_mute(&id, mute).ok()?;
        self.mic.mute = mute;
        Some(mute)
    }

    /// Reads the voice chain again from the engine's settings file.
    pub fn reload_voice(&mut self) {
        self.mic.voice = saved_voice();
    }

    /// Reads Windows' side of the headset's microphone: level, mute and
    /// the engine. The meter is opened by the next frame.
    pub fn refresh_input(&mut self) {
        let m = &mut self.mic;
        m.input = sys::find(AUDIO, true);
        m.meter = None;
        m.meter_due = Instant::now();
        m.peak = 0.0;
        m.engine = Engine::Unavailable;
        let Some(input) = m.input.as_deref() else {
            return;
        };
        if let Some((level, mute)) = sys::level(input) {
            m.level = level;
            m.mute = mute;
        }
        if let Some((on, effect)) = sys::engine(input) {
            m.engine = if on { Engine::On } else { Engine::Off };
            m.effect = effect;
        }
    }

    /// The engine is about to be switched on the microphone: gives its id.
    pub fn mic_busy(&mut self) -> Option<String> {
        let input = self.mic.input.clone()?;
        self.mic.engine = Engine::Busy;
        // The meter holds the microphone open: let it go first.
        self.mic.meter = None;
        self.mic.peak = 0.0;
        Some(input)
    }

    /// Starts or stops hearing yourself (the microphone in the headset) to
    /// match the settings, if Windows lists the microphone and the output.
    pub fn sync_monitor(&mut self) {
        let d = self.settings.device(DEVICE);
        let wanted = if d.monitor {
            sys::find(AUDIO, true).zip(sys::find(AUDIO, false))
        } else {
            None
        };
        let running = &mut self.mic.monitor;
        match (wanted, running.as_ref()) {
            (None, _) => *running = None,
            (Some((input, output)), Some((i, o, stream))) if *i == input && *o == output => {
                stream.set_level(d.monitor_level);
            }
            (Some((input, output)), _) => {
                // The old stream lets the microphone go first.
                *running = None;
                *running = sys::Monitor::start(&input, &output, d.monitor_level)
                    .ok()
                    .map(|stream| (input, output, stream));
            }
        }
    }

    /// Opens the input meter when it is due and reads it when it is time.
    fn read_meter(&mut self, now: Instant) {
        let m = &mut self.mic;
        if m.meter.is_none() && m.engine != Engine::Busy && now >= m.meter_due {
            m.meter = m.input.as_deref().and_then(|i| sys::Meter::start(i).ok());
            m.meter_due = now + METER_RETRY;
        }
        let Some(meter) = &m.meter else { return };
        // A frame may come a little early.
        if now.saturating_duration_since(m.metered) < METER_TICK * 4 / 5 {
            return;
        }
        m.metered = now;
        m.peak = (meter.peak().min(1.0) * METER_STEPS).round() / METER_STEPS;
    }

    /// The tab, under the header that ends at `top`.
    pub fn mic_tab(&mut self, ui: &mut Ui<'_>, top: f32, accent: Color) {
        self.read_meter(ui.now);
        let (w, h) = ui.size;
        // The page scrolls in a low window; its thumb goes in the margin.
        let view = Rect::new(SIDE_W, top, w - SIDE_W, h - top);
        let mut content_h = 0.0;
        let thumb = ui.scroll(id("mic", 0), view, self.mic.content_h, |ui, y| {
            let page = Rect::new(SIDE_W + 32.0, y + 18.0, w - SIDE_W - 64.0, 0.0);
            content_h = self.mic_page(ui, page, accent) - y + 8.0;
        });
        crate::scroll_thumb(ui, id("mic-thumb", 0), thumb);
        if content_h != self.mic.content_h {
            self.mic.content_h = content_h;
            ui.changed();
        }
    }

    /// Everything on the page from `page`'s top; returns where it ends.
    fn mic_page(&mut self, ui: &mut Ui<'_>, page: Rect, accent: Color) -> f32 {
        let before = self.mic.voice.clone();

        self.voice_presets(ui, Rect::new(page.x, page.y, page.w, 34.0), accent);
        let top = page.y + 34.0 + GAP;
        let left = Rect::new(page.x, top, ((page.w - 18.0) * 0.6).round(), 0.0);
        let right = Rect::new(
            left.right() + 18.0,
            top,
            page.right() - left.right() - 18.0,
            0.0,
        );
        let left_end = self.voice_plate(ui, left, accent);
        let y = self.input_plate(ui, right, accent) + 12.0;
        let (engine, effect) = (self.mic.engine, self.mic.effect);
        let at = Rect::new(right.x, y, right.w, 0.0);
        let right_end = self.engine_plate(ui, at, accent, true, engine, effect);

        if self.mic.voice != before {
            if let Err(e) = armorium_engine::write_voice_settings(DEVICE, &self.mic.voice) {
                let text = self.tr.tr_arg("Settings were not saved: {}", &e);
                self.say(text, p::WARN.alpha(0.6), 12);
            }
            self.live_changed();
            ui.changed();
        }
        left_end.max(right_end)
    }

    /// The presets, and the voice chain's switch on the right.
    fn voice_presets(&mut self, ui: &mut Ui<'_>, mut row: Rect, accent: Color) {
        let switch = row.take_right(42.0);
        let switch = Rect::new(switch.x, switch.y + 5.0, 42.0, 24.0);
        widgets::toggle(ui, id("mic-on", 0), switch, &mut self.mic.voice.on, accent);
        let s = self.tr.tr("Voice processing").to_owned();
        let font = onest(14.0, 400);
        let label = row.take_right(ui.text_width(&s, font).ceil() + 12.0);
        let ink = if self.mic.voice.on { p::TEXT } else { p::DIM };
        ui.label(label, &s, font, ink, Align::Start);

        // In a narrow window the chips shrink to leave "Custom" its place.
        let names = ["Natural", "Clear voice", "Noisy room", "Broadcast"];
        let chip_w = ((row.w - 96.0 - 8.0 * names.len() as f32 - 12.0) / names.len() as f32)
            .min(124.0)
            .floor();
        let preset = self.mic.voice.preset();
        let mut x = row.x;
        for (i, name) in names.into_iter().enumerate() {
            let s = self.tr.tr(name).to_owned();
            let r = Rect::new(x, row.y, chip_w, 34.0);
            let picked = preset == i as i32;
            if widgets::chip(ui, id("mic-preset", i), r, &s, picked, accent, false) {
                self.mic.voice.apply_preset(i);
            }
            x += chip_w + 8.0;
        }
        if preset < 0 {
            let s = self.tr.tr("Custom").to_owned();
            let r = Rect::new(x, row.y, 96.0, 34.0);
            widgets::chip(
                ui,
                id("mic-preset", names.len()),
                r,
                &s,
                true,
                accent,
                false,
            );
        }
    }

    /// The voice chain: noise suppression, gate, clarity, compressor,
    /// gain, low cut; returns where the plate ends.
    fn voice_plate(&mut self, ui: &mut Ui<'_>, at: Rect, accent: Color) -> f32 {
        const LABEL_W: f32 = 170.0;
        let inner = at.w - 40.0;
        let low_cut = self
            .tr
            .tr("Removes rumble and desk thumps below 100 Hz.")
            .to_owned();
        let about = self
            .tr
            .tr("Noise suppression is RNNoise, a small neural network that runs on the PC; it adds 20 ms of delay. The gate mutes everything quieter than its threshold between words. Clarity lifts the voice around 3 kHz; the compressor evens out loud and quiet speech.")
            .to_owned();
        let low_cut_h = 18.0 + 4.0 + note_height(ui, &low_cut, inner - 42.0 - 24.0);
        let about_h = note_height(ui, &about, inner);
        let h = 16.0 + 20.0 + 5.0 * (8.0 + ROW) + 16.0 + low_cut_h + 16.0 + about_h + 20.0;
        let r = Rect::new(at.x, at.y, at.w, h);
        widgets::plate(ui, r, accent);
        let s = self.tr.tr("Voice processing").to_owned();
        let mut rows = heading(ui, r, &s, 8.0);
        let v = self.mic.voice.clone();
        let row = |label, value, range, unit, enabled| Setting {
            label,
            label_w: LABEL_W,
            value,
            range,
            unit,
            enabled,
        };

        let s = self.tr.tr("Noise suppression").to_owned();
        let set = row(&s, f32::from(v.denoise), (0.0, 100.0), "%", v.on);
        if let (Some(x), _) = setting(ui, 0, rows.row(ROW), &set, None, accent) {
            self.mic.voice.set_denoise(x.round() as i32);
        }
        let s = self.tr.tr("Noise gate").to_owned();
        let set = row(&s, v.gate_db, GATE_RANGE, "dB", v.on && v.gate);
        let gate = &mut self.mic.voice.gate;
        if let (Some(x), _) = setting(ui, 1, rows.row(ROW), &set, Some(gate), accent) {
            self.mic.voice.set_gate_db(x.round());
        }
        let s = self.tr.tr("Clarity").to_owned();
        let set = row(&s, v.clarity, (0.0, MAX_CLARITY), "dB", v.on);
        if let (Some(x), _) = setting(ui, 2, rows.row(ROW), &set, None, accent) {
            self.mic.voice.set_clarity((x * 2.0).round() / 2.0);
        }
        let s = self.tr.tr("Compressor").to_owned();
        let set = row(&s, f32::from(v.compressor), (0.0, 100.0), "%", v.on);
        if let (Some(x), _) = setting(ui, 3, rows.row(ROW), &set, None, accent) {
            self.mic.voice.set_compressor(x.round() as i32);
        }
        let s = self.tr.tr("Gain").to_owned();
        let set = row(&s, v.gain, (0.0, MAX_GAIN), "dB", v.on);
        if let (Some(x), _) = setting(ui, 4, rows.row(ROW), &set, None, accent) {
            self.mic.voice.set_gain((x * 2.0).round() / 2.0);
        }

        rows.row(0.0);
        let mut area = rows.row(low_cut_h);
        let switch = area.take_right(42.0);
        let switch = Rect::new(switch.x, switch.y + (low_cut_h - 24.0) / 2.0, 42.0, 24.0);
        let on = &mut self.mic.voice.low_cut;
        widgets::toggle(ui, id("low-cut", 0), switch, on, accent);
        area.take_right(24.0);
        let s = self.tr.tr("Low cut").to_owned();
        let title = area.take_top(18.0);
        ui.label(title, &s, onest(14.0, 600), p::TEXT, Align::Start);
        area.take_top(4.0);
        note(ui, area, &low_cut);

        rows.row(0.0);
        note(ui, rows.row(about_h), &about);
        r.bottom()
    }

    /// Windows' side of the microphone: level, the input meter, hearing
    /// yourself, mute.
    fn input_plate(&mut self, ui: &mut Ui<'_>, at: Rect, accent: Color) -> f32 {
        const LABEL_W: f32 = 124.0;
        let inner = at.w - 40.0;
        let missing = self.tr.tr_arg(
            "Windows doesn't list the microphone of {}. Plug the headset in; level and mute work on Windows only.",
            &DEVICE_NAME,
        );
        let rows_n = if cfg!(windows) { 3.0 } else { 2.0 };
        let body = match self.mic.input {
            None => note_height(ui, &missing, inner),
            Some(_) => rows_n * (ROW + ROW_GAP) + 24.0,
        };
        let r = Rect::new(at.x, at.y, at.w, 16.0 + 20.0 + ROW_GAP + body + 20.0);
        widgets::plate(ui, r, accent);
        let s = self.tr.tr("Microphone").to_owned();
        let mut rows = heading(ui, r, &s, ROW_GAP);
        let Some(input) = self.mic.input.clone() else {
            note(ui, rows.row(body), &missing);
            return r.bottom();
        };
        let row = |label, value, enabled| Setting {
            label,
            label_w: LABEL_W,
            value,
            range: (0.0, 100.0),
            unit: "%",
            enabled,
        };

        let s = self.tr.tr("Level").to_owned();
        let set = row(&s, (self.mic.level * 100.0).round(), true);
        if let (Some(x), _) = setting(ui, 5, rows.row(ROW), &set, None, accent) {
            let level = x.round() / 100.0;
            if level != self.mic.level && sys::set_level(&input, level).is_ok() {
                self.mic.level = level;
                ui.changed();
            }
        }

        self.input_meter(ui, rows.row(ROW), LABEL_W);

        if cfg!(windows) {
            let mut d = self.settings.device(DEVICE);
            let s = self.tr.tr("Hear yourself").to_owned();
            let set = row(&s, (d.monitor_level * 100.0).round(), d.monitor);
            let on = Some(&mut d.monitor);
            let (moved, flipped) = setting(ui, 6, rows.row(ROW), &set, on, accent);
            if let Some(x) = moved {
                d.monitor_level = x.round() / 100.0;
            }
            if moved.is_some() || flipped {
                let saved = self.settings.device_mut(DEVICE);
                saved.monitor = d.monitor;
                saved.monitor_level = d.monitor_level;
                self.unsaved = Some(ui.now);
                match &self.mic.monitor {
                    // Only its level moved.
                    Some((_, _, stream)) if !flipped => stream.set_level(d.monitor_level),
                    _ => self.sync_monitor(),
                }
                ui.changed();
            }
        }

        let mut row = rows.row(24.0);
        let switch = row.take_right(42.0);
        let mut mute = self.mic.mute;
        if widgets::toggle(ui, id("mic-mute", 0), switch, &mut mute, accent) {
            if sys::set_mute(&input, mute).is_ok() {
                self.mic.mute = mute;
            }
            ui.changed();
        }
        let s = self.tr.tr("Mute").to_owned();
        ui.label(row, &s, onest(14.0, 600), p::TEXT, Align::Start);
        r.bottom()
    }

    /// The microphone's level right now, and "Muted" after it.
    fn input_meter(&mut self, ui: &mut Ui<'_>, mut row: Rect, label_w: f32) {
        let s = self.tr.tr("Input").to_owned();
        let name = row.take_left(label_w);
        ui.label(name, &s, onest(14.0, 400), p::TEXT, Align::Start);
        let state = row.take_right(VALUE_W);
        if self.mic.mute {
            let s = self.tr.tr("Muted").to_owned();
            ui.label(state, &s, onest(14.0, 400), p::WARN, Align::End);
        }
        let bar = Rect::new(row.x + 16.0, row.y + (row.h - 8.0) / 2.0, row.w - 32.0, 8.0);
        ui.canvas
            .round(bar, 4.0, Color::hexa(0xFFFF_FF14), Color::NONE, 0.0);
        let peak = self.mic.peak;
        if peak > 0.0 {
            let ink = if self.mic.mute {
                p::FAINT
            } else if peak > 0.9 {
                p::BAD
            } else {
                p::OK
            };
            let lit = Rect::new(bar.x, bar.y, (bar.w * peak).max(8.0), 8.0);
            ui.canvas.round(lit, 4.0, ink, Color::NONE, 0.0);
        }
        // The bar moves on its own; a microphone that didn't open is tried
        // again.
        let after = if self.mic.meter.is_some() {
            METER_TICK
        } else {
            METER_RETRY
        };
        ui.wake(bar.snap_out(), after);
    }
}
