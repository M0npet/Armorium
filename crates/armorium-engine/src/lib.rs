//! Installs Armorium's sound engine (`armorium-apo`) on an audio output and
//! hands it the equaliser settings.
//!
//! Settings go to `%ProgramData%\Armorium\eq\<device>.txt`: the first line
//! is the [`EqState`], the second the [`SoundState`] (effects after the
//! equaliser; missing = neutral). The engine watches that file.
//!
//! Installing (Windows, needs Administrator rights):
//!
//! 1. the engine DLL is copied next to the others in
//!    `%ProgramFiles%\Armorium` under a name that includes its checksum, so a
//!    new build never has to replace a file `audiodg.exe` has loaded;
//! 2. it is registered as a COM server and as an APO;
//! 3. the output's own *mode effect* (the MFX slot) is saved under
//!    `HKLM\SOFTWARE\Armorium\EngineBackup\<output>` and replaced by the
//!    engine, and the settings path is stored next to it;
//! 4. the Windows Audio service is restarted so the output picks it up.
//!
//! Removing puts the saved effect back. Only the chosen output is touched.
//!
//! Microphones work the same way: on a capture endpoint the installer puts
//! the microphone class of the same DLL (`VOICE_CLSID`) in the MFX slot —
//! on the ROG Theta that slot holds Fortemedia's noise cancelling, which is
//! saved and given back on removal — and the settings file is
//! `<device>-mic.txt` with a [`VoiceState`] line.
//!
//! On Windows, `volume` reads and sets the level and mute of any endpoint,
//! `loopback` listens to what the PC plays (lighting to music), `monitor`
//! plays the microphone in the headset (sidetone) and `format` sets an
//! output's sample rate and bit depth. [`profiles`] (every platform) keeps
//! named snapshots of all of it.

use armorium_eq::{engine, EqState, SoundState};
use armorium_voice::VoiceState;
use std::io;
use std::path::PathBuf;

/// The output's sample rate and bit depth (Windows' default format).
#[cfg(windows)]
#[allow(unsafe_code)]
// IPolicyConfig keeps Windows' method names.
#[allow(non_snake_case)]
pub mod format;
#[cfg(windows)]
#[allow(unsafe_code)]
pub mod loopback;
/// Hearing your own voice (sidetone): microphone → output.
#[cfg(windows)]
#[allow(unsafe_code)]
pub mod monitor;
/// Registry helpers (`HKEY_LOCAL_MACHINE`), shared with the installer.
#[cfg(windows)]
#[allow(unsafe_code)]
pub mod registry;
#[cfg(windows)]
#[allow(unsafe_code)]
mod service;
#[cfg(windows)]
#[allow(unsafe_code)]
pub mod volume;
#[cfg(windows)]
mod windows;

/// A Windows API error as an `io::Error`. Takes the error by value so it
/// fits `.map_err(win_err)`.
#[cfg(windows)]
#[allow(clippy::needless_pass_by_value)]
pub(crate) fn win_err(e: ::windows::core::Error) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

pub mod profiles;

/// Tests that point `ProgramData` somewhere else take turns.
#[cfg(test)]
pub(crate) static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[cfg(windows)]
pub use service::restart_audio;
#[cfg(windows)]
pub use windows::{
    find_inputs, find_outputs, install, installed, keep, refresh_dll, remove, set_wanted, status,
    wanted, Kept, Output, Status,
};

/// Folder of the settings files: `%ProgramData%\Armorium\eq` (on other
/// systems, where there is no engine yet, `~/.config/Armorium/eq`).
pub fn settings_dir() -> PathBuf {
    let base = std::env::var_os("ProgramData").unwrap_or_else(|| {
        if cfg!(windows) {
            r"C:\ProgramData".into()
        } else {
            std::env::var_os("XDG_CONFIG_HOME").unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                    .join(".config")
                    .into()
            })
        }
    });
    PathBuf::from(base).join("Armorium").join("eq")
}

/// Settings file of `device_id` (e.g. `rog-theta-71`).
pub fn settings_path(device_id: &str) -> PathBuf {
    settings_dir().join(engine::settings_file(device_id))
}

/// Microphone settings file of `device_id`.
pub fn voice_settings_path(device_id: &str) -> PathBuf {
    settings_dir().join(engine::voice_settings_file(device_id))
}

