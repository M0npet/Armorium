//! The app packed at the end of the installer exe: a zip archive with the
//! program files and [`VERSION_FILE`]. The exe in front of it (the "stub")
//! is the installer itself; zip readers find an archive at the end of a
//! file, so nothing else is needed.

// Shared by both binaries, each using its part: the installer extracts
// (on Windows), armorium-pack packs.
#![allow(dead_code)]

use std::fs::File;
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// File in the archive with the version of the packed app.
pub const VERSION_FILE: &str = "armorium-version.txt";
/// The one file every package must have.
pub const REQUIRED: &str = "armorium-gui.exe";

/// The packed app.
pub struct Payload {
    archive: ZipArchive<Window<File>>,
    start: u64,
    /// Version of the packed app (`0.2.0`).
    pub version: String,
}

fn bad(what: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.into())
}

/// A file name in the archive that is safe to write: a plain name, no
/// folders.
fn plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', ':'])
}

impl Payload {
    /// The app packed at the end of `exe`, or `None` when there is none
    /// (the bare installer, or the uninstaller).
    pub fn open(exe: &Path) -> io::Result<Option<Self>> {
        let mut file = File::open(exe)?;
        let Some(start) = zip_start(&mut file)? else {
            return Ok(None);
        };
        let Ok(mut archive) = ZipArchive::new(Window::new(file, start)?) else {
            return Ok(None);
        };
        let mut version = String::new();
        match archive.by_name(VERSION_FILE) {
            Ok(mut f) => {
                f.read_to_string(&mut version)?;
            }
            Err(_) => return Ok(None),
        }
        let version = version.trim().to_string();
        if archive.by_name(REQUIRED).is_err() {
            return Err(bad(format!("the package has no {REQUIRED}")));
        }
        Ok(Some(Self {
            archive,
            start,
            version,
        }))
    }

    /// Size of the installer in front of the archive.
    pub fn stub_len(&self) -> u64 {
        self.start
    }

    /// Unpacked size of the program files, in bytes.
    pub fn size(&mut self) -> u64 {
        (0..self.archive.len())
            .filter_map(|i| self.archive.by_index(i).ok().map(|f| f.size()))
            .sum()
    }

    /// Writes the program files into `dir` (created if needed). A file
    /// that is in use (Windows doesn't let it be replaced) is first moved
    /// aside as `<name>.old-<n>`; those paths are returned so they can be
    /// deleted later.
    pub fn extract(&mut self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        std::fs::create_dir_all(dir)?;
        let mut aside = Vec::new();
        for i in 0..self.archive.len() {
            let mut f = self.archive.by_index(i).map_err(|e| bad(e.to_string()))?;
            let name = f.name().to_string();
            if name == VERSION_FILE || f.is_dir() {
                continue;
            }
            if !plain_name(&name) {
                return Err(bad(format!("unsafe file name in the package: {name}")));
            }
            let dest = dir.join(&name);
            let new = dir.join(format!("{name}.new"));
            {
                let mut out = File::create(&new)?;
                io::copy(&mut f, &mut out)?;
                out.sync_all()?;
            }
            if let Some(old) = replace(&new, &dest)? {
                aside.push(old);
            }
        }
        Ok(aside)
    }
}

/// Puts `new` in place of `dest`. Returns where the old `dest` went when it
/// couldn't be deleted (in use).
fn replace(new: &Path, dest: &Path) -> io::Result<Option<PathBuf>> {
    let mut aside = None;
    if dest.exists() && std::fs::remove_file(dest).is_err() {
        let name = dest
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let old = (1..1000)
            .map(|n| dest.with_file_name(format!("{name}.old-{n}")))
            .find(|p| !p.exists())
            .ok_or_else(|| bad("too many old copies"))?;
        std::fs::rename(dest, &old)?;
        aside = Some(old);
    }
    std::fs::rename(new, dest)?;
    Ok(aside)
}

