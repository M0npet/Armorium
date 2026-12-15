//! Razer devices behind the window: one thread opens them, reads what they
//! hold and writes what the pages change.
//!
//! The window keeps its own copy of each device ([`Razer`]) and changes it
//! at once; the thread only writes. A slider dragged across many frames
//! sends many changes, so the thread keeps the last change of each kind
//! and writes that one. Devices are looked for again every
//! [`RESCAN`], and a mouse's battery is read every [`BATTERY`].

use std::collections::HashMap;
use std::mem::discriminant;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use armorium_razer::analog::{self, Rapid};
use armorium_razer::command::{self, Effect, Led, Tracking, VARSTORE};
use armorium_razer::seiren::{self, Dial, Input};
use armorium_razer::{exchange, Error, Feature, Kind, Link, Model, Report, MODELS};

/// How often the thread looks for devices that came or went.
const RESCAN: Duration = Duration::from_secs(15);
/// How often a mouse's battery is read.
const BATTERY: Duration = Duration::from_secs(60);

/// How a device is reached right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Opened; everything was read.
    Ready,
    /// Another program (Razer Synapse) answers in its place.
    Taken,
    /// It stopped answering; why.
    Lost(String),
    /// Not a real device (`--demo`).
    Demo,
}

/// What a keyboard's analog keys are set to.
#[derive(Clone, Debug, PartialEq)]
pub struct Keys {
    /// Actuation point of each key (mm), by key ID.
    pub actuation: Vec<(u8, f32)>,
    /// Rapid Trigger of each key.
    pub rapid: Vec<Rapid>,
    /// Continuous Rapid Trigger.
    pub continuous: bool,
    /// Snap Tap: on, and its two keys.
    pub snap_tap: (bool, u8, u8),
}

/// The Seiren's microphone settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mic {
    pub gain: u8,
    pub mute: bool,
    pub high_pass: bool,
    pub peak: bool,
    pub limiter: bool,
    pub auto_gain: bool,
    /// What the dial turns: 0 headphones, 1 gain.
    pub dial: u8,
}

/// One connected device as the window shows it. `None` = not read (the
/// device lacks it, or the read failed).
#[derive(Clone, Debug)]
pub struct Razer {
    pub model: &'static Model,
    pub state: State,
    pub firmware: Option<(u8, u8)>,
    /// The on-board profile the keyboard's lighting and keys belong to.
    pub profile: u8,
    pub brightness: Option<u8>,
    /// The last effect sent from here (the device can't be asked).
    pub effect: Option<Effect>,
    pub game_mode: Option<bool>,
    pub macro_led: Option<bool>,
    pub keys: Option<Keys>,
    pub dpi: Option<u16>,
    /// Active stage (1-based) and the stages' DPI.
    pub stages: Option<(u8, Vec<u16>)>,
    pub poll: Option<u16>,
    pub battery: Option<u8>,
    pub charging: Option<bool>,
    pub idle: Option<u16>,
    pub low_battery: Option<u8>,
    pub tracking: Option<Tracking>,
    pub mic: Option<Mic>,
}

impl Razer {
    fn empty(model: &'static Model, state: State) -> Self {
        Self {
            model,
            state,
            firmware: None,
            profile: VARSTORE,
            brightness: None,
            effect: None,
            game_mode: None,
            macro_led: None,
            keys: None,
            dpi: None,
            stages: None,
            poll: None,
            battery: None,
            charging: None,
            idle: None,
            low_battery: None,
            tracking: None,
            mic: None,
        }
    }

    /// Takes `c` into the window's copy, as the device will have it.
    pub fn apply(&mut self, c: &Change) {
        match *c {
            Change::Effect(e) => self.effect = Some(e),
            Change::Brightness(v) => self.brightness = Some(v),
            Change::GameMode(on) => self.game_mode = Some(on),
            Change::MacroLed(on) => self.macro_led = Some(on),
            Change::Actuation(mm) => {
                if let Some(k) = &mut self.keys {
                    k.actuation.iter_mut().for_each(|a| a.1 = mm);
                }
            }
            Change::Rapid { on, up, down } => {
                if let Some(k) = &mut self.keys {
                    for r in &mut k.rapid {
                        (r.on, r.up, r.down) = (on, up, down);
                    }
                }
            }
            Change::Continuous(on) => {
                if let Some(k) = &mut self.keys {
                    k.continuous = on;
                }
            }
            Change::SnapTap(on) => {
                if let Some(k) = &mut self.keys {
                    k.snap_tap.0 = on;
                }
            }
            Change::Stages { active, ref list } => {
                self.stages = Some((active, list.clone()));
                self.dpi = list.get(usize::from(active) - 1).copied();
            }
            Change::Poll(hz) => self.poll = Some(hz),
            Change::Idle(s) => self.idle = Some(s),
            Change::LowBattery(v) => self.low_battery = Some(v),
            Change::Tracking(d) => self.tracking = Some(Tracking::Symmetric(d)),
            Change::Mic(m) => self.mic = Some(m),
        }
    }

