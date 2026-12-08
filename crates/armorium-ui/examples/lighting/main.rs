//! The Lighting tab of Armorium's window, built with Armorium UI instead
//! of Slint. A demo: it drives no headset and saves nothing. It exists to
//! compare the two by look and by CPU use before the app moves over.
//!
//! `cargo run --release -p armorium-ui --example lighting [-- uk|de|en [acrylic|mica|solid [zoom]]]`
//! (the backdrop only shows on Windows; Acrylic by default).

// The example shares the app's plain-data model and doesn't use all of it.
#![allow(dead_code, missing_docs, clippy::too_many_lines)]

#[path = "../../../armorium-gui/src/model.rs"]
mod model;
mod widgets;

use std::time::{Duration, Instant};

use armorium_core::{anim, Rgb};
use armorium_ui::{
    id, key, Align, App, Backdrop, Catalog, Color, Image, Key, Layer, Options, Rect, Ui,
    WindowCommand,
};
use model::{LightState, Mode, MUSIC_INDEX, PC_MODES, SWATCHES};
use widgets::{icons, onest, palette as p, tektur, Stack};

const SIDE_W: f32 = 248.0;
/// The preview's animation: 30 frames a second, like the headset gets.
const PREVIEW_FRAME: Duration = Duration::from_millis(33);
/// The small headset in the sidebar: 10 frames a second is plenty.
const THUMB_FRAME: Duration = Duration::from_millis(100);

fn color(c: Rgb) -> Color {
    Color::rgb(c.r, c.g, c.b)
}

struct Headset {
    photo: Image,
    glow_l: Image,
    glow_r: Image,
    icon: Image,
    icon_glow: Image,
    /// Where the masks are lit, in the picture's own pixels (glow.txt).
    area_l: Rect,
    area_r: Rect,
}

struct Demo {
    tr: Catalog,
    art: Headset,
    light: LightState,
    /// Which colour the pickers change: 0 or 1.
    slot: usize,
    hex: String,
    options: [bool; 4],
    tab: usize,
    epoch: Instant,
    /// The window's background with its glows: gradients over the whole
    /// window, drawn once per colour and size.
    backdrop: Layer,
    /// Music: which output it listens to (an index into [`OUTPUTS`]).
    output: usize,
    /// Height of the right column's content in the last frame.
    right_h: f32,
}

/// Stand-ins for the PC's sound outputs (the demo asks no device).
const OUTPUTS: [&str; 3] = [
    "Default output",
    "Headphones (ROG Theta 7.1)",
    "VG279QM (NVIDIA High Definition Audio)",
];

impl Demo {
    fn zones(&self) -> (Color, Color) {
        let t = self.epoch.elapsed().as_secs_f32();
        let c = self.light.colors_at(t, &[0.0, 1.0], [0.0, 0.0]);
        (color(c[0]), color(c[1]))
    }

    fn accent(&self) -> Color {
        color(model::accent(if self.light.power {
            self.light.primary
        } else {
            Rgb::new(0, 0, 0)
        }))
    }

    fn slot_color(&mut self) -> &mut Rgb {
        if self.slot == 1 {
            &mut self.light.secondary
        } else {
            &mut self.light.primary
        }
    }

    fn pick(&mut self, c: Color) {
        *self.slot_color() = Rgb::new(c.r, c.g, c.b);
        self.hex = format!("{:02X}{:02X}{:02X}", c.r, c.g, c.b);
    }

    fn mode_label(&self, i: i32) -> String {
        match i {
            MUSIC_INDEX => self.tr.tr("Music").to_owned(),
            i if i >= 8 => self.tr.tr_arg("Effect {}", &(i - 6)),
            i => self.tr.tr(PC_MODES[i as usize]).to_owned(),
        }
    }

