//! Razer devices in the window: a card for each in the sidebar under the
//! headset, and a page for the one picked (lighting and analog keys for a
//! keyboard; DPI, battery and lift-off for a mouse; the Seiren's
//! microphone).
//!
//! Every edit changes the window's copy at once ([`Razer::apply`]) and goes
//! to the Razer thread ([`razer::spawn`]), which writes it.

use std::sync::mpsc::Sender;

use armorium_razer::command::{Effect, Rgb as RazerRgb, Tracking};
use armorium_razer::Kind;
use armorium_ui::{id, Align, Color, Rect, Ui};

use crate::model::SWATCHES;
use crate::razer::{self, Ask, Change, News, Razer, State};
use crate::sound::{heading, note, note_height, number, GAP, ROW, ROW_GAP};
use crate::widgets::{self, onest, palette as p, tektur, Stack};
use crate::{Armorium, SIDE_W};

/// Width of the value after a slider.
const VALUE_W: f32 = 84.0;
/// Width of a setting's name.
const LABEL_W: f32 = 150.0;
/// The effects a page offers, by their English names.
const EFFECTS: [&str; 7] = [
    "Off",
    "Static",
    "Breathing",
    "Spectrum",
    "Wave",
    "Reactive",
    "Starlight",
];

/// The Razer side of the window.
pub struct RazerSide {
    tx: Sender<Ask>,
    /// What the thread last read, with the edits made since.
    pub devices: Vec<Razer>,
    /// The device whose page shows (its product ID); `None` = the headset.
    pub picked: Option<u16>,
    /// The colour the effects use.
    colour: RazerRgb,
    /// Height of the page in the last frame.
    content_h: f32,
}

impl RazerSide {
    /// Starts the Razer thread; `tell` hands its news to the window.
    pub fn new(demo: bool, tell: impl Fn(News) + Send + 'static) -> Self {
        Self {
            tx: razer::spawn(demo, tell),
            devices: Vec::new(),
            picked: None,
            colour: [255, 0, 0],
            content_h: 0.0,
        }
    }

    fn picked_mut(&mut self) -> Option<&mut Razer> {
        let pid = self.picked?;
        self.devices.iter_mut().find(|d| d.model.pid == pid)
    }

    /// Changes the picked device and has the thread write it.
    fn change(&mut self, c: Change) {
        let Some(d) = self.picked_mut() else { return };
        d.apply(&c);
        let pid = d.model.pid;
        if d.state != State::Demo {
            let _ = self.tx.send(Ask::Set(pid, c));
        }
    }
}

/// The SVG outline of a kind of device (24×24).
fn glyph(kind: Kind) -> &'static str {
    match kind {
        Kind::Keyboard => "M3 7 H21 V17 H3 Z M6 10 H7 M9 10 H10 M12 10 H13 M15 10 H16 M18 10 H19 M7.5 14 H16.5",
        Kind::Mouse => "M12 3 C8.5 3 6 5.8 6 9.5 V15 C6 18.6 8.6 21 12 21 C15.4 21 18 18.6 18 15 V9.5 C18 5.8 15.5 3 12 3 Z M12 3 V9",
        Kind::Microphone => "M9 4.5 C9 3 10.3 2 12 2 C13.7 2 15 3 15 4.5 V11.5 C15 13.2 13.7 14.5 12 14.5 C10.3 14.5 9 13.2 9 11.5 Z M6 11 C6 14.8 8.7 17.5 12 17.5 C15.3 17.5 18 14.8 18 11 M12 17.5 V21.5 M8.5 21.5 H15.5",
    }
}

/// A shorter name for the sidebar.
fn short_name(d: &Razer) -> &'static str {
    let n = d.model.name;
    let n = n.strip_prefix("Razer ").unwrap_or(n);
    n.split(" (").next().unwrap_or(n)
}

/// The English text of a device's state, and the colour of its dot.
fn state_label(s: &State) -> (&'static str, Color) {
    match s {
        State::Ready => ("Connected", p::OK),
        State::Taken => ("Razer Synapse is using it", p::WARN),
        State::Lost(_) => ("Not answering", p::BAD),
        State::Demo => ("Demo", p::DEMO),
    }
}

/// `[r, g, b]` of hue `h` (0..1) at full saturation.
fn hue_rgb(h: f32) -> RazerRgb {
    let c = Color::hsv(h, 1.0, 1.0);
    [c.r, c.g, c.b]
}

/// The hue of `c` (0..1).
fn rgb_hue(c: RazerRgb) -> f32 {
    let [r, g, b] = c.map(f32::from);
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    if d <= f32::EPSILON {
        return 0.0;
    }
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h / 6.0
}

