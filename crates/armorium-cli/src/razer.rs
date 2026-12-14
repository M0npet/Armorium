//! `armorium razer …` — Razer keyboards, mice and microphones.

use armorium_razer::{
    analog::{self, Rapid},
    command::{self, Effect, Led, Rgb, Tracking, NOSTORE, VARSTORE},
    device::{Feature, MODELS},
    exchange, open,
    seiren::{self, Dial, Input},
    DryRun, Link, Model, Report,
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
  razer actuation [MM] [KEY...]         analog keyboard: actuation point
                                        0.1-4.0 mm (no MM: show; no KEY:
                                        every key to set, W A S D to show)
  razer rapid [off|UP [DOWN]] [KEY...]  analog keyboard: Rapid Trigger,
                                        0.1-1.0 mm (DOWN = UP if left out)
  razer continuous-rapid on|off         analog keyboard: reset Rapid
                                        Trigger only at the top
  razer snap-tap on|off [KEY KEY]       analog keyboard: of two keys held,
                                        the last one wins (default A D)
  razer tracking [1-3]                  mouse: lift-off distance, one value
  razer tracking <LIFT> <LAND>          mouse: lift-off 2-26 and landing
                                        1-25 (below LIFT); NOT CONFIRMED:
                                        the device answers ok but keeps
                                        its values
  razer mic gain <0-100>                Seiren: microphone gain
  razer mic mute|high-pass|peak on|off  Seiren: mute, high-pass filter,
                                        peaking indicator
  razer mic limiter|auto-gain|noise-gate on|off
  razer mic dial headphone|gain         Seiren: what the front dial turns
  razer read <CLASS> <CMD> <SIZE> [ARG...]
                                        any read command (CMD 80-FF, hex),
                                        prints the raw answer

  Options: --device <PID> (e.g. 02A7) picks one of several devices;
  --dry-run prints the requests instead of sending them (no device
  needed). Millimetres are written with a dot (1.0, 0.5): a plain number
  is a key ID. Razer Synapse may hold a device: quit it if a command says the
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
        other => return run_more(other, &need),
    })
}

type Need<'a> = &'a dyn Fn(Feature) -> Result<Target, String>;

