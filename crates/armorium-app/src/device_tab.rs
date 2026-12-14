//! The Device tab: the headset's profiles (and switching them while a
//! game runs), the RtsUapx driver and the firmware, and what Armorium
//! knows about the device.
//!
//! A profile keeps the equaliser, the effects, the microphone and the
//! lighting (see [`armorium_engine::profiles`]). Edits on the other tabs
//! change the live settings only; the plate then offers to save them to
//! the loaded profile.
//!
//! The driver is taken from the ASUS files on this PC and the firmware
//! from an official ASUS package the user picks: Armorium ships neither
//! and downloads nothing. Both are worked on off the window's thread; the
//! window hears how it went as [`News`].

use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use armorium_devices::rog_theta71;
use armorium_engine::profiles::{parse_games, Error, Live, Profiles};
use armorium_setup::{firmware, rtsuapx, Step};
use armorium_ui::{id, Align, Color, Id, Rect, TextEdit, Ui, Waker};

use crate::device::{Link, Msg};
use crate::games::Watch;
use crate::settings::{light_text, parse_light};
use crate::sound::{heading, note, note_height, DEVICE, ROW_GAP};
use crate::widgets::{self, onest, palette as p, tektur, MenuItem, Stack};
use crate::worker::{self, Command};
use crate::{model, Armorium, SIDE_W};

/// ASUS's support page of the ROG Theta 7.1 (Armoury Crate is there).
const ASUS_PAGE: &str =
    "https://rog.asus.com/headsets-audio/headsets/usb-headsets/rog-theta-7-1-model/helpdesk_download/";
/// Width of the names before the values ("Firmware", "USB ID").
const KEY_W: f32 = 150.0;
/// Space between the plates.
const GAP: f32 = 18.0;
/// Height of a profile's row.
const PROFILE_ROW: f32 = 34.0;

/// The RtsUapx service.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Driver {
    /// Not a thing on this system.
    #[default]
    None,
    Missing,
    Stopped,
    Running,
    /// Being installed, started or removed.
    Busy,
}

/// The driver and the firmware as they are now.
#[derive(Debug, Default)]
pub struct Found {
    driver: Driver,
    /// The driver's version, if it is a known build.
    version: String,
    /// Armorium installed the driver (so it may remove it).
    ours: bool,
    /// The driver is missing, but ASUS's files on this PC have it.
    on_pc: bool,
    firmware: Option<u16>,
}

/// Updating the firmware.
#[derive(Debug)]
enum Flash {
    Idle,
    /// The checked package waits for the user's yes.
    Confirm(Box<firmware::Package>),
    /// Being written: 0 getting ready, then the steps of
    /// [`armorium_setup::flash`].
    Busy(usize),
}

/// What the threads working on the driver and the firmware tell the
/// window.
#[derive(Debug)]
pub enum News {
    Found(Found),
    /// The driver is being worked on.
    Busy,
    /// The driver was installed or started (its version), or why not.
    Driver(Result<String, String>),
    Removed(Result<(), String>),
    /// ASUS's files on this PC don't have the driver.
    NotOnPc,
    /// Nor does the file the user picked.
    NotInFile(String),
    /// The firmware file the user picked, checked.
    Package(Result<Box<firmware::Package>, String>),
    Step(Step),
    /// The version the headset has after the update, or why it failed.
    Flashed(Result<u16, String>),
}

/// A way for a background thread to reach the window.
struct Tell {
    tx: Sender<Msg>,
    waker: Waker,
}

impl Tell {
    fn news(&self, news: News) {
        let _ = self.tx.send(Msg::Setup(news));
        self.waker.wake();
    }
}

/// What was loaded before a game: profile name, live sound, lighting.
type Before = (Option<String>, Live, String);

/// Something asked for on the Profiles plate, done once it is drawn.
enum Ask {
    Auto(bool),
    Rename(usize, String),
    Games(usize, String),
    Load(usize),
    Delete(usize),
    New,
    Save,
}

/// The tab's state.
pub struct DeviceTab {
    profiles: Profiles,
    /// The game that loaded the current profile, while it runs.
    game: Option<String>,
    /// What was loaded before the game.
    before: Option<Before>,
    /// The games the watcher thread looks for.
    watch: Watch,
    /// The live settings differ from the loaded profile.
    dirty: bool,
    /// The live settings changed since `dirty` was worked out.
    stale: bool,
    /// The text field being typed in, and its text so far.
    edit: Option<(Id, TextEdit)>,
    found: Found,
    flash: Flash,
    /// The tab is showing.
    open: bool,
    /// Heights of the plates in the last frame.
    plates: [f32; 3],
    /// Height of the page in the last frame.
    content_h: f32,
}

impl DeviceTab {
    /// The profiles' names, in their order.
    pub fn profile_names(&self) -> impl Iterator<Item = &str> {
        self.profiles.list.iter().map(|p| p.name.as_str())
    }

    /// Which profile is loaded.
    pub fn active_profile(&self) -> Option<usize> {
        self.profiles.active_index()
    }

    /// Loads the profiles; `watch` is what the game watcher looks at.
    pub fn new(watch: Watch) -> Self {
        let tab = Self {
            profiles: Profiles::load(DEVICE),
            game: None,
            before: None,
            watch,
            dirty: false,
            stale: false,
            edit: None,
            found: Found::default(),
            flash: Flash::Idle,
            open: false,
            plates: [0.0; 3],
            content_h: 0.0,
        };
        tab.rewatch();
        tab
    }

