//! Plain text on the system clipboard. Windows only for now: winit has no
//! clipboard, and on Linux it needs a connection of its own to X11 or
//! Wayland. Elsewhere [`get`] gives nothing and [`set`] does nothing.

/// The text on the clipboard, if there is any.
pub fn get() -> Option<String> {
    imp::get()
}

/// Puts `text` on the clipboard; false when it couldn't.
pub fn set(text: &str) -> bool {
    imp::set(text)
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use std::ptr::null_mut;

    use windows_sys::Win32::{
        Foundation::GlobalFree,
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
            },
            Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
        },
    };

    /// `CF_UNICODETEXT`: UTF-16, ending in a zero.
    const UNICODE_TEXT: u32 = 13;

    /// The clipboard, open until dropped.
    struct Open;

    impl Open {
        fn new() -> Option<Self> {
            // SAFETY: no pointers; another program holding the clipboard
            // makes it fail, and we then give up.
            (unsafe { OpenClipboard(null_mut()) } != 0).then_some(Self)
        }
    }

    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: we opened it.
            unsafe { CloseClipboard() };
        }
    }

    pub fn get() -> Option<String> {
        let _open = Open::new()?;
        // SAFETY: the clipboard is open; the handle stays the clipboard's
        // and is only read between lock and unlock.
        unsafe {
            let handle = GetClipboardData(UNICODE_TEXT);
            if handle.is_null() {
                return None;
            }
            let p = GlobalLock(handle).cast::<u16>();
            if p.is_null() {
                return None;
            }
            let mut len = 0;
            while *p.add(len) != 0 {
                len += 1;
            }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            GlobalUnlock(handle);
            Some(text)
        }
    }

    pub fn set(text: &str) -> bool {
        let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
        let Some(_open) = Open::new() else {
            return false;
        };
        // SAFETY: the block is as big as `wide`, written between lock and
        // unlock; the clipboard owns it once SetClipboardData took it, and
        // we free it only when it didn't.
        unsafe {
            if EmptyClipboard() == 0 {
                return false;
            }
            let mem = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
            if mem.is_null() {
                return false;
            }
            let p = GlobalLock(mem).cast::<u16>();
            if p.is_null() {
                GlobalFree(mem);
                return false;
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
            GlobalUnlock(mem);
            if SetClipboardData(UNICODE_TEXT, mem).is_null() {
                GlobalFree(mem);
                return false;
            }
        }
        true
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn get() -> Option<String> {
        None
    }

    pub fn set(_text: &str) -> bool {
        false
    }
}