/// Which of [`EFFECTS`] `e` is.
fn effect_index(e: Option<Effect>) -> Option<usize> {
    Some(match e? {
        Effect::Off => 0,
        Effect::Static(_) => 1,
        Effect::Breathe(..) => 2,
        Effect::Spectrum => 3,
        Effect::Wave(_) => 4,
        Effect::Reactive(..) => 5,
        Effect::Starlight(..) => 6,
        Effect::Custom => return None,
    })
}

/// Effect number `i` of [`EFFECTS`] in colour `c`.
fn effect(i: usize, c: RazerRgb) -> Effect {
    match i {
        0 => Effect::Off,
        1 => Effect::Static(c),
        2 => Effect::Breathe(Some(c), None),
        3 => Effect::Spectrum,
        4 => Effect::Wave(false),
        5 => Effect::Reactive(c, 2),
        _ => Effect::Starlight(Some(c), None, 2),
    }
}

/// Whether effect `i` uses the colour.
fn has_colour(i: usize) -> bool {
    matches!(i, 1 | 2 | 5 | 6)
}

/// DPI ↔ 0..1 on a log scale (so the low end is easy to set), in 50s.
fn dpi_to_t(dpi: u16, max: u16) -> f32 {
    (f32::from(dpi.max(100)) / 100.0).ln() / (f32::from(max) / 100.0).ln()
}

fn t_to_dpi(t: f32, max: u16) -> u16 {
    let v = 100.0 * (f32::from(max) / 100.0).powf(t.clamp(0.0, 1.0));
    ((v / 50.0).round() * 50.0).clamp(100.0, f32::from(max)) as u16
}

/// A setting in row `r`: its name, a slider over `range` and the value
/// with `unit`. Gives the value the mouse asks for while it is held.
fn value_row(
    ui: &mut Ui<'_>,
    n: usize,
    mut r: Rect,
    label: &str,
    (value, range): (f32, (f32, f32)),
    shown: &str,
    accent: Color,
) -> Option<f32> {
    // As wide as the name needs, within reason.
    let label_w = (ui.text_width(label, onest(14.0, 400)).ceil() + 12.0).clamp(LABEL_W, r.w * 0.5);
    let name = r.take_left(label_w);
    ui.label(name, label, onest(14.0, 400), p::TEXT, Align::Start);
    let text = r.take_right(VALUE_W);
    ui.label(text, shown, tektur(14.0, 400), p::DIM, Align::End);
    let bar = Rect::new(r.x + 12.0, r.y + (r.h - 22.0) / 2.0, r.w - 24.0, 22.0);
    let mut t = (value - range.0) / (range.1 - range.0);
    let moved = widgets::slider(ui, id("rz-slider", n), bar, &mut t, true, accent);
    moved.then_some(range.0 + t * (range.1 - range.0))
}

/// A setting with a switch on the right; true when it was flipped.
fn switch_row(
    ui: &mut Ui<'_>,
    n: usize,
    mut r: Rect,
    label: &str,
    on: &mut bool,
    accent: Color,
) -> bool {
    let at = r.take_right(42.0);
    let at = Rect::new(at.x, r.y + (r.h - 24.0) / 2.0, 42.0, 24.0);
    let flipped = widgets::toggle(ui, id("rz-switch", n), at, on, accent);
    ui.label(r, label, onest(14.0, 400), p::TEXT, Align::Start);
    flipped
}

/// A row of chips filling `r`; the one clicked.
fn chips(
    ui: &mut Ui<'_>,
    n: usize,
    r: Rect,
    labels: &[String],
    picked: Option<usize>,
    accent: Color,
    numeric: bool,
) -> Option<usize> {
    let gap = 8.0;
    let w = ((r.w - gap * (labels.len() as f32 - 1.0)) / labels.len() as f32).floor();
    let mut hit = None;
    for (i, s) in labels.iter().enumerate() {
        let c = Rect::new(r.x + i as f32 * (w + gap), r.y, w, r.h);
        if widgets::chip(
            ui,
            id("rz-chip", n * 16 + i),
            c,
            s,
            picked == Some(i),
            accent,
            numeric,
        ) {
            hit = Some(i);
        }
    }
    hit
}

impl Armorium {
    /// Takes the Razer thread's news.
    pub fn razer_news(&mut self, news: News) {
        match news {
            News::Devices(list) => {
                // Keep what only the window knows (the last effect sent).
                let mut list = list;
                for d in &mut list {
                    if let Some(old) = self
                        .razer
                        .devices
                        .iter()
                        .find(|o| o.model.pid == d.model.pid)
                    {
                        d.effect = d.effect.or(old.effect);
                    }
                }
                self.razer.devices = list;
                if let Some(pid) = self.razer.picked {
                    if !self.razer.devices.iter().any(|d| d.model.pid == pid) {
                        self.razer.picked = None;
                    }
                }
            }
            News::Battery {
                pid,
                level,
                charging,
            } => {
                if let Some(d) = self.razer.devices.iter_mut().find(|d| d.model.pid == pid) {
                    d.battery = Some(level);
                    d.charging = Some(charging);
                }
            }
            News::Failed { pid, state, why } => {
                let name = self
                    .razer
                    .devices
                    .iter_mut()
                    .find(|d| d.model.pid == pid)
                    .map_or("Razer", |d| {
                        d.state = state;
                        d.model.name
                    });
                let text = self.tr.tr_arg("{} didn't take the change:", &name) + " " + &why;
                self.say(text, p::WARN.alpha(0.6), 10);
            }
        }
    }

