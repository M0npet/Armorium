//! Armorium outside its window: the tray icon and its menu, the global
//! hotkeys (mute the microphone, next profile), hiding in the tray
//! instead of closing, and the notifications shown while the window is
//! hidden.

use std::hash::{Hash, Hasher};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use armorium_ui::{Ui, Waker, WindowCommand};

use crate::device::Msg;
use crate::endpoint as sys;
use crate::settings::Settings;
use crate::sound::AUDIO;
use crate::widgets::palette as p;
use crate::{hotkey, tray, Armorium};

/// Starts the tray icon and, if they are on, the hotkeys. `hidden`: the
/// window starts hidden (at sign-in the panel may come up after Armorium,
/// so the icon is waited for).
pub fn spawn(
    settings: &Settings,
    hidden: bool,
    msgs: Sender<Msg>,
    waker: Waker,
) -> Option<tray::Tray> {
    // The user's own keys, before the tray registers them.
    hotkey::set(&settings.hotkey_mic, &settings.hotkey_profile);
    tray::spawn(
        Arc::new(Mutex::new(tray::Shared::default())),
        mic_muted,
        settings.hotkeys,
        Duration::from_secs(if hidden { 20 } else { 0 }),
        move |event| {
            let _ = msgs.send(Msg::Tray(event));
            waker.wake();
        },
    )
}

/// Whether the microphone whose name contains `pattern` is muted (`None`:
/// Windows doesn't have it). Called on the tray's thread.
fn mic_muted(pattern: &str) -> Option<bool> {
    let id = sys::find(pattern, true)?;
    sys::level(&id).map(|(_, mute)| mute)
}

impl Armorium {
    /// Whether the desktop shows Armorium's tray icon.
    pub fn has_icon(&self) -> bool {
        self.tray.as_ref().is_some_and(tray::Tray::has_icon)
    }

    /// The close button, Alt+F4 and the taskbar's "Close window": into
    /// the tray if the settings say so and there is one, else Armorium
    /// ends.
    pub fn close(&self, ui: &mut Ui<'_>) {
        ui.window(if self.has_icon() && self.settings.close_to_tray {
            WindowCommand::Hide
        } else {
            WindowCommand::Close
        });
    }

    /// A hidden window nobody can bring back (this desktop has no tray)
    /// shows itself.
    pub fn stay_reachable(&self, ui: &mut Ui<'_>) {
        if ui.memory.hidden && !self.has_icon() {
            ui.window(WindowCommand::Show);
        }
    }

    /// Gives the tray menu the window's language and the profiles, when
    /// they changed.
    pub fn sync_tray(&mut self) {
        let Some(tray) = &self.tray else { return };
        let labels = ["Open Armorium", "Mute microphone", "Exit", "Profiles"];
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.tr.tr(labels[0]).hash(&mut h);
        for name in self.device.profile_names() {
            name.hash(&mut h);
        }
        let active = self.device.active_profile();
        active.hash(&mut h);
        let key = h.finish();
        if self.tray_key == Some(key) {
            return;
        }
        self.tray_key = Some(key);
        let labels = labels.map(|l| self.tr.tr(l).to_owned()).to_vec();
        let profiles = self.device.profile_names().map(str::to_owned).collect();
        tray.update(|s| {
            s.labels = labels;
            s.profiles = profiles;
            s.active = active.map_or(-1, |i| i as i32);
            s.mic = Some(AUDIO);
        });
    }

    /// A message about something done from the tray or a hotkey: in the
    /// window, and next to the tray icon when `outside` and the window is
    /// hidden.
    fn notify(&mut self, ui: &Ui<'_>, text: String, outside: bool) {
        if outside && ui.memory.hidden {
            if let Some(tray) = &self.tray {
                tray.balloon(text.clone());
            }
        }
        self.say(text, p::EDGE, 6);
    }

    /// Does what the tray (its menu or a hotkey) asked for.
    pub fn tray_event(&mut self, ui: &mut Ui<'_>, event: tray::Event) {
        use tray::Event;
        match event {
            Event::Show => ui.window(WindowCommand::Show),
            Event::Exit => ui.window(WindowCommand::Close),
            Event::Profile(i) => self.load_profile(i),
            Event::MuteMic => self.mute_mic(ui, false),
            Event::HotkeyMuteMic => self.mute_mic(ui, true),
            Event::HotkeyNextProfile => self.next_profile(ui),
            Event::HotkeyTaken(keys) => {
                let text = self
                    .tr
                    .tr_arg("The hotkey {} is already used by another program.", &keys);
                self.notify(ui, text, true);
            }
            Event::HotkeysUnavailable(why) => {
                let text = self
                    .tr
                    .tr_arg("Hotkeys aren't available on this desktop: {}", &why);
                self.notify(ui, text, true);
            }
        }
    }

    /// Mutes or unmutes the headset's microphone and says which.
    fn mute_mic(&mut self, ui: &Ui<'_>, hotkey: bool) {
        let english = match self.toggle_mute() {
            Some(true) => "Microphone muted.",
            Some(false) => "Microphone on.",
            None => "Windows doesn't have this device's microphone right now.",
        };
        let text = self.tr.tr(english).to_owned();
        self.notify(ui, text, hotkey);
    }

    /// Loads the next profile (after the last, the first).
    fn next_profile(&mut self, ui: &Ui<'_>) {
        let n = self.device.profile_names().count();
        if n == 0 {
            let text = self.tr.tr("This device has no profiles yet.").to_owned();
            self.notify(ui, text, true);
            return;
        }
        let next = self.device.active_profile().map_or(0, |i| i + 1) % n;
        self.load_profile(next);
        let name = self.device.profile_names().nth(next).unwrap_or_default();
        let text = self.tr.tr_arg("Profile: {}", &name);
        self.notify(ui, text, true);
    }
}
