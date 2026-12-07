//! The device thread. It owns the headset, so slow USB writes and the
//! animation frame loop never block the window.
//!
//! The UI sends [`Command`]s; the thread answers with [`Status`] updates.
//! Several commands that arrive together are merged, so dragging a slider
//! sends only the latest state.

use crate::model::{LightState, Mode};
use armorium_core::{ControlRequest, Error, Lighting, Result, Rgb, Transport};
use armorium_devices::rog_theta71::{ColorCorrection, ThetaLighting, LED_COUNT, LED_POSITIONS};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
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
    /// Send the current state again. Without an open headset, try to open
    /// it.
    Refresh,
    /// The PC woke up: show the state at once, reopening the headset if
    /// it came back on USB (retried for a while), and send it again a
    /// little later in case the headset was still starting.
    Wake,
    /// Send the state again as it is (the thread's own follow-up after a
    /// wake; nothing is stored in the headset).
    Resend,
    /// `true`: close the headset and leave it alone (a firmware update is
    /// using it); `false`: open it again and show the state.
    Hold(bool),
}

/// How long to keep trying to reopen the headset after a wake.
const WAKE_RETRY: Duration = Duration::from_secs(15);
/// Pause between those tries.
const WAKE_STEP: Duration = Duration::from_millis(250);
/// After a wake the state is sent again at these delays: the headset may
/// still have been starting (and loading its stored colour) at first.
const WAKE_RESEND: [Duration; 2] = [Duration::from_millis(1500), Duration::from_secs(4)];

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
        .spawn(move || run(open, report, epoch, &rx))
        .expect("device thread starts");
    tx
}

fn run(
    open: impl Fn() -> Result<ThetaLighting>,
    report: impl Fn(Status),
    epoch: Instant,
    rx: &Receiver<Command>,
) {
    let mut thread = DeviceThread {
        open,
        report,
        device: None,
        correction: None,
        state: None,
        blank: false,
        held: false,
        resend: Vec::new(),
        next: Instant::now(),
    };
    thread.connect();
    let dt = Duration::from_secs_f64(1.0 / f64::from(FPS));
    loop {
        let animated = thread.animated();
        match thread.wait(rx, animated) {
            Wait::Quit => return,
            Wait::Command(first) => {
                let batch = std::iter::once(first).chain(rx.try_iter());
                thread.handle(batch);
            }
            Wait::Frame => thread.frame(epoch, dt),
        }
    }
}

/// What [`DeviceThread::wait`] came back with.
enum Wait {
    /// The app closed the channel.
    Quit,
    /// Work to do (more may be queued behind it).
    Command(Command),
    /// Nothing arrived and an animation runs: time for its next frame.
    Frame,
}

/// Everything the device thread keeps between commands.
struct DeviceThread<O, R> {
    open: O,
    report: R,
    device: Option<Device>,
    /// The colour correction asked for, applied again to a reopened headset.
    correction: Option<bool>,
    /// The last lighting the app asked for.
    state: Option<LightState>,
    /// Lighting kept dark (screen off, locked, asleep).
    blank: bool,
    /// A firmware update owns the headset.
    held: bool,
    /// Times to send the state again (after a wake).
    resend: Vec<Instant>,
    /// When the next animation frame is due.
    next: Instant,
}

