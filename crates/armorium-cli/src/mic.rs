//! `armorium mic …` — the microphone: voice chain settings, level, mute and
//! the engine on the microphone.

use armorium_voice::{VoiceState, PRESETS};

/// Settings name of the ROG Theta 7.1 (same as in the app).
const DEVICE: &str = "rog-theta-71";

pub const USAGE: &str = "\
  mic show                              ROG Theta 7.1: microphone settings
  mic on | mic off                      switch the voice chain
  mic preset <0-3>                      Natural, Clear voice, Noisy room,
                                        Broadcast
  mic denoise <0-100>                   noise suppression, %
  mic gate off | mic gate <DB>          noise gate threshold, -80..-20 dBFS
  mic lowcut on|off                     cut rumble below 100 Hz
  mic clarity <DB>                      presence boost, 0..12 dB
  mic compressor <0-100>                even out loud and quiet speech, %
  mic gain <DB>                         extra gain, 0..24 dB
  mic inputs                            list microphones (Windows)
  mic level [0-100]                     show or set the sensitivity
  mic mute on|off                       mute the microphone
  mic status [INPUT]                    is the engine on the microphone?
  mic install [INPUT]                   put the engine on the microphone
                                        (the Theta by default; replaces
                                        ASUS's noise cancelling, which is
                                        saved); Administrator, restarts
                                        Windows Audio
  mic remove [INPUT]                    give the microphone its effects back";

/// Runs a `mic` command; `None` means the arguments were wrong.
pub fn run(args: &[&str]) -> Option<Result<(), String>> {
    let num = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite());
    let int = |s: &str| s.parse::<i32>().ok();
    let change = |f: &dyn Fn(&mut VoiceState)| {
        let mut v = armorium_engine::read_voice_settings(DEVICE).unwrap_or_default();
        f(&mut v);
        save(&v)
    };
    Some(match args {
        ["show"] => {
            show(&armorium_engine::read_voice_settings(DEVICE).unwrap_or_default());
            Ok(())
        }
        ["on"] => change(&|v| v.on = true),
        ["off"] => change(&|v| v.on = false),
        ["preset", n] => {
            let n: usize = n.parse().ok().filter(|n| *n < PRESETS.len())?;
            change(&|v| {
                v.apply_preset(n);
                v.on = true;
            })
        }
        ["denoise", p] => {
            let p = int(p)?;
            change(&|v| v.set_denoise(p))
        }
        ["gate", "off"] => change(&|v| v.gate = false),
        ["gate", db] => {
            let db = num(db)?;
            change(&|v| {
                v.gate = true;
                v.set_gate_db(db);
            })
        }
        ["lowcut", s @ ("on" | "off")] => {
            let on = *s == "on";
            change(&|v| v.low_cut = on)
        }
        ["clarity", db] => {
            let db = num(db)?;
            change(&|v| v.set_clarity(db))
        }
        ["compressor", p] => {
            let p = int(p)?;
            change(&|v| v.set_compressor(p))
        }
        ["gain", db] => {
            let db = num(db)?;
            change(&|v| v.set_gain(db))
        }
        ["inputs"] => windows::inputs(),
        ["level"] => windows::level(None),
        ["level", p] => windows::level(Some(int(p)?.clamp(0, 100))),
        ["mute", s @ ("on" | "off")] => windows::mute(*s == "on"),
        ["status", rest @ ..] if rest.len() <= 1 => windows::status(rest.first().copied()),
        ["install", rest @ ..] if rest.len() <= 1 => windows::install(rest.first().copied()),
        ["remove", rest @ ..] if rest.len() <= 1 => windows::remove(rest.first().copied()),
        _ => return None,
    })
}

fn save(v: &VoiceState) -> Result<(), String> {
    let path = armorium_engine::write_voice_settings(DEVICE, v)
        .map_err(|e| format!("can't write the settings: {e}"))?;
    show(v);
    println!("saved to {}", path.display());
    Ok(())
}

fn show(v: &VoiceState) {
    let onoff = |b: bool| if b { "on" } else { "off" };
    println!("voice chain {}", onoff(v.on));
    println!("  noise suppression  {} %", v.denoise);
    if v.gate {
        println!("  noise gate         {} dBFS", v.gate_db);
    } else {
        println!("  noise gate         off");
    }
    println!("  low cut            {}", onoff(v.low_cut));
    println!("  clarity            +{} dB", v.clarity);
    println!("  compressor         {} %", v.compressor);
    println!("  gain               +{} dB", v.gain);
    match v.preset() {
        -1 => println!("  preset             custom"),
        i => println!("  preset             {i}"),
    }
}

