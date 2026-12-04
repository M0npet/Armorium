//! The device thread. It owns the headset, so slow USB writes and the
//! animation frame loop never block the window.
//!
//! The UI sends [`Command`]s; the thread answers with [`Status`] updates.
//! Several commands that arrive together are merged, so dragging a slider
//! sends only the latest state.

use crate::model::{LightState, Mode};
use armorium_core::{ControlRequest, Error, Lighting, Result, Rgb, Transport};
use armorium_devices::rog_theta71::{ColorCorrection, ThetaLighting, LED_COUNT, LED_POSITIONS};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

/// Frames per second for PC-driven animations (smooth on the Theta).
const FPS: u32 = 30;

/// What the UI asks the device thread to do.
#[derive(Debug)]
pub enum Command {
    /// Show this state (animations keep running until the next state).
    Apply(LightState),
    /// Store `Rgb` in the headset as the colour it starts with.
    SaveDefault(Rgb),
    /// Turn the Theta colour correction on or off.
    Correction(bool),
    /// Keep the lighting dark (screen off, PC locked or asleep) without
    /// changing the state; `false` shows the state again.
    Blank(bool),
    /// Send the current state again, e.g. after the PC wakes up and the
    /// headset may have reset. Without an open headset, try to open it.
    Refresh,
}

/// What the device thread reports back.
#[derive(Debug)]
pub enum Status {
    /// The headset is open.
    Connected,
    /// The headset could not be opened (the message says why).
    Unavailable(String),
    /// A write failed; the thread stops using the headset.
    Failed(String),
    /// [`Command::SaveDefault`] finished.
    Saved,
}

/// Starts the device thread. `open` runs on that thread (again on
/// [`Command::Refresh`] while no headset is open); `report` is called
/// from it. `epoch` is time zero for animations, shared with the preview so
/// both show the same phase.
pub fn spawn(
    open: impl Fn() -> Result<ThetaLighting> + Send + 'static,
    report: impl Fn(Status) + Send + 'static,
    epoch: Instant,
) -> Sender<Command> {
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("armorium-device".into())
        .spawn(move || run(open, report, epoch, rx))
        .expect("device thread starts");
    tx
}

fn run(
    open: impl Fn() -> Result<ThetaLighting>,
    report: impl Fn(Status),
    epoch: Instant,
    rx: Receiver<Command>,
) {
    let connect = || match open() {
        Ok(l) => {
            report(Status::Connected);
            Some(Device::new(l))
        }
        Err(e) => {
            report(Status::Unavailable(e.to_string()));
            None
        }
    };
    let mut device = connect();
    let mut state: Option<LightState> = None;
    let mut blank = false;
    let dt = Duration::from_secs_f64(1.0 / f64::from(FPS));
    let mut next = Instant::now();
    loop {
        let animated =
            device.is_some() && !blank && state.as_ref().is_some_and(LightState::is_animated);
        // Wait for work: block when idle, poll between frames otherwise.
        let first = if animated {
            match rx.try_recv() {
                Ok(c) => Some(c),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => return,
            }
        };
        if let Some(first) = first {
            let mut apply = None;
            for cmd in std::iter::once(first).chain(rx.try_iter()) {
                match cmd {
                    Command::Apply(s) => apply = Some(s),
                    Command::Blank(b) => {
                        blank = b;
                        apply = apply.or_else(|| state.clone());
                    }
                    Command::Refresh => {
                        match device.as_mut() {
                            Some(d) => d.hardware = None,
                            None => device = connect(),
                        }
                        apply = apply.or_else(|| state.clone());
                    }
                    other => {
                        if let Some(d) = device.as_mut() {
                            if let Err(e) = d.other(other, &report) {
                                report(Status::Failed(e.to_string()));
                                device = None;
                            }
                        }
                    }
                }
            }
            if let Some(s) = apply {
                if let Some(d) = device.as_mut() {
                    // Dark: the same as the state with its lighting off,
                    // sent as a frame (nothing is stored in the headset).
                    let shown = if blank {
                        LightState {
                            power: false,
                            ..s.clone()
                        }
                    } else {
                        s.clone()
                    };
                    if let Err(e) = d.apply(&shown) {
                        report(Status::Failed(e.to_string()));
                        device = None;
                    }
                }
                state = Some(s);
                next = Instant::now();
            }
            continue;
        }
        // Next animation frame.
        let (Some(d), Some(s)) = (device.as_mut(), state.as_ref()) else {
            continue;
        };
        let t = epoch.elapsed().as_secs_f32();
        if let Err(e) = d.lighting.frame(&s.colors_at(t, &LED_POSITIONS)) {
            report(Status::Failed(e.to_string()));
            device = None;
            continue;
        }
        next += dt;
        let now = Instant::now();
        if next <= now {
            next = now;
        } else {
            wait_until(next);
        }
    }
}

/// The open headset plus what the thread remembers about it.
struct Device {
    lighting: ThetaLighting,
    /// The headset effect currently selected, if one is.
    hardware: Option<u8>,
}

impl Device {
    fn new(lighting: ThetaLighting) -> Self {
        Self {
            lighting,
            hardware: None,
        }
    }

