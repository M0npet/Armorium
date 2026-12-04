//! Installs Armorium's sound engine (`armorium-apo`) on an audio output and
//! hands it the equaliser settings.
//!
//! Settings go to `%ProgramData%\Armorium\eq\<device>.txt` as one line in
//! the [`EqState`] text form; the engine watches that file.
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

use armorium_eq::{engine, EqState};
use std::io;
use std::path::PathBuf;

#[cfg(windows)]
#[allow(unsafe_code)]
mod registry;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{find_outputs, install, remove, restart_audio, status, Output, Status};

/// Folder of the settings files: `%ProgramData%\Armorium\eq`.
pub fn settings_dir() -> PathBuf {
    let base = std::env::var_os("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into());
    PathBuf::from(base).join("Armorium").join("eq")
}

/// Settings file of `device_id` (e.g. `rog-theta-71`).
pub fn settings_path(device_id: &str) -> PathBuf {
    settings_dir().join(engine::settings_file(device_id))
}

/// Writes the settings of `device_id` for the engine. The file is replaced
/// in one step, so the engine never reads half a line.
pub fn write_settings(device_id: &str, eq: &EqState) -> io::Result<PathBuf> {
    let path = settings_path(device_id);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, format!("{}\n", eq.to_text()))?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

/// Reads the settings of `device_id` back; `None` when missing or damaged.
pub fn read_settings(device_id: &str) -> Option<EqState> {
    let text = std::fs::read_to_string(settings_path(device_id)).ok()?;
    EqState::parse(text.lines().next()?.trim())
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
        assert_eq!(read_settings("test-device"), Some(eq));
        assert_eq!(read_settings("missing"), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn checksum_is_stable() {
        assert_eq!(checksum(b""), 0x811c_9dc5);
        assert_eq!(checksum(b"a"), 0xe40c_292c);
        assert_ne!(checksum(b"ab"), checksum(b"ba"));
    }
}