    fn mode_hint(&self, i: i32) -> &str {
        self.tr.tr(match i {
            MUSIC_INDEX => "Follows what the PC plays, left cup the left channel, right cup the right. Quiet is colour 1, loud is colour 2.",
            0 => "One colour from the PC. Save as startup colour keeps it in the headset.",
            i if i >= 8 => "Runs inside the headset with its saved colour. Speed and brightness can't be changed yet, and picking it is stored in the headset.",
            2 => "Driven from the PC while Armorium runs. Uses no colours.",
            1 | 5 | 6 => "Driven from the PC while Armorium runs. Uses colour 1.",
            _ => "Driven from the PC while Armorium runs. Uses colours 1 and 2.",
        })
    }

    fn sidebar(&mut self, ui: &mut Ui<'_>, zones: (Color, Color), accent: Color) {
        let side = Rect::new(0.0, 0.0, SIDE_W, ui.size.1);
        ui.canvas.fill(side, widgets::side());
        ui.canvas.fill(
            Rect::new(SIDE_W - 1.0, 0.0, 1.0, side.h),
            p::EDGE.alpha(0.6),
        );
        let mut rows = Stack::new(Rect::new(12.0, 0.0, SIDE_W - 24.0, side.h - 14.0), 6.0);

        // Logo row, also a handle to drag the window.
        let logo = rows.row(60.0);
        ui.caption(id("side-drag", 0), Rect::new(0.0, 0.0, SIDE_W, 60.0));
        widgets::icon_button(
            ui,
            id("menu", 0),
            Rect::new(logo.x, 12.0, 36.0, 36.0),
            icons::MENU,
            20.0,
            false,
        );
        ui.canvas.icon(
            Rect::new(logo.x + 46.0, 19.0, 22.0, 22.0),
            icons::EMBLEM,
            100.0,
            accent,
            2.0,
        );
        ui.label(
            Rect::new(logo.x + 77.0, 0.0, 140.0, 60.0),
            "Armorium",
            tektur(19.0, 700),
            p::TEXT,
            Align::Start,
        );

        let devices = rows.row(28.0);
        let s = self.tr.tr("Devices").to_owned();
        ui.label(
            Rect::new(devices.x + 6.0, devices.y, devices.w, 28.0),
            &s,
            onest(12.5, 400),
            p::DIM,
            Align::Start,
        );

        // The device's card: a live thumbnail and its status.
        let card = rows.row(58.0);
        ui.interact(id("device", 0), card);
        ui.canvas
            .round(card, 6.0, widgets::plate_fill(), p::EDGE, 1.0);
        ui.canvas.round(
            Rect::new(card.x, card.y + 12.0, 3.0, card.h - 24.0),
            1.5,
            accent,
            Color::NONE,
            0.0,
        );
        let thumb = Rect::new(card.x + 10.0, card.y + 8.0, 42.0, 42.0);
        ui.canvas
            .round(thumb, 5.0, widgets::well(), Color::NONE, 0.0);
        if self.light.power {
            for (i, z) in [zones.0, zones.1].into_iter().enumerate() {
                let half = Rect::new(thumb.x + i as f32 * 21.0, thumb.y, 21.0, 42.0);
                ui.canvas
                    .radial(half, &[(0.0, z.alpha(0.85)), (0.9, p::WELL.alpha(0.0))]);
            }
        }
        ui.canvas.image(&self.art.icon, thumb);
        if self.light.power {
            let (w, h) = self.art.icon_glow.size();
            ui.canvas.mask(
                &self.art.icon_glow,
                thumb,
                Rect::new(0.0, 0.0, w, h),
                zones.0,
            );
        }
        if self.light.is_animated() {
            ui.wake(thumb, THUMB_FRAME);
        }
        let text_x = thumb.right() + 12.0;
        ui.label(
            Rect::new(text_x, card.y + 10.0, card.right() - text_x - 8.0, 20.0),
            "ROG Theta 7.1",
            tektur(14.0, 600),
            p::TEXT,
            Align::Start,
        );
        ui.canvas.round(
            Rect::new(text_x, card.y + 37.0, 7.0, 7.0),
            3.5,
            p::DEMO,
            Color::NONE,
            0.0,
        );
        let s = self.tr.tr("Demo: the headset isn't used").to_owned();
        ui.label(
            Rect::new(
                text_x + 14.0,
                card.y + 31.0,
                card.right() - text_x - 22.0,
                18.0,
            ),
            &s,
            onest(12.0, 400),
            p::DIM,
            Align::Start,
        );

        // Settings, at the bottom.
        let set = Rect::new(12.0, side.h - 14.0 - 44.0, SIDE_W - 24.0, 44.0);
        let over = ui.interact(id("settings", 0), set).hovered;
        let hover = ui.fade(id("settings", 0), set, over, widgets::HOVER_TIME);
        ui.canvas
            .round(set, 6.0, p::HOVER.fade(hover), Color::NONE, 0.0);
        ui.canvas.icon(
            Rect::new(set.x + 18.0, set.y + 12.0, 20.0, 20.0),
            icons::SETTINGS,
            24.0,
            p::DIM,
            1.7,
        );
        let s = self.tr.tr("Settings").to_owned();
        ui.label(
            Rect::new(set.x + 54.0, set.y, 150.0, 44.0),
            &s,
            onest(14.0, 500),
            p::DIM,
            Align::Start,
        );
    }

