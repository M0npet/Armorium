//! `armorium` — command-line front end.

mod eq;
mod mic;
mod profile;
mod setup;
mod sound;

use armorium_core::{
    anim::Animation, ControlRequest, Error, Lighting, Result, Rgb, Transport, UsbId,
};
use armorium_devices::{rog_theta71, DRIVERS};
use std::{
    process::ExitCode,
    time::{Duration, Instant},
};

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
    let result = match args.as_slice() {
        ["drivers"] => {
            list_drivers();
            Ok(())
        }
        ["theta", "led", "modes"] => theta_modes(),
        ["theta", "led", "anim", rest @ ..] => {
            let raw = rest.contains(&"--raw");
            let rest: Vec<&str> = rest.iter().copied().filter(|a| *a != "--raw").collect();
            match parse_anim(&rest) {
                Some(cmd) => theta_anim(cmd, correction(raw)),
                None => return usage_error(),
            }
        }
        ["theta", "led", rest @ ..] => {
            let raw = rest.contains(&"--raw");
            let rest: Vec<&str> = rest.iter().copied().filter(|a| *a != "--raw").collect();
            match parse_theta_led(&rest) {
                Some((action, dry_run)) => theta_led(action, dry_run, correction(raw)),
                None => return usage_error(),
            }
        }
        ["eq" | "mic" | "sound" | "profile" | "setup" | "firmware", rest @ ..] => {
            let r = match args[0] {
                "eq" => eq::run(rest),
                "setup" => setup::run_setup(rest),
                "firmware" => setup::run_firmware(rest),
                "mic" => mic::run(rest),
                "profile" => profile::run(rest),
                _ => sound::run(rest),
            };
            return match r {
                Some(Ok(())) => ExitCode::SUCCESS,
                Some(Err(e)) => {
                    eprintln!("error: {e}");
                    ExitCode::FAILURE
                }
                None => usage_error(),
            };
        }
        [] | ["help" | "-h" | "--help"] => {
            println!(
                "{USAGE}\n\nequaliser:\n  {}\n\nsound:\n  {}\n\nmicrophone:\n  {}\n\nprofiles:\n  {}\n\ndriver:\n  {}",
                eq::USAGE,
                sound::USAGE,
                mic::USAGE,
                profile::USAGE,
                setup::USAGE
            );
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
    eprintln!(
        "invalid arguments\n\n{USAGE}\n\nequaliser:\n  {}\n\nsound:\n  {}\n\nmicrophone:\n  {}\n\nprofiles:\n  {}",
        eq::USAGE,
        sound::USAGE,
        mic::USAGE,
        profile::USAGE
    );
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
    Leds(Vec<Rgb>),
    Bench { frames: u32, lean: bool },
}

/// Parses `RRGGBB` (an optional leading `#` is allowed).
fn parse_hex_color(s: &str) -> Option<Rgb> {
    let s = s.strip_prefix('#').unwrap_or(s);
    if s.len() != 6 || !s.is_ascii() {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    Some(Rgb::new(byte(0)?, byte(2)?, byte(4)?))
}

/// Parses the words after `theta led`; `None` means a usage error.
fn parse_theta_led<'a>(args: &[&'a str]) -> Option<(LedAction<'a>, bool)> {
    let dry_run = args.contains(&"--dry-run");
    let save = args.contains(&"--save");
    let lean = args.contains(&"--lean");
    let words: Vec<&str> = args
        .iter()
        .copied()
        .filter(|a| !matches!(*a, "--dry-run" | "--save" | "--lean"))
        .collect();
    if lean && words.first() != Some(&"bench") {
        return None;
    }
    let action = match words.as_slice() {
        ["off"] if !save => LedAction::Off,
        ["reset"] if !save => LedAction::Reset,
        ["effect", mode] if !save => LedAction::Effect(mode),
        ["color", r, g, b] => LedAction::Color(
            Rgb::new(r.parse().ok()?, g.parse().ok()?, b.parse().ok()?),
            save,
        ),
        ["leds", colors @ ..] if !save && colors.len() == rog_theta71::LED_COUNT => {
            LedAction::Leds(
                colors
                    .iter()
                    .map(|c| parse_hex_color(c))
                    .collect::<Option<_>>()?,
            )
        }
        ["bench"] if !save => LedAction::Bench { frames: 200, lean },
        ["bench", "--frames", n] if !save => LedAction::Bench {
            frames: n.parse().ok().filter(|&n| n > 0)?,
            lean,
        },
        _ => return None,
    };
    Some((action, dry_run))
}

