//! Armorium's controls, drawn with the toolkit: armour plates, chips,
//! sliders, toggles. They draw and report input; the page decides.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use armorium_ui::{Align, Color, Done, Font, Id, Key, Rect, Stroke, TextEdit, Ui};

/// The window's colours (the same as the Slint window's `Palette`).
pub mod palette {
    use armorium_ui::Color;
    pub const BG: Color = Color::hex(0x1B_1D22);
    pub const SIDE: Color = Color::hex(0x16_181C);
    pub const PLATE: Color = Color::hex(0x23_262D);
    pub const EDGE: Color = Color::hex(0x3A_3F49);
    pub const TEXT: Color = Color::hex(0xE8_EAED);
    pub const DIM: Color = Color::hex(0x8A_909C);
    pub const FAINT: Color = Color::hex(0x56_5C67);
    pub const OK: Color = Color::hex(0x4A_DE80);
    pub const WARN: Color = Color::hex(0xF5_A524);
    pub const BAD: Color = Color::hex(0xF2_545B);
    pub const HOVER: Color = Color::hexa(0xFFFF_FF0C);
    pub const WELL: Color = Color::hex(0x15_171B);
    pub const DEMO: Color = Color::hex(0x60_A5FA);
}
use palette as p;

/// How long a hover highlight takes to fade in or out.
pub const HOVER_TIME: Duration = Duration::from_millis(110);
/// How long a switch takes to flip, a chip to light up.
pub const SWITCH_TIME: Duration = Duration::from_millis(120);

/// Whether the desktop shows through the window (Acrylic / Mica): the
/// surfaces below are then translucent, as in the Slint window's `Theme`.
static GLASS: AtomicBool = AtomicBool::new(false);

pub fn set_glass(on: bool) {
    GLASS.store(on, Ordering::Relaxed);
}

fn glass() -> bool {
    GLASS.load(Ordering::Relaxed)
}

/// The window's background (almost clear over glass, so clicks still land).
pub fn bg() -> Color {
    if glass() {
        Color::hexa(0x0000_000D)
    } else {
        p::BG
    }
}

/// The sidebar.
pub fn side() -> Color {
    if glass() {
        Color::hexa(0x1416_1AA6)
    } else {
        p::SIDE
    }
}

/// Plates and cards.
pub fn plate_fill() -> Color {
    if glass() {
        Color::hexa(0x2326_2DC4)
    } else {
        p::PLATE
    }
}

/// Wells: fields, thumbnails.
pub fn well() -> Color {
    if glass() {
        Color::hexa(0x1517_1B99)
    } else {
        p::WELL
    }
}

/// Body text.
pub const fn onest(size: f32, weight: u16) -> Font {
    Font::new("Onest", size, weight)
}

/// Headings, numbers, names.
pub const fn tektur(size: f32, weight: u16) -> Font {
    Font::new("Tektur", size, weight)
}

/// 24x24 line icons (our own drawings).
pub mod icons {
    pub const MENU: &str = "M4 7 H20 M4 12 H20 M4 17 H20";
    pub const SETTINGS: &str = "M 19.0 10.4 L 21.7 10.7 L 21.7 13.3 L 19.0 13.6 L 18.1 15.9 L 19.8 18.0 L 18.0 19.8 L 15.9 18.1 L 13.6 19.0 L 13.3 21.7 L 10.7 21.7 L 10.4 19.0 L 8.1 18.1 L 6.0 19.8 L 4.2 18.0 L 5.9 15.9 L 5.0 13.6 L 2.3 13.3 L 2.3 10.7 L 5.0 10.4 L 5.9 8.1 L 4.2 6.0 L 6.0 4.2 L 8.1 5.9 L 10.4 5.0 L 10.7 2.3 L 13.3 2.3 L 13.6 5.0 L 15.9 5.9 L 18.0 4.2 L 19.8 6.0 L 18.1 8.1 Z M12 9 C13.7 9 15 10.3 15 12 C15 13.7 13.7 15 12 15 C10.3 15 9 13.7 9 12 C9 10.3 10.3 9 12 9 Z";
    pub const MINIMIZE: &str = "M6 12 H18";
    pub const MAXIMIZE: &str = "M6.5 6.5 H17.5 V17.5 H6.5 Z";
    pub const RESTORE: &str = "M8.5 8.5 H17.5 V17.5 H8.5 Z M6.5 15.5 V6.5 H15.5";
    pub const CLOSE: &str = "M6.5 6.5 L17.5 17.5 M17.5 6.5 L6.5 17.5";
    pub const DOWN: &str = "M7 10 L12 15 L17 10";
    pub const TICK: &str = "M6 12.5 L10.5 17 L18 8";
    /// Armorium's emblem in a 100x100 box: a shield with a chevron "A".
    pub const EMBLEM: &str =
        "M50 6 L88 20 L83 64 L50 94 L17 64 L12 20 Z M32 72 L50 28 L68 72 M40 56 H60";
}