    fn header(&mut self, ui: &mut Ui<'_>, accent: Color) -> f32 {
        let w = ui.size.0;
        // Title bar: drag to move, double-click to maximise. The empty
        // space around the heading under it moves the window too.
        ui.caption(id("title", 0), Rect::new(SIDE_W, 0.0, w - SIDE_W, 104.0));
        let max_icon = if ui.memory.maximized {
            icons::RESTORE
        } else {
            icons::MAXIMIZE
        };
        let buttons = [
            (icons::MINIMIZE, WindowCommand::Minimize, false),
            (max_icon, WindowCommand::ToggleMaximize, false),
            (icons::CLOSE, WindowCommand::Close, true),
        ];
        for (i, (icon, command, danger)) in buttons.into_iter().enumerate() {
            let r = Rect::new(w - 46.0 * (3 - i) as f32, 0.0, 46.0, 38.0);
            if widgets::icon_button(ui, id("win", i), r, icon, 15.0, danger) {
                ui.window(command);
            }
        }

        let x = SIDE_W + 32.0;
        ui.label(
            Rect::new(x, 38.0, 500.0, 40.0),
            "ROG Theta 7.1",
            tektur(30.0, 700),
            p::TEXT,
            Align::Start,
        );
        ui.canvas
            .round(Rect::new(x, 87.0, 8.0, 8.0), 4.0, p::DEMO, Color::NONE, 0.0);
        let s = self.tr.tr("Demo: the headset isn't used").to_owned();
        ui.label(
            Rect::new(x + 16.0, 82.0, 400.0, 18.0),
            &s,
            onest(13.0, 400),
            p::DIM,
            Align::Start,
        );

        // Lighting on/off, on the right.
        let switch = Rect::new(w - 32.0 - 42.0, 58.0, 42.0, 24.0);
        if widgets::toggle(ui, id("power", 0), switch, &mut self.light.power, accent) {
            ui.changed();
        }
        let s = self.tr.tr("Lighting").to_owned();
        let ink = if self.light.power { p::TEXT } else { p::DIM };
        ui.label(
            Rect::new(switch.x - 212.0, 58.0, 200.0, 24.0),
            &s,
            onest(14.0, 400),
            ink,
            Align::End,
        );

        // Tabs.
        let mut tx = x;
        for (i, name) in ["Lighting", "Sound", "Microphone", "Device"]
            .into_iter()
            .enumerate()
        {
            let s = self.tr.tr(name).to_owned();
            let picked = self.tab == i;
            let font = tektur(15.0, if picked { 600 } else { 500 });
            let r = Rect::new(tx, 108.0, ui.text_width(&s, font) + 28.0, 40.0);
            let resp = ui.interact(id("tab", i), r);
            if resp.clicked && !picked {
                self.tab = i;
                ui.changed();
            }
            let hover = ui.fade(id("tab", i), r, resp.hovered, widgets::HOVER_TIME);
            let ink = if picked {
                p::TEXT
            } else {
                p::DIM.mix(Color::hex(0xC4_C8CF), hover)
            };
            ui.label(r, &s, font, ink, Align::Center);
            if picked {
                ui.canvas.fill(
                    Rect::new(r.x + 14.0, r.bottom() - 2.0, r.w - 28.0, 2.0),
                    accent,
                );
            }
            tx = r.right();
        }
        ui.canvas
            .fill(Rect::new(x, 158.0, w - x - 32.0, 1.0), p::EDGE.alpha(0.7));
        161.0
    }