/// A parsed `theta led anim ...` command.
#[derive(Debug, PartialEq)]
struct AnimCmd {
    anim: Animation,
    fps: u32,
    /// How long to run; 0 means until the process is stopped.
    seconds: f32,
    dry_run: bool,
}

/// Parses the words after `theta led anim`; `None` means a usage error.
fn parse_anim(args: &[&str]) -> Option<AnimCmd> {
    let mut words = Vec::new();
    let (mut period, mut spread) = (None, 0.25f32);
    let (mut fps, mut seconds, mut dry_run) = (30u32, 0f32, false);
    let mut it = args.iter().copied();
    while let Some(a) = it.next() {
        match a {
            "--dry-run" => dry_run = true,
            "--period" => period = Some(it.next()?.parse::<f32>().ok().filter(|p| *p > 0.0)?),
            "--spread" => spread = it.next()?.parse().ok()?,
            "--fps" => fps = it.next()?.parse().ok().filter(|f| (1..=60).contains(f))?,
            "--seconds" => seconds = it.next()?.parse::<f32>().ok().filter(|s| *s >= 0.0)?,
            _ if a.starts_with("--") => return None,
            _ => words.push(a),
        }
    }
    let (name, colors) = words.split_first()?;
    let period = period.unwrap_or_else(|| Animation::default_period(name));
    let colors: Vec<Rgb> = colors
        .iter()
        .map(|c| parse_hex_color(c))
        .collect::<Option<_>>()?;
    let anim = match (*name, colors.as_slice()) {
        ("breathe", [c]) => Animation::Breathe { color: *c, period },
        ("rainbow", []) => Animation::Rainbow { period, spread },
        ("wave", [a, b]) => Animation::Wave {
            a: *a,
            b: *b,
            period,
        },
        ("cycle", cs) if !cs.is_empty() => Animation::Cycle {
            colors: cs.to_vec(),
            period,
        },
        ("strobe", [c]) => Animation::Strobe { color: *c, period },
        ("flicker", [c]) => Animation::Flicker { color: *c, period },
        ("starry", [c, bg]) => Animation::Starry {
            color: *c,
            background: *bg,
            period,
        },
        _ => return None,
    };
    // A dry run prints every request, so it stops after a second.
    if dry_run && seconds == 0.0 {
        seconds = 1.0;
    }
    Some(AnimCmd {
        anim,
        fps,
        seconds,
        dry_run,
    })
}

/// Plays an animation on the Theta at a steady frame rate.
fn theta_anim(cmd: AnimCmd, correction: rog_theta71::ColorCorrection) -> Result<()> {
    let id = rog_theta71::IDS[0];
    let transport: Box<dyn Transport> = if cmd.dry_run {
        Box::new(DryRun::default())
    } else {
        open_usb(id)?
    };
    let mut theta = rog_theta71::ThetaLighting::new(transport).with_correction(correction);
    let until = if cmd.seconds > 0.0 {
        format!("for {} s", cmd.seconds)
    } else {
        "until Ctrl+C".to_string()
    };
    println!(
        "ROG Theta 7.1: {} at {} frames/s {until}",
        cmd.anim.name(),
        cmd.fps
    );
    let dt = 1.0 / f64::from(cmd.fps);
    let start = Instant::now();
    let (mut frames, mut late, mut slowest) = (0u32, 0u32, 0f64);
    loop {
        let t = start.elapsed().as_secs_f64();
        if cmd.seconds > 0.0 && t >= f64::from(cmd.seconds) {
            break;
        }
        let sent = Instant::now();
        theta.frame(&cmd.anim.frame(t as f32, &rog_theta71::LED_POSITIONS))?;
        slowest = slowest.max(sent.elapsed().as_secs_f64() * 1000.0);
        frames += 1;
        let next = start + Duration::from_secs_f64(f64::from(frames) * dt);
        if Instant::now() >= next {
            late += 1;
        } else {
            wait_until(next);
        }
    }
    println!(
        "ROG Theta 7.1: {frames} frames in {:.1} s, {late} late, slowest {slowest:.1} ms",
        start.elapsed().as_secs_f64()
    );
    Ok(())
}

