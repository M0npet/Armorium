//! `armorium eq …` — the equaliser and Armorium's sound engine.

use armorium_eq::{EqState, FREQS, PRESETS};

/// Settings name of the ROG Theta 7.1 (same as in the app).
const DEVICE: &str = "rog-theta-71";

pub const USAGE: &str = "\
  eq show                               ROG Theta 7.1: equaliser settings
  eq on | eq off                        switch the equaliser
  eq preset <0-4>                       Flat, Bass boost, Voice, Treble,
                                        Footsteps
  eq band <1-10> <DB>                   one band, -12..12 dB
  eq preamp <DB>                        preamp, -12..0 dB
  eq outputs                            list audio outputs (Windows)
  eq status [OUTPUT]                    is the engine on the output?
  eq install [OUTPUT]                   put the engine on the output (the
                                        Theta by default); Administrator,
                                        restarts Windows Audio
  eq remove [OUTPUT]                    give the output its effects back";

/// Runs an `eq` command; `None` means the arguments were wrong.
pub fn run(args: &[&str]) -> Option<Result<(), String>> {
    let num = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite());
    let change = |f: &dyn Fn(&mut EqState)| {
        let mut eq = armorium_engine::read_settings(DEVICE).unwrap_or_default();
        f(&mut eq);
        save(&eq)
    };
    Some(match args {
        ["show"] => {
            show(&armorium_engine::read_settings(DEVICE).unwrap_or_default());
            Ok(())
        }
        ["on"] => change(&|e| e.on = true),
        ["off"] => change(&|e| e.on = false),
        ["preset", n] => {
            let n: usize = n.parse().ok().filter(|n| *n < PRESETS.len())?;
            change(&|e| {
                e.apply_preset(n);
                e.on = true;
            })
        }
        ["band", i, db] => {
            let i: usize = i.parse().ok().filter(|i| (1..=FREQS.len()).contains(i))?;
            let db = num(db)?;
            change(&|e| e.set_band(i - 1, db))
        }
        ["preamp", db] => {
            let db = num(db)?;
            change(&|e| e.set_preamp(db))
        }
        ["outputs"] => outputs(),
        ["status", rest @ ..] if rest.len() <= 1 => status(rest.first().copied()),
        ["install", rest @ ..] if rest.len() <= 1 => install(rest.first().copied()),
        ["remove", rest @ ..] if rest.len() <= 1 => remove(rest.first().copied()),
        _ => return None,
    })
}

fn save(eq: &EqState) -> Result<(), String> {
    let path = armorium_engine::write_settings(DEVICE, eq)
        .map_err(|e| format!("can't write the settings: {e}"))?;
    show(eq);
    println!("saved to {}", path.display());
    Ok(())
}

fn show(eq: &EqState) {
    println!(
        "equaliser {}, preamp {} dB",
        if eq.on { "on" } else { "off" },
        eq.preamp
    );
    for (i, (f, g)) in FREQS.iter().zip(eq.gains).enumerate() {
        println!("  {:>2}  {:>5} Hz  {:+5.1} dB", i + 1, f, g);
    }
}

#[cfg(not(windows))]
fn outputs() -> Result<(), String> {
    Err("the sound engine is Windows-only (on Linux use PipeWire)".into())
}
#[cfg(not(windows))]
fn status(_: Option<&str>) -> Result<(), String> {
    outputs()
}
#[cfg(not(windows))]
fn install(_: Option<&str>) -> Result<(), String> {
    outputs()
}
#[cfg(not(windows))]
fn remove(_: Option<&str>) -> Result<(), String> {
    outputs()
}

#[cfg(windows)]
// `Result` like the version for other systems, which fails.
#[allow(clippy::unnecessary_wraps)]
fn outputs() -> Result<(), String> {
    for o in armorium_engine::find_outputs() {
        let mark = if o.active { "*" } else { " " };
        println!("{mark} {}  {} / {}", o.id, o.name, o.device);
    }
    println!("(* = active)");
    Ok(())
}

/// The output given, or the active ROG Theta.
#[cfg(windows)]
fn pick(output: Option<&str>) -> Result<String, String> {
    if let Some(o) = output {
        return Ok(o.to_string());
    }
    armorium_engine::find_outputs()
        .into_iter()
        .find(|o| o.active && o.device.contains("ROG Theta"))
        .map(|o| o.id)
        .ok_or_else(|| "no active ROG Theta output; pass an id from `eq outputs`".into())
}

#[cfg(windows)]
fn status(output: Option<&str>) -> Result<(), String> {
    let id = pick(output)?;
    let s = armorium_engine::status(&id).map_err(|e| format!("{id}: {e}"))?;
    println!("output   {id}");
    println!(
        "engine   {}",
        if s.installed {
            "installed"
        } else {
            "not installed"
        }
    );
    println!("dll      {}", s.dll.as_deref().unwrap_or("-"));
    println!("settings {}", s.settings.as_deref().unwrap_or("-"));
    Ok(())
}

#[cfg(windows)]
fn install(output: Option<&str>) -> Result<(), String> {
    let id = pick(output)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dll = exe.with_file_name(armorium_eq::engine::DLL_NAME);
    if !dll.exists() {
        return Err(format!("{} not found (build armorium-apo)", dll.display()));
    }
    armorium_engine::set_wanted(DEVICE, false, true)
        .map_err(|e| format!("install failed: {e} (run as Administrator)"))?;
    armorium_engine::install(&id, DEVICE, &dll)
        .map_err(|e| format!("install failed: {e} (run as Administrator)"))?;
    println!("engine installed on {id}; Windows Audio restarted");
    status(Some(&id))
}

#[cfg(windows)]
fn remove(output: Option<&str>) -> Result<(), String> {
    let id = pick(output)?;
    // Armorium would otherwise put it back on the headset.
    armorium_engine::set_wanted(DEVICE, false, false)
        .map_err(|e| format!("remove failed: {e} (run as Administrator)"))?;
    armorium_engine::remove(&id)
        .map_err(|e| format!("remove failed: {e} (run as Administrator)"))?;
    println!("engine removed from {id}; Windows Audio restarted");
    Ok(())
}
