//! Settings of the desktop app that are kept between runs, in a small
//! `key=value` text file (`%APPDATA%\Armorium\gui.txt` on Windows,
//! `$XDG_CONFIG_HOME/armorium/gui.txt` or `~/.config/armorium/gui.txt`
//! elsewhere).

use crate::eq::EqState;
use crate::model::{self, LightState, Mode};
use std::{collections::BTreeMap, path::PathBuf};

/// Language of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    /// Whatever Windows (or the desktop) uses, English if we don't have it.
    System,
    /// English.
    English,
    /// Ukrainian.
    Ukrainian,
    /// German.
    German,
}

impl Language {
    const ALL: [Self; 4] = [Self::System, Self::English, Self::Ukrainian, Self::German];

    /// The value the UI uses (`language`): its place in the Settings list.
    pub fn index(self) -> i32 {
        Self::ALL.iter().position(|l| *l == self).unwrap_or(0) as i32
    }

    /// The inverse of [`index`](Self::index); unknown values give `System`.
    pub fn from_index(index: i32) -> Self {
        usize::try_from(index)
            .ok()
            .and_then(|i| Self::ALL.get(i).copied())
            .unwrap_or(Self::System)
    }

    /// The code of the bundled translation (`""` for the system language).
    pub fn code(self) -> &'static str {
        match self {
            Self::System => "",
            Self::English => "en",
            Self::Ukrainian => "uk",
            Self::German => "de",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            l => l.code(),
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.name() == name)
    }
}

/// What the window shows behind its panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    /// No backdrop: a solid dark window.
    Solid,
    /// Windows Acrylic: the desktop behind the window, blurred.
    Acrylic,
    /// Windows 11 Mica: a calm tint of the wallpaper.
    Mica,
}

impl Backdrop {
    /// The default: Acrylic on Windows (like ytm-rs), solid elsewhere,
    /// where the window system decides about blur.
    pub fn platform_default() -> Self {
        if cfg!(windows) {
            Self::Acrylic
        } else {
            Self::Solid
        }
    }

    /// The value the UI uses (`Theme.backdrop`): 0 solid, 1 Acrylic, 2 Mica.
    pub fn index(self) -> i32 {
        match self {
            Self::Solid => 0,
            Self::Acrylic => 1,
            Self::Mica => 2,
        }
    }

    /// The inverse of [`index`](Self::index); unknown values give `Solid`.
    pub fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Acrylic,
            2 => Self::Mica,
            _ => Self::Solid,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Acrylic => "acrylic",
            Self::Mica => "mica",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        [Self::Solid, Self::Acrylic, Self::Mica]
            .into_iter()
            .find(|b| b.name() == name)
    }
}

/// Everything kept between runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Window backdrop.
    pub backdrop: Backdrop,
    /// Window language.
    pub language: Language,
    /// Size of the interface on top of the display's scale (1.0 as the
    /// display says). Only the window on Armorium UI uses it.
    pub zoom: f32,
    /// Whether the window glow follows lighting animations (costs CPU/GPU:
    /// it repaints the whole window); off, it stays on the main colour.
    pub glow_anim: bool,
    /// The close button hides the window in the tray (Windows) instead of
    /// quitting.
    pub close_to_tray: bool,
    /// Global hotkeys (Ctrl+Alt+M microphone, Ctrl+Alt+P next profile).
    pub hotkeys: bool,
    /// The keys of the "microphone on/off" hotkey (`Ctrl+Alt+M`).
    pub hotkey_mic: String,
    /// The keys of the "next profile" hotkey (`Ctrl+Alt+P`).
    pub hotkey_profile: String,
    /// The output whose sound "Music" lighting follows (endpoint id); empty
    /// for whatever plays by default.
    pub music_output: String,
    /// Look for a new Armorium once a day.
    pub update_auto: bool,
    /// When Armorium last looked (Unix seconds).
    pub update_last: u64,
    /// Equaliser of each device, by device id (one line per device:
    /// `eq.<id>=...`).
    pub eq: BTreeMap<String, EqState>,
    /// Settings of each device, by device id (lines `dev.<id>.<key>=...`).
    pub devices: BTreeMap<String, DeviceSettings>,
}

