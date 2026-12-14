//! The Settings page (bottom of the sidebar): the window's language, its
//! background and the size of the interface, the tray, start at sign-in
//! and the hotkeys, new versions of Armorium and the About block.
//!
//! Looking for a new version, downloading and checking the installer is
//! [`crate::release`]; it runs off the window's thread and the window
//! hears how it went as [`News`].

use std::time::{Duration, Instant};

use armorium_ui::{id, Align, Color, Rect, Ui, WindowCommand};

use crate::device::Msg;
use crate::device_tab::Rows;
use crate::picture::{self, Source};
use crate::release::{self, Release};
use crate::settings::{Backdrop, Language, DEFAULT_HOTKEY_MIC, DEFAULT_HOTKEY_PROFILE, ZOOMS};
use crate::sound::{note, note_height};
use crate::widgets::{self, onest, palette as p, tektur};
use crate::{autostart, hotkey, Armorium, SIDE_W};

/// Space between the plates.
const GAP: f32 = 18.0;
/// Where the page starts under its heading.
const TOP: f32 = 96.0;
/// The window switches its backdrop right after the frame that asked;
/// this long after, the page looks at what came of it.
const BACKDROP_SETTLES: Duration = Duration::from_millis(150);
/// Armorium looks for a new version this long after it starts (not while
/// Windows is still signing in), then once an hour whether a day passed.
const FIRST_LOOK: Duration = Duration::from_secs(30);
const LOOK_EVERY: Duration = Duration::from_secs(3600);

/// Where looking for a new version stands.
#[derive(Debug, PartialEq, Eq)]
enum Update {
    Idle,
    Checking,
    Latest,
    Available,
    /// Per cent of the installer that came in.
    Downloading(u8),
    /// The installer runs; Armorium is about to close.
    Started,
    Failed(String),
}

/// What the threads looking for and fetching a new version tell the
/// window.
#[derive(Debug)]
pub enum News {
    /// Time to see whether a daily look is due.
    Tick,
    /// GitHub's answer; `quiet` for a look nobody asked for.
    Checked {
        quiet: bool,
        result: Result<Option<Release>, String>,
    },
    /// Per cent of the installer that came in (updates install on Windows).
    #[cfg_attr(not(windows), allow(dead_code))]
    Progress(u8),
    /// The installer was started, or why not.
    #[cfg_attr(not(windows), allow(dead_code))]
    Installer(Result<(), String>),
}

/// The page's state.
pub struct SettingsPage {
    update: Update,
    /// The new version GitHub has.
    release: Option<Release>,
    /// A backdrop was asked for: once the window has switched, the page
    /// sees whether Windows gave it.
    asked: Option<(Backdrop, Instant)>,
    /// Armorium starts at sign-in.
    autostart: bool,
    /// A hotkey button listens for keys, so the hotkeys themselves are
    /// off for the moment (else Windows wouldn't let the keys through).
    listening: bool,
    /// Heights of the plates in the last frame.
    plates: [f32; 5],
    /// Height of the page in the last frame.
    content_h: f32,
}

impl SettingsPage {
    pub fn new() -> Self {
        Self {
            update: Update::Idle,
            release: None,
            asked: None,
            autostart: false,
            listening: false,
            plates: [0.0; 5],
            content_h: 0.0,
        }
    }
}

/// The toolkit's name for a saved backdrop.
pub fn backdrop(b: Backdrop) -> armorium_ui::Backdrop {
    match b {
        Backdrop::Solid => armorium_ui::Backdrop::Solid,
        Backdrop::Acrylic => armorium_ui::Backdrop::Acrylic,
        Backdrop::Mica => armorium_ui::Backdrop::Mica,
    }
}

/// A setting: its name, a note under it and room `control` wide and high
/// for what changes it, on the right. Returns that room.
fn setting(
    ui: &mut Ui<'_>,
    rows: &mut Rows,
    title: &str,
    about: &str,
    control: (f32, f32),
) -> Rect {
    let text_w = rows.w - control.0 - 24.0;
    let about_h = if about.is_empty() {
        0.0
    } else {
        4.0 + note_height(ui, about, text_w)
    };
    let mut area = rows.row((18.0 + about_h).max(control.1));
    let mut right = area.take_right(control.0);
    right.y += (right.h - control.1) / 2.0;
    right.h = control.1;
    area.take_right(24.0);
    // The texts sit in the middle of a row that the control made taller.
    area.take_top(((area.h - 18.0 - about_h) / 2.0).floor());
    let name = area.take_top(18.0);
    ui.label(name, title, onest(14.0, 600), p::TEXT, Align::Start);
    if !about.is_empty() {
        area.take_top(4.0);
        note(ui, area, about);
    }
    right
}

