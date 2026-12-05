//! Windows side: the RtsUapx service, the headset's hardware ID and ASUS's
//! update tool.

#![allow(unsafe_code)]

use crate::firmware::{self, Package, IMAGE_LEN, TOOL_NAME};
use crate::rtsuapx::{self, Driver, FILE_NAME, SERVICE};
use crate::{backup_dir, data_dir, sha256_hex, DriverStatus, FlashReport, Step};
use std::ffi::c_void;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
        SetupDiGetDeviceRegistryPropertyW, DIGCF_ALLCLASSES, DIGCF_PRESENT, HDEVINFO,
        SPDRP_HARDWAREID, SP_DEVINFO_DATA,
    },
    Foundation::{
        GetLastError, ERROR_INSUFFICIENT_BUFFER, ERROR_SERVICE_ALREADY_RUNNING,
        ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_NOT_ACTIVE,
    },
    Security::WinTrust::{
        WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_FILE_INFO,
        WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY,
        WTD_UI_NONE,
    },
    System::Services::{
        CloseServiceHandle, ControlService, CreateServiceW, DeleteService, OpenSCManagerW,
        OpenServiceW, QueryServiceConfigW, QueryServiceStatus, StartServiceW,
        QUERY_SERVICE_CONFIGW, SC_HANDLE, SC_MANAGER_CONNECT, SC_MANAGER_CREATE_SERVICE,
        SERVICE_ALL_ACCESS, SERVICE_AUTO_START, SERVICE_CONTROL_STOP, SERVICE_ERROR_NORMAL,
        SERVICE_KERNEL_DRIVER, SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS, SERVICE_RUNNING,
        SERVICE_START, SERVICE_STATUS, SERVICE_STOPPED,
    },
};

/// `CREATE_NO_WINDOW`: the update tool runs without a console window.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// How long the headset may take to come back after a write.
const RECONNECT: Duration = Duration::from_secs(90);

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn system_root() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
}

/// The marker Armorium leaves when it installs the service itself.
fn marker() -> PathBuf {
    data_dir().join("rtsuapx-installed-by-armorium")
}

/// A service manager or service handle; closed on drop.
struct Sc(SC_HANDLE);

impl Sc {
    fn check(h: SC_HANDLE) -> io::Result<Sc> {
        if h.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Sc(h))
        }
    }
}

impl Drop for Sc {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenSCManagerW / OpenServiceW /
        // CreateServiceW and is closed once.
        unsafe { CloseServiceHandle(self.0) };
    }
}

fn manager(access: u32) -> io::Result<Sc> {
    // SAFETY: null machine and database mean the local, active database.
    Sc::check(unsafe { OpenSCManagerW(null(), null(), access) })
}