/// Rows stacked from the top of a column.
pub struct Stack {
    area: Rect,
    gap: f32,
    first: bool,
}

impl Stack {
    pub fn new(area: Rect, gap: f32) -> Self {
        Self {
            area,
            gap,
            first: true,
        }
    }

    /// Left edge of the rows.
    pub fn left(&self) -> f32 {
        self.area.x
    }

    /// The next row, `h` pixels high.
    pub fn row(&mut self, h: f32) -> Rect {
        if !std::mem::take(&mut self.first) {
            self.area.take_top(self.gap);
        }
        self.area.take_top(h)
    }
}

/// An armour plate: a graphite panel with its top-right corner cut off;
/// the cut carries a short stroke in the lighting colour.
pub fn plate(ui: &mut Ui<'_>, r: Rect, accent: Color) {
    if !ui.canvas.sees(r) {
        return;
    }
    const CUT: f32 = 18.0;
    let (x0, y0, x1, y1) = (r.x + 0.5, r.y + 0.5, r.right() - 0.5, r.bottom() - 0.5);
    ui.canvas.polygon(
        &[(x0, y0), (x1 - CUT, y0), (x1, y0 + CUT), (x1, y1), (x0, y1)],
        plate_fill(),
        p::EDGE,
        1.0,
    );
    ui.canvas.polyline(
        &[
            (x1 - CUT - 14.0, y0),
            (x1 - CUT, y0),
            (x1, y0 + CUT),
            (x1, y0 + CUT + 14.0),
        ],
        accent,
        1.6,
    );
}

/// A choice button.
pub fn chip(
    ui: &mut Ui<'_>,
    id: Id,
    r: Rect,
    label: &str,
    selected: bool,
    accent: Color,
    numeric: bool,
) -> bool {
    let resp = ui.interact(id, r);
    let hover = ui.fade(id, r, resp.hovered, HOVER_TIME);
    let lit = ui.fade(!id, r, selected, SWITCH_TIME);
    let fill = Color::hexa(0xFFFF_FF08)
        .mix(Color::hexa(0xFFFF_FF12), hover)
        .mix(accent.alpha(0.16), lit);
    let line = Color::hexa(0xFFFF_FF0F).mix(accent.alpha(0.9), lit);
    ui.canvas.round(r, 6.0, fill, line, 1.0);
    let font = match (numeric, selected) {
        (true, true) => tektur(13.0, 600),
        (true, false) => tektur(13.0, 500),
        (false, true) => onest(13.0, 600),
        (false, false) => onest(13.0, 500),
    };
    let ink = p::DIM.mix(p::TEXT, lit);
    ui.label(r.inset(3.0), label, font, ink, Align::Center);
    resp.clicked
}