    /// A card for each Razer device, under the headset's.
    pub fn razer_cards(&mut self, ui: &mut Ui<'_>, rows: &mut Stack, accent: Color) {
        for i in 0..self.razer.devices.len() {
            let d = &self.razer.devices[i];
            let (pid, kind, name) = (d.model.pid, d.model.kind, short_name(d));
            let (state, dot) = state_label(&d.state);
            let mut line = self.tr.tr(state).to_owned();
            if let Some(b) = d.battery {
                line = format!("{line} · {b} %");
            }
            let card = rows.row(58.0);
            let picked = !self.settings_open && self.razer.picked == Some(pid);
            let resp = ui.interact(id("rz-card", usize::from(pid)), card);
            if resp.clicked && !picked {
                self.razer.picked = Some(pid);
                self.settings_open = false;
                ui.changed();
            }
            let hover = ui.fade(
                id("rz-card", usize::from(pid)),
                card,
                resp.hovered,
                widgets::HOVER_TIME,
            );
            ui.canvas
                .round(card, 6.0, widgets::plate_fill(), p::EDGE, 1.0);
            ui.canvas
                .round(card, 6.0, p::HOVER.fade(hover), Color::NONE, 0.0);
            if picked {
                ui.canvas.round(
                    Rect::new(card.x, card.y + 12.0, 3.0, card.h - 24.0),
                    1.5,
                    accent,
                    Color::NONE,
                    0.0,
                );
            }
            let thumb = Rect::new(card.x + 10.0, card.y + 8.0, 42.0, 42.0);
            ui.canvas
                .round(thumb, 5.0, widgets::well(), Color::NONE, 0.0);
            let ink = if picked { p::TEXT } else { p::DIM };
            ui.canvas
                .icon(thumb.inset(9.0), glyph(kind), 24.0, ink, 1.6);
            let text_x = thumb.right() + 12.0;
            let text_w = card.right() - text_x - 8.0;
            ui.label(
                Rect::new(text_x, card.y + 10.0, text_w, 20.0),
                name,
                tektur(14.0, 600),
                p::TEXT,
                Align::Start,
            );
            ui.canvas.round(
                Rect::new(text_x, card.y + 35.0, 7.0, 7.0),
                3.5,
                dot,
                Color::NONE,
                0.0,
            );
            ui.label(
                Rect::new(text_x + 14.0, card.y + 29.0, text_w - 14.0, 18.0),
                &line,
                onest(12.0, 400),
                p::DIM,
                Align::Start,
            );
        }
    }

    /// The picked Razer device's page.
    pub fn razer_page(&mut self, ui: &mut Ui<'_>, accent: Color) {
        let Some(d) = self.razer.picked_mut().map(|d| d.clone()) else {
            return;
        };
        let (w, h) = ui.size;
        self.title_bar(ui, 104.0);
        let x = SIDE_W + 32.0;
        ui.label(
            Rect::new(x, 38.0, 600.0, 40.0),
            d.model.name,
            tektur(30.0, 700),
            p::TEXT,
            Align::Start,
        );
        let (state, dot) = state_label(&d.state);
        ui.canvas.round(
            Rect::new(x, 82.0 + 5.0, 8.0, 8.0),
            4.0,
            dot,
            Color::NONE,
            0.0,
        );
        let mut line = self.tr.tr(state).to_owned();
        if let Some((a, b)) = d.firmware {
            line = format!("{line} · {} {a}.{b:02}", self.tr.tr("firmware"));
        }
        if !d.model.checked {
            line = format!("{line} · {}", self.tr.tr("not checked on hardware"));
        }
        let font = onest(13.0, 400);
        let line_w = ui.text_width(&line, font);
        ui.label(
            Rect::new(x + 16.0, 82.0, line_w + 4.0, 18.0),
            &line,
            font,
            p::DIM,
            Align::Start,
        );
        if d.state != State::Demo {
            let s = self.tr.tr("Read again").to_owned();
            if widgets::small_button(ui, id("rz-rescan", 0), (x + 16.0 + line_w + 14.0, 76.0), &s).0
            {
                let _ = self.razer.tx.send(Ask::Rescan);
                ui.changed();
            }
        }
        ui.canvas
            .fill(Rect::new(x, 118.0, w - x - 32.0, 1.0), p::EDGE.alpha(0.7));
        let top = 121.0;

        let view = Rect::new(SIDE_W, top, w - SIDE_W, h - top);
        let mut content_h = 0.0;
        let thumb = ui.scroll(
            id("rz-page", usize::from(d.model.pid)),
            view,
            self.razer.content_h,
            |ui, y| {
                let page = Rect::new(x, y + 18.0, w - SIDE_W - 64.0, 0.0);
                let end = self.razer_body(ui, &d, page, accent);
                content_h = end - y + 8.0;
            },
        );
        crate::scroll_thumb(ui, id("rz-thumb", 0), thumb);
        if (content_h - self.razer.content_h).abs() > 0.5 {
            self.razer.content_h = content_h;
            ui.changed();
        }
    }