/// The service, or `None` if it does not exist.
fn open_service(scm: &Sc, access: u32) -> io::Result<Option<Sc>> {
    // SAFETY: valid manager handle and zero-terminated name.
    let h = unsafe { OpenServiceW(scm.0, w(SERVICE).as_ptr(), access) };
    if h.is_null() {
        // SAFETY: plain thread-local read.
        let code = unsafe { GetLastError() };
        if code == ERROR_SERVICE_DOES_NOT_EXIST {
            return Ok(None);
        }
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    Ok(Some(Sc(h)))
}

fn query_state(svc: &Sc) -> io::Result<u32> {
    let mut st: SERVICE_STATUS = SERVICE_STATUS {
        dwServiceType: 0,
        dwCurrentState: 0,
        dwControlsAccepted: 0,
        dwWin32ExitCode: 0,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: 0,
    };
    // SAFETY: valid service handle and out struct.
    if unsafe { QueryServiceStatus(svc.0, &mut st) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(st.dwCurrentState)
}

/// The service's binary path, as a normal file path.
fn binary_path(svc: &Sc) -> io::Result<PathBuf> {
    let mut needed = 0u32;
    // SAFETY: asking for the size only.
    unsafe { QueryServiceConfigW(svc.0, null_mut(), 0, &mut needed) };
    // SAFETY: plain thread-local read.
    let code = unsafe { GetLastError() };
    if code != ERROR_INSUFFICIENT_BUFFER {
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    // u64 storage keeps the struct aligned.
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    let cfg = buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    // SAFETY: the buffer is `needed` bytes and aligned for the struct.
    if unsafe { QueryServiceConfigW(svc.0, cfg, needed, &mut needed) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call filled the struct; the path points into `buf`.
    let p = unsafe { (*cfg).lpBinaryPathName };
    if p.is_null() {
        return Ok(PathBuf::new());
    }
    let mut len = 0;
    // SAFETY: a zero-terminated string inside `buf`.
    while unsafe { *p.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: `len` units were just read.
    let raw = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, len) });
    Ok(normalise(&raw, &system_root()))
}

/// A driver's ImagePath as a file path: `\??\C:\…`, `\SystemRoot\…` and
/// `System32\drivers\…` (relative to the Windows folder) all occur.
fn normalise(raw: &str, root: &Path) -> PathBuf {
    let raw = raw.trim().trim_matches('"');
    if let Some(rest) = raw.strip_prefix(r"\??\") {
        return PathBuf::from(rest);
    }
    let lower = raw.to_ascii_lowercase();
    if lower.starts_with(r"\systemroot\") {
        return root.join(&raw[r"\SystemRoot\".len()..]);
    }
    if lower.starts_with("system32\\") {
        return root.join(raw);
    }
    PathBuf::from(raw)
}

pub fn driver_status() -> io::Result<DriverStatus> {
    let scm = manager(SC_MANAGER_CONNECT)?;
    let Some(svc) = open_service(&scm, SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG)? else {
        return Ok(DriverStatus::default());
    };
    let running = query_state(&svc)? == SERVICE_RUNNING;
    let path = binary_path(&svc).ok();
    let sha256 = path
        .as_ref()
        .and_then(|p| std::fs::read(p).ok())
        .map(|b| sha256_hex(&b));
    let version = sha256
        .as_deref()
        .and_then(rtsuapx::known)
        .map(|k| k.version);
    Ok(DriverStatus {
        installed: true,
        running,
        path,
        sha256,
        version,
        ours: marker().exists(),
    })
}

/// Checks the Authenticode signature of `path` (Windows' own check, no
/// network revocation lookup).
fn verify_signature(path: &Path) -> io::Result<()> {
    let wide: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: wide.as_ptr(),
        hFile: null_mut(),
        pgKnownSubject: null_mut(),
    };
    // SAFETY: an all-zero WINTRUST_DATA is valid; the fields used are set
    // below.
    let mut data: WINTRUST_DATA = unsafe { std::mem::zeroed() };
    data.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
    data.dwUIChoice = WTD_UI_NONE;
    data.fdwRevocationChecks = WTD_REVOKE_NONE;
    data.dwUnionChoice = WTD_CHOICE_FILE;
    data.Anonymous.pFile = &mut file;
    data.dwStateAction = WTD_STATEACTION_VERIFY;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: valid action GUID and data; no window.
    let result = unsafe {
        WinVerifyTrust(
            null_mut(),
            &mut action,
            std::ptr::addr_of_mut!(data).cast::<c_void>(),
        )
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: releases the state of the call above.
    unsafe {
        WinVerifyTrust(
            null_mut(),
            &mut action,
            std::ptr::addr_of_mut!(data).cast::<c_void>(),
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the driver's signature is not valid (WinVerifyTrust 0x{result:08X})"),
        ))
    }
}

fn start(svc: &Sc) -> io::Result<()> {
    // SAFETY: valid service handle, no arguments.
    if unsafe { StartServiceW(svc.0, 0, null()) } == 0 {
        // SAFETY: plain thread-local read.
        let code = unsafe { GetLastError() };
        if code != ERROR_SERVICE_ALREADY_RUNNING {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
    }
    Ok(())
}

pub fn start_driver() -> io::Result<DriverStatus> {
    let scm = manager(SC_MANAGER_CONNECT)?;
    let svc = open_service(&scm, SERVICE_QUERY_STATUS | SERVICE_START)?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "the RtsUapx service is not installed",
        )
    })?;
    start(&svc)?;
    driver_status()
}

pub fn install_driver(driver: &Driver) -> io::Result<DriverStatus> {
    // The bytes must be RtsUapx itself, not just any file.
    if rtsuapx::extract(&driver.bytes).map(|d| d.bytes) != Some(driver.bytes.clone()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "this is not the RtsUapx driver",
        ));
    }
    let scm = manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?;
    if let Some(svc) = open_service(&scm, SERVICE_ALL_ACCESS)? {
        // Already there (from ASUS or an earlier install): only start it.
        start(&svc)?;
        return driver_status();
    }

    // Check the signature on a copy before putting it in place.
    let dir = data_dir();
    std::fs::create_dir_all(&dir)?;
    let check = dir.join("RtsUapx.sys.check");
    std::fs::write(&check, &driver.bytes)?;
    let signed = verify_signature(&check);
    let _ = std::fs::remove_file(&check);
    signed?;

    let target = system_root()
        .join("System32")
        .join("drivers")
        .join(FILE_NAME);
    std::fs::write(&target, &driver.bytes)?;
    // SAFETY: valid manager handle and zero-terminated strings; a kernel
    // driver needs no account or password.
    let created = unsafe {
        CreateServiceW(
            scm.0,
            w(SERVICE).as_ptr(),
            w("Realtek RtsUapx (installed by Armorium)").as_ptr(),
            SERVICE_ALL_ACCESS,
            SERVICE_KERNEL_DRIVER,
            SERVICE_AUTO_START,
            SERVICE_ERROR_NORMAL,
            w(&format!(r"System32\drivers\{FILE_NAME}")).as_ptr(),
            null(),
            null_mut(),
            null(),
            null(),
            null(),
        )
    };
    let svc = Sc::check(created)?;
    std::fs::write(marker(), driver.sha256.as_bytes())?;
    start(&svc)?;
    driver_status()
}

