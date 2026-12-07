//! Profiles of the selected device (equaliser + effects + microphone, and
//! the lighting on a device that has it; see [`armorium_engine::profiles`]):
//! the picker at the top of the device, the Profiles plate on its Device
//! tab, and switching while a game runs.
//!
//! Edits on the Lighting, Sound and Microphone tabs change the live
//! settings only; the picker then shows that they differ from the loaded
//! profile until it is saved (or another one is loaded).
//!
//! While a game of a profile runs, that profile is loaded; when the last
//! such game closes, the settings from before come back.

use crate::app::{save_failed, toast, App, Toast, DEVICES, LIGHT_DEVICE};
use crate::games::{self, Watch};
use crate::sound::show_audio;
use crate::ui::AppWindow;
use armorium_engine::profiles::{parse_games, Error, Live, Profiles};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::collections::BTreeMap;
use std::{cell::RefCell, rc::Rc};

/// The app's lighting, for profiles of [`LIGHT_DEVICE`]: read it as text
/// and show a text again (format of [`crate::settings::light_text`]).
pub struct LightHook {
    /// The lighting now.
    pub get: Box<dyn Fn() -> String>,
    /// Show and keep this lighting (ignored when it doesn't parse).
    pub set: SetLight,
}

/// Shows and keeps a lighting text.
pub type SetLight = Box<dyn Fn(&AppWindow, &str)>;

/// What was loaded before a game: profile name, live sound, lighting.
type Before = (Option<String>, Live, Option<String>);

/// What a device's profiles need between events.
struct Dev {
    profiles: Profiles,
    /// The game that loaded the current profile, while it runs.
    game: Option<String>,
    /// What was loaded before the game.
    before: Option<Before>,
}

impl Dev {
    fn load(id: &str) -> Self {
        Self {
            profiles: Profiles::load(id),
            game: None,
            before: None,
        }
    }
}

/// The profiles of every device with sound, and the game watcher.
struct Ctl {
    app: Rc<App>,
    light: LightHook,
    devs: RefCell<BTreeMap<&'static str, Dev>>,
    watch: Watch,
    /// Watched programs running now.
    running: RefCell<Vec<String>>,
}

thread_local! {
    static CTL: RefCell<Option<Rc<Ctl>>> = const { RefCell::new(None) };
}

fn ctl() -> Option<Rc<Ctl>> {
    CTL.with(|c| c.borrow().clone())
}

fn device_id(ui: &AppWindow) -> &'static str {
    DEVICES[ui.get_device() as usize].id
}

/// Devices that have profiles: the ones with sound.
fn audio_devices() -> impl Iterator<Item = &'static str> {
    DEVICES.iter().filter(|d| d.audio.is_some()).map(|d| d.id)
}

impl Ctl {
    /// The lighting of `id` as profile text, if it has lighting.
    fn light_of(&self, id: &str) -> Option<String> {
        (id == LIGHT_DEVICE).then(|| (self.light.get)())
    }

    /// Whether the live settings of `id` differ from profile `p`.
    fn differs(&self, id: &str, p: &armorium_engine::profiles::Profile) -> bool {
        p.live() != Live::read(id) || (p.light.is_some() && p.light != self.light_of(id))
    }

    /// Saves the profiles of `id`, or says why not.
    fn save(&self, ui: &AppWindow, id: &str) {
        if let Some(d) = self.devs.borrow().get(id) {
            if let Err(e) = d.profiles.save(id) {
                save_failed(ui, &self.app, &e.to_string());
            }
        }
    }

    /// Tells the watcher which games to look for.
    fn rewatch(&self) {
        let games = self
            .devs
            .borrow()
            .values()
            .filter(|d| d.profiles.auto)
            .flat_map(|d| d.profiles.all_games())
            .collect();
        self.watch.set(games);
    }

    /// Writes profile `i` of `id` as the live settings and marks it active.
    fn apply(&self, ui: &AppWindow, id: &str, i: usize) -> bool {
        let (live, light) = {
            let devs = self.devs.borrow();
            let Some(p) = devs.get(id).and_then(|d| d.profiles.list.get(i)) else {
                return false;
            };
            (p.live(), p.light.clone())
        };
        if let Err(e) = live.write(id) {
            save_failed(ui, &self.app, &e.to_string());
            return false;
        }
        if let (Some(l), true) = (light, id == LIGHT_DEVICE) {
            (self.light.set)(ui, &l);
        }
        if let Some(d) = self.devs.borrow_mut().get_mut(id) {
            d.profiles.active = Some(d.profiles.list[i].name.clone());
        }
        self.save(ui, id);
        true
    }