/// Analog keys, mouse tracking and the microphone.
fn run_more(rest: &[&str], need: Need) -> Option<Result<(), String>> {
    Some(match rest {
        ["actuation", rest @ ..] => {
            let (mm, keys) = match rest.split_first() {
                Some((m, keys)) if m.contains('.') => (Some(mm_in(m, analog::ACTUATION_MM)?), keys),
                _ => (None, rest),
            };
            let keys = parse_keys(keys)?;
            need(Feature::Analog).and_then(|mut t| t.actuation(mm, &keys))
        }
        ["rapid", "off", keys @ ..] => {
            let keys = parse_keys(keys)?;
            need(Feature::Analog).and_then(|mut t| t.rapid(None, &keys))
        }
        ["rapid", rest @ ..] => {
            let mut nums = Vec::new();
            let mut keys = rest;
            while let Some((m, more)) = keys.split_first() {
                if !m.contains('.') || nums.len() == 2 {
                    break;
                }
                nums.push(mm_in(m, analog::RAPID_MM)?);
                keys = more;
            }
            let keys = parse_keys(keys)?;
            let set = match nums.as_slice() {
                [] => None,
                [up] => Some((*up, *up)),
                [up, down] => Some((*up, *down)),
                _ => return None,
            };
            need(Feature::Analog).and_then(|mut t| match set {
                Some(s) => t.rapid(Some(s), &keys),
                None => t.show_rapid(&keys),
            })
        }
        ["continuous-rapid", v @ ("on" | "off")] => need(Feature::Analog).and_then(|mut t| {
            let p = t.store();
            t.ask(analog::set_continuous(p, *v == "on")).map(drop)
        }),
        ["snap-tap", v @ ("on" | "off"), keys @ ..] => {
            let (a, b) = match parse_keys(keys)?.as_slice() {
                [] => (analog::key("a")?, analog::key("d")?),
                [a, b] => (*a, *b),
                _ => return None,
            };
            need(Feature::Analog).and_then(|mut t| {
                let p = t.store();
                t.ask(analog::set_snap_tap(p, *v == "on", a, b)).map(drop)
            })
        }
        ["tracking"] => need(Feature::Tracking).and_then(|mut t| {
            println!("{}", t.tracking()?);
            Ok(())
        }),
        ["tracking", d] => {
            let reqs = command::set_tracking(Tracking::Symmetric(d.parse().ok()?));
            need(Feature::Tracking).and_then(|mut t| t.all(reqs))
        }
        ["tracking", lift, land] => {
            let reqs = command::set_tracking(Tracking::Asymmetric {
                lift_off: lift.parse().ok()?,
                landing: land.parse().ok()?,
            });
            need(Feature::Tracking).and_then(|mut t| t.all(reqs))
        }
        ["read", class, cmd, size, args @ ..] => {
            let hex = |s: &str| u8::from_str_radix(s, 16).ok();
            let (class, cmd, size) = (hex(class)?, hex(cmd)?, hex(size)?);
            let args = args.iter().map(|a| hex(a)).collect::<Option<Vec<u8>>>()?;
            if cmd < 0x80 || args.len() > 80 {
                return None;
            }
            // Any device with one of these (use --device to choose).
            let features = [Feature::Tracking, Feature::Analog, Feature::Mic];
            let mut t = features.iter().find_map(|f| need(*f).ok())?;
            t.ask(Report::new(class, cmd, size).with_args(&args))
                .map(|a| println!("{a}"))
        }
        ["mic", what @ ..] => {
            let req = parse_mic(what)?;
            need(Feature::Mic).and_then(|mut t| t.ask(req).map(drop))
        }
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

    /// Sends each request of `reqs` in turn; `None` = a value out of range.
    fn all(&mut self, reqs: Option<Vec<Report>>) -> Result<(), String> {
        for r in reqs.ok_or("value out of range (see `armorium help`)")? {
            self.ask(r)?;
        }
        Ok(())
    }

    /// Sets the actuation point (every key when `keys` is empty) or shows
    /// it (W A S D when `keys` is empty).
    fn actuation(&mut self, mm: Option<f32>, keys: &[u8]) -> Result<(), String> {
        let p = self.store();
        let Some(mm) = mm else {
            return self.show_actuation(p, &default_keys(keys));
        };
        let keys = if keys.is_empty() {
            vec![analog::ALL_KEYS]
        } else {
            keys.to_vec()
        };
        for chunk in keys.chunks(analog::ACTUATION_KEYS) {
            let list: Vec<(u8, f32)> = chunk.iter().map(|&k| (k, mm)).collect();
            self.ask(analog::set_actuation(p, &list))?;
        }
        Ok(())
    }

    fn show_actuation(&mut self, p: u8, keys: &[u8]) -> Result<(), String> {
        for chunk in keys.chunks(analog::ACTUATION_KEYS) {
            let a = self.ask(analog::get_actuation(p, chunk))?;
            for (k, press, release) in analog::actuation(&a) {
                println!(
                    "{:<6} press {press:.2} mm, release {release:.2} mm",
                    analog::key_name(k)
                );
            }
        }
        Ok(())
    }

    /// Rapid Trigger `(up, down)` on, or off (`None`), for `keys` (every
    /// key when empty).
    fn rapid(&mut self, set: Option<(f32, f32)>, keys: &[u8]) -> Result<(), String> {
        let p = self.store();
        let keys = if keys.is_empty() {
            vec![analog::ALL_KEYS]
        } else {
            keys.to_vec()
        };
        let (on, (up, down)) = (set.is_some(), set.unwrap_or((0.1, 0.1)));
        for chunk in keys.chunks(analog::RAPID_KEYS) {
            let list: Vec<Rapid> = chunk
                .iter()
                .map(|&key| Rapid { key, on, up, down })
                .collect();
            self.ask(analog::set_rapid(p, &list))?;
        }
        Ok(())
    }

    fn show_rapid(&mut self, keys: &[u8]) -> Result<(), String> {
        let p = self.store();
        for chunk in default_keys(keys).chunks(analog::RAPID_KEYS) {
            let a = self.ask(analog::get_rapid(p, chunk))?;
            for r in analog::rapid(&a) {
                println!(
                    "{:<6} {} up {:.2} mm, down {:.2} mm",
                    analog::key_name(r.key),
                    on_off(r.on),
                    r.up,
                    r.down
                );
            }
        }
        Ok(())
    }

    /// The mouse's lift-off setting in words.
    fn tracking(&mut self) -> Result<String, String> {
        let lift = self.ask(command::get_lift())?;
        let config = self.ask(command::get_sensor_config())?;
        Ok(match command::tracking(&lift, &config) {
            Some(Tracking::Symmetric(d)) => format!("one distance: {d} (1-3)"),
            Some(Tracking::Asymmetric { .. }) => {
                let raw: Vec<String> = config.args()[2..5]
                    .iter()
                    .map(|b| format!("{b:02X}"))
                    .collect();
                format!("asymmetric (distances not decoded yet: {})", raw.join(" "))
            }
            None => format!("unknown mode {}", lift.args()[2]),
        })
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
            .filter(|m| pick.map_or(m.checked, |p| p == m.pid))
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
    read_more(t, &mut out);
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

/// Analog keys, tracking and microphone lines of `razer info`.
fn read_more(t: &mut Target, out: &mut Vec<Line>) {
    if t.model.has(Feature::Analog) {
        let p = t.store();
        let wasd = default_keys(&[]);
        out.push((
            "actuation",
            t.ask(analog::get_actuation(p, &wasd)).map(|a| {
                let list: Vec<String> = analog::actuation(&a)
                    .iter()
                    .map(|(k, press, _)| format!("{} {press:.2}", analog::key_name(*k)))
                    .collect();
                format!("{} mm", list.join(", "))
            }),
        ));
        out.push((
            "rapid trigger",
            t.ask(analog::get_rapid(p, &wasd)).map(|a| {
                let list: Vec<String> = analog::rapid(&a)
                    .iter()
                    .map(|r| {
                        if r.on {
                            format!("{} {:.2}/{:.2}", analog::key_name(r.key), r.up, r.down)
                        } else {
                            format!("{} off", analog::key_name(r.key))
                        }
                    })
                    .collect();
                list.join(", ")
            }),
        ));
        out.push((
            "continuous rt",
            t.ask(analog::get_continuous(p))
                .map(|a| on_off(analog::continuous(&a))),
        ));
        out.push((
            "snap tap",
            t.ask(analog::get_snap_tap(p)).map(|a| {
                let (on, k1, k2) = analog::snap_tap(&a);
                format!(
                    "{} ({} + {})",
                    on_off(on),
                    analog::key_name(k1),
                    analog::key_name(k2)
                )
            }),
        ));
    }
    if t.model.has(Feature::Tracking) {
        out.push(("tracking", t.tracking()));
    }
    if t.model.has(Feature::Mic) {
        out.push((
            "gain",
            t.ask(seiren::get_gain())
                .map(|a| seiren::value(&a).to_string()),
        ));
        for (name, req) in [
            ("mute", seiren::get_mute()),
            ("high-pass", seiren::get_high_pass()),
            ("peak light", seiren::get_peak()),
        ] {
            out.push((name, t.ask(req).map(|a| on_off(seiren::value(&a) != 0))));
        }
        for (name, which) in [
            ("limiter", Input::Limiter),
            ("auto gain", Input::AutoGain),
            ("noise gate", Input::NoiseGate),
        ] {
            out.push((
                name,
                t.ask(seiren::get_input(which))
                    .map(|a| on_off(seiren::input(&a))),
            ));
        }
        out.push((
            "dial",
            t.ask(seiren::get_dial()).map(|a| match seiren::value(&a) {
                0 => "headphone volume".to_string(),
                1 => "mic gain".to_string(),
                v => format!("mode {v}"),
            }),
        ));
    }
}

fn on_off(on: bool) -> String {
    if on { "on" } else { "off" }.to_string()
}

/// W A S D when `keys` is empty.
fn default_keys(keys: &[u8]) -> Vec<u8> {
    if keys.is_empty() {
        ["w", "a", "s", "d"]
            .iter()
            .filter_map(|k| analog::key(k))
            .collect()
    } else {
        keys.to_vec()
    }
}

/// Key names or IDs.
fn parse_keys(names: &[&str]) -> Option<Vec<u8>> {
    names.iter().map(|n| analog::key(n)).collect()
}

/// Millimetres within `range`.
fn mm_in(s: &str, (lo, hi): (f32, f32)) -> Option<f32> {
    let v: f32 = s.parse().ok()?;
    (lo - 1e-4..=hi + 1e-4).contains(&v).then_some(v)
}

/// `razer mic …`.
fn parse_mic(args: &[&str]) -> Option<Report> {
    let on = |v: &str| match v {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    };
    Some(match args {
        ["gain", v] => seiren::set_gain(v.parse::<u8>().ok().filter(|v| *v <= 100)?),
        ["mute", v] => seiren::set_mute(on(v)?),
        ["high-pass", v] => seiren::set_high_pass(on(v)?),
        ["peak", v] => seiren::set_peak(on(v)?),
        ["limiter", v] => seiren::set_input(Input::Limiter, on(v)?),
        ["auto-gain", v] => seiren::set_input(Input::AutoGain, on(v)?),
        ["noise-gate", v] => seiren::set_input(Input::NoiseGate, on(v)?),
        ["dial", "headphone"] => seiren::set_dial(Dial::Headphone),
        ["dial", "gain"] => seiren::set_dial(Dial::MicGain),
        _ => return None,
    })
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
            &["actuation", "1.2", "--dry-run"],
            &["actuation", "--dry-run"],
            &["actuation", "0.5", "w", "a", "s", "d", "--dry-run"],
            &["rapid", "0.1", "0.2", "a", "d", "--dry-run"],
            &["rapid", "off", "--dry-run"],
            &["rapid", "--dry-run"],
            &["continuous-rapid", "on", "--dry-run"],
            &["snap-tap", "on", "--dry-run"],
            &["tracking", "2", "--dry-run"],
            &["tracking", "13", "12", "--dry-run"],
            &["tracking", "--dry-run"],
            &["mic", "gain", "48", "--dry-run"],
            &["mic", "auto-gain", "on", "--dry-run"],
            &["info", "--device", "056F", "--dry-run"],
        ] {
            assert_eq!(run(args), Some(Ok(())), "{args:?}");
        }
        assert!(matches!(run(&["dpi", "40000", "--dry-run"]), Some(Err(_))));
        assert_eq!(run(&["poll", "250", "--dry-run"]), None);
        assert_eq!(run(&["actuation", "5.0", "--dry-run"]), None);
        assert_eq!(run(&["mic", "gain", "101", "--dry-run"]), None);
        assert!(matches!(
            run(&["tracking", "5", "5", "--dry-run"]),
            Some(Err(_))
        ));
    }
}
