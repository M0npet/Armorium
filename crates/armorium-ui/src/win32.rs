//! Windows-only parts of the window: moving and resizing it the system's
//! way, and the Acrylic / Mica backdrop.
//!
//! The window has no system frame. Instead of starting a move ourselves
//! when the title bar is pressed, the window answers Windows' question
//! "what is at this point?" (`WM_NCHITTEST`): "caption" over title bars,
//! "left edge" and so on at the borders. Windows then moves, resizes,
//! snaps and maximises the window exactly as it does any other.

// Win32 calls; every unsafe block says why it is sound.
#![allow(unsafe_code)]

use std::cell::RefCell;

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::ScreenToClient,
    UI::{
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::{
            GetClientRect, IsZoomed, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT,
            HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, WM_NCHITTEST,
        },
    },
};
use winit::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};

use crate::{geom::Rect, window::Backdrop};

/// How near the window's edge the mouse resizes it, in units.
const EDGE: f32 = 6.0;

/// Our subclass of the window procedure.
const SUBCLASS_ID: usize = 0x4152_4D55; // "ARMU"

/// Where the title bars and the controls were in the last frame (in
/// units). The window procedure runs on the UI thread, so a thread-local
/// is enough.
#[derive(Default)]
struct Areas {
    /// Pixels per unit; 0 before the first frame.
    scale: f32,
    captions: Vec<Rect>,
    controls: Vec<Rect>,
}

thread_local! {
    static AREAS: RefCell<Areas> = RefCell::new(Areas::default());
}

fn hwnd(window: &Window) -> Option<HWND> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    }
}

/// Hooks our hit test into the window's procedure.
pub(crate) fn install(window: &Window) {
    let Some(hwnd) = hwnd(window) else { return };
    // SAFETY: `hwnd` is our live window on this thread; `proc` matches
    // SUBCLASSPROC and needs no reference data.
    unsafe {
        SetWindowSubclass(hwnd, Some(proc), SUBCLASS_ID, 0);
    }
}

/// The areas of the frame just drawn.
pub(crate) fn publish(scale: f32, captions: &[Rect], controls: impl Iterator<Item = Rect>) {
    AREAS.with(|a| {
        let mut a = a.borrow_mut();
        a.scale = scale;
        a.captions.clear();
        a.captions.extend_from_slice(captions);
        a.controls.clear();
        a.controls.extend(controls);
    });
}

/// What is at the pixel `(x, y)` in a `w` x `h` pixel window, as a `HT*`
/// code.
fn hit(x: f32, y: f32, w: f32, h: f32, maximized: bool) -> u32 {
    // The areas are in units.
    let scale = AREAS.with(|a| a.borrow().scale);
    let k = if scale > 0.0 { scale } else { 1.0 };
    let (x, y, w, h) = (x / k, y / k, w / k, h / k);
    if !maximized {
        let (l, r) = (x < EDGE, x >= w - EDGE);
        let (t, b) = (y < EDGE, y >= h - EDGE);
        match (l, r, t, b) {
            (true, _, true, _) => return HTTOPLEFT,
            (_, true, true, _) => return HTTOPRIGHT,
            (true, _, _, true) => return HTBOTTOMLEFT,
            (_, true, _, true) => return HTBOTTOMRIGHT,
            (true, ..) => return HTLEFT,
            (_, true, ..) => return HTRIGHT,
            (_, _, true, _) => return HTTOP,
            (_, _, _, true) => return HTBOTTOM,
            _ => {}
        }
    }
    AREAS.with(|a| {
        let a = a.borrow();
        if a.controls.iter().any(|r| r.contains(x, y)) {
            HTCLIENT
        } else if a.captions.iter().any(|r| r.contains(x, y)) {
            HTCAPTION
        } else {
            HTCLIENT
        }
    })
}

unsafe extern "system" fn proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_NCHITTEST {
        // Screen coordinates, signed 16-bit each (other monitors can be
        // to the left of or above the main one).
        let mut pt = POINT {
            x: i32::from((lparam & 0xFFFF) as u16 as i16),
            y: i32::from(((lparam >> 16) & 0xFFFF) as u16 as i16),
        };
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `hwnd` is the window this procedure belongs to; the
        // pointers are to locals.
        let ok = unsafe { ScreenToClient(hwnd, &mut pt) != 0 && GetClientRect(hwnd, &mut rc) != 0 };
        if ok {
            // SAFETY: as above.
            let maximized = unsafe { IsZoomed(hwnd) != 0 };
            let code = hit(
                pt.x as f32,
                pt.y as f32,
                rc.right as f32,
                rc.bottom as f32,
                maximized,
            );
            return code as LRESULT;
        }
    }
    // SAFETY: passes the message on unchanged, as a subclass must.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Puts the backdrop behind the window; false when Windows can't (Mica
/// before Windows 11, Acrylic before 10 v1809): the window stays solid.
pub(crate) fn backdrop(window: &Window, b: Backdrop) -> bool {
    // Only one backdrop at a time; clearing one that isn't set is fine.
    let _ = window_vibrancy::clear_acrylic(window);
    let _ = window_vibrancy::clear_mica(window);
    match b {
        Backdrop::Solid => false,
        // Graphite tint over the blur, matching the plates (as the Slint
        // window does).
        Backdrop::Acrylic => {
            window_vibrancy::apply_acrylic(window, Some((27, 29, 34, 150))).is_ok()
        }
        Backdrop::Mica => window_vibrancy::apply_mica(window, Some(true)).is_ok(),
    }
}