    /// The Effect plate; returns its height when only measuring.
    fn effects(&mut self, ui: &mut Ui<'_>, r: Rect, accent: Color) {
        widgets::plate(ui, r, accent);
        let mode = self.light.mode.index();
        let mut rows = Stack::new(Rect::new(r.x + 20.0, r.y + 16.0, r.w - 40.0, r.h), 14.0);
        let s = self.tr.tr("Effect").to_owned();
        ui.label(rows.row(20.0), &s, tektur(15.0, 600), p::TEXT, Align::Start);
        let s = self.tr.tr("From the PC").to_owned();
        ui.label(rows.row(16.0), &s, onest(12.5, 400), p::DIM, Align::Start);

        // The PC modes, then Music: 5 in a row.
        let grid = rows.row(76.0);
        for i in 0..=PC_MODES.len() {
            let m = if i < PC_MODES.len() {
                i as i32
            } else {
                MUSIC_INDEX
            };
            let mut cell = grid.column(i % 5, 5, 8.0);
            cell.y += (i / 5) as f32 * 42.0;
            cell.h = 34.0;
            let label = self.mode_label(m);
            if widgets::chip(ui, id("pc", i), cell, &label, mode == m, accent, false) {
                self.light.mode = Mode::from_index(m);
                ui.changed();
            }
        }

        let s = self.tr.tr("Built into the headset").to_owned();
        ui.label(rows.row(16.0), &s, onest(12.5, 400), p::DIM, Align::Start);
        let row = rows.row(34.0);
        for i in 0..13 {
            let m = PC_MODES.len() as i32 + i as i32;
            let label = (i + 2).to_string();
            if widgets::chip(
                ui,
                id("hw", i),
                row.column(i, 13, 6.0),
                &label,
                mode == m,
                accent,
                true,
            ) {
                self.light.mode = Mode::from_index(m);
                ui.changed();
            }
        }
        // Two lines are always kept for the hint, so nothing above moves.
        let hint = self.mode_hint(mode).to_owned();
        ui.paragraph(rows.row(34.0), &hint, onest(12.5, 400), p::DIM, 2);
    }

    fn preview(&mut self, ui: &mut Ui<'_>, r: Rect, art_h: f32, zones: (Color, Color)) {
        let art_w = art_h * self.art.photo.aspect();
        let art = Rect::new(
            (r.x + (r.w - art_w) / 2.0).round(),
            r.y,
            art_w.round(),
            art_h.round(),
        );
        // A soft light behind the headset, so dark cups stand out.
        ui.canvas.radial(
            Rect::new(
                art.x - art.w * 0.075,
                art.y - art.h * 0.075,
                art.w * 1.15,
                art.h * 1.15,
            ),
            &[
                (0.0, Color::hexa(0xFFFF_FF2E)),
                (0.4, Color::hexa(0xFFFF_FF14)),
                (0.7, Color::hexa(0xFFFF_FF00)),
            ],
        );
        ui.canvas.image(&self.art.photo, art);
        let lit = self.light.power;
        if lit {
            ui.canvas
                .mask(&self.art.glow_l, art, self.art.area_l, zones.0);
            ui.canvas
                .mask(&self.art.glow_r, art, self.art.area_r, zones.1);
            // Halos over the logos (glow.txt: left, right, size, strength).
            for (cx, cy, z) in [(0.190, 0.791, zones.0), (0.836, 0.784, zones.1)] {
                let d = art.w * 0.29;
                let halo = Rect::new(
                    art.x + art.w * cx - d / 2.0,
                    art.y + art.h * cy - d / 2.0,
                    d,
                    d,
                );
                ui.canvas.radial(
                    halo,
                    &[
                        (0.0, z.alpha(0.55)),
                        (0.22, z.alpha(0.22)),
                        (0.6, z.alpha(0.0)),
                    ],
                );
                if self.light.is_animated() {
                    // Only the lit logos change: redraw just the part of
                    // each halo that is visible (70 % of its box).
                    ui.wake(halo.inset(d * 0.15).snap_out(), PREVIEW_FRAME);
                }
            }
        }
        let label = if lit {
            self.mode_label(self.light.mode.index())
        } else {
            self.tr.tr("Lighting off").to_owned()
        };
        let ink = if lit { p::TEXT } else { p::DIM };
        ui.label(
            Rect::new(r.x, r.y + art.h + 14.0, r.w, 26.0),
            &label,
            tektur(16.0, 600),
            ink,
            Align::Center,
        );
    }

