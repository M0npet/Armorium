//! Just enough of the PE (Windows executable) format to find a driver
//! stored inside a DLL and a binary resource inside an executable.
//!
//! Everything here works on byte slices and never trusts them: every read
//! is bounds-checked, so a damaged or hostile file gives `None`, never a
//! panic.

/// `IMAGE_FILE_MACHINE_AMD64`.
pub const MACHINE_X64: u16 = 0x8664;
/// `IMAGE_SUBSYSTEM_NATIVE`: kernel drivers.
pub const SUBSYSTEM_NATIVE: u16 = 1;

const DIR_RESOURCE: usize = 2;
const DIR_SECURITY: usize = 4;

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        d.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        d.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

/// A PE image found in a buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Image {
    /// Where the image starts in the buffer.
    pub offset: usize,
    /// How many bytes it takes: headers, every section and the signature.
    pub len: usize,
    /// `IMAGE_FILE_HEADER.Machine`.
    pub machine: u16,
    /// `IMAGE_OPTIONAL_HEADER.Subsystem`.
    pub subsystem: u16,
}

impl Image {
    /// The image's bytes in `data` (the buffer it was found in).
    pub fn bytes<'a>(&self, data: &'a [u8]) -> &'a [u8] {
        &data[self.offset..self.offset + self.len]
    }
}

/// Where the headers of the image at `data[0..]` are.
struct Headers {
    /// Offset of the optional header.
    opt: usize,
    /// Offset of the data directories.
    dirs: usize,
    /// How many data directories there are.
    dir_count: usize,
    /// Offset of the section table.
    sections: usize,
    section_count: usize,
}

fn headers(d: &[u8]) -> Option<Headers> {
    if d.get(0..2)? != b"MZ" {
        return None;
    }
    let pe = u32_at(d, 0x3C)? as usize;
    if pe > 0x1000 || d.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let section_count = u16_at(d, pe + 6)? as usize;
    let opt_size = u16_at(d, pe + 20)? as usize;
    let opt = pe + 24;
    let (dirs, count_at) = match u16_at(d, opt)? {
        0x10b => (opt + 96, opt + 92),
        0x20b => (opt + 112, opt + 108),
        _ => return None,
    };
    let dir_count = (u32_at(d, count_at)? as usize).min(16);
    if dirs + dir_count * 8 > opt + opt_size || section_count > 96 {
        return None;
    }
    Some(Headers {
        opt,
        dirs,
        dir_count,
        sections: opt + opt_size,
        section_count,
    })
}

fn dir(d: &[u8], h: &Headers, index: usize) -> Option<(u32, u32)> {
    if index >= h.dir_count {
        return None;
    }
    let at = h.dirs + index * 8;
    Some((u32_at(d, at)?, u32_at(d, at + 4)?))
}

/// The PE image that starts at `data[offset]`, if one does and all of it
/// fits in `data`.
pub fn parse(data: &[u8], offset: usize) -> Option<Image> {
    let d = data.get(offset..)?;
    let h = headers(d)?;
    let pe = u32_at(d, 0x3C)? as usize;
    let machine = u16_at(d, pe + 4)?;
    let subsystem = u16_at(d, h.opt + 68)?;
    let mut len = u32_at(d, h.opt + 60)? as usize; // SizeOfHeaders
    for i in 0..h.section_count {
        let s = h.sections + i * 40;
        let raw_size = u32_at(d, s + 16)? as usize;
        let raw_ptr = u32_at(d, s + 20)? as usize;
        if raw_size > 0 {
            len = len.max(raw_ptr.checked_add(raw_size)?);
        }
    }
    // The signature (certificate table) sits after the sections and its
    // "address" is a file offset, not an RVA.
    if let Some((at, size)) = dir(d, &h, DIR_SECURITY) {
        if at != 0 && size != 0 {
            len = len.max((at as usize).checked_add(size as usize)?);
        }
    }
    if len == 0 || len > d.len() {
        return None;
    }
    Some(Image {
        offset,
        len,
        machine,
        subsystem,
    })
}

/// Every complete PE image in `data`: the file itself (if it is one) and
/// any stored inside it.
pub fn find_all(data: &[u8]) -> Vec<Image> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(i) = data
        .get(at..)
        .and_then(|d| d.windows(2).position(|w| w == b"MZ"))
    {
        let offset = at + i;
        if let Some(image) = parse(data, offset) {
            found.push(image);
        }
        at = offset + 2;
    }
    found
}

/// File offset of `rva` in the image at `data[0..]`.
fn file_offset(d: &[u8], h: &Headers, rva: u32) -> Option<usize> {
    for i in 0..h.section_count {
        let s = h.sections + i * 40;
        let virt_size = u32_at(d, s + 8)?;
        let virt = u32_at(d, s + 12)?;
        let raw_size = u32_at(d, s + 16)?;
        let raw_ptr = u32_at(d, s + 20)?;
        let size = virt_size.max(raw_size);
        if rva >= virt && rva - virt < size {
            let delta = rva - virt;
            if delta >= raw_size {
                return None;
            }
            return Some(raw_ptr as usize + delta as usize);
        }
    }
    None
}