/// The main action of a plate: a light filled button.
pub fn action_button(ui: &mut Ui<'_>, id: Id, r: Rect, label: &str, enabled: bool) -> bool {
    let resp = if enabled {
        ui.interact(id, r)
    } else {
        armorium_ui::Response::default()
    };
    let hover = ui.fade(id, r, resp.hovered, HOVER_TIME);
    let fill = if !enabled {
        Color::hexa(0xFFFF_FF0D)
    } else if resp.held {
        Color::hex(0xC9_CCD1)
    } else {
        p::TEXT.mix(Color::WHITE, hover)
    };
    ui.canvas.round(r, 6.0, fill, Color::NONE, 0.0);
    let ink = if enabled { p::WELL } else { p::FAINT };
    ui.label(r, label, onest(14.0, 600), ink, Align::Center);
    resp.clicked
}

/// A small button next to a line of text; as wide as its label.
pub fn small_button(ui: &mut Ui<'_>, id: Id, at: (f32, f32), label: &str) -> (bool, Rect) {
    let font = onest(13.0, 600);
    let r = Rect::new(at.0, at.1, ui.text_width(label, font).ceil() + 26.0, 30.0);
    let resp = ui.interact(id, r);
    let hover = ui.fade(id, r, resp.hovered, HOVER_TIME);
    let fill = if resp.held {
        Color::hexa(0xFFFF_FF1F)
    } else {
        Color::hexa(0xFFFF_FF0A).mix(Color::hexa(0xFFFF_FF14), hover)
    };
    ui.canvas.round(r, 6.0, fill, Color::hexa(0xFFFF_FF24), 1.0);
    ui.label(r, label, font, p::TEXT, Align::Center);
    (resp.clicked, r)
}

/// A button showing a key combination (`keys`). A click makes it listen
/// (it shows `prompt`); it then gives every key pressed with its
/// modifiers until the app takes the keyboard back with `ui.focus(None)`,
/// the user presses Escape or clicks elsewhere.
pub fn key_capture(
    ui: &mut Ui<'_>,
    id: Id,
    at: (f32, f32),
    (keys, prompt): (&str, &str),
    accent: Color,
) -> (Option<Stroke>, Rect) {
    let font = tektur(13.0, 400);
    let listening = ui.focused(id);
    let text = if listening { prompt } else { keys };
    // As wide as the wider of its two texts: listening moves nothing.
    let widest = ui.text_width(keys, font).max(ui.text_width(prompt, font));
    let w = (widest.ceil() + 26.0).max(140.0);
    let r = Rect::new(at.0, at.1, w, 30.0);
    let resp = ui.interact(id, r);
    if resp.clicked && !listening {
        ui.focus(Some(id));
        ui.changed();
    }
    let mut stroke = None;
    if listening {
        if ui.input.keys.contains(&Key::Escape) {
            ui.focus(None);
            ui.changed();
        } else {
            stroke = ui.input.strokes.first().cloned();
        }
    }
    let hover = ui.fade(id, r, resp.hovered, HOVER_TIME);
    let (fill, line) = if listening {
        (accent.alpha(0.18), accent)
    } else {
        (
            Color::hexa(0xFFFF_FF0A).mix(Color::hexa(0xFFFF_FF14), hover),
            Color::hexa(0xFFFF_FF24),
        )
    };
    ui.canvas.round(r, 6.0, fill, line, 1.0);
    ui.label(r, text, font, p::TEXT, Align::Center);
    (stroke, r)
}

/// How far along `r` the mouse is, 0.0-1.0.
fn along(ui: &Ui<'_>, r: Rect, knob: f32) -> f32 {
    // The knob's centre travels from half a knob in from the left to half
    // a knob in from the right: it stays under the mouse.
    ((ui.input.mouse.0 - r.x - knob / 2.0) / (r.w - knob)).clamp(0.0, 1.0)
}