    fn colour_plate(&mut self, ui: &mut Ui<'_>, col: Rect, accent: Color) -> f32 {
        let mode = self.light.mode;
        let pc_driven = !matches!(mode, Mode::Hardware(_));
        let two = matches!(mode, Mode::Anim("wave" | "cycle" | "starry") | Mode::Music);
        let animated = self.light.is_animated();
        let music = self.light.is_music();
        // Rainbow uses no colours; the headset's effects use its own.
        let fade = if mode == Mode::Anim("rainbow") || !pc_driven {
            0.45
        } else {
            1.0
        };
        let slots_h = if two { 38.0 + 14.0 } else { 0.0 };
        // Music has its output picker beside the "Motion" heading.
        let motion_h = if music { 30.0 } else { 20.0 };
        let h = 16.0
            + 20.0
            + 14.0
            + slots_h
            + 28.0
            + 14.0
            + 14.0
            + 14.0
            + 38.0
            + 14.0
            + 1.0
            + 14.0
            + motion_h
            + 14.0
            + 18.0
            + 14.0
            + 22.0
            + 14.0
            + 18.0
            + 14.0
            + 22.0
            + 14.0
            + 40.0
            + 20.0;
        let r = Rect::new(col.x, col.y, col.w, h);
        widgets::plate(ui, r, accent);
        let mut rows = Stack::new(Rect::new(r.x + 20.0, r.y + 16.0, r.w - 40.0, r.h), 14.0);
        let current = color(*self.slot_color());

        let s = self.tr.tr("Colour").to_owned();
        ui.label(
            rows.row(20.0),
            &s,
            tektur(15.0, 600),
            p::TEXT.fade(fade),
            Align::Start,
        );
        if two {
            let row = rows.row(38.0);
            for i in 0..2 {
                let cell = row.column(i, 2, 8.0);
                let picked = self.slot == i;
                if ui.interact(id("slot", i), cell).clicked && !picked {
                    self.slot = i;
                    let c = color(*self.slot_color());
                    self.pick(c);
                    ui.changed();
                }
                let (fill, line) = if picked {
                    (Color::hexa(0xFFFF_FF12), accent.alpha(0.9))
                } else {
                    (Color::hexa(0xFFFF_FF06), Color::hexa(0xFFFF_FF0F))
                };
                ui.canvas
                    .round(cell, 6.0, fill.fade(fade), line.fade(fade), 1.0);
                let c = color(if i == 0 {
                    self.light.primary
                } else {
                    self.light.secondary
                });
                ui.canvas.round(
                    Rect::new(cell.x + 7.0, cell.y + 7.0, 24.0, 24.0),
                    4.0,
                    c.fade(fade),
                    Color::NONE,
                    0.0,
                );
                let s = self
                    .tr
                    .tr(if i == 0 { "Colour 1" } else { "Colour 2" })
                    .to_owned();
                let ink = if picked { p::TEXT } else { p::DIM };
                ui.label(
                    Rect::new(cell.x + 41.0, cell.y, cell.w - 48.0, 38.0),
                    &s,
                    onest(14.0, 600),
                    ink.fade(fade),
                    Align::Start,
                );
            }
        }

        let row = rows.row(28.0);
        let step = (row.w - 28.0) / (SWATCHES.len() - 1) as f32;
        for (i, &sw) in SWATCHES.iter().enumerate() {
            let c = color(sw);
            let cell = Rect::new((row.x + i as f32 * step).round(), row.y, 28.0, 28.0);
            if widgets::swatch(ui, id("swatch", i), cell, c.fade(fade), c == current) {
                self.pick(c);
                ui.changed();
            }
        }
        if let Some(hue) = widgets::hue_bar(ui, id("hue", 0), rows.row(14.0), current.hue()) {
            let c = Color::hsv(hue, 1.0, 1.0);
            if c != current {
                self.pick(c);
                ui.changed();
            }
        }
        self.hex_field(ui, rows.row(38.0), current, accent);
        ui.canvas.fill(rows.row(1.0), p::EDGE.alpha(0.7));

        let s = self.tr.tr("Motion").to_owned();
        let mut heading = rows.row(motion_h);
        if music {
            let s = self.tr.tr(OUTPUTS[self.output]).to_owned();
            widgets::combo(ui, id("output", 0), heading.take_right(190.0), &s);
        }
        ui.label(heading, &s, tektur(15.0, 600), p::TEXT, Align::Start);
        let row = rows.row(18.0);
        let s = self
            .tr
            .tr(if music { "Reaction" } else { "Speed" })
            .to_owned();
        let ink = if animated { p::TEXT } else { p::FAINT };
        ui.label(row, &s, onest(14.0, 400), ink, Align::Start);
        let times = (model::speed_multiplier(self.light.speed) * 10.0).round() / 10.0;
        ui.label(
            row,
            &format!("×{times}"),
            tektur(14.0, 400),
            p::DIM,
            Align::End,
        );
        if widgets::slider(
            ui,
            id("speed", 0),
            rows.row(22.0),
            &mut self.light.speed,
            animated,
            accent,
        ) {
            ui.changed();
        }
        let row = rows.row(18.0);
        let s = self.tr.tr("Brightness").to_owned();
        let ink = if pc_driven { p::TEXT } else { p::FAINT };
        ui.label(row, &s, onest(14.0, 400), ink, Align::Start);
        let percent = (self.light.brightness * 100.0).round();
        ui.label(
            row,
            &format!("{percent} %"),
            onest(14.0, 400),
            p::DIM,
            Align::End,
        );
        if widgets::slider(
            ui,
            id("bright", 0),
            rows.row(22.0),
            &mut self.light.brightness,
            pc_driven,
            accent,
        ) {
            ui.changed();
        }
        let s = self.tr.tr("Save as startup colour").to_owned();
        let can_save = mode == Mode::Static && self.light.power;
        widgets::action_button(ui, id("save", 0), rows.row(40.0), &s, can_save);
        h
    }

