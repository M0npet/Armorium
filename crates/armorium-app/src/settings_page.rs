//! The Settings page (bottom of the sidebar): the window's language, its
//! background and the size of the interface, new versions of Armorium and
//! the About block.
//!
//! Looking for a new version, downloading and checking the installer is
//! [`crate::release`]; it runs off the window's thread and the window
//! hears how it went as [`News`].

use std::time::{Duration, Instant};

use armorium_ui::{id, Align, Color, Rect, Ui, WindowCommand};

use crate::device::Msg;
use crate::device_tab::Rows;
use crate::release::{self, Release};
use crate::settings::{Backdrop, Language, ZOOMS};
use crate::sound::{note, note_height};
use crate::widgets::{self, onest, palette as p, tektur};
use crate::{Armorium, SIDE_W};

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
    /// Per cent of the installer that came in.
    Progress(u8),
    /// The installer was started, or why not.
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
    /// Heights of the plates in the last frame.
    plates: [f32; 4],
    /// Height of the page in the last frame.
    content_h: f32,
}

impl SettingsPage {
    pub fn new() -> Self {
        Self {
            update: Update::Idle,
            release: None,
            asked: None,
            plates: [0.0; 4],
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

impl Armorium {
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
        rows.finish(ui, at, &mut self.page.plates[1])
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
