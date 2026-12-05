//! `armorium sound …` — effects after the equaliser and the output volume.

use armorium_eq::sound::{CHANNEL_NAMES, REVERBS};
use armorium_eq::SoundState;

/// Settings name of the ROG Theta 7.1 (same as in the app).
const DEVICE: &str = "rog-theta-71";

pub const USAGE: &str = "\
  sound show                            ROG Theta 7.1: effects after the
                                        equaliser (needs the engine,
                                        `eq install`)
  sound bass <DB>                       bass boost, 0..12 dB
  sound clarity <DB>                    voice clarity, 0..12 dB
  sound compressor <0-100>              compressor, %
  sound surround on|off                 spread front left/right over 7.1
  sound reverb off|room|hall            reverb
  sound channel <1-8> <DB>              gain of FL FR C LFE BL BR SL SR,
                                        -24..6 dB
  sound reset                           everything back to neutral
  sound volume [0-100]                  show or set the output volume
  sound mute on|off                     mute the output
  sound format                          the output's sample rate and bit
                                        depth, and the ones it takes
  sound format <BITS>/<HZ>|default      set it (like 24/48000), or the
                                        driver's default";

/// Runs a `sound` command; `None` means the arguments were wrong.
pub fn run(args: &[&str]) -> Option<Result<(), String>> {
    let num = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite());
    let change = |f: &dyn Fn(&mut SoundState)| {
        let mut s = armorium_engine::read_sound(DEVICE).unwrap_or_default();
        f(&mut s);
        save(&s)
    };
    Some(match args {
        ["show"] => {
            show(&armorium_engine::read_sound(DEVICE).unwrap_or_default());
            Ok(())
        }
        ["bass", db] => {
            let db = num(db)?;
            change(&|s| s.set_bass(db))
        }
        ["clarity", db] => {
            let db = num(db)?;
            change(&|s| s.set_clarity(db))
        }
        ["compressor", p] => {
            let p: i32 = p.parse().ok()?;
            change(&|s| s.set_compressor(p))
        }
        ["surround", v @ ("on" | "off")] => {
            let on = *v == "on";
            change(&|s| s.surround = on)
        }
        ["reverb", r] => {
            let r = ["off", "room", "hall"].iter().position(|n| n == r)? as i32;
            change(&|s| s.set_reverb(r))
        }
        ["channel", i, db] => {
            let i: usize = i
                .parse()
                .ok()
                .filter(|i| (1..=CHANNEL_NAMES.len()).contains(i))?;
            let db = num(db)?;
            change(&|s| s.set_channel(i - 1, db))
        }
        ["reset"] => change(&|s| *s = SoundState::default()),
        ["volume"] => windows::volume(None),
        ["volume", p] => windows::volume(Some(p.parse::<i32>().ok()?.clamp(0, 100))),
        ["mute", v @ ("on" | "off")] => windows::mute(*v == "on"),
        ["format"] => windows::format(None),
        ["format", "default"] => windows::format(Some(None)),
        ["format", f] => windows::format(Some(Some(armorium_engine::OutFormat::parse(f)?))),
        _ => return None,
    })
}

fn save(s: &SoundState) -> Result<(), String> {
    let path = armorium_engine::write_sound(DEVICE, s)
        .map_err(|e| format!("can't write the settings: {e}"))?;
    show(s);
    println!("saved to {}", path.display());
    Ok(())
}

fn show(s: &SoundState) {
    let reverb = ["off", "room", "hall"][usize::from(s.reverb.min(REVERBS - 1))];
    println!(
        "bass +{} dB, clarity +{} dB, compressor {} %",
        s.bass, s.clarity, s.compressor
    );
    println!(
        "surround {}, reverb {reverb}",
        if s.surround { "on" } else { "off" }
    );
    let ch: Vec<String> = CHANNEL_NAMES
        .iter()
        .zip(s.channels)
        .map(|(n, g)| format!("{n} {g:+}"))
        .collect();
    println!("channels (dB): {}", ch.join("  "));
}

#[cfg(not(windows))]
mod windows {
    pub fn volume(_: Option<i32>) -> Result<(), String> {
        Err("the output volume is Windows-only here".into())
    }
    pub fn mute(_: bool) -> Result<(), String> {
        volume(None)
    }
    pub fn format(_: Option<Option<armorium_engine::OutFormat>>) -> Result<(), String> {
        Err("the output format is Windows-only here".into())
    }
}

#[cfg(windows)]
mod windows {
    use armorium_engine::volume;

    /// The active ROG Theta output.
    fn pick() -> Result<String, String> {
        armorium_engine::find_outputs()
            .into_iter()
            .find(|o| o.active && o.device.contains("ROG Theta"))
            .map(|o| o.id)
            .ok_or_else(|| "no active ROG Theta output".into())
    }

    pub fn volume(set: Option<i32>) -> Result<(), String> {
        let id = pick()?;
        if let Some(p) = set {
            volume::set_level(&id, p as f32 / 100.0).map_err(|e| e.to_string())?;
        }
        let (level, mute) = volume::get(&id).map_err(|e| e.to_string())?;
        println!(
            "output {id}: volume {:.0} %{}",
            level * 100.0,
            if mute { ", muted" } else { "" }
        );
        Ok(())
    }

    pub fn mute(on: bool) -> Result<(), String> {
        let id = pick()?;
        volume::set_mute(&id, on).map_err(|e| e.to_string())?;
        volume(None)
    }

    /// Shows (`None`) or sets the format; `Some(None)` = driver default.
    pub fn format(set: Option<Option<armorium_engine::OutFormat>>) -> Result<(), String> {
        use armorium_engine::format;
        let id = pick()?;
        match set {
            Some(Some(f)) => format::set(&id, f),
            Some(None) => format::reset(&id),
            None => Ok(()),
        }
        .map_err(|e| e.to_string())?;
        let now = format::current(&id).map_err(|e| e.to_string())?;
        println!("output {id}: {}", now.label());
        let list = format::supported(&id).map_err(|e| e.to_string())?;
        let list: Vec<String> = list
            .iter()
            .map(|f| format!("{}/{}", f.bits, f.rate))
            .collect();
        println!("takes: {}", list.join("  "));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_arguments_are_rejected() {
        assert!(run(&["reverb", "cave"]).is_none());
        assert!(run(&["channel", "9", "0"]).is_none());
        assert!(run(&["surround", "maybe"]).is_none());
        assert!(run(&["volume", "x"]).is_none());
        assert!(run(&["format", "20/48000"]).is_none());
    }
}