/// A horizontal 0..1 slider; true when the value changed.
pub fn slider(
    ui: &mut Ui<'_>,
    id: Id,
    r: Rect,
    value: &mut f32,
    enabled: bool,
    accent: Color,
) -> bool {
    let mut changed = false;
    if enabled {
        let resp = ui.interact(id, r);
        if resp.held {
            let v = along(ui, r, 14.0);
            changed = (v - *value).abs() > f32::EPSILON;
            *value = v;
        }
    }
    let track = Rect::new(r.x, r.y + (r.h - 4.0) / 2.0, r.w, 4.0);
    ui.canvas
        .round(track, 2.0, Color::hexa(0xFFFF_FF14), Color::NONE, 0.0);
    let fill = Rect::new(track.x, track.y, 7.0 + *value * (r.w - 14.0), 4.0);
    let ink = if enabled { accent } else { p::FAINT };
    ui.canvas.round(fill, 2.0, ink, Color::NONE, 0.0);
    let knob = Rect::new(
        r.x + *value * (r.w - 14.0),
        r.y + (r.h - 14.0) / 2.0,
        14.0,
        14.0,
    );
    let ink = if enabled { p::TEXT } else { p::FAINT };
    ui.canvas.round(knob, 7.0, ink, p::PLATE, 3.0);
    changed
}

/// The rainbow bar; gives the picked hue while the mouse is held on it.
pub fn hue_bar(ui: &mut Ui<'_>, id: Id, r: Rect, hue: f32) -> Option<f32> {
    let resp = ui.interact(id, Rect::new(r.x, r.y - 4.0, r.w, r.h + 8.0));
    let stops: Vec<(f32, Color)> = (0..=6)
        .map(|i| (i as f32 / 6.0, Color::hsv(i as f32 / 6.0, 1.0, 1.0)))
        .collect();
    ui.canvas.round_gradient(r, r.h / 2.0, &stops);
    let knob = Rect::new(r.x + hue * (r.w - 18.0), r.y - 2.0, 18.0, 18.0);
    ui.canvas.round(
        knob.inset(-1.5),
        10.5,
        Color::NONE,
        Color::hexa(0x0000_0055),
        1.5,
    );
    ui.canvas.round(knob, 9.0, Color::NONE, Color::WHITE, 3.0);
    resp.held.then(|| along(ui, r, 18.0))
}

/// An on/off switch; true when it was flipped.
pub fn toggle(ui: &mut Ui<'_>, id: Id, r: Rect, on: &mut bool, accent: Color) -> bool {
    let resp = ui.interact(id, r);
    if resp.clicked {
        *on = !*on;
    }
    let t = ui.fade(id, r, *on, SWITCH_TIME);
    let fill = Color::hexa(0xFFFF_FF1A).mix(accent, t);
    ui.canvas.round(r, r.h / 2.0, fill, Color::NONE, 0.0);
    let x = r.x + 3.0 + (r.w - 24.0) * t;
    let ink = p::DIM.mix(p::WELL, t);
    ui.canvas.round(
        Rect::new(x, r.y + 3.0, 18.0, 18.0),
        9.0,
        ink,
        Color::NONE,
        0.0,
    );
    resp.clicked
}

/// A tick box with its label at `at`; true when it was flipped. Returns
/// the area it took too.
pub fn check(
    ui: &mut Ui<'_>,
    id: Id,
    at: (f32, f32),
    label: &str,
    on: &mut bool,
    accent: Color,
) -> (bool, Rect) {
    let font = onest(13.0, 500);
    let r = Rect::new(
        at.0,
        at.1,
        18.0 + 8.0 + ui.text_width(label, font).ceil() + 4.0,
        26.0,
    );
    let resp = ui.interact(id, r);
    if resp.clicked {
        *on = !*on;
    }
    let t = ui.fade(id, r, *on, SWITCH_TIME);
    let hover = ui.fade(!id, r, resp.hovered, HOVER_TIME);
    let tick = Rect::new(r.x, r.y + 4.0, 18.0, 18.0);
    let fill = Color::hexa(0xFFFF_FF0A)
        .mix(Color::hexa(0xFFFF_FF16), hover)
        .mix(accent, t);
    let line = p::FAINT.mix(accent, t);
    ui.canvas.round(tick, 4.0, fill, line, 1.0);
    if t > 0.01 {
        ui.canvas
            .icon(tick, icons::TICK, 24.0, p::WELL.fade(t), 2.4);
    }
    let text = Rect::new(tick.right() + 8.0, r.y, r.w - 26.0, r.h);
    ui.label(text, label, font, p::DIM.mix(p::TEXT, t), Align::Start);
    (resp.clicked, r)
}

