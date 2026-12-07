//! Driver and firmware setup for Armorium.
//!
//! * **RtsUapx** — on Windows Armorium talks to the ROG Theta 7.1 through
//!   Realtek's RtsUapx driver (signed by Microsoft). Armorium does not ship
//!   it: [`find_driver_on_pc`] takes it out of the ASUS files Armoury Crate
//!   installed, or [`rtsuapx::from_file`] out of a file the user picks, and
//!   [`install_driver`] installs it as a service. [`remove_driver`] removes
//!   only a copy Armorium installed itself.
//! * **Firmware** — [`firmware_version`] reads the version the headset
//!   reports; [`flash`] writes an official ASUS package (checked by
//!   [`firmware::open_package`]) with ASUS's own tool: back up, write,
//!   wait for the headset, verify.
//!
//! The pure parts ([`pe`], [`rtsuapx`], [`firmware`]) work everywhere and
//! are tested on any OS; installing and flashing are Windows only.

pub mod firmware;
pub mod pe;
pub mod rtsuapx;

#[cfg(windows)]
mod windows;

use sha2::{Digest, Sha256};
use std::path::PathBuf;

/// SHA-256 of `bytes`, upper-case hex (like PowerShell's Get-FileHash).
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect()
}

/// Where Armorium keeps its setup files: the marker of a driver it
/// installed, firmware backups.
pub fn data_dir() -> PathBuf {
    #[cfg(windows)]
    let base = std::env::var_os("ProgramData")
        .map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from)
        .join("Armorium");
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(std::env::temp_dir)
        .join("armorium");
    base.join("setup")
}

/// Folder for firmware backups taken before every update.
pub fn backup_dir() -> PathBuf {
    data_dir().join("firmware-backup")
}

/// The RtsUapx service as Windows has it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DriverStatus {
    /// The service exists.
    pub installed: bool,
    /// It is running (`\\.\RtsUapx` can be opened).
    pub running: bool,
    /// Its `.sys` file.
    pub path: Option<PathBuf>,
    /// SHA-256 of that file, if it could be read.
    pub sha256: Option<String>,
    /// The version, if it is a known build.
    pub version: Option<&'static str>,
    /// Armorium installed it (so it may remove it again). A service left
    /// by ASUS Armoury Crate is never touched.
    pub ours: bool,
}

/// A step of [`flash`], reported as it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Reading the whole flash into a backup file.
    Backup,
    /// Writing the new image.
    Write,
    /// Waiting for the headset to come back on USB.
    Reconnect,
    /// Reading the flash back and comparing it with the image.
    Verify,
}

/// What a successful [`flash`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlashReport {
    /// Version before.
    pub before: u16,
    /// Version the headset reports now.
    pub after: u16,
    /// The backup of the old flash (64 KiB).
    pub backup: PathBuf,
}

#[cfg(not(windows))]
fn unsupported() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Unsupported, "only available on Windows")
}

/// The RtsUapx service.
///
/// # Errors
///
/// [`ErrorKind::Unsupported`](std::io::ErrorKind::Unsupported) outside
/// Windows; the OS error when the Service Control Manager cannot be
/// reached or queried.
pub fn driver_status() -> std::io::Result<DriverStatus> {
    #[cfg(windows)]
    return windows::driver_status();
    #[cfg(not(windows))]
    Err(unsupported())
}

/// RtsUapx from the ASUS files on this PC (Armoury Crate's AURA Headset
/// Component), with the file it came from.
pub fn find_driver_on_pc() -> Option<(PathBuf, rtsuapx::Driver)> {
    let program_files = std::env::var_os("ProgramW6432")
        .or_else(|| std::env::var_os("ProgramFiles"))
        .map_or_else(|| PathBuf::from(r"C:\Program Files"), PathBuf::from);
    rtsuapx::find_in_armoury(&program_files)
}

