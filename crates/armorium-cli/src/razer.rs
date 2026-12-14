//! `armorium razer …` — Razer keyboards and mice.

use armorium_razer::{
    command::{self, Effect, Led, Rgb, NOSTORE, VARSTORE},
    device::{Feature, MODELS},
    exchange, open, DryRun, Link, Model, Report,
};

pub const USAGE: &str = "\
  razer list                            Razer devices found, and the models
                                        Armorium knows
  razer info                            firmware, serial, battery, DPI,
                                        polling rate, lighting ...
  razer dpi <X> [Y]                     mouse: DPI (Y = X if left out)
  razer stages <ACTIVE> <DPI>...        mouse: 1-5 DPI stages (each DPI or
                                        XxY) and the active one (1-5)
  razer poll <125|500|1000>             mouse: polling rate in Hz
  razer sleep <SECONDS>                 mouse: sleep after 60-900 s idle
  razer low-battery <PERCENT>           mouse: warning level (5 % or more)
  razer brightness <PERCENT>            keyboard: backlight 0-100 %
  razer light off|spectrum              keyboard: backlight effect
  razer light static <RRGGBB>
  razer light breathe [RRGGBB [RRGGBB]] (no colour: random colours)
  razer light wave [left|right]
  razer light reactive <RRGGBB> [1-4]   (speed: 1 fast ... 4 slow)
  razer light starlight [RRGGBB [RRGGBB]] [1-3]
  razer light frame <RRGGBB>            keyboard: one frame, every key
  razer game-mode on|off                keyboard: game mode
  razer macro-led on|off|blink          keyboard: macro-recording LED

  Options: --device <PID> (e.g. 02A7) picks one of several devices;
  --dry-run prints the requests instead of sending them (no device
  needed). Razer Synapse may hold a device: quit it if a command says the
  device is taken.";

/// Runs a `razer` command; `None` means the arguments were wrong.
pub fn run(args: &[&str]) -> Option<Result<(), String>> {
    let dry = args.contains(&"--dry-run");
    let mut pick = None;
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(&a) = it.next() {
        match a {
            "--dry-run" => {}
            "--device" => pick = Some(u16::from_str_radix(it.next()?, 16).ok()?),
            _ => rest.push(a),
        }
    }
    let need = |f| Target::new(f, pick, dry);
    Some(match rest.as_slice() {
        ["list"] => list(),
        ["info"] => info(pick, dry),
        ["dpi", x, more @ ..] => {
            let x = x.parse().ok()?;
            let y = match more {
                [] => x,
                [y] => y.parse().ok()?,
                _ => return None,
            };
            need(Feature::Dpi).and_then(|mut t| t.dpi(x, y))
        }
        ["stages", active, list @ ..] => {
            let active: u8 = active.parse().ok()?;
            let stages = list
                .iter()
                .map(|s| parse_stage(s))
                .collect::<Option<Vec<_>>>()?;
            need(Feature::DpiStages).and_then(|mut t| t.stages(active, &stages))
        }
        ["poll", hz] => {
            let req = command::set_poll_rate(hz.parse().ok()?)?;
            need(Feature::PollRate).and_then(|mut t| t.ask(req).map(drop))
        }
        ["sleep", s] => {
            let s = s.parse().ok()?;
            need(Feature::Idle).and_then(|mut t| t.ask(command::set_idle(s)).map(drop))
        }
        ["low-battery", p] => {
            let p = p.parse().ok()?;
            need(Feature::LowBattery).and_then(|mut t| t.ask(command::set_low_battery(p)).map(drop))
        }
        ["brightness", p] => {
            let p: u8 = p.parse().ok()?;
            need(Feature::Lighting).and_then(|mut t| {
                let store = t.store();
                t.ask(command::set_brightness(store, Led::Backlight, p.min(100)))
                    .map(drop)
            })
        }
        ["light", "frame", c] => {
            let c = colour(c)?;
            need(Feature::Lighting).and_then(|mut t| t.frame(c))
        }
        ["light", effect @ ..] => {
            let effect = parse_effect(effect)?;
            need(Feature::Lighting).and_then(|mut t| {
                let store = t.store();
                t.ask(command::set_effect(store, Led::Backlight, effect))
                    .map(drop)
            })
        }
        ["game-mode", v @ ("on" | "off")] => need(Feature::GameMode).and_then(|mut t| {
            t.ask(command::set_led(VARSTORE, Led::Game, *v == "on"))
                .map(drop)
        }),
        ["macro-led", v @ ("on" | "off" | "blink")] => need(Feature::MacroLed).and_then(|mut t| {
            t.ask(command::set_led(VARSTORE, Led::Macro, *v != "off"))?;
            t.ask(command::set_led_blink(VARSTORE, Led::Macro, *v == "blink"))
                .map(drop)
        }),
        _ => return None,
    })
}

