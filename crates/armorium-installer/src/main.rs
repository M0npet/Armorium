//! # armorium-installer
//!
//! One exe that installs, updates and removes Armorium on Windows. The app
//! itself is packed at the end of the exe (see [`payload`]) by
//! `armorium-pack` (src/pack.rs) when a release is built.
//!
//! | arguments            | what happens                                              |
//! |----------------------|-----------------------------------------------------------|
//! | (none)               | asks, installs or updates, offers to start Armorium        |
//! | `/S`                 | the same without questions                                 |
//! | `/update <PID>`      | from Armorium's updater: waits for it to quit, installs, starts it again |
//! | `/uninstall [/S]`    | removes Armorium (the copy in the install folder, `uninstall.exe`) |
//!
//! The exe asks Windows for Administrator rights (see build.rs).

// No console window behind the installer's message boxes.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod payload;
#[cfg(any(windows, test))]
mod text;
#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;

use std::process::ExitCode;

const USAGE: &str = "\
usage:
  Armorium-Setup.exe [/S]           install or update
  Armorium-Setup.exe /update PID    update started by Armorium
  uninstall.exe /uninstall [/S]     remove Armorium";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("armorium-installer: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn run(args: &[String]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let has = |flag: &str| args.iter().any(|a| a.eq_ignore_ascii_case(flag));
    let silent = has("/S");
    if has("/uninstall") {
        return windows::uninstall(silent);
    }
    let update_of = args
        .iter()
        .position(|a| a.eq_ignore_ascii_case("/update"))
        .map(|i| {
            args.get(i + 1)
                .and_then(|p| p.parse().ok())
                .ok_or_else(|| USAGE.to_string())
        })
        .transpose()?;
    windows::install(&exe, &windows::Options { silent, update_of })
}

#[cfg(not(windows))]
fn run(_args: &[String]) -> Result<(), String> {
    Err(format!("installing works on Windows only\n{USAGE}"))
}