/// Chips side by side in `area`, each `w` wide; the one clicked, if any.
fn chips(
    ui: &mut Ui<'_>,
    name: &str,
    (area, w): (Rect, f32),
    labels: &[String],
    picked: Option<usize>,
    accent: Color,
    numeric: bool,
) -> Option<usize> {
    let mut clicked = None;
    for (i, label) in labels.iter().enumerate() {
        let r = Rect::new(area.x + i as f32 * (w + 8.0), area.y, w, 34.0);
        if widgets::chip(
            ui,
            id(name, i),
            r,
            label,
            picked == Some(i),
            accent,
            numeric,
        ) {
            clicked = Some(i);
        }
    }
    clicked
}

/// Width of `n` chips `w` wide with their gaps.
fn chips_w(n: usize, w: f32) -> f32 {
    n as f32 * (w + 8.0) - 8.0
}

/// The buttons that listen for a hotkey: the microphone's, the next
/// profile's.
fn hotkey_button(which: usize) -> armorium_ui::Id {
    id("hotkey-keys", which)
}

impl Armorium {
    /// Asks whether Armorium starts at sign-in (`schtasks` takes a
    /// moment: off the window's thread).
    pub fn read_autostart(&self) {
        if !autostart::AVAILABLE {
            return;
        }
        let (tx, waker) = (self.msgs.clone(), self.waker.clone());
        std::thread::spawn(move || {
            let on = autostart::enabled();
            let _ = tx.send(Msg::Autostart { on, error: None });
            waker.wake();
        });
    }

    /// Switches starting at sign-in, off the window's thread.
    fn set_autostart(&mut self, on: bool) {
        self.page.autostart = on;
        let (tx, waker) = (self.msgs.clone(), self.waker.clone());
        std::thread::spawn(move || {
            let msg = match autostart::set(on) {
                Ok(()) => Msg::Autostart { on, error: None },
                Err(e) => Msg::Autostart {
                    on: !on,
                    error: Some(e),
                },
            };
            let _ = tx.send(msg);
            waker.wake();
        });
    }

    /// Takes in whether Armorium starts at sign-in.
    pub fn autostart_news(&mut self, on: bool, error: Option<String>) {
        self.page.autostart = on;
        if let Some(e) = error {
            let text = self
                .tr
                .tr_arg("Starting with Windows wasn't changed: {}", &e);
            self.say(text, p::WARN.alpha(0.6), 12);
        }
    }

    /// Puts the saved hotkeys in use (a label that can't be a hotkey goes
    /// back to its default) and saves them.
    fn apply_hotkeys(&mut self) {
        let s = &mut self.settings;
        (s.hotkey_mic, s.hotkey_profile) = hotkey::set(&s.hotkey_mic, &s.hotkey_profile);
        if s.hotkeys && !self.page.listening {
            if let Some(tray) = &self.tray {
                tray.hotkeys(true);
            }
        }
        self.save();
    }

    /// While a hotkey button listens for keys the hotkeys are off, and
    /// come back (with the new keys) when it stops.
    pub fn pause_hotkeys(&mut self, ui: &Ui<'_>) {
        let listening = (0..2).any(|i| ui.focused(hotkey_button(i)));
        if listening == self.page.listening {
            return;
        }
        self.page.listening = listening;
        if self.settings.hotkeys {
            if let Some(tray) = &self.tray {
                tray.hotkeys(!listening);
            }
        }
    }

    /// Starts the thread that says when to look for a new version.
    pub fn watch_updates(&self) {
        let (tx, waker) = (self.msgs.clone(), self.waker.clone());
        std::thread::spawn(move || {
            std::thread::sleep(FIRST_LOOK);
            while tx.send(Msg::Update(News::Tick)).is_ok() {
                waker.wake();
                std::thread::sleep(LOOK_EVERY);
            }
        });
    }