impl<O, R> DeviceThread<O, R>
where
    O: Fn() -> Result<ThetaLighting>,
    R: Fn(Status),
{
    /// Opens the headset, reports the outcome and restores the correction.
    fn connect(&mut self) {
        self.device = match (self.open)() {
            Ok(l) => {
                (self.report)(Status::Connected);
                Some(Device::new(l))
            }
            Err(e) => {
                (self.report)(Status::Unavailable(e.to_string()));
                None
            }
        };
        restore(&mut self.device, self.correction);
    }

    /// Reports a failed write and lets go of the headset.
    fn fail(&mut self, e: &Error) {
        (self.report)(Status::Failed(e.to_string()));
        self.device = None;
    }

    fn animated(&self) -> bool {
        self.device.is_some()
            && !self.blank
            && self.state.as_ref().is_some_and(LightState::is_animated)
    }

    /// Waits for work: blocks when idle (until the next resend, if any),
    /// only polls between frames of an animation.
    fn wait(&mut self, rx: &Receiver<Command>, animated: bool) -> Wait {
        if animated {
            self.resend.clear(); // frames go out anyway
            return match rx.try_recv() {
                Ok(c) => Wait::Command(c),
                Err(TryRecvError::Empty) => Wait::Frame,
                Err(TryRecvError::Disconnected) => Wait::Quit,
            };
        }
        if let Some(&at) = self.resend.first() {
            return match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(c) => Wait::Command(c),
                Err(RecvTimeoutError::Timeout) => {
                    self.resend.remove(0);
                    Wait::Command(Command::Resend)
                }
                Err(RecvTimeoutError::Disconnected) => Wait::Quit,
            };
        }
        rx.recv().map_or(Wait::Quit, Wait::Command)
    }

    /// Runs a batch of queued commands; the lighting is sent once at the
    /// end, with the newest state.
    fn handle(&mut self, batch: impl Iterator<Item = Command>) {
        let mut apply = None;
        let mut wake = false;
        for cmd in batch {
            match cmd {
                Command::Apply(s) => apply = Some(s),
                Command::Blank(b) => {
                    self.blank = b;
                    apply = apply.or_else(|| self.state.clone());
                }
                Command::Hold(on) => {
                    self.held = on;
                    self.resend.clear();
                    self.device = None;
                    if !on {
                        self.connect();
                        apply = apply.or_else(|| self.state.clone());
                    }
                }
                // While held (firmware update), the headset is left alone.
                Command::Refresh | Command::Wake if self.held => {}
                Command::Refresh => {
                    match self.device.as_mut() {
                        Some(d) => d.hardware = None,
                        None => self.connect(),
                    }
                    apply = apply.or_else(|| self.state.clone());
                }
                Command::Resend => apply = apply.or_else(|| self.state.clone()),
                Command::Wake => {
                    wake = true;
                    apply = apply.or_else(|| self.state.clone());
                }
                Command::Correction(on) => {
                    self.correction = Some(on);
                    if let Some(d) = self.device.as_mut() {
                        d.lighting.set_correction(curve(on));
                    }
                }
                other => {
                    if let Some(d) = self.device.as_mut() {
                        if let Err(e) = d.other(&other, &self.report) {
                            self.fail(&e);
                        }
                    }
                }
            }
        }
        if wake {
            // The headset may have reset while the PC slept: select its
            // effect again, and if the old handle is gone, reopen it.
            if let Some(d) = self.device.as_mut() {
                d.hardware = None;
            }
            let now = Instant::now();
            self.resend = WAKE_RESEND.iter().map(|d| now + *d).collect();
        }
        if let Some(s) = apply {
            self.apply(s, wake);
        }
    }

    /// Sends `s` (dark while blanked) and remembers it.
    fn apply(&mut self, s: LightState, wake: bool) {
        // Dark: the same as the state with its lighting off, sent as a
        // frame (nothing is stored in the headset).
        let shown = if self.blank {
            LightState {
                power: false,
                ..s.clone()
            }
        } else {
            s.clone()
        };
        let mut sent = self.device.as_mut().map(|d| d.apply(&shown));
        if wake && !matches!(sent, Some(Ok(()))) {
            // Old handle dead or none: retry quietly while the headset
            // comes back on USB.
            self.device = reopen(&self.open, &self.report);
            restore(&mut self.device, self.correction);
            sent = self.device.as_mut().map(|d| d.apply(&shown));
        }
        if let Some(Err(e)) = sent {
            self.fail(&e);
        }
        self.state = Some(s);
        self.next = Instant::now();
    }

    /// Shows the next animation frame and waits until the one after is due.
    fn frame(&mut self, epoch: Instant, dt: Duration) {
        let (Some(d), Some(s)) = (self.device.as_mut(), self.state.as_ref()) else {
            return;
        };
        let t = epoch.elapsed().as_secs_f32();
        let levels = crate::music::LEVELS.get();
        if let Err(e) = d.lighting.frame(&s.colors_at(t, &LED_POSITIONS, levels)) {
            self.fail(&e);
            return;
        }
        self.next += dt;
        let now = Instant::now();
        if self.next <= now {
            self.next = now;
        } else {
            wait_until(self.next);
        }
    }
}

/// Correction curve for the setting.
fn curve(on: bool) -> ColorCorrection {
    if on {
        ColorCorrection::THETA
    } else {
        ColorCorrection::NONE
    }
}

/// Gives a newly opened headset the colour correction asked for.
fn restore(device: &mut Option<Device>, correction: Option<bool>) {
    if let (Some(d), Some(on)) = (device.as_mut(), correction) {
        d.lighting.set_correction(curve(on));
    }
}