    /// The most common actuation point, and how many keys differ from it.
    pub fn actuation(&self) -> Option<(f32, usize)> {
        common(self.keys.as_ref()?.actuation.iter().map(|a| a.1))
    }

    /// The most common Rapid Trigger setting, and how many keys differ.
    pub fn rapid(&self) -> Option<(Rapid, usize)> {
        let list = &self.keys.as_ref()?.rapid;
        let mut best: Option<(Rapid, usize)> = None;
        for r in list {
            let n = list.iter().filter(|o| same_rapid(o, r)).count();
            if best.is_none_or(|b| n > b.1) {
                best = Some((*r, n));
            }
        }
        best.map(|(r, n)| (r, list.len() - n))
    }
}

/// Rapid Trigger the same apart from the key.
fn same_rapid(a: &Rapid, b: &Rapid) -> bool {
    a.on == b.on && (a.up - b.up).abs() < 0.005 && (a.down - b.down).abs() < 0.005
}

/// The value most of `values` have (to 0.01), and how many don't.
fn common(values: impl Iterator<Item = f32>) -> Option<(f32, usize)> {
    let mut counts: HashMap<i32, usize> = HashMap::new();
    let mut total = 0;
    for v in values {
        *counts.entry((v * 100.0).round() as i32).or_default() += 1;
        total += 1;
    }
    let (&v, &n) = counts.iter().max_by_key(|&(v, n)| (*n, -v))?;
    Some((v as f32 / 100.0, total - n))
}

/// Something a page changed.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Effect(Effect),
    Brightness(u8),
    GameMode(bool),
    MacroLed(bool),
    /// Every key's actuation point (mm).
    Actuation(f32),
    /// Every key's Rapid Trigger.
    Rapid {
        on: bool,
        up: f32,
        down: f32,
    },
    Continuous(bool),
    SnapTap(bool),
    /// The active stage (1-based) and every stage's DPI; the DPI becomes
    /// the active stage's.
    Stages {
        active: u8,
        list: Vec<u16>,
    },
    Poll(u16),
    Idle(u16),
    LowBattery(u8),
    /// Smart Tracking distance 1–3.
    Tracking(u8),
    Mic(Mic),
}

/// To the thread.
pub enum Ask {
    /// Look for devices again and read them all.
    Rescan,
    /// Write `Change` to the device with product ID `pid`.
    Set(u16, Change),
}

/// From the thread.
pub enum News {
    /// The devices now connected, freshly read.
    Devices(Vec<Razer>),
    /// A device's battery.
    Battery { pid: u16, level: u8, charging: bool },
    /// A write failed.
    Failed { pid: u16, state: State, why: String },
}

/// Starts the thread; `tell` gets its news (and wakes the window). In a
/// demo the devices are made up and nothing is written.
pub fn spawn(demo: bool, tell: impl Fn(News) + Send + 'static) -> Sender<Ask> {
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new().name("razer".into()).spawn(move || {
        if demo {
            tell(News::Devices(demo_devices()));
            while rx.recv().is_ok() {}
        } else {
            run(&rx, &tell);
        }
    });
    tx
}

/// An open device.
struct Open {
    model: &'static Model,
    link: Box<dyn Link>,
    profile: u8,
}

impl Open {
    fn ask(&mut self, req: Report) -> Result<Report, Error> {
        exchange(self.link.as_mut(), &self.model.seal(req), self.model.wait)
    }
}