/// What each device keeps for itself (its Device tab).
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceSettings {
    /// The last lighting, shown again at the next start.
    pub light: Option<LightState>,
    /// Colour correction for the device's LEDs.
    pub correction: bool,
    /// Turn the lighting off while the screen is off.
    pub off_screen: bool,
    /// Turn the lighting off while the PC is locked.
    pub off_lock: bool,
    /// Turn the lighting off while the PC sleeps.
    pub off_sleep: bool,
    /// Hear your own microphone in the headset (sidetone).
    pub monitor: bool,
    /// Its level, 0..1.
    pub monitor_level: f32,
}

impl Default for DeviceSettings {
    fn default() -> Self {
        Self {
            light: None,
            correction: true,
            off_screen: true,
            off_lock: false,
            off_sleep: true,
            monitor: false,
            monitor_level: 0.5,
        }
    }
}

impl DeviceSettings {
    /// Sets one `key=value` of a device; `false` when the key is unknown.
    fn set(&mut self, key: &str, value: &str) -> bool {
        match key {
            "light" => self.light = parse_light(value),
            "correction" => self.correction = value == "1",
            "off.screen" => self.off_screen = value == "1",
            "off.lock" => self.off_lock = value == "1",
            "off.sleep" => self.off_sleep = value == "1",
            "monitor" => self.monitor = value == "1",
            "monitor.level" => {
                self.monitor_level = value
                    .parse::<f32>()
                    .ok()
                    .filter(|l| l.is_finite())
                    .map_or(0.5, |l| l.clamp(0.0, 1.0));
            }
            _ => return false,
        }
        true
    }

    fn to_text(&self, id: &str) -> String {
        let mut text = format!(
            "dev.{id}.correction={}\ndev.{id}.off.screen={}\ndev.{id}.off.lock={}\ndev.{id}.off.sleep={}\n",
            u8::from(self.correction),
            u8::from(self.off_screen),
            u8::from(self.off_lock),
            u8::from(self.off_sleep)
        );
        text += &format!(
            "dev.{id}.monitor={}\ndev.{id}.monitor.level={:.2}\n",
            u8::from(self.monitor),
            self.monitor_level
        );
        if let Some(l) = &self.light {
            text += &format!("dev.{id}.light={}\n", light_text(l));
        }
        text
    }
}

/// The "microphone on/off" hotkey until the user picks another.
pub const DEFAULT_HOTKEY_MIC: &str = "Ctrl+Alt+M";
/// The "next profile" hotkey until the user picks another.
pub const DEFAULT_HOTKEY_PROFILE: &str = "Ctrl+Alt+P";

/// The interface sizes Settings offers.
pub const ZOOMS: [f32; 5] = [0.9, 1.0, 1.1, 1.25, 1.5];

/// The device that older files (one global lighting) belonged to.
const LEGACY_DEVICE: &str = "rog-theta-71";

/// `light=` value: mode index, colour 1, colour 2, speed, brightness, on.
pub(crate) fn light_text(l: &LightState) -> String {
    format!(
        "{},{},{},{},{},{}",
        l.mode.index(),
        model::to_hex(l.primary),
        model::to_hex(l.secondary),
        l.speed,
        l.brightness,
        u8::from(l.power)
    )
}