    /// Asks GitHub (off the window's thread). `quiet`: a look nobody
    /// asked for, which only speaks up when there is something new.
    fn check_for_update(&mut self, quiet: bool) {
        if !quiet {
            self.page.update = Update::Checking;
        }
        self.settings.update_last = release::now();
        self.save();
        let (tx, waker) = (self.msgs.clone(), self.waker.clone());
        std::thread::spawn(move || {
            let result = release::check();
            let _ = tx.send(Msg::Update(News::Checked { quiet, result }));
            waker.wake();
        });
    }

    /// Downloads the new installer, checks it and starts it; Armorium
    /// then closes so the installer can replace it.
    #[cfg(windows)]
    fn install_update(&mut self) {
        let Some(release) = self.page.release.clone() else {
            return;
        };
        self.page.update = Update::Downloading(0);
        let (tx, waker) = (self.msgs.clone(), self.waker.clone());
        std::thread::spawn(move || {
            let tell = |news| {
                let _ = tx.send(Msg::Update(news));
                waker.wake();
            };
            let mut shown = 0;
            let done = release::download(&release, |done, total| {
                let pct = (done * 100).checked_div(total).unwrap_or(0).min(100) as u8;
                if pct != shown {
                    shown = pct;
                    tell(News::Progress(pct));
                }
            })
            .and_then(|path| release::run_installer(&path));
            let started = done.is_ok();
            tell(News::Installer(done));
            if started {
                // The installer waits for this Armorium to end.
                std::thread::sleep(Duration::from_millis(800));
                let _ = tx.send(Msg::Restarted(true));
                waker.wake();
            }
        });
    }

    /// Elsewhere the release's page offers the new version.
    #[cfg(not(windows))]
    fn install_update(&mut self) {
        self.open_release();
    }

    /// Opens the new release (or the list of releases) in the browser.
    fn open_release(&self) {
        let page = self
            .page
            .release
            .as_ref()
            .map(|r| r.page.clone())
            .filter(|p| !p.is_empty())
            .unwrap_or_else(release::releases_page);
        release::open_page(&page);
    }

    /// Takes in what a thread looking for or fetching a new version says.
    pub fn update_news(&mut self, news: News) {
        match news {
            News::Tick => {
                let resting = matches!(
                    self.page.update,
                    Update::Idle | Update::Latest | Update::Failed(_)
                );
                let s = &self.settings;
                if !self.demo
                    && resting
                    && s.update_auto
                    && release::due(s.update_last, release::now())
                {
                    self.check_for_update(true);
                }
            }
            News::Checked { quiet, result } => match result {
                Ok(Some(r)) => {
                    let text = self
                        .tr
                        .tr_arg("Armorium {} is available: Settings → Updates", &r.version);
                    self.say(text, p::EDGE, 12);
                    self.page.release = Some(r);
                    self.page.update = Update::Available;
                }
                Ok(None) => self.page.update = Update::Latest,
                Err(e) if !quiet => self.page.update = Update::Failed(e),
                Err(_) => {}
            },
            News::Progress(pct) => self.page.update = Update::Downloading(pct),
            News::Installer(Ok(())) => self.page.update = Update::Started,
            News::Installer(Err(e)) => {
                let text = self.tr.tr_arg("Armorium wasn't updated: {}", &e);
                self.say(text, p::WARN.alpha(0.6), 12);
                self.page.update = Update::Failed(e);
            }
        }
    }

    /// The page, right of the sidebar.
    pub fn settings_page(&mut self, ui: &mut Ui<'_>, accent: Color) {
        let (w, h) = ui.size;
        self.title_bar(ui, TOP);
        let s = self.tr.tr("Settings").to_owned();
        ui.label(
            Rect::new(SIDE_W + 32.0, 38.0, 500.0, 40.0),
            &s,
            tektur(30.0, 700),
            p::TEXT,
            Align::Start,
        );
        // Windows gave the backdrop that was asked for, or not.
        if let Some((b, _)) = self.page.asked.take_if(|(_, at)| *at <= ui.now) {
            if !ui.memory.glass {
                let name = self.tr.tr(match b {
                    Backdrop::Mica => "Mica",
                    _ => "Acrylic",
                });
                let text = self
                    .tr
                    .tr_arg("This window background isn't available here: {}", &name);
                self.say(text, p::WARN.alpha(0.6), 12);
            }
        }

        // The page scrolls in a low window; its thumb goes in the margin.
        let view = Rect::new(SIDE_W, TOP, w - SIDE_W, h - TOP);
        let mut content_h = 0.0;
        let thumb = ui.scroll(
            id("settings-page", 0),
            view,
            self.page.content_h,
            |ui, y| {
                let page = Rect::new(SIDE_W + 32.0, y + 6.0, w - SIDE_W - 64.0, 0.0);
                let at = |y| Rect::new(page.x, y, page.w, 0.0);
                let y = self.language_plate(ui, page, accent) + GAP;
                let y = self.appearance_plate(ui, at(y), accent) + GAP;
                let y = self.tray_plate(ui, at(y), accent) + GAP;
                let y = self.updates_plate(ui, at(y), accent) + GAP;
                let end = self.about_plate_app(ui, at(y), accent);
                content_h = end - page.y + 6.0 + 26.0;
            },
        );
        crate::scroll_thumb(ui, id("settings-thumb", 0), thumb);
        if content_h != self.page.content_h {
            self.page.content_h = content_h;
            ui.changed();
        }
    }

