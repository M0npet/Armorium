//! Device tab > Driver and firmware: the RtsUapx driver (taken from the
//! ASUS files on this PC, never shipped) and the ROG Theta 7.1 firmware
//! (version; update from an official ASUS package the user picks).

use crate::app::{toast, App, Toast, STATUS_APP};
use crate::ui::AppWindow;
use crate::worker::Command;
use armorium_setup::{firmware, rtsuapx, Step};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

/// `drv-state` in the window.
const DRV_NONE: i32 = 0; // not on this system
const DRV_MISSING: i32 = 1;
const DRV_STOPPED: i32 = 2;
const DRV_RUNNING: i32 = 3;
const DRV_BUSY: i32 = 4;

/// `fw-state` in the window.
const FW_IDLE: i32 = 0;
const FW_CONFIRM: i32 = 1;
const FW_BUSY: i32 = 2;

/// ASUS's support page of the ROG Theta 7.1 (Armoury Crate is there).
pub const ASUS_PAGE: &str =
    "https://rog.asus.com/headsets-audio/headsets/usb-headsets/rog-theta-7-1-model/helpdesk_download/";

thread_local! {
    /// The checked package waiting for the user's yes.
    static PENDING: RefCell<Option<firmware::Package>> = const { RefCell::new(None) };
}

/// What [`refresh`] found, sent back to the UI thread.
struct Found {
    drv_state: i32,
    drv_version: String,
    drv_ours: bool,
    drv_found: bool,
    fw: Option<u16>,
}

fn look() -> Found {
    let status = armorium_setup::driver_status();
    let (drv_state, drv_version, drv_ours) = match &status {
        Err(_) => (DRV_NONE, String::new(), false),
        Ok(s) if !s.installed => (DRV_MISSING, String::new(), false),
        Ok(s) => (
            if s.running { DRV_RUNNING } else { DRV_STOPPED },
            s.version.unwrap_or("").to_string(),
            s.ours,
        ),
    };
    // Only worth reading the ASUS files when they could be used.
    let drv_found = drv_state == DRV_MISSING && armorium_setup::find_driver_on_pc().is_some();
    Found {
        drv_state,
        drv_version,
        drv_ours,
        drv_found,
        fw: armorium_setup::firmware_version(),
    }
}

fn show_found(ui: &AppWindow, f: Found) {
    ui.set_drv_state(f.drv_state);
    ui.set_drv_version(f.drv_version.into());
    ui.set_drv_ours(f.drv_ours);
    ui.set_drv_found(f.drv_found);
    ui.set_fw_version(f.fw.map(firmware::version_text).unwrap_or_default().into());
}

/// Reads the driver and firmware state in the background and shows it.
pub fn refresh(ui: &AppWindow) {
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let found = look();
        let _ = weak.upgrade_in_event_loop(move |ui| show_found(&ui, found));
    });
}

/// Runs `f` with the app on the UI thread.
fn with_app(f: impl FnOnce(&App)) {
    STATUS_APP.with(|a| {
        if let Some(app) = a.borrow().as_ref() {
            f(app);
        }
    });
}

/// Installs `driver` in the background, then reports and reconnects.
fn install(ui: &AppWindow, tx: &Sender<Command>, driver: rtsuapx::Driver) {
    ui.set_drv_state(DRV_BUSY);
    let (weak, tx) = (ui.as_weak(), tx.clone());
    std::thread::spawn(move || {
        let r = armorium_setup::install_driver(&driver);
        let found = look();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            show_found(&ui, found);
            with_app(|app| match r {
                Ok(s) => {
                    let v = s.version.unwrap_or("?");
                    toast(&ui, app, Toast::DriverInstalled, v);
                    let _ = tx.send(Command::Refresh);
                }
                Err(e) => toast(&ui, app, Toast::DriverFailed, &e.to_string()),
            });
        });
    });
}

/// A file picked in the system dialog (Windows), or `None`.
#[cfg(windows)]
fn pick(title: &str, filters: &[(&str, &[&str])]) -> Option<PathBuf> {
    let mut d = rfd::FileDialog::new().set_title(title);
    for (name, ext) in filters {
        d = d.add_filter(*name, ext);
    }
    d.pick_file()
}

#[cfg(not(windows))]
fn pick(_title: &str, _filters: &[(&str, &[&str])]) -> Option<PathBuf> {
    None
}

/// Reads and checks the firmware file the user chose. Files larger than
/// any ASUS package are refused before reading them.
fn read_package(path: &Path) -> Result<firmware::Package, String> {
    let len = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if len > firmware::MAX_FILE {
        return Err(firmware::PackageError::NotAPackage.to_string());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    firmware::open_package(&bytes).map_err(|e| e.to_string())
}

/// Wires the plate's callbacks: the driver half, then the firmware half.
pub fn wire(ui: &AppWindow, tx: &Sender<Command>) {
    ui.on_setup_refresh({
        let weak = ui.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                refresh(&ui);
            }
        }
    });
    wire_driver(ui, tx);
    wire_firmware(ui, tx);
    refresh(ui);
}