/// A device to talk to (or a dry run for a model).
struct Target {
    model: &'static Model,
    link: Box<dyn Link>,
    dry: bool,
}

impl Target {
    /// The connected device with `feature` (the one with `pick` as product
    /// ID, if given); for a dry run, the model itself.
    fn new(feature: Feature, pick: Option<u16>, dry: bool) -> Result<Self, String> {
        let fits = |m: &Model| m.has(feature) && pick.map_or(true, |p| p == m.pid);
        if dry {
            let model = MODELS
                .iter()
                .filter(|m| fits(m))
                .max_by_key(|m| m.checked)
                .ok_or("no known Razer model fits")?;
            println!("dry run for {} ({})", model.name, model.usb_id());
            return Ok(Self {
                model,
                link: Box::new(DryRun::default()),
                dry,
            });
        }
        let found = open().map_err(|e| format!("can't list HID devices: {e}"))?;
        let f = found.into_iter().find(|f| fits(f.model)).ok_or_else(|| {
            "no connected Razer device can do that (see `razer list`)".to_string()
        })?;
        Ok(Self {
            model: f.model,
            link: f.link,
            dry,
        })
    }

    /// Sends `req` and returns the answer.
    fn ask(&mut self, req: Report) -> Result<Report, String> {
        exchange(self.link.as_mut(), &self.model.seal(req), self.model.wait)
            .map_err(|e| format!("{}: {e}", self.model.name))
    }

    /// Where the keyboard keeps its lighting: the active profile.
    fn store(&mut self) -> u8 {
        if self.dry {
            return VARSTORE;
        }
        self.ask(command::get_profile())
            .map_or(VARSTORE, |a| command::profile(&a))
    }

    fn dpi(&mut self, x: u16, y: u16) -> Result<(), String> {
        self.check_dpi(x)?;
        self.check_dpi(y)?;
        self.ask(command::set_dpi(VARSTORE, x, y)).map(drop)
    }

    fn stages(&mut self, active: u8, stages: &[(u16, u16)]) -> Result<(), String> {
        if stages.is_empty()
            || stages.len() > 5
            || active == 0
            || usize::from(active) > stages.len()
        {
            return Err("give 1-5 stages and an active stage among them".into());
        }
        for (x, y) in stages {
            self.check_dpi(*x)?;
            self.check_dpi(*y)?;
        }
        self.ask(command::set_stages(VARSTORE, active, stages))
            .map(drop)
    }

    fn check_dpi(&self, dpi: u16) -> Result<(), String> {
        if (100..=self.model.dpi_max).contains(&dpi) {
            Ok(())
        } else {
            Err(format!(
                "DPI {dpi}: {} takes 100-{}",
                self.model.name, self.model.dpi_max
            ))
        }
    }

    /// Every key in `c`: one frame row by row, then "show the frame".
    fn frame(&mut self, c: Rgb) -> Result<(), String> {
        let (rows, cols) = self.model.matrix;
        let row = vec![c; usize::from(cols)];
        for r in 0..rows {
            self.ask(command::frame_row(r, 0, &row))?;
        }
        self.ask(command::set_effect(NOSTORE, Led::Backlight, Effect::Custom))
            .map(drop)
    }
}