    /// Starts plate `k` of the page.
    fn page_plate(&self, ui: &mut Ui<'_>, k: usize, at: Rect, title: &str, accent: Color) -> Rows {
        let title = self.tr.tr(title).to_owned();
        Rows::start(ui, at, self.page.plates[k], &title, accent)
    }

    fn language_plate(&mut self, ui: &mut Ui<'_>, at: Rect, accent: Color) -> f32 {
        let mut rows = self.page_plate(ui, 0, at, "Language", accent);
        // Language names stay in their own language.
        let system = self.tr.tr(if cfg!(windows) {
            "Same as Windows"
        } else {
            "Same as the system"
        });
        let labels = [system, "English", "Українська", "Deutsch"].map(str::to_owned);
        let picked = Some(self.settings.language.index() as usize);
        let row = rows.row(34.0);
        // Some translations of "Same as ..." are wider than the names.
        let chip_w = (ui.text_width(&labels[0], onest(13.0, 600)).ceil() + 28.0).max(140.0);
        if let Some(i) = chips(
            ui,
            "language",
            (row, chip_w),
            &labels,
            picked,
            accent,
            false,
        ) {
            let language = Language::from_index(i as i32);
            if language != self.settings.language {
                self.settings.language = language;
                self.tr = crate::catalog(language, false);
                self.save();
                ui.changed();
            }
        }
        rows.finish(ui, at, &mut self.page.plates[0])
    }

    fn appearance_plate(&mut self, ui: &mut Ui<'_>, at: Rect, accent: Color) -> f32 {
        let mut rows = self.page_plate(ui, 1, at, "Appearance", accent);
        // Only Windows has the backdrops.
        if cfg!(windows) {
            const ALL: [Backdrop; 3] = [Backdrop::Acrylic, Backdrop::Mica, Backdrop::Solid];
            let title = self.tr.tr("Window background").to_owned();
            let about = self
                .tr
                .tr("Acrylic blurs the desktop behind the window and can lag while dragging on some Windows builds. Mica is a calmer tint of the wallpaper, Windows 11 only. Solid draws no backdrop.")
                .to_owned();
            let labels = ["Acrylic", "Mica", "Solid"].map(|l| self.tr.tr(l).to_owned());
            let widest = labels
                .iter()
                .map(|l| ui.text_width(l, onest(13.0, 600)))
                .fold(0.0, f32::max);
            let chip_w = (widest.ceil() + 28.0).max(92.0);
            let area = setting(ui, &mut rows, &title, &about, (chips_w(3, chip_w), 34.0));
            // What shows now: a backdrop Windows refused is solid.
            let now = if ui.memory.glass {
                self.settings.backdrop
            } else {
                Backdrop::Solid
            };
            let picked = ALL.iter().position(|b| *b == now);
            if let Some(i) = chips(
                ui,
                "backdrop",
                (area, chip_w),
                &labels,
                picked,
                accent,
                false,
            ) {
                let b = ALL[i];
                self.settings.backdrop = b;
                self.save();
                ui.window(WindowCommand::Backdrop(backdrop(b)));
                self.page.asked = (b != Backdrop::Solid).then(|| {
                    ui.wake(Rect::new(0.0, 0.0, 1.0, 1.0), BACKDROP_SETTLES);
                    (b, ui.now + BACKDROP_SETTLES)
                });
                ui.changed();
            }
            rows.rule(ui);
        }

        let title = self.tr.tr("Animated window glow").to_owned();
        let about = self
            .tr
            .tr("The glow behind the window follows lighting animations. Off, it stays on the main colour and the app uses much less CPU.")
            .to_owned();
        let switch = setting(ui, &mut rows, &title, &about, (42.0, 24.0));
        if widgets::toggle(
            ui,
            id("glow-anim", 0),
            switch,
            &mut self.settings.glow_anim,
            accent,
        ) {
            self.save();
            ui.changed();
        }
        rows.rule(ui);

        let title = self.tr.tr("Interface size").to_owned();
        let about = self
            .tr
            .tr("Makes everything in the window bigger or smaller, on top of the display's own scale.")
            .to_owned();
        let labels = ZOOMS.map(|z| format!("{} %", (z * 100.0).round()));
        let area = setting(
            ui,
            &mut rows,
            &title,
            &about,
            (chips_w(ZOOMS.len(), 68.0), 34.0),
        );
        let picked = ZOOMS.iter().position(|z| *z == self.zoom);
        if let Some(i) = chips(ui, "zoom", (area, 68.0), &labels, picked, accent, false) {
            if ZOOMS[i] != self.zoom {
                self.zoom = ZOOMS[i];
                self.settings.zoom = self.zoom;
                self.save();
                ui.window(WindowCommand::Zoom(self.zoom));
                ui.changed();
            }
        }
        rows.rule(ui);
        self.picture_row(ui, &mut rows);
        rows.finish(ui, at, &mut self.page.plates[1])
    }

