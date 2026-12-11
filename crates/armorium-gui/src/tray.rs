//! The notification-area (tray) icon, its menu and the global hotkeys.
//!
//! Windows: a hidden window on its own thread owns the icon and receives
//! its clicks, the hotkeys (`RegisterHotKey`) and "show yourself" from a
//! second Armorium that was started while this one runs. Linux: see
//! `tray_linux.rs` (StatusNotifierItem, the GlobalShortcuts portal or an
//! X11 key grab, notifications, a unix socket). Everything the user asks
//! for goes to the window as an [`Event`]; the window keeps the menu's
//! contents up to date in [`Shared`]. Elsewhere (macOS) there is no tray
//! yet: [`spawn`] returns `None` and the window behaves as before.

use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(target_os = "linux")]
#[path = "tray_linux.rs"]
mod linux;

/// What the tray asks the window to do.
// Only Windows reports events so far.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Show the window (icon clicked, "Open", or a second Armorium).
    Show,
    /// Close Armorium.
    Exit,
    /// Load profile `n` of the selected device.
    Profile(usize),
    /// Mute or unmute the device's microphone (from the menu).
    MuteMic,
    /// The same from its hotkey: say what happened even if the window is
    /// hidden.
    HotkeyMuteMic,
    /// Load the next profile (hotkey).
    HotkeyNextProfile,
    /// A hotkey couldn't be registered: another program has it.
    HotkeyTaken(String),
    /// This desktop gives no hotkeys (and why). Linux only: Windows
    /// always has them.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    HotkeysUnavailable(String),
}

/// Sends an [`Event`] to the window, from any thread.
pub type Report = Arc<dyn Fn(Event) + Send + Sync>;

/// The hotkeys on Linux: id, virtual key, how it is written (Ctrl+Alt+…;
/// on Wayland the desktop lets the user change them). Windows uses the
/// user's own keys ([`crate::hotkey`]).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub const HOTKEYS: [(i32, u32, &str); 2] = [
    (1, b'M' as u32, "Ctrl+Alt+M"),
    (2, b'P' as u32, "Ctrl+Alt+P"),
];

/// What the menu shows; the window fills it in.
#[derive(Default)]
pub struct Shared {
    /// "Open Armorium", "Mute microphone", "Exit", "Profiles" in the
    /// window's language.
    pub labels: Vec<String>,
    /// Profiles of the selected device.
    pub profiles: Vec<String>,
    /// The loaded one, -1 for none.
    pub active: i32,
    /// Name pattern of the selected device's microphone, if it has one.
    pub mic: Option<&'static str>,
    /// A message to show next to the icon.
    #[cfg_attr(not(windows), allow(dead_code))]
    balloon: Option<String>,
}

/// Reads whether the microphone with this name pattern is muted (`None`:
/// not there). Called on the tray's thread when the menu opens.
pub type MicMuted = fn(&str) -> Option<bool>;

/// The running tray (its thread and hidden window on Windows, its D-Bus
/// services on Linux).
pub struct Tray {
    #[cfg(windows)]
    hwnd: isize,
    #[cfg(target_os = "linux")]
    linux: linux::Inner,
    shared: Arc<Mutex<Shared>>,
}

impl Tray {
    /// Changes what the menu shows.
    pub fn update(&self, f: impl FnOnce(&mut Shared)) {
        if let Ok(mut s) = self.shared.lock() {
            f(&mut s);
        }
        #[cfg(target_os = "linux")]
        self.linux.refresh();
    }
}