/// `razer list`.
#[allow(clippy::unnecessary_wraps)]
fn list() -> Result<(), String> {
    match open() {
        Ok(found) if found.is_empty() => println!("no Razer device Armorium knows is connected"),
        Ok(found) => {
            for f in found {
                println!("{}  {}  {}", f.model.usb_id(), f.model.name, f.path);
            }
        }
        Err(e) => println!("can't list HID devices: {e}"),
    }
    println!("\nknown models (* = checked on real hardware):");
    for m in MODELS {
        let mark = if m.checked { "*" } else { " " };
        println!("{mark} {}  {}", m.usb_id(), m.name);
    }
    Ok(())
}

/// `razer info`: everything that can be read, device by device.
fn info(pick: Option<u16>, dry: bool) -> Result<(), String> {
    let targets: Vec<Target> = if dry {
        MODELS
            .iter()
            .filter(|m| m.checked && pick.map_or(true, |p| p == m.pid))
            .map(|model| Target {
                model,
                link: Box::new(DryRun::default()),
                dry,
            })
            .collect()
    } else {
        open()
            .map_err(|e| format!("can't list HID devices: {e}"))?
            .into_iter()
            .filter(|f| pick.map_or(true, |p| p == f.model.pid))
            .map(|f| Target {
                model: f.model,
                link: f.link,
                dry,
            })
            .collect()
    };
    if targets.is_empty() {
        return Err("no Razer device Armorium knows is connected".into());
    }
    for mut t in targets {
        println!("{} ({})", t.model.name, t.model.usb_id());
        let lines = read_all(&mut t);
        for (name, value) in lines {
            println!(
                "  {name:<14} {}",
                value.unwrap_or_else(|e| format!("- ({e})"))
            );
        }
    }
    Ok(())
}