    /// Your own headset picture: what is shown, the folder, Reload.
    fn picture_row(&mut self, ui: &mut Ui<'_>, rows: &mut Rows) {
        let title = self.tr.tr("Headset picture").to_owned();
        let about = match &self.picture {
            Source::Yours => self
                .tr
                .tr("Your picture is shown. Change the files and press Reload.")
                .to_owned(),
            Source::Broken(why) => self.tr.tr_arg("Your picture isn't shown: {}", why),
            Source::Builtin => self
                .tr
                .tr("The built-in picture is shown. To use your own, put headset.png (and, if you like, glow-l.png, glow-r.png, glow.txt) in Armorium's headset folder and press Reload.")
                .to_owned(),
        };
        let labels = ["Open folder", "Reload"].map(|l| self.tr.tr(l).to_owned());
        let widths = labels
            .each_ref()
            .map(|l| ui.text_width(l, onest(13.0, 600)).ceil() + 26.0);
        let area = setting(
            ui,
            rows,
            &title,
            &about,
            (widths[0] + 8.0 + widths[1], 30.0),
        );
        if widgets::small_button(ui, id("picture", 0), (area.x, area.y), &labels[0]).0 {
            picture::open_folder();
        }
        let at = (area.x + widths[0] + 8.0, area.y);
        if widgets::small_button(ui, id("picture", 1), at, &labels[1]).0 {
            self.reload_picture();
            ui.changed();
        }
    }

    /// Reads the headset picture again (Settings' Reload).
    fn reload_picture(&mut self) {
        match picture::load() {
            Ok((art, source)) => {
                self.art = art;
                self.picture = source;
            }
            Err(e) => self.picture = Source::Broken(e),
        }
    }

    /// Closing to the tray, starting at sign-in and the hotkeys: what
    /// this desktop has of them.
    fn tray_plate(&mut self, ui: &mut Ui<'_>, at: Rect, accent: Color) -> f32 {
        let (has_icon, has_hotkeys) = (self.has_icon(), self.tray.is_some());
        let no_tray_note = !has_icon && cfg!(target_os = "linux");
        if !(has_icon || no_tray_note || autostart::AVAILABLE || has_hotkeys) {
            // No plate: the next one starts here.
            return at.y - GAP;
        }
        let mut rows = self.page_plate(ui, 4, at, "Tray and startup", accent);
        let mut first = true;
        let mut part = |ui: &mut Ui<'_>, rows: &mut Rows| {
            if !std::mem::take(&mut first) {
                rows.rule(ui);
            }
        };

        if has_icon {
            part(ui, &mut rows);
            let title = self.tr.tr("Close to the tray").to_owned();
            let about = self
                .tr
                .tr("The close button hides the window; lighting, profiles and hotkeys keep working. Open or exit Armorium from its icon in the notification area.")
                .to_owned();
            let switch = setting(ui, &mut rows, &title, &about, (42.0, 24.0));
            let mut on = self.settings.close_to_tray;
            if widgets::toggle(ui, id("close-to-tray", 0), switch, &mut on, accent) {
                self.settings.close_to_tray = on;
                self.save();
                ui.changed();
            }
        } else if no_tray_note {
            part(ui, &mut rows);
            let text = self
                .tr
                .tr("This desktop shows no tray icons, so closing the window quits Armorium. On GNOME, the AppIndicator extension adds them.")
                .to_owned();
            rows.note(ui, &text);
        }