/// A one-line text field. `text` is what it shows while it isn't edited;
/// `edit` is the app's one editing buffer (the field being typed in and
/// its text so far). A click starts editing; Enter, or a click anywhere
/// else, gives the new text; Escape drops it. While editing, a click puts
/// the caret, a double click selects everything.
pub fn field(
    ui: &mut Ui<'_>,
    id: Id,
    r: Rect,
    (text, placeholder): (&str, &str),
    edit: &mut Option<(Id, TextEdit)>,
    accent: Color,
) -> Option<String> {
    /// Longest text a field takes.
    const MAX_CHARS: usize = 120;
    let at = Rect::new(r.x + 10.0, r.y, r.w - 20.0, r.h);
    let font = onest(14.0, 400);
    let resp = ui.interact(id, r);
    if resp.clicked && !ui.focused(id) {
        ui.focus(Some(id));
        *edit = Some((id, TextEdit::new(text)));
        ui.changed();
    } else if let Some((_, e)) = edit.as_mut().filter(|(e, _)| *e == id) {
        if resp.double {
            e.select_all();
            ui.changed();
        } else if resp.pressed {
            let i = caret_at(ui, &e.text, font, ui.input.mouse.0 - at.x);
            e.set_caret(i);
            ui.changed();
        }
    }
    let mut done = None;
    if edit.as_ref().is_some_and(|(e, _)| *e == id) {
        let mut result = (!ui.focused(id)).then_some(Done::Enter);
        if let Some((_, e)) = edit.as_mut().filter(|_| result.is_none()) {
            let before = e.clone();
            result = e.apply(ui.input, MAX_CHARS, Some);
            if *e != before {
                ui.changed();
            }
        }
        if let Some(result) = result {
            done = edit
                .take()
                .map(|(_, e)| e.text)
                .filter(|_| result == Done::Enter);
            ui.focus(None);
            ui.changed();
        }
    }
    let typed = edit.as_ref().filter(|(e, _)| *e == id).map(|(_, e)| e);
    let line = if typed.is_some() {
        accent.alpha(0.9)
    } else {
        p::EDGE
    };
    ui.canvas.round(r, 6.0, well(), line, 1.0);
    let shown = typed.map_or(text, |e| e.text.as_str());
    if shown.is_empty() && typed.is_none() {
        ui.label(at, placeholder, font, p::FAINT, Align::Start);
    } else {
        if typed.is_some_and(TextEdit::all_selected) {
            let w = ui.text_width(shown, font).min(at.w);
            ui.canvas.fill(
                Rect::new(at.x - 1.0, r.y + 7.0, w + 2.0, r.h - 14.0),
                accent.alpha(0.35),
            );
        }
        ui.label(at, shown, font, p::TEXT, Align::Start);
    }
    if let Some(e) = typed.filter(|e| !e.all_selected()) {
        let x = at.x + ui.text_width(e.before_caret(), font).min(at.w) + 1.0;
        ui.canvas
            .fill(Rect::new(x.round(), r.y + 8.0, 1.0, r.h - 16.0), p::TEXT);
    }
    done
}

/// The character before which a click `x` from the start of `text` puts
/// the caret: the nearest gap between characters.
pub fn caret_at(ui: &mut Ui<'_>, text: &str, font: Font, x: f32) -> usize {
    let mut prev = 0.0;
    for (i, (b, c)) in text.char_indices().enumerate() {
        let next = ui.text_width(&text[..b + c.len_utf8()], font);
        if x < (prev + next) / 2.0 {
            return i;
        }
        prev = next;
    }
    text.chars().count()
}