type Line = (&'static str, Result<String, String>);

fn read_all(t: &mut Target) -> Vec<Line> {
    let m = t.model;
    let mut out: Vec<Line> = vec![
        (
            "firmware",
            t.ask(command::get_firmware()).map(|a| {
                let (major, minor) = command::firmware(&a);
                format!("{major}.{minor:02}")
            }),
        ),
        (
            "serial",
            t.ask(command::get_serial()).map(|a| command::serial(&a)),
        ),
    ];
    if m.has(Feature::Battery) {
        let level = t.ask(command::get_battery()).map(|a| command::battery(&a));
        let charging = t
            .ask(command::get_charging())
            .map(|a| command::charging(&a));
        out.push((
            "battery",
            level.map(|l| {
                let c = if charging == Ok(true) {
                    ", charging"
                } else {
                    ""
                };
                format!("{l} %{c}")
            }),
        ));
    }
    if m.has(Feature::Dpi) {
        out.push((
            "dpi",
            t.ask(command::get_dpi(NOSTORE)).map(|a| {
                let (x, y) = command::dpi(&a);
                format!("{x} x {y} (max {})", m.dpi_max)
            }),
        ));
    }
    if m.has(Feature::DpiStages) {
        out.push((
            "dpi stages",
            t.ask(command::get_stages(VARSTORE)).map(|a| {
                let (active, list) = command::stages(&a);
                let list: Vec<String> = list.iter().map(|(x, y)| format!("{x}x{y}")).collect();
                format!("{} (active {active})", list.join(" "))
            }),
        ));
    }
    if m.has(Feature::PollRate) {
        out.push((
            "polling rate",
            t.ask(command::get_poll_rate())
                .map(|a| format!("{} Hz", command::poll_rate(&a))),
        ));
    }
    if m.has(Feature::Idle) {
        out.push((
            "sleep after",
            t.ask(command::get_idle())
                .map(|a| format!("{} s", command::idle(&a))),
        ));
    }
    if m.has(Feature::LowBattery) {
        out.push((
            "low battery",
            t.ask(command::get_low_battery())
                .map(|a| format!("{} %", command::low_battery(&a))),
        ));
    }
    if m.has(Feature::Lighting) {
        let store = t.store();
        out.push(("profile", Ok(store.to_string())));
        out.push((
            "brightness",
            t.ask(command::get_brightness(store, Led::Backlight))
                .map(|a| format!("{} %", command::brightness(&a))),
        ));
    }
    if m.has(Feature::GameMode) {
        out.push((
            "game mode",
            t.ask(command::get_led(VARSTORE, Led::Game))
                .map(|a| on_off(command::led(&a))),
        ));
    }
    if m.has(Feature::MacroLed) {
        out.push((
            "macro led",
            t.ask(command::get_led(VARSTORE, Led::Macro))
                .map(|a| on_off(command::led(&a))),
        ));
    }
    out
}

fn on_off(on: bool) -> String {
    if on { "on" } else { "off" }.to_string()
}

/// `RRGGBB`.
fn colour(s: &str) -> Option<Rgb> {
    let v = u32::from_str_radix(s.trim_start_matches('#'), 16).ok()?;
    (s.trim_start_matches('#').len() == 6).then(|| {
        let [_, r, g, b] = v.to_be_bytes();
        [r, g, b]
    })
}

/// `800` or `800x400`.
fn parse_stage(s: &str) -> Option<(u16, u16)> {
    match s.split_once(['x', 'X']) {
        Some((x, y)) => Some((x.parse().ok()?, y.parse().ok()?)),
        None => s.parse().ok().map(|d| (d, d)),
    }
}

fn parse_effect(args: &[&str]) -> Option<Effect> {
    let colours = |list: &[&str]| -> Option<(Option<Rgb>, Option<Rgb>)> {
        match list {
            [] => Some((None, None)),
            [a] => Some((Some(colour(a)?), None)),
            [a, b] => Some((Some(colour(a)?), Some(colour(b)?))),
            _ => None,
        }
    };
    Some(match args {
        ["off"] => Effect::Off,
        ["spectrum"] => Effect::Spectrum,
        ["static", c] => Effect::Static(colour(c)?),
        ["breathe", list @ ..] => {
            let (a, b) = colours(list)?;
            Effect::Breathe(a, b)
        }
        ["wave"] | ["wave", "left"] => Effect::Wave(false),
        ["wave", "right"] => Effect::Wave(true),
        ["reactive", c] => Effect::Reactive(colour(c)?, 2),
        ["reactive", c, speed] => Effect::Reactive(colour(c)?, speed.parse().ok()?),
        ["starlight", list @ ..] => {
            let (list, speed) = match list.split_last() {
                Some((s, rest)) if s.len() == 1 => (rest, s.parse().ok()?),
                _ => (list, 2),
            };
            let (a, b) = colours(list)?;
            Effect::Starlight(a, b, speed)
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_effects_and_stages() {
        assert_eq!(
            parse_effect(&["static", "ff8000"]),
            Some(Effect::Static([255, 128, 0]))
        );
        assert_eq!(
            parse_effect(&["breathe"]),
            Some(Effect::Breathe(None, None))
        );
        assert_eq!(
            parse_effect(&["starlight", "00ff00", "3"]),
            Some(Effect::Starlight(Some([0, 255, 0]), None, 3))
        );
        assert_eq!(parse_effect(&["static", "fff"]), None);
        assert_eq!(parse_stage("800x400"), Some((800, 400)));
        assert_eq!(parse_stage("1600"), Some((1600, 1600)));
        assert!(armorium_razer::device::find(0x02A7).is_some());
    }

    #[test]
    fn dry_runs_succeed() {
        for args in [
            &["dpi", "1600", "--dry-run"][..],
            &["stages", "2", "400", "1600", "--dry-run"],
            &["poll", "1000", "--dry-run"],
            &["light", "static", "ff0000", "--dry-run"],
            &["light", "frame", "00ff00", "--dry-run"],
            &["macro-led", "blink", "--dry-run"],
            &["info", "--dry-run"],
        ] {
            assert_eq!(run(args), Some(Ok(())), "{args:?}");
        }
        assert!(matches!(run(&["dpi", "40000", "--dry-run"]), Some(Err(_))));
        assert_eq!(run(&["poll", "250", "--dry-run"]), None);
    }
}
