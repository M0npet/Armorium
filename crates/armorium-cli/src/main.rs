//! `armorium` — command-line front end.
//!
//! For now it only lists what the build supports. Talking to real hardware
//! arrives with the first USB back end.

use armorium_devices::DRIVERS;
use std::process::ExitCode;

const USAGE: &str = "\
usage: armorium <command>

commands:
  drivers    list supported devices
  help       show this message";

fn main() -> ExitCode {
    let command = std::env::args().nth(1);
    match command.as_deref() {
        Some("drivers") => {
            list_drivers();
            ExitCode::SUCCESS
        }
        None | Some("help" | "-h" | "--help") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("unknown command: {other}\n\n{USAGE}");
            ExitCode::FAILURE
        }
    }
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
