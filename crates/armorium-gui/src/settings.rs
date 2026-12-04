//! Settings of the desktop app that are kept between runs, in a small
//! `key=value` text file (`%APPDATA%\Armorium\gui.txt` on Windows,
//! `$XDG_CONFIG_HOME/armorium/gui.txt` or `~/.config/armorium/gui.txt`
//! elsewhere).

use crate::eq::EqState;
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
    /// Equaliser of each device, by device id (one line per device:
    /// `eq.<id>=...`).
    pub eq: BTreeMap<String, EqState>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            backdrop: Backdrop::platform_default(),
            language: Language::System,
            eq: BTreeMap::new(),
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
                "language" => {
                    if let Some(l) = Language::from_name(value) {
                        s.language = l;
                    }
                }
                _ => {
                    if let (Some(id), Some(eq)) = (key.strip_prefix("eq."), EqState::parse(value)) {
                        s.eq.insert(id.to_string(), eq);
                    }
                }
            }
        }
        s
    }

    /// The file contents for these settings.
    pub fn to_text(&self) -> String {
        let mut text = format!(
            "backdrop={}\nlanguage={}\n",
            self.backdrop.name(),
            self.language.name()
        );
        for (id, eq) in &self.eq {
            text += &format!("eq.{id}={}\n", eq.to_text());
        }
        text
    }

    /// Where the settings live, if the platform says.
    pub fn path() -> Option<PathBuf> {
        let dir = if cfg!(windows) {
            PathBuf::from(std::env::var_os("APPDATA")?).join("Armorium")
        } else if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            PathBuf::from(xdg).join("armorium")
        } else {
            PathBuf::from(std::env::var_os("HOME")?)
                .join(".config")
                .join("armorium")
        };
        Some(dir.join("gui.txt"))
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
            ..Settings::default()
        };
        let mut eq = EqState::default();
        eq.apply_preset(2);
        s.eq.insert("rog-theta-71".into(), eq);
        assert_eq!(Settings::parse(&s.to_text()), s);
        assert_eq!(Settings::parse("eq.x=broken").eq.len(), 0);
        assert_eq!(
            Settings::parse("# comment\nbackdrop = acrylic\nfoo=bar\n").backdrop,
            Backdrop::Acrylic
        );
        assert_eq!(Settings::parse("backdrop=glass"), Settings::default());
        assert_eq!(Settings::parse(""), Settings::default());
    }
}
