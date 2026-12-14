//! The Device tab: the headset's profiles (and switching them while a
//! game's window is in front), the RtsUapx driver and the firmware, and
//! what Armorium knows about the device.
//!
//! A profile keeps the equaliser, the effects, the microphone and the
//! lighting (see [`armorium_engine::profiles`]); ticks say which of them
//! loading it changes. Its games are picked from the ones installed on
//! this PC (see [`crate::games`]). One profile may be the default: it
//! comes back when the game's window goes to the background. Edits on the
//! other tabs change the live settings only; the plate then offers to save
//! them to the loaded profile.
//!
//! The driver is taken from the ASUS files on this PC and the firmware
//! from an official ASUS package the user picks: Armorium ships neither
//! and downloads nothing. Both are worked on off the window's thread; the
//! window hears how it went as [`News`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use armorium_devices::rog_theta71;
use armorium_engine::profiles::{Error, Game, Live, Profiles};
use armorium_setup::{firmware, rtsuapx, Step};
use armorium_ui::{id, Align, Color, Id, Image, Rect, TextEdit, Ui, Waker};

use crate::device::{Link, Msg};
use crate::games::{self, Front, Icon, Installed};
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
/// Height of a game's tile in a profile.
const TILE: f32 = 32.0;
/// Most installed games listed at once under the search field.
const SHOWN_GAMES: usize = 8;
/// How long a profile switch for a game is shown, in seconds.
const SWITCH_TOAST: u64 = 4;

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
    /// The games installed on this PC.
    Installed(Vec<Installed>),
    /// Icons of programs (lower-case paths) asked for.
    Icons(Vec<(String, Option<Icon>)>),
    /// A program picked as a game for profile `.0`.
    Picked(usize, PathBuf),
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
    /// Make it the default (or no longer).
    Default(usize, bool),
    /// Tick a part: 0 lighting, 1 sound, 2 microphone.
    Part(usize, u8, bool),
    AddGame(usize, Game),
    RemoveGame(usize, usize),
    /// Open the "Add a game" panel under a profile (or close it).
    Adding(Option<usize>),
    Load(usize),
    Delete(usize),
    New,
    Save,
}

/// The tab's state.
pub struct DeviceTab {
    profiles: Profiles,
    /// The game that loaded the current profile, while it is in front.
    game: Option<String>,
    /// What was loaded before the game (when there is no default).
    before: Option<Before>,
    /// Whether the watcher thread looks at the window in front.
    watch: Front,
    /// The program in front, as the watcher last said.
    front: String,
    /// The profile whose "Add a game" panel is open.
    adding: Option<usize>,
    /// The panel's search field wants the keyboard.
    focus_search: bool,
    /// What was typed in the search field.
    search: String,
    /// The installed games (`None`: not looked for yet).
    installed: Option<Vec<Installed>>,
    /// They are being looked for.
    scanning: bool,
    /// Icons of programs by lower-case path (`None`: none, or on the way).
    icons: HashMap<String, Option<Image>>,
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

