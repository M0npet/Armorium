//! Notices when a game from a profile starts or stops (see
//! [`armorium_engine::profiles`]).
//!
//! A background thread looks at the running programs every 2 seconds and
//! reports only the watched ones, and only when that set changes, so the
//! window does nothing while you play. Program names are file names in
//! lower case (`cs2.exe`). Windows and Linux; elsewhere nothing is seen.

use armorium_engine::profiles::game_matches as is;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How often the programs are looked at.
const EVERY: Duration = Duration::from_secs(2);

/// The games to look for; shared with the watcher thread.
#[derive(Clone, Default)]
pub struct Watch(Arc<Mutex<Vec<String>>>);

impl Watch {
    /// Looks for these games from now on (lower case, as in profiles).
    pub fn set(&self, games: Vec<String>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = games;
    }

    fn games(&self) -> Vec<String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// Starts the watcher; `report` gets the running watched programs (sorted)
/// whenever they change, on the watcher's thread.
pub fn spawn(watch: Watch, report: impl Fn(Vec<String>) + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name("armorium-games".into())
        .spawn(move || {
            let mut last: Vec<String> = Vec::new();
            loop {
                let games = watch.games();
                let mut now: Vec<String> = if games.is_empty() {
                    Vec::new()
                } else {
                    running()
                        .into_iter()
                        .filter(|exe| games.iter().any(|g| is(g, exe)))
                        .collect()
                };
                now.sort();
                now.dedup();
                if now != last {
                    report(now.clone());
                    last = now;
                }
                std::thread::sleep(EVERY);
            }
        });
}

/// File names of the running programs, lower case.
#[cfg(windows)]
#[allow(unsafe_code)]
fn running() -> Vec<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut out = Vec::new();
    // SAFETY: plain Win32 calls; the entry is sized as the API asks and the
    // snapshot handle is closed below.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            out.push(String::from_utf16_lossy(&e.szExeFile[..len]).to_lowercase());
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

/// File names of the running programs, lower case (from `/proc`).
#[cfg(target_os = "linux")]
fn running() -> Vec<String> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    dir.flatten()
        .filter(|d| {
            d.file_name()
                .to_string_lossy()
                .bytes()
                .all(|b| b.is_ascii_digit())
        })
        .filter_map(|d| {
            // Wine and Proton games show up as their .exe in the command line.
            let cmd = std::fs::read(d.path().join("cmdline")).ok()?;
            let first = cmd.split(|&b| b == 0).next()?;
            let path = String::from_utf8_lossy(first);
            let name = path.rsplit(['/', '\\']).next()?.trim().to_lowercase();
            (!name.is_empty()).then_some(name)
        })
        .collect()
}

#[cfg(not(any(windows, target_os = "linux")))]
fn running() -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_with_or_without_exe() {
        assert!(is("cs2.exe", "cs2.exe"));
        assert!(is("valorant", "valorant.exe"));
        assert!(is("hl2", "hl2"));
        assert!(!is("cs2.exe", "cs2"));
        assert!(!is("val", "valorant.exe"));
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn sees_itself() {
        let me = std::env::current_exe().unwrap();
        let me = me.file_name().unwrap().to_string_lossy().to_lowercase();
        assert!(
            running().contains(&me),
            "{me} not among the running programs"
        );
    }
}