    /// The plates of `d`'s page from `page`'s top; returns where they end.
    fn razer_body(&mut self, ui: &mut Ui<'_>, d: &Razer, page: Rect, accent: Color) -> f32 {
        let mut y = page.y;
        if d.state == State::Taken {
            let s = self
                .tr
                .tr("Razer Synapse answers the device in Armorium's place. Quit Synapse (also in the tray) and press \"Read again\".")
                .to_owned();
            let nh = note_height(ui, &s, page.w);
            note(ui, Rect::new(page.x, y, page.w, nh), &s);
            y += nh + GAP;
        }
        let left = Rect::new(page.x, y, ((page.w - 18.0) * 0.55).round(), 0.0);
        let right = Rect::new(
            left.right() + 18.0,
            y,
            page.right() - left.right() - 18.0,
            0.0,
        );
        let (l, r) = match d.model.kind {
            Kind::Keyboard => {
                let l = self.rz_lighting(ui, d, left, accent);
                let r = self.rz_keys(ui, d, right, accent);
                let r = self.rz_keyboard(ui, d, Rect::new(right.x, r + 12.0, right.w, 0.0), accent);
                (l, r)
            }
            Kind::Mouse => {
                let l = self.rz_sensitivity(ui, d, left, accent);
                let r = self.rz_battery(ui, d, right, accent);
                let r = self.rz_tracking(ui, d, Rect::new(right.x, r + 12.0, right.w, 0.0), accent);
                (l, r)
            }
            Kind::Microphone => {
                let l = self.rz_mic(ui, d, left, accent);
                let r = self.rz_mic_later(ui, right, accent);
                (l, r)
            }
        };
        l.max(r)
    }

    /// A plate with only a note, for what couldn't be read.
    fn rz_unread(&mut self, ui: &mut Ui<'_>, at: Rect, title: &str, accent: Color) -> f32 {
        let s = self.tr.tr("Not read from the device.").to_owned();
        let r = Rect::new(at.x, at.y, at.w, 16.0 + 20.0 + ROW_GAP + 18.0 + 20.0);
        widgets::plate(ui, r, accent);
        let t = self.tr.tr(title).to_owned();
        let mut rows = heading(ui, r, &t, ROW_GAP);
        note(ui, rows.row(18.0), &s);
        r.bottom()
    }

    // --- Keyboard -------------------------------------------------------

