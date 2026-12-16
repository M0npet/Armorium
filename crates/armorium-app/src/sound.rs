//! The Sound tab: the headset's equaliser, the effects after it, the
//! output's volume and format, a gain and a level meter for each channel,
//! and the sound engine on the output.
//!
//! The equaliser and the effects live in the engine's settings file
//! (shared with `armorium eq` and `armorium sound`); volume, mute and the
//! format are Windows' own.

use std::time::{Duration, Instant};

use armorium_engine::OutFormat;
use armorium_eq::{sound::CHANNEL_NAMES, SoundState};
use armorium_ui::{id, Align, Color, Id, Rect, Ui};

use crate::device::Msg;
use crate::endpoint as sys;
use crate::eq::{self, EqState, BANDS, FREQS};
use crate::settings::Settings;
use crate::widgets::{self, onest, palette as p, tektur, Stack};
use crate::{Armorium, SIDE_W};

/// The device whose sound the tab sets (its key in the settings files).
pub(crate) const DEVICE: &str = crate::LIGHT_DEVICE;
/// Its name in the window.
pub(crate) const DEVICE_NAME: &str = "ROG Theta 7.1";
/// Part of the name Windows gives its output.
pub(crate) const AUDIO: &str = "ROG Theta";

/// How often the channel meters are read while the tab is open.
const METER_TICK: Duration = Duration::from_millis(50);
/// Quietest level the meters show, dBFS (the bottom of the bar).
const METER_FLOOR_DB: f32 = -60.0;
/// How far a bar may fall per tick (full height in about a second).
const METER_FALL: f32 = 0.05;

/// Points drawn for the equaliser's curve between two bands.
const CURVE_STEPS: usize = 8;
/// Space between the plates.
pub(crate) const GAP: f32 = 16.0;
/// Space between the rows of the right column's plates.
pub(crate) const ROW_GAP: f32 = 14.0;
/// Height of a row with a slider.
pub(crate) const ROW: f32 = 30.0;

/// What the engine does on an output or a microphone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Engine {
    Unavailable,
    Off,
    On,
    /// Being switched (Windows Audio restarts).
    Busy,
}

/// The tab's state.
pub struct Sound {
    eq: EqState,
    fx: SoundState,
    /// The tab is showing.
    open: bool,
    /// Windows' id of the headset's output, found when the tab opens.
    output: Option<String>,
    volume: f32,
    mute: bool,
    engine: Engine,
    /// What the output uses without the engine ([`sys::effect_kind`]).
    effect: i32,
    /// The formats the output takes; the list shows "Driver default"
    /// before them.
    formats: Vec<OutFormat>,
    /// The output's format as its place in that list, if it is there.
    format: Option<usize>,
    /// A format is being set.
    format_busy: bool,
    meter: Option<sys::OutputMeter>,
    /// Each channel's level on the meters' scale, 0..1.
    peaks: Vec<f32>,
    /// When the meters were last read.
    metered: Instant,
    /// Height of the page in the last frame.
    content_h: f32,
}

impl Sound {
    pub fn new(settings: &Settings) -> Self {
        Self {
            eq: saved_eq(settings),
            fx: armorium_engine::read_sound(DEVICE).unwrap_or_default(),
            open: false,
            output: None,
            volume: 0.0,
            mute: false,
            engine: Engine::Unavailable,
            effect: 0,
            formats: Vec::new(),
            format: None,
            format_busy: false,
            meter: None,
            peaks: Vec::new(),
            metered: Instant::now(),
            content_h: 0.0,
        }
    }
}

