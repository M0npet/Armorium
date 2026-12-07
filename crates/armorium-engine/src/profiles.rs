//! Profiles: named snapshots of a device's sound — equaliser, effects and
//! microphone — and, if the app adds it, its lighting; loaded by hand or
//! switched to automatically while a game runs.
//!
//! The live settings stay where the engine reads them (see the crate
//! docs); a profile is only a copy. Loading one writes its copy back into
//! the live files. All profiles of a device live in one text file,
//! `%ProgramData%\Armorium\eq\<device>-profiles.txt`:
//!
//! ```text
//! auto=1
//! active=Shooters
//! [Shooters]
//! games=cs2.exe,valorant-win64-shipping.exe
//! eq=1,0,4,3,...
//! sound=2,4,30,0,0,...
//! voice=1,80,1,-50,...
//! light=0,FF0000,0000FF,0.5,1,1
//! ```
//!
//! `light=` belongs to the app (its own lighting format); this crate only
//! keeps it.
//!
//! Unknown lines and damaged values are skipped, so a hand-edited file
//! never stops the app.

use crate::{
    read_settings, read_sound, read_voice_settings, settings_dir, write_output,
    write_voice_settings,
};
use armorium_eq::{EqState, SoundState};
use armorium_voice::VoiceState;
use std::io;
use std::path::PathBuf;

/// Most profiles a device keeps.
pub const MAX_PROFILES: usize = 20;
/// Longest profile name, in characters.
pub const MAX_NAME: usize = 40;

/// One named snapshot.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Profile {
    /// Shown name, unique per device (case-insensitive).
    pub name: String,
    /// Program file names (`cs2.exe`) that switch to this profile while
    /// they run; lower case.
    pub games: Vec<String>,
    /// Equaliser.
    pub eq: EqState,
    /// Effects after the equaliser.
    pub sound: SoundState,
    /// Microphone voice chain.
    pub voice: VoiceState,
    /// The app's lighting, in its own text form (`None`: the profile
    /// leaves the lighting alone).
    pub light: Option<String>,
}

/// The live sound settings of a device (what the engine uses now).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Live {
    /// Equaliser.
    pub eq: EqState,
    /// Effects after the equaliser.
    pub sound: SoundState,
    /// Microphone voice chain.
    pub voice: VoiceState,
}

impl Live {
    /// Reads the live files of `device` (defaults for missing ones).
    pub fn read(device: &str) -> Self {
        Self {
            eq: read_settings(device).unwrap_or_default(),
            sound: read_sound(device).unwrap_or_default(),
            voice: read_voice_settings(device).unwrap_or_default(),
        }
    }

    /// Writes these settings as the live ones of `device`.
    ///
    /// # Errors
    ///
    /// Any I/O error writing either settings file; the equaliser and effects
    /// are written first, so they may be updated when the microphone file is
    /// not.
    pub fn write(&self, device: &str) -> io::Result<()> {
        write_output(device, &self.eq, &self.sound)?;
        write_voice_settings(device, &self.voice)?;
        Ok(())
    }
}

impl Profile {
    /// The live settings this profile holds.
    pub fn live(&self) -> Live {
        Live {
            eq: self.eq.clone(),
            sound: self.sound.clone(),
            voice: self.voice.clone(),
        }
    }

    /// Takes `live` into this profile.
    pub fn take(&mut self, live: Live) {
        self.eq = live.eq;
        self.sound = live.sound;
        self.voice = live.voice;
    }

    /// Whether `exe` (a program file name, any case) is one of its games.
    pub fn has_game(&self, exe: &str) -> bool {
        let exe = exe.to_lowercase();
        self.games.iter().any(|g| game_matches(g, &exe))
    }
}

/// What can go wrong when changing profiles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The name is empty after trimming.
    EmptyName,
    /// Another profile already has this name.
    Taken,
    /// No profile with this name.
    Missing,
    /// [`MAX_PROFILES`] reached.
    Full,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::EmptyName => "the name is empty",
            Self::Taken => "another profile has this name",
            Self::Missing => "there is no such profile",
            Self::Full => "too many profiles",
        })
    }
}