/// A key of a resource directory entry.
#[derive(Debug, PartialEq, Eq)]
enum Key {
    Id(u16),
    Name(String),
}

/// The entries `(key, value)` of the resource directory at `rsrc + at`.
/// `value` has the "is a subdirectory" bit at 31, like the file.
fn entries(d: &[u8], rsrc: usize, at: usize) -> Option<Vec<(Key, u32)>> {
    let base = rsrc.checked_add(at)?;
    let named = u16_at(d, base + 12)? as usize;
    let ids = u16_at(d, base + 14)? as usize;
    let mut out = Vec::with_capacity(named + ids);
    for i in 0..(named + ids).min(4096) {
        let e = base + 16 + i * 8;
        let name = u32_at(d, e)?;
        let value = u32_at(d, e + 4)?;
        let key = if name & 0x8000_0000 != 0 {
            let s = rsrc.checked_add((name & 0x7FFF_FFFF) as usize)?;
            let n = u16_at(d, s)? as usize;
            let units: Option<Vec<u16>> = (0..n).map(|k| u16_at(d, s + 2 + k * 2)).collect();
            Key::Name(String::from_utf16_lossy(&units?))
        } else {
            Key::Id(name as u16)
        };
        out.push((key, value));
    }
    Some(out)
}

/// The bytes of resource `kind` / `id` (first language) of the image at
/// `data[0..]`. `kind` is a named type such as `"BINARY"`.
pub fn resource<'a>(data: &'a [u8], kind: &str, id: u16) -> Option<&'a [u8]> {
    let h = headers(data)?;
    let (rva, _) = dir(data, &h, DIR_RESOURCE)?;
    let rsrc = file_offset(data, &h, rva)?;
    let sub = |v: u32| (v & 0x8000_0000 != 0).then_some((v & 0x7FFF_FFFF) as usize);

    let types = entries(data, rsrc, 0)?;
    let (_, t) = types
        .iter()
        .find(|(k, _)| matches!(k, Key::Name(n) if n.eq_ignore_ascii_case(kind)))?;
    let names = entries(data, rsrc, sub(*t)?)?;
    let (_, n) = names.iter().find(|(k, _)| *k == Key::Id(id))?;
    let langs = entries(data, rsrc, sub(*n)?)?;
    let (_, leaf) = langs.first()?;
    if sub(*leaf).is_some() {
        return None;
    }
    let entry = rsrc.checked_add(*leaf as usize)?;
    let data_rva = u32_at(data, entry)?;
    let size = u32_at(data, entry + 4)? as usize;
    let at = file_offset(data, &h, data_rva)?;
    data.get(at..at.checked_add(size)?)
}

/// Whether `data` holds `text` as UTF-16 (how Windows stores version
/// strings and device names).
pub fn contains_utf16(data: &[u8], text: &str) -> bool {
    let needle: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    !needle.is_empty() && data.windows(needle.len()).any(|w| w == needle.as_slice())
}

#[cfg(test)]
pub(crate) mod test_image {
    //! Builds small but well-formed PE images for the tests.

    fn put16(b: &mut [u8], at: usize, v: u16) {
        b[at..at + 2].copy_from_slice(&v.to_le_bytes());
    }