    /// Tells the watcher which games to look for.
    fn rewatch(&self) {
        self.watch.set(if self.profiles.auto {
            self.profiles.all_games()
        } else {
            Vec::new()
        });
    }
}

/// Reads the driver's and the firmware's state (slow: off the window's
/// thread).
fn look() -> Found {
    let (driver, version, ours) = match armorium_setup::driver_status() {
        Err(_) => (Driver::None, String::new(), false),
        Ok(s) if !s.installed => (Driver::Missing, String::new(), false),
        Ok(s) => (
            if s.running {
                Driver::Running
            } else {
                Driver::Stopped
            },
            s.version.unwrap_or("").to_owned(),
            s.ours,
        ),
    };
    Found {
        driver,
        version,
        ours,
        // Only worth reading the ASUS files when they could be used.
        on_pc: driver == Driver::Missing && armorium_setup::find_driver_on_pc().is_some(),
        firmware: armorium_setup::firmware_version(),
    }
}

/// Installs `driver` and reports.
fn install(driver: &rtsuapx::Driver, tell: &Tell) {
    let done = armorium_setup::install_driver(driver);
    tell.news(News::Found(look()));
    tell.news(News::Driver(
        done.map(|s| s.version.unwrap_or("?").to_owned())
            .map_err(|e| e.to_string()),
    ));
}

/// A file picked in the system dialog (Windows), or `None`.
#[cfg(windows)]
fn pick(title: &str, filter: (&str, &[&str])) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title(title)
        .add_filter(filter.0, filter.1)
        .pick_file()
}

#[cfg(not(windows))]
fn pick(_title: &str, _filter: (&str, &[&str])) -> Option<PathBuf> {
    None
}

