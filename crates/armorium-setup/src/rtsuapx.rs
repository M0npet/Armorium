//! Realtek's RtsUapx driver: how to recognise it and where to find it on a
//! PC that has ASUS software.
//!
//! Armorium never ships this driver. It is Realtek's, signed by Microsoft,
//! and ASUS installs it with the "AURA Headset Component" of Armoury
//! Crate, stored inside `R2Clib64*.dll`. Armorium takes it from there (or
//! from a file the user points at) and installs it as a service.

use crate::pe::{self, MACHINE_X64, SUBSYSTEM_NATIVE};
use crate::sha256_hex;
use std::path::{Path, PathBuf};

/// Name of the Windows service (and of `\\.\RtsUapx`).
pub const SERVICE: &str = "RtsUapx";
/// File name in `System32\drivers`.
pub const FILE_NAME: &str = "RtsUapx.sys";
/// The largest file looked into (R2Clib64.dll is about 6 MB).
pub const MAX_FILE: u64 = 64 << 20;

/// A build of the driver that Armorium was tested with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Known {
    /// SHA-256 of the `.sys` file, upper-case hex.
    pub sha256: &'static str,
    /// Its file version.
    pub version: &'static str,
}

/// Known builds of RtsUapx (x64).
pub const KNOWN: &[Known] = &[Known {
    // From R2Clib64*.dll of ASUS AURA Headset Component 1.3.98
    // (Armoury Crate 6.7, December 2026).
    sha256: "3E445C63855CE59806BD8AB6FB202A6579D41657945A935E2DEA813677F56FFF",
    version: "2.4.1.0",
}];

/// The driver, ready to install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Driver {
    /// The `.sys` file.
    pub bytes: Vec<u8>,
    /// Its SHA-256, upper-case hex.
    pub sha256: String,
    /// The version, if this is a known build.
    pub version: Option<&'static str>,
}

/// The known build with this hash.
pub fn known(sha256: &str) -> Option<&'static Known> {
    KNOWN.iter().find(|k| k.sha256.eq_ignore_ascii_case(sha256))
}

/// Whether `image` looks like RtsUapx for x64: a kernel driver that names
/// itself RtsUapx in its version strings. (Realtek's older RtsUpx, found
/// in ROG Armoury II, is a different driver with a different interface.)
fn is_rtsuapx(image: &pe::Image, data: &[u8]) -> bool {
    image.machine == MACHINE_X64
        && image.subsystem == SUBSYSTEM_NATIVE
        && pe::contains_utf16(image.bytes(data), "RtsUapx")
}

/// RtsUapx from `data`: either `data` is the `.sys` file itself or a file
/// that carries it (like R2Clib64.dll). A known build is preferred when
/// there are several.
pub fn extract(data: &[u8]) -> Option<Driver> {
    let mut found: Vec<Driver> = pe::find_all(data)
        .into_iter()
        .filter(|i| is_rtsuapx(i, data))
        .map(|i| {
            let bytes = i.bytes(data).to_vec();
            let sha256 = sha256_hex(&bytes);
            let version = known(&sha256).map(|k| k.version);
            Driver {
                bytes,
                sha256,
                version,
            }
        })
        .collect();
    let best = found.iter().position(|d| d.version.is_some()).unwrap_or(0);
    (!found.is_empty()).then(|| found.swap_remove(best))
}

/// The ASUS files that may carry RtsUapx, under `program_files`
/// (`C:\Program Files`), the Theta's own library first.
pub fn armoury_files(program_files: &Path) -> Vec<PathBuf> {
    let base = program_files.join("ASUS").join("AacHeadSet");
    let mut files = Vec::new();
    for dir in [base.clone(), base.join("lib"), base.join("INTEL_SST")] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut here: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                name.starts_with("r2clib64") && name.ends_with(".dll")
            })
            .collect();
        here.sort_by_key(|p| {
            let name = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            (name != "r2clib64_ene_ah73_71.dll", name)
        });
        files.extend(here);
    }
    files
}

/// Reads `path` and takes RtsUapx out of it.
///
/// # Errors
///
/// Any I/O error from reading `path`. A file that is too large or holds
/// no RtsUapx is `Ok(None)`, not an error.
pub fn from_file(path: &Path) -> std::io::Result<Option<Driver>> {
    let len = std::fs::metadata(path)?.len();
    if len > MAX_FILE {
        return Ok(None);
    }
    Ok(extract(&std::fs::read(path)?))
}

/// The first RtsUapx found in the ASUS files under `program_files`, with
/// the file it came from.
pub fn find_in_armoury(program_files: &Path) -> Option<(PathBuf, Driver)> {
    armoury_files(program_files)
        .into_iter()
        .find_map(|p| from_file(&p).ok().flatten().map(|d| (p, d)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pe::test_image::build;

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn driver(name: &str, machine: u16) -> Vec<u8> {
        let mut body = b"code".to_vec();
        body.extend(utf16(&format!("{name} driver for Realtek Audio device")));
        build(machine, SUBSYSTEM_NATIVE, &body, 0x40, None)
    }

    #[test]
    fn takes_the_driver_out_of_a_dll() {
        let sys = driver("RtsUapx", MACHINE_X64);
        let mut dll = build(MACHINE_X64, 2, b"library", 0, None);
        dll.extend(driver("RtsUapx", 0xAA64)); // ARM64 build: skipped
        dll.extend(driver("RtsUpx", MACHINE_X64)); // older driver: skipped
        dll.extend_from_slice(&sys);
        let d = extract(&dll).unwrap();
        assert_eq!(d.bytes, sys);
        assert_eq!(d.sha256, sha256_hex(&sys));
        assert_eq!(d.version, None);
    }

    #[test]
    fn the_sys_file_itself_is_accepted() {
        let sys = driver("RtsUapx", MACHINE_X64);
        assert_eq!(extract(&sys).unwrap().bytes, sys);
    }

    #[test]
    fn nothing_without_the_driver() {
        assert!(extract(&driver("RtsUpx", MACHINE_X64)).is_none());
        assert!(extract(b"not a file").is_none());
    }

    #[test]
    fn known_builds_by_hash() {
        assert_eq!(
            known(&KNOWN[0].sha256.to_lowercase()).unwrap().version,
            "2.4.1.0"
        );
        assert!(known("00").is_none());
    }

    #[test]
    fn armoury_files_are_found_theta_first() {
        let root = std::env::temp_dir().join(format!("armorium-setup-{}", std::process::id()));
        let dir = root.join("ASUS").join("AacHeadSet");
        std::fs::create_dir_all(dir.join("lib")).unwrap();
        for name in [
            "R2Clib64.dll",
            "R2Clib64_ENE_AH73_71.dll",
            "other.dll",
            "lib/R2Clib64_ENE_GD.dll",
        ] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let names: Vec<String> = armoury_files(&root)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            names,
            [
                "R2Clib64_ENE_AH73_71.dll",
                "R2Clib64.dll",
                "R2Clib64_ENE_GD.dll"
            ]
        );
    }
}
