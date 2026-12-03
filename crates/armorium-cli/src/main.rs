//! `armorium` — command-line front end.

use armorium_core::{ControlRequest, Error, Lighting, Result, Rgb, Transport, UsbId};
use armorium_devices::{driver_by_name, DRIVERS};
use std::process::ExitCode;

const USAGE: &str = "\
usage: armorium <command>

commands:
  drivers                               list supported devices
  theta led off [--dry-run]             ROG Theta 7.1: lighting off
  theta led reset [--dry-run]           ROG Theta 7.1: default effect
  theta led effect <MODE> [--dry-run]   ROG Theta 7.1: effect, saved;
                                        MODE is a number 1-14 or a name
                                        from `theta led modes` (1 = static)
  theta led color <R> <G> <B> [--save] [--dry-run]
                                        ROG Theta 7.1: one colour for all
                                        LEDs (0-255 each); --save keeps it
                                        after power-off
  theta led modes                       list Theta effects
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
        ["theta", "led", "modes"] => theta_modes(),
        ["theta", "led", rest @ ..] => match parse_theta_led(rest) {
            Some((action, dry_run)) => theta_led(action, dry_run),
            None => return usage_error(),
        },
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

/// A parsed `theta led ...` command.
#[derive(Debug, PartialEq)]
enum LedAction<'a> {
    Off,
    Reset,
    Effect(&'a str),
    Color(Rgb, bool),
}

/// Parses the words after `theta led`; `None` means a usage error.
fn parse_theta_led<'a>(args: &[&'a str]) -> Option<(LedAction<'a>, bool)> {
    let dry_run = args.contains(&"--dry-run");
    let save = args.contains(&"--save");
    let words: Vec<&str> = args
        .iter()
        .copied()
        .filter(|a| !matches!(*a, "--dry-run" | "--save"))
        .collect();
    let action = match words.as_slice() {
        ["off"] if !save => LedAction::Off,
        ["reset"] if !save => LedAction::Reset,
        ["effect", mode] if !save => LedAction::Effect(mode),
        ["color", r, g, b] => LedAction::Color(
            Rgb::new(r.parse().ok()?, g.parse().ok()?, b.parse().ok()?),
            save,
        ),
        _ => return None,
    };
    Some((action, dry_run))
}

fn theta_modes() -> Result<()> {
    let mut device = open_theta(true)?;
    for mode in device.lighting().expect("the Theta has lighting").modes() {
        println!("{:>2}  {}", mode.raw, mode.id);
    }
    Ok(())
}

fn open_theta(dry_run: bool) -> Result<Box<dyn armorium_core::Device>> {
    let driver = driver_by_name("rog-theta-7.1").expect("Theta driver is registered");
    let id = driver.supported_ids()[0];
    let transport: Box<dyn Transport> = if dry_run {
        Box::new(DryRun::default())
    } else {
        open_usb(id)?
    };
    driver.open(id, transport)
}

/// Finds a mode by its number or its name.
fn find_mode(lighting: &dyn Lighting, wanted: &str) -> Result<armorium_core::LightingMode> {
    lighting
        .modes()
        .iter()
        .find(|m| m.id == wanted || wanted.parse::<u8>() == Ok(m.raw))
        .cloned()
        .ok_or_else(|| {
            Error::Protocol(format!("unknown effect {wanted:?} (see `theta led modes`)"))
        })
}

fn theta_led(action: LedAction, dry_run: bool) -> Result<()> {
    let mut device = open_theta(dry_run)?;
    let name = device.info().name;
    let lighting = device.lighting().expect("the Theta has lighting");
    let done = match action {
        LedAction::Off => {
            lighting.off()?;
            "lighting off".to_string()
        }
        LedAction::Reset => {
            lighting.reset()?;
            "lighting reset".to_string()
        }
        LedAction::Effect(wanted) => {
            let mode = find_mode(lighting, wanted)?;
            lighting.set_mode(&mode)?;
            format!("effect {} ({}) set", mode.raw, mode.id)
        }
        LedAction::Color(c, save) => {
            lighting.set_color(c, save)?;
            let saved = if save { ", saved" } else { "" };
            format!("colour {} {} {} set{saved}", c.r, c.g, c.b)
        }
    };
    println!("{name}: {done}");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_led_commands() {
        assert_eq!(parse_theta_led(&["off"]), Some((LedAction::Off, false)));
        assert_eq!(
            parse_theta_led(&["reset", "--dry-run"]),
            Some((LedAction::Reset, true))
        );
        assert_eq!(
            parse_theta_led(&["effect", "static"]),
            Some((LedAction::Effect("static"), false))
        );
        assert_eq!(
            parse_theta_led(&["color", "0", "128", "255", "--save", "--dry-run"]),
            Some((LedAction::Color(Rgb::new(0, 128, 255), true), true))
        );
    }

    #[test]
    fn rejects_bad_led_commands() {
        assert_eq!(parse_theta_led(&["color", "256", "0", "0"]), None);
        assert_eq!(parse_theta_led(&["color", "1", "2"]), None);
        assert_eq!(parse_theta_led(&["off", "--save"]), None);
        assert_eq!(parse_theta_led(&["effect"]), None);
        assert_eq!(parse_theta_led(&["blink"]), None);
    }
}