/// Replaces `path` with `lines` in one step, so the engine never reads
/// half a file.
fn write_lines(path: PathBuf, lines: &[String]) -> io::Result<PathBuf> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let mut text = lines.join("\n");
    text.push('\n');
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

fn write_line(path: PathBuf, line: &str) -> io::Result<PathBuf> {
    write_lines(path, &[line.to_string()])
}

/// Line `n` of `path`, trimmed.
fn read_nth(path: PathBuf, n: usize) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(text.lines().nth(n)?.trim().to_string())
}

fn read_line(path: PathBuf) -> Option<String> {
    read_nth(path, 0)
}

/// Writes the equaliser and the effects of `device_id` for the engine.
///
/// # Errors
///
/// Any I/O error creating the folder or writing the file. The file is
/// replaced in one step, so the engine never reads half of it.
pub fn write_output(device_id: &str, eq: &EqState, sound: &SoundState) -> io::Result<PathBuf> {
    write_lines(settings_path(device_id), &[eq.to_text(), sound.to_text()])
}

/// Writes the equaliser of `device_id`; the effects stay.
///
/// # Errors
///
/// As [`write_output`].
pub fn write_settings(device_id: &str, eq: &EqState) -> io::Result<PathBuf> {
    write_output(device_id, eq, &read_sound(device_id).unwrap_or_default())
}

/// Writes the effects of `device_id`; the equaliser stays.
///
/// # Errors
///
/// As [`write_output`].
pub fn write_sound(device_id: &str, sound: &SoundState) -> io::Result<PathBuf> {
    write_output(
        device_id,
        &read_settings(device_id).unwrap_or_default(),
        sound,
    )
}

/// Reads the equaliser of `device_id` back; `None` when missing or damaged.
pub fn read_settings(device_id: &str) -> Option<EqState> {
    EqState::parse(&read_line(settings_path(device_id))?)
}

/// Reads the effects of `device_id`; `None` when missing or damaged.
pub fn read_sound(device_id: &str) -> Option<SoundState> {
    SoundState::parse(&read_nth(settings_path(device_id), 1)?)
}

/// Writes the microphone settings of `device_id` for the engine.
///
/// # Errors
///
/// As [`write_output`].
pub fn write_voice_settings(device_id: &str, voice: &VoiceState) -> io::Result<PathBuf> {
    write_line(voice_settings_path(device_id), &voice.to_text())
}

/// Reads the microphone settings of `device_id`; `None` when missing or
/// damaged.
pub fn read_voice_settings(device_id: &str) -> Option<VoiceState> {
    VoiceState::parse(&read_line(voice_settings_path(device_id))?)
}

/// A short checksum of `bytes` (FNV-1a, 32 bit) for versioned file names.
pub fn checksum(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5u32, |h, &b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_through_the_file() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("armorium-engine-{}", std::process::id()));
        std::env::set_var("ProgramData", &dir);
        let mut eq = EqState {
            on: true,
            ..EqState::default()
        };
        eq.apply_preset(1);
        let path = write_settings("test-device", &eq).unwrap();
        assert!(
            path.ends_with("Armorium/eq/test-device.txt")
                || path.ends_with(r"Armorium\eq\test-device.txt")
        );
        assert_eq!(read_settings("test-device"), Some(eq.clone()));
        assert_eq!(read_settings("missing"), None);
        let mut voice = VoiceState {
            on: true,
            ..VoiceState::default()
        };
        voice.apply_preset(2);
        let path = write_voice_settings("test-device", &voice).unwrap();
        assert!(path.to_string_lossy().ends_with("test-device-mic.txt"));
        assert_eq!(read_voice_settings("test-device"), Some(voice));
        // The equaliser file is untouched by the microphone one.
        assert_eq!(read_settings("test-device"), Some(eq.clone()));
        // Effects live on the second line; each half keeps the other.
        assert_eq!(read_sound("test-device"), Some(SoundState::default()));
        let mut sound = SoundState::default();
        sound.set_bass(4.0);
        write_sound("test-device", &sound).unwrap();
        assert_eq!(read_settings("test-device"), Some(eq.clone()));
        let mut eq2 = eq.clone();
        eq2.on = false;
        write_settings("test-device", &eq2).unwrap();
        assert_eq!(read_sound("test-device"), Some(sound));
        assert_eq!(read_settings("test-device"), Some(eq2));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn checksum_is_stable() {
        assert_eq!(checksum(b""), 0x811c_9dc5);
        assert_eq!(checksum(b"a"), 0xe40c_292c);
        assert_ne!(checksum(b"ab"), checksum(b"ba"));
    }
}