/// Leftovers of earlier updates in `dir` (`*.old-<n>`, `*.new`).
pub fn leftovers(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            n.ends_with(".new")
                || n.rsplit_once(".old-")
                    .is_some_and(|(_, k)| k.parse::<u32>().is_ok())
        })
        .collect()
}

/// The installer in front of any packed app: the whole `exe` when nothing
/// is packed.
pub fn stub(exe: &Path) -> io::Result<Vec<u8>> {
    let len = Payload::open(exe)?.map(|p| p.stub_len());
    let mut bytes = std::fs::read(exe)?;
    if let Some(len) = len {
        bytes.truncate(len as usize);
    }
    Ok(bytes)
}

/// Where the zip archive at the end of `f` starts, from its end record.
/// (The zip crate can find an archive behind other data too, but the
/// installer's own code contains zip signatures that confuse that search.)
fn zip_start(f: &mut File) -> io::Result<Option<u64>> {
    const EOCD: &[u8] = b"PK\x05\x06";
    let len = f.seek(SeekFrom::End(0))?;
    let tail_len = len.min(22 + 0xFFFF);
    f.seek(SeekFrom::Start(len - tail_len))?;
    let mut tail = vec![0; tail_len as usize];
    f.read_exact(&mut tail)?;
    // The last end record whose comment reaches exactly to the end.
    let found = (0..tail.len().saturating_sub(21)).rev().find(|&i| {
        tail[i..i + 4] == *EOCD
            && i + 22 + usize::from(u16::from_le_bytes([tail[i + 20], tail[i + 21]])) == tail.len()
    });
    let Some(i) = found else {
        return Ok(None);
    };
    let u32_at = |k: usize| {
        u64::from(u32::from_le_bytes([
            tail[k],
            tail[k + 1],
            tail[k + 2],
            tail[k + 3],
        ]))
    };
    let (cd_size, cd_offset) = (u32_at(i + 12), u32_at(i + 16));
    let eocd = len - tail_len + i as u64;
    Ok(eocd.checked_sub(cd_size + cd_offset))
}

/// A file seen from `start` on: the zip archive alone.
pub struct Window<R> {
    inner: R,
    start: u64,
}

impl<R: Seek> Window<R> {
    fn new(mut inner: R, start: u64) -> io::Result<Self> {
        inner.seek(SeekFrom::Start(start))?;
        Ok(Self { inner, start })
    }
}

impl<R: Read> Read for Window<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf)
    }
}

impl<R: Seek> Seek for Window<R> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let pos = match pos {
            SeekFrom::Start(n) => SeekFrom::Start(self.start + n),
            other => other,
        };
        let abs = self.inner.seek(pos)?;
        abs.checked_sub(self.start)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before the archive"))
    }
}

