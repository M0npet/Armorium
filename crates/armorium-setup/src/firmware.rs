//! ROG Theta 7.1 firmware: the version the headset reports and ASUS's
//! official update packages.
//!
//! ASUS publishes the firmware as a small zip with its update tool
//! (`USB_Audio_FW_Update_Tool_ASUS.exe`, Realtek's tool for the ALC4020).
//! The firmware image is a resource inside the tool. Armorium accepts only
//! tools it knows by hash, takes the image out and checks its hash too, so
//! it can back up the flash, write the image and verify it with the same
//! tool. Nothing from ASUS is shipped with Armorium: the user points at
//! the package they downloaded.

use crate::pe;
use crate::sha256_hex;
use std::fmt;
use std::io::{Cursor, Read};

/// USB vendor and product of the ROG Theta 7.1.
pub const THETA: (u16, u16) = (0x0B05, 0x18A9);
/// File name of ASUS's update tool.
pub const TOOL_NAME: &str = "USB_Audio_FW_Update_Tool_ASUS.exe";
/// Size of the flash (and of every image): 64 KiB.
pub const IMAGE_LEN: usize = 0x10000;
/// The largest file looked into.
pub const MAX_FILE: u64 = 64 << 20;

/// An update tool Armorium knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownTool {
    /// SHA-256 of the tool, upper-case hex.
    pub sha256: &'static str,
    /// The `BINARY` resource that holds the Theta image.
    pub image_id: u16,
    /// SHA-256 of that image.
    pub image_sha256: &'static str,
    /// The firmware version it writes (the headset's bcdDevice).
    pub version: u16,
}

/// Known tools.
pub const TOOLS: &[KnownTool] = &[KnownTool {
    // Theta_v0034.zip from ASUS (tool 2.61.9600.23).
    sha256: "EDFCD4BA54B081C478620ACCD4566BBAEB24C93B5024729EA5278DB8634A5BB9",
    image_id: 3018,
    image_sha256: "4FFD103AA79CBC8E8C9DF6CDFADFE6832C1EC96B5DE3F0341CBDDD0573940C78",
    version: 0x0034,
}];

/// A checked update package.
#[derive(Clone, PartialEq, Eq)]
pub struct Package {
    /// The update tool.
    pub tool: Vec<u8>,
    /// The firmware image it carries.
    pub image: Vec<u8>,
    /// The version the image is.
    pub version: u16,
}

impl fmt::Debug for Package {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Package {{ version: {} }}", version_text(self.version))
    }
}

/// Why a file is not a package Armorium can use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageError {
    /// No update tool in it.
    NotAPackage,
    /// An update tool, but not a build Armorium knows (its SHA-256).
    UnknownTool(String),
    /// A known tool whose image is missing or not the expected one.
    Damaged,
    /// The zip file could not be read.
    Zip(String),
}

impl fmt::Display for PackageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAPackage => write!(f, "no ASUS update tool ({TOOL_NAME}) in this file"),
            Self::UnknownTool(sha) => write!(
                f,
                "this update tool is not a build Armorium knows (SHA-256 {}...)",
                &sha[..sha.len().min(16)]
            ),
            Self::Damaged => write!(
                f,
                "the firmware inside the update tool is not the expected one"
            ),
            Self::Zip(e) => write!(f, "the zip file could not be read: {e}"),
        }
    }
}

impl std::error::Error for PackageError {}

/// How a version is shown: four hex digits, like ASUS (`0034`).
pub fn version_text(version: u16) -> String {
    format!("{version:04X}")
}

/// The package from a known tool.
fn from_tool(tool: &[u8]) -> Result<Package, PackageError> {
    let sha = sha256_hex(tool);
    let known = TOOLS
        .iter()
        .find(|t| t.sha256 == sha)
        .ok_or(PackageError::UnknownTool(sha))?;
    let image = pe::resource(tool, "BINARY", known.image_id).ok_or(PackageError::Damaged)?;
    if image.len() != IMAGE_LEN || sha256_hex(image) != known.image_sha256 {
        return Err(PackageError::Damaged);
    }
    Ok(Package {
        tool: tool.to_vec(),
        image: image.to_vec(),
        version: known.version,
    })
}