    fn rz_lighting(&mut self, ui: &mut Ui<'_>, d: &Razer, at: Rect, accent: Color) -> f32 {
        let picked = effect_index(d.effect);
        let colour = picked.is_some_and(has_colour);
        let about = self
            .tr
            .tr_arg("The keyboard keeps its lighting in on-board profile {}. It can't say which effect is on, so none is marked until one is picked here.", &d.profile);
        let inner = at.w - 40.0;
        let about_h = note_height(ui, &about, inner);
        let colour_h = if colour {
            ROW_GAP + 18.0 + ROW_GAP + 30.0
        } else {
            0.0
        };
        let bright_h = if d.brightness.is_some() {
            ROW_GAP + ROW
        } else {
            0.0
        };
        let h = 16.0
            + 20.0
            + ROW_GAP
            + 34.0
            + 8.0
            + 34.0
            + colour_h
            + bright_h
            + ROW_GAP
            + about_h
            + 20.0;
        let r = Rect::new(at.x, at.y, at.w, h);
        widgets::plate(ui, r, accent);
        let s = self.tr.tr("Lighting").to_owned();
        let mut rows = heading(ui, r, &s, ROW_GAP);

        let names: Vec<String> = EFFECTS.iter().map(|e| self.tr.tr(e).to_owned()).collect();
        let first = rows.row(34.0);
        let mut hit = chips(
            ui,
            0,
            first,
            &names[..4],
            picked.filter(|&i| i < 4),
            accent,
            false,
        );
        let mut second = rows.row(34.0);
        second.y -= ROW_GAP - 8.0;
        second.w = (first.w - 24.0) * 3.0 / 4.0 + 16.0;
        if let Some(i) = chips(
            ui,
            1,
            second,
            &names[4..],
            picked.and_then(|i| i.checked_sub(4)),
            accent,
            false,
        ) {
            hit = Some(i + 4);
        }
        if let Some(i) = hit {
            self.razer
                .change(Change::Effect(effect(i, self.razer.colour)));
            ui.changed();
        }

        if colour {
            let i = picked.unwrap_or(1);
            let bar = rows.row(18.0);
            let hue = rgb_hue(self.razer.colour);
            if let Some(h) = widgets::hue_bar(ui, id("rz-hue", 0), bar, hue) {
                let c = hue_rgb(h);
                if c != self.razer.colour {
                    self.razer.colour = c;
                    self.razer.change(Change::Effect(effect(i, c)));
                    ui.changed();
                }
            }
            let sw = rows.row(30.0);
            for (k, s) in SWATCHES.iter().enumerate() {
                let c = [s.r, s.g, s.b];
                let cell = Rect::new(sw.x + k as f32 * 38.0, sw.y, 30.0, 30.0);
                if widgets::swatch(
                    ui,
                    id("rz-swatch", k),
                    cell,
                    Color::rgb(c[0], c[1], c[2]),
                    c == self.razer.colour,
                ) {
                    self.razer.colour = c;
                    self.razer.change(Change::Effect(effect(i, c)));
                    ui.changed();
                }
            }
        }

        if let Some(b) = d.brightness {
            let s = self.tr.tr("Brightness").to_owned();
            let shown = format!("{b} %");
            if let Some(v) = value_row(
                ui,
                0,
                rows.row(ROW),
                &s,
                (f32::from(b), (0.0, 100.0)),
                &shown,
                accent,
            ) {
                let v = v.round() as u8;
                if v != b {
                    self.razer.change(Change::Brightness(v));
                    ui.changed();
                }
            }
        }
        note(ui, rows.row(about_h), &about);
        r.bottom()
    }

    fn rz_keys(&mut self, ui: &mut Ui<'_>, d: &Razer, at: Rect, accent: Color) -> f32 {
        let (Some(keys), Some((mm, other)), Some((rapid, rapid_other))) =
            (&d.keys, d.actuation(), d.rapid())
        else {
            return self.rz_unread(ui, at, "Keys", accent);
        };
        let inner = at.w - 40.0;
        let mut about = self
            .tr
            .tr("Every slider here sets all keys at once.")
            .to_owned();
        if other > 0 || rapid_other > 0 {
            about.push(' ');
            about += &self.tr.tr_arg(
                "Keys with their own values (set in Razer Synapse): {}. Moving a slider replaces them.",
                &other.max(rapid_other),
            );
        }
        let about_h = note_height(ui, &about, inner);
        let rapid_rows = if rapid.on { 2.0 } else { 0.0 };
        let h = 16.0 + 20.0 + (4.0 + rapid_rows) * (ROW_GAP + ROW) + ROW_GAP + about_h + 20.0;
        let r = Rect::new(at.x, at.y, at.w, h);
        widgets::plate(ui, r, accent);
        let s = self.tr.tr("Keys").to_owned();
        let mut rows = heading(ui, r, &s, ROW_GAP);

        let s = self.tr.tr("Actuation point").to_owned();
        let shown = format!("{mm:.2} {}", self.tr.tr("mm"));
        if let Some(v) = value_row(ui, 1, rows.row(ROW), &s, (mm, (0.1, 4.0)), &shown, accent) {
            let v = (v * 20.0).round() / 20.0;
            if (v - mm).abs() > 0.001 {
                self.razer.change(Change::Actuation(v));
                ui.changed();
            }
        }

        let s = self.tr.tr("Rapid Trigger").to_owned();
        let mut on = rapid.on;
        if switch_row(ui, 0, rows.row(ROW), &s, &mut on, accent) {
            self.razer.change(Change::Rapid {
                on,
                up: rapid.up,
                down: rapid.down,
            });
            ui.changed();
        }
        if rapid.on {
            for (n, (label, value)) in [
                ("Release after", rapid.up),
                ("Press again after", rapid.down),
            ]
            .into_iter()
            .enumerate()
            {
                let s = self.tr.tr(label).to_owned();
                let shown = format!("{value:.2} {}", self.tr.tr("mm"));
                if let Some(v) = value_row(
                    ui,
                    2 + n,
                    rows.row(ROW),
                    &s,
                    (value, (0.1, 1.0)),
                    &shown,
                    accent,
                ) {
                    let v = (v * 20.0).round() / 20.0;
                    if (v - value).abs() > 0.001 {
                        let (up, down) = if n == 0 {
                            (v, rapid.down)
                        } else {
                            (rapid.up, v)
                        };
                        self.razer.change(Change::Rapid { on: true, up, down });
                        ui.changed();
                    }
                }
            }
        }

        let s = self.tr.tr("Continuous Rapid Trigger").to_owned();
        let mut on = keys.continuous;
        if switch_row(ui, 1, rows.row(ROW), &s, &mut on, accent) {
            self.razer.change(Change::Continuous(on));
            ui.changed();
        }
        let s = self.tr.tr("Snap Tap (A and D)").to_owned();
        let mut on = keys.snap_tap.0;
        if switch_row(ui, 2, rows.row(ROW), &s, &mut on, accent) {
            self.razer.change(Change::SnapTap(on));
            ui.changed();
        }
        note(ui, rows.row(about_h), &about);
        r.bottom()
    }