/// Opens the headset again after a wake, trying every [`WAKE_STEP`] for up
/// to [`WAKE_RETRY`]; only the outcome is reported.
fn reopen(open: &impl Fn() -> Result<ThetaLighting>, report: &impl Fn(Status)) -> Option<Device> {
    let until = Instant::now() + WAKE_RETRY;
    loop {
        match open() {
            Ok(l) => {
                report(Status::Connected);
                return Some(Device::new(l));
            }
            Err(e) if Instant::now() >= until => {
                report(Status::Unavailable(e.to_string()));
                return None;
            }
            Err(_) => thread::sleep(WAKE_STEP),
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
            self.lighting
                .frame(&s.colors_at(0.0, &LED_POSITIONS, [0.0; 2]))?;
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

    fn other(&mut self, cmd: &Command, report: &impl Fn(Status)) -> Result<()> {
        match *cmd {
            Command::SaveDefault(c) => {
                if self.hardware.take().is_some() {
                    self.select(1)?;
                }
                self.lighting.set_color(c, true)?;
                report(Status::Saved);
            }
            Command::Apply(_)
            | Command::Blank(_)
            | Command::Refresh
            | Command::Wake
            | Command::Resend
            | Command::Correction(_)
            | Command::Hold(_) => {
                unreachable!("handled by the loop")
            }
        }
        Ok(())
    }
}

/// Waits until `deadline`. On Windows a high-resolution timer sleeps the
/// whole way (no spinning: that cost ~5 % of a core at 30 fps); elsewhere
/// (and on old Windows) a plain sleep is precise enough.
fn wait_until(deadline: Instant) {
    let now = Instant::now();
    if deadline <= now {
        return;
    }
    #[cfg(windows)]
    {
        thread_local! {
            static TIMER: Option<crate::timer::Precise> = crate::timer::Precise::new();
        }
        if TIMER
            .with(|t| t.as_ref().map(|t| t.sleep(deadline - now)))
            .is_some()
        {
            return;
        }
    }
    thread::sleep(deadline - now);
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
    use std::sync::atomic::{AtomicBool, Ordering};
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
    fn wake_reopens_a_headset_that_came_back() {
        // The first handle works until the PC sleeps and is dead after it;
        // opening works again only after a few tries (the headset coming
        // back on USB).
        let alive = Arc::new(AtomicBool::new(true));
        let opens = Arc::new(Mutex::new(0));
        let writes = Counter::default();
        let (o, w, a) = (opens.clone(), writes.clone(), alive.clone());
        let (stx, srx) = mpsc::channel();
        let tx = spawn(
            move || {
                let mut n = o.lock().unwrap();
                *n += 1;
                match *n {
                    1 => Ok(ThetaLighting::new(Box::new(Sleepy(a.clone())))),
                    2 | 3 => Err(Error::Transport("not there yet".into())),
                    _ => Ok(ThetaLighting::new(Box::new(w.clone()))),
                }
            },
            move |s| stx.send(format!("{s:?}")).unwrap(),
            Instant::now(),
        );
        wait_for(&srx, "Connected");
        tx.send(Command::Apply(LightState::default())).unwrap();
        thread::sleep(Duration::from_millis(100));
        // Asleep and awake again: the old handle is gone.
        alive.store(false, Ordering::Relaxed);
        tx.send(Command::Wake).unwrap();
        // Quiet retries, then one report and the state shown.
        wait_for(&srx, "Connected");
        assert_eq!(*opens.lock().unwrap(), 4);
        thread::sleep(Duration::from_millis(100));
        let shown = *writes.0.lock().unwrap();
        assert!(shown > 0, "state shown after the reopen");
        // Sent again a little later, with no further status.
        thread::sleep(WAKE_RESEND[0] + Duration::from_millis(300));
        assert!(*writes.0.lock().unwrap() > shown);
        assert!(srx.try_recv().is_err());
    }

    /// A headset handle that stops working when the flag goes false (the
    /// PC slept).
    struct Sleepy(Arc<AtomicBool>);

    impl Transport for Sleepy {
        fn control_out(&mut self, _req: ControlRequest, _data: &[u8]) -> Result<()> {
            if self.0.load(Ordering::Relaxed) {
                Ok(())
            } else {
                Err(Error::Transport("device gone".into()))
            }
        }
        fn control_in(&mut self, _req: ControlRequest, _buf: &mut [u8]) -> Result<usize> {
            Err(Error::Transport("device gone".into()))
        }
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