    fn put32(b: &mut [u8], at: usize, v: u32) {
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// A PE32+ image with one section (file offset 0x200, RVA 0x1000)
    /// holding `body`, a signature blob of `sig` bytes after it, and (if
    /// `resource` is set) a resource directory with one `kind`/`id` entry
    /// whose data is `resource`.
    pub fn build(
        machine: u16,
        subsystem: u16,
        body: &[u8],
        sig: usize,
        resource: Option<(&str, u16, &[u8])>,
    ) -> Vec<u8> {
        let mut section = body.to_vec();
        let mut rsrc_at = None;
        if let Some((kind, id, data)) = resource {
            // Pad, then: type dir (1 named) / name dir (1 id) / lang dir
            // (1 id) / data entry / type name / data.
            while section.len() % 8 != 0 {
                section.push(0);
            }
            let base = section.len();
            rsrc_at = Some(base);
            let name_utf16: Vec<u16> = kind.encode_utf16().collect();
            let mut r = vec![0u8; 0x60 + 2 + name_utf16.len() * 2];
            // type directory at 0x00: 1 named entry
            put16(&mut r, 12, 1);
            put32(&mut r, 16, 0x8000_0000 | 0x50); // name string at 0x50
            put32(&mut r, 20, 0x8000_0000 | 0x18); // subdir at 0x18
                                                   // name directory at 0x18: 1 id entry
            put16(&mut r, 0x18 + 14, 1);
            put32(&mut r, 0x18 + 16, u32::from(id));
            put32(&mut r, 0x18 + 20, 0x8000_0000 | 0x30);
            // language directory at 0x30: 1 id entry -> data entry at 0x48
            put16(&mut r, 0x30 + 14, 1);
            put32(&mut r, 0x30 + 16, 1033);
            put32(&mut r, 0x30 + 20, 0x48);
            // data entry at 0x48: rva, size (filled below)
            put16(&mut r, 0x50, name_utf16.len() as u16);
            for (i, u) in name_utf16.iter().enumerate() {
                put16(&mut r, 0x52 + i * 2, *u);
            }
            let data_off = base + r.len();
            let data_rva = 0x1000 + data_off as u32;
            put32(&mut r, 0x48, data_rva);
            put32(&mut r, 0x4C, data.len() as u32);
            section.extend_from_slice(&r);
            section.extend_from_slice(data);
        }
        while section.len() % 0x200 != 0 {
            section.push(0);
        }

        let mut b = vec![0u8; 0x200];
        b[0..2].copy_from_slice(b"MZ");
        put32(&mut b, 0x3C, 0x80);
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        put16(&mut b, 0x84, machine);
        put16(&mut b, 0x86, 1); // one section
        put16(&mut b, 0x94, 240); // SizeOfOptionalHeader (PE32+, 16 dirs)
        let opt = 0x98;
        put16(&mut b, opt, 0x20b);
        put32(&mut b, opt + 60, 0x200); // SizeOfHeaders
        put16(&mut b, opt + 68, subsystem);
        put32(&mut b, opt + 108, 16);
        if let Some(at) = rsrc_at {
            put32(&mut b, opt + 112 + 2 * 8, 0x1000 + at as u32);
            put32(&mut b, opt + 112 + 2 * 8 + 4, 0x60);
        }
        let sig_at = 0x200 + section.len();
        if sig > 0 {
            put32(&mut b, opt + 112 + 4 * 8, sig_at as u32);
            put32(&mut b, opt + 112 + 4 * 8 + 4, sig as u32);
        }
        let s = opt + 240;
        b[s..s + 5].copy_from_slice(b".text");
        put32(&mut b, s + 8, section.len() as u32);
        put32(&mut b, s + 12, 0x1000);
        put32(&mut b, s + 16, section.len() as u32);
        put32(&mut b, s + 20, 0x200);
        b.extend_from_slice(&section);
        b.resize(b.len() + sig, 0xA5);
        b
    }
}

#[cfg(test)]
mod tests {
    use super::test_image::build;
    use super::*;

    #[test]
    fn parses_size_including_signature() {
        let img = build(MACHINE_X64, SUBSYSTEM_NATIVE, b"code", 0x30, None);
        let i = parse(&img, 0).unwrap();
        assert_eq!(i.len, img.len());
        assert_eq!(i.machine, MACHINE_X64);
        assert_eq!(i.subsystem, SUBSYSTEM_NATIVE);
    }

    #[test]
    fn finds_images_inside_a_buffer() {
        let inner = build(MACHINE_X64, SUBSYSTEM_NATIVE, b"driver", 0x20, None);
        let mut outer = build(0x14c, 2, b"host", 0, None);
        outer.extend_from_slice(b"MZ junk MZ");
        let at = outer.len();
        outer.extend_from_slice(&inner);
        outer.extend_from_slice(b"tail");
        let found = find_all(&outer);
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].offset, at);
        assert_eq!(found[1].bytes(&outer), inner.as_slice());
    }

    #[test]
    fn cut_or_broken_images_are_ignored() {
        let img = build(MACHINE_X64, SUBSYSTEM_NATIVE, b"code", 0x30, None);
        assert!(parse(&img[..img.len() - 1], 0).is_none());
        assert!(parse(b"MZ", 0).is_none());
        assert!(parse(&[], 0).is_none());
        let mut bad = img.clone();
        bad[0x80] = b'X';
        assert!(parse(&bad, 0).is_none());
    }

    #[test]
    fn reads_a_named_resource() {
        let data: Vec<u8> = (0..=255u8).collect();
        let img = build(0x14c, 2, b"tool", 0, Some(("BINARY", 3018, &data)));
        assert_eq!(resource(&img, "BINARY", 3018), Some(data.as_slice()));
        assert_eq!(resource(&img, "binary", 3018), Some(data.as_slice()));
        assert_eq!(resource(&img, "BINARY", 3012), None);
        assert_eq!(resource(&img, "ICINI", 3018), None);
    }

    #[test]
    fn utf16_search() {
        let s: Vec<u8> = "xxRtsUapxyy"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert!(contains_utf16(&s, "RtsUapx"));
        assert!(!contains_utf16(&s, "RtsUpx"));
        assert!(!contains_utf16(b"RtsUapx", "RtsUapx"));
    }
}
