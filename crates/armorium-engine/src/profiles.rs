//! Profiles: named snapshots of a device's sound — equaliser, effects and
//! microphone — and, if the app adds it, its lighting; loaded by hand or
//! switched to automatically while a game's window is in front. One
//! profile may be the default: it is loaded when no game is in front.
//!
//! The live settings stay where the engine reads them (see the crate
//! docs); a profile is only a copy. Loading one writes its copy back into
//! the live files. All profiles of a device live in one text file,
//! `%ProgramData%\Armorium\eq\<device>-profiles.txt`:
//!
//! ```text
//! auto=1
//! active=Shooters
//! default=Everyday
//! [Shooters]
//! parts=sound,mic
//! game=Counter-Strike 2<TAB>D:\Steam\...\cs2.exe<TAB>D:\Steam\steamapps\common\Counter-Strike Global Offensive
//! game=<TAB>valorant.exe<TAB>
//! eq=1,0,4,3,...
//! sound=2,4,30,0,0,...
//! voice=1,80,1,-50,...
//! light=0,FF0000,0000FF,0.5,1,1
//! ```
//!
//! `light=` belongs to the app (its own lighting format); this crate only
//! keeps it. `parts=` lists what loading the profile changes (all three
//! when the line is missing). A `game=` line is the shown name, the
//! program (a full path or just a file name) and the folder the game is
//! installed in (any program under it counts), separated by tabs. Files
//! from older versions have `games=cs2.exe,valorant` instead; they are
//! read as programs without a name or folder.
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

/// A game that loads a profile while its window is in front.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Game {
    /// Shown name (`Counter-Strike 2`); empty: the program's file name.
    pub name: String,
    /// The program: a full path, or only a file name (`cs2.exe`;
    /// `valorant` also matches `valorant.exe`).
    pub exe: String,
    /// The folder the game is installed in; any program under it counts
    /// as the game. Empty: only `exe`. Too short a folder (a drive,
    /// `C:\Games`) is ignored, so one game can't take over a whole disk.
    pub folder: String,
}

/// A path for comparing: lower case, `/` between parts, none at the end.
fn norm(path: &str) -> String {
    path.trim()
        .trim_matches('"')
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}

/// The last part of a path.
fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

impl Game {
    /// A game known only by its program (typed in or picked as a file).
    pub fn program(exe: &str) -> Self {
        let exe = exe.trim().trim_matches('"').trim();
        Self {
            exe: if exe.contains(['\\', '/']) {
                exe.to_string()
            } else {
                exe.to_lowercase()
            },
            ..Self::default()
        }
    }

    /// The name to show: its own, or the program's file name.
    pub fn shown(&self) -> &str {
        if self.name.is_empty() {
            file_name(&self.exe)
        } else {
            &self.name
        }
    }

    /// The folder, if it is deep enough to stand for one game.
    fn own_folder(&self) -> Option<String> {
        let f = norm(&self.folder);
        (f.split('/').filter(|p| !p.is_empty()).count() >= 3).then_some(f)
    }

    /// Whether `program` (a full path, or only a file name where the path
    /// isn't known) is this game.
    pub fn matches(&self, program: &str) -> bool {
        let program = norm(program);
        if program.is_empty() {
            return false;
        }
        if let Some(folder) = self.own_folder() {
            if program.starts_with(&format!("{folder}/")) {
                return true;
            }
        }
        if self.exe.is_empty() {
            return false;
        }
        let exe = norm(&self.exe);
        if exe.contains('/') && program.contains('/') {
            return exe == program;
        }
        game_matches(file_name(&exe), file_name(&program))
    }

    /// The `game=` value.
    fn to_value(&self) -> String {
        let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
        format!(
            "{}\t{}\t{}",
            clean(&self.name),
            clean(&self.exe),
            clean(&self.folder)
        )
    }