    /// Shows the selected device's profiles (and its live settings after a
    /// profile was loaded).
    fn show(&self, ui: &AppWindow) {
        let id = device_id(ui);
        let devs = self.devs.borrow();
        let Some(d) = devs.get(id) else {
            ui.set_has_profiles(false);
            crate::desktop::sync_tray(ui);
            return;
        };
        let p = &d.profiles;
        ui.set_has_profiles(true);
        ui.set_profile_names(ModelRc::new(VecModel::from(
            p.list
                .iter()
                .map(|x| SharedString::from(x.name.as_str()))
                .collect::<Vec<_>>(),
        )));
        ui.set_profile_games(ModelRc::new(VecModel::from(
            p.list
                .iter()
                .map(|x| SharedString::from(x.games.join(", ")))
                .collect::<Vec<_>>(),
        )));
        let active = p.active_index();
        ui.set_profile_active(active.map_or(-1, |i| i as i32));
        ui.set_profile_auto(p.auto);
        ui.set_profile_game(d.game.clone().unwrap_or_default().into());
        ui.set_profile_dirty(active.is_some_and(|i| self.differs(id, &p.list[i])));
        crate::desktop::sync_tray(ui);
    }

    /// Shows a profile change everywhere it matters.
    fn refresh(&self, ui: &AppWindow) {
        self.show(ui);
        show_audio(ui, &self.app);
    }

    /// The watched programs changed: switch the profiles of their games
    /// on, or put back what was there before.
    fn games_changed(&self, ui: &AppWindow, running: &[String]) {
        *self.running.borrow_mut() = running.to_vec();
        let running: Vec<&str> = running.iter().map(String::as_str).collect();
        let ids: Vec<&'static str> = self.devs.borrow().keys().copied().collect();
        for id in ids {
            let (target, game, active) = {
                let devs = self.devs.borrow();
                let d = &devs[id];
                if !d.profiles.auto {
                    continue;
                }
                (
                    d.profiles
                        .for_games(&running)
                        .map(|(i, exe)| (i, exe.to_string())),
                    d.game.clone(),
                    d.profiles.active_index(),
                )
            };
            match (target, game) {
                (Some((i, exe)), game) => {
                    // Already on, for this or another of its games.
                    if game.is_some() && active == Some(i) {
                        continue;
                    }
                    if game.is_none() {
                        let before = (
                            self.devs.borrow()[id].profiles.active.clone(),
                            Live::read(id),
                            self.light_of(id),
                        );
                        if let Some(d) = self.devs.borrow_mut().get_mut(id) {
                            d.before = Some(before);
                        }
                    }
                    if self.apply(ui, id, i) {
                        let name = {
                            let devs = self.devs.borrow();
                            devs[id].profiles.list[i].name.clone()
                        };
                        if let Some(d) = self.devs.borrow_mut().get_mut(id) {
                            d.game = Some(exe.clone());
                        }
                        toast(
                            ui,
                            &self.app,
                            Toast::GameProfile,
                            &format!("{name} ({exe})"),
                        );
                    }
                }
                (None, Some(_)) => {
                    let before = self.devs.borrow_mut().get_mut(id).and_then(|d| {
                        d.game = None;
                        d.before.take()
                    });
                    if let Some((name, live, light)) = before {
                        if let Err(e) = live.write(id) {
                            save_failed(ui, &self.app, &e.to_string());
                        }
                        if let Some(l) = light {
                            (self.light.set)(ui, &l);
                        }
                        if let Some(d) = self.devs.borrow_mut().get_mut(id) {
                            d.profiles.active = name.filter(|n| d.profiles.index(n).is_some());
                        }
                        self.save(ui, id);
                    }
                    toast(ui, &self.app, Toast::GameClosed, "");
                }
                (None, None) => {}
            }
        }
        self.refresh(ui);
    }

    /// Runs `f` on the selected device's profiles, then saves and shows
    /// them. A refused change shows why.
    fn edit(&self, ui: &AppWindow, f: impl FnOnce(&mut Dev, &str) -> Result<(), Error>) {
        let id = device_id(ui);
        let result = match self.devs.borrow_mut().get_mut(id) {
            Some(d) => f(d, id),
            None => return,
        };
        match result {
            Ok(()) => self.save(ui, id),
            Err(e) => {
                let kind = match e {
                    Error::EmptyName => Toast::ProfileNameEmpty,
                    Error::Taken => Toast::ProfileNameTaken,
                    Error::Full => Toast::ProfilesFull,
                    Error::Missing => return self.show(ui),
                };
                toast(ui, &self.app, kind, "");
            }
        }
        self.rewatch();
        self.show(ui);
    }
}

