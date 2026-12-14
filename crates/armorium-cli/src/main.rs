//! `armorium` — command-line front end.

mod eq;
mod mic;
mod profile;
mod razer;
mod setup;
mod sound;
mod theta;

use armorium_devices::DRIVERS;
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
  theta led leds <C1> <C2> <C3> <C4> [--dry-run]
                                        ROG Theta 7.1: one colour per LED,
                                        each RRGGBB in hex (not saved)
  theta led bench [--frames N] [--lean] [--dry-run]
                                        ROG Theta 7.1: send N animation
                                        frames (default 200) as fast as
                                        possible and print the frame rate;
                                        --lean sends only the LED writes
  theta led anim <NAME> [COLOURS] [--period S] [--fps N] [--seconds S]
                 [--spread T] [--dry-run]
                                        ROG Theta 7.1: animation driven
                                        from the PC (default 30 frames/s,
                                        until Ctrl+C):
                                          breathe RRGGBB
                                          rainbow [--spread T]
                                          wave RRGGBB RRGGBB (left/right)
                                          cycle RRGGBB RRGGBB ...
                                          strobe RRGGBB
                                          flicker RRGGBB
                                          starry RRGGBB RRGGBB
                                            (sparkle, background)
                                        --period: seconds per cycle
  theta led modes                       list Theta effects
  help                                  show this message

Colours are corrected for the Theta's LEDs (so FF8000 looks orange, not
yellow); --raw sends them unchanged, as ASUS does.

--dry-run prints the USB requests instead of sending them (no device and
no Administrator rights needed). Without it, Windows needs an elevated
prompt and the RtsUapx service: `armorium setup install` takes it from ASUS
Armoury Crate on this PC (see `setup` below).";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match run(&args) {
        Some(Ok(())) => ExitCode::SUCCESS,
        Some(Err(e)) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
        None => {
            eprintln!("invalid arguments\n\n{}", help());
            ExitCode::FAILURE
        }
    }
}

/// Runs one command; `None` when the arguments make no sense.
fn run(args: &[&str]) -> Option<Result<(), String>> {
    let (command, rest) = args
        .split_first()
        .map_or(("help", &[][..]), |(c, r)| (*c, r));
    match command {
        "help" | "-h" | "--help" => {
            println!("{}", help());
            Some(Ok(()))
        }
        "drivers" => {
            list_drivers();
            Some(Ok(()))
        }
        "theta" => theta::run(rest),
        "eq" => eq::run(rest),
        "sound" => sound::run(rest),
        "mic" => mic::run(rest),
        "profile" => profile::run(rest),
        "razer" => razer::run(rest),
        "setup" => setup::run_setup(rest),
        "firmware" => setup::run_firmware(rest),
        _ => None,
    }
}

/// The whole usage text: general commands, then each group's own.
fn help() -> String {
    format!(
        "{USAGE}\n\nequaliser:\n  {}\n\nsound:\n  {}\n\nmicrophone:\n  {}\n\nprofiles:\n  {}\n\ndriver:\n  {}\n\nRazer:\n  {}",
        eq::USAGE,
        sound::USAGE,
        mic::USAGE,
        profile::USAGE,
        setup::USAGE,
        razer::USAGE.trim_start()
    )
}

/// `armorium drivers`: every supported device and its USB ids.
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