/// A colour to pick with one click.
pub fn swatch(ui: &mut Ui<'_>, id: Id, r: Rect, c: Color, selected: bool) -> bool {
    let resp = ui.interact(id, r);
    let line = if selected { Color::WHITE } else { Color::NONE };
    ui.canvas.round(r, 6.0, c, line, 2.0);
    resp.clicked
}

/// A square button with a line icon (title bar, sidebar).
pub fn icon_button(ui: &mut Ui<'_>, id: Id, r: Rect, icon: &str, size: f32, danger: bool) -> bool {
    let resp = ui.interact(id, r);
    let hover = ui.fade(id, r, resp.hovered, HOVER_TIME);
    let (fill, ink) = if danger {
        (Color::hex(0xE8_1123), p::TEXT)
    } else {
        (p::HOVER, if size < 20.0 { p::TEXT } else { p::DIM })
    };
    let (fill, ink) = (fill.fade(hover), p::DIM.mix(ink, hover));
    let radius = if size < 20.0 { 0.0 } else { 6.0 };
    ui.canvas.round(r, radius, fill, Color::NONE, 0.0);
    let glyph = Rect::new(
        r.x + (r.w - size) / 2.0,
        r.y + (r.h - size) / 2.0,
        size,
        size,
    );
    let weight = if size < 20.0 { 1.3 } else { 1.7 };
    ui.canvas.icon(glyph, icon, 24.0, ink, weight);
    resp.clicked
}

/// A box showing the picked item of a list; a click opens the list
/// ([`combo_list`], drawn at the end of the frame).
pub fn combo(ui: &mut Ui<'_>, id: Id, r: Rect, label: &str) {
    let resp = ui.interact(id, r);
    if resp.clicked {
        ui.open_popup(id, r);
    }
    let open = ui.popup_open(id);
    let hover = ui.fade(id, r, open || resp.hovered, HOVER_TIME);
    let line = p::EDGE.mix(p::FAINT, hover);
    ui.canvas.round(r, 6.0, well(), line, 1.0);
    let mut text = r.inset(1.0);
    text.take_left(10.0);
    let arrow = text.take_right(26.0);
    ui.label(text, label, onest(13.0, 400), p::TEXT, Align::Start);
    ui.canvas.icon(
        Rect::new(arrow.x + 2.0, arrow.y + (arrow.h - 18.0) / 2.0, 18.0, 18.0),
        icons::DOWN,
        24.0,
        p::DIM,
        1.6,
    );
}

/// One row of a [`menu`].
pub struct MenuItem {
    /// The text.
    pub label: String,
    /// Marked with the accent (the loaded one).
    pub selected: bool,
    /// Greyed out and not clickable when false.
    pub enabled: bool,
    /// A dividing line above the row.
    pub line_before: bool,
}

impl MenuItem {
    /// A plain, clickable row.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            selected: false,
            enabled: true,
            line_before: false,
        }
    }
}