    fn hex_field(&mut self, ui: &mut Ui<'_>, r: Rect, current: Color, accent: Color) {
        let me = id("hex", 0);
        if ui.interact(me, r).clicked {
            ui.focus(Some(me));
            ui.changed();
        }
        let focused = ui.focused(me);
        if focused {
            let before = self.hex.clone();
            self.hex.extend(
                ui.input
                    .typed
                    .chars()
                    .filter(char::is_ascii_hexdigit)
                    .map(|c| c.to_ascii_uppercase()),
            );
            self.hex.truncate(6);
            for key in &ui.input.keys {
                match key {
                    Key::Backspace => {
                        self.hex.pop();
                    }
                    Key::Enter | Key::Escape => ui.focus(None),
                }
            }
            if self.hex.len() == 6 {
                if let Ok(v) = u32::from_str_radix(&self.hex, 16) {
                    let c = Color::hex(v);
                    *self.slot_color() = Rgb::new(c.r, c.g, c.b);
                }
            }
            if self.hex != before {
                ui.changed();
            }
        }
        let line = if focused { accent.alpha(0.9) } else { p::EDGE };
        ui.canvas.round(r, 6.0, widgets::well(), line, 1.0);
        ui.canvas.round(
            Rect::new(r.x + 7.0, r.y + 7.0, 24.0, 24.0),
            4.0,
            current,
            Color::NONE,
            0.0,
        );
        ui.label(
            Rect::new(r.x + 40.0, r.y, 12.0, r.h),
            "#",
            tektur(14.0, 400),
            p::FAINT,
            Align::Start,
        );
        let text_at = Rect::new(r.x + 58.0, r.y, r.w - 70.0, r.h);
        ui.label(text_at, &self.hex, tektur(14.0, 400), p::TEXT, Align::Start);
        if focused {
            let caret = text_at.x + ui.text_width(&self.hex, tektur(14.0, 400)) + 1.0;
            ui.canvas.fill(
                Rect::new(caret.round(), r.y + 10.0, 1.0, r.h - 20.0),
                p::TEXT,
            );
        }
    }

