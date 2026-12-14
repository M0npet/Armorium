//! Tells the app when the PC goes away and comes back: the screen turns
//! off or on, the session is locked or unlocked, the PC sleeps or wakes.
//! The window turns the lighting off and on from these (Settings >
//! Lighting).
//!
//! Windows: a hidden window on its own thread receives the notifications
//! (`WM_POWERBROADCAST` with `GUID_CONSOLE_DISPLAY_STATE`, and
//! `WM_WTSSESSION_CHANGE`). Elsewhere nothing is reported yet.

/// Something that changes whether anyone can see the lighting.
// Only Windows reports events so far.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The screen turned off.
    ScreenOff,
    /// The screen turned on (or was dimmed).
    ScreenOn,
    /// The session was locked.
    Locked,
    /// The session was unlocked.
    Unlocked,
    /// The PC is going to sleep.
    Sleep,
    /// The PC woke up.
    Wake,
}

/// Starts watching; `report` is called from a background thread.
#[cfg(windows)]
pub fn watch(report: impl Fn(Event) + Send + 'static) {
    std::thread::Builder::new()
        .name("armorium-power".into())
        .spawn(move || windows::run(Box::new(report)))
        .expect("power thread starts");
}

/// Nothing to watch on this OS yet.
#[cfg(not(windows))]
pub fn watch(_report: impl Fn(Event) + Send + 'static) {}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use super::Event;
    use std::cell::RefCell;
    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Power::{
        RegisterPowerSettingNotification, POWERBROADCAST_SETTING,
    };
    use windows_sys::Win32::System::RemoteDesktop::{
        WTSRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
    };
    use windows_sys::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW,
        TranslateMessage, DEVICE_NOTIFY_WINDOW_HANDLE, MSG, PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND,
        PBT_POWERSETTINGCHANGE, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE, WNDCLASSW,
        WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
    };

    type Report = Box<dyn Fn(Event)>;

    thread_local! {
        /// The callback for this thread's window procedure.
        static REPORT: RefCell<Option<Report>> = const { RefCell::new(None) };
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// windows-sys GUIDs don't implement `==`.
    fn same(a: &GUID, b: &GUID) -> bool {
        (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
    }

    fn send(e: Event) {
        REPORT.with(|r| {
            if let Some(f) = r.borrow().as_ref() {
                f(e);
            }
        });
    }

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_POWERBROADCAST => {
                match wp as u32 {
                    PBT_APMSUSPEND => send(Event::Sleep),
                    PBT_APMRESUMEAUTOMATIC => send(Event::Wake),
                    PBT_POWERSETTINGCHANGE if lp != 0 => {
                        // SAFETY: for PBT_POWERSETTINGCHANGE, lParam points to
                        // a POWERBROADCAST_SETTING with DataLength bytes of data.
                        let s = unsafe { &*(lp as *const POWERBROADCAST_SETTING) };
                        if same(&s.PowerSetting, &GUID_CONSOLE_DISPLAY_STATE) && s.DataLength >= 1 {
                            // 0 off, 1 on, 2 dimmed.
                            send(if s.Data[0] == 0 {
                                Event::ScreenOff
                            } else {
                                Event::ScreenOn
                            });
                        }
                    }
                    _ => {}
                }
                1
            }
            WM_WTSSESSION_CHANGE => {
                match wp as u32 {
                    WTS_SESSION_LOCK => send(Event::Locked),
                    WTS_SESSION_UNLOCK => send(Event::Unlocked),
                    _ => {}
                }
                0
            }
            // SAFETY: default handling of every other message.
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }

    pub fn run(report: Box<dyn Fn(Event) + Send>) {
        REPORT.with(|r| *r.borrow_mut() = Some(report));
        let class = wide("ArmoriumPowerWatch");
        // SAFETY: plain Win32 calls with valid, NUL-terminated strings that
        // outlive them; the window lives as long as this thread.
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            if RegisterClassW(&wc) == 0 {
                return;
            }
            // A hidden top-level window: sleep/wake are broadcast only to
            // top-level windows, so not a message-only one.
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return;
            }
            // Either may fail (e.g. no session service); the rest still works.
            RegisterPowerSettingNotification(
                hwnd,
                &GUID_CONSOLE_DISPLAY_STATE,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            );
            WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