/// Installs `driver` as the RtsUapx service and starts it. Needs
/// Administrator. The file's Microsoft signature is checked first; if the
/// service already exists it is only started.
///
/// # Errors
///
/// [`ErrorKind::Unsupported`](std::io::ErrorKind::Unsupported) outside
/// Windows; [`ErrorKind::InvalidData`](std::io::ErrorKind::InvalidData)
/// when the bytes are not RtsUapx or its signature is not valid; the OS
/// error when the file cannot be written or the service cannot be created
/// or started (for example without Administrator).
pub fn install_driver(driver: &rtsuapx::Driver) -> std::io::Result<DriverStatus> {
    #[cfg(windows)]
    return windows::install_driver(driver);
    #[cfg(not(windows))]
    {
        let _ = driver;
        Err(unsupported())
    }
}

/// Starts the RtsUapx service that is already installed (by ASUS or by
/// Armorium). Needs Administrator.
///
/// # Errors
///
/// [`ErrorKind::Unsupported`](std::io::ErrorKind::Unsupported) outside
/// Windows; [`ErrorKind::NotFound`](std::io::ErrorKind::NotFound) when the
/// service is not installed; the OS error when it cannot be started.
pub fn start_driver() -> std::io::Result<DriverStatus> {
    #[cfg(windows)]
    return windows::start_driver();
    #[cfg(not(windows))]
    Err(unsupported())
}

/// Stops and removes the RtsUapx service, if Armorium installed it.
///
/// # Errors
///
/// [`ErrorKind::Unsupported`](std::io::ErrorKind::Unsupported) outside
/// Windows; [`ErrorKind::PermissionDenied`](std::io::ErrorKind::PermissionDenied)
/// when the service belongs to another program (ASUS); the OS error when
/// it cannot be stopped or deleted. Nothing installed is `Ok(())`.
pub fn remove_driver() -> std::io::Result<()> {
    #[cfg(windows)]
    return windows::remove_driver();
    #[cfg(not(windows))]
    Err(unsupported())
}

/// The firmware version of the plugged-in ROG Theta 7.1 (its bcdDevice).
pub fn firmware_version() -> Option<u16> {
    #[cfg(windows)]
    return windows::firmware_version();
    #[cfg(target_os = "linux")]
    return linux_firmware_version();
    #[allow(unreachable_code)]
    None
}

#[cfg(target_os = "linux")]
fn linux_firmware_version() -> Option<u16> {
    let read = |p: &std::path::Path, f: &str| std::fs::read_to_string(p.join(f)).ok();
    std::fs::read_dir("/sys/bus/usb/devices")
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find_map(|p| {
            firmware::rev_from_sysfs(
                &read(&p, "idVendor")?,
                &read(&p, "idProduct")?,
                &read(&p, "bcdDevice")?,
            )
        })
}

/// Writes `package` to the headset with ASUS's tool: backs the flash up
/// into [`backup_dir`], writes, waits for the headset to come back and
/// verifies. Needs Administrator, the headset plugged in, and nothing else
/// talking to it. `progress` is called as each [`Step`] starts.
///
/// # Errors
///
/// [`ErrorKind::Unsupported`](std::io::ErrorKind::Unsupported) outside
/// Windows; [`ErrorKind::NotFound`](std::io::ErrorKind::NotFound) when the
/// headset is not plugged in; any I/O error writing the work files; an
/// error with the tool's last message when a step fails or the headset
/// does not come back. Once the write step has started, the message names
/// the backup file.
pub fn flash(
    package: &firmware::Package,
    progress: &mut dyn FnMut(Step),
) -> std::io::Result<FlashReport> {
    #[cfg(windows)]
    return windows::flash(package, progress);
    #[cfg(not(windows))]
    {
        let _ = (package, progress);
        Err(unsupported())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sha256_matches_get_file_hash() {
        assert_eq!(
            super::sha256_hex(b"abc"),
            "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"
        );
    }
}