    fn rz_keyboard(&mut self, ui: &mut Ui<'_>, d: &Razer, at: Rect, accent: Color) -> f32 {
        let n = usize::from(d.game_mode.is_some()) + usize::from(d.macro_led.is_some());
        if n == 0 {
            return at.y - 12.0;
        }
        let h = 16.0 + 20.0 + n as f32 * (ROW_GAP + ROW) + 20.0;
        let r = Rect::new(at.x, at.y, at.w, h);
        widgets::plate(ui, r, accent);
        let s = self.tr.tr("Keyboard").to_owned();
        let mut rows = heading(ui, r, &s, ROW_GAP);
        if let Some(mut on) = d.game_mode {
            let s = self.tr.tr("Game mode").to_owned();
            if switch_row(ui, 3, rows.row(ROW), &s, &mut on, accent) {
                self.razer.change(Change::GameMode(on));
                ui.changed();
            }
        }
        if let Some(mut on) = d.macro_led {
            let s = self.tr.tr("Macro indicator").to_owned();
            if switch_row(ui, 4, rows.row(ROW), &s, &mut on, accent) {
                self.razer.change(Change::MacroLed(on));
                ui.changed();
            }
        }
        r.bottom()
    }

    // --- Mouse ----------------------------------------------------------

    fn rz_sensitivity(&mut self, ui: &mut Ui<'_>, d: &Razer, at: Rect, accent: Color) -> f32 {
        let Some((active, list)) = d.stages.clone() else {
            return self.rz_unread(ui, at, "Sensitivity", accent);
        };
        let max = d.model.dpi_max.max(200);
        let about = self
            .tr
            .tr("A stage is picked here and with the button under the wheel; the slider changes the stage that is on.")
            .to_owned();
        let inner = at.w - 40.0;
        let about_h = note_height(ui, &about, inner);
        let poll = d.poll.is_some();
        let h = 16.0
            + 20.0
            + ROW_GAP
            + 18.0
            + 8.0
            + 34.0
            + ROW_GAP
            + ROW
            + ROW_GAP
            + 30.0
            + if poll {
                ROW_GAP + 18.0 + 8.0 + 34.0
            } else {
                0.0
            }
            + ROW_GAP
            + about_h
            + 20.0;
        let r = Rect::new(at.x, at.y, at.w, h);
        widgets::plate(ui, r, accent);
        let s = self.tr.tr("Sensitivity").to_owned();
        let mut rows = heading(ui, r, &s, ROW_GAP);

        let s = self.tr.tr("DPI stages").to_owned();
        ui.label(rows.row(18.0), &s, onest(13.0, 600), p::DIM, Align::Start);
        let mut chip_row = rows.row(34.0);
        chip_row.y -= ROW_GAP - 8.0;
        let labels: Vec<String> = list.iter().map(u16::to_string).collect();
        if let Some(i) = chips(
            ui,
            2,
            chip_row,
            &labels,
            Some(usize::from(active) - 1),
            accent,
            true,
        ) {
            self.razer.change(Change::Stages {
                active: i as u8 + 1,
                list: list.clone(),
            });
            ui.changed();
        }

        let i = usize::from(active) - 1;
        let dpi = list.get(i).copied().unwrap_or(800);
        let s = self.tr.tr("DPI").to_owned();
        let set = |v: u16| {
            let mut l = list.clone();
            l[i] = v.clamp(100, max);
            Change::Stages { active, list: l }
        };
        if let Some(t) = value_row(
            ui,
            4,
            rows.row(ROW),
            &s,
            (dpi_to_t(dpi, max), (0.0, 1.0)),
            &dpi.to_string(),
            accent,
        ) {
            let v = t_to_dpi(t, max);
            if v != dpi {
                self.razer.change(set(v));
                ui.changed();
            }
        }
        let steps = rows.row(30.0);
        let mut bx = steps.x + LABEL_W;
        for (n, delta) in [-50i32, 50].into_iter().enumerate() {
            let label = if delta < 0 { "−50" } else { "+50" };
            let (clicked, b) = widgets::small_button(ui, id("rz-step", n), (bx, steps.y), label);
            bx = b.right() + 8.0;
            if clicked {
                let v = (i32::from(dpi) + delta).clamp(100, i32::from(max)) as u16;
                self.razer.change(set(v));
                ui.changed();
            }
        }

        if let Some(hz) = d.poll {
            let s = self.tr.tr("Polling rate").to_owned();
            ui.label(rows.row(18.0), &s, onest(13.0, 600), p::DIM, Align::Start);
            let mut chip_row = rows.row(34.0);
            chip_row.y -= ROW_GAP - 8.0;
            let rates = [125u16, 500, 1000];
            let labels: Vec<String> = rates.iter().map(|r| format!("{r} Hz")).collect();
            let picked = rates.iter().position(|&r| r == hz);
            if let Some(i) = chips(ui, 3, chip_row, &labels, picked, accent, true) {
                self.razer.change(Change::Poll(rates[i]));
                ui.changed();
            }
        }
        note(ui, rows.row(about_h), &about);
        r.bottom()
    }