/// Checks a file the user chose: ASUS's zip or the tool from it.
///
/// # Errors
///
/// [`PackageError::NotAPackage`] when the file is neither a zip nor the
/// tool, or the zip has no tool in it; [`PackageError::Zip`] when the zip
/// cannot be read; [`PackageError::UnknownTool`] for a tool build
/// Armorium does not know; [`PackageError::Damaged`] when the firmware
/// image inside the tool is missing or not the expected one.
pub fn open_package(bytes: &[u8]) -> Result<Package, PackageError> {
    if bytes.starts_with(b"MZ") {
        return from_tool(bytes);
    }
    if !bytes.starts_with(b"PK") {
        return Err(PackageError::NotAPackage);
    }
    let mut zip =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| PackageError::Zip(e.to_string()))?;
    let mut unknown = None;
    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|e| PackageError::Zip(e.to_string()))?;
        let name = entry.name().to_ascii_lowercase();
        if !entry.is_file() || !name.ends_with(".exe") || entry.size() > MAX_FILE {
            continue;
        }
        let mut tool = Vec::with_capacity(entry.size() as usize);
        entry
            .read_to_end(&mut tool)
            .map_err(|e| PackageError::Zip(e.to_string()))?;
        match from_tool(&tool) {
            Ok(p) => return Ok(p),
            Err(PackageError::UnknownTool(sha))
                if name.ends_with(&TOOL_NAME.to_ascii_lowercase()) =>
            {
                unknown = Some(PackageError::UnknownTool(sha));
            }
            Err(PackageError::Damaged) => return Err(PackageError::Damaged),
            Err(_) => {}
        }
    }
    Err(unknown.unwrap_or(PackageError::NotAPackage))
}

/// The firmware version from a Windows hardware ID of the Theta, like
/// `USB\VID_0B05&PID_18A9&REV_0034`.
pub fn rev_from_hardware_id(id: &str) -> Option<u16> {
    let id = id.to_ascii_uppercase();
    let want = format!("VID_{:04X}&PID_{:04X}&REV_", THETA.0, THETA.1);
    let at = id.find(&want)? + want.len();
    let digits = id.get(at..at + 4)?;
    u16::from_str_radix(digits, 16).ok()
}

/// The firmware version from Linux sysfs (`idVendor`, `idProduct`,
/// `bcdDevice` of a USB device), if it is the Theta.
pub fn rev_from_sysfs(vendor: &str, product: &str, bcd: &str) -> Option<u16> {
    let hex = |s: &str| u16::from_str_radix(s.trim(), 16).ok();
    (hex(vendor)? == THETA.0 && hex(product)? == THETA.1)
        .then(|| hex(bcd))
        .flatten()
}

/// Whether the update tool's output says the step passed (it prints
/// "Write fw pass!", "Verify fw pass!", "Dump SPI pass!").
pub fn tool_passed(output: &str) -> bool {
    let o = output.to_ascii_lowercase();
    o.contains(" pass!") && !o.contains("fail")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pe::test_image::build;
    use std::io::Write;

    #[test]
    fn versions_look_like_asus() {
        assert_eq!(version_text(0x34), "0034");
        assert_eq!(version_text(0x0044), "0044");
    }

    #[test]
    fn hardware_ids() {
        assert_eq!(
            rev_from_hardware_id(r"USB\VID_0B05&PID_18A9&REV_0034"),
            Some(0x34)
        );
        assert_eq!(
            rev_from_hardware_id(r"usb\vid_0b05&pid_18a9&rev_0044&mi_00"),
            Some(0x44)
        );
        assert_eq!(rev_from_hardware_id(r"USB\VID_0B05&PID_18A9"), None);
        assert_eq!(
            rev_from_hardware_id(r"USB\VID_1532&PID_0099&REV_0200"),
            None
        );
    }

    #[test]
    fn sysfs() {
        assert_eq!(rev_from_sysfs("0b05\n", "18a9\n", "0034\n"), Some(0x34));
        assert_eq!(rev_from_sysfs("1532", "18a9", "0034"), None);
    }

    #[test]
    fn tool_output() {
        assert!(tool_passed("Begin to Write fw!\r\nWrite fw pass!\r\n"));
        assert!(tool_passed("Begin to Verify fw!\nVerify fw pass!"));
        assert!(!tool_passed("Begin to Write fw!\nWrite fw fail!"));
        assert!(!tool_passed(""));
    }

    #[test]
    fn unknown_tools_and_other_files_are_refused() {
        let tool = build(0x14c, 2, b"tool", 0, Some(("BINARY", 3018, &[0u8; 16])));
        assert!(matches!(
            open_package(&tool),
            Err(PackageError::UnknownTool(_))
        ));
        assert_eq!(open_package(b"hello"), Err(PackageError::NotAPackage));
        assert!(matches!(
            open_package(b"PK\x03\x04broken"),
            Err(PackageError::Zip(_))
        ));
    }

    #[test]
    fn a_zip_without_the_tool_is_not_a_package() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("Theta_v0034/readme.txt", o).unwrap();
            z.write_all(b"hi").unwrap();
            z.start_file("Theta_v0034/Theta_FwUpdate.exe", o).unwrap();
            z.write_all(&build(0x14c, 2, b"launcher", 0, None)).unwrap();
            z.finish().unwrap();
        }
        assert_eq!(open_package(buf.get_ref()), Err(PackageError::NotAPackage));
    }

    #[test]
    fn an_unknown_tool_in_a_zip_is_named() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            z.start_file(format!("Theta_v0099/{TOOL_NAME}"), o).unwrap();
            z.write_all(&build(0x14c, 2, b"newer tool", 0, None))
                .unwrap();
            z.finish().unwrap();
        }
        assert!(matches!(
            open_package(buf.get_ref()),
            Err(PackageError::UnknownTool(_))
        ));
    }
}