pub(crate) fn parse_light(text: &str) -> Option<LightState> {
    let p: Vec<&str> = text.split(',').map(str::trim).collect();
    let [mode, c1, c2, speed, bright, on] = p.as_slice() else {
        return None;
    };
    let unit = |s: &str| {
        s.parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
    };
    Some(LightState {
        mode: Mode::from_index(mode.parse().ok()?),
        primary: model::parse_hex(c1)?,
        secondary: model::parse_hex(c2)?,
        speed: unit(speed)?,
        brightness: unit(bright)?,
        power: *on == "1",
    })
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            backdrop: Backdrop::platform_default(),
            language: Language::System,
            zoom: 1.0,
            glow_anim: false,
            close_to_tray: true,
            hotkeys: true,
            hotkey_mic: DEFAULT_HOTKEY_MIC.into(),
            hotkey_profile: DEFAULT_HOTKEY_PROFILE.into(),
            music_output: String::new(),
            update_auto: true,
            update_last: 0,
            eq: BTreeMap::new(),
            devices: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// Reads `key=value` lines; unknown keys, bad values and other lines
    /// are skipped, so an old or hand-edited file never stops the app.
    pub fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            match key {
                "backdrop" => {
                    if let Some(b) = Backdrop::from_name(value) {
                        s.backdrop = b;
                    }
                }
                // Files from before per-device settings.
                "light" | "off.screen" | "off.lock" | "off.sleep" => {
                    s.device_mut(LEGACY_DEVICE).set(key, value);
                }
                "zoom" => {
                    if let Some(z) = value.parse().ok().filter(|z| ZOOMS.contains(z)) {
                        s.zoom = z;
                    }
                }
                "glow.anim" => s.glow_anim = value == "1",
                "tray.close" => s.close_to_tray = value == "1",
                "hotkeys" => s.hotkeys = value == "1",
                "hotkey.mic" if !value.is_empty() => s.hotkey_mic = value.into(),
                "hotkey.profile" if !value.is_empty() => s.hotkey_profile = value.into(),
                "music.output" => s.music_output = value.into(),
                "update.auto" => s.update_auto = value == "1",
                "update.last" => s.update_last = value.parse().unwrap_or(0),
                "language" => {
                    if let Some(l) = Language::from_name(value) {
                        s.language = l;
                    }
                }
                _ => {
                    if let (Some(id), Some(eq)) = (key.strip_prefix("eq."), EqState::parse(value)) {
                        s.eq.insert(id.to_string(), eq);
                    } else if let Some((id, k)) =
                        key.strip_prefix("dev.").and_then(|r| r.split_once('.'))
                    {
                        let mut d = s.device(id);
                        if d.set(k, value) {
                            s.devices.insert(id.to_string(), d);
                        }
                    }
                }
            }
        }
        s
    }

    /// The file contents for these settings.
    pub fn to_text(&self) -> String {
        let mut text = format!(
            "backdrop={}\nlanguage={}\nzoom={}\nglow.anim={}\ntray.close={}\nhotkeys={}\n\
             hotkey.mic={}\nhotkey.profile={}\nmusic.output={}\nupdate.auto={}\nupdate.last={}\n",
            self.backdrop.name(),
            self.language.name(),
            self.zoom,
            u8::from(self.glow_anim),
            u8::from(self.close_to_tray),
            u8::from(self.hotkeys),
            self.hotkey_mic,
            self.hotkey_profile,
            self.music_output,
            u8::from(self.update_auto),
            self.update_last,
        );
        for (id, d) in &self.devices {
            text += &d.to_text(id);
        }
        for (id, eq) in &self.eq {
            text += &format!("eq.{id}={}\n", eq.to_text());
        }
        text
    }

    /// The settings of a device (the defaults if it has none yet).
    pub fn device(&self, id: &str) -> DeviceSettings {
        self.devices.get(id).cloned().unwrap_or_default()
    }

    /// The settings of a device, to change them.
    pub fn device_mut(&mut self, id: &str) -> &mut DeviceSettings {
        self.devices.entry(id.to_string()).or_default()
    }

    /// Where the settings live, if the platform says.
    pub fn path() -> Option<PathBuf> {
        Some(Self::dir()?.join("gui.txt"))
    }

    /// Armorium's own folder (settings, the headset picture).
    pub fn dir() -> Option<PathBuf> {
        #[cfg(windows)]
        {
            // The variable first (what every other program uses), then
            // Windows' own answer: started by the Task Scheduler at sign-in,
            // Armorium may not have the variable.
            let roaming = std::env::var_os("APPDATA")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .or_else(crate::elevate::roaming_appdata)
                .or_else(|| {
                    std::env::var_os("USERPROFILE")
                        .map(|u| PathBuf::from(u).join("AppData").join("Roaming"))
                })?;
            Some(roaming.join("Armorium"))
        }
        #[cfg(not(windows))]
        Some(if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            PathBuf::from(xdg).join("armorium")
        } else {
            PathBuf::from(std::env::var_os("HOME")?)
                .join(".config")
                .join("armorium")
        })
    }

    /// The saved settings, or the defaults when there are none yet.
    pub fn load() -> Self {
        Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map_or_else(Self::default, |t| Self::parse(&t))
    }

    /// Writes the settings file, creating its folder.
    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::path().ok_or_else(|| std::io::Error::other("no settings folder"))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, self.to_text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backdrop_index_round_trip() {
        for b in [Backdrop::Solid, Backdrop::Acrylic, Backdrop::Mica] {
            assert_eq!(Backdrop::from_index(b.index()), b);
        }
        assert_eq!(Backdrop::from_index(7), Backdrop::Solid);
        for l in Language::ALL {
            assert_eq!(Language::from_index(l.index()), l);
            assert_eq!(Language::from_name(l.name()), Some(l));
        }
        assert_eq!(Language::from_index(-3), Language::System);
    }

    #[test]
    fn text_round_trip_and_tolerant_parsing() {
        let mut s = Settings {
            backdrop: Backdrop::Mica,
            language: Language::Ukrainian,
            zoom: 1.25,
            close_to_tray: false,
            hotkeys: false,
            hotkey_mic: "Ctrl+Shift+F9".into(),
            music_output: "{0.0.0.00000000}.{abc}".into(),
            update_auto: false,
            update_last: 1_765_000_000,
            ..Settings::default()
        };
        let mut eq = EqState::default();
        eq.apply_preset(2);
        s.eq.insert("rog-theta-71".into(), eq);
        let d = s.device_mut("rog-theta-71");
        d.off_lock = true;
        d.off_screen = false;
        d.correction = false;
        d.monitor = true;
        d.monitor_level = 0.75;
        d.light = Some(LightState {
            mode: Mode::from_index(12),
            primary: armorium_core::Rgb::new(1, 2, 3),
            speed: 0.25,
            power: false,
            ..LightState::default()
        });
        assert_eq!(Settings::parse(&s.to_text()), s);
        assert_eq!(Settings::parse("eq.x=broken").eq.len(), 0);
        assert_eq!(
            Settings::parse("# comment\nbackdrop = acrylic\nfoo=bar\n").backdrop,
            Backdrop::Acrylic
        );
        assert_eq!(Settings::parse("backdrop=glass"), Settings::default());
        assert_eq!(Settings::parse("zoom=7"), Settings::default());
        s.device_mut("other").off_sleep = false;
        assert_eq!(Settings::parse(&s.to_text()), s);
        assert_eq!(Settings::parse("dev.x.nope=1"), Settings::default());
        assert_eq!(Settings::parse(""), Settings::default());
    }

    #[test]
    fn lighting_text_round_trips() {
        // Profiles compare lighting as text: the same state, the same text.
        for t in ["0,FF0000,0000FF,0.5,1,1", "3,00FF80,102030,0.25,0.7,0"] {
            let l = parse_light(t).unwrap();
            assert_eq!(parse_light(&light_text(&l)), Some(l.clone()));
            assert_eq!(
                light_text(&parse_light(&light_text(&l)).unwrap()),
                light_text(&l)
            );
        }
    }

    #[test]
    fn old_global_lighting_goes_to_the_theta() {
        let s = Settings::parse("off.lock=1\noff.screen=0\nlight=0,FF0000,0000FF,0.5,1,1\n");
        let d = s.device("rog-theta-71");
        assert!(d.off_lock && !d.off_screen && d.off_sleep && d.correction);
        assert!(d.light.is_some());
        assert_eq!(s.device("other"), DeviceSettings::default());
    }
}