/// "Install from Armoury Crate", "Choose file...", "Start" and "Remove".
fn wire_driver(ui: &AppWindow, tx: &Sender<Command>) {
    ui.on_drv_install({
        let (weak, tx) = (ui.as_weak(), tx.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_drv_state(DRV_BUSY);
            let (weak, tx) = (ui.as_weak(), tx.clone());
            std::thread::spawn(move || {
                let found = armorium_setup::find_driver_on_pc();
                let _ = weak.upgrade_in_event_loop(move |ui| match found {
                    Some((_, driver)) => install(&ui, &tx, driver),
                    None => {
                        refresh(&ui);
                        with_app(|app| toast(&ui, app, Toast::DriverNotFound, ""));
                    }
                });
            });
        }
    });

    ui.on_drv_start({
        let (weak, tx) = (ui.as_weak(), tx.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_drv_state(DRV_BUSY);
            let (weak, tx) = (ui.as_weak(), tx.clone());
            std::thread::spawn(move || {
                let r = armorium_setup::start_driver();
                let found = look();
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    show_found(&ui, found);
                    with_app(|app| match r {
                        Ok(s) => {
                            toast(&ui, app, Toast::DriverInstalled, s.version.unwrap_or("?"));
                            let _ = tx.send(Command::Refresh);
                        }
                        Err(e) => toast(&ui, app, Toast::DriverFailed, &e.to_string()),
                    });
                });
            });
        }
    });

    ui.on_drv_install_file({
        let (weak, tx) = (ui.as_weak(), tx.clone());
        move || {
            let (weak, tx) = (weak.clone(), tx.clone());
            std::thread::spawn(move || {
                let Some(path) = pick(
                    "RtsUapx: R2Clib64.dll from Armoury Crate or RtsUapx.sys",
                    &[("R2Clib64.dll / RtsUapx.sys", &["dll", "sys"])],
                ) else {
                    return;
                };
                let found = rtsuapx::from_file(&path);
                let name = path.display().to_string();
                let _ = weak.upgrade_in_event_loop(move |ui| match found {
                    Ok(Some(driver)) => install(&ui, &tx, driver),
                    Ok(None) => with_app(|app| toast(&ui, app, Toast::DriverNotInFile, &name)),
                    Err(e) => with_app(|app| toast(&ui, app, Toast::DriverFailed, &e.to_string())),
                });
            });
        }
    });

    ui.on_drv_remove({
        let weak = ui.as_weak();
        move || {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_drv_state(DRV_BUSY);
            let weak = ui.as_weak();
            std::thread::spawn(move || {
                let r = armorium_setup::remove_driver();
                let found = look();
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    show_found(&ui, found);
                    with_app(|app| match r {
                        Ok(()) => toast(&ui, app, Toast::DriverRemoved, ""),
                        Err(e) => toast(&ui, app, Toast::DriverFailed, &e.to_string()),
                    });
                });
            });
        }
    });

    ui.on_drv_armoury_page(|| {
        #[cfg(windows)]
        let _ = std::process::Command::new("explorer")
            .arg(ASUS_PAGE)
            .spawn();
        #[cfg(not(windows))]
        let _ = std::process::Command::new("xdg-open")
            .arg(ASUS_PAGE)
            .spawn();
    });
}

/// "Update from ASUS file...", then "Write firmware" or "Cancel".
fn wire_firmware(ui: &AppWindow, tx: &Sender<Command>) {
    ui.on_fw_update({
        let weak = ui.as_weak();
        move || {
            let weak = weak.clone();
            std::thread::spawn(move || {
                let Some(path) = pick(
                    "ROG Theta 7.1 firmware from ASUS (Theta_v0034.zip)",
                    &[("ASUS firmware package", &["zip", "exe"])],
                ) else {
                    return;
                };
                let name = path.display().to_string();
                let checked = read_package(&path);
                let _ = weak.upgrade_in_event_loop(move |ui| match checked {
                    Ok(p) => {
                        ui.set_fw_new(firmware::version_text(p.version).into());
                        PENDING.with(|x| *x.borrow_mut() = Some(p));
                        ui.set_fw_state(FW_CONFIRM);
                    }
                    Err(e) => {
                        with_app(|app| {
                            toast(&ui, app, Toast::NotAPackage, &format!("{name}: {e}"));
                        });
                    }
                });
            });
        }
    });

    ui.on_fw_cancel({
        let weak = ui.as_weak();
        move || {
            PENDING.with(|x| *x.borrow_mut() = None);
            if let Some(ui) = weak.upgrade() {
                ui.set_fw_state(FW_IDLE);
            }
        }
    });

    ui.on_fw_confirm({
        let (weak, tx) = (ui.as_weak(), tx.clone());
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let Some(package) = PENDING.with(|x| x.borrow_mut().take()) else {
                ui.set_fw_state(FW_IDLE);
                return;
            };
            ui.set_fw_state(FW_BUSY);
            ui.set_fw_step(0);
            // Armorium lets go of the headset while ASUS's tool owns it.
            let _ = tx.send(Command::Hold(true));
            let (weak, tx) = (ui.as_weak(), tx.clone());
            std::thread::spawn(move || {
                let mut progress = |s: Step| {
                    let step = match s {
                        Step::Backup => 1,
                        Step::Write => 2,
                        Step::Reconnect => 3,
                        Step::Verify => 4,
                    };
                    let _ = weak.upgrade_in_event_loop(move |ui| ui.set_fw_step(step));
                };
                let r = armorium_setup::flash(&package, &mut progress);
                let _ = tx.send(Command::Hold(false));
                let found = look();
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    ui.set_fw_state(FW_IDLE);
                    show_found(&ui, found);
                    with_app(|app| match r {
                        Ok(rep) => toast(
                            &ui,
                            app,
                            Toast::FirmwareUpdated,
                            &firmware::version_text(rep.after),
                        ),
                        Err(e) => toast(&ui, app, Toast::FirmwareFailed, &e.to_string()),
                    });
                });
            });
        }
    });
}