/// Builds an installer: the stub of `installer` followed by `files` packed
/// together with `version`. Files must be named plainly (no folders).
pub fn pack(installer: &Path, files: &[PathBuf], version: &str, out: &Path) -> io::Result<()> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(9));
    let mut has_required = false;
    for path in files {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !plain_name(&name) || name == VERSION_FILE {
            return Err(bad(format!("can't pack {}", path.display())));
        }
        has_required |= name == REQUIRED;
        zip.start_file(name, opts).map_err(|e| bad(e.to_string()))?;
        zip.write_all(&std::fs::read(path)?)?;
    }
    if !has_required {
        return Err(bad(format!("{REQUIRED} must be packed")));
    }
    zip.start_file(VERSION_FILE, opts)
        .map_err(|e| bad(e.to_string()))?;
    zip.write_all(version.as_bytes())?;
    let archive = zip.finish().map_err(|e| bad(e.to_string()))?.into_inner();
    let mut bytes = stub(installer)?;
    bytes.extend_from_slice(&archive);
    let tmp = out.with_extension("tmp");
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("armorium-installer-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A fake installer exe and two program files.
    fn fixture(d: &Path) -> (PathBuf, Vec<PathBuf>) {
        let stub = d.join("stub.exe");
        std::fs::write(&stub, b"MZ fake installer \x00\x01\x02 PK not a zip").unwrap();
        let gui = d.join(REQUIRED);
        std::fs::write(&gui, vec![7u8; 5000]).unwrap();
        let dll = d.join("armorium_apo.dll");
        std::fs::write(&dll, b"dll").unwrap();
        (stub, vec![gui, dll])
    }

    #[test]
    fn packs_opens_and_extracts() {
        let d = dir("pack");
        let (stub_exe, files) = fixture(&d);
        let out = d.join("setup.exe");
        pack(&stub_exe, &files, "1.2.3", &out).unwrap();
        let mut p = Payload::open(&out).unwrap().expect("packed");
        assert_eq!(p.version, "1.2.3");
        assert_eq!(p.stub_len(), std::fs::metadata(&stub_exe).unwrap().len());
        assert_eq!(p.size(), 5000 + 3 + 5);
        let target = d.join("Armorium");
        assert!(p.extract(&target).unwrap().is_empty());
        assert_eq!(
            std::fs::read(target.join(REQUIRED)).unwrap(),
            vec![7u8; 5000]
        );
        assert_eq!(
            std::fs::read(target.join("armorium_apo.dll")).unwrap(),
            b"dll"
        );
        assert!(!target.join(VERSION_FILE).exists());
        // Extracting again replaces the files.
        std::fs::write(target.join("armorium_apo.dll"), b"old").unwrap();
        p.extract(&target).unwrap();
        assert_eq!(
            std::fs::read(target.join("armorium_apo.dll")).unwrap(),
            b"dll"
        );
        assert!(leftovers(&target).is_empty());
        // The stub of a packed installer is the bare installer.
        assert_eq!(stub(&out).unwrap(), std::fs::read(&stub_exe).unwrap());
        // Packing from a packed installer doesn't nest packages.
        let again = d.join("setup2.exe");
        pack(&out, &files, "1.2.4", &again).unwrap();
        assert_eq!(Payload::open(&again).unwrap().unwrap().version, "1.2.4");
        assert_eq!(stub(&again).unwrap(), std::fs::read(&stub_exe).unwrap());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn zip_signatures_in_the_installer_dont_confuse_it() {
        let d = dir("sig");
        let (stub_exe, files) = fixture(&d);
        // Like the real exe, which contains the zip crate's own constants.
        let mut fake = b"MZ".to_vec();
        for sig in [
            &b"PK\x05\x06"[..],
            b"PK\x06\x06",
            b"PK\x06\x07",
            b"PK\x01\x02",
        ] {
            fake.extend_from_slice(sig);
            fake.extend_from_slice(&[0xFF; 40]);
        }
        std::fs::write(&stub_exe, &fake).unwrap();
        let out = d.join("setup.exe");
        pack(&stub_exe, &files, "2.0.0", &out).unwrap();
        let p = Payload::open(&out).unwrap().expect("packed");
        assert_eq!(
            (p.version.as_str(), p.stub_len()),
            ("2.0.0", fake.len() as u64)
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn bare_installer_has_no_payload() {
        let d = dir("bare");
        let (stub_exe, _) = fixture(&d);
        assert!(Payload::open(&stub_exe).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn refuses_packages_without_the_app() {
        let d = dir("noapp");
        let (stub_exe, files) = fixture(&d);
        let err = pack(&stub_exe, &files[1..], "1.0.0", &d.join("x.exe")).unwrap_err();
        assert!(err.to_string().contains(REQUIRED));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn names_with_folders_are_unsafe() {
        assert!(plain_name("armorium.exe"));
        for n in ["", "..", "a/b", r"..\x.dll", "C:x"] {
            assert!(!plain_name(n), "{n}");
        }
    }

    #[test]
    fn finds_leftovers() {
        let d = dir("left");
        for n in ["a.exe.old-1", "b.dll.new", "keep.exe", "x.old-abc"] {
            std::fs::write(d.join(n), b"").unwrap();
        }
        let mut found: Vec<_> = leftovers(&d)
            .into_iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        found.sort();
        assert_eq!(found, ["a.exe.old-1", "b.dll.new"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