    fn options_plate(&mut self, ui: &mut Ui<'_>, r: Rect, accent: Color) {
        widgets::plate(ui, r, accent);
        let mut rows = Stack::new(Rect::new(r.x + 16.0, r.y + 12.0, r.w - 32.0, r.h), 2.0);
        let s = self.tr.tr("Lighting options").to_owned();
        ui.label(rows.row(20.0), &s, tektur(15.0, 600), p::TEXT, Align::Start);
        let names = [
            "Colour correction",
            "Off while the screen is off",
            "Off while the PC is locked",
            "Off while the PC sleeps",
        ];
        for (k, name) in names.into_iter().enumerate() {
            let mut row = rows.row(30.0);
            let switch = row.take_right(42.0);
            let switch = Rect::new(switch.x, switch.y + 3.0, 42.0, 24.0);
            if widgets::toggle(ui, id("option", k), switch, &mut self.options[k], accent) {
                ui.changed();
            }
            let s = self.tr.tr(name).to_owned();
            row.w -= 12.0;
            ui.label(row, &s, onest(14.0, 400), p::TEXT, Align::Start);
        }
    }
}

impl App for Demo {
    fn frame(&mut self, ui: &mut Ui<'_>) {
        let (w, h) = ui.size;
        let zones = self.zones();
        let accent = self.accent();
        let still = color(anim::scale(self.light.primary, self.light.brightness));

        // Background, and the window glowing with the headset.
        let glass = ui.memory.glass;
        widgets::set_glass(glass);
        let lit = self.light.power;
        let bounds = ui.bounds();
        let depends = key(&(w.to_bits(), h.to_bits(), still, lit, glass));
        ui.canvas
            .soft_layer(&mut self.backdrop, bounds, depends, |c| {
                c.fill(bounds, widgets::bg());
                if !lit {
                    return;
                }
                for k in [0.24, 0.62] {
                    let d = w.max(h) * 0.95;
                    let cx = SIDE_W + (w - SIDE_W) * k;
                    c.radial(
                        Rect::new(cx - d / 2.0, h * 0.42 - d / 2.0, d, d),
                        &[
                            (0.0, still.alpha(0.17)),
                            (0.4, still.alpha(0.05)),
                            (0.68, still.alpha(0.0)),
                        ],
                    );
                }
            });
        self.sidebar(ui, zones, accent);
        let top = self.header(ui, accent);
        if self.tab != 0 {
            let s = self.tr.tr("Not moved to the new UI yet").to_owned();
            ui.label(
                Rect::new(SIDE_W, top, w - SIDE_W, h - top),
                &s,
                onest(14.0, 400),
                p::DIM,
                Align::Center,
            );
            return;
        }

        let page = Rect::new(SIDE_W + 32.0, top + 18.0, w - SIDE_W - 64.0, h - top - 36.0);
        let mut left = page;
        let right = left.take_right(344.0);
        left.w -= 24.0;

        // Left: the live headset, then the effects. The headset takes
        // what is left above the effects.
        const EFFECTS_H: f32 = 302.0;
        let art_h = (page.h - 52.0 - EFFECTS_H)
            .min(left.w / self.art.photo.aspect())
            .clamp(160.0, 540.0);
        self.preview(ui, left, art_h, zones);
        let effects = Rect::new(left.x, left.y + art_h.round() + 52.0, left.w, EFFECTS_H);
        self.effects(ui, effects, accent);

        // Right: colour and motion, then the lighting options. In a low
        // window the column scrolls; its thumb goes in the margin.
        // It may run into the page's bottom margin before it has to.
        let view = Rect::new(right.x, right.y, right.w + 12.0, h - right.y - 6.0);
        let mut content_h = 0.0;
        let thumb = ui.scroll(id("right", 0), view, self.right_h, |ui, y| {
            let col = Rect::new(right.x, y, right.w, right.h);
            let used = self.colour_plate(ui, col, accent);
            let options_h = 12.0 + 20.0 + 4.0 * 32.0 + 16.0;
            let options = Rect::new(col.x, y + used + 12.0, col.w, options_h);
            self.options_plate(ui, options, accent);
            content_h = used + 12.0 + options_h;
        });
        if let Some(thumb) = thumb {
            let hot = ui.fade(
                id("right-thumb", 0),
                thumb.rect,
                thumb.hot,
                widgets::HOVER_TIME,
            );
            let ink = Color::hexa(0xFFFF_FF2E).mix(Color::hexa(0xFFFF_FF66), hot);
            ui.canvas.round(thumb.rect, 2.0, ink, Color::NONE, 0.0);
        }
        if content_h != self.right_h {
            self.right_h = content_h;
            ui.changed();
        }

        // On top of everything: the open list of outputs.
        let names: Vec<String> = OUTPUTS.iter().map(|o| self.tr.tr(o).to_owned()).collect();
        if widgets::combo_list(ui, id("output", 0), &names, &mut self.output, accent) {
            ui.changed();
        }
    }
}