impl std::error::Error for Error {}

/// All profiles of one device.
#[derive(Clone, Debug, PartialEq)]
pub struct Profiles {
    /// In the order they were made; the first one whose game runs wins.
    pub list: Vec<Profile>,
    /// Name of the profile loaded last, if any.
    pub active: Option<String>,
    /// Switch profiles while their games run.
    pub auto: bool,
}

impl Default for Profiles {
    fn default() -> Self {
        Self {
            list: Vec::new(),
            active: None,
            auto: true,
        }
    }
}

/// A clean profile name: one line, trimmed, at most [`MAX_NAME`] characters.
pub fn clean_name(name: &str) -> String {
    let one_line: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    one_line
        .trim()
        .chars()
        .take(MAX_NAME)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Whether program `exe` (lower case) is `game` from a profile:
/// `valorant` also matches `valorant.exe`.
pub fn game_matches(game: &str, exe: &str) -> bool {
    game == exe || (!game.contains('.') && exe.strip_suffix(".exe") == Some(game))
}

/// Game list from text like `cs2.exe, C:\Games\x.exe; dota2`: file names
/// only, lower case, without duplicates.
pub fn parse_games(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in text.split([',', ';', '\n']) {
        let name = part
            .trim()
            .trim_matches('"')
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or("")
            .trim()
            .to_lowercase();
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

impl Profiles {
    /// File of the profiles of `device`.
    pub fn path(device: &str) -> PathBuf {
        settings_dir().join(format!("{device}-profiles.txt"))
    }

    /// The profiles of `device`; none yet gives an empty list.
    pub fn load(device: &str) -> Self {
        std::fs::read_to_string(Self::path(device))
            .map(|t| Self::parse(&t))
            .unwrap_or_default()
    }

    /// Writes the profiles of `device` in one step.
    ///
    /// # Errors
    ///
    /// Any I/O error creating the folder or writing the file. The file is
    /// replaced in one step, so a failed save leaves the old one intact.
    pub fn save(&self, device: &str) -> io::Result<()> {
        let path = Self::path(device);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, self.to_text())?;
        std::fs::rename(tmp, path)
    }

    /// Reads [`to_text`](Self::to_text).
    pub fn parse(text: &str) -> Self {
        let mut s = Self::default();
        let mut cur: Option<Profile> = None;
        let mut active = None;
        let flush = |s: &mut Self, p: Option<Profile>| {
            if let Some(p) = p {
                if s.index(&p.name).is_none() && s.list.len() < MAX_PROFILES {
                    s.list.push(p);
                }
            }
        };
        for line in text.lines() {
            let line = line.trim();
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                flush(&mut s, cur.take());
                let name = clean_name(name);
                if !name.is_empty() {
                    cur = Some(Profile {
                        name,
                        ..Profile::default()
                    });
                }
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            match (&mut cur, key) {
                (None, "auto") => s.auto = value == "1",
                (None, "active") => active = Some(value.to_string()),
                (Some(p), "games") => p.games = parse_games(value),
                (Some(p), "eq") => p.eq = EqState::parse(value).unwrap_or_default(),
                (Some(p), "sound") => p.sound = SoundState::parse(value).unwrap_or_default(),
                (Some(p), "voice") => p.voice = VoiceState::parse(value).unwrap_or_default(),
                (Some(p), "light") if !value.is_empty() => p.light = Some(value.to_string()),
                _ => {}
            }
        }
        flush(&mut s, cur);
        s.active = active.and_then(|a| s.index(&a).map(|i| s.list[i].name.clone()));
        s
    }

    /// The file contents.
    pub fn to_text(&self) -> String {
        let mut t = format!("auto={}\n", u8::from(self.auto));
        if let Some(a) = &self.active {
            t += &format!("active={a}\n");
        }
        for p in &self.list {
            t += &format!(
                "[{}]\ngames={}\neq={}\nsound={}\nvoice={}\n",
                p.name,
                p.games.join(","),
                p.eq.to_text(),
                p.sound.to_text(),
                p.voice.to_text()
            );
            if let Some(l) = &p.light {
                t += &format!("light={}\n", l.replace(['\n', '\r'], " "));
            }
        }
        t
    }

    /// Place of the profile called `name` (any case).
    pub fn index(&self, name: &str) -> Option<usize> {
        let name = clean_name(name).to_lowercase();
        self.list.iter().position(|p| p.name.to_lowercase() == name)
    }

    /// Place of the active profile.
    pub fn active_index(&self) -> Option<usize> {
        self.active.as_deref().and_then(|a| self.index(a))
    }

    /// A name like "Profile 3" that no profile has yet.
    pub fn free_name(&self, base: &str) -> String {
        (1..)
            .map(|n| format!("{base} {n}"))
            .find(|n| self.index(n).is_none())
            .unwrap_or_default()
    }

    /// Adds a profile holding `live` and makes it active; returns its place.
    ///
    /// # Errors
    ///
    /// [`Error::EmptyName`] for an empty name, [`Error::Taken`] when another
    /// profile has it, [`Error::Full`] at [`MAX_PROFILES`].
    pub fn add(&mut self, name: &str, live: Live) -> Result<usize, Error> {
        let name = clean_name(name);
        if name.is_empty() {
            return Err(Error::EmptyName);
        }
        if self.index(&name).is_some() {
            return Err(Error::Taken);
        }
        if self.list.len() >= MAX_PROFILES {
            return Err(Error::Full);
        }
        let mut p = Profile {
            name: name.clone(),
            ..Profile::default()
        };
        p.take(live);
        self.list.push(p);
        self.active = Some(name);
        Ok(self.list.len() - 1)
    }

    /// Renames profile `i`.
    ///
    /// # Errors
    ///
    /// [`Error::Missing`] when there is no profile `i`, [`Error::EmptyName`]
    /// for an empty name, [`Error::Taken`] when another profile has it.
    pub fn rename(&mut self, i: usize, name: &str) -> Result<(), Error> {
        let name = clean_name(name);
        if name.is_empty() {
            return Err(Error::EmptyName);
        }
        if i >= self.list.len() {
            return Err(Error::Missing);
        }
        if self.index(&name).is_some_and(|j| j != i) {
            return Err(Error::Taken);
        }
        if self.active_index() == Some(i) {
            self.active = Some(name.clone());
        }
        self.list[i].name = name;
        Ok(())
    }

    /// Deletes profile `i`.
    ///
    /// # Errors
    ///
    /// [`Error::Missing`] when there is no profile `i`.
    pub fn delete(&mut self, i: usize) -> Result<(), Error> {
        if i >= self.list.len() {
            return Err(Error::Missing);
        }
        if self.active_index() == Some(i) {
            self.active = None;
        }
        self.list.remove(i);
        Ok(())
    }

    /// The first profile with a game among `running` (program file names).
    pub fn for_games<'a>(&self, running: &[&'a str]) -> Option<(usize, &'a str)> {
        self.list.iter().enumerate().find_map(|(i, p)| {
            running
                .iter()
                .find(|exe| p.has_game(exe))
                .map(|exe| (i, *exe))
        })
    }

    /// Every game of every profile (what to look for among processes).
    pub fn all_games(&self) -> Vec<String> {
        let mut g: Vec<String> = self.list.iter().flat_map(|p| p.games.clone()).collect();
        g.sort();
        g.dedup();
        g
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live(bass: f32) -> Live {
        let mut l = Live::default();
        l.sound.set_bass(bass);
        l.eq.apply_preset(1);
        l.voice.apply_preset(2);
        l
    }

    #[test]
    fn names_and_games_are_cleaned() {
        assert_eq!(clean_name("  Game\n night  "), "Game  night");
        assert_eq!(clean_name(&"x".repeat(60)).len(), MAX_NAME);
        assert_eq!(
            parse_games(r#" CS2.exe, "C:\Games\Dota 2\dota2.exe"; ,cs2.exe; /usr/bin/hl2"#),
            ["cs2.exe", "dota2.exe", "hl2"]
        );
        let p = Profile {
            games: parse_games("valorant, game.exe"),
            ..Profile::default()
        };
        assert!(p.has_game("VALORANT.exe") && p.has_game("Game.EXE") && !p.has_game("val.exe"));
    }

    #[test]
    fn add_rename_delete() {
        let mut s = Profiles::default();
        assert_eq!(s.add("Music", live(2.0)), Ok(0));
        assert_eq!(s.add(" music ", live(1.0)), Err(Error::Taken));
        assert_eq!(s.add("  ", live(1.0)), Err(Error::EmptyName));
        assert_eq!(s.add("Games", live(6.0)), Ok(1));
        assert_eq!(s.active.as_deref(), Some("Games"));
        assert_eq!(s.free_name("Profile"), "Profile 1");
        assert_eq!(s.rename(1, "MUSIC"), Err(Error::Taken));
        assert_eq!(s.rename(1, "Shooters"), Ok(()));
        assert_eq!(s.active.as_deref(), Some("Shooters"));
        assert_eq!(s.rename(0, "music"), Ok(()));
        assert_eq!(s.list[0].name, "music");
        assert_eq!(s.delete(1), Ok(()));
        assert_eq!(s.active, None);
        assert_eq!(s.delete(5), Err(Error::Missing));
        for i in 0..MAX_PROFILES - 1 {
            s.add(&format!("p{i}"), Live::default()).unwrap();
        }
        assert_eq!(s.add("one more", Live::default()), Err(Error::Full));
    }

    #[test]
    fn text_round_trip_and_games() {
        let mut s = Profiles {
            auto: false,
            ..Profiles::default()
        };
        s.add("Music", live(2.0)).unwrap();
        s.add("Shooters [night]", live(8.0)).unwrap();
        s.list[1].games = parse_games("cs2.exe, valorant");
        s.list[0].games = parse_games("spotify.exe, cs2.exe");
        s.list[0].light = Some("0,FF0000,0000FF,0.5,1,1".into());
        let back = Profiles::parse(&s.to_text());
        assert_eq!(back, s);
        // The first profile in the list wins when both games run.
        assert_eq!(
            s.for_games(&["explorer.exe", "CS2.exe"]),
            Some((0, "CS2.exe"))
        );
        assert_eq!(s.for_games(&["valorant.exe"]), Some((1, "valorant.exe")));
        assert_eq!(s.for_games(&["notepad.exe"]), None);
        assert_eq!(s.all_games(), ["cs2.exe", "spotify.exe", "valorant"]);
        // Damaged lines are skipped, unknown active names dropped.
        let t = "auto=0\nactive=Nope\n[A]\neq=broken\njunk\n[A]\n[]\n[B]\ngames=x.exe\n";
        let p = Profiles::parse(t);
        assert_eq!(p.list.len(), 2);
        assert_eq!(p.list[0].eq, EqState::default());
        assert_eq!(p.active, None);
        assert!(!p.auto);
        assert_eq!(Profiles::parse(""), Profiles::default());
    }

    #[test]
    fn live_files_round_trip() {
        let _env = crate::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("armorium-profiles-{}", std::process::id()));
        std::env::set_var("ProgramData", &dir);
        let l = live(5.0);
        l.write("profile-test").unwrap();
        assert_eq!(Live::read("profile-test"), l);
        let mut s = Profiles::default();
        s.add("A", l.clone()).unwrap();
        s.save("profile-test").unwrap();
        assert_eq!(Profiles::load("profile-test"), s);
        assert_eq!(Profiles::load("other"), Profiles::default());
        let _ = std::fs::remove_dir_all(dir);
    }
}