    /// Reads [`to_value`](Self::to_value); `None` when it names nothing.
    fn from_value(value: &str) -> Option<Self> {
        let mut parts = value.split('\t');
        let name = clean_name(parts.next().unwrap_or(""));
        let exe = parts.next().unwrap_or("").trim();
        let folder = parts.next().unwrap_or("").trim().to_string();
        let mut g = if exe.is_empty() {
            Self::default()
        } else {
            Self::program(exe)
        };
        g.name = name;
        g.folder = folder;
        (!g.exe.is_empty() || !g.folder.is_empty()).then_some(g)
    }

    /// Whether `other` is the same game (same program and folder).
    pub fn same(&self, other: &Self) -> bool {
        norm(&self.exe) == norm(&other.exe) && norm(&self.folder) == norm(&other.folder)
    }
}

/// What loading a profile changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parts {
    /// The lighting (only if the profile has one).
    pub light: bool,
    /// The equaliser and the effects.
    pub sound: bool,
    /// The microphone's voice chain.
    pub mic: bool,
}

impl Default for Parts {
    fn default() -> Self {
        Self {
            light: true,
            sound: true,
            mic: true,
        }
    }
}

impl Parts {
    /// The `parts=` value.
    fn to_value(self) -> String {
        [
            (self.light, "light"),
            (self.sound, "sound"),
            (self.mic, "mic"),
        ]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, n)| *n)
        .collect::<Vec<_>>()
        .join(",")
    }

    fn from_value(value: &str) -> Self {
        let has = |n| value.split(',').any(|p| p.trim() == n);
        Self {
            light: has("light"),
            sound: has("sound"),
            mic: has("mic"),
        }
    }
}