/// An output's sample rate and bit depth (see [`format`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct OutFormat {
    /// Bits per sample (16, 24 or 32).
    pub bits: u16,
    /// Samples per second.
    pub rate: u32,
}

/// Sample rates offered for outputs.
pub const OUT_RATES: [u32; 6] = [44_100, 48_000, 88_200, 96_000, 176_400, 192_000];
/// Bit depths offered for outputs.
pub const OUT_BITS: [u16; 3] = [16, 24, 32];

/// Container sizes to try for `bits` (24-bit audio comes in 3 or 4 bytes).
pub fn containers(bits: u16) -> Vec<u16> {
    if bits == 24 {
        vec![24, 32]
    } else {
        vec![bits]
    }
}

impl OutFormat {
    /// "24 bit, 48000 Hz", as the Sound panel writes it.
    pub fn label(&self) -> String {
        format!("{} bit, {} Hz", self.bits, self.rate)
    }

    /// Reads "24/48000" (or "24,48000", "24 48000").
    pub fn parse(s: &str) -> Option<Self> {
        let mut it = s
            .split(|c: char| c == '/' || c == ',' || c.is_whitespace())
            .filter(|p| !p.is_empty());
        let bits = it.next()?.parse().ok()?;
        let rate = it.next()?.parse().ok()?;
        (it.next().is_none() && OUT_BITS.contains(&bits) && OUT_RATES.contains(&rate))
            .then_some(Self { bits, rate })
    }
}

/// Loudness of the microphone monitor for a slider `level` 0..1: a
/// square curve (the slider feels even), 100 % = +6 dB.
pub fn monitor_gain(level: f32) -> f32 {
    let l = if level.is_finite() {
        level.clamp(0.0, 1.0)
    } else {
        0.0
    };
    2.0 * l * l
}

/// Copies `input` to `out` scaled by `gain`, clipped to ±1 (the monitor's
/// inner loop). Extra samples on either side are left alone.
pub fn monitor_mix(input: &[f32], out: &mut [f32], gain: f32) {
    for (o, i) in out.iter_mut().zip(input) {
        *o = (i * gain).clamp(-1.0, 1.0);
    }
}

#[cfg(test)]
mod monitor_tests {
    use super::*;

    #[test]
    fn gain_curve() {
        assert_eq!(monitor_gain(0.0), 0.0);
        assert_eq!(monitor_gain(1.0), 2.0);
        assert_eq!(monitor_gain(0.5), 0.5);
        assert_eq!(monitor_gain(7.0), 2.0);
        assert_eq!(monitor_gain(f32::NAN), 0.0);
    }

    #[test]
    fn out_formats() {
        let f = OutFormat::parse("24/48000").unwrap();
        assert_eq!(
            f,
            OutFormat {
                bits: 24,
                rate: 48_000
            }
        );
        assert_eq!(f.label(), "24 bit, 48000 Hz");
        assert_eq!(
            OutFormat::parse("16 44100"),
            Some(OutFormat {
                bits: 16,
                rate: 44_100
            })
        );
        assert_eq!(OutFormat::parse("20/48000"), None);
        assert_eq!(OutFormat::parse("24/47000"), None);
        assert_eq!(OutFormat::parse("24/48000/1"), None);
        assert_eq!(containers(24), vec![24, 32]);
        assert_eq!(containers(16), vec![16]);
        assert!(
            OutFormat {
                bits: 16,
                rate: 96_000
            } < OutFormat {
                bits: 24,
                rate: 44_100
            }
        );
    }

    #[test]
    fn mix_scales_and_clips() {
        let mut out = [9.0; 4];
        monitor_mix(&[0.25, -0.75, 0.1], &mut out, 2.0);
        assert_eq!(out, [0.5, -1.0, 0.2, 9.0]);
    }
}