/// Waits until `deadline`. `sleep` on Windows wakes on a ~15 ms tick by
/// default, which makes frames uneven, so it sleeps to 2 ms before the
/// deadline and yields for the rest.
fn wait_until(deadline: Instant) {
    const SPIN: Duration = Duration::from_millis(2);
    let now = Instant::now();
    if deadline > now + SPIN {
        std::thread::sleep(deadline - now - SPIN);
    }
    while Instant::now() < deadline {
        std::thread::yield_now();
    }
}

/// The Theta's colour correction, or none for `--raw`.
fn correction(raw: bool) -> rog_theta71::ColorCorrection {
    if raw {
        rog_theta71::ColorCorrection::NONE
    } else {
        rog_theta71::ColorCorrection::THETA
    }
}

fn theta_modes() -> Result<()> {
    let mut device = open_theta(true, correction(false))?;
    for mode in device.lighting().expect("the Theta has lighting").modes() {
        println!("{:>2}  {}", mode.raw, mode.id);
    }
    Ok(())
}

fn open_theta(
    dry_run: bool,
    correction: rog_theta71::ColorCorrection,
) -> Result<Box<dyn armorium_core::Device>> {
    let id = rog_theta71::IDS[0];
    let transport: Box<dyn Transport> = if dry_run {
        Box::new(DryRun::default())
    } else {
        open_usb(id)?
    };
    Ok(rog_theta71::open_with(id, transport, correction))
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

fn theta_led(
    action: LedAction,
    dry_run: bool,
    correction: rog_theta71::ColorCorrection,
) -> Result<()> {
    let mut device = open_theta(dry_run, correction)?;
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
        LedAction::Leds(colors) => {
            lighting.set_leds(&colors)?;
            let list: Vec<String> = colors
                .iter()
                .map(|c| format!("{:02X}{:02X}{:02X}", c.r, c.g, c.b))
                .collect();
            format!("LED colours {} set", list.join(" "))
        }
        LedAction::Bench { frames, lean } => {
            drop(device);
            return theta_bench(frames, lean, dry_run, correction);
        }
    };
    println!("{name}: {done}");
    Ok(())
}

/// Frame `i` of the bench animation: red, green, blue and white chasing
/// round the four LEDs, one step per frame.
fn bench_frame(i: u32) -> Vec<Rgb> {
    const BASE: [Rgb; 4] = [
        Rgb::new(255, 0, 0),
        Rgb::new(0, 255, 0),
        Rgb::new(0, 0, 255),
        Rgb::new(255, 255, 255),
    ];
    (0..BASE.len())
        .map(|led| BASE[(led + i as usize) % BASE.len()])
        .collect()
}

/// What `theta led bench` drives.
enum Target {
    /// [`rog_theta71::ThetaLighting::frame`]: LED writes only.
    Lean(rog_theta71::ThetaLighting),
    /// [`Lighting::set_leds`]: the full ASUS `SetLEDColors` sequence.
    Asus(Box<dyn armorium_core::Device>),
}