/// The headset's equaliser: what the sound engine reads, or what older
/// versions kept in the app's settings.
fn saved_eq(settings: &Settings) -> EqState {
    armorium_engine::read_settings(DEVICE)
        .unwrap_or_else(|| settings.eq.get(DEVICE).cloned().unwrap_or_default())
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

/// The equaliser's response over `track` (+12 dB at its top, -12 dB at its
/// bottom): a smooth curve through the band centres, flat to both edges.
fn curve(gains: &[f32; BANDS], track: Rect) -> Vec<(f32, f32)> {
    let col = track.w / BANDS as f32;
    let at = |i: isize| {
        let i = i.clamp(0, BANDS as isize - 1) as usize;
        (
            track.x + (i as f32 + 0.5) * col,
            track.y + (12.0 - gains[i]) / 24.0 * track.h,
        )
    };
    let mut points = vec![(track.x, at(0).1)];
    for i in 0..BANDS as isize - 1 {
        // Catmull-Rom through the points.
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        for step in 0..CURVE_STEPS {
            let t = step as f32 / CURVE_STEPS as f32;
            let spline = |a: f32, b: f32, c: f32, d: f32| {
                0.5 * (2.0 * b
                    + (c - a) * t
                    + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t
                    + (3.0 * b - a - 3.0 * c + d) * t * t * t)
            };
            points.push((p1.0 + (p2.0 - p1.0) * t, spline(p0.1, p1.1, p2.1, p3.1)));
        }
    }
    let last = at(BANDS as isize - 1);
    points.push(last);
    points.push((track.right(), last.1));
    points
}

/// A number as the tab prints it: one decimal at most, never "-0".
pub(crate) fn number(v: f32) -> f32 {
    (v * 10.0).round() / 10.0 + 0.0
}

/// One setting: its name (`widths.0` wide), a slider over `range`, the
/// value with its unit (`widths.1` wide). Gives the value the mouse asks
/// for while it is held on the slider.
#[allow(clippy::too_many_arguments)]
fn value_row(
    ui: &mut Ui<'_>,
    id: Id,
    mut r: Rect,
    label: &str,
    widths: (f32, f32),
    value: f32,
    range: (f32, f32),
    unit: &str,
    accent: Color,
) -> Option<f32> {
    let name = r.take_left(widths.0);
    ui.label(name, label, onest(14.0, 400), p::TEXT, Align::Start);
    let shown = r.take_right(widths.1);
    let text = format!("{} {unit}", number(value));
    ui.label(shown, &text, tektur(14.0, 400), p::DIM, Align::End);
    let bar = Rect::new(r.x + 16.0, r.y + (r.h - 22.0) / 2.0, r.w - 32.0, 22.0);
    let mut at = (value - range.0) / (range.1 - range.0);
    let moved = widgets::slider(ui, id, bar, &mut at, true, accent);
    moved.then_some(range.0 + at * (range.1 - range.0))
}

/// The plate's heading; the rows under it follow `gap` apart.
pub(crate) fn heading(ui: &mut Ui<'_>, r: Rect, title: &str, gap: f32) -> Stack {
    let mut rows = Stack::new(Rect::new(r.x + 20.0, r.y + 16.0, r.w - 40.0, r.h), gap);
    ui.label(
        rows.row(20.0),
        title,
        tektur(15.0, 600),
        p::TEXT,
        Align::Start,
    );
    rows
}

/// Height of a note `w` wide.
pub(crate) fn note_height(ui: &mut Ui<'_>, text: &str, w: f32) -> f32 {
    ui.text.wrapped_height(text, onest(12.5, 400), w, 8).ceil()
}

/// A note: small dim text over several lines.
pub(crate) fn note(ui: &mut Ui<'_>, r: Rect, text: &str) {
    ui.paragraph(r, text, onest(12.5, 400), p::DIM, 8);
}

impl Armorium {
    /// Follows the tab opening and closing: Windows' side is read when it
    /// opens, and the channel meters run only while it shows.
    pub fn show_sound(&mut self, open: bool) {
        if open == self.sound.open {
            return;
        }
        self.sound.open = open;
        if open {
            // `armorium eq` and `armorium sound` may have changed them.
            self.sound.eq = saved_eq(&self.settings);
            self.sound.fx = armorium_engine::read_sound(DEVICE).unwrap_or_default();
            self.refresh_output();
            match self.sound.output.clone() {
                Some(output) => self.load_formats(output, None),
                None => self.sound.formats.clear(),
            }
        } else {
            self.sound.meter = None;
            self.sound.peaks.clear();
        }
    }

    /// The engine's settings files were written behind the tabs' backs (a
    /// profile was loaded): shows and keeps what they say now.
    pub fn reload_audio(&mut self) {
        self.sound.eq = saved_eq(&self.settings);
        self.sound.fx = armorium_engine::read_sound(DEVICE).unwrap_or_default();
        self.settings
            .eq
            .insert(DEVICE.to_owned(), self.sound.eq.clone());
        self.unsaved = Some(Instant::now());
        self.reload_voice();
    }

    /// Reads Windows' side of the headset's output: volume, mute, the
    /// engine, and opens its meters.
    fn refresh_output(&mut self) {
        let s = &mut self.sound;
        s.output = sys::find(AUDIO, false);
        s.meter = None;
        s.peaks.clear();
        s.engine = Engine::Unavailable;
        let Some(output) = s.output.as_deref() else {
            return;
        };
        if let Some((level, mute)) = sys::level(output) {
            s.volume = level;
            s.mute = mute;
        }
        if let Some((on, effect)) = sys::engine(output) {
            s.engine = if on { Engine::On } else { Engine::Off };
            s.effect = effect;
        }
        s.meter = sys::OutputMeter::open(output).ok();
    }

    /// Sets `output`'s format when `set` says which (`Some(None)`: the
    /// driver's default), then reads its formats; both off the window's
    /// thread, the window hears as [`Msg::Formats`].
    fn load_formats(&mut self, output: String, set: Option<Option<OutFormat>>) {
        self.sound.format_busy = true;
        let (tx, waker) = (self.msgs.clone(), self.waker.clone());
        std::thread::spawn(move || {
            let failed = set.and_then(|f| sys::set_format(&output, f).err());
            let (list, now) = sys::formats(&output).unwrap_or_default();
            let _ = tx.send(Msg::Formats { list, now, failed });
            waker.wake();
        });
    }

    /// The output's formats were read (after setting one, perhaps).
    pub fn formats_read(
        &mut self,
        list: Vec<OutFormat>,
        now: Option<OutFormat>,
        failed: Option<String>,
    ) {
        if let Some(e) = failed {
            let text = self.tr.tr_arg("The output format wasn't changed: {}", &e);
            self.say(text, p::WARN.alpha(0.6), 12);
        }
        let s = &mut self.sound;
        s.format = now
            .and_then(|n| list.iter().position(|&f| f == n))
            .map(|i| i + 1);
        s.formats = list;
        s.format_busy = false;
    }

    /// Switches the engine on (`install`) or off for the output (the
    /// microphone when `capture`), off the window's thread: restarting
    /// Windows Audio takes seconds.
    fn switch_engine(&mut self, capture: bool, install: bool) {
        let endpoint = if capture {
            self.mic_busy()
        } else {
            self.sound.engine = Engine::Busy;
            self.sound.output.clone()
        };
        let Some(endpoint) = endpoint else { return };
        let (tx, waker) = (self.msgs.clone(), self.waker.clone());
        std::thread::spawn(move || {
            let result = if install {
                sys::install(&endpoint, DEVICE, capture)
            } else {
                sys::remove(&endpoint, DEVICE, capture)
            };
            let _ = tx.send(Msg::Engine {
                capture,
                install,
                result,
            });
            waker.wake();
        });
    }

    /// The engine was switched, or wasn't.
    pub fn engine_switched(&mut self, capture: bool, install: bool, result: Result<(), String>) {
        match result {
            Ok(()) => {
                let text = self.tr.tr(if install {
                    "The sound engine is on. Windows Audio was restarted."
                } else {
                    "The sound engine is off; the device's own effects are back."
                });
                self.say(text.to_owned(), p::OK.alpha(0.6), 5);
            }
            Err(e) => {
                let text = self.tr.tr_arg("The sound engine wasn't changed: {}", &e);
                self.say(text, p::WARN.alpha(0.6), 12);
            }
        }
        // Windows Audio restarted: the meters have to be opened again.
        if capture {
            self.refresh_input();
        } else {
            self.refresh_output();
        }
    }

    /// Gives a changed equaliser to the engine and keeps it.
    fn eq_changed(&mut self, ui: &mut Ui<'_>) {
        let result = armorium_engine::write_settings(DEVICE, &self.sound.eq);
        self.engine_file(result.map(|_| ()));
        self.settings
            .eq
            .insert(DEVICE.to_owned(), self.sound.eq.clone());
        self.unsaved = Some(ui.now);
        self.live_changed();
        ui.changed();
    }

    /// Gives changed effects to the engine.
    fn fx_changed(&mut self, ui: &mut Ui<'_>) {
        let result = armorium_engine::write_sound(DEVICE, &self.sound.fx);
        self.engine_file(result.map(|_| ()));
        self.live_changed();
        ui.changed();
    }

    /// Says why the engine's settings file wasn't written.
    fn engine_file(&mut self, result: std::io::Result<()>) {
        if let Err(e) = result {
            let text = self.tr.tr_arg("Settings were not saved: {}", &e);
            self.say(text, p::WARN.alpha(0.6), 12);
        }
    }

    /// Reads the channel meters when it is time: a bar rises at once and
    /// falls smoothly.
    fn read_meters(&mut self, now: Instant) {
        let s = &mut self.sound;
        let Some(meter) = &mut s.meter else { return };
        // A frame may come a little early.
        if now.saturating_duration_since(s.metered) < METER_TICK * 4 / 5 {
            return;
        }
        s.metered = now;
        let peaks = meter.channels();
        s.peaks.resize(peaks.len(), 0.0);
        for (shown, &peak) in s.peaks.iter_mut().zip(peaks) {
            *shown = meter_level(peak).max(*shown - METER_FALL);
        }
    }

    /// The names in the list of formats, "Driver default" first:
    /// "24 bit, 48000 Hz".
    fn format_names(&self) -> Vec<String> {
        let bit = self.tr.tr("bit");
        std::iter::once(self.tr.tr("Driver default").to_owned())
            .chain(
                self.sound
                    .formats
                    .iter()
                    .map(|f| format!("{} {bit}, {} Hz", f.bits, f.rate)),
            )
            .collect()
    }

    /// The tab, under the header that ends at `top`.
    pub fn sound_tab(&mut self, ui: &mut Ui<'_>, top: f32, accent: Color) {
        self.read_meters(ui.now);
        let (w, h) = ui.size;
        // The page scrolls in a low window; its thumb goes in the margin.
        let view = Rect::new(SIDE_W, top, w - SIDE_W, h - top);
        let mut content_h = 0.0;
        let thumb = ui.scroll(id("sound", 0), view, self.sound.content_h, |ui, y| {
            let page = Rect::new(SIDE_W + 32.0, y + 18.0, w - SIDE_W - 64.0, 0.0);
            content_h = self.sound_page(ui, page, accent) - y + 8.0;
        });
        crate::scroll_thumb(ui, id("sound-thumb", 0), thumb);
        if content_h != self.sound.content_h {
            self.sound.content_h = content_h;
            ui.changed();
        }

        // On top of everything: the open list of formats.
        let mut picked = self.sound.format.unwrap_or(usize::MAX);
        let names = self.format_names();
        if widgets::combo_list(ui, id("format", 0), &names, &mut picked, accent)
            && !self.sound.format_busy
        {
            if let Some(output) = self.sound.output.clone() {
                let format = picked.checked_sub(1).map(|i| self.sound.formats[i]);
                self.sound.format = Some(picked);
                self.load_formats(output, Some(format));
                ui.changed();
            }
        }
    }

    /// Everything on the page from `page`'s top; returns where it ends.
    fn sound_page(&mut self, ui: &mut Ui<'_>, page: Rect, accent: Color) -> f32 {
        let eq_before = self.sound.eq.clone();
        let fx_before = self.sound.fx.clone();

        self.presets(ui, Rect::new(page.x, page.y, page.w, 34.0), accent);
        let top = page.y + 34.0 + GAP;
        let left = Rect::new(page.x, top, ((page.w - 18.0) * 0.51).round(), 0.0);
        let right = Rect::new(
            left.right() + 18.0,
            top,
            page.right() - left.right() - 18.0,
            0.0,
        );

        let mut y = self.equalizer(ui, left, accent) + GAP;
        let left_end = self.effects_plate(ui, Rect::new(left.x, y, left.w, 0.0), accent);

        y = self.output_plate(ui, right, accent) + 12.0;
        y = self.channels_plate(ui, Rect::new(right.x, y, right.w, 0.0), accent) + 12.0;
        let (engine, effect) = (self.sound.engine, self.sound.effect);
        let at = Rect::new(right.x, y, right.w, 0.0);
        let right_end = self.engine_plate(ui, at, accent, false, engine, effect);

        if self.sound.eq != eq_before {
            self.eq_changed(ui);
        }
        if self.sound.fx != fx_before {
            self.fx_changed(ui);
        }
        left_end.max(right_end)
    }

    /// The presets, and the equaliser's switch on the right.
    fn presets(&mut self, ui: &mut Ui<'_>, mut row: Rect, accent: Color) {
        let switch = row.take_right(42.0);
        let switch = Rect::new(switch.x, switch.y + 5.0, 42.0, 24.0);
        widgets::toggle(ui, id("eq-on", 0), switch, &mut self.sound.eq.on, accent);
        let s = self.tr.tr("Equalizer").to_owned();
        let font = onest(14.0, 400);
        let label = row.take_right(ui.text_width(&s, font).ceil() + 12.0);
        let ink = if self.sound.eq.on { p::TEXT } else { p::DIM };
        ui.label(label, &s, font, ink, Align::Start);

        // In a narrow window the chips shrink to leave "Custom" its place.
        let names = ["Flat", "Bass boost", "Voice", "Treble", "Footsteps"];
        let chip_w = ((row.w - 96.0 - 8.0 * names.len() as f32 - 12.0) / names.len() as f32)
            .min(116.0)
            .floor();
        let preset = self.sound.eq.preset();
        let mut x = row.x;
        for (i, name) in names.into_iter().enumerate() {
            let s = self.tr.tr(name).to_owned();
            let r = Rect::new(x, row.y, chip_w, 34.0);
            if widgets::chip(
                ui,
                id("preset", i),
                r,
                &s,
                preset == i as i32,
                accent,
                false,
            ) {
                self.sound.eq.apply_preset(i);
            }
            x += chip_w + 8.0;
        }
        if preset < 0 {
            let s = self.tr.tr("Custom").to_owned();
            let r = Rect::new(x, row.y, 96.0, 34.0);
            widgets::chip(ui, id("preset", names.len()), r, &s, true, accent, false);
        }
    }

    /// The ten bands and the preamp; returns where the plate ends.
    fn equalizer(&mut self, ui: &mut Ui<'_>, at: Rect, accent: Color) -> f32 {
        const GRAPH_H: f32 = 206.0;
        let r = Rect::new(
            at.x,
            at.y,
            at.w,
            20.0 + GRAPH_H + 14.0 + 1.0 + 14.0 + 22.0 + 20.0,
        );
        widgets::plate(ui, r, accent);
        let on = self.sound.eq.on;
        let graph = Rect::new(r.x + 20.0, r.y + 20.0, r.w - 40.0, GRAPH_H);
        let track = Rect::new(graph.x, graph.y + 26.0, graph.w, 150.0);
        let db_y = |db: f32| track.y + (12.0 - db) / 24.0 * track.h;

        for db in [12.0, 6.0, 0.0, -6.0, -12.0] {
            let ink = Color::hexa(if db == 0.0 { 0xFFFF_FF24 } else { 0xFFFF_FF0A });
            ui.canvas
                .fill(Rect::new(graph.x, db_y(db).round(), graph.w, 1.0), ink);
        }
        let ink = if on { accent } else { p::FAINT };
        ui.canvas
            .polyline(&curve(&self.sound.eq.gains, track), ink.alpha(0.9), 2.0);

        let band_w = graph.w / BANDS as f32;
        for (i, &hz) in FREQS.iter().enumerate() {
            let band = Rect::new(graph.x + i as f32 * band_w, graph.y, band_w, graph.h);
            let resp = ui.interact(id("band", i), band);
            if resp.double {
                self.sound.eq.set_band(i, 0.0);
            } else if resp.held {
                let db = 12.0 - (ui.input.mouse.1 - track.y) / track.h * 24.0;
                self.sound.eq.set_band(i, db);
            }
            let db = self.sound.eq.gains[i];
            let mid = (band.x + band_w / 2.0).round();
            let sign = if db > 0.0 { "+" } else { "" };
            ui.label(
                Rect::new(band.x, graph.y, band_w, 16.0),
                &format!("{sign}{}", number(db)),
                tektur(12.0, 400),
                if db == 0.0 { p::FAINT } else { p::TEXT },
                Align::Center,
            );
            ui.canvas.fill(
                Rect::new(mid - 1.0, track.y, 2.0, track.h),
                Color::hexa(0xFFFF_FF10),
            );
            let (zero, knob) = (db_y(0.0), db_y(db));
            let ink = if on { accent.alpha(0.75) } else { p::FAINT };
            ui.canvas.round(
                Rect::new(mid - 2.0, zero.min(knob), 4.0, (knob - zero).abs()),
                2.0,
                ink,
                Color::NONE,
                0.0,
            );
            let ink = if resp.hovered || resp.held {
                Color::WHITE
            } else {
                p::TEXT
            };
            ui.canvas.round(
                Rect::new(mid - 13.0, knob - 7.0, 26.0, 14.0),
                4.0,
                ink.fade(if on { 1.0 } else { 0.5 }),
                p::PLATE,
                3.0,
            );
            ui.label(
                Rect::new(band.x, track.bottom() + 12.0, band_w, 16.0),
                &eq::freq_label(hz),
                tektur(12.0, 400),
                p::DIM,
                Align::Center,
            );
        }

        let rule = Rect::new(graph.x, graph.bottom() + 14.0, graph.w, 1.0);
        ui.canvas.fill(rule, p::EDGE.alpha(0.7));
        let mut row = Rect::new(graph.x, rule.bottom() + 14.0, graph.w, 22.0);
        let s = self.tr.tr("Preamp").to_owned();
        let font = onest(14.0, 400);
        let name = row.take_left(ui.text_width(&s, font).ceil());
        ui.label(name, &s, font, p::TEXT, Align::Start);
        row.take_left(18.0);
        let bar = row.take_left(260.0_f32.min(row.w - 80.0));
        let mut at = (self.sound.eq.preamp + 12.0) / 12.0;
        if widgets::slider(ui, id("preamp", 0), bar, &mut at, on, accent) {
            self.sound.eq.set_preamp(at * 12.0 - 12.0);
        }
        row.take_left(18.0);
        ui.label(
            row,
            &format!("{} dB", number(self.sound.eq.preamp)),
            tektur(14.0, 400),
            p::DIM,
            Align::Start,
        );
        r.bottom()
    }

    /// Bass, clarity, compressor, reverb, virtual 7.1.
    fn effects_plate(&mut self, ui: &mut Ui<'_>, at: Rect, accent: Color) -> f32 {
        const WIDTHS: (f32, f32) = (140.0, 76.0);
        let h = 16.0 + 20.0 + 3.0 * (8.0 + ROW) + 8.0 + 34.0 + 8.0 + ROW + 20.0;
        let r = Rect::new(at.x, at.y, at.w, h);
        widgets::plate(ui, r, accent);
        let s = self.tr.tr("Effects").to_owned();
        let mut rows = heading(ui, r, &s, 8.0);
        let fx = self.sound.fx.clone();

        let s = self.tr.tr("Bass boost").to_owned();
        let row = rows.row(ROW);
        let range = (0.0, 12.0);
        if let Some(v) = value_row(
            ui,
            id("fx", 0),
            row,
            &s,
            WIDTHS,
            fx.bass,
            range,
            "dB",
            accent,
        ) {
            self.sound.fx.set_bass(v);
        }
        let s = self.tr.tr("Voice clarity").to_owned();
        let row = rows.row(ROW);
        if let Some(v) = value_row(
            ui,
            id("fx", 1),
            row,
            &s,
            WIDTHS,
            fx.clarity,
            range,
            "dB",
            accent,
        ) {
            self.sound.fx.set_clarity(v);
        }
        let s = self.tr.tr("Compressor").to_owned();
        let row = rows.row(ROW);
        let amount = f32::from(fx.compressor);
        let range = (0.0, 100.0);
        if let Some(v) = value_row(ui, id("fx", 2), row, &s, WIDTHS, amount, range, "%", accent) {
            self.sound.fx.set_compressor(v.round() as i32);
        }

        let mut row = rows.row(34.0);
        let s = self.tr.tr("Reverb").to_owned();
        ui.label(
            row.take_left(WIDTHS.0),
            &s,
            onest(14.0, 400),
            p::TEXT,
            Align::Start,
        );
        row.take_left(8.0);
        for (i, name) in ["Off", "Room", "Hall"].into_iter().enumerate() {
            let s = self.tr.tr(name).to_owned();
            let cell = Rect::new(row.x + i as f32 * 92.0, row.y, 84.0, 34.0);
            let picked = usize::from(fx.reverb) == i;
            if widgets::chip(ui, id("reverb", i), cell, &s, picked, accent, false) {
                self.sound.fx.set_reverb(i as i32);
            }
        }

        let mut row = rows.row(ROW);
        let s = self.tr.tr("Virtual 7.1").to_owned();
        ui.label(
            row.take_left(WIDTHS.0),
            &s,
            onest(14.0, 400),
            p::TEXT,
            Align::Start,
        );
        let switch = Rect::new(row.x + 16.0, row.y + 3.0, 42.0, 24.0);
        let surround = &mut self.sound.fx.surround;
        widgets::toggle(ui, id("surround", 0), switch, surround, accent);
        let s = self.tr.tr("Reset effects").to_owned();
        let w = ui.text_width(&s, onest(13.0, 600)).ceil() + 26.0;
        if widgets::small_button(ui, id("fx-reset", 0), (row.right() - w, row.y), &s).0 {
            self.sound.fx = SoundState::default();
        }
        r.bottom()
    }

    /// Windows' side of the output: volume, format, mute.
    fn output_plate(&mut self, ui: &mut Ui<'_>, at: Rect, accent: Color) -> f32 {
        const LABEL_W: f32 = 110.0;
        let inner = at.w - 40.0;
        let missing = self.tr.tr_arg(
            "Windows doesn't list the sound output of {}. Plug the headset in; volume and the engine work on Windows only.",
            &DEVICE_NAME,
        );
        let found = self.sound.output.is_some();
        let formats = found && !self.sound.formats.is_empty();
        let body = if !found {
            note_height(ui, &missing, inner)
        } else if formats {
            ROW + ROW_GAP + ROW + ROW_GAP + 24.0
        } else {
            ROW + ROW_GAP + 24.0
        };
        let r = Rect::new(at.x, at.y, at.w, 16.0 + 20.0 + ROW_GAP + body + 20.0);
        widgets::plate(ui, r, accent);
        let s = self.tr.tr("Output").to_owned();
        let mut rows = heading(ui, r, &s, ROW_GAP);
        let Some(output) = self.sound.output.clone() else {
            note(ui, rows.row(body), &missing);
            return r.bottom();
        };

        let s = self.tr.tr("Volume").to_owned();
        let percent = (self.sound.volume * 100.0).round();
        let row = rows.row(ROW);
        let widths = (LABEL_W, 76.0);
        if let Some(v) = value_row(
            ui,
            id("volume", 0),
            row,
            &s,
            widths,
            percent,
            (0.0, 100.0),
            "%",
            accent,
        ) {
            let level = v.round() / 100.0;
            if level != self.sound.volume && sys::set_level(&output, level).is_ok() {
                self.sound.volume = level;
                ui.changed();
            }
        }
        if formats {
            let mut row = rows.row(ROW);
            let s = self.tr.tr("Format").to_owned();
            ui.label(
                row.take_left(LABEL_W),
                &s,
                onest(14.0, 400),
                p::TEXT,
                Align::Start,
            );
            row.take_left(16.0);
            let names = self.format_names();
            let picked = self.sound.format.and_then(|i| names.get(i));
            let s = picked.map_or("", String::as_str);
            widgets::combo(ui, id("format", 0), row, s);
        }
        let mut row = rows.row(24.0);
        let switch = row.take_right(42.0);
        let mut mute = self.sound.mute;
        if widgets::toggle(ui, id("mute", 0), switch, &mut mute, accent) {
            if sys::set_mute(&output, mute).is_ok() {
                self.sound.mute = mute;
            }
            ui.changed();
        }
        let s = self.tr.tr("Mute").to_owned();
        ui.label(row, &s, onest(14.0, 600), p::TEXT, Align::Start);
        r.bottom()
    }

    /// A gain and a level meter for each of the eight channels.
    fn channels_plate(&mut self, ui: &mut Ui<'_>, at: Rect, accent: Color) -> f32 {
        // Two columns; one in a narrow window, where two leave the sliders
        // no room.
        let cols = if at.w >= 400.0 { 2 } else { 1 };
        let per_col = CHANNEL_NAMES.len() / cols;
        let strip_h = per_col as f32 * (ROW + 6.0) - 6.0;
        let r = Rect::new(at.x, at.y, at.w, 16.0 + 20.0 + 8.0 + strip_h + 20.0);
        widgets::plate(ui, r, accent);
        let s = self.tr.tr("Channels").to_owned();
        let mut rows = heading(ui, r, &s, 8.0);
        let area = rows.row(strip_h);
        let range = armorium_eq::sound::CHANNEL_RANGE;
        for (i, name) in CHANNEL_NAMES.into_iter().enumerate() {
            let col = area.column(i / per_col, cols, 18.0);
            let mut row = Rect::new(
                col.x,
                col.y + (i % per_col) as f32 * (ROW + 6.0),
                col.w,
                ROW,
            );

            // Level of the channel on the output, like a mixer strip.
            let bar = row.take_left(4.0);
            let bar = Rect::new(bar.x, bar.y + 4.0, 4.0, 22.0);
            ui.canvas
                .round(bar, 2.0, Color::hexa(0xFFFF_FF14), Color::NONE, 0.0);
            let level = self.sound.peaks.get(i).copied().unwrap_or(0.0);
            if level > 0.0 {
                let lit = (bar.h * level).max(1.0);
                let ink = if level > 0.95 { p::BAD } else { p::OK };
                ui.canvas.round(
                    Rect::new(bar.x, bar.bottom() - lit, 4.0, lit),
                    2.0,
                    ink,
                    Color::NONE,
                    0.0,
                );
            }
            if self.sound.meter.is_some() {
                ui.wake(bar.snap_out(), METER_TICK);
            }

            row.take_left(8.0);
            let gain = self.sound.fx.channels[i];
            let widths = (34.0, 50.0);
            if let Some(v) = value_row(
                ui,
                id("channel", i),
                row,
                name,
                widths,
                gain,
                range,
                "dB",
                accent,
            ) {
                self.sound.fx.set_channel(i, v);
            }
        }
        r.bottom()
    }

    /// Armorium's sound engine on the output (the microphone when
    /// `capture`): what it does now, what the endpoint uses otherwise
    /// (`effect`), and the switch.
    pub(crate) fn engine_plate(
        &mut self,
        ui: &mut Ui<'_>,
        at: Rect,
        accent: Color,
        capture: bool,
        engine: Engine,
        effect: i32,
    ) -> f32 {
        let inner = at.w - 40.0;
        let (status, ink) = match engine {
            Engine::On if capture => ("On: the microphone goes through Armorium.", p::OK),
            Engine::On => ("On: the sound goes through Armorium.", p::OK),
            Engine::Busy => ("Working on it...", p::DIM),
            Engine::Off => ("Off: these settings are kept but not applied yet.", p::WARN),
            Engine::Unavailable => ("Not available here.", p::DIM),
        };
        let status = self.tr.tr(status).to_owned();
        let instead = self
            .tr
            .tr(match effect {
                1 => "Now the microphone uses ASUS AI noise cancelling (Fortemedia). Turning the engine on saves it and puts it back when you turn the engine off.",
                2 => "Now the device uses another program's effect. Turning the engine on saves it and puts it back when you turn the engine off.",
                3 => "Now Windows' standard effects are used. Turning the engine on saves them and puts them back when you turn the engine off.",
                _ => "Now there are no effects.",
            })
            .to_owned();
        let warning = self
            .tr
            .tr("Needs Administrator. Windows Audio restarts, so all sound stops for a few seconds.")
            .to_owned();
        let font = onest(14.0, 400);
        let status_h = ui.text.wrapped_height(&status, font, inner, 3).ceil();
        let switchable = matches!(engine, Engine::Off | Engine::On);
        let (instead_h, warning_h) = (
            note_height(ui, &instead, inner),
            note_height(ui, &warning, inner),
        );
        let mut h = 16.0 + 20.0 + ROW_GAP + status_h + 20.0;
        if engine == Engine::Off {
            h += ROW_GAP + instead_h;
        }
        if switchable {
            h += ROW_GAP + 40.0 + ROW_GAP + warning_h;
        }
        let r = Rect::new(at.x, at.y, at.w, h);
        widgets::plate(ui, r, accent);
        let s = self.tr.tr("Sound engine").to_owned();
        let mut rows = heading(ui, r, &s, ROW_GAP);
        ui.paragraph(rows.row(status_h), &status, font, ink, 3);
        if engine == Engine::Off {
            note(ui, rows.row(instead_h), &instead);
        }
        if switchable {
            let on = engine == Engine::On;
            let s = self
                .tr
                .tr(if on {
                    "Turn the engine off"
                } else {
                    "Turn the engine on"
                })
                .to_owned();
            let row = rows.row(40.0);
            let button = Rect::new(row.x, row.y, 220.0_f32.min(row.w), 40.0);
            if widgets::action_button(ui, id("engine", usize::from(capture)), button, &s, true) {
                self.switch_engine(capture, !on);
                ui.changed();
            }
            note(ui, rows.row(warning_h), &warning);
        }
        r.bottom()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meter_scale() {
        assert!(meter_level(0.0).abs() < f32::EPSILON);
        assert!((meter_level(1.0) - 1.0).abs() < 1e-6);
        // -30 dBFS is half way up, -60 dBFS and below the bottom.
        assert!((meter_level(10f32.powf(-1.5)) - 0.5).abs() < 1e-4);
        assert!(meter_level(1e-4).abs() < f32::EPSILON);
    }

    #[test]
    fn curve_runs_through_the_bands() {
        let track = Rect::new(100.0, 50.0, 1000.0, 240.0);
        let flat = curve(&[0.0; BANDS], track);
        assert_eq!(flat.len(), (BANDS - 1) * CURVE_STEPS + 3);
        assert!(flat.iter().all(|p| (p.1 - 170.0).abs() < 1e-3));
        assert_eq!(flat[0].0, 100.0);
        assert_eq!(flat[flat.len() - 1].0, 1100.0);

        // +12 dB is the top of the track, and the curve passes the band's
        // centre there.
        let mut gains = [0.0; BANDS];
        gains[3] = 12.0;
        let boosted = curve(&gains, track);
        let at = boosted[1 + 3 * CURVE_STEPS];
        assert!((at.0 - 450.0).abs() < 1e-3 && (at.1 - 50.0).abs() < 1e-3);
    }

    #[test]
    fn numbers_as_printed() {
        assert_eq!(number(-0.04).to_string(), "0");
        assert_eq!(number(4.5).to_string(), "4.5");
        assert_eq!(number(-12.0).to_string(), "-12");
    }
}