        if autostart::AVAILABLE {
            part(ui, &mut rows);
            let (title, about) = if cfg!(windows) {
                (
                    "Start with Windows",
                    "Armorium starts hidden in the tray when you sign in, with Administrator rights and without a prompt (a task in Task Scheduler). Switching it needs Armorium running as Administrator.",
                )
            } else {
                (
                    "Start when you sign in",
                    "Armorium starts hidden in the tray when you sign in (an entry in ~/.config/autostart, read by KDE Plasma, GNOME, Xfce and other desktops).",
                )
            };
            let (title, about) = (self.tr.tr(title).to_owned(), self.tr.tr(about).to_owned());
            let switch = setting(ui, &mut rows, &title, &about, (42.0, 24.0));
            let mut on = self.page.autostart;
            if widgets::toggle(ui, id("autostart", 0), switch, &mut on, accent) {
                self.set_autostart(on);
                ui.changed();
            }
        }

        if has_hotkeys {
            part(ui, &mut rows);
            self.hotkey_rows(ui, &mut rows, accent);
        }
        rows.finish(ui, at, &mut self.page.plates[4])
    }

    /// The hotkeys' switch and, on Windows, the buttons to pick your own
    /// keys.
    fn hotkey_rows(&mut self, ui: &mut Ui<'_>, rows: &mut Rows, accent: Color) {
        // Elsewhere the desktop's own settings change the keys.
        let own_keys = cfg!(windows);
        let title = self.tr.tr("Hotkeys").to_owned();
        let about = if own_keys {
            self.tr
                .tr("{} mutes or unmutes the microphone, {} loads the next profile. They work in games and while the window is hidden. Click a key below and press your own.")
                .replacen("{}", &self.settings.hotkey_mic, 1)
                .replacen("{}", &self.settings.hotkey_profile, 1)
        } else {
            self.tr
                .tr("Ctrl+Alt+M mutes or unmutes the microphone, Ctrl+Alt+P loads the next profile. On Wayland the desktop asks once to allow them (KDE Plasma, GNOME 48 or newer, Hyprland) and lets you change the keys in its settings.")
                .to_owned()
        };
        let switch = setting(ui, rows, &title, &about, (42.0, 24.0));
        let mut on = self.settings.hotkeys;
        if widgets::toggle(ui, id("hotkeys", 0), switch, &mut on, accent) {
            if let Some(tray) = &self.tray {
                tray.hotkeys(on);
            }
            self.settings.hotkeys = on;
            self.save();
            ui.changed();
        }
        if !own_keys {
            return;
        }

        let row = rows.row(30.0);
        let prompt = self.tr.tr("Press the keys…").to_owned();
        let font = onest(13.0, 400);
        let mut x = row.x;
        for (which, name) in ["Microphone", "Next profile"].into_iter().enumerate() {
            let name = self.tr.tr(name).to_owned();
            let name_w = ui.text_width(&name, font).ceil();
            let at = Rect::new(x, row.y, name_w, row.h);
            ui.label(at, &name, font, p::DIM, Align::Start);
            x += name_w + 10.0;
            let keys = if which == 0 {
                self.settings.hotkey_mic.clone()
            } else {
                self.settings.hotkey_profile.clone()
            };
            let button = hotkey_button(which);
            let (stroke, r) =
                widgets::key_capture(ui, button, (x, row.y), (&keys, &prompt), accent);
            x = r.right() + 24.0;
            // A modifier on its own, or a key without one: keeps listening.
            let label = stroke.and_then(|s| hotkey::label(&s.key, s.ctrl, s.alt, s.shift, s.win));
            if let Some(label) = label {
                if which == 0 {
                    self.settings.hotkey_mic = label;
                } else {
                    self.settings.hotkey_profile = label;
                }
                ui.focus(None);
                self.apply_hotkeys();
                ui.changed();
            }
        }
        let reset = self.tr.tr("Reset").to_owned();
        if widgets::small_button(ui, id("hotkeys-reset", 0), (x, row.y), &reset).0 {
            self.settings.hotkey_mic = DEFAULT_HOTKEY_MIC.into();
            self.settings.hotkey_profile = DEFAULT_HOTKEY_PROFILE.into();
            self.apply_hotkeys();
            ui.changed();
        }
    }

    fn updates_plate(&mut self, ui: &mut Ui<'_>, at: Rect, accent: Color) -> f32 {
        let mut rows = self.page_plate(ui, 2, at, "Updates", accent);
        let version = env!("CARGO_PKG_VERSION");
        let new = self
            .page
            .release
            .as_ref()
            .map_or("", |r| r.version.as_str());
        let self_update = cfg!(windows);
        let (title, about) = match &self.page.update {
            Update::Idle => (
                self.tr.tr_arg("Armorium {}", &version),
                self.tr
                    .tr("New versions come from the project's releases on GitHub.")
                    .to_owned(),
            ),
            Update::Checking => (
                self.tr.tr("Looking for a new version…").to_owned(),
                self.tr
                    .tr("New versions come from the project's releases on GitHub.")
                    .to_owned(),
            ),
            Update::Latest => (
                self.tr
                    .tr_arg("Armorium {} is the latest version", &version),
                self.tr
                    .tr("New versions come from the project's releases on GitHub.")
                    .to_owned(),
            ),
            Update::Failed(e) => (
                self.tr.tr("Couldn't look for updates").to_owned(),
                e.clone(),
            ),
            Update::Available => (
                self.tr.tr_arg("Armorium {} is available", &new),
                self.tr
                    .tr(if self_update {
                        "Armorium downloads the installer from GitHub, checks it and updates itself. Your settings and profiles stay."
                    } else {
                        "Get it from the releases page."
                    })
                    .to_owned(),
            ),
            Update::Downloading(pct) => (
                self.tr.tr_arg("Armorium {} is available", &new),
                self.tr.tr_arg("Downloading… {}%", pct),
            ),
            Update::Started => (
                self.tr.tr_arg("Armorium {} is available", &new),
                self.tr
                    .tr("The installer has started; Armorium closes and starts again when it's done.")
                    .to_owned(),
            ),
        };
        let button = match self.page.update {
            Update::Available if self_update => Some("Update now"),
            Update::Available => Some("Open the releases page"),
            Update::Idle | Update::Latest | Update::Failed(_) => Some("Check now"),
            _ => None,
        }
        .map(|b| self.tr.tr(b).to_owned());
        let button_w = button
            .as_ref()
            .map_or(0.0, |b| ui.text_width(b, onest(13.0, 600)).ceil() + 26.0);
        let area = setting(ui, &mut rows, &title, &about, (button_w, 30.0));
        if let Some(label) = button {
            if widgets::small_button(ui, id("update", 0), (area.x, area.y), &label).0 {
                match self.page.update {
                    Update::Available if self_update => self.install_update(),
                    Update::Available => self.open_release(),
                    _ => self.check_for_update(false),
                }
                ui.changed();
            }
        }
        rows.rule(ui);

        let title = self.tr.tr("Look for updates automatically").to_owned();
        let about = self
            .tr
            .tr("Once a day; Armorium tells you when there is a new version and installs nothing without you.")
            .to_owned();
        let switch = setting(ui, &mut rows, &title, &about, (42.0, 24.0));
        let mut auto = self.settings.update_auto;
        if widgets::toggle(ui, id("update-auto", 0), switch, &mut auto, accent) {
            self.settings.update_auto = auto;
            self.save();
            ui.changed();
        }
        rows.finish(ui, at, &mut self.page.plates[2])
    }

    /// What Armorium is.
    fn about_plate_app(&mut self, ui: &mut Ui<'_>, at: Rect, accent: Color) -> f32 {
        let mut rows = self.page_plate(ui, 3, at, "About", accent);
        let text = self.tr.tr_arg(
            "Armorium {}, open-source control software for ASUS and ROG peripherals. MIT licence. Fonts: Tektur and Onest (SIL Open Font License 1.1).",
            &env!("CARGO_PKG_VERSION"),
        );
        let font = onest(14.0, 400);
        let h = ui.text.wrapped_height(&text, font, rows.w, 4).ceil();
        ui.paragraph(rows.row(h), &text, font, p::TEXT, 4);
        rows.finish(ui, at, &mut self.page.plates[3])
    }
}
