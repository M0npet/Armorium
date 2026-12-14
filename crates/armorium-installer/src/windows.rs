//! Installing, updating and removing Armorium on Windows.
//!
//! Everything goes into `%ProgramFiles%\Armorium` (where the sound engine
//! already keeps its DLL copies), with a Start menu shortcut and an entry
//! in Settings → Apps. Settings stay where the app keeps them
//! (`%APPDATA%\Armorium`, `%ProgramData%\Armorium`), so an update or a
//! reinstall keeps them.

use crate::payload::{self, Payload};
use crate::text::{text, Lang, Msg};
use armorium_engine::registry;
use armorium_eq::engine;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_SETFOREGROUND,
    MB_YESNO,
};

/// Key of the entry in Settings → Apps (and Control Panel).
const UNINSTALL_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Armorium";
/// Armorium's own registry key (the sound engine's backups live below).
const OWN_KEY: &str = r"SOFTWARE\Armorium";
/// The app and the command line, as they run.
const GUI: &str = payload::REQUIRED;
const CLI: &str = "armorium.exe";
/// The app up to 0.0.4 (Slint); an update removes it and points "Start
/// with Windows" at [`GUI`].
const OLD_GUI: &str = "armorium-gui.exe";
/// The uninstaller in the install folder.
const UNINSTALLER: &str = "uninstall.exe";
/// The scheduled task of "Start with Windows" (see armorium-app's
/// autostart.rs).
const TASK: &str = "Armorium";
/// `CREATE_NO_WINDOW`.
const NO_WINDOW: u32 = 0x0800_0000;
/// `DETACHED_PROCESS`.
const DETACHED: u32 = 0x0000_0008;

/// How the installer was started.
pub struct Options {
    /// No questions (`/S`).
    pub silent: bool,
    /// Started by Armorium's updater: wait for that process to end first,
    /// then install without questions and start Armorium again.
    pub update_of: Option<u32>,
}

/// `%ProgramFiles%\Armorium`.
pub fn install_dir() -> PathBuf {
    let base = std::env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into());
    PathBuf::from(base).join("Armorium")
}

fn lang() -> Lang {
    // SAFETY: no arguments.
    Lang::from_langid(unsafe { GetUserDefaultUILanguage() })
}

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Shows a message box; `true` when the answer was Yes.
fn ask(m: Msg, args: &[(&str, &str)], style: u32) -> bool {
    let (body, title) = (w(&text(lang(), m, args)), w(&text(lang(), Msg::Title, &[])));
    // SAFETY: valid zero-terminated strings; no owner window.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            body.as_ptr(),
            title.as_ptr(),
            style | MB_SETFOREGROUND,
        ) == IDYES
    }
}

fn question(m: Msg, args: &[(&str, &str)]) -> bool {
    ask(m, args, MB_YESNO | MB_ICONQUESTION)
}

fn error(m: Msg, e: &str) {
    ask(m, &[("e", e)], MB_OK | MB_ICONERROR);
}

/// Appends a line to `%ProgramData%\Armorium\setup\install.log` (updates
/// run without a window, so this is where to look when one fails).
fn log(line: &str) {
    let dir = armorium_setup::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("install.log"))
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let _ = writeln!(f, "[{secs}] {line}");
    }
}

/// Processes running `names` (exe file names), except this one.
fn processes(names: &[&str]) -> Vec<u32> {
    let mut out = Vec::new();
    // SAFETY: snapshot of all processes; the entry has its size set and the
    // handle is closed below.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(260);
            let name = String::from_utf16_lossy(&e.szExeFile[..len]);
            if e.th32ProcessID != std::process::id()
                && names.iter().any(|n| n.eq_ignore_ascii_case(&name))
            {
                out.push(e.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    out
}

/// Waits up to `timeout` for process `pid` to end; `true` if it did (or
/// was already gone).
fn wait_exit(pid: u32, timeout: Duration) -> bool {
    // SAFETY: the handle is checked and closed.
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return true;
        }
        let done = WaitForSingleObject(h, timeout.as_millis() as u32) == 0;
        CloseHandle(h);
        done
    }
}

/// Ends process `pid` and waits a moment for it to go.
fn kill(pid: u32) {
    // SAFETY: the handle is checked and closed.
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return;
        }
        TerminateProcess(h, 1);
        WaitForSingleObject(h, 5000);
        CloseHandle(h);
    }
}