/// Reads and checks the firmware file the user chose. Files larger than
/// any ASUS package are refused before reading them.
fn read_package(path: &Path) -> Result<firmware::Package, String> {
    let len = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if len > firmware::MAX_FILE {
        return Err(firmware::PackageError::NotAPackage.to_string());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    firmware::open_package(&bytes).map_err(|e| e.to_string())
}

/// Opens ASUS's page in the browser.
fn open_asus_page() {
    let opener = if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(opener).arg(ASUS_PAGE).spawn();
}

/// The rows of a plate, and where the last one ended.
pub(crate) struct Rows {
    stack: Stack,
    end: f32,
    pub(crate) w: f32,
}

impl Rows {
    /// Draws a plate at `at`, `h` high (what it came to in the last
    /// frame), with its heading; the rows follow.
    pub(crate) fn start(ui: &mut Ui<'_>, at: Rect, h: f32, title: &str, accent: Color) -> Self {
        widgets::plate(ui, Rect::new(at.x, at.y, at.w, h), accent);
        Self {
            stack: heading(ui, Rect::new(at.x, at.y, at.w, 0.0), title, ROW_GAP),
            end: at.y + 16.0 + 20.0,
            w: at.w - 40.0,
        }
    }

    /// Ends the plate: keeps its height in `kept` for the next frame,
    /// which comes at once if the height changed. Returns where the
    /// plate ends.
    pub(crate) fn finish(&self, ui: &mut Ui<'_>, at: Rect, kept: &mut f32) -> f32 {
        let h = self.end + 20.0 - at.y;
        if h != *kept {
            *kept = h;
            ui.changed();
        }
        at.y + h
    }

    pub(crate) fn row(&mut self, h: f32) -> Rect {
        let r = self.stack.row(h);
        self.end = r.bottom();
        r
    }

    /// A thin line across the plate.
    pub(crate) fn rule(&mut self, ui: &mut Ui<'_>) {
        let r = self.row(1.0);
        ui.canvas.fill(r, p::EDGE.alpha(0.7));
    }

    /// A note over as many lines as it takes.
    pub(crate) fn note(&mut self, ui: &mut Ui<'_>, text: &str) {
        let r = self.row(note_height(ui, text, self.w));
        note(ui, r, text);
    }

    /// A name and its value; the value may take a few lines.
    fn pair(&mut self, ui: &mut Ui<'_>, key: &str, value: &str, ink: Color, numeric: bool) {
        let font = if numeric {
            tektur(14.0, 400)
        } else {
            onest(14.0, 400)
        };
        let w = self.w - KEY_W - 16.0;
        let h = ui.text.wrapped_height(value, font, w, 4).ceil().max(18.0);
        let mut r = self.row(h);
        let name = r.take_left(KEY_W);
        ui.paragraph(name, key, onest(14.0, 400), p::DIM, 1);
        r.take_left(16.0);
        ui.paragraph(r, value, font, ink, 4);
    }
}

impl Armorium {
    fn tell(&self) -> Tell {
        Tell {
            tx: self.msgs.clone(),
            waker: self.waker.clone(),
        }
    }

    /// Follows the tab opening: the other tabs may have changed the live
    /// settings, and the driver or the headset may have come or gone.
    pub fn show_device(&mut self, open: bool) {
        if open == self.device.open {
            return;
        }
        self.device.open = open;
        if open {
            self.profile_dirty();
            if self.device.found.driver != Driver::Busy {
                self.refresh_setup();
            }
        } else {
            self.device.edit = None;
        }
    }

    /// Reads the driver's and the firmware's state in the background.
    fn refresh_setup(&self) {
        let tell = self.tell();
        std::thread::spawn(move || tell.news(News::Found(look())));
    }

    /// Shows and keeps a lighting from a profile (ignored when it doesn't
    /// parse); the frame's end sends it to the headset.
    fn set_light(&mut self, text: &str) {
        if let Some(light) = parse_light(text) {
            self.hex = model::to_hex(if self.slot == 1 {
                light.secondary
            } else {
                light.primary
            });
            self.light = light;
        }
    }

    /// The live sound or lighting changed: whether it still matches the
    /// loaded profile is worked out when it is next shown.
    pub fn live_changed(&mut self) {
        self.device.stale = true;
    }

    /// The loaded profile, as a button that ends at `right`, centred on
    /// `mid`: its name, the game that loaded it, a dot when the live
    /// settings changed since. A click opens [`Self::profile_menu`].
    pub fn profile_picker(&mut self, ui: &mut Ui<'_>, right: f32, mid: f32, accent: Color) {
        if self.device.stale {
            self.device.stale = false;
            self.profile_dirty();
        }
        let d = &self.device;
        let (name, named) = match d.profiles.active_index() {
            Some(i) => (d.profiles.list[i].name.clone(), true),
            None => (self.tr.tr("None").to_owned(), false),
        };
        let (game, dirty) = (d.game.clone(), d.dirty);
        let label = self.tr.tr("Profile").to_owned();
        let (small, bold) = (onest(12.0, 400), onest(13.0, 600));

        // Padding, gaps and the arrow; then what is there besides the name.
        let label_w = ui.text_width(&label, small);
        let game_w = game
            .as_ref()
            .map_or(0.0, |g| ui.text_width(g, small).min(110.0));
        let mut fixed = 12.0 + label_w + 8.0 + 8.0 + 12.0 + 12.0;
        if game.is_some() {
            fixed += game_w + 8.0;
        }
        if dirty {
            fixed += 7.0 + 8.0;
        }
        let name_w = ui.text_width(&name, bold).min(160.0).min(320.0 - fixed);
        let r = Rect::new(right - fixed - name_w, mid - 17.0, fixed + name_w, 34.0);

        let pick = id("profile-pick", 0);
        let resp = ui.interact(pick, r);
        if resp.clicked {
            self.profile_dirty();
            ui.open_popup(pick, r);
        }
        let open = ui.popup_open(pick);
        let hover = ui.fade(pick, r, open || resp.hovered, widgets::HOVER_TIME);
        let fill = Color::hexa(0xFFFF_FF08).mix(Color::hexa(0xFFFF_FF12), hover);
        ui.canvas.round(r, 6.0, fill, Color::hexa(0xFFFF_FF1A), 1.0);

        let mut x = r.x + 12.0;
        let mut put = |ui: &mut Ui<'_>, w: f32, s: &str, font, ink| {
            ui.label(Rect::new(x, r.y, w, r.h), s, font, ink, Align::Start);
            x += w + 8.0;
        };
        put(ui, label_w, &label, small, p::FAINT);
        let ink = if named { p::TEXT } else { p::DIM };
        put(ui, name_w, &name, bold, ink);
        if let Some(game) = &game {
            put(ui, game_w, game, small, accent);
        }
        let mut x = r.right() - 12.0 - 12.0;
        if dirty {
            let dot = Rect::new(x - 8.0 - 7.0, mid - 3.5, 7.0, 7.0);
            ui.canvas.round(dot, 3.5, p::WARN, Color::NONE, 0.0);
        }
        x -= 2.0;
        ui.canvas.icon(
            Rect::new(x, mid - 8.0, 16.0, 16.0),
            widgets::icons::DOWN,
            24.0,
            p::DIM,
            1.6,
        );
    }

    /// The open menu of [`Self::profile_picker`]: the profiles to load,
    /// then saving to the loaded one, a new one from the live settings and
    /// the Device tab. Call after everything else is drawn.
    pub fn profile_menu(&mut self, ui: &mut Ui<'_>, accent: Color) {
        let pick = id("profile-pick", 0);
        if !ui.popup_open(pick) {
            return;
        }
        let d = &self.device;
        let active = d.profiles.active_index();
        let mut items: Vec<_> = d
            .profiles
            .list
            .iter()
            .enumerate()
            .map(|(i, x)| MenuItem {
                selected: active == Some(i),
                ..MenuItem::new(x.name.as_str())
            })
            .collect();
        let n = items.len();
        if n == 0 {
            items.push(MenuItem {
                enabled: false,
                ..MenuItem::new(self.tr.tr("No profiles yet"))
            });
        }
        let save = match active {
            Some(i) => self
                .tr
                .tr_arg("Save changes to {}", &d.profiles.list[i].name),
            None => self.tr.tr("Save changes").to_owned(),
        };
        items.push(MenuItem {
            enabled: active.is_some() && d.dirty,
            line_before: true,
            ..MenuItem::new(save)
        });
        items.push(MenuItem::new(
            self.tr.tr("New profile from the current settings"),
        ));
        items.push(MenuItem::new(self.tr.tr("Manage profiles")));

        let Some(k) = widgets::menu(ui, pick, &items, 280.0, accent) else {
            return;
        };
        let first = n.max(1);
        match k.checked_sub(first) {
            None => self.profile_ask(Ask::Load(k)),
            Some(0) => self.profile_ask(Ask::Save),
            Some(1) => self.profile_ask(Ask::New),
            _ => self.tab = 3,
        }
        ui.changed();
    }

    /// Works out whether the live settings still match the loaded profile.
    pub fn profile_dirty(&mut self) {
        let d = &self.device;
        let dirty = d.profiles.active_index().is_some_and(|i| {
            let profile = &d.profiles.list[i];
            profile.live() != Live::read(DEVICE)
                || profile
                    .light
                    .as_ref()
                    .is_some_and(|l| *l != light_text(&self.light))
        });
        self.device.dirty = dirty;
    }

    /// Says that a settings file wasn't written, and why.
    fn not_saved(&mut self, why: &dyn std::fmt::Display) {
        let text = self.tr.tr_arg("Settings were not saved: {}", why);
        self.say(text, p::WARN.alpha(0.6), 12);
    }

    /// A plain message, shown for a while.
    fn inform(&mut self, english: &str) {
        let text = self.tr.tr(english).to_owned();
        self.say(text, p::EDGE, 12);
    }

    /// Why something didn't work, with the reason.
    fn warn(&mut self, english: &str, why: &dyn std::fmt::Display) {
        let text = self.tr.tr_arg(english, why);
        self.say(text, p::WARN.alpha(0.6), 12);
    }

    /// Saves the profiles, or says why not.
    fn save_profiles(&mut self) {
        if let Err(e) = self.device.profiles.save(DEVICE) {
            self.not_saved(&e);
        }
    }

    /// Writes `live` as the live settings and `light` as the lighting.
    fn go_live(&mut self, live: &Live, light: Option<&str>) -> bool {
        if let Err(e) = live.write(DEVICE) {
            self.not_saved(&e);
            return false;
        }
        self.reload_audio();
        if let Some(light) = light {
            self.set_light(light);
        }
        true
    }

    /// Loads profile `i` as if it was picked on the tab (the tray's menu,
    /// the hotkey).
    pub fn load_profile(&mut self, i: usize) {
        self.profile_ask(Ask::Load(i));
    }

    /// Loads profile `i` and marks it active.
    fn apply_profile(&mut self, i: usize) -> bool {
        let Some(profile) = self.device.profiles.list.get(i) else {
            return false;
        };
        let (name, live, light) = (profile.name.clone(), profile.live(), profile.light.clone());
        if !self.go_live(&live, light.as_deref()) {
            return false;
        }
        self.device.profiles.active = Some(name);
        self.save_profiles();
        true
    }

    /// The watched programs changed: switches the profile of a running
    /// game on, or puts back what was there before it.
    pub fn games_changed(&mut self, running: &[String]) {
        if !self.device.profiles.auto {
            return;
        }
        let running: Vec<&str> = running.iter().map(String::as_str).collect();
        let d = &self.device;
        let target = d
            .profiles
            .for_games(&running)
            .map(|(i, exe)| (i, exe.to_owned()));
        match (target, d.game.is_some()) {
            // Already on, for this or another of its games.
            (Some((i, _)), true) if d.profiles.active_index() == Some(i) => return,
            (Some((i, exe)), playing) => {
                if !playing {
                    self.device.before = Some((
                        d.profiles.active.clone(),
                        Live::read(DEVICE),
                        light_text(&self.light),
                    ));
                }
                if self.apply_profile(i) {
                    let name = &self.device.profiles.list[i].name;
                    let text = self
                        .tr
                        .tr_arg("Game profile on: {}", &format!("{name} ({exe})"));
                    self.device.game = Some(exe);
                    self.say(text, p::EDGE, 12);
                }
            }
            (None, true) => {
                self.device.game = None;
                if let Some((name, live, light)) = self.device.before.take() {
                    self.go_live(&live, Some(&light));
                    let profiles = &mut self.device.profiles;
                    profiles.active = name.filter(|n| profiles.index(n).is_some());
                    self.save_profiles();
                }
                self.inform("The game was closed: the settings from before are back.");
            }
            (None, false) => return,
        }
        self.profile_dirty();
    }

    /// Does what was asked for on the Profiles plate, saves the profiles
    /// and tells the game watcher. A refused change shows why.
    fn profile_ask(&mut self, ask: Ask) {
        let light = light_text(&self.light);
        let base = self.tr.tr("Profile").to_owned();
        let d = &mut self.device;
        d.edit = None;
        let done = match ask {
            Ask::Auto(on) => {
                d.profiles.auto = on;
                if !on {
                    // Keep what is loaded; just stop following games.
                    d.game = None;
                    d.before = None;
                }
                Ok(())
            }
            Ask::Rename(i, name) => match d.profiles.list.get(i) {
                Some(profile) if profile.name == name.trim() => Ok(()),
                _ => d.profiles.rename(i, &name),
            },
            // The watcher reports a game that already runs within 2 s.
            Ask::Games(i, text) => d.profiles.list.get_mut(i).ok_or(Error::Missing).map(|x| {
                x.games = parse_games(&text);
            }),
            Ask::Delete(i) => d.profiles.delete(i),
            Ask::New => {
                let name = d.profiles.free_name(&base);
                d.profiles.add(&name, Live::read(DEVICE)).map(|i| {
                    d.profiles.list[i].light = Some(light);
                })
            }
            Ask::Save => d.profiles.active_index().ok_or(Error::Missing).map(|i| {
                d.profiles.list[i].take(Live::read(DEVICE));
                d.profiles.list[i].light = Some(light);
            }),
            Ask::Load(i) => {
                // Picking by hand ends the game's turn: nothing is put
                // back when it closes.
                d.game = None;
                d.before = None;
                self.apply_profile(i);
                self.profile_dirty();
                return;
            }
        };
        match done {
            Ok(()) => self.save_profiles(),
            Err(Error::EmptyName) => self.inform("A profile needs a name."),
            Err(Error::Taken) => self.inform("Another profile already has this name."),
            Err(Error::Full) => self.inform("That's as many profiles as a device can keep."),
            Err(Error::Missing) => {}
        }
        self.device.rewatch();
        self.profile_dirty();
    }

    /// Takes in what a thread working on the driver or the firmware says.
    pub fn setup_news(&mut self, news: News) {
        match news {
            News::Found(found) => self.device.found = found,
            News::Busy => self.device.found.driver = Driver::Busy,
            News::Driver(Ok(version)) => {
                let text = self
                    .tr
                    .tr_arg("The RtsUapx driver is running (version {}).", &version);
                self.say(text, p::EDGE, 12);
                // The headset can be opened now.
                let _ = self.tx.send(Command::Refresh);
            }
            News::Driver(Err(e)) | News::Removed(Err(e)) => {
                self.warn("The driver wasn't changed: {}", &e);
            }
            News::Removed(Ok(())) => self.inform("The RtsUapx driver was removed."),
            News::NotOnPc => {
                self.inform("RtsUapx wasn't found in ASUS Armoury Crate on this PC.");
            }
            News::NotInFile(file) => self.warn("RtsUapx isn't in {}.", &file),
            News::Package(Ok(package)) => self.device.flash = Flash::Confirm(package),
            News::Package(Err(e)) => {
                self.warn("Not an ASUS firmware package Armorium can use: {}", &e);
            }
            News::Step(step) => {
                self.device.flash = Flash::Busy(match step {
                    Step::Backup => 1,
                    Step::Write => 2,
                    Step::Reconnect => 3,
                    Step::Verify => 4,
                });
            }
            News::Flashed(done) => {
                self.device.flash = Flash::Idle;
                match done {
                    Ok(version) => {
                        let text = self.tr.tr_arg(
                            "The headset now has firmware {}. The old firmware was backed up.",
                            &firmware::version_text(version),
                        );
                        self.say(text, p::EDGE, 12);
                    }
                    Err(e) => {
                        let text = self.tr.tr_arg("The firmware wasn't updated: {}", &e);
                        self.say(text, p::WARN.alpha(0.6), 30);
                    }
                }
            }
        }
    }

    /// Runs `work` on the driver in the background; the plate shows
    /// "Working on it..." meanwhile.
    fn driver_work(&mut self, work: impl FnOnce(&Tell) + Send + 'static) {
        self.device.found.driver = Driver::Busy;
        let tell = self.tell();
        std::thread::spawn(move || work(&tell));
    }

    /// "Install from Armoury Crate".
    fn install_from_pc(&mut self) {
        self.driver_work(|tell| match armorium_setup::find_driver_on_pc() {
            Some((_, driver)) => install(&driver, tell),
            None => {
                tell.news(News::Found(look()));
                tell.news(News::NotOnPc);
            }
        });
    }

    /// "Choose a file...": R2Clib64.dll or RtsUapx.sys.
    fn install_from_file(&self) {
        let tell = self.tell();
        std::thread::spawn(move || {
            let Some(path) = pick(
                "RtsUapx: R2Clib64.dll from Armoury Crate or RtsUapx.sys",
                ("R2Clib64.dll / RtsUapx.sys", &["dll", "sys"]),
            ) else {
                return;
            };
            match rtsuapx::from_file(&path) {
                Ok(Some(driver)) => {
                    tell.news(News::Busy);
                    install(&driver, &tell);
                }
                Ok(None) => tell.news(News::NotInFile(path.display().to_string())),
                Err(e) => tell.news(News::Driver(Err(e.to_string()))),
            }
        });
    }

    /// "Start the driver".
    fn start_driver(&mut self) {
        self.driver_work(|tell| {
            let done = armorium_setup::start_driver();
            tell.news(News::Found(look()));
            tell.news(News::Driver(
                done.map(|s| s.version.unwrap_or("?").to_owned())
                    .map_err(|e| e.to_string()),
            ));
        });
    }

    /// "Remove the driver" (only one Armorium installed).
    fn remove_driver(&mut self) {
        self.driver_work(|tell| {
            let done = armorium_setup::remove_driver();
            tell.news(News::Found(look()));
            tell.news(News::Removed(done.map_err(|e| e.to_string())));
        });
    }

    /// "Update from an ASUS file...": the picked file is checked, then
    /// the plate asks before anything is written.
    fn pick_firmware(&self) {
        let tell = self.tell();
        std::thread::spawn(move || {
            let Some(path) = pick(
                "ROG Theta 7.1 firmware from ASUS (Theta_v0034.zip)",
                ("ASUS firmware package", &["zip", "exe"]),
            ) else {
                return;
            };
            let checked = read_package(&path)
                .map(Box::new)
                .map_err(|e| format!("{}: {e}", path.display()));
            tell.news(News::Package(checked));
        });
    }

    /// The user said yes: writes the waiting package to the headset.
    fn write_firmware(&mut self) {
        let Flash::Confirm(package) = std::mem::replace(&mut self.device.flash, Flash::Idle) else {
            return;
        };
        self.device.flash = Flash::Busy(0);
        // Armorium lets go of the headset while ASUS's tool owns it.
        let _ = self.tx.send(Command::Hold(true));
        let (tell, tx) = (self.tell(), self.tx.clone());
        std::thread::spawn(move || {
            let done = armorium_setup::flash(&package, &mut |step| tell.news(News::Step(step)));
            let _ = tx.send(Command::Hold(false));
            tell.news(News::Found(look()));
            tell.news(News::Flashed(
                done.map(|report| report.after).map_err(|e| e.to_string()),
            ));
        });
    }

    /// The tab, under the header that ends at `top`.
    pub fn device_tab(&mut self, ui: &mut Ui<'_>, top: f32, accent: Color) {
        let (w, h) = ui.size;
        // The page scrolls in a low window; its thumb goes in the margin.
        let view = Rect::new(SIDE_W, top, w - SIDE_W, h - top);
        let mut content_h = 0.0;
        let thumb = ui.scroll(
            id("device-page", 0),
            view,
            self.device.content_h,
            |ui, y| {
                let page = Rect::new(SIDE_W + 32.0, y + 18.0, w - SIDE_W - 64.0, 0.0);
                let y = self.profiles_plate(ui, page, accent) + GAP;
                let y = self.setup_plate(ui, Rect::new(page.x, y, page.w, 0.0), accent) + GAP;
                let end = self.about_plate(ui, Rect::new(page.x, y, page.w, 0.0), accent);
                content_h = end - page.y + 18.0 + 8.0;
            },
        );
        crate::scroll_thumb(ui, id("device-thumb", 0), thumb);
        if content_h != self.device.content_h {
            self.device.content_h = content_h;
            ui.changed();
        }
    }

    /// Starts plate `k` at `at`, as tall as it came out in the last frame.
    fn plate_start(
        &mut self,
        ui: &mut Ui<'_>,
        k: usize,
        at: Rect,
        title: &str,
        accent: Color,
    ) -> Rows {
        let title = self.tr.tr(title).to_owned();
        Rows::start(ui, at, self.device.plates[k], &title, accent)
    }

    /// Ends plate `k`; returns where it ends.
    fn plate_end(&mut self, ui: &mut Ui<'_>, k: usize, at: Rect, rows: &Rows) -> f32 {
        rows.finish(ui, at, &mut self.device.plates[k])
    }

    /// The profiles: switching for games, the list, new and save.
    fn profiles_plate(&mut self, ui: &mut Ui<'_>, at: Rect, accent: Color) -> f32 {
        let mut rows = self.plate_start(ui, 0, at, "Profiles", accent);
        let mut ask = None;

        let about = self
            .tr
            .tr("A profile keeps this device's equaliser, effects, microphone and lighting. While one of its games runs it is loaded by itself; when the game closes, the settings from before come back.")
            .to_owned();
        let about_h = note_height(ui, &about, rows.w - 42.0 - 24.0);
        let mut area = rows.row(18.0 + 4.0 + about_h);
        let switch = area.take_right(42.0);
        let switch = Rect::new(switch.x, switch.y + (area.h - 24.0) / 2.0, 42.0, 24.0);
        let mut auto = self.device.profiles.auto;
        if widgets::toggle(ui, id("profile-auto", 0), switch, &mut auto, accent) {
            ask = Some(Ask::Auto(auto));
        }
        area.take_right(24.0);
        let s = self.tr.tr("Switch for games").to_owned();
        let title = area.take_top(18.0);
        ui.label(title, &s, onest(14.0, 600), p::TEXT, Align::Start);
        area.take_top(4.0);
        note(ui, area, &about);
        rows.rule(ui);

        let list: Vec<(String, String)> = self
            .device
            .profiles
            .list
            .iter()
            .map(|x| (x.name.clone(), x.games.join(", ")))
            .collect();
        let active = self.device.profiles.active_index();
        if list.is_empty() {
            let s = self
                .tr
                .tr("No profiles yet. Set up the sound, microphone and lighting, then make a profile from them.")
                .to_owned();
            rows.note(ui, &s);
        } else {
            let mut head = rows.row(16.0);
            head.take_left(18.0);
            let font = onest(12.0, 400);
            let s = self.tr.tr("Name").to_owned();
            ui.label(head.take_left(200.0), &s, font, p::FAINT, Align::Start);
            head.take_left(10.0);
            let s = self
                .tr
                .tr("Games (program files, comma between them)")
                .to_owned();
            ui.label(head, &s, font, p::FAINT, Align::Start);
        }
        let load = self.tr.tr("Load").to_owned();
        let delete = self.tr.tr("Delete").to_owned();
        let button = |ui: &mut Ui<'_>, s: &str| ui.text_width(s, onest(13.0, 600)).ceil() + 26.0;
        let (load_w, delete_w) = (button(ui, &load), button(ui, &delete));
        for (i, (name, games)) in list.iter().enumerate() {
            let mut row = rows.row(PROFILE_ROW);
            let dot = Rect::new(row.x, row.y + (row.h - 8.0) / 2.0, 8.0, 8.0);
            let ink = if active == Some(i) {
                accent
            } else {
                Color::hexa(0xFFFF_FF1F)
            };
            ui.canvas.round(dot, 4.0, ink, Color::NONE, 0.0);
            row.take_left(18.0);
            let edit = &mut self.device.edit;
            let at = row.take_left(200.0);
            if let Some(s) = widgets::field(ui, id("profile-name", i), at, (name, ""), edit, accent)
            {
                ask = Some(Ask::Rename(i, s));
            }
            let at = (row.take_right(delete_w).x, row.y + 2.0);
            if widgets::small_button(ui, id("profile-delete", i), at, &delete).0 {
                ask = Some(Ask::Delete(i));
            }
            row.take_right(10.0);
            let at = (row.take_right(load_w).x, row.y + 2.0);
            if widgets::small_button(ui, id("profile-load", i), at, &load).0 {
                ask = Some(Ask::Load(i));
            }
            row.take_right(10.0);
            row.take_left(10.0);
            let text = (games.as_str(), "cs2.exe, valorant.exe");
            if let Some(s) = widgets::field(ui, id("profile-games", i), row, text, edit, accent) {
                ask = Some(Ask::Games(i, s));
            }
        }

        let row = rows.row(30.0);
        let s = self
            .tr
            .tr("New profile from the current settings")
            .to_owned();
        let (clicked, new) = widgets::small_button(ui, id("profile-new", 0), (row.x, row.y), &s);
        if clicked {
            ask = Some(Ask::New);
        }
        if let Some(i) = active.filter(|_| self.device.dirty) {
            let s = self.tr.tr_arg("Save changes to {}", &list[i].0);
            let at = (new.right() + 8.0, row.y);
            if widgets::small_button(ui, id("profile-save", 0), at, &s).0 {
                ask = Some(Ask::Save);
            }
        }
        if let Some(ask) = ask {
            self.profile_ask(ask);
            ui.changed();
        }
        self.plate_end(ui, 0, at, &rows)
    }

    /// The driver's line and what can be done about it.
    fn driver_rows(&mut self, ui: &mut Ui<'_>, rows: &mut Rows, accent: Color) {
        let f = &self.device.found;
        let (driver, ours, on_pc) = (f.driver, f.ours, f.on_pc);
        let (status, ink) = match driver {
            Driver::Running if f.version.is_empty() => (
                self.tr
                    .tr("Running, a build Armorium doesn't know yet")
                    .to_owned(),
                p::OK,
            ),
            Driver::Running => (self.tr.tr_arg("Running, version {}", &f.version), p::OK),
            Driver::Stopped => (self.tr.tr("Installed, but not running").to_owned(), p::WARN),
            Driver::Busy => (self.tr.tr("Working on it...").to_owned(), p::DIM),
            _ => (self.tr.tr("Not installed").to_owned(), p::WARN),
        };
        let s = self.tr.tr("RtsUapx driver").to_owned();
        rows.pair(ui, &s, &status, ink, false);

        if driver == Driver::Missing {
            let s = self
                .tr
                .tr(if on_pc {
                    "Found in ASUS Armoury Crate on this PC. Armorium installs it from there: it ships no ASUS or Realtek files and downloads nothing."
                } else {
                    "The lighting needs Realtek's RtsUapx driver, which comes with ASUS Armoury Crate (AURA Headset Component). Install Armoury Crate, then install the driver here; Armoury Crate can be removed afterwards. Or choose R2Clib64.dll copied from a PC that has it."
                })
                .to_owned();
            rows.note(ui, &s);
        }
        if driver == Driver::Running && !ours {
            let s = self
                .tr
                .tr("Installed by ASUS Armoury Crate. Before removing Armoury Crate, keep a copy of R2Clib64.dll from C:\\Program Files\\ASUS\\AacHeadSet: the driver goes with it.")
                .to_owned();
            rows.note(ui, &s);
        }

        if matches!(driver, Driver::Missing | Driver::Stopped)
            || (driver == Driver::Running && ours)
        {
            let mut row = rows.row(40.0);
            let label = |english: &str| self.tr.tr(english).to_owned();
            let (main, file, remove, again) = (
                label(match driver {
                    Driver::Missing if on_pc => "Install from Armoury Crate",
                    Driver::Missing => "Get Armoury Crate from ASUS",
                    _ => "Start the driver",
                }),
                label("Choose a file..."),
                label("Remove the driver"),
                label("Check again"),
            );
            if driver != Driver::Running {
                // Some translations are longer than the button's usual width.
                let w = ui.text_width(&main, onest(14.0, 600)).ceil() + 36.0;
                let at = row.take_left(w.max(240.0));
                row.take_left(10.0);
                if widgets::action_button(ui, id("driver", 0), at, &main, true) {
                    match driver {
                        Driver::Missing if on_pc => self.install_from_pc(),
                        Driver::Missing => open_asus_page(),
                        _ => self.start_driver(),
                    }
                }
            }
            let mut chip = |ui: &mut Ui<'_>, n: usize, w: f32, s: &str| {
                let at = row.take_left(w);
                row.take_left(10.0);
                let at = Rect::new(at.x, at.y + 3.0, at.w, 34.0);
                widgets::chip(ui, id("driver", n), at, s, false, accent, false)
            };
            if driver == Driver::Missing && chip(ui, 1, 170.0, &file) {
                self.install_from_file();
            }
            if driver == Driver::Running && chip(ui, 2, 190.0, &remove) {
                self.remove_driver();
            }
            if driver != Driver::Running && chip(ui, 3, 150.0, &again) {
                self.refresh_setup();
            }
            ui.changed();
        }
        if matches!(driver, Driver::Missing | Driver::Stopped) {
            let s = self.tr.tr("Needs Administrator.").to_owned();
            rows.note(ui, &s);
        }
        rows.rule(ui);
    }

    /// The driver and the firmware.
    fn setup_plate(&mut self, ui: &mut Ui<'_>, at: Rect, accent: Color) -> f32 {
        let mut rows = self.plate_start(ui, 1, at, "Driver and firmware", accent);
        if self.device.found.driver != Driver::None {
            self.driver_rows(ui, &mut rows, accent);
        }

        let version = self.device.found.firmware.map(firmware::version_text);
        let s = self.tr.tr("Firmware").to_owned();
        match &version {
            Some(v) => rows.pair(ui, &s, v, p::TEXT, true),
            None => {
                let none = self.tr.tr("The headset isn't plugged in").to_owned();
                rows.pair(ui, &s, &none, p::DIM, false);
            }
        }
        let idle = matches!(self.device.flash, Flash::Idle);
        if cfg!(windows) && idle && version.is_some() {
            let row = rows.row(34.0);
            let s = self.tr.tr("Update from an ASUS file...").to_owned();
            let at = Rect::new(row.x, row.y, 260.0, 34.0);
            if widgets::chip(ui, id("firmware", 0), at, &s, false, accent, false) {
                self.pick_firmware();
            }
        }
        if cfg!(windows) && idle {
            let s = self
                .tr
                .tr("Only ASUS's official package is accepted (like Theta_v0034.zip), checked by its fingerprint. Armorium downloads nothing.")
                .to_owned();
            rows.note(ui, &s);
        }
        let font = onest(14.0, 400);
        if let Flash::Confirm(package) = &self.device.flash {
            let new = firmware::version_text(package.version);
            let s = self.tr.tr_arg(
                "Write firmware {} to the headset? Keep it plugged straight into the PC and don't unplug it until this is done. The current firmware is backed up first.",
                &new,
            );
            let h = ui.text.wrapped_height(&s, font, rows.w, 4).ceil();
            ui.paragraph(rows.row(h), &s, font, p::WARN, 4);
            let mut row = rows.row(40.0);
            let s = self.tr.tr_arg("Write firmware {}", &new);
            let write = row.take_left(240.0);
            row.take_left(10.0);
            let cancel = Rect::new(row.x, row.y + 3.0, 120.0, 34.0);
            if widgets::action_button(ui, id("firmware", 1), write, &s, true) {
                self.write_firmware();
                ui.changed();
            }
            let s = self.tr.tr("Cancel").to_owned();
            if widgets::chip(ui, id("firmware", 2), cancel, &s, false, accent, false) {
                self.device.flash = Flash::Idle;
                ui.changed();
            }
        }
        if let Flash::Busy(step) = self.device.flash {
            let s = self
                .tr
                .tr([
                    "Getting ready...",
                    "Backing up the current firmware...",
                    "Writing... Don't unplug the headset.",
                    "Waiting for the headset to come back...",
                    "Checking what was written...",
                ][step.min(4)])
                .to_owned();
            let h = ui.text.wrapped_height(&s, font, rows.w, 2).ceil();
            ui.paragraph(rows.row(h), &s, font, p::WARN, 2);
        }
        if cfg!(target_os = "linux") {
            let s = self
                .tr
                .tr("Updating the firmware uses ASUS's tool and needs Windows.")
                .to_owned();
            rows.note(ui, &s);
        }
        self.plate_end(ui, 1, at, &rows)
    }

    /// What Armorium knows about the device.
    fn about_plate(&mut self, ui: &mut Ui<'_>, at: Rect, accent: Color) -> f32 {
        let mut rows = self.plate_start(ui, 2, at, "About this device", accent);
        let connection = if self.link == Link::Demo {
            "Demo, nothing is sent"
        } else if cfg!(windows) {
            "RtsUapx, the Realtek driver installed with Armoury Crate (needs Administrator)"
        } else {
            "None on this system yet"
        };
        let about = [
            ("Status", self.tr.tr(self.link.label()).to_owned()),
            ("USB ID", rog_theta71::IDS[0].to_string()),
            ("Connection", self.tr.tr(connection).to_owned()),
            (
                "Lighting",
                self.tr.tr_arg(
                    "{} LEDs in 2 zones, the left and right ear cups",
                    &worker::LEDS,
                ),
            ),
            (
                "Equalizer",
                self.tr
                    .tr("On the PC, Armorium's own engine (the headset has none of its own)")
                    .to_owned(),
            ),
            (
                "Microphone",
                self.tr
                    .tr("On the PC, Armorium's own engine: noise suppression (RNNoise), gate, clarity, compressor")
                    .to_owned(),
            ),
        ];
        for (key, value) in about {
            let key = self.tr.tr(key).to_owned();
            rows.pair(ui, &key, &value, p::TEXT, false);
        }
        self.plate_end(ui, 2, at, &rows)
    }
}