pub fn remove_driver() -> io::Result<()> {
    let status = driver_status()?;
    if !status.installed {
        let _ = std::fs::remove_file(marker());
        return Ok(());
    }
    if !status.ours {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "RtsUapx was installed by another program (ASUS Armoury Crate); Armorium leaves it alone",
        ));
    }
    let scm = manager(SC_MANAGER_CONNECT)?;
    let Some(svc) = open_service(&scm, SERVICE_ALL_ACCESS)? else {
        return Ok(());
    };
    let mut st = SERVICE_STATUS {
        dwServiceType: 0,
        dwCurrentState: 0,
        dwControlsAccepted: 0,
        dwWin32ExitCode: 0,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: 0,
    };
    // SAFETY: valid service handle and out struct.
    if unsafe { ControlService(svc.0, SERVICE_CONTROL_STOP, &mut st) } == 0 {
        // SAFETY: plain thread-local read.
        let code = unsafe { GetLastError() };
        if code != ERROR_SERVICE_NOT_ACTIVE {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
    }
    let until = Instant::now() + Duration::from_secs(5);
    while query_state(&svc)? != SERVICE_STOPPED && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    // SAFETY: valid service handle opened with DELETE access.
    if unsafe { DeleteService(svc.0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    drop(svc);
    if let Some(p) = status.path {
        // The file may stay until the next restart if the driver is still
        // loaded; that is harmless.
        let _ = std::fs::remove_file(p);
    }
    let _ = std::fs::remove_file(marker());
    Ok(())
}

/// A device information set; destroyed on drop.
struct DevInfo(HDEVINFO);

impl Drop for DevInfo {
    fn drop(&mut self) {
        // SAFETY: the set came from SetupDiGetClassDevsW.
        unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

pub fn firmware_version() -> Option<u16> {
    // SAFETY: every present device under the USB enumerator.
    let set = unsafe {
        SetupDiGetClassDevsW(
            null(),
            w("USB").as_ptr(),
            null_mut(),
            DIGCF_ALLCLASSES | DIGCF_PRESENT,
        )
    };
    if set == -1 {
        return None;
    }
    let set = DevInfo(set);
    let mut buf = vec![0u16; 2048];
    for index in 0..4096 {
        let mut info = SP_DEVINFO_DATA {
            cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
            ClassGuid: windows_sys::core::GUID::from_u128(0),
            DevInst: 0,
            Reserved: 0,
        };
        // SAFETY: valid set and out struct with cbSize set.
        if unsafe { SetupDiEnumDeviceInfo(set.0, index, &mut info) } == 0 {
            break;
        }
        let mut kind = 0u32;
        let mut needed = 0u32;
        // SAFETY: the buffer is `buf.len() * 2` bytes.
        let ok = unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                set.0,
                &info,
                SPDRP_HARDWAREID,
                &mut kind,
                buf.as_mut_ptr().cast::<u8>(),
                (buf.len() * 2) as u32,
                &mut needed,
            )
        };
        if ok == 0 {
            continue;
        }
        let used = (needed as usize / 2).min(buf.len());
        let ids = String::from_utf16_lossy(&buf[..used]);
        if let Some(rev) = ids.split('\0').find_map(firmware::rev_from_hardware_id) {
            return Some(rev);
        }
    }
    None
}

/// Runs ASUS's tool with `args`; its output if the step passed.
fn run_tool(tool: &Path, args: &[&std::ffi::OsStr]) -> io::Result<String> {
    let out = Command::new(tool)
        .args(args)
        .current_dir(tool.parent().unwrap_or(Path::new(".")))
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if out.status.success() && firmware::tool_passed(&text) {
        Ok(text)
    } else {
        let last = text
            .lines()
            .map(str::trim)
            .rev()
            .find(|l| !l.is_empty() && !l.ends_with('>'))
            .unwrap_or("no output")
            .to_string();
        Err(io::Error::other(format!(
            "the ASUS tool reported: {last} ({})",
            out.status
        )))
    }
}

pub fn flash(package: &Package, progress: &mut dyn FnMut(Step)) -> io::Result<FlashReport> {
    let before = firmware_version().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "the ROG Theta 7.1 is not plugged in",
        )
    })?;
    let work = data_dir().join("firmware-work");
    std::fs::create_dir_all(&work)?;
    std::fs::create_dir_all(backup_dir())?;
    let tool = work.join(TOOL_NAME);
    let image = work.join(format!(
        "theta-{}.bin",
        firmware::version_text(package.version)
    ));
    std::fs::write(&tool, &package.tool)?;
    std::fs::write(&image, &package.image)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let backup = backup_dir().join(format!(
        "theta-{}-{stamp}.bin",
        firmware::version_text(before)
    ));

    let result = steps(package, progress, &tool, &image, &backup, before);
    let _ = std::fs::remove_dir_all(&work);
    result
}