    fn apply(&mut self, s: &LightState) -> Result<()> {
        if let (Mode::Hardware(raw), true) = (s.mode, s.power) {
            if self.hardware != Some(raw) {
                self.select(raw)?;
                self.hardware = Some(raw);
            }
            return Ok(());
        }
        // Frames only show while the headset is in its static mode.
        if self.hardware.take().is_some() {
            self.select(1)?;
        }
        // Static colour or "off": one frame, not stored in the headset
        // (storing on every slider move would wear its flash). Animations
        // start on the next frame tick.
        if !s.is_animated() {
            self.lighting.frame(&s.colors_at(0.0, &LED_POSITIONS))?;
        }
        Ok(())
    }

    fn select(&mut self, raw: u8) -> Result<()> {
        let mode = self
            .lighting
            .modes()
            .iter()
            .find(|m| m.raw == raw)
            .cloned()
            .ok_or_else(|| Error::Protocol(format!("no effect {raw}")))?;
        self.lighting.set_mode(&mode)
    }

    fn other(&mut self, cmd: Command, report: &impl Fn(Status)) -> Result<()> {
        match cmd {
            Command::SaveDefault(c) => {
                if self.hardware.take().is_some() {
                    self.select(1)?;
                }
                self.lighting.set_color(c, true)?;
                report(Status::Saved);
            }
            Command::Correction(on) => self.lighting.set_correction(if on {
                ColorCorrection::THETA
            } else {
                ColorCorrection::NONE
            }),
            Command::Apply(_) | Command::Blank(_) | Command::Refresh => {
                unreachable!("handled by the loop")
            }
        }
        Ok(())
    }
}

/// Waits until `deadline` evenly on Windows too (see the CLI's copy).
fn wait_until(deadline: Instant) {
    const SPIN: Duration = Duration::from_millis(2);
    let now = Instant::now();
    if deadline > now + SPIN {
        thread::sleep(deadline - now - SPIN);
    }
    while Instant::now() < deadline {
        thread::yield_now();
    }
}

/// A transport that accepts every write: `--demo` runs the whole app,
/// device thread included, without a headset.
#[derive(Default)]
pub struct Demo;

impl Transport for Demo {
    fn control_out(&mut self, _req: ControlRequest, _data: &[u8]) -> Result<()> {
        Ok(())
    }

    fn control_in(&mut self, _req: ControlRequest, _buf: &mut [u8]) -> Result<usize> {
        Err(Error::NotImplemented("reads in --demo"))
    }
}

/// Number of LEDs the frames carry (for the Device page).
pub const LEDS: usize = LED_COUNT;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Counts writes, so tests can see the thread talk to the device.
    #[derive(Clone, Default)]
    struct Counter(Arc<Mutex<usize>>);

    impl Transport for Counter {
        fn control_out(&mut self, _req: ControlRequest, _data: &[u8]) -> Result<()> {
            *self.0.lock().unwrap() += 1;
            Ok(())
        }
        fn control_in(&mut self, _req: ControlRequest, _buf: &mut [u8]) -> Result<usize> {
            Err(Error::NotImplemented("reads"))
        }
    }

    fn wait_for(rx: &mpsc::Receiver<String>, what: &str) {
        let got = rx.recv_timeout(Duration::from_secs(5)).expect("status");
        assert!(got.starts_with(what), "{got}");
    }

    #[test]
    fn applies_states_and_saves() {
        let writes = Counter::default();
        let w = writes.clone();
        let (stx, srx) = mpsc::channel();
        let tx = spawn(
            move || Ok(ThetaLighting::new(Box::new(w.clone()))),
            move |s| stx.send(format!("{s:?}")).unwrap(),
            Instant::now(),
        );
        wait_for(&srx, "Connected");
        tx.send(Command::Apply(LightState::default())).unwrap();
        tx.send(Command::SaveDefault(Rgb::new(255, 0, 0))).unwrap();
        wait_for(&srx, "Saved");
        // An animation keeps writing frames.
        let before = *writes.0.lock().unwrap();
        tx.send(Command::Apply(LightState {
            mode: Mode::Anim("rainbow"),
            ..LightState::default()
        }))
        .unwrap();
        thread::sleep(Duration::from_millis(200));
        assert!(*writes.0.lock().unwrap() > before + 10);
    }

    #[test]
    fn blank_stops_frames_and_keeps_the_state() {
        let writes = Counter::default();
        let w = writes.clone();
        let (stx, srx) = mpsc::channel();
        let tx = spawn(
            move || Ok(ThetaLighting::new(Box::new(w.clone()))),
            move |s| stx.send(format!("{s:?}")).unwrap(),
            Instant::now(),
        );
        wait_for(&srx, "Connected");
        tx.send(Command::Apply(LightState {
            mode: Mode::Anim("wave"),
            ..LightState::default()
        }))
        .unwrap();
        tx.send(Command::Blank(true)).unwrap();
        thread::sleep(Duration::from_millis(100));
        let dark = *writes.0.lock().unwrap();
        thread::sleep(Duration::from_millis(200));
        assert_eq!(*writes.0.lock().unwrap(), dark, "no frames while dark");
        tx.send(Command::Blank(false)).unwrap();
        thread::sleep(Duration::from_millis(200));
        assert!(*writes.0.lock().unwrap() > dark + 3, "animation resumes");
    }

    #[test]
    fn reports_when_the_headset_cannot_be_opened() {
        let (stx, srx) = mpsc::channel();
        let _tx = spawn(
            || Err(Error::Transport("Access is denied".into())),
            move |s| stx.send(format!("{s:?}")).unwrap(),
            Instant::now(),
        );
        wait_for(&srx, "Unavailable");
    }
}