/// The open menu `id` (opened with `ui.open_popup`), under the right end
/// of what opened it and at least `min_w` wide: call after everything else
/// is drawn. The index of the row clicked; the menu closes then.
pub fn menu(
    ui: &mut Ui<'_>,
    id: Id,
    items: &[MenuItem],
    min_w: f32,
    accent: Color,
) -> Option<usize> {
    const ROW: f32 = 32.0;
    const LINE: f32 = 9.0;
    let anchor = ui.popup(id)?;
    let font = onest(13.0, 400);
    let widest = items
        .iter()
        .map(|it| ui.text_width(&it.label, font))
        .fold(0.0, f32::max);
    let w = (widest + 36.0).max(min_w).min(ui.size.0 - 16.0);
    let h = items
        .iter()
        .map(|it| if it.line_before { ROW + LINE } else { ROW })
        .sum::<f32>()
        + 12.0;
    let x = (anchor.right() - w).max(8.0);
    let below = anchor.bottom() + 6.0;
    let y = if below + h <= ui.size.1 - 8.0 {
        below
    } else {
        anchor.y - 6.0 - h
    };
    let list = Rect::new(x, y, w, h);
    ui.interact_plain(id ^ 1, list); // a press between the rows keeps it open
    ui.canvas.round(list, 8.0, p::PLATE, p::EDGE, 1.0);
    let mut hit = None;
    let mut top = list.y + 6.0;
    for (i, it) in items.iter().enumerate() {
        if it.line_before {
            ui.canvas.fill(
                Rect::new(list.x + 6.0, top + 4.0, list.w - 12.0, 1.0),
                p::EDGE,
            );
            top += LINE;
        }
        let row = Rect::new(list.x + 6.0, top, list.w - 12.0, ROW);
        top += ROW;
        if it.enabled {
            let row_id = id ^ (2 + i as u64);
            let resp = ui.interact(row_id, row);
            let hover = ui.fade(row_id, row, resp.hovered, HOVER_TIME);
            ui.canvas
                .round(row, 5.0, p::HOVER.fade(hover), Color::NONE, 0.0);
            if resp.clicked {
                hit = Some(i);
            }
        }
        if it.selected {
            ui.canvas.round(
                Rect::new(row.x + 2.0, row.y + 9.0, 3.0, ROW - 18.0),
                1.5,
                accent,
                Color::NONE,
                0.0,
            );
        }
        let mut text = row;
        text.take_left(12.0);
        text.w -= 8.0;
        let ink = if it.enabled { p::TEXT } else { p::FAINT };
        ui.label(text, &it.label, font, ink, Align::Start);
    }
    if hit.is_some() {
        ui.close_popup();
    }
    hit
}

/// The open list of the [`combo`] `id`: call after everything else is
/// drawn. True when another item was picked.
pub fn combo_list(
    ui: &mut Ui<'_>,
    id: Id,
    items: &[String],
    picked: &mut usize,
    accent: Color,
) -> bool {
    const ROW: f32 = 30.0;
    let Some(anchor) = ui.popup(id) else {
        return false;
    };
    // As wide as its longest item, at least as wide as the box; under the
    // box, or above it when there is no room below.
    let widest = items
        .iter()
        .map(|s| ui.text_width(s, onest(13.0, 400)))
        .fold(0.0, f32::max);
    let w = (widest + 32.0).max(anchor.w).min(ui.size.0 - 16.0);
    let h = items.len() as f32 * ROW + 8.0;
    let x = (anchor.right() - w).max(8.0);
    let below = anchor.bottom() + 4.0;
    let y = if below + h <= ui.size.1 - 8.0 {
        below
    } else {
        anchor.y - 4.0 - h
    };
    let list = Rect::new(x, y, w, h);
    ui.interact_plain(id ^ 1, list); // a press between the rows keeps it open
    ui.canvas.round(list, 8.0, p::PLATE, p::EDGE, 1.0);
    let mut changed = false;
    for (i, item) in items.iter().enumerate() {
        let row = Rect::new(
            list.x + 4.0,
            list.y + 4.0 + i as f32 * ROW,
            list.w - 8.0,
            ROW,
        );
        let row_id = id ^ (2 + i as u64);
        let resp = ui.interact(row_id, row);
        let hover = ui.fade(row_id, row, resp.hovered, HOVER_TIME);
        ui.canvas
            .round(row, 5.0, p::HOVER.fade(hover), Color::NONE, 0.0);
        if i == *picked {
            ui.canvas.round(
                Rect::new(row.x + 2.0, row.y + 8.0, 3.0, ROW - 16.0),
                1.5,
                accent,
                Color::NONE,
                0.0,
            );
        }
        let mut text = row;
        text.take_left(12.0);
        text.w -= 8.0;
        ui.label(text, item, onest(13.0, 400), p::TEXT, Align::Start);
        if resp.clicked {
            changed = i != *picked;
            *picked = i;
            ui.close_popup();
        }
    }
    changed
}
