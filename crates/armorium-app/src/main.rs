//! # armorium-app
//!
//! The Armorium desktop app, drawn with our own toolkit (`armorium-ui`):
//! the device header with its profiles, the Lighting tab (with the
//! headset), the Sound, Microphone and Device tabs, the Settings page, the
//! tray, the hotkeys and start at sign-in.
//!
//! The window only shows and edits the state; the device thread
//! ([`worker`]) owns the headset.
//!
//! `armorium-app [--demo] [--lang en|uk|de] [--backdrop solid|acrylic|mica] [--zoom N] [--tab N] [--tray]`:
//! `--demo` runs without the headset (and without Administrator rights);
//! `--tab` opens on that tab (0 Lighting, 1 Sound, 2 Microphone, 3 Device,
//! 4 the Settings page); `--tray` starts hidden in the tray; the rest
//! override the saved settings for one run.

// No console window behind the app in release builds on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![allow(missing_docs, clippy::too_many_lines)]

// Start with Windows (or the desktop session on Linux).
mod autostart;
mod desktop;
mod device;
mod device_tab;
#[cfg(windows)]
mod elevate;
mod endpoint;
mod eq;
mod games;
mod hotkey;
mod mic;
mod model;
mod music;
mod picture;
mod power;
mod razer;
mod razer_page;
mod release;
mod settings;
mod settings_page;
mod sound;
#[cfg(windows)]
mod timer;
mod tray;
mod widgets;
mod worker;

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use armorium_core::{anim, Rgb};
use armorium_ui::{
    id, key, Align, App, Backdrop, Catalog, Color, Id, Layer, Options, Rect, TextEdit, Thumb, Ui,
    Waker, WindowCommand,
};
use device::{Link, Msg, RESTARTED};
use model::{LightState, Mode, MUSIC_INDEX, PC_MODES, SWATCHES};
use picture::{Headset, Source};
use settings::{Language, Settings};
use widgets::{icons, onest, palette as p, tektur, Stack};
use worker::{Command, Status};

const SIDE_W: f32 = 248.0;
/// The preview's animation: 30 frames a second, like the headset gets.
const PREVIEW_FRAME: Duration = Duration::from_millis(33);
/// The small headset in the sidebar: 10 frames a second is plenty.
const THUMB_FRAME: Duration = Duration::from_millis(100);
/// The lighting is saved this long after its last change (a slider drag
/// changes it many times a second).
const SAVE_AFTER: Duration = Duration::from_millis(800);
/// The device the Lighting tab drives (its key in the settings file).
const LIGHT_DEVICE: &str = "rog-theta-71";
/// The device's tabs.
const TABS: [&str; 4] = ["Lighting", "Sound", "Microphone", "Device"];
/// Argument: run without the headset.
const DEMO: &str = "--demo";

fn color(c: Rgb) -> Color {
    Color::rgb(c.r, c.g, c.b)
}

/// Why nobody can see the lighting right now.
#[derive(Default)]
struct Away {
    screen_off: bool,
    locked: bool,
    asleep: bool,
    /// What the device thread was last told.
    dark: bool,
}

/// Draws the thumb of a scrolled area, if it has one.
fn scroll_thumb(ui: &mut Ui<'_>, id: Id, thumb: Option<Thumb>) {
    let Some(thumb) = thumb else { return };
    let hot = ui.fade(id, thumb.rect, thumb.hot, widgets::HOVER_TIME);
    let ink = Color::hexa(0xFFFF_FF2E).mix(Color::hexa(0xFFFF_FF66), hot);
    ui.canvas.round(thumb.rect, 2.0, ink, Color::NONE, 0.0);
}

/// A message at the bottom right.
struct Toast {
    text: String,
    /// The colour of its border.
    line: Color,
    until: Instant,
}