/// One named snapshot.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Profile {
    /// Shown name, unique per device (case-insensitive).
    pub name: String,
    /// Games that load this profile while their window is in front.
    pub games: Vec<Game>,
    /// What loading it changes.
    pub parts: Parts,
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

    /// What loading this profile over `live` gives: only its parts
    /// change.
    pub fn merge(&self, mut live: Live) -> Live {
        if self.parts.sound {
            live.eq = self.eq.clone();
            live.sound = self.sound.clone();
        }
        if self.parts.mic {
            live.voice = self.voice.clone();
        }
        live
    }

    /// Whether `live` already is what this profile loads (its parts only).
    pub fn holds(&self, live: &Live) -> bool {
        (!self.parts.sound || (self.eq == live.eq && self.sound == live.sound))
            && (!self.parts.mic || self.voice == live.voice)
    }

    /// The lighting loading this profile sets, if any.
    pub fn light_to_load(&self) -> Option<&str> {
        self.light.as_deref().filter(|_| self.parts.light)
    }

    /// Whether `program` (a full path or a file name, any case) is one of
    /// its games.
    pub fn has_game(&self, program: &str) -> bool {
        self.games.iter().any(|g| g.matches(program))
    }

    /// Adds `game` unless it is there already; true when added.
    pub fn add_game(&mut self, game: Game) -> bool {
        if self.games.iter().any(|g| g.same(&game)) {
            return false;
        }
        self.games.push(game);
        true
    }

    /// The games as text, for a single line (`cs2.exe, valorant.exe`).
    pub fn games_text(&self) -> String {
        self.games
            .iter()
            .map(|g| file_name(&g.exe).to_string())
            .filter(|g| !g.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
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
    /// Name of the profile loaded when no game is in front, if any.
    pub default: Option<String>,
    /// Switch profiles while their games are in front.
    pub auto: bool,
}

impl Default for Profiles {
    fn default() -> Self {
        Self {
            list: Vec::new(),
            active: None,
            default: None,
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

/// Games from text like `cs2.exe, C:\Games\x.exe; dota2`: programs
/// without a name or folder, without duplicates.
pub fn parse_games(text: &str) -> Vec<Game> {
    let mut out: Vec<Game> = Vec::new();
    for part in text.split([',', ';', '\n']) {
        let g = Game::program(part);
        if !g.exe.is_empty() && !out.iter().any(|o| o.same(&g)) {
            out.push(g);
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
        let mut default = None;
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
            // A game's empty name is a leading tab: kept for `game=`.
            let (key, raw, value) = (key.trim(), value, value.trim());
            match (&mut cur, key) {
                (None, "auto") => s.auto = value == "1",
                (None, "active") => active = Some(value.to_string()),
                (None, "default") => default = Some(value.to_string()),
                (Some(p), "games") => {
                    for g in parse_games(value) {
                        p.add_game(g);
                    }
                }
                (Some(p), "game") => {
                    if let Some(g) = Game::from_value(raw) {
                        p.add_game(g);
                    }
                }
                (Some(p), "parts") => p.parts = Parts::from_value(value),
                (Some(p), "eq") => p.eq = EqState::parse(value).unwrap_or_default(),
                (Some(p), "sound") => p.sound = SoundState::parse(value).unwrap_or_default(),
                (Some(p), "voice") => p.voice = VoiceState::parse(value).unwrap_or_default(),
                (Some(p), "light") if !value.is_empty() => p.light = Some(value.to_string()),
                _ => {}
            }
        }
        flush(&mut s, cur);
        s.active = active.and_then(|a| s.index(&a).map(|i| s.list[i].name.clone()));
        s.default = default.and_then(|a| s.index(&a).map(|i| s.list[i].name.clone()));
        s
    }

    /// The file contents.
    pub fn to_text(&self) -> String {
        let mut t = format!("auto={}\n", u8::from(self.auto));
        if let Some(a) = &self.active {
            t += &format!("active={a}\n");
        }
        if let Some(d) = &self.default {
            t += &format!("default={d}\n");
        }
        for p in &self.list {
            t += &format!("[{}]\n", p.name);
            if p.parts != Parts::default() {
                t += &format!("parts={}\n", p.parts.to_value());
            }
            for g in &p.games {
                t += &format!("game={}\n", g.to_value());
            }
            t += &format!(
                "eq={}\nsound={}\nvoice={}\n",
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

    /// Place of the default profile.
    pub fn default_index(&self) -> Option<usize> {
        self.default.as_deref().and_then(|a| self.index(a))
    }

    /// Makes profile `i` the default (`None`: no default).
    pub fn set_default(&mut self, i: Option<usize>) {
        self.default = i.and_then(|i| self.list.get(i)).map(|p| p.name.clone());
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
        if self.default_index() == Some(i) {
            self.default = Some(name.clone());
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
        if self.default_index() == Some(i) {
            self.default = None;
        }
        self.list.remove(i);
        Ok(())
    }

    /// The first profile that has `program` (the one in front) as a game.
    pub fn for_program(&self, program: &str) -> Option<usize> {
        self.list.iter().position(|p| p.has_game(program))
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

    /// The program file names of every profile's games (what to look for
    /// among processes).
    pub fn all_games(&self) -> Vec<String> {
        let mut g: Vec<String> = self
            .list
            .iter()
            .flat_map(|p| &p.games)
            .map(|g| file_name(&g.exe).to_lowercase())
            .filter(|g| !g.is_empty())
            .collect();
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
        let exes: Vec<String> =
            parse_games(r#" CS2.exe, "C:\Games\Dota 2\dota2.exe"; ,cs2.exe; /usr/bin/hl2"#)
                .into_iter()
                .map(|g| g.exe)
                .collect();
        assert_eq!(
            exes,
            ["cs2.exe", r"C:\Games\Dota 2\dota2.exe", "/usr/bin/hl2"]
        );
        let p = Profile {
            games: parse_games("valorant, game.exe, D:\\x\\Dota2.exe"),
            ..Profile::default()
        };
        assert!(p.has_game("VALORANT.exe") && p.has_game("Game.EXE") && !p.has_game("val.exe"));
        assert!(p.has_game(r"C:\Some\Where\valorant.exe"));
        // A full path must match as a path, but a bare name still matches.
        assert!(p.has_game(r"d:/X/dota2.EXE") && p.has_game("dota2.exe"));
        assert!(!p.has_game(r"E:\other\dota2.exe"));
    }

    #[test]
    fn games_by_folder() {
        let g = Game {
            name: "Counter-Strike 2".into(),
            exe: r"D:\Steam\steamapps\common\CS2\game\bin\win64\cs2.exe".into(),
            folder: r"D:\Steam\steamapps\common\CS2\".into(),
        };
        assert!(g.matches(r"d:\steam\steamapps\common\cs2\game\bin\win64\cs2.exe"));
        assert!(g.matches(r"D:/Steam/steamapps/common/CS2/launcher.exe"));
        assert!(!g.matches(r"D:\Steam\steamapps\common\CS2x\a.exe"));
        assert!(!g.matches(r"D:\Steam\steam.exe"));
        assert!(!g.matches(""));
        assert_eq!(g.shown(), "Counter-Strike 2");
        // A folder this short would take in a whole disk: only the program counts.
        let wide = Game {
            exe: "game.exe".into(),
            folder: r"C:\Games".into(),
            ..Game::default()
        };
        assert!(!wide.matches(r"C:\Games\Other\other.exe"));
        assert!(wide.matches(r"C:\Games\Mine\game.exe"));
        assert_eq!(wide.shown(), "game.exe");
        let linux = Game {
            folder: "/home/mk/Games/osu".into(),
            ..Game::default()
        };
        assert!(linux.matches("/home/mk/Games/osu/osu!.exe"));
        assert!(!linux.matches("/usr/bin/bash"));
    }

    #[test]
    fn parts_and_default() {
        let mut s = Profiles::default();
        s.add("Day", live(1.0)).unwrap();
        s.add("Night", live(7.0)).unwrap();
        s.set_default(Some(0));
        assert_eq!(s.default_index(), Some(0));
        s.rename(0, "Everyday").unwrap();
        assert_eq!(s.default.as_deref(), Some("Everyday"));
        // Only the parts that are on change, and only they count.
        let p = &mut s.list[1];
        p.parts.mic = false;
        p.light = Some("x".into());
        let before = live(1.0);
        let mut other_mic = before.clone();
        other_mic.voice.apply_preset(0);
        let after = p.merge(other_mic.clone());
        assert_eq!(after.sound, p.sound);
        assert_eq!(after.voice, other_mic.voice);
        assert!(p.holds(&after));
        assert!(!p.holds(&before));
        assert_eq!(p.light_to_load(), Some("x"));
        p.parts.light = false;
        assert_eq!(p.light_to_load(), None);
        s.delete(0).unwrap();
        assert_eq!(s.default, None);
        assert_eq!(s.default_index(), None);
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
        s.list[0].parts = Parts {
            light: false,
            sound: true,
            mic: false,
        };
        assert!(s.list[1].add_game(Game {
            name: "Elden\tRing".into(),
            exe: r"E:\Games\ELDEN RING\Game\eldenring.exe".into(),
            folder: r"E:\Games\ELDEN RING".into(),
        }));
        assert!(!s.list[1].add_game(Game::program("CS2.EXE")));
        s.set_default(Some(1));
        let back = Profiles::parse(&s.to_text());
        assert_eq!(back.list[1].games[2].name, "Elden Ring");
        s.list[1].games[2].name = "Elden Ring".into();
        assert_eq!(back, s);
        assert_eq!(
            s.for_program(r"e:\games\elden ring\game\eldenring.exe"),
            Some(1)
        );
        assert_eq!(s.for_program(r"C:\x\CS2.exe"), Some(0));
        assert_eq!(s.for_program("notepad.exe"), None);
        assert_eq!(s.list[1].games_text(), "cs2.exe, valorant, eldenring.exe");
        // Files from before 0.0.5 list programs on one line.
        let old = Profiles::parse("auto=1\n[A]\ngames=cs2.exe,valorant\n");
        assert_eq!(old.list[0].games, parse_games("cs2.exe, valorant"));
        assert_eq!(old.list[0].parts, Parts::default());
        // The first profile in the list wins when both games run.
        assert_eq!(
            s.for_games(&["explorer.exe", "CS2.exe"]),
            Some((0, "CS2.exe"))
        );
        assert_eq!(s.for_games(&["valorant.exe"]), Some((1, "valorant.exe")));
        assert_eq!(s.for_games(&["notepad.exe"]), None);
        assert_eq!(
            s.all_games(),
            ["cs2.exe", "eldenring.exe", "spotify.exe", "valorant"]
        );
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