    /// Loads the profiles; `watch` switches the game watcher on and off.
    pub fn new(watch: Front) -> Self {
        let tab = Self {
            profiles: Profiles::load(DEVICE),
            game: None,
            before: None,
            watch,
            front: String::new(),
            adding: None,
            focus_search: false,
            search: String::new(),
            installed: None,
            scanning: false,
            icons: HashMap::new(),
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

    /// Tells the watcher whether to look.
    fn rewatch(&self) {
        self.watch.set(self.profiles.auto);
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

/// Key of a program's icon: its path in lower case.
fn icon_key(exe: &Path) -> String {
    exe.to_string_lossy().to_lowercase().replace('\\', "/")
}

/// An icon's pixels as a picture to draw.
fn to_image(icon: &Icon) -> Option<Image> {
    Image::from_rgba(icon.w, icon.h, &icon.rgba).ok()
}

/// An installed game as a profile's game: any program in its folder
/// counts.
fn as_game(g: &Installed) -> Game {
    Game {
        name: g.name.clone(),
        exe: g
            .exe
            .as_ref()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_default(),
        folder: g.folder.to_string_lossy().into_owned(),
    }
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
            self.device.adding = None;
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
            !profile.holds(&Live::read(DEVICE))
                || profile
                    .light_to_load()
                    .is_some_and(|l| l != light_text(&self.light))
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
        let live = profile.merge(Live::read(DEVICE));
        let (name, light) = (
            profile.name.clone(),
            profile.light_to_load().map(str::to_owned),
        );
        if !self.go_live(&live, light.as_deref()) {
            return false;
        }
        self.device.profiles.active = Some(name);
        self.save_profiles();
        true
    }

    /// The program in front changed (`program`: its path, empty for none).
    pub fn front_changed(&mut self, program: String) {
        self.device.front = program;
        self.follow_front();
    }

    /// Loads the profile of the game in front; when the game goes to the
    /// background, the default profile, or else what was there before.
    fn follow_front(&mut self) {
        if !self.device.profiles.auto {
            return;
        }
        let d = &self.device;
        let target = d.profiles.for_program(&d.front).map(|i| {
            let game = d.profiles.list[i]
                .games
                .iter()
                .find(|g| g.matches(&d.front))
                .map(|g| g.shown().to_owned())
                .unwrap_or_default();
            (i, game)
        });
        let default = d.profiles.default_index();
        match target {
            Some((i, game)) => {
                if d.game.is_none() && default.is_none() {
                    self.device.before = Some((
                        d.profiles.active.clone(),
                        Live::read(DEVICE),
                        light_text(&self.light),
                    ));
                }
                if self.device.profiles.active_index() != Some(i) && self.apply_profile(i) {
                    let name = &self.device.profiles.list[i].name;
                    let text = self
                        .tr
                        .tr_arg("Game profile on: {}", &format!("{name} ({game})"));
                    self.say(text, p::EDGE, SWITCH_TOAST);
                }
                self.device.game = Some(game);
            }
            None if d.game.is_some() => {
                self.device.game = None;
                if let Some(k) = default {
                    self.device.before = None;
                    if self.device.profiles.active_index() != Some(k) && self.apply_profile(k) {
                        let name = self.device.profiles.list[k].name.clone();
                        let text = self.tr.tr_arg("Default profile on: {}", &name);
                        self.say(text, p::EDGE, SWITCH_TOAST);
                    }
                } else if let Some((name, live, light)) = self.device.before.take() {
                    self.go_live(&live, Some(&light));
                    let profiles = &mut self.device.profiles;
                    profiles.active = name.filter(|n| profiles.index(n).is_some());
                    self.save_profiles();
                    let text = self
                        .tr
                        .tr("The game went to the background: the settings from before are back.")
                        .to_owned();
                    self.say(text, p::EDGE, SWITCH_TOAST);
                }
            }
            // Nothing loaded yet (Armorium just started): the default.
            None => {
                if let Some(k) = default.filter(|_| d.profiles.active.is_none()) {
                    self.apply_profile(k);
                }
            }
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
            Ask::Default(i, on) => {
                d.profiles.set_default(on.then_some(i));
                Ok(())
            }
            Ask::Part(i, part, on) => {
                d.profiles
                    .list
                    .get_mut(i)
                    .ok_or(Error::Missing)
                    .map(|x| match part {
                        0 => x.parts.light = on,
                        1 => x.parts.sound = on,
                        _ => x.parts.mic = on,
                    })
            }
            Ask::AddGame(i, game) => d.profiles.list.get_mut(i).ok_or(Error::Missing).map(|x| {
                x.add_game(game);
                d.adding = None;
                d.search.clear();
            }),
            Ask::RemoveGame(i, k) => d.profiles.list.get_mut(i).ok_or(Error::Missing).map(|x| {
                if k < x.games.len() {
                    x.games.remove(k);
                }
            }),
            Ask::Adding(i) => {
                d.adding = i;
                d.search.clear();
                d.focus_search = i.is_some();
                if i.is_some() && d.installed.is_none() && !d.scanning {
                    d.scanning = true;
                    let tell = self.tell();
                    std::thread::spawn(move || tell.news(News::Installed(games::installed())));
                }
                return;
            }
            Ask::Delete(i) => {
                d.adding = None;
                d.profiles.delete(i)
            }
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
        // A game added, the default changed: what is in front may matter now.
        self.follow_front();
    }

    /// Takes in what a thread working on the driver or the firmware says.
    pub fn setup_news(&mut self, news: News) {
        match news {
            News::Found(found) => self.device.found = found,
            News::Installed(list) => {
                let d = &mut self.device;
                d.scanning = false;
                let mut list = list;
                for g in &mut list {
                    if let (Some(exe), Some(icon)) = (&g.exe, g.icon.take()) {
                        d.icons.insert(icon_key(exe), to_image(&icon));
                    }
                }
                d.installed = Some(list);
            }
            News::Icons(icons) => {
                for (key, icon) in icons {
                    let image = icon.as_ref().and_then(to_image);
                    self.device.icons.insert(key, image);
                }
            }
            News::Picked(i, path) => {
                let game = Game::program(&path.to_string_lossy());
                self.profile_ask(Ask::AddGame(i, game));
            }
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
            .tr("A profile keeps this device's equaliser, effects, microphone and lighting. While a game's window is in front, its profile is loaded; switch away from the game and the default profile, or what was there before, comes back.")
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

        let n = self.device.profiles.list.len();
        if n == 0 {
            let s = self
                .tr
                .tr("No profiles yet. Set up the sound, microphone and lighting, then make a profile from them.")
                .to_owned();
            rows.note(ui, &s);
        }
        self.ask_icons();
        for i in 0..n {
            if i > 0 {
                rows.rule(ui);
            }
            self.profile_card(ui, &mut rows, i, accent, &mut ask);
        }
        rows.rule(ui);

        let active = self.device.profiles.active_index();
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
            let name = self.device.profiles.list[i].name.clone();
            let s = self.tr.tr_arg("Save changes to {}", &name);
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

    /// One profile: its name, default, load and delete; what it loads;
    /// its games; and the "Add a game" panel when it is open.
    fn profile_card(
        &mut self,
        ui: &mut Ui<'_>,
        rows: &mut Rows,
        i: usize,
        accent: Color,
        ask: &mut Option<Ask>,
    ) {
        let d = &self.device;
        let profile = &d.profiles.list[i];
        let (name, parts) = (profile.name.clone(), profile.parts);
        let games: Vec<(String, Option<String>)> = profile
            .games
            .iter()
            .map(|g| {
                let key = (!g.exe.is_empty()).then(|| icon_key(Path::new(&g.exe)));
                (g.shown().to_owned(), key)
            })
            .collect();
        let active = d.profiles.active_index() == Some(i);
        let is_default = d.profiles.default_index() == Some(i);
        let adding = d.adding == Some(i);

        // Name, default, load, delete.
        let mut row = rows.row(PROFILE_ROW);
        let dot = Rect::new(row.x, row.y + (row.h - 8.0) / 2.0, 8.0, 8.0);
        let ink = if active {
            accent
        } else {
            Color::hexa(0xFFFF_FF1F)
        };
        ui.canvas.round(dot, 4.0, ink, Color::NONE, 0.0);
        row.take_left(18.0);
        let edit = &mut self.device.edit;
        let at = row.take_left(220.0);
        if let Some(s) = widgets::field(ui, id("profile-name", i), at, (&name, ""), edit, accent) {
            *ask = Some(Ask::Rename(i, s));
        }
        row.take_left(10.0);
        let s = self.tr.tr("Default").to_owned();
        let w = ui.text_width(&s, onest(13.0, 600)).ceil() + 28.0;
        let chip = Rect::new(row.x, row.y + 2.0, w, 30.0);
        if widgets::chip(
            ui,
            id("profile-default", i),
            chip,
            &s,
            is_default,
            accent,
            false,
        ) {
            *ask = Some(Ask::Default(i, !is_default));
        }
        let load = self.tr.tr("Load").to_owned();
        let delete = self.tr.tr("Delete").to_owned();
        let button = |ui: &mut Ui<'_>, s: &str| ui.text_width(s, onest(13.0, 600)).ceil() + 26.0;
        let (load_w, delete_w) = (button(ui, &load), button(ui, &delete));
        let at = (row.take_right(delete_w).x, row.y + 2.0);
        if widgets::small_button(ui, id("profile-delete", i), at, &delete).0 {
            *ask = Some(Ask::Delete(i));
        }
        row.take_right(10.0);
        let at = (row.take_right(load_w).x, row.y + 2.0);
        if widgets::small_button(ui, id("profile-load", i), at, &load).0 {
            *ask = Some(Ask::Load(i));
        }

        // What loading it changes.
        let mut row = rows.row(26.0);
        row.take_left(18.0);
        let s = self.tr.tr("Loads:").to_owned();
        let w = ui.text_width(&s, onest(13.0, 400)).ceil() + 12.0;
        ui.label(row.take_left(w), &s, onest(13.0, 400), p::DIM, Align::Start);
        for (k, (label, mut on)) in [
            ("Lighting", parts.light),
            ("Sound", parts.sound),
            ("Microphone", parts.mic),
        ]
        .into_iter()
        .enumerate()
        {
            let label = self.tr.tr(label).to_owned();
            let at = (row.x, row.y);
            let part = id("profile-part", i * 3 + k);
            let (flipped, r) = widgets::check(ui, part, at, &label, &mut on, accent);
            if flipped {
                *ask = Some(Ask::Part(i, k as u8, on));
            }
            row.take_left(r.w + 16.0);
        }

        // Its games, as tiles that wrap, then "Add a game".
        let font = onest(13.0, 500);
        let add = self.tr.tr("+ Add a game").to_owned();
        let add_w = ui.text_width(&add, onest(13.0, 600)).ceil() + 26.0;
        let left = rows.stack.left() + 18.0;
        let right = left - 18.0 + rows.w;
        let widths: Vec<f32> = games
            .iter()
            .map(|(g, _)| 8.0 + 20.0 + 8.0 + ui.text_width(g, font).ceil().min(220.0) + 34.0)
            .chain(Some(add_w))
            .collect();
        let mut spots = Vec::with_capacity(widths.len());
        let (mut x, mut line) = (left, 0usize);
        for w in &widths {
            if x > left && x + w > right {
                x = left;
                line += 1;
            }
            spots.push((x, line));
            x += w + 8.0;
        }
        let lines = line + 1;
        let area = rows.row(lines as f32 * (TILE + 6.0) - 6.0);
        let top = |line: usize| area.y + line as f32 * (TILE + 6.0);
        for (k, ((game, key), &(x, line))) in games.iter().zip(&spots).enumerate() {
            let r = Rect::new(x, top(line), widths[k], TILE);
            let line_ink = Color::hexa(0xFFFF_FF14);
            ui.canvas
                .round(r, 6.0, Color::hexa(0xFFFF_FF0A), line_ink, 1.0);
            let pic = Rect::new(r.x + 8.0, r.y + 6.0, 20.0, 20.0);
            self.draw_icon(ui, pic, game, key.as_deref());
            let text = Rect::new(pic.right() + 8.0, r.y, r.w - 36.0 - 34.0, r.h);
            ui.label(text, game, font, p::TEXT, Align::Start);
            let cross = Rect::new(r.right() - 27.0, r.y + 5.0, 22.0, 22.0);
            let gone = id("game-remove", i * 64 + k);
            if widgets::icon_button(ui, gone, cross, widgets::icons::CLOSE, 14.0, false) {
                *ask = Some(Ask::RemoveGame(i, k));
            }
        }
        let (x, line) = spots[games.len()];
        if widgets::small_button(ui, id("game-add", i), (x, top(line) + 1.0), &add).0 {
            *ask = Some(Ask::Adding(if adding { None } else { Some(i) }));
        }

        if adding {
            self.add_game_panel(ui, rows, i, accent, ask);
        }
    }

    /// Under a profile: a search over the installed games, and picking or
    /// typing a program for anything not found.
    fn add_game_panel(
        &mut self,
        ui: &mut Ui<'_>,
        rows: &mut Rows,
        i: usize,
        accent: Color,
        ask: &mut Option<Ask>,
    ) {
        let left = rows.stack.left() + 18.0;
        let w = rows.w - 18.0;
        let search = id("game-search", i);
        if self.device.focus_search {
            self.device.focus_search = false;
            ui.focus(Some(search));
            self.device.edit = Some((search, TextEdit::new(&self.device.search)));
            ui.changed();
        }
        let r = rows.row(34.0);
        let field = Rect::new(left, r.y, w, r.h);
        let hint = self
            .tr
            .tr("Search installed games, or type a program (game.exe)")
            .to_owned();
        let shown = self.device.search.clone();
        let edit = &mut self.device.edit;
        let entered = widgets::field(ui, search, field, (&shown, &hint), edit, accent);
        // The list follows what is typed, key by key.
        let typed = match &self.device.edit {
            Some((e, t)) if *e == search => t.text.clone(),
            _ => entered.clone().unwrap_or(shown),
        };
        let query = typed.trim().to_lowercase();
        self.device.search = typed;

        let found: Vec<&Installed> = self
            .device
            .installed
            .iter()
            .flatten()
            .filter(|g| query.is_empty() || g.name.to_lowercase().contains(&query))
            .collect();
        if let Some(text) = entered.filter(|t| !t.trim().is_empty()) {
            let t = text.trim();
            let program = t.to_lowercase().ends_with(".exe") || t.contains(['\\', '/']);
            *ask = Some(Ask::AddGame(
                i,
                match found.first() {
                    Some(g) if !program => as_game(g),
                    _ => Game::program(t),
                },
            ));
        }

        let note_at = |rows: &mut Rows, ui: &mut Ui<'_>, s: &str| {
            let h = note_height(ui, s, w);
            let r = rows.row(h);
            note(ui, Rect::new(left, r.y, w, h), s);
        };
        if self.device.scanning {
            let s = self.tr.tr("Looking for installed games...").to_owned();
            note_at(rows, ui, &s);
        } else if found.is_empty() {
            let s = if self.device.installed.as_ref().is_some_and(Vec::is_empty) {
                self.tr.tr("No installed games were found (Steam, Epic Games, GOG, Ubisoft Connect, Riot, Battle.net, EA app). Pick the game's program, or type its file name and press Enter.")
            } else {
                self.tr.tr("Nothing found. Pick the game's program, or type its file name and press Enter.")
            }
            .to_owned();
            note_at(rows, ui, &s);
        }
        let mut picked = None;
        for (k, g) in found.iter().take(SHOWN_GAMES).enumerate() {
            let r = rows.row(34.0);
            let r = Rect::new(left, r.y, w, r.h);
            let row_id = id("game-found", i * 256 + k);
            let resp = ui.interact(row_id, r);
            let hover = ui.fade(row_id, r, resp.hovered, widgets::HOVER_TIME);
            ui.canvas
                .round(r, 6.0, p::HOVER.fade(hover), Color::NONE, 0.0);
            let key = g.exe.as_deref().map(icon_key);
            let pic = Rect::new(r.x + 10.0, r.y + 5.0, 24.0, 24.0);
            let from = self.tr.tr(g.from).to_owned();
            let small = onest(12.0, 400);
            let from_w = ui.text_width(&from, small).ceil();
            let name_w = r.w - 10.0 - 24.0 - 10.0 - from_w - 24.0;
            let name_r = Rect::new(pic.right() + 10.0, r.y, name_w, r.h);
            self.draw_icon(ui, pic, &g.name, key.as_deref());
            ui.label(name_r, &g.name, onest(14.0, 500), p::TEXT, Align::Start);
            let from_r = Rect::new(r.right() - 12.0 - from_w, r.y, from_w, r.h);
            ui.label(from_r, &from, small, p::FAINT, Align::Start);
            if resp.clicked {
                picked = Some(as_game(g));
            }
        }
        if found.len() > SHOWN_GAMES {
            let more = found.len() - SHOWN_GAMES;
            let s = self.tr.tr_arg("{} more: type to narrow the list.", &more);
            note_at(rows, ui, &s);
        }
        if let Some(g) = picked {
            *ask = Some(Ask::AddGame(i, g));
        }

        let r = rows.row(30.0);
        let mut x = left;
        if cfg!(windows) {
            let s = self.tr.tr("Pick a program...").to_owned();
            let (clicked, b) = widgets::small_button(ui, id("game-pick", i), (x, r.y), &s);
            if clicked {
                self.pick_game(i);
            }
            x = b.right() + 8.0;
        }
        let s = self.tr.tr("Close").to_owned();
        if widgets::small_button(ui, id("game-close", i), (x, r.y), &s).0 {
            *ask = Some(Ask::Adding(None));
        }
    }

    /// A program's icon in `r`, or the first letter of `name` on a tile.
    fn draw_icon(&self, ui: &mut Ui<'_>, r: Rect, name: &str, key: Option<&str>) {
        if let Some(Some(img)) = key.and_then(|k| self.device.icons.get(k)) {
            ui.canvas.image(img, r);
            return;
        }
        ui.canvas
            .round(r, 5.0, Color::hexa(0xFFFF_FF14), Color::NONE, 0.0);
        let letter: String = name
            .chars()
            .find(|c| c.is_alphanumeric())
            .into_iter()
            .flat_map(char::to_uppercase)
            .collect();
        ui.label(r, &letter, tektur(r.h * 0.55, 600), p::DIM, Align::Center);
    }

    /// Asks for the icons of the profiles' games not looked at yet.
    fn ask_icons(&mut self) {
        let d = &mut self.device;
        let mut want = Vec::new();
        for g in d.profiles.list.iter().flat_map(|p| &p.games) {
            if g.exe.is_empty() {
                continue;
            }
            let key = icon_key(Path::new(&g.exe));
            if !d.icons.contains_key(&key) {
                d.icons.insert(key.clone(), None);
                want.push((key, PathBuf::from(&g.exe)));
            }
        }
        if want.is_empty() {
            return;
        }
        let tell = self.tell();
        std::thread::spawn(move || {
            let icons = want
                .into_iter()
                .map(|(key, exe)| (key, games::icon(&exe, 32)))
                .collect();
            tell.news(News::Icons(icons));
        });
    }

    /// "Pick a program...": the system's file dialog, off the window's
    /// thread.
    fn pick_game(&self, i: usize) {
        let tell = self.tell();
        let title = self.tr.tr("The game's program").to_owned();
        std::thread::spawn(move || {
            if let Some(path) = pick(&title, ("Programs", &["exe"])) {
                tell.news(News::Picked(i, path));
            }
        });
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
