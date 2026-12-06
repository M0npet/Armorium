//! `armorium setup …` and `armorium firmware …` — the RtsUapx driver and
//! the ROG Theta 7.1 firmware.

use armorium_setup::{firmware, rtsuapx, DriverStatus, Step};
use std::io::{BufRead, Write};
use std::path::Path;

pub const USAGE: &str = "\
  setup status                          the RtsUapx driver and the headset's
                                        firmware
  setup install [FILE]                  install RtsUapx (Administrator):
                                        from ASUS Armoury Crate on this PC,
                                        or from FILE (an R2Clib64*.dll from
                                        Armoury Crate, or RtsUapx.sys).
                                        Armorium ships no ASUS or Realtek
                                        files and downloads nothing
  setup remove                          remove RtsUapx if Armorium installed
                                        it (ASUS's copy is never touched)

firmware:
  firmware version                      firmware of the plugged-in ROG Theta
                                        7.1
  firmware check <FILE>                 check an official ASUS package
                                        (Theta_v0034.zip or the tool in it)
  firmware update <FILE> [--yes]        back up the flash, write the package
                                        with ASUS's tool and verify it
                                        (Administrator); asks you to type
                                        FLASH unless --yes";

fn describe(s: &DriverStatus) -> String {
    if !s.installed {
        return "not installed".into();
    }
    let state = if s.running {
        "running"
    } else {
        "installed, not running"
    };
    let version = match (s.version, &s.sha256) {
        (Some(v), _) => v.to_string(),
        (None, Some(sha)) => format!("unknown build, SHA-256 {}...", &sha[..16]),
        (None, None) => "file not readable".into(),
    };
    let who = if s.ours {
        "Armorium"
    } else {
        "another program (ASUS)"
    };
    format!("{state}, {version}, installed by {who}")
}

fn firmware_line() -> String {
    match armorium_setup::firmware_version() {
        Some(v) => firmware::version_text(v),
        None => "ROG Theta 7.1 not found".into(),
    }
}

fn read_package(file: &str) -> Result<firmware::Package, String> {
    let path = Path::new(file);
    if std::fs::metadata(path)
        .map_err(|e| format!("{file}: {e}"))?
        .len()
        > firmware::MAX_FILE
    {
        return Err(format!("{file}: too big for an update package"));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{file}: {e}"))?;
    firmware::open_package(&bytes).map_err(|e| format!("{file}: {e}"))
}

/// Runs a `setup` command; `None` means the arguments were wrong.
pub fn run_setup(args: &[&str]) -> Option<Result<(), String>> {
    Some(match args {
        ["status"] => {
            match armorium_setup::driver_status() {
                Ok(s) => {
                    println!("RtsUapx:  {}", describe(&s));
                    if let Some(p) = &s.path {
                        println!("          {}", p.display());
                    }
                }
                Err(e) => println!("RtsUapx:  {e}"),
            }
            println!("firmware: {}", firmware_line());
            Ok(())
        }
        ["install"] | ["install", _] => {
            let found = match args.get(1) {
                Some(file) => rtsuapx::from_file(Path::new(file))
                    .map_err(|e| format!("{file}: {e}"))
                    .and_then(|d| {
                        d.ok_or_else(|| format!("{file}: RtsUapx (x64) is not in this file"))
                    })
                    .map(|d| ((*file).to_string(), d)),
                None => armorium_setup::find_driver_on_pc()
                    .map(|(p, d)| (p.display().to_string(), d))
                    .ok_or_else(|| {
                        "RtsUapx was not found: install ASUS Armoury Crate with the ROG Theta \
                         7.1 (AURA Headset Component), or give the file: \
                         armorium setup install <R2Clib64.dll>"
                            .to_string()
                    }),
            };
            found.and_then(|(from, driver)| {
                println!(
                    "found RtsUapx {} in {from}",
                    driver.version.unwrap_or("(unknown build)")
                );
                armorium_setup::install_driver(&driver)
                    .map(|s| println!("RtsUapx:  {}", describe(&s)))
                    .map_err(|e| match e.kind() {
                        std::io::ErrorKind::PermissionDenied => {
                            format!("install: {e} (run as Administrator)")
                        }
                        _ => format!("install: {e}"),
                    })
            })
        }
        ["remove"] => armorium_setup::remove_driver()
            .map(|()| println!("RtsUapx removed"))
            .map_err(|e| e.to_string()),
        _ => return None,
    })
}

/// Runs a `firmware` command; `None` means the arguments were wrong.
pub fn run_firmware(args: &[&str]) -> Option<Result<(), String>> {
    Some(match args {
        ["version"] => {
            println!("{}", firmware_line());
            Ok(())
        }
        ["check", file] => read_package(file).map(|p| {
            println!(
                "{file}: official ASUS package, firmware {}",
                firmware::version_text(p.version)
            );
        }),
        ["update", file] | ["update", file, "--yes"] => {
            let yes = args.len() == 3;
            read_package(file).and_then(|p| update(&p, yes))
        }
        _ => return None,
    })
}

fn update(package: &firmware::Package, yes: bool) -> Result<(), String> {
    let now = armorium_setup::firmware_version().ok_or("the ROG Theta 7.1 is not plugged in")?;
    println!(
        "ROG Theta 7.1: firmware {} -> {}",
        firmware::version_text(now),
        firmware::version_text(package.version)
    );
    println!("Plug the headset straight into the PC, close Armorium's window and Armoury Crate,");
    println!("and do not unplug it until this finishes. The current firmware is backed up first.");
    if !yes {
        print!("Type FLASH and press Enter to write (anything else cancels): ");
        std::io::stdout().flush().ok();
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line).ok();
        if line.trim() != "FLASH" {
            return Err("cancelled, nothing was written".into());
        }
    }
    let mut progress = |s: Step| {
        println!(
            "{}",
            match s {
                Step::Backup => "backing up the current firmware...",
                Step::Write => "writing...",
                Step::Reconnect => "waiting for the headset...",
                Step::Verify => "verifying...",
            }
        );
    };
    let r = armorium_setup::flash(package, &mut progress).map_err(|e| e.to_string())?;
    println!(
        "done: firmware {} (was {}); backup {}",
        firmware::version_text(r.after),
        firmware::version_text(r.before),
        r.backup.display()
    );
    Ok(())
}