/// The steps of [`flash`] once the files are in place.
fn steps(
    package: &Package,
    progress: &mut dyn FnMut(Step),
    tool: &Path,
    image: &Path,
    backup: &Path,
    before: u16,
) -> io::Result<FlashReport> {
    progress(Step::Backup);
    run_tool(
        tool,
        &["-f".as_ref(), "-dumpspi".as_ref(), backup.as_os_str()],
    )?;
    if std::fs::metadata(backup)?.len() != IMAGE_LEN as u64 {
        return Err(io::Error::other(
            "the backup of the old firmware is incomplete; nothing was written",
        ));
    }

    progress(Step::Write);
    run_tool(tool, &["-f".as_ref(), "-write".as_ref(), image.as_os_str()]).map_err(|e| {
        io::Error::other(format!(
            "{e}. The old firmware is saved in {}",
            backup.display()
        ))
    })?;

    progress(Step::Reconnect);
    let until = Instant::now() + RECONNECT;
    let after = loop {
        std::thread::sleep(Duration::from_secs(1));
        match firmware_version() {
            Some(v) if v == package.version => break v,
            _ if Instant::now() > until => {
                return Err(io::Error::other(format!(
                "the headset did not come back; plug it in again. The old firmware is saved in {}",
                backup.display()
            )))
            }
            _ => {}
        }
    };

    progress(Step::Verify);
    run_tool(
        tool,
        &["-f".as_ref(), "-verify".as_ref(), image.as_os_str()],
    )?;
    Ok(FlashReport {
        before,
        after,
        backup: backup.to_path_buf(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_paths() {
        let root = Path::new(r"C:\Windows");
        assert_eq!(
            normalise(r"\??\C:\WINDOWS\system32\drivers\RtsUapx.sys", root),
            PathBuf::from(r"C:\WINDOWS\system32\drivers\RtsUapx.sys")
        );
        assert_eq!(
            normalise(r"\SystemRoot\System32\drivers\RtsUapx.sys", root),
            root.join(r"System32\drivers\RtsUapx.sys")
        );
        assert_eq!(
            normalise(r"System32\drivers\RtsUapx.sys", root),
            root.join(r"System32\drivers\RtsUapx.sys")
        );
    }
}