struct Armorium {
    tr: Catalog,
    art: Headset,
    /// Which headset picture is shown, for Settings.
    picture: Source,
    light: LightState,
    /// Which colour the pickers change: 0 or 1.
    slot: usize,
    hex: String,
    /// The hex field while it is typed in.
    hex_edit: Option<TextEdit>,
    tab: usize,
    epoch: Instant,
    /// The window's background with its glows: gradients over the whole
    /// window, drawn once per colour and size.
    backdrop: Layer,
    /// Height of the right column's content in the last frame.
    right_h: f32,
    /// Running without the headset.
    demo: bool,
    settings: Settings,
    /// To the device thread.
    tx: Sender<Command>,
    /// From the other threads; `msgs` and `waker` are theirs to copy.
    rx: Receiver<Msg>,
    msgs: Sender<Msg>,
    waker: Waker,
    link: Link,
    /// The headset didn't open for lack of Administrator rights.
    needs_admin: bool,
    /// The lighting the device thread and the settings last got.
    sent: LightState,
    /// When the lighting last changed, until it is saved.
    unsaved: Option<Instant>,
    away: Away,
    /// Listening to the music while the lighting follows it.
    music: music::Capture,
    /// Music: the outputs it can listen to (id, name), after "Default".
    outputs: Vec<(String, String)>,
    toast: Option<Toast>,
    /// The Sound tab.
    sound: sound::Sound,
    /// The Microphone tab.
    mic: mic::Mic,
    /// The Device tab, and the profiles behind it.
    device: device_tab::DeviceTab,
    /// The Settings page shows instead of the device.
    settings_open: bool,
    /// Razer keyboards, mice and microphones (their cards and pages).
    razer: razer_page::RazerSide,
    /// The Settings page.
    page: settings_page::SettingsPage,
    /// The interface's size now (`--zoom`, else the saved one).
    zoom: f32,
    /// The tray icon with its menu and the hotkeys, where the desktop
    /// has them.
    tray: Option<tray::Tray>,
    /// What the tray's menu was last given ([`Armorium::sync_tray`]).
    tray_key: Option<u64>,
}

impl Armorium {
    fn zones(&self) -> (Color, Color) {
        let t = self.epoch.elapsed().as_secs_f32();
        let c = self.light.colors_at(t, &[0.0, 1.0], music::LEVELS.get());
        (color(c[0]), color(c[1]))
    }

    /// Shows a message for a while (errors stay longer).
    fn say(&mut self, text: String, line: Color, secs: u64) {
        self.toast = Some(Toast {
            text,
            line,
            until: Instant::now() + Duration::from_secs(secs),
        });
    }

    /// Writes the settings file, or says why it couldn't.
    fn save(&mut self) {
        self.unsaved = None;
        if let Err(e) = self.settings.save() {
            let text = self.tr.tr_arg("Settings were not saved: {}", &e);
            self.say(text, p::WARN.alpha(0.6), 12);
        }
    }

    /// Listens to the music only while the lighting follows it and can be
    /// seen.
    fn sync_music(&mut self) {
        let on = self.light.is_music() && !self.away.dark;
        self.music.set(on, self.light.speed);
    }

    /// Tells the device thread when the answer to "dark?" changes.
    fn decide_dark(&mut self) {
        let s = self.settings.device(LIGHT_DEVICE);
        let a = &self.away;
        let dark =
            (s.off_screen && a.screen_off) || (s.off_lock && a.locked) || (s.off_sleep && a.asleep);
        if dark != a.dark {
            self.away.dark = dark;
            let _ = self.tx.send(Command::Blank(dark));
            self.sync_music();
        }
    }

    /// What the device thread reported.
    fn status(&mut self, status: Status) {
        self.link = match status {
            Status::Connected if self.demo => Link::Demo,
            Status::Connected => {
                self.needs_admin = false;
                Link::Connected
            }
            Status::Unavailable(e) => {
                // The back end's message may already say what to do.
                self.needs_admin = e.contains("denied") || e.contains("os error 5");
                let text = if self.needs_admin && !e.contains("Administrator") {
                    self.tr.tr_arg("{}. Start Armorium as Administrator.", &e)
                } else {
                    e
                };
                self.say(text, p::WARN.alpha(0.6), 12);
                Link::NotConnected
            }
            Status::Failed(e) => {
                let text = self.tr.tr_arg("Connection lost: {}", &e);
                self.say(text, p::WARN.alpha(0.6), 12);
                Link::Lost
            }
            Status::Saved => {
                let text = self
                    .tr
                    .tr("Saved. The headset now starts with this colour.")
                    .to_owned();
                self.say(text, p::OK.alpha(0.6), 5);
                return;
            }
        };
    }