    fn rz_battery(&mut self, ui: &mut Ui<'_>, d: &Razer, at: Rect, accent: Color) -> f32 {
        let n = 1 + usize::from(d.idle.is_some()) + usize::from(d.low_battery.is_some());
        let h = 16.0 + 20.0 + n as f32 * (ROW_GAP + ROW) + 20.0;
        let r = Rect::new(at.x, at.y, at.w, h);
        widgets::plate(ui, r, accent);
        let s = self.tr.tr("Battery and sleep").to_owned();
        let mut rows = heading(ui, r, &s, ROW_GAP);

        let mut row = rows.row(ROW);
        let s = self.tr.tr("Battery").to_owned();
        ui.label(
            row.take_left(LABEL_W),
            &s,
            onest(14.0, 400),
            p::TEXT,
            Align::Start,
        );
        let level = match (d.battery, d.charging) {
            (Some(b), Some(true)) => format!("{b} % · {}", self.tr.tr("charging")),
            (Some(b), _) => format!("{b} %"),
            _ => "—".to_owned(),
        };
        let ink = match d.battery {
            Some(b) if b <= d.low_battery.unwrap_or(15) => p::WARN,
            _ => p::TEXT,
        };
        ui.label(row, &level, tektur(14.0, 500), ink, Align::Start);

        if let Some(idle) = d.idle {
            let s = self.tr.tr("Sleep after").to_owned();
            let shown = if idle % 60 == 0 {
                format!("{} {}", idle / 60, self.tr.tr("min"))
            } else {
                format!("{} {}", number(f32::from(idle) / 60.0), self.tr.tr("min"))
            };
            let range = (60.0, 900.0);
            if let Some(v) = value_row(
                ui,
                5,
                rows.row(ROW),
                &s,
                (f32::from(idle), range),
                &shown,
                accent,
            ) {
                let v = ((v / 30.0).round() * 30.0) as u16;
                if v != idle {
                    self.razer.change(Change::Idle(v));
                    ui.changed();
                }
            }
        }
        if let Some(low) = d.low_battery {
            let s = self.tr.tr("Low-battery warning").to_owned();
            let shown = format!("{low} %");
            if let Some(v) = value_row(
                ui,
                6,
                rows.row(ROW),
                &s,
                (f32::from(low), (5.0, 50.0)),
                &shown,
                accent,
            ) {
                let v = v.round() as u8;
                if v != low {
                    self.razer.change(Change::LowBattery(v));
                    ui.changed();
                }
            }
        }
        r.bottom()
    }

    fn rz_tracking(&mut self, ui: &mut Ui<'_>, d: &Razer, at: Rect, accent: Color) -> f32 {
        let Some(t) = d.tracking else {
            return self.rz_unread(ui, at, "Lift-off distance", accent);
        };
        let (picked, about) = match t {
            Tracking::Symmetric(n) => (
                Some(usize::from(n.clamp(1, 3)) - 1),
                self.tr
                    .tr("How high the mouse can be lifted before the sensor stops tracking.")
                    .to_owned(),
            ),
            Tracking::Asymmetric { lift_off, landing } => (
                None,
                self.tr.tr_arg(
                    "Separate lift-off and landing distances are set (from Razer Synapse: {}). Armorium can't set those yet; picking a level here replaces them.",
                    &format!("{lift_off} / {landing}"),
                ),
            ),
        };
        let inner = at.w - 40.0;
        let about_h = note_height(ui, &about, inner);
        let h = 16.0 + 20.0 + ROW_GAP + 34.0 + ROW_GAP + about_h + 20.0;
        let r = Rect::new(at.x, at.y, at.w, h);
        widgets::plate(ui, r, accent);
        let s = self.tr.tr("Lift-off distance").to_owned();
        let mut rows = heading(ui, r, &s, ROW_GAP);
        let labels: Vec<String> = ["Low", "Medium", "High"]
            .iter()
            .map(|s| self.tr.tr(s).to_owned())
            .collect();
        if let Some(i) = chips(ui, 4, rows.row(34.0), &labels, picked, accent, false) {
            self.razer.change(Change::Tracking(i as u8 + 1));
            ui.changed();
        }
        note(ui, rows.row(about_h), &about);
        r.bottom()
    }