fn main() -> Result<(), String> {
    let tr = match std::env::args().nth(1).as_deref() {
        Some("uk") => Catalog::from_po(include_str!(
            "../../../armorium-gui/lang/uk/LC_MESSAGES/armorium-gui.po"
        )),
        Some("de") => Catalog::from_po(include_str!(
            "../../../armorium-gui/lang/de/LC_MESSAGES/armorium-gui.po"
        )),
        _ => Catalog::english(),
    };
    let art = Headset {
        photo: Image::from_png(include_bytes!(
            "../../../armorium-gui/assets/headset/headset.png"
        ))?,
        glow_l: Image::from_png(include_bytes!(
            "../../../armorium-gui/assets/headset/glow-l.png"
        ))?,
        glow_r: Image::from_png(include_bytes!(
            "../../../armorium-gui/assets/headset/glow-r.png"
        ))?,
        icon: Image::from_png(include_bytes!(
            "../../../armorium-gui/assets/headset/icon.png"
        ))?,
        icon_glow: Image::from_png(include_bytes!(
            "../../../armorium-gui/assets/headset/icon-glow.png"
        ))?,
        area_l: Rect::new(88.0, 511.0, 124.0, 74.0),
        area_r: Rect::new(636.0, 505.0, 125.0, 76.0),
    };
    let demo = Demo {
        tr,
        art,
        light: LightState::default(),
        slot: 0,
        hex: "FF0000".into(),
        options: [true, false, false, true],
        tab: 0,
        epoch: Instant::now(),
        backdrop: Layer::default(),
        output: 0,
        right_h: 0.0,
    };
    armorium_ui::run(
        demo,
        Options {
            title: "Armorium".into(),
            size: (1240, 800),
            min_size: (1000, 660),
            fonts: vec![
                include_bytes!("../../../armorium-gui/ui/fonts/Onest.ttf"),
                include_bytes!("../../../armorium-gui/ui/fonts/Tektur.ttf"),
            ],
            // Third argument: the interface's size, 1.0 when left out.
            zoom: std::env::args()
                .nth(3)
                .and_then(|z| z.parse().ok())
                .filter(|z| (0.5..=3.0).contains(z))
                .unwrap_or(1.0),
            backdrop: match std::env::args().nth(2).as_deref() {
                Some("solid") => Backdrop::Solid,
                Some("mica") => Backdrop::Mica,
                _ => Backdrop::Acrylic,
            },
        },
    )
}