    /// Takes in what happened outside the window since the last frame.
    fn poll(&mut self, ui: &mut Ui<'_>) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Status(s) => self.status(s),
                Msg::Power(event) => {
                    let a = &mut self.away;
                    match event {
                        power::Event::ScreenOff => a.screen_off = true,
                        power::Event::ScreenOn => a.screen_off = false,
                        power::Event::Locked => a.locked = true,
                        power::Event::Unlocked => a.locked = false,
                        power::Event::Sleep => a.asleep = true,
                        power::Event::Wake => a.asleep = false,
                    }
                    self.decide_dark();
                    if event == power::Event::Wake {
                        // The headset may have reset (or come back on
                        // USB) while the PC slept.
                        let _ = self.tx.send(Command::Wake);
                    }
                }
                // The new Armorium takes over.
                Msg::Restarted(true) => ui.window(WindowCommand::Close),
                Msg::Restarted(false) => {
                    let text = self
                        .tr
                        .tr("Armorium wasn't restarted: Windows didn't get permission.")
                        .to_owned();
                    self.say(text, p::WARN.alpha(0.6), 12);
                }
                Msg::Engine {
                    capture,
                    install,
                    result,
                } => self.engine_switched(capture, install, result),
                Msg::Formats { list, now, failed } => self.formats_read(list, now, failed),
                Msg::Front(program) => self.front_changed(program),
                Msg::Setup(news) => self.setup_news(news),
                Msg::Update(news) => self.update_news(news),
                Msg::Tray(event) => self.tray_event(ui, event),
                Msg::Autostart { on, error } => self.autostart_news(on, error),
                Msg::Razer(news) => {
                    self.razer_news(news);
                    ui.changed();
                }
            }
        }
        self.sync_tray();
        self.pause_hotkeys(ui);
        if self.toast.as_ref().is_some_and(|t| t.until <= ui.now) {
            self.toast = None;
        }
    }

    /// Sends a changed lighting to the headset and keeps it: every edit on
    /// the page ends here. The file is written once the edits settle.
    fn sync(&mut self, ui: &mut Ui<'_>) {
        if self.light != self.sent {
            let _ = self.tx.send(Command::Apply(self.light.clone()));
            self.settings.device_mut(LIGHT_DEVICE).light = Some(self.light.clone());
            if self.light.is_music() && !self.sent.is_music() {
                self.outputs = music::outputs();
            }
            self.sent = self.light.clone();
            self.sync_music();
            self.unsaved = Some(ui.now);
            // The header shows whether the loaded profile still has this
            // lighting.
            self.live_changed();
        }
        if let Some(since) = self.unsaved {
            let due = since + SAVE_AFTER;
            if due <= ui.now {
                self.save();
            } else {
                ui.wake(Rect::new(0.0, 0.0, 1.0, 1.0), due - ui.now);
            }
        }
    }

    /// The dot and the text of the headset's connection.
    fn link_line(&self, ui: &mut Ui<'_>, at: (f32, f32), w: f32, size: f32) -> f32 {
        let dot = (size * 0.6).round();
        ui.canvas.round(
            Rect::new(at.0, at.1 + (18.0 - dot) / 2.0, dot, dot),
            dot / 2.0,
            self.link.color(),
            Color::NONE,
            0.0,
        );
        let s = self.tr.tr(self.link.label()).to_owned();
        let font = onest(size, 400);
        let text_w = ui.text_width(&s, font).min(w - dot * 2.0);
        ui.label(
            Rect::new(at.0 + dot * 2.0, at.1, text_w, 18.0),
            &s,
            font,
            p::DIM,
            Align::Start,
        );
        at.0 + dot * 2.0 + text_w
    }

    /// The message at the bottom right, above everything.
    fn toast(&mut self, ui: &mut Ui<'_>) {
        let Some(t) = &self.toast else { return };
        let font = onest(13.0, 400);
        let w = (ui.size.0 - SIDE_W - 48.0).min(460.0);
        let h = ui.text.wrapped_height(&t.text, font, w - 28.0, 6) + 24.0;
        let r = Rect::new(ui.size.0 - w - 24.0, ui.size.1 - h - 22.0, w, h.ceil());
        ui.interact_plain(id("toast", 0), r);
        ui.canvas.shadow(r, 6.0, 18.0, Color::hexa(0x0000_0090));
        ui.canvas
            .round(r, 6.0, Color::hexa(0x2B2F_37F2), t.line, 1.0);
        let text = Rect::new(r.x + 14.0, r.y + 12.0, r.w - 28.0, r.h - 24.0);
        ui.paragraph(text, &t.text, font, p::TEXT, 6);
        let reach = armorium_ui::Canvas::shadow_bounds(r, 18.0);
        ui.wake(reach.snap_out(), t.until.saturating_duration_since(ui.now));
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
        let theta_open = !self.settings_open && self.razer.picked.is_none();
        if ui.interact(id("device", 0), card).clicked && !theta_open {
            self.settings_open = false;
            self.razer.picked = None;
            ui.changed();
        }
        ui.canvas
            .round(card, 6.0, widgets::plate_fill(), p::EDGE, 1.0);
        if theta_open {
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
        if self.light.power {
            for (i, z) in [zones.0, zones.1].into_iter().enumerate() {
                let half = Rect::new(thumb.x + i as f32 * 21.0, thumb.y, 21.0, 42.0);
                ui.canvas
                    .radial(half, &[(0.0, z.alpha(0.85)), (0.9, p::WELL.alpha(0.0))]);
            }
        }
        ui.canvas.image(&self.art.icon, thumb);
        if let (true, Some(glow)) = (self.light.power, &self.art.icon_glow) {
            let (w, h) = glow.size();
            ui.canvas
                .mask(glow, thumb, Rect::new(0.0, 0.0, w, h), zones.0);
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
        self.link_line(
            ui,
            (text_x, card.y + 31.0),
            card.right() - text_x - 8.0,
            12.0,
        );

        self.razer_cards(ui, &mut rows, accent);

        // Settings, at the bottom.
        let set = Rect::new(12.0, side.h - 14.0 - 44.0, SIDE_W - 24.0, 44.0);
        let resp = ui.interact(id("settings", 0), set);
        if resp.clicked && !self.settings_open {
            self.settings_open = true;
            ui.changed();
        }
        let open = self.settings_open;
        let hover = ui.fade(
            id("settings", 0),
            set,
            open || resp.hovered,
            widgets::HOVER_TIME,
        );
        ui.canvas
            .round(set, 6.0, p::HOVER.fade(hover), Color::NONE, 0.0);
        let ink = if open { p::TEXT } else { p::DIM };
        ui.canvas.icon(
            Rect::new(set.x + 18.0, set.y + 12.0, 20.0, 20.0),
            icons::SETTINGS,
            24.0,
            ink,
            1.7,
        );
        let s = self.tr.tr("Settings").to_owned();
        ui.label(
            Rect::new(set.x + 54.0, set.y, 150.0, 44.0),
            &s,
            onest(14.0, 500),
            ink,
            Align::Start,
        );
    }

    /// The title bar, `h` high: drag to move, double-click to maximise,
    /// and the window's three buttons. The empty space around a page's
    /// heading under it moves the window too.
    fn title_bar(&mut self, ui: &mut Ui<'_>, h: f32) {
        let w = ui.size.0;
        ui.caption(id("title", 0), Rect::new(SIDE_W, 0.0, w - SIDE_W, h));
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
                if command == WindowCommand::Close {
                    self.close(ui);
                } else {
                    ui.window(command);
                }
            }
        }
    }

    fn header(&mut self, ui: &mut Ui<'_>, accent: Color) -> f32 {
        let w = ui.size.0;
        self.title_bar(ui, 104.0);
        let x = SIDE_W + 32.0;
        ui.label(
            Rect::new(x, 38.0, 500.0, 40.0),
            "ROG Theta 7.1",
            tektur(30.0, 700),
            p::TEXT,
            Align::Start,
        );
        let end = self.link_line(ui, (x, 82.0), 400.0, 13.0);
        // What to do when the headset isn't in use.
        let elevate = cfg!(windows)
            && (self.link == Link::Demo || (self.link == Link::NotConnected && self.needs_admin));
        if elevate {
            let s = self
                .tr
                .tr(if self.link == Link::Demo {
                    "Use the headset"
                } else {
                    "Restart as Administrator"
                })
                .to_owned();
            if widgets::small_button(ui, id("elevate", 0), (end + 10.0, 76.0), &s).0 {
                device::restart_as_admin(&self.msgs, &self.waker);
            }
        } else if matches!(self.link, Link::Lost | Link::NotConnected) {
            let s = self.tr.tr("Reconnect").to_owned();
            if widgets::small_button(ui, id("reconnect", 0), (end + 10.0, 76.0), &s).0 {
                self.toast = None;
                self.link = Link::Connecting;
                let _ = self.tx.send(Command::Refresh);
                ui.changed();
            }
        }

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

        // The loaded profile, left of that.
        let lighting_w = ui.text_width(&s, onest(14.0, 400));
        self.profile_picker(ui, switch.x - 12.0 - lighting_w - 24.0, 70.0, accent);

        // Tabs.
        let mut tx = x;
        for (i, name) in TABS.into_iter().enumerate() {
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
            if let Some(m) = &self.art.masks {
                ui.canvas.mask(&m.left, art, m.area_l, zones.0);
                ui.canvas.mask(&m.right, art, m.area_r, zones.1);
            }
            // Halos over the logos (glow.txt: left, right, size, strength).
            if let Some(h) = &self.art.halos {
                for ((cx, cy), z) in [(h.left, zones.0), (h.right, zones.1)] {
                    let d = art.w * h.size;
                    let halo = Rect::new(
                        art.x + art.w * cx - d / 2.0,
                        art.y + art.h * cy - d / 2.0,
                        d,
                        d,
                    );
                    let k = h.strength;
                    ui.canvas.radial(
                        halo,
                        &[
                            (0.0, z.alpha(k)),
                            (0.22, z.alpha(k * 0.4)),
                            (0.6, z.alpha(0.0)),
                        ],
                    );
                    if self.light.is_animated() {
                        // Only the lit logos change: redraw just the part
                        // of each halo that is visible (70 % of its box).
                        ui.wake(halo.inset(d * 0.15).snap_out(), PREVIEW_FRAME);
                    }
                }
            }
            if self.light.is_animated() {
                if let Some(m) = &self.art.masks {
                    // Without halos the masks still change.
                    if self.art.halos.is_none() {
                        for (mask, part) in [(&m.left, m.area_l), (&m.right, m.area_r)] {
                            let (iw, ih) = mask.size();
                            let lit = Rect::new(
                                art.x + part.x / iw * art.w,
                                art.y + part.y / ih * art.h,
                                part.w / iw * art.w,
                                part.h / ih * art.h,
                            );
                            ui.wake(lit.snap_out(), PREVIEW_FRAME);
                        }
                    }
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
            let s = self.output_names().swap_remove(self.output());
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
        if widgets::action_button(ui, id("save", 0), rows.row(40.0), &s, can_save) {
            let c = anim::scale(self.light.primary, self.light.brightness);
            let _ = self.tx.send(Command::SaveDefault(c));
            let text = self
                .tr
                .tr_arg("Saving #{} in the headset...", &model::to_hex(c));
            self.say(text, p::EDGE, 30);
            ui.changed();
        }
        h
    }

    fn hex_field(&mut self, ui: &mut Ui<'_>, r: Rect, current: Color, accent: Color) {
        let me = id("hex", 0);
        let font = tektur(14.0, 400);
        let text_at = Rect::new(r.x + 58.0, r.y, r.w - 70.0, r.h);
        let resp = ui.interact(me, r);
        if resp.clicked && !ui.focused(me) {
            ui.focus(Some(me));
            self.hex_edit = Some(TextEdit::new(&self.hex));
            ui.changed();
        } else if let Some(e) = self.hex_edit.as_mut() {
            if resp.double {
                e.select_all();
                ui.changed();
            } else if resp.pressed {
                e.set_caret(widgets::caret_at(
                    ui,
                    &e.text,
                    font,
                    ui.input.mouse.0 - text_at.x,
                ));
                ui.changed();
            }
        }
        if !ui.focused(me) {
            self.hex_edit = None;
        }
        if let Some(e) = self.hex_edit.as_mut() {
            let before = e.clone();
            let hex = |c: char| c.is_ascii_hexdigit().then(|| c.to_ascii_uppercase());
            if e.apply(ui.input, 6, hex).is_some() {
                ui.focus(None);
                ui.changed();
            }
            if *e != before {
                self.hex.clone_from(&e.text);
                if let Some(v) = u32::from_str_radix(&self.hex, 16)
                    .ok()
                    .filter(|_| self.hex.len() == 6)
                {
                    let c = Color::hex(v);
                    *self.slot_color() = Rgb::new(c.r, c.g, c.b);
                }
                ui.changed();
            }
            if !ui.focused(me) {
                self.hex_edit = None;
            }
        }
        let editing = self.hex_edit.as_ref();
        let line = if editing.is_some() {
            accent.alpha(0.9)
        } else {
            p::EDGE
        };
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
            font,
            p::FAINT,
            Align::Start,
        );
        if editing.is_some_and(TextEdit::all_selected) {
            let w = ui.text_width(&self.hex, font);
            ui.canvas.fill(
                Rect::new(text_at.x - 1.0, r.y + 9.0, w + 2.0, r.h - 18.0),
                accent.alpha(0.35),
            );
        }
        ui.label(text_at, &self.hex, font, p::TEXT, Align::Start);
        if let Some(e) = editing.filter(|e| !e.all_selected()) {
            let caret = text_at.x + ui.text_width(e.before_caret(), font) + 1.0;
            ui.canvas.fill(
                Rect::new(caret.round(), r.y + 10.0, 1.0, r.h - 20.0),
                p::TEXT,
            );
        }
    }

    /// Music: the names in the list of outputs, "Default output" first.
    fn output_names(&self) -> Vec<String> {
        std::iter::once(self.tr.tr("Default output").to_owned())
            .chain(self.outputs.iter().map(|(_, name)| name.clone()))
            .collect()
    }

    /// Music: the place of the output it listens to in that list.
    fn output(&self) -> usize {
        self.outputs
            .iter()
            .position(|(id, _)| *id == self.settings.music_output)
            .map_or(0, |i| i + 1)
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
        let mut d = self.settings.device(LIGHT_DEVICE);
        for (k, name) in names.into_iter().enumerate() {
            let mut row = rows.row(30.0);
            let switch = row.take_right(42.0);
            let switch = Rect::new(switch.x, switch.y + 3.0, 42.0, 24.0);
            let on = [
                &mut d.correction,
                &mut d.off_screen,
                &mut d.off_lock,
                &mut d.off_sleep,
            ]
            .into_iter()
            .nth(k)
            .expect("four options");
            if widgets::toggle(ui, id("option", k), switch, on, accent) {
                let _ = self.tx.send(Command::Correction(d.correction));
                *self.settings.device_mut(LIGHT_DEVICE) = d.clone();
                self.decide_dark();
                self.save();
                ui.changed();
            }
            let s = self.tr.tr(name).to_owned();
            row.w -= 12.0;
            ui.label(row, &s, onest(14.0, 400), p::TEXT, Align::Start);
        }
    }

    /// The Lighting tab, under the header that ends at `top`.
    fn lighting_tab(&mut self, ui: &mut Ui<'_>, top: f32, zones: (Color, Color), accent: Color) {
        let (w, h) = ui.size;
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
        scroll_thumb(ui, id("right-thumb", 0), thumb);
        if content_h != self.right_h {
            self.right_h = content_h;
            ui.changed();
        }

        // On top of everything: the open list of outputs.
        let mut picked = self.output();
        if widgets::combo_list(
            ui,
            id("output", 0),
            &self.output_names(),
            &mut picked,
            accent,
        ) {
            let id = picked
                .checked_sub(1)
                .map(|i| self.outputs[i].0.clone())
                .unwrap_or_default();
            self.music.set_output(&id);
            self.settings.music_output = id;
            self.save();
            ui.changed();
        }
    }
}

impl App for Armorium {
    fn frame(&mut self, ui: &mut Ui<'_>) {
        self.poll(ui);
        if ui.input.close {
            self.close(ui);
        }
        if ui.memory.hidden {
            // In the tray: nothing to draw, and nothing that only runs
            // while it is looked at.
            self.show_sound(false);
            self.show_mic(false);
            self.show_device(false);
            self.sync(ui);
            self.stay_reachable(ui);
            return;
        }
        let (w, h) = ui.size;
        let zones = self.zones();
        let accent = self.accent();
        let still = color(anim::scale(self.light.primary, self.light.brightness));

        // Background, and the window glowing with the headset.
        let glass = ui.memory.glass;
        widgets::set_glass(glass);
        let lit = self.light.power;
        let bounds = ui.bounds();
        // Settings' "Animated window glow": the two glows follow the zones
        // 10 times a second (each step redraws the whole window), else
        // they stay on the main colour.
        let glow = if lit && self.settings.glow_anim && self.light.is_animated() {
            ui.wake(bounds, THUMB_FRAME);
            let step = THUMB_FRAME.as_secs_f32();
            let t = (self.epoch.elapsed().as_secs_f32() / step).floor() * step;
            let c = self.light.colors_at(t, &[0.0, 1.0], music::LEVELS.get());
            [color(c[0]), color(c[1])]
        } else {
            [still, still]
        };
        let depends = key(&(w.to_bits(), h.to_bits(), glow, lit, glass));
        ui.canvas
            .soft_layer(&mut self.backdrop, bounds, depends, |c| {
                c.fill(bounds, widgets::bg());
                if !lit {
                    return;
                }
                for (k, glow) in [(0.24, glow[0]), (0.62, glow[1])] {
                    let d = w.max(h) * 0.95;
                    let cx = SIDE_W + (w - SIDE_W) * k;
                    c.radial(
                        Rect::new(cx - d / 2.0, h * 0.42 - d / 2.0, d, d),
                        &[
                            (0.0, glow.alpha(0.17)),
                            (0.4, glow.alpha(0.05)),
                            (0.68, glow.alpha(0.0)),
                        ],
                    );
                }
            });
        self.sidebar(ui, zones, accent);
        // A tab that doesn't show stops what it only does while open.
        let tab = (!self.settings_open && self.razer.picked.is_none()).then_some(self.tab);
        self.show_sound(tab == Some(1));
        self.show_mic(tab == Some(2));
        self.show_device(tab == Some(3));
        if self.settings_open {
            self.settings_page(ui, accent);
        } else if self.razer.picked.is_some() {
            self.razer_page(ui, accent);
        } else {
            let top = self.header(ui, accent);
            match self.tab {
                0 => self.lighting_tab(ui, top, zones, accent),
                1 => self.sound_tab(ui, top, accent),
                2 => self.mic_tab(ui, top, accent),
                _ => self.device_tab(ui, top, accent),
            }
            self.profile_menu(ui, accent);
        }
        self.sync(ui);
        self.toast(ui);
    }
}

impl Drop for Armorium {
    /// Closing the window within a moment of an edit still keeps it.
    fn drop(&mut self) {
        if self.unsaved.is_some() {
            let _ = self.settings.save();
        }
        // The icon must not outlive Armorium.
        if let Some(tray) = self.tray.take() {
            tray.close();
        }
    }
}

/// Whether the command line has `arg`.
fn has_arg(arg: &str) -> bool {
    std::env::args().any(|a| a == arg)
}

/// The value after `name` on the command line.
fn arg_value(name: &str) -> Option<String> {
    std::env::args().skip_while(|a| a != name).nth(1)
}

/// The window's texts: `--lang` (when `args` count), else the saved
/// language, else the system's; English when we don't have it.
fn catalog(saved: Language, args: bool) -> Catalog {
    let from_args = if args { arg_value("--lang") } else { None };
    let code = from_args.unwrap_or_else(|| match saved {
        Language::System => sys_locale::get_locale()
            .and_then(|l| l.split(['-', '_', '.', '@']).next().map(str::to_owned))
            .unwrap_or_default(),
        l => l.code().to_owned(),
    });
    match code.as_str() {
        "uk" => Catalog::from_po(include_str!("../lang/uk/LC_MESSAGES/armorium-app.po")),
        "de" => Catalog::from_po(include_str!("../lang/de/LC_MESSAGES/armorium-app.po")),
        _ => Catalog::english(),
    }
}

/// What shows behind the window: `--backdrop`, else the saved one.
fn backdrop(saved: settings::Backdrop) -> Backdrop {
    match arg_value("--backdrop").as_deref() {
        Some("solid") => Backdrop::Solid,
        Some("acrylic") => Backdrop::Acrylic,
        Some("mica") => Backdrop::Mica,
        _ => settings_page::backdrop(saved),
    }
}

/// Starts the threads behind the window and gives it the saved state.
fn start(
    settings: Settings,
    (art, picture): (Headset, Source),
    demo: bool,
    hidden: bool,
    zoom: f32,
    waker: Waker,
) -> Armorium {
    let epoch = Instant::now();
    let (msgs, rx) = mpsc::channel();
    let restarted = has_arg(RESTARTED);
    let tx = worker::spawn(
        move || device::open(demo, restarted),
        {
            let (msgs, waker) = (msgs.clone(), waker.clone());
            move |status| {
                let _ = msgs.send(Msg::Status(status));
                waker.wake();
            }
        },
        epoch,
    );
    power::watch({
        let (msgs, waker) = (msgs.clone(), waker.clone());
        move |event| {
            let _ = msgs.send(Msg::Power(event));
            waker.wake();
        }
    });

    // Profiles switch while a game's window is in front.
    let front = games::Front::default();
    games::spawn(front.clone(), {
        let (msgs, waker) = (msgs.clone(), waker.clone());
        move |program| {
            let _ = msgs.send(Msg::Front(program));
            waker.wake();
        }
    });

    // The sound engine stays on the headset as the user chose it, whatever
    // endpoint Windows gives it (another USB port, a driver update).
    if !demo {
        let (msgs, waker) = (msgs.clone(), waker.clone());
        endpoint::keep_engine(
            sound::AUDIO,
            sound::DEVICE,
            move |capture, install, result| {
                let _ = msgs.send(Msg::Engine {
                    capture,
                    install,
                    result,
                });
                waker.wake();
            },
        );
    }

    // The lighting from last time; the headset shows it as soon as it
    // opens.
    let device = settings.device(LIGHT_DEVICE);
    let light = device.light.unwrap_or_default();
    let _ = tx.send(Command::Correction(device.correction));
    let _ = tx.send(Command::Apply(light.clone()));
    let music = music::Capture::default();
    music.set_output(&settings.music_output);
    let tab = arg_value("--tab").and_then(|t| t.parse::<usize>().ok());
    let razer = razer_page::RazerSide::new(demo, {
        let (msgs, waker) = (msgs.clone(), waker.clone());
        move |news| {
            let _ = msgs.send(Msg::Razer(news));
            waker.wake();
        }
    });
    let mut app = Armorium {
        tr: catalog(settings.language, true),
        art,
        picture,
        hex: model::to_hex(light.primary),
        hex_edit: None,
        sent: light.clone(),
        outputs: if light.is_music() {
            music::outputs()
        } else {
            Vec::new()
        },
        light,
        slot: 0,
        tab: tab.filter(|&t| t < TABS.len()).unwrap_or(0),
        settings_open: tab == Some(TABS.len()),
        page: settings_page::SettingsPage::new(),
        zoom,
        tray: desktop::spawn(&settings, hidden, msgs.clone(), waker.clone()),
        tray_key: None,
        epoch,
        backdrop: Layer::default(),
        right_h: 0.0,
        demo,
        tx,
        rx,
        msgs,
        waker,
        link: if demo { Link::Demo } else { Link::Connecting },
        needs_admin: false,
        unsaved: None,
        away: Away::default(),
        music,
        toast: None,
        sound: sound::Sound::new(&settings),
        mic: mic::Mic::new(),
        device: device_tab::DeviceTab::new(front),
        razer,
        settings,
    };
    app.sync_music();
    app.sync_monitor();
    app.watch_updates();
    app.read_autostart();
    app
}

fn main() -> Result<(), String> {
    let demo = has_arg(DEMO);
    // The headset needs Administrator rights on Windows: ask for them
    // once. A "No" keeps this one, with the restart button.
    // Started at sign-in: only the tray icon until it is clicked.
    let hidden = has_arg(autostart::TRAY_ARG);
    if !demo {
        // Only one Armorium runs: the one already there shows its window
        // instead. (A restarted one, elevated or updated, replaces the
        // old, which is closing; a demo may run next to it.)
        let restarted = has_arg(RESTARTED);
        if !restarted {
            if tray::other_instance(!hidden) {
                return Ok(());
            }
            if !device::is_admin() && device::run_elevated() {
                return Ok(());
            }
        }
        // Two started at once (or both through the UAC prompt): the first
        // one to get here runs, the other shows it.
        let wait = std::time::Duration::from_secs(if restarted { 8 } else { 0 });
        if !tray::claim(wait) {
            tray::show_other(!hidden);
            return Ok(());
        }
    }
    let settings = Settings::load();
    // The interface's size: `--zoom` for this run, else the saved one.
    let zoom = arg_value("--zoom")
        .and_then(|z| z.parse().ok())
        .filter(|z| (0.5..=3.0).contains(z))
        .unwrap_or(settings.zoom);
    let options = Options {
        title: "Armorium".into(),
        size: (1240, 800),
        min_size: (1000, 660),
        fonts: vec![
            include_bytes!("../fonts/Onest.ttf"),
            include_bytes!("../fonts/Tektur.ttf"),
        ],
        zoom,
        backdrop: backdrop(settings.backdrop),
        hidden,
        icon: Some(include_bytes!("../assets/armorium-256.png")),
    };
    let art = picture::load()?;
    armorium_ui::run_with(options, |waker| {
        start(settings, art, demo, hidden, zoom, waker)
    })
}