/// Closes Armorium (asks first unless `silent`); `false` when the user
/// said no.
fn close_armorium(silent: bool) -> bool {
    let running = processes(&[GUI, OLD_GUI, CLI]);
    if running.is_empty() {
        return true;
    }
    if !silent && !question(Msg::AskClose, &[]) {
        return false;
    }
    for pid in running {
        log(&format!("closing Armorium process {pid}"));
        kill(pid);
    }
    true
}

/// Deletes `path`, or after the next restart if it is in use.
fn delete_later(path: &Path) {
    if std::fs::remove_file(path).is_ok() {
        return;
    }
    let p = w(&path.display().to_string());
    // SAFETY: valid zero-terminated path; NULL target means "delete".
    unsafe { MoveFileExW(p.as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
}

/// Runs a short PowerShell command without a window.
fn powershell(command: &str) -> std::io::Result<bool> {
    Ok(Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", command])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(NO_WINDOW)
        .status()?
        .success())
}

/// `'text'` for PowerShell.
fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// The Start menu shortcut (for all users).
fn shortcut_path() -> PathBuf {
    let base = std::env::var_os("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into());
    PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs\Armorium.lnk")
}

fn create_shortcut(dir: &Path) -> std::io::Result<bool> {
    let target = dir.join(GUI).display().to_string();
    powershell(&format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut({lnk}); $s.TargetPath={t}; \
         $s.WorkingDirectory={d}; $s.IconLocation={i}; $s.Description='Armorium'; $s.Save()",
        lnk = ps_quote(&shortcut_path().display().to_string()),
        t = ps_quote(&target),
        d = ps_quote(&dir.display().to_string()),
        i = ps_quote(&format!("{target},0")),
    ))
}

/// The version of Armorium that is installed now, if any.
fn installed_version() -> Option<String> {
    registry::open(UNINSTALL_KEY, false)
        .ok()?
        .get_string("DisplayVersion")
}

/// The entry in Settings → Apps.
fn write_uninstall_entry(dir: &Path, version: &str, size: u64) -> std::io::Result<()> {
    let k = registry::create(UNINSTALL_KEY)?;
    let un = dir.join(UNINSTALLER).display().to_string();
    k.set_string("DisplayName", "Armorium")?;
    k.set_string("DisplayVersion", version)?;
    k.set_string("Publisher", "M0npet")?;
    k.set_string("DisplayIcon", &format!("{},0", dir.join(GUI).display()))?;
    k.set_string("InstallLocation", &dir.display().to_string())?;
    k.set_string("UninstallString", &format!("\"{un}\" /uninstall"))?;
    k.set_string("QuietUninstallString", &format!("\"{un}\" /uninstall /S"))?;
    k.set_string("URLInfoAbout", env!("CARGO_PKG_REPOSITORY"))?;
    k.set_dword("NoModify", 1)?;
    k.set_dword("NoRepair", 1)?;
    k.set_dword("EstimatedSize", (size / 1024) as u32)
}

/// After an update: copies of the sound engine that nothing uses anymore
/// (`armorium_apo-<hash>.dll` other than the registered one; both engine
/// classes share one DLL).
fn old_engine_copies(dir: &Path) -> Vec<PathBuf> {
    let current = registry::open(
        &format!(r"SOFTWARE\Classes\CLSID\{}\InprocServer32", engine::CLSID),
        false,
    )
    .ok()
    .and_then(|k| k.get_string(""))
    .map(PathBuf::from);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            n.starts_with("armorium_apo-") && n.ends_with(".dll")
        })
        .filter(|p| current.as_deref() != Some(p.as_path()))
        .collect()
}