    // --- Microphone -----------------------------------------------------

    fn rz_mic(&mut self, ui: &mut Ui<'_>, d: &Razer, at: Rect, accent: Color) -> f32 {
        let Some(m) = d.mic else {
            return self.rz_unread(ui, at, "Microphone", accent);
        };
        let h = 16.0 + 20.0 + 4.0 * (ROW_GAP + ROW) + 2.0 * (ROW_GAP + 18.0 + 8.0 + 34.0) + 20.0;
        let r = Rect::new(at.x, at.y, at.w, h);
        widgets::plate(ui, r, accent);
        let s = self.tr.tr("Microphone").to_owned();
        let mut rows = heading(ui, r, &s, ROW_GAP);
        let mut next = m;

        let s = self.tr.tr("Gain").to_owned();
        let shown = format!("{}", m.gain);
        if let Some(v) = value_row(
            ui,
            7,
            rows.row(ROW),
            &s,
            (f32::from(m.gain), (0.0, 100.0)),
            &shown,
            accent,
        ) {
            next.gain = v.round() as u8;
        }
        let s = self.tr.tr("Mute").to_owned();
        switch_row(ui, 5, rows.row(ROW), &s, &mut next.mute, accent);
        let s = self.tr.tr("Low cut").to_owned();
        switch_row(ui, 6, rows.row(ROW), &s, &mut next.high_pass, accent);
        let s = self.tr.tr("Peak indicator").to_owned();
        switch_row(ui, 7, rows.row(ROW), &s, &mut next.peak, accent);

        let s = self.tr.tr("Gain control").to_owned();
        ui.label(rows.row(18.0), &s, onest(13.0, 600), p::DIM, Align::Start);
        let mut chip_row = rows.row(34.0);
        chip_row.y -= ROW_GAP - 8.0;
        let labels: Vec<String> = ["Off", "Limiter", "Auto gain"]
            .iter()
            .map(|s| self.tr.tr(s).to_owned())
            .collect();
        let picked = if m.limiter {
            1
        } else if m.auto_gain {
            2
        } else {
            0
        };
        if let Some(i) = chips(ui, 5, chip_row, &labels, Some(picked), accent, false) {
            (next.limiter, next.auto_gain) = (i == 1, i == 2);
        }

        let s = self.tr.tr("The dial turns").to_owned();
        ui.label(rows.row(18.0), &s, onest(13.0, 600), p::DIM, Align::Start);
        let mut chip_row = rows.row(34.0);
        chip_row.y -= ROW_GAP - 8.0;
        let labels: Vec<String> = ["Headphone volume", "Microphone gain"]
            .iter()
            .map(|s| self.tr.tr(s).to_owned())
            .collect();
        if let Some(i) = chips(
            ui,
            6,
            chip_row,
            &labels,
            Some(usize::from(m.dial.min(1))),
            accent,
            false,
        ) {
            next.dial = i as u8;
        }

        if next != m {
            self.razer.change(Change::Mic(next));
            ui.changed();
        }
        r.bottom()
    }

    fn rz_mic_later(&mut self, ui: &mut Ui<'_>, at: Rect, accent: Color) -> f32 {
        let s = self
            .tr
            .tr("Headphone volume, hearing yourself and the sample rate go through Windows' sound settings; the microphone's lighting comes later.")
            .to_owned();
        let inner = at.w - 40.0;
        let nh = note_height(ui, &s, inner);
        let r = Rect::new(at.x, at.y, at.w, 16.0 + 20.0 + ROW_GAP + nh + 20.0);
        widgets::plate(ui, r, accent);
        let t = self.tr.tr("Not here yet").to_owned();
        let mut rows = heading(ui, r, &t, ROW_GAP);
        note(ui, rows.row(nh), &s);
        r.bottom()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpi_scale_round_trips() {
        for dpi in [100u16, 400, 800, 1600, 6500, 30000] {
            assert_eq!(t_to_dpi(dpi_to_t(dpi, 35_000), 35_000), dpi);
        }
    }

    #[test]
    fn hue_of_primaries() {
        assert!(rgb_hue([255, 0, 0]).abs() < 1e-3);
        assert!((rgb_hue([0, 255, 0]) - 1.0 / 3.0).abs() < 1e-3);
        assert_eq!(hue_rgb(0.0), [255, 0, 0]);
    }

    #[test]
    fn effects_round_trip() {
        for i in 0..EFFECTS.len() {
            assert_eq!(effect_index(Some(effect(i, [1, 2, 3]))), Some(i));
        }
    }
}