/// The tray icon, 4x4 supersampled: a red shield plate with a dark
/// chevron (our own drawing). Straight-alpha RGBA, row by row from the top.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
pub fn icon_pixels(size: usize) -> Vec<[u8; 4]> {
    const SHIELD: [(f32, f32); 5] = [
        (0.12, 0.08),
        (0.88, 0.08),
        (0.88, 0.55),
        (0.5, 0.94),
        (0.12, 0.55),
    ];
    const CHEVRON: [(f32, f32); 6] = [
        (0.28, 0.27),
        (0.42, 0.27),
        (0.5, 0.45),
        (0.58, 0.27),
        (0.72, 0.27),
        (0.5, 0.72),
    ];
    const RED: [f32; 3] = [232.0, 32.0, 44.0];
    const DARK: [f32; 3] = [21.0, 23.0, 27.0];
    const N: usize = 4;
    let mut out = Vec::with_capacity(size * size);
    for y in 0..size {
        for x in 0..size {
            let (mut rgb, mut cover) = ([0.0f32; 3], 0.0f32);
            for sy in 0..N {
                for sx in 0..N {
                    let px = (x as f32 + (sx as f32 + 0.5) / N as f32) / size as f32;
                    let py = (y as f32 + (sy as f32 + 0.5) / N as f32) / size as f32;
                    if inside(&SHIELD, px, py) {
                        let c = if inside(&CHEVRON, px, py) { DARK } else { RED };
                        for i in 0..3 {
                            rgb[i] += c[i];
                        }
                        cover += 1.0;
                    }
                }
            }
            out.push(if cover == 0.0 {
                [0; 4]
            } else {
                [
                    (rgb[0] / cover) as u8,
                    (rgb[1] / cover) as u8,
                    (rgb[2] / cover) as u8,
                    (cover / (N * N) as f32 * 255.0).round() as u8,
                ]
            });
        }
    }
    out
}

/// Even-odd test: is point (x, y) inside the polygon?
fn inside(poly: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut odd = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let ((xi, yi), (xj, yj)) = (poly[i], poly[j]);
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            odd = !odd;
        }
        j = i;
    }
    odd
}

/// Menu text in English until the window has given its own.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
fn label(labels: &[String], i: usize) -> String {
    labels
        .get(i)
        .cloned()
        .unwrap_or_else(|| ["Open Armorium", "Mute microphone", "Exit", "Profiles"][i].to_string())
}

/// Starts the tray. `wait`: how long to wait for a tray that isn't there
/// yet (right after sign-in; Linux).
// Always `Some` on Linux (Clippy sees only that build); Windows and macOS
// can return `None`.
#[allow(clippy::unnecessary_wraps)]
pub fn spawn(
    shared: Arc<Mutex<Shared>>,
    mic_muted: MicMuted,
    hotkeys: bool,
    wait: Duration,
    report: impl Fn(Event) + Send + Sync + 'static,
) -> Option<Tray> {
    let report: Report = Arc::new(report);
    #[cfg(windows)]
    {
        let _ = wait;
        win::spawn(shared, mic_muted, hotkeys, report)
    }
    #[cfg(target_os = "linux")]
    {
        Some(Tray {
            linux: linux::spawn(&shared, mic_muted, hotkeys, wait, report),
            shared,
        })
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (shared, mic_muted, hotkeys, wait, report);
        None
    }
}

#[cfg(target_os = "linux")]
pub use linux::other_instance;
#[cfg(windows)]
pub use win::{claim, other_instance};

/// On Linux the socket `other_instance` listens on keeps one copy.
#[cfg(not(windows))]
pub fn claim(_wait: Duration) -> bool {
    true
}

