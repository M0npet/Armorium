//! # armorium-pack
//!
//! Builds the Armorium installer: the bare `armorium-installer.exe`
//! followed by the program files, packed with their version (see
//! payload.rs). Works on any system; needs no Administrator rights.
//!
//! ```text
//! armorium-pack --installer target/dist/armorium-installer.exe --version 0.2.0 \
//!     dist/Armorium-Setup-0.2.0-x64.exe armorium-gui.exe armorium.exe armorium_apo.dll LICENSE
//! armorium-pack info dist/Armorium-Setup-0.2.0-x64.exe
//! ```

#[path = "payload.rs"]
mod payload;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
usage:
  armorium-pack --installer INSTALLER.exe [--version X.Y.Z] OUT.exe FILE...
  armorium-pack info EXE";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("armorium-pack: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    if let [cmd, path] = args {
        if cmd == "info" {
            return match payload::Payload::open(path.as_ref()).map_err(|e| e.to_string())? {
                Some(p) => {
                    println!("{}", p.version);
                    Ok(())
                }
                None => Err(format!("{path}: no program packed")),
            };
        }
    }
    let mut installer = None;
    let mut version = env!("CARGO_PKG_VERSION").to_string();
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--installer" => installer = it.next().map(PathBuf::from),
            "--version" => version = it.next().ok_or(USAGE)?.clone(),
            _ => rest.push(PathBuf::from(a)),
        }
    }
    let (Some(installer), Some((out, files))) = (installer, rest.split_first()) else {
        return Err(USAGE.into());
    };
    if files.is_empty() {
        return Err(USAGE.into());
    }
    payload::pack(&installer, files, &version, out).map_err(|e| e.to_string())?;
    println!(
        "{}: Armorium {version}, {} files",
        out.display(),
        files.len()
    );
    Ok(())
}
