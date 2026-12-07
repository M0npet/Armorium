//! Optional trace of what the audio engine asks the APO, for finding out why
//! Windows refuses a chain.
//!
//! Off unless `%ProgramData%\Armorium\apo-trace.log` exists when the DLL is
//! first used; then every line is appended to it (or, when `audiodg.exe`
//! may not write there, to `%SystemRoot%\Temp\armorium-apo-trace.log`). `audiodg.exe` runs as
//! LOCAL SERVICE, so the file must be writable by that account. Tracing is
//! never done on the audio thread except for one line per stream.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// The open trace file, or `None` when tracing is off.
fn file() -> &'static Option<Mutex<std::fs::File>> {
    static FILE: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();
    FILE.get_or_init(|| {
        let base = std::env::var_os("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into());
        let path = PathBuf::from(base).join("Armorium").join("apo-trace.log");
        if !path.exists() {
            return None;
        }
        // audiodg's token may not be allowed to write there: fall back to
        // the system temp folder, which LOCAL SERVICE can write.
        let windir = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let fallback = PathBuf::from(windir)
            .join("Temp")
            .join("armorium-apo-trace.log");
        OpenOptions::new()
            .append(true)
            .open(&path)
            .or_else(|_| OpenOptions::new().create(true).append(true).open(fallback))
            .ok()
            .map(Mutex::new)
    })
}

/// Whether tracing is on.
pub(crate) fn enabled() -> bool {
    file().is_some()
}

/// Appends one line with the time and thread id.
pub(crate) fn write(args: std::fmt::Arguments<'_>) {
    if let Some(f) = file() {
        if let Ok(mut f) = f.lock() {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            let _ = writeln!(
                f,
                "{t} pid {} {:?}: {args}",
                std::process::id(),
                std::thread::current().id()
            );
        }
    }
}

/// Writes a trace line when tracing is on; formats nothing otherwise.
macro_rules! trace {
    ($($arg:tt)*) => {
        if $crate::trace::enabled() {
            $crate::trace::write(format_args!($($arg)*));
        }
    };
}
pub(crate) use trace;