#[cfg(not(windows))]
mod windows {
    fn no() -> Result<(), String> {
        Err("the microphone engine is Windows-only (on Linux use PipeWire)".into())
    }
    pub fn inputs() -> Result<(), String> {
        no()
    }
    pub fn level(_: Option<i32>) -> Result<(), String> {
        no()
    }
    pub fn mute(_: bool) -> Result<(), String> {
        no()
    }
    pub fn status(_: Option<&str>) -> Result<(), String> {
        no()
    }
    pub fn install(_: Option<&str>) -> Result<(), String> {
        no()
    }
    pub fn remove(_: Option<&str>) -> Result<(), String> {
        no()
    }
}

#[cfg(windows)]
mod windows {
    use super::DEVICE;
    use armorium_engine::volume;

    // `Result` like the version for other systems, which fails.
    #[allow(clippy::unnecessary_wraps)]
    pub fn inputs() -> Result<(), String> {
        for o in armorium_engine::find_inputs() {
            let mark = if o.active { "*" } else { " " };
            println!("{mark} {}  {} / {}", o.id, o.name, o.device);
        }
        println!("(* = active)");
        Ok(())
    }

    /// The input given, or the active ROG Theta microphone.
    fn pick(input: Option<&str>) -> Result<String, String> {
        if let Some(o) = input {
            return Ok(o.to_string());
        }
        armorium_engine::find_inputs()
            .into_iter()
            .find(|o| o.active && o.device.contains("ROG Theta"))
            .map(|o| o.id)
            .ok_or_else(|| "no active ROG Theta microphone; pass an id from `mic inputs`".into())
    }

    pub fn level(set: Option<i32>) -> Result<(), String> {
        let id = pick(None)?;
        if let Some(p) = set {
            volume::set_level(&id, p as f32 / 100.0).map_err(|e| e.to_string())?;
        }
        let (level, mute) = volume::get(&id).map_err(|e| e.to_string())?;
        println!(
            "microphone {id}: level {:.0} %{}",
            level * 100.0,
            if mute { ", muted" } else { "" }
        );
        Ok(())
    }

    pub fn mute(on: bool) -> Result<(), String> {
        let id = pick(None)?;
        volume::set_mute(&id, on).map_err(|e| e.to_string())?;
        level(None)
    }

    pub fn status(input: Option<&str>) -> Result<(), String> {
        let id = pick(input)?;
        let s = armorium_engine::status(&id).map_err(|e| format!("{id}: {e}"))?;
        println!("input    {id}");
        println!(
            "engine   {}",
            if s.installed {
                "installed"
            } else {
                "not installed"
            }
        );
        println!("effect   {}", s.effect.as_deref().unwrap_or("-"));
        println!("dll      {}", s.dll.as_deref().unwrap_or("-"));
        println!("settings {}", s.settings.as_deref().unwrap_or("-"));
        Ok(())
    }

    pub fn install(input: Option<&str>) -> Result<(), String> {
        let id = pick(input)?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let dll = exe.with_file_name(armorium_eq::engine::DLL_NAME);
        if !dll.exists() {
            return Err(format!("{} not found (build armorium-apo)", dll.display()));
        }
        armorium_engine::set_wanted(DEVICE, true, true)
            .map_err(|e| format!("install failed: {e} (run as Administrator)"))?;
        armorium_engine::install(&id, DEVICE, &dll)
            .map_err(|e| format!("install failed: {e} (run as Administrator)"))?;
        println!("microphone engine installed on {id}; Windows Audio restarted");
        status(Some(&id))
    }

    pub fn remove(input: Option<&str>) -> Result<(), String> {
        let id = pick(input)?;
        // Armorium would otherwise put it back on the headset.
        armorium_engine::set_wanted(DEVICE, true, false)
            .map_err(|e| format!("remove failed: {e} (run as Administrator)"))?;
        armorium_engine::remove(&id)
            .map_err(|e| format!("remove failed: {e} (run as Administrator)"))?;
        println!("microphone engine removed from {id}; its own effects are back");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_arguments_are_rejected() {
        assert!(run(&["preset", "9"]).is_none());
        assert!(run(&["denoise", "lots"]).is_none());
        assert!(run(&["lowcut", "maybe"]).is_none());
        assert!(run(&["gate"]).is_none());
        assert!(run(&["level", "x"]).is_none());
        assert!(run(&["nope"]).is_none());
    }
}
