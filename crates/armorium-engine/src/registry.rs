//! A small safe wrapper over the Win32 registry calls this crate needs,
//! always under `HKEY_LOCAL_MACHINE`.

use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegEnumKeyExW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE,
    KEY_WOW64_64KEY, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
};

/// UTF-16, zero-terminated.
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn check(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

/// An open key; closed on drop.
pub struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the handle came from RegOpenKeyExW / RegCreateKeyExW.
        unsafe { RegCloseKey(self.0) };
    }
}

/// Opens `HKLM\<path>` for reading, or for reading and changing its values.
///
/// Writing asks only for `KEY_SET_VALUE` (setting and deleting values), not
/// `KEY_WRITE`: Windows gives Administrators exactly that on an endpoint's
/// `FxProperties` key, and `KEY_WRITE` also asks to create subkeys, which
/// is refused there ("Access is denied").
///
/// # Errors
///
/// The OS error, for example [`ErrorKind::NotFound`](io::ErrorKind::NotFound)
/// for a missing key or
/// [`ErrorKind::PermissionDenied`](io::ErrorKind::PermissionDenied) for
/// writing without Administrator.
pub fn open(path: &str, write: bool) -> io::Result<Key> {
    let access = KEY_READ | KEY_WOW64_64KEY | if write { KEY_SET_VALUE } else { 0 };
    let mut h: HKEY = null_mut();
    // SAFETY: valid zero-terminated path and out pointer.
    check(unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, w(path).as_ptr(), 0, access, &mut h) })?;
    Ok(Key(h))
}

/// Opens `HKLM\<path>` for writing, creating it if needed.
///
/// # Errors
///
/// The OS error, for example
/// [`ErrorKind::PermissionDenied`](io::ErrorKind::PermissionDenied)
/// without Administrator.
pub fn create(path: &str) -> io::Result<Key> {
    let mut h: HKEY = null_mut();
    // SAFETY: valid zero-terminated path and out pointer.
    check(unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            w(path).as_ptr(),
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_READ | KEY_WRITE | KEY_WOW64_64KEY,
            null(),
            &mut h,
            null_mut(),
        )
    })?;
    Ok(Key(h))
}

/// Deletes `HKLM\<path>` with everything below it; fine if it's missing.
///
/// # Errors
///
/// The OS error for anything but a missing key.
pub fn delete_tree(path: &str) -> io::Result<()> {
    // SAFETY: valid zero-terminated path.
    let code = unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, w(path).as_ptr()) };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    check(code)
}

impl Key {
    /// Names of the subkeys.
    pub fn subkeys(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut buf = [0u16; 256];
        for i in 0.. {
            let mut len = buf.len() as u32;
            // SAFETY: `buf` holds `len` characters.
            let code = unsafe {
                RegEnumKeyExW(
                    self.0,
                    i,
                    buf.as_mut_ptr(),
                    &mut len,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            if code != ERROR_SUCCESS {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        out
    }

    /// A value's type and raw bytes; `None` when it doesn't exist.
    pub fn get(&self, name: &str) -> Option<(u32, Vec<u8>)> {
        let name = w(name);
        let (mut ty, mut len) = (0u32, 0u32);
        // SAFETY: size query with a null buffer.
        let code = unsafe {
            RegQueryValueExW(self.0, name.as_ptr(), null(), &mut ty, null_mut(), &mut len)
        };
        if code != ERROR_SUCCESS {
            return None;
        }
        let mut data = vec![0u8; len as usize];
        // SAFETY: `data` holds `len` bytes.
        let code = unsafe {
            RegQueryValueExW(
                self.0,
                name.as_ptr(),
                null(),
                &mut ty,
                data.as_mut_ptr(),
                &mut len,
            )
        };
        (code == ERROR_SUCCESS).then(|| {
            data.truncate(len as usize);
            (ty, data)
        })
    }

    /// A string value (any type is read as UTF-16 text, cut at the first
    /// zero).
    pub fn get_string(&self, name: &str) -> Option<String> {
        let (_, data) = self.get(name)?;
        let units: Vec<u16> = data
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&c| c != 0)
            .collect();
        Some(String::from_utf16_lossy(&units))
    }

    /// A DWORD value.
    pub fn get_dword(&self, name: &str) -> Option<u32> {
        match self.get(name)? {
            (ty, d) if ty == REG_DWORD && d.len() >= 4 => {
                Some(u32::from_le_bytes([d[0], d[1], d[2], d[3]]))
            }
            _ => None,
        }
    }

    /// Sets a value from raw bytes.
    ///
    /// # Errors
    ///
    /// The OS error, for example when the key was opened read-only.
    pub fn set_raw(&self, name: &str, ty: u32, data: &[u8]) -> io::Result<()> {
        // SAFETY: `data` is valid for its length.
        check(unsafe {
            RegSetValueExW(
                self.0,
                w(name).as_ptr(),
                0,
                ty,
                data.as_ptr(),
                data.len() as u32,
            )
        })
    }

    /// Sets a `REG_SZ` value.
    ///
    /// # Errors
    ///
    /// As [`set_raw`](Self::set_raw).
    pub fn set_string(&self, name: &str, value: &str) -> io::Result<()> {
        let bytes: Vec<u8> = w(value).iter().flat_map(|c| c.to_le_bytes()).collect();
        self.set_raw(name, REG_SZ, &bytes)
    }

    /// Sets a `REG_DWORD` value.
    ///
    /// # Errors
    ///
    /// As [`set_raw`](Self::set_raw).
    pub fn set_dword(&self, name: &str, value: u32) -> io::Result<()> {
        self.set_raw(name, REG_DWORD, &value.to_le_bytes())
    }

    /// Deletes a value; fine if it's missing.
    ///
    /// # Errors
    ///
    /// The OS error for anything but a missing value.
    pub fn delete_value(&self, name: &str) -> io::Result<()> {
        // SAFETY: valid zero-terminated name.
        let code = unsafe { RegDeleteValueW(self.0, w(name).as_ptr()) };
        if code == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        check(code)
    }
}
