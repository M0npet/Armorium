//! Restarting the Windows Audio service, and checking that an endpoint
//! still opens after the engine went on it.

use std::io;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED,
    DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatus, StartServiceW, SC_HANDLE,
    SC_MANAGER_CONNECT, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START, SERVICE_STATUS,
    SERVICE_STATUS_CURRENT_STATE, SERVICE_STOPPED,
};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

use crate::win_err as err;

/// `CREATE_NO_WINDOW`.
const NO_WINDOW: u32 = 0x0800_0000;
/// Held while one Armorium restarts the service, so two never do at once
/// (one would start it while the other stops it again).
const TURN: &str = r"Local\Armorium-audio-restart";

/// Our turn to restart the service: the named mutex, owned until dropped.
struct Turn(HANDLE, bool);

impl Turn {
    /// Waits (at most `wait`) for any other restart to finish. Goes ahead
    /// anyway after that: a stuck Armorium must not keep the sound off.
    fn take(wait: Duration) -> Option<Self> {
        let name = HSTRING::from(TURN);
        let ms = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX);
        // SAFETY: a valid name; the handle is closed in `drop`.
        unsafe {
            let h = CreateMutexW(None, false, PCWSTR(name.as_ptr())).ok()?;
            let got = WaitForSingleObject(h, ms);
            Some(Self(h, got == WAIT_OBJECT_0 || got == WAIT_ABANDONED))
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        // SAFETY: our own mutex, released by the thread that took it.
        unsafe {
            if self.1 {
                let _ = ReleaseMutex(self.0);
            }
            let _ = CloseHandle(self.0);
        }
    }
}

/// The Windows Audio service, open to read its state and start it.
struct Service(SC_HANDLE, SC_HANDLE);

impl Service {
    fn open() -> io::Result<Self> {
        let name = HSTRING::from("audiosrv");
        // SAFETY: plain SCM calls; both handles are closed in `drop`.
        unsafe {
            let scm =
                OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT).map_err(err)?;
            match OpenServiceW(
                scm,
                PCWSTR(name.as_ptr()),
                SERVICE_QUERY_STATUS | SERVICE_START,
            ) {
                Ok(svc) => Ok(Self(scm, svc)),
                Err(e) => {
                    let _ = CloseServiceHandle(scm);
                    Err(err(e))
                }
            }
        }
    }

    fn state(&self) -> io::Result<SERVICE_STATUS_CURRENT_STATE> {
        let mut status = SERVICE_STATUS::default();
        // SAFETY: a live service handle and our own struct.
        unsafe { QueryServiceStatus(self.1, &mut status).map_err(err)? };
        Ok(status.dwCurrentState)
    }

    /// Whether the service reached `state` within `wait`.
    fn wait_for(&self, state: SERVICE_STATUS_CURRENT_STATE, wait: Duration) -> bool {
        let end = Instant::now() + wait;
        loop {
            if self.state().is_ok_and(|s| s == state) {
                return true;
            }
            if Instant::now() >= end {
                return false;
            }
            sleep(Duration::from_millis(200));
        }
    }

    fn start(&self) {
        // SAFETY: a live service handle, no arguments. An error ("already
        // running", "is stopping") shows in the state polled next.
        unsafe {
            let _ = StartServiceW(self.1, None);
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        // SAFETY: handles opened in `open`.
        unsafe {
            let _ = CloseServiceHandle(self.1);
            let _ = CloseServiceHandle(self.0);
        }
    }
}

/// Restarts the Windows Audio service so outputs reload their effects,
/// and makes sure it runs again before returning.
///
/// # Errors
///
/// An error when the service cannot be opened, or is still not running
/// after several tries.
pub fn restart_audio() -> io::Result<()> {
    let _turn = Turn::take(Duration::from_secs(120));
    let svc = Service::open()?;
    // `net stop /y` also stops the services that depend on this one
    // (Windows' SCM call refuses while they run). It fails when the
    // service is already stopped; the state is what counts.
    let _ = Command::new("net")
        .args(["stop", "audiosrv", "/y"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(NO_WINDOW)
        .status();
    // A slow stop: starting before it is over fails.
    svc.wait_for(SERVICE_STOPPED, Duration::from_secs(20));
    for _ in 0..4 {
        if svc.state()? == SERVICE_RUNNING {
            return Ok(());
        }
        svc.start();
        if svc.wait_for(SERVICE_RUNNING, Duration::from_secs(10)) {
            return Ok(());
        }
    }
    Err(io::Error::other(
        "the Windows Audio service did not start again: start \"Windows Audio\" in services.msc or restart Windows",
    ))
}

/// Waits (a few seconds, while Windows Audio brings its endpoints back)
/// until endpoint `id` opens for sound. An endpoint that isn't plugged
/// in passes: there is nothing to check.
///
/// # Errors
///
/// Why the endpoint still doesn't open: a broken effect on it (the
/// engine's or another) shows as "Not implemented" or similar.
pub fn wait_opens(id: &str, capture: bool) -> io::Result<()> {
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        match opens(id, capture) {
            Ok(()) => return Ok(()),
            Err(e) if Instant::now() >= end => return Err(e),
            Err(_) => sleep(Duration::from_millis(400)),
        }
    }
}

/// Opens a shared stream on endpoint `id`: Windows builds its chain of
/// effects for it, so a broken one fails here.
fn opens(id: &str, capture: bool) -> io::Result<()> {
    let flow = u8::from(capture);
    let full = HSTRING::from(format!("{{0.0.{flow}.00000000}}.{id}"));
    // SAFETY: COM calls on live interfaces; the mix format is freed once.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(err)?;
        let dev = en.GetDevice(&full).map_err(err)?;
        if dev.GetState().map_err(err)? != DEVICE_STATE_ACTIVE {
            return Ok(());
        }
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).map_err(err)?;
        let format = client.GetMixFormat().map_err(err)?;
        // 20 ms, in 100 ns units.
        let opened = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 200_000, 0, format, None);
        CoTaskMemFree(Some(format.cast()));
        opened.map_err(err)
    }
}