/// Shows the window of the Armorium that holds the place (it may still be
/// starting: its window comes a moment later).
pub fn show_other(show: bool) {
    for _ in 0..25 {
        if other_instance(show) {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Without a tray there is no other instance to find.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn other_instance(_show: bool) -> bool {
    false
}

#[cfg(target_os = "linux")]
impl Tray {
    /// Whether the desktop shows the icon (it may have no tray).
    pub fn has_icon(&self) -> bool {
        self.linux.has_icon()
    }
    /// Hotkeys on or off.
    pub fn hotkeys(&self, on: bool) {
        self.linux.hotkeys(on);
    }
    /// A desktop notification.
    pub fn balloon(&self, text: String) {
        self.linux.balloon(text);
    }
    /// Removes the icon and the instance socket.
    pub fn close(&self) {
        self.linux.close();
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
impl Tray {
    /// No icon.
    pub fn has_icon(&self) -> bool {
        false
    }
    /// Nothing to switch.
    pub fn hotkeys(&self, _on: bool) {}
    /// Nothing to show it in.
    pub fn balloon(&self, _text: String) {}
    /// Nothing to remove.
    pub fn close(&self) {}
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use super::{label, Event, MicMuted, Report, Shared, Tray};
    use std::cell::RefCell;
    use std::sync::{mpsc, Arc, Mutex};
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ACCESS_DENIED, HWND, LPARAM, LRESULT, POINT,
        WAIT_ABANDONED_0, WAIT_OBJECT_0, WPARAM,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT,
    };
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_NOSOUND, NIIF_USER,
        NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, ChangeWindowMessageFilterEx, CreateIconIndirect, CreatePopupMenu,
        CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW,
        FindWindowW, GetCursorPos, GetMessageW, GetSystemMetrics, KillTimer, PostMessageW,
        PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SendMessageW, SetForegroundWindow,
        SetMenuDefaultItem, SetTimer, TrackPopupMenu, TranslateMessage, HICON, HMENU, ICONINFO,
        MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG, MSGFLT_ALLOW, SM_CXSMICON,
        TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE, WM_DESTROY, WM_HOTKEY,
        WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
    };

    /// The hidden window's class; a second Armorium finds the first by it.
    const CLASS: &str = "ArmoriumTray";
    /// Clicks on the icon.
    const WM_TRAY: u32 = WM_APP + 1;
    /// From a second Armorium: show the window.
    const WM_SHOW: u32 = WM_APP + 2;
    /// From the window: hotkeys on (`wParam` 1) or off.
    const WM_HOTKEYS: u32 = WM_APP + 3;
    /// From the window: show `Shared::balloon`.
    const WM_BALLOON: u32 = WM_APP + 4;
    /// Retries adding the icon while the taskbar isn't there yet (sign-in).
    const TIMER_ADD: usize = 1;
    /// Menu command ids; profiles from `CMD_PROFILE`.
    const CMD_OPEN: usize = 1;
    const CMD_MUTE: usize = 2;
    const CMD_EXIT: usize = 3;
    const CMD_PROFILE: usize = 100;

    struct State {
        shared: Arc<Mutex<Shared>>,
        report: Report,
        mic_muted: MicMuted,
        icon: HICON,
        added: bool,
        /// Explorer (re)started: the icon has to be added again.
        taskbar_created: u32,
    }

    thread_local! {
        static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// Copies `s` into a fixed, NUL-terminated buffer, cut if too long.
    fn fill(buf: &mut [u16], s: &str) {
        let n = buf.len() - 1;
        for (d, c) in buf.iter_mut().zip(s.encode_utf16().take(n).chain(Some(0))) {
            *d = c;
        }
    }

    fn report(e: Event) {
        STATE.with(|s| {
            if let Some(s) = s.borrow().as_ref() {
                (s.report)(e);
            }
        });
    }

    fn data(hwnd: HWND) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            ..Default::default()
        }
    }

    /// Adds the icon; false while the taskbar isn't there.
    fn add(hwnd: HWND) -> bool {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let Some(s) = s.as_mut() else { return false };
            let mut d = data(hwnd);
            d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            d.uCallbackMessage = WM_TRAY;
            d.hIcon = s.icon;
            fill(&mut d.szTip, "Armorium");
            // SAFETY: `d` is a valid, fully initialised NOTIFYICONDATAW.
            s.added = unsafe { Shell_NotifyIconW(NIM_ADD, &d) } != 0;
            s.added
        })
    }

    fn set_hotkeys(hwnd: HWND, on: bool) {
        for (id, mods, vk, name) in crate::hotkey::current() {
            // SAFETY: our own window and ids; unregistering one that isn't
            // registered just fails.
            unsafe {
                UnregisterHotKey(hwnd, id);
                if on && RegisterHotKey(hwnd, id, mods | MOD_NOREPEAT, vk) == 0 {
                    report(Event::HotkeyTaken(name));
                }
            }
        }
    }

    /// Shows the menu at the cursor and does what was picked.
    fn menu(hwnd: HWND) {
        let data = STATE.with(|s| {
            let s = s.borrow();
            let s = s.as_ref()?;
            let sh = s.shared.lock().ok()?;
            Some((
                sh.labels.clone(),
                sh.profiles.clone(),
                sh.active,
                sh.mic,
                s.mic_muted,
            ))
        });
        let Some((labels, profiles, active, mic, muted)) = data else {
            return;
        };
        let mute = mic.and_then(muted);
        // SAFETY: a menu we create, show and destroy here; strings outlive
        // the calls that read them.
        unsafe {
            let m: HMENU = CreatePopupMenu();
            if m.is_null() {
                return;
            }
            let item = |flags: u32, id: usize, text: &str| {
                let t = wide(text);
                AppendMenuW(m, flags, id, t.as_ptr());
            };
            item(MF_STRING, CMD_OPEN, &label(&labels, 0));
            SetMenuDefaultItem(m, CMD_OPEN as u32, 0);
            if !profiles.is_empty() {
                AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
                item(MF_STRING | MF_GRAYED, 0, &label(&labels, 3));
                for (i, p) in profiles.iter().enumerate() {
                    let checked = if active == i as i32 { MF_CHECKED } else { 0 };
                    // "&" would underline the next letter.
                    item(MF_STRING | checked, CMD_PROFILE + i, &p.replace('&', "&&"));
                }
            }
            AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
            let flags = match mute {
                None => MF_STRING | MF_GRAYED,
                Some(true) => MF_STRING | MF_CHECKED,
                Some(false) => MF_STRING,
            };
            item(flags, CMD_MUTE, &label(&labels, 1));
            AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
            item(MF_STRING, CMD_EXIT, &label(&labels, 2));

            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            // Without this the menu doesn't close when clicking elsewhere.
            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                m,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            ) as usize;
            PostMessageW(hwnd, WM_NULL, 0, 0);
            DestroyMenu(m);
            match cmd {
                CMD_OPEN => report(Event::Show),
                CMD_MUTE => report(Event::MuteMic),
                CMD_EXIT => report(Event::Exit),
                c if c >= CMD_PROFILE => report(Event::Profile(c - CMD_PROFILE)),
                _ => {}
            }
        }
    }

    fn balloon(hwnd: HWND) {
        let text = STATE.with(|s| {
            let s = s.borrow();
            let s = s.as_ref()?;
            if !s.added {
                return None;
            }
            let mut sh = s.shared.lock().ok()?;
            sh.balloon.take()
        });
        let Some(text) = text else { return };
        let mut d = data(hwnd);
        d.uFlags = NIF_INFO;
        fill(&mut d.szInfo, &text);
        fill(&mut d.szInfoTitle, "Armorium");
        d.dwInfoFlags = NIIF_USER | NIIF_NOSOUND;
        // SAFETY: valid NOTIFYICONDATAW for our icon.
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
    }

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let taskbar = STATE.with(|s| s.borrow().as_ref().map_or(0, |s| s.taskbar_created));
        match msg {
            WM_TRAY => match lp as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => report(Event::Show),
                WM_RBUTTONUP => menu(hwnd),
                _ => {}
            },
            WM_SHOW => report(Event::Show),
            WM_HOTKEYS => set_hotkeys(hwnd, wp != 0),
            WM_BALLOON => balloon(hwnd),
            WM_HOTKEY => match wp as i32 {
                1 => report(Event::HotkeyMuteMic),
                2 => report(Event::HotkeyNextProfile),
                _ => {}
            },
            WM_TIMER if wp == TIMER_ADD => {
                if add(hwnd) {
                    // SAFETY: our own timer.
                    unsafe { KillTimer(hwnd, TIMER_ADD) };
                }
            }
            WM_CLOSE => {
                // SAFETY: removes our icon and hotkeys, then the window.
                unsafe {
                    Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
                    set_hotkeys(hwnd, false);
                    DestroyWindow(hwnd);
                }
            }
            WM_DESTROY => {
                // SAFETY: ends this thread's message loop.
                unsafe { PostQuitMessage(0) };
            }
            m if m != 0 && m == taskbar => {
                add(hwnd);
            }
            // SAFETY: default handling of every other message.
            _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
        0
    }

    /// The icon at the size Windows uses in the tray.
    fn make_icon() -> HICON {
        // SAFETY: a DIB section and a mask we create, fill within their
        // size and delete after Windows copied them into the icon.
        unsafe {
            let size = GetSystemMetrics(SM_CXSMICON).clamp(16, 64);
            let px = super::icon_pixels(size as usize);
            let bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: size,
                    biHeight: -size, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                },
                ..std::mem::zeroed()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let color = CreateDIBSection(
                std::ptr::null_mut(),
                &bi,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            );
            if color.is_null() || bits.is_null() {
                return std::ptr::null_mut();
            }
            let dst = std::slice::from_raw_parts_mut(bits as *mut u8, px.len() * 4);
            for (d, [r, g, b, a]) in dst.as_chunks_mut::<4>().0.iter_mut().zip(px) {
                *d = [b, g, r, a];
            }
            // The alpha channel decides; the mask must exist and be empty.
            let row = (size as usize).div_ceil(16) * 2;
            let zeros = vec![0u8; row * size as usize];
            let mask = CreateBitmap(size, size, 1, 1, zeros.as_ptr().cast());
            let info = ICONINFO {
                fIcon: 1,
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mask,
                hbmColor: color,
            };
            let icon = CreateIconIndirect(&info);
            DeleteObject(color);
            DeleteObject(mask);
            icon
        }
    }

    /// Starts the tray thread; `None` if its window couldn't be made.
    pub fn spawn(
        shared: Arc<Mutex<Shared>>,
        mic_muted: MicMuted,
        hotkeys: bool,
        report: Report,
    ) -> Option<Tray> {
        let (tx, rx) = mpsc::channel();
        let state_shared = shared.clone();
        std::thread::Builder::new()
            .name("armorium-tray".into())
            .spawn(move || run(state_shared, mic_muted, hotkeys, report, &tx))
            .ok()?;
        let hwnd = rx.recv_timeout(Duration::from_secs(3)).ok()??;
        Some(Tray { hwnd, shared })
    }

    fn run(
        shared: Arc<Mutex<Shared>>,
        mic_muted: MicMuted,
        hotkeys: bool,
        report: Report,
        ready: &mpsc::Sender<Option<isize>>,
    ) {
        let class = wide(CLASS);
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
            let name = wide("TaskbarCreated");
            STATE.with(|s| {
                *s.borrow_mut() = Some(State {
                    shared,
                    report,
                    mic_muted,
                    icon: make_icon(),
                    added: false,
                    taskbar_created: RegisterWindowMessageW(name.as_ptr()),
                });
            });
            RegisterClassW(&wc);
            // Top-level (hidden), not message-only: TaskbarCreated is only
            // broadcast to top-level windows.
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
                let _ = ready.send(None);
                return;
            }
            // Armorium usually runs as Administrator: let Explorer and a
            // second, normal Armorium reach this window anyway.
            let taskbar = STATE.with(|s| s.borrow().as_ref().map_or(0, |s| s.taskbar_created));
            for m in [taskbar, WM_SHOW] {
                ChangeWindowMessageFilterEx(hwnd, m, MSGFLT_ALLOW, std::ptr::null_mut());
            }
            if !add(hwnd) {
                // Right after sign-in the taskbar may not be there yet.
                SetTimer(hwnd, TIMER_ADD, 2000, None);
            }
            if hotkeys {
                set_hotkeys(hwnd, true);
            }
            let _ = ready.send(Some(hwnd as isize));
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            STATE.with(|s| {
                if let Some(s) = s.borrow_mut().take() {
                    DestroyIcon(s.icon);
                }
            });
        }
    }

    /// Held by the Armorium that runs, for as long as it runs.
    const RUNNING: &str = r"Local\Armorium-running";

    /// Makes this process the one Armorium that runs: `true` when it is,
    /// `false` when another one holds the place. One that is closing (an
    /// update, a restart as Administrator) gets `wait` to finish first.
    ///
    /// Unlike looking for the tray window, this also catches two copies
    /// started at once, before either has a window.
    pub fn claim(wait: Duration) -> bool {
        let name = wide(RUNNING);
        let ms = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX);
        // SAFETY: a valid name. The handle stays open (and the mutex owned
        // by this, the main, thread) until the process ends.
        unsafe {
            let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            if h.is_null() {
                // An Armorium running as Administrator holds it and this
                // one isn't: that one runs. Any other error: run anyway.
                return GetLastError() != ERROR_ACCESS_DENIED;
            }
            let got = WaitForSingleObject(h, ms);
            if got == WAIT_OBJECT_0 || got == WAIT_ABANDONED_0 {
                return true;
            }
            CloseHandle(h);
            false
        }
    }

    /// Whether another Armorium already runs; if so and `show`, it is
    /// asked to show its window.
    pub fn other_instance(show: bool) -> bool {
        let class = wide(CLASS);
        // SAFETY: a valid class name; posting to a window of another
        // process is fine.
        unsafe {
            let hwnd = FindWindowW(class.as_ptr(), std::ptr::null());
            if hwnd.is_null() {
                return false;
            }
            if show {
                PostMessageW(hwnd, WM_SHOW, 0, 0);
            }
        }
        true
    }

    impl Tray {
        fn hwnd(&self) -> HWND {
            self.hwnd as HWND
        }

        /// The icon is always there (added as soon as the taskbar is).
        pub fn has_icon(&self) -> bool {
            true
        }

        /// Registers the hotkeys (or removes them).
        pub fn hotkeys(&self, on: bool) {
            // SAFETY: posting to our tray window.
            unsafe { PostMessageW(self.hwnd(), WM_HOTKEYS, usize::from(on), 0) };
        }

        /// Shows a short message next to the icon (a notification on
        /// Windows 10/11).
        pub fn balloon(&self, text: String) {
            self.update(|s| s.balloon = Some(text));
            // SAFETY: posting to our tray window.
            unsafe { PostMessageW(self.hwnd(), WM_BALLOON, 0, 0) };
        }

        /// Removes the icon and the hotkeys and ends the tray thread; waits
        /// until the icon is gone.
        pub fn close(&self) {
            // SAFETY: our tray window; its thread handles WM_CLOSE.
            unsafe { SendMessageW(self.hwnd(), WM_CLOSE, 0, 0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_is_a_plate_on_transparent() {
        let px = icon_pixels(32);
        assert_eq!(px.len(), 32 * 32);
        // Corners are see-through, the plate is opaque red, the chevron dark.
        assert_eq!(px[0][3], 0);
        assert_eq!(px[32 * 32 - 1][3], 0);
        let at = |x: usize, y: usize| px[y * 32 + x];
        assert_eq!(at(5, 8)[3], 255);
        assert!(at(5, 8)[0] > 200 && at(5, 8)[1] < 60);
        assert!(at(16, 18)[0] < 40, "chevron centre is dark");
    }

    #[test]
    fn menu_labels_fall_back_to_english() {
        assert_eq!(label(&[], 2), "Exit");
        assert_eq!(label(&["Відкрити".into()], 0), "Відкрити");
    }
}