fn run(rx: &Receiver<Ask>, tell: &dyn Fn(News)) {
    let mut open: Vec<Open> = Vec::new();
    let mut next_scan = Instant::now();
    let mut next_battery = Instant::now() + BATTERY;
    loop {
        let now = Instant::now();
        if now >= next_scan {
            rescan(&mut open, tell);
            next_scan = Instant::now() + RESCAN;
        }
        if now >= next_battery {
            for d in open.iter_mut().filter(|d| d.model.has(Feature::Battery)) {
                if let (Ok(b), Ok(c)) = (
                    d.ask(command::get_battery()),
                    d.ask(command::get_charging()),
                ) {
                    tell(News::Battery {
                        pid: d.model.pid,
                        level: command::battery(&b),
                        charging: command::charging(&c),
                    });
                }
            }
            next_battery = Instant::now() + BATTERY;
        }
        let wait = next_scan
            .min(next_battery)
            .saturating_duration_since(Instant::now());
        let first = match rx.recv_timeout(wait) {
            Ok(a) => a,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        // Everything that is waiting: the last change of each kind wins.
        let mut pending: Vec<(u16, Change)> = Vec::new();
        let mut scan = false;
        for ask in std::iter::once(first).chain(rx.try_iter()) {
            match ask {
                Ask::Rescan => scan = true,
                Ask::Set(pid, c) => {
                    pending.retain(|(p, o)| *p != pid || discriminant(o) != discriminant(&c));
                    pending.push((pid, c));
                }
            }
        }
        for (pid, c) in pending {
            let Some(d) = open.iter_mut().find(|d| d.model.pid == pid) else {
                continue;
            };
            if let Err(e) = write(d, &c) {
                let state = state_of(&e);
                tell(News::Failed {
                    pid,
                    state,
                    why: e.to_string(),
                });
            }
        }
        if scan {
            next_scan = Instant::now();
        }
    }
}

fn state_of(e: &Error) -> State {
    match e {
        Error::Taken => State::Taken,
        other => State::Lost(other.to_string()),
    }
}

/// Opens what isn't open yet, drops what went away, reads everything.
fn rescan(open: &mut Vec<Open>, tell: &dyn Fn(News)) {
    let found = armorium_razer::open().unwrap_or_default();
    open.retain(|d| found.iter().any(|f| f.model.pid == d.model.pid));
    for f in found {
        if !open.iter().any(|d| d.model.pid == f.model.pid) {
            open.push(Open {
                model: f.model,
                link: f.link,
                profile: VARSTORE,
            });
        }
    }
    let list = open.iter_mut().map(read).collect();
    tell(News::Devices(list));
}

/// Everything the window shows about `d`.
fn read(d: &mut Open) -> Razer {
    let m = d.model;
    let mut r = Razer::empty(m, State::Ready);
    let mut failed: Option<Error> = None;
    let mut get = |d: &mut Open, req: Report| match d.ask(req) {
        Ok(a) => Some(a),
        Err(e) => {
            failed.get_or_insert(e);
            None
        }
    };
    if m.kind != Kind::Microphone {
        r.firmware = get(d, command::get_firmware()).map(|a| command::firmware(&a));
    }
    if m.kind == Kind::Keyboard {
        if let Some(a) = get(d, command::get_profile()) {
            d.profile = command::profile(&a);
        }
        r.profile = d.profile;
    }
    if m.has(Feature::Lighting) {
        r.brightness = get(d, command::get_brightness(d.profile, Led::Backlight))
            .map(|a| command::brightness(&a));
    }
    if m.has(Feature::GameMode) {
        r.game_mode = get(d, command::get_led(VARSTORE, Led::Game)).map(|a| command::led(&a));
    }
    if m.has(Feature::MacroLed) {
        r.macro_led = get(d, command::get_led(VARSTORE, Led::Macro)).map(|a| command::led(&a));
    }
    if m.has(Feature::Analog) {
        r.keys = read_keys(d, &mut get);
    }
    if m.has(Feature::Dpi) {
        r.dpi = get(d, command::get_dpi(VARSTORE)).map(|a| command::dpi(&a).0);
    }
    if m.has(Feature::DpiStages) {
        r.stages = get(d, command::get_stages(VARSTORE)).map(|a| {
            let (active, list) = command::stages(&a);
            (active, list.into_iter().map(|s| s.0).collect())
        });
    }
    if m.has(Feature::PollRate) {
        r.poll = get(d, command::get_poll_rate()).map(|a| command::poll_rate(&a));
    }
    if m.has(Feature::Battery) {
        r.battery = get(d, command::get_battery()).map(|a| command::battery(&a));
        r.charging = get(d, command::get_charging()).map(|a| command::charging(&a));
    }
    if m.has(Feature::Idle) {
        r.idle = get(d, command::get_idle()).map(|a| command::idle(&a));
    }
    if m.has(Feature::LowBattery) {
        r.low_battery = get(d, command::get_low_battery()).map(|a| command::low_battery(&a));
    }
    if m.has(Feature::Tracking) {
        if let (Some(lift), Some(config)) = (
            get(d, command::get_lift()),
            get(d, command::get_sensor_config()),
        ) {
            r.tracking = command::tracking(&lift, &config);
        }
    }
    if m.has(Feature::Mic) {
        r.mic = read_mic(d, &mut get);
    }
    if let Some(e) = failed {
        r.state = state_of(&e);
    }
    r
}

type Get<'a> = dyn FnMut(&mut Open, Report) -> Option<Report> + 'a;

fn read_keys(d: &mut Open, get: &mut Get<'_>) -> Option<Keys> {
    let p = d.profile;
    let ids: Vec<u8> = analog::keys().collect();
    let mut actuation = Vec::new();
    for chunk in ids.chunks(analog::ACTUATION_KEYS) {
        let a = get(d, analog::get_actuation(p, chunk))?;
        actuation.extend(
            analog::actuation(&a)
                .into_iter()
                .map(|(k, press, _)| (k, press)),
        );
    }
    let mut rapid = Vec::new();
    for chunk in ids.chunks(analog::RAPID_KEYS) {
        let a = get(d, analog::get_rapid(p, chunk))?;
        rapid.extend(analog::rapid(&a));
    }
    let continuous = analog::continuous(&get(d, analog::get_continuous(p))?);
    let snap_tap = analog::snap_tap(&get(d, analog::get_snap_tap(p))?);
    Some(Keys {
        actuation,
        rapid,
        continuous,
        snap_tap,
    })
}

fn read_mic(d: &mut Open, get: &mut Get<'_>) -> Option<Mic> {
    let gain = seiren::value(&get(d, seiren::get_gain())?);
    let dial = seiren::value(&get(d, seiren::get_dial())?);
    let mut on = |d: &mut Open, req| get(d, req).map(|a| seiren::input(&a));
    Some(Mic {
        gain,
        mute: on(d, seiren::get_mute())?,
        high_pass: on(d, seiren::get_high_pass())?,
        peak: on(d, seiren::get_peak())?,
        limiter: on(d, seiren::get_input(Input::Limiter))?,
        auto_gain: on(d, seiren::get_input(Input::AutoGain))?,
        dial,
    })
}

/// Sends `c` to `d`.
fn write(d: &mut Open, c: &Change) -> Result<(), Error> {
    let p = d.profile;
    for req in requests(p, c) {
        d.ask(req)?;
    }
    Ok(())
}

/// The requests that set `c` on a device whose profile is `p`.
fn requests(p: u8, c: &Change) -> Vec<Report> {
    match *c {
        Change::Effect(e) => vec![command::set_effect(p, Led::Backlight, e)],
        Change::Brightness(v) => vec![command::set_brightness(p, Led::Backlight, v)],
        Change::GameMode(on) => vec![command::set_led(VARSTORE, Led::Game, on)],
        Change::MacroLed(on) => vec![command::set_led(VARSTORE, Led::Macro, on)],
        // Every key by its own ID: "all keys" (0xFF) isn't checked on
        // hardware yet.
        Change::Actuation(mm) => analog::keys()
            .collect::<Vec<_>>()
            .chunks(analog::ACTUATION_KEYS)
            .map(|chunk| {
                let list: Vec<(u8, f32)> = chunk.iter().map(|&k| (k, mm)).collect();
                analog::set_actuation(p, &list)
            })
            .collect(),
        Change::Rapid { on, up, down } => analog::keys()
            .collect::<Vec<_>>()
            .chunks(analog::RAPID_KEYS)
            .map(|chunk| {
                let list: Vec<Rapid> = chunk
                    .iter()
                    .map(|&key| Rapid { key, on, up, down })
                    .collect();
                analog::set_rapid(p, &list)
            })
            .collect(),
        Change::Continuous(on) => vec![analog::set_continuous(p, on)],
        Change::SnapTap(on) => {
            let (a, d) = (
                analog::key("a").unwrap_or(31),
                analog::key("d").unwrap_or(33),
            );
            vec![analog::set_snap_tap(p, on, a, d)]
        }
        Change::Stages { active, ref list } => {
            let pairs: Vec<(u16, u16)> = list.iter().map(|&v| (v, v)).collect();
            let mut out = vec![command::set_stages(VARSTORE, active, &pairs)];
            if let Some(&v) = list.get(usize::from(active) - 1) {
                out.push(command::set_dpi(VARSTORE, v, v));
            }
            out
        }
        Change::Poll(hz) => command::set_poll_rate(hz).into_iter().collect(),
        Change::Idle(s) => vec![command::set_idle(s)],
        Change::LowBattery(v) => vec![command::set_low_battery(v)],
        Change::Tracking(dist) => {
            command::set_tracking(Tracking::Symmetric(dist)).unwrap_or_default()
        }
        Change::Mic(m) => vec![
            seiren::set_gain(m.gain),
            seiren::set_mute(m.mute),
            seiren::set_high_pass(m.high_pass),
            seiren::set_peak(m.peak),
            seiren::set_input(Input::Limiter, m.limiter),
            seiren::set_input(Input::AutoGain, m.auto_gain),
            seiren::set_dial(if m.dial == 0 {
                Dial::Headphone
            } else {
                Dial::MicGain
            }),
        ],
    }
}

/// Made-up devices for `--demo`, with the values MK's had in December 2026.
fn demo_devices() -> Vec<Razer> {
    let model = |pid| MODELS.iter().find(|m| m.pid == pid).expect("known model");
    let mut kb = Razer::empty(model(0x02A7), State::Demo);
    kb.firmware = Some((1, 4));
    kb.profile = 1;
    kb.brightness = Some(100);
    kb.effect = Some(Effect::Static([255, 0, 0]));
    kb.game_mode = Some(false);
    kb.macro_led = Some(false);
    let space = analog::key("space").unwrap_or(61);
    kb.keys = Some(Keys {
        actuation: analog::keys()
            .map(|k| (k, if k == space { 2.0 } else { 0.4 }))
            .collect(),
        rapid: analog::keys()
            .map(|key| Rapid {
                key,
                on: true,
                up: 0.3,
                down: 0.3,
            })
            .collect(),
        continuous: true,
        snap_tap: (false, 31, 33),
    });

    let mut mouse = Razer::empty(model(0x00B7), State::Demo);
    mouse.firmware = Some((1, 1));
    mouse.dpi = Some(800);
    mouse.stages = Some((2, vec![400, 800, 1600, 3200, 6500]));
    mouse.poll = Some(1000);
    mouse.battery = Some(90);
    mouse.charging = Some(false);
    mouse.idle = Some(300);
    mouse.low_battery = Some(30);
    mouse.tracking = Some(Tracking::Symmetric(1));

    let mut mic = Razer::empty(model(0x056F), State::Demo);
    mic.mic = Some(Mic {
        gain: 48,
        mute: false,
        high_pass: false,
        peak: true,
        limiter: true,
        auto_gain: false,
        dial: 0,
    });
    vec![kb, mouse, mic]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn most_common_actuation_and_the_rest() {
        let d = &demo_devices()[0];
        let (mm, other) = d.actuation().unwrap();
        assert!((mm - 0.4).abs() < 1e-6);
        assert_eq!(other, 1); // the space bar
    }

    #[test]
    fn every_key_is_written_by_id() {
        let n = analog::keys().count();
        let reqs = requests(1, &Change::Actuation(0.5));
        assert_eq!(reqs.len(), n.div_ceil(analog::ACTUATION_KEYS));
        let reqs = requests(
            1,
            &Change::Rapid {
                on: true,
                up: 0.3,
                down: 0.3,
            },
        );
        assert_eq!(reqs.len(), n.div_ceil(analog::RAPID_KEYS));
        assert!(reqs.iter().all(|r| r.args()[2] != analog::ALL_KEYS));
    }

    #[test]
    fn stages_also_set_the_dpi() {
        let reqs = requests(
            1,
            &Change::Stages {
                active: 3,
                list: vec![400, 800, 1600],
            },
        );
        assert_eq!(reqs.len(), 2);
        assert_eq!(command::dpi(&reqs[1]), (1600, 1600));
        let mut d = demo_devices().remove(1);
        d.apply(&Change::Stages {
            active: 1,
            list: vec![400, 800],
        });
        assert_eq!(d.dpi, Some(400));
    }
}