/// Text of `schtasks` output: UTF-16 when it starts with a BOM or has
/// zero bytes, else the console's code page (ASCII is enough here).
fn task_text(bytes: &[u8]) -> String {
    let utf16 =
        bytes.starts_with(&[0xFF, 0xFE]) || bytes.iter().skip(1).step_by(2).any(|&b| b == 0);
    if utf16 && bytes.len() % 2 == 0 {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
            .trim_start_matches('\u{FEFF}')
            .to_string()
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// "Start with Windows" made by Armorium 0.0.4 or older starts
/// `armorium-gui.exe`, which an update removes: the task is rewritten to
/// start [`GUI`], with everything else (user, rights, `--tray`) as it was.
/// Nothing happens when there is no task or it already starts [`GUI`].
fn move_autostart() {
    let Ok(o) = Command::new("schtasks.exe")
        .args(["/Query", "/TN", TASK, "/XML"])
        .stderr(Stdio::null())
        .creation_flags(NO_WINDOW)
        .output()
    else {
        return;
    };
    if !o.status.success() {
        return;
    }
    let Some(xml) = retarget(&task_text(&o.stdout)) else {
        return;
    };
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
    let path = std::env::temp_dir().join("armorium-task-update.xml");
    if std::fs::write(&path, bytes).is_err() {
        return;
    }
    let file = path.display().to_string();
    let done = Command::new("schtasks.exe")
        .args(["/Create", "/TN", TASK, "/XML", &file, "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success());
    let _ = std::fs::remove_file(&path);
    log(&format!("\"Start with Windows\" moved to {GUI}: {done}"));
}

/// The task's XML with every `armorium-gui.exe` (any case) replaced by
/// [`GUI`]; `None` if there is none.
fn retarget(xml: &str) -> Option<String> {
    let lower = xml.to_ascii_lowercase();
    if !lower.contains(OLD_GUI) {
        return None;
    }
    let mut out = String::with_capacity(xml.len());
    let mut rest = 0;
    // ASCII lower-casing keeps every byte where it was.
    for (at, _) in lower.match_indices(OLD_GUI) {
        out.push_str(&xml[rest..at]);
        out.push_str(GUI);
        rest = at + OLD_GUI.len();
    }
    out.push_str(&xml[rest..]);
    Some(out)
}

/// Starts the installed Armorium (it runs as Administrator, like this
/// installer, which it needs for the headset).
fn start_app(dir: &Path) {
    let _ = Command::new(dir.join(GUI))
        .current_dir(dir)
        .creation_flags(DETACHED)
        .spawn();
}

/// Installs (or updates) the app packed into `exe`.
pub fn install(exe: &Path, opts: &Options) -> Result<(), String> {
    let silent = opts.silent || opts.update_of.is_some();
    let mut p = match Payload::open(exe) {
        Ok(Some(p)) => p,
        Ok(None) => {
            if !silent {
                ask(Msg::NoPayload, &[], MB_OK | MB_ICONERROR);
            }
            return Err("no program packed into the installer".into());
        }
        Err(e) => return Err(e.to_string()),
    };
    let dir = install_dir();
    let version = p.version.clone();
    log(&format!(
        "install {version} into {} (update_of {:?})",
        dir.display(),
        opts.update_of
    ));
    if !silent {
        let dir_text = dir.display().to_string();
        let ok = match installed_version() {
            Some(old) => question(Msg::AskUpdate, &[("old", &old), ("v", &version)]),
            None => question(Msg::AskInstall, &[("v", &version), ("dir", &dir_text)]),
        };
        if !ok {
            return Ok(());
        }
    }
    if let Some(pid) = opts.update_of {
        // Armorium quits right after starting the update.
        wait_exit(pid, Duration::from_secs(30));
    }
    if !close_armorium(silent) {
        return Ok(());
    }

    let result = (|| -> Result<(), String> {
        for f in payload::leftovers(&dir) {
            delete_later(&f);
        }
        let aside = p
            .extract(&dir)
            .map_err(|e| format!("copying the files: {e}"))?;
        for f in &aside {
            delete_later(f);
        }
        // The uninstaller: this installer without the packed app.
        let stub = payload::stub(exe).map_err(|e| e.to_string())?;
        let un = dir.join(UNINSTALLER);
        let tmp = dir.join(format!("{UNINSTALLER}.new"));
        std::fs::write(&tmp, &stub).map_err(|e| e.to_string())?;
        if std::fs::rename(&tmp, &un).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        write_uninstall_entry(&dir, &version, p.size())
            .map_err(|e| format!("Settings → Apps entry: {e}"))?;
        match create_shortcut(&dir) {
            Ok(true) => {}
            other => log(&format!("Start menu shortcut not created: {other:?}")),
        }
        // A sound engine installed by the old version: switch to the new one.
        let dll = dir.join(engine::DLL_NAME);
        if dll.exists() {
            match armorium_engine::refresh_dll(&dll) {
                Ok(true) => log("sound engine switched to the new version"),
                Ok(false) => {}
                Err(e) => log(&format!("sound engine not switched: {e}")),
            }
        }
        for f in old_engine_copies(&dir) {
            delete_later(&f);
        }
        // Up to 0.0.4 the app was armorium-gui.exe.
        let old = dir.join(OLD_GUI);
        if old.exists() {
            move_autostart();
            delete_later(&old);
        }
        Ok(())
    })();

    match result {
        Ok(()) => {
            log(&format!("installed {version}"));
            if opts.update_of.is_some()
                || (!opts.silent && question(Msg::Installed, &[("v", &version)]))
            {
                start_app(&dir);
            }
            Ok(())
        }
        Err(e) => {
            log(&format!("install failed: {e}"));
            if !opts.silent {
                error(Msg::InstallFailed, &e);
            }
            Err(e)
        }
    }
}

/// Removes Armorium: the sound engine from every endpoint (their own
/// effects come back), the RtsUapx driver if Armorium installed it (never
/// ASUS's), "Start with Windows", the shortcut, the Apps entry and the
/// files. Settings stay unless the user wants them gone.
pub fn uninstall(silent: bool) -> Result<(), String> {
    if !silent && !question(Msg::AskUninstall, &[]) {
        return Ok(());
    }
    log("uninstall");
    close_armorium(true);
    let mut problems = Vec::new();

    for endpoint in armorium_engine::installed() {
        if let Err(e) = armorium_engine::remove(&endpoint) {
            problems.push(format!("sound engine on {endpoint}: {e}"));
        }
    }
    if armorium_setup::driver_status().is_ok_and(|s| s.ours) {
        if let Err(e) = armorium_setup::remove_driver() {
            problems.push(format!("RtsUapx driver: {e}"));
        }
    }
    let _ = Command::new("schtasks.exe")
        .args(["/Delete", "/TN", TASK, "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(NO_WINDOW)
        .status();
    let _ = std::fs::remove_file(shortcut_path());
    if let Err(e) = registry::delete_tree(UNINSTALL_KEY) {
        problems.push(format!("Apps entry: {e}"));
    }
    if armorium_engine::installed().is_empty() {
        let _ = registry::delete_tree(OWN_KEY);
    }

    if !silent && question(Msg::AskDeleteSettings, &[]) {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let _ = std::fs::remove_dir_all(PathBuf::from(appdata).join("Armorium"));
        }
        let _ = std::fs::remove_dir_all(armorium_engine::settings_dir());
    }

    // This uninstaller runs from the folder: a separate cmd deletes it once
    // this process has ended.
    let dir = install_dir();
    let temp = std::env::temp_dir();
    let spawned = Command::new("cmd.exe")
        .arg("/c")
        .raw_arg(format!(
            "ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\"",
            dir.display()
        ))
        .current_dir(&temp)
        .creation_flags(NO_WINDOW | DETACHED)
        .spawn();
    if let Err(e) = spawned {
        problems.push(format!("deleting {}: {e}", dir.display()));
    }

    if problems.is_empty() {
        log("uninstalled");
        if !silent {
            ask(Msg::Uninstalled, &[], MB_OK | MB_ICONINFORMATION);
        }
        Ok(())
    } else {
        let e = problems.join("\n");
        log(&format!("uninstall problems: {e}"));
        if !silent {
            error(Msg::UninstallFailed, &e);
        }
        Err(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_app_in_the_task_becomes_the_new_one() {
        let xml = r"<Exec><Command>C:\Program Files\Armorium\Armorium-GUI.exe</Command><Arguments>--tray</Arguments><WorkingDirectory>C:\Program Files\Armorium</WorkingDirectory></Exec>";
        let new = retarget(xml).unwrap();
        assert!(new.contains(r"<Command>C:\Program Files\Armorium\armorium-app.exe</Command>"));
        assert!(new.contains("<Arguments>--tray</Arguments>"));
        assert!(new.contains(r"<WorkingDirectory>C:\Program Files\Armorium</WorkingDirectory>"));
        assert_eq!(retarget(&new), None);
    }

    #[test]
    fn task_text_reads_utf16_and_ascii() {
        let mut b = vec![0xFF, 0xFE];
        b.extend("<Task/>".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(task_text(&b), "<Task/>");
        assert_eq!(task_text(b"<Task/>"), "<Task/>");
    }
}
