//! `armorium` — command-line front end.

use armorium_core::{ControlRequest, Result, Transport, UsbId};
use armorium_devices::{driver_by_name, DRIVERS};
use std::process::ExitCode;

const USAGE: &str = "\
usage: armorium <command>

commands:
  drivers                               list supported devices
  theta led <off|reset> [--dry-run]     ROG Theta 7.1 lighting
  help                                  show this message

--dry-run prints the USB requests instead of sending them (no device and
no Administrator rights needed). Without it, Windows needs an elevated
prompt and the RtsUapx service (installed by ASUS Armoury Crate).";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["drivers"] => {
            list_drivers();
            Ok(())
        }
        ["theta", "led", action, rest @ ..] if matches!(*action, "off" | "reset") => {
            let dry_run = match rest {
                [] => false,
                ["--dry-run"] => true,
                _ => return usage_error(),
            };
            theta_led(action, dry_run)
        }
        [] | ["help" | "-h" | "--help"] => {
            println!("{USAGE}");
            Ok(())
        }
        _ => return usage_error(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn usage_error() -> ExitCode {
    eprintln!("invalid arguments\n\n{USAGE}");
    ExitCode::FAILURE
}

fn list_drivers() {
    for driver in DRIVERS {
        let ids: Vec<String> = driver
            .supported_ids()
            .iter()
            .map(|id| id.to_string())
            .collect();
        println!("{:<20} {}", driver.name(), ids.join(", "));
    }
}

fn theta_led(action: &str, dry_run: bool) -> Result<()> {
    let driver = driver_by_name("rog-theta-7.1").expect("Theta driver is registered");
    let id = driver.supported_ids()[0];
    let transport: Box<dyn Transport> = if dry_run {
        Box::new(DryRun::default())
    } else {
        open_usb(id)?
    };
    let mut device = driver.open(id, transport)?;
    let lighting = device.lighting().expect("the Theta has lighting");
    match action {
        "off" => lighting.off()?,
        _ => lighting.reset()?,
    }
    println!("{}: lighting {action} done", device.info().name);
    Ok(())
}

#[cfg(windows)]
fn open_usb(id: UsbId) -> Result<Box<dyn Transport>> {
    Ok(Box::new(armorium_rtsuapx::RtsUapx::open(id)?))
}

#[cfg(not(windows))]
fn open_usb(_id: UsbId) -> Result<Box<dyn Transport>> {
    Err(armorium_core::Error::NotImplemented(
        "USB back end for this OS (only Windows so far)",
    ))
}

/// Prints each request in the same format as the PowerShell prototype's
/// log: the 8 setup bytes RtsUapx receives, then the data stage.
#[derive(Default)]
struct DryRun {
    count: usize,
}

impl Transport for DryRun {
    fn control_out(&mut self, req: ControlRequest, data: &[u8]) -> Result<()> {
        self.count += 1;
        println!(
            "{:03} OUT tail[{}] data[{}]",
            self.count,
            hex(&armorium_rtsuapx::wire::setup_bytes(&req)),
            hex(data)
        );
        Ok(())
    }

    fn control_in(&mut self, _req: ControlRequest, _buf: &mut [u8]) -> Result<usize> {
        Err(armorium_core::Error::NotImplemented("reads in --dry-run"))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}