/// Sends `frames` frames back to back and reports the timing.
fn theta_bench(
    frames: u32,
    lean: bool,
    dry_run: bool,
    correction: rog_theta71::ColorCorrection,
) -> Result<()> {
    let id = rog_theta71::IDS[0];
    let transport: Box<dyn Transport> = if dry_run {
        Box::new(DryRun::default())
    } else {
        open_usb(id)?
    };
    let mut target = if lean {
        Target::Lean(rog_theta71::ThetaLighting::new(transport).with_correction(correction))
    } else {
        Target::Asus(rog_theta71::open_with(id, transport, correction))
    };
    let start = Instant::now();
    let mut slowest = 0f64;
    for i in 0..frames {
        let t = Instant::now();
        let colors = bench_frame(i);
        match &mut target {
            Target::Lean(l) => l.frame(&colors)?,
            Target::Asus(d) => d
                .lighting()
                .expect("the Theta has lighting")
                .set_leds(&colors)?,
        }
        slowest = slowest.max(t.elapsed().as_secs_f64() * 1000.0);
    }
    let total = start.elapsed().as_secs_f64();
    let style = if lean { "lean" } else { "ASUS-exact" };
    println!(
        "ROG Theta 7.1: {frames} {style} frames in {:.0} ms: {:.2} ms/frame average, \
         {slowest:.2} ms slowest, {:.1} frames/s",
        total * 1000.0,
        total * 1000.0 / f64::from(frames),
        f64::from(frames) / total
    );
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
    fn parses_per_led_and_bench_commands() {
        assert_eq!(
            parse_theta_led(&["leds", "FF0000", "#00ff00", "0000FF", "ffffff"]),
            Some((
                LedAction::Leds(vec![
                    Rgb::new(255, 0, 0),
                    Rgb::new(0, 255, 0),
                    Rgb::new(0, 0, 255),
                    Rgb::new(255, 255, 255),
                ]),
                false
            ))
        );
        assert_eq!(
            parse_theta_led(&["bench", "--dry-run"]),
            Some((
                LedAction::Bench {
                    frames: 200,
                    lean: false
                },
                true
            ))
        );
        assert_eq!(
            parse_theta_led(&["bench", "--frames", "50", "--lean"]),
            Some((
                LedAction::Bench {
                    frames: 50,
                    lean: true
                },
                false
            ))
        );
        assert_eq!(
            parse_theta_led(&["leds", "FF0000", "00FF00", "0000FF"]),
            None
        );
        assert_eq!(
            parse_theta_led(&["leds", "FF0000", "00FF00", "0000FF", "GG0000"]),
            None
        );
        assert_eq!(parse_theta_led(&["bench", "--frames", "0"]), None);
        assert_eq!(parse_theta_led(&["off", "--lean"]), None);
    }

    #[test]
    fn bench_frames_chase_round_the_leds() {
        assert_eq!(bench_frame(1)[0], bench_frame(0)[1]);
        assert_eq!(bench_frame(4), bench_frame(0));
    }

    #[test]
    fn parses_anim_commands() {
        let red = Rgb::new(255, 0, 0);
        let blue = Rgb::new(0, 0, 255);
        assert_eq!(
            parse_anim(&["breathe", "FF0000"]),
            Some(AnimCmd {
                anim: Animation::Breathe {
                    color: red,
                    period: 4.0
                },
                fps: 30,
                seconds: 0.0,
                dry_run: false
            })
        );
        assert_eq!(
            parse_anim(&[
                "wave",
                "FF0000",
                "0000FF",
                "--period",
                "2",
                "--seconds",
                "10"
            ]),
            Some(AnimCmd {
                anim: Animation::Wave {
                    a: red,
                    b: blue,
                    period: 2.0
                },
                fps: 30,
                seconds: 10.0,
                dry_run: false
            })
        );
        assert_eq!(
            parse_anim(&["rainbow", "--spread", "0.5", "--fps", "20", "--dry-run"]),
            Some(AnimCmd {
                anim: Animation::Rainbow {
                    period: 8.0,
                    spread: 0.5
                },
                fps: 20,
                seconds: 1.0,
                dry_run: true
            })
        );
        assert!(matches!(
            parse_anim(&["cycle", "FF0000", "0000FF", "00FF00"]),
            Some(AnimCmd {
                anim: Animation::Cycle { .. },
                ..
            })
        ));
    }

    #[test]
    fn parses_new_anim_commands() {
        let red = Rgb::new(255, 0, 0);
        let blue = Rgb::new(0, 0, 255);
        let anim = |w: &[&str]| parse_anim(w).map(|c| c.anim);
        assert_eq!(
            anim(&["strobe", "FF0000"]),
            Some(Animation::Strobe {
                color: red,
                period: 0.5
            })
        );
        assert_eq!(
            anim(&["flicker", "FF0000", "--period", "0.2"]),
            Some(Animation::Flicker {
                color: red,
                period: 0.2
            })
        );
        assert_eq!(
            anim(&["starry", "FF0000", "0000FF"]),
            Some(Animation::Starry {
                color: red,
                background: blue,
                period: 0.9
            })
        );
        assert_eq!(anim(&["strobe"]), None);
        assert_eq!(anim(&["starry", "FF0000"]), None);
    }

    #[test]
    fn rejects_bad_anim_commands() {
        assert_eq!(parse_anim(&[]), None);
        assert_eq!(parse_anim(&["breathe"]), None);
        assert_eq!(parse_anim(&["rainbow", "FF0000"]), None);
        assert_eq!(parse_anim(&["wave", "FF0000"]), None);
        assert_eq!(parse_anim(&["cycle"]), None);
        assert_eq!(parse_anim(&["spin"]), None);
        assert_eq!(parse_anim(&["breathe", "FF0000", "--fps", "0"]), None);
        assert_eq!(parse_anim(&["breathe", "FF0000", "--period", "-1"]), None);
        assert_eq!(parse_anim(&["breathe", "FF0000", "--period"]), None);
        assert_eq!(parse_anim(&["breathe", "FF0000", "--loud"]), None);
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