/// Shows the selected device's profiles (after picking another device).
pub fn show(ui: &AppWindow) {
    if let Some(c) = ctl() {
        c.show(ui);
    }
}

/// The live settings were edited: show whether they still match the
/// loaded profile.
pub fn changed(ui: &AppWindow) {
    let Some(c) = ctl() else { return };
    let id = device_id(ui);
    let devs = c.devs.borrow();
    if let Some(d) = devs.get(id) {
        let p = &d.profiles;
        ui.set_profile_dirty(p.active_index().is_some_and(|i| c.differs(id, &p.list[i])));
    }
}

/// Loads the profiles, wires the picker and the Profiles plate and starts
/// the game watcher.
pub fn wire(ui: &AppWindow, app: &Rc<App>, light: LightHook) {
    let c = Rc::new(Ctl {
        app: app.clone(),
        light,
        devs: RefCell::new(audio_devices().map(|id| (id, Dev::load(id))).collect()),
        watch: Watch::default(),
        running: RefCell::new(Vec::new()),
    });
    CTL.with(|x| *x.borrow_mut() = Some(c.clone()));
    c.rewatch();
    c.show(ui);
    wire_picker(ui, &c);
    wire_plate(ui, &c);

    let weak = ui.as_weak();
    games::spawn(c.watch.clone(), move |running| {
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if let Some(c) = ctl() {
                c.games_changed(&ui, &running);
            }
        });
    });
}

/// The "Profile" menu in the device header: load, save changes, new.
fn wire_picker(ui: &AppWindow, c: &Rc<Ctl>) {
    ui.on_profile_load({
        let (weak, c) = (ui.as_weak(), c.clone());
        move |i| {
            let Some(ui) = weak.upgrade() else { return };
            let id = device_id(&ui);
            // Picking by hand ends the game's turn: nothing is put back
            // when it closes.
            if let Some(d) = c.devs.borrow_mut().get_mut(id) {
                d.game = None;
                d.before = None;
            }
            c.apply(&ui, id, i as usize);
            c.refresh(&ui);
        }
    });
    ui.on_profile_save({
        let (weak, c) = (ui.as_weak(), c.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let light = c.light_of(device_id(&ui));
            c.edit(&ui, |d, id| {
                let i = d.profiles.active_index().ok_or(Error::Missing)?;
                d.profiles.list[i].take(Live::read(id));
                d.profiles.list[i].light = light;
                Ok(())
            });
        }
    });
    ui.on_profile_new({
        let (weak, c) = (ui.as_weak(), c.clone());
        move |base| {
            let Some(ui) = weak.upgrade() else { return };
            let light = c.light_of(device_id(&ui));
            c.edit(&ui, |d, id| {
                let name = d.profiles.free_name(&base);
                let i = d.profiles.add(&name, Live::read(id))?;
                d.profiles.list[i].light = light;
                Ok(())
            });
        }
    });
}

/// The Profiles plate on the Device tab: rename, delete, games and
/// "Switch for games".
fn wire_plate(ui: &AppWindow, c: &Rc<Ctl>) {
    ui.on_profile_rename({
        let (weak, c) = (ui.as_weak(), c.clone());
        move |i, name| {
            let Some(ui) = weak.upgrade() else { return };
            c.edit(&ui, |d, _| {
                let i = i as usize;
                if d.profiles
                    .list
                    .get(i)
                    .is_some_and(|p| p.name == name.trim())
                {
                    return Ok(());
                }
                d.profiles.rename(i, &name)
            });
        }
    });
    ui.on_profile_delete({
        let (weak, c) = (ui.as_weak(), c.clone());
        move |i| {
            let Some(ui) = weak.upgrade() else { return };
            c.edit(&ui, |d, _| d.profiles.delete(i as usize));
        }
    });
    ui.on_profile_games_changed({
        let (weak, c) = (ui.as_weak(), c.clone());
        move |i, text| {
            let Some(ui) = weak.upgrade() else { return };
            c.edit(&ui, |d, _| {
                let p = d.profiles.list.get_mut(i as usize).ok_or(Error::Missing)?;
                p.games = parse_games(&text);
                Ok(())
            });
            // The watcher reports a game that already runs within 2 s.
        }
    });
    ui.on_profile_auto_changed({
        let (weak, c) = (ui.as_weak(), c.clone());
        move |on| {
            let Some(ui) = weak.upgrade() else { return };
            c.edit(&ui, |d, _| {
                d.profiles.auto = on;
                if !on {
                    // Keep what is loaded; just stop following games.
                    d.game = None;
                    d.before = None;
                }
                Ok(())
            });
        }
    });
}
