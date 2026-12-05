//! Lighting that follows the music: listens to what the PC plays and turns
//! it into a loudness for the left and the right channel, which the device
//! thread and the preview read from [`LEVELS`] (see
//! [`crate::model::LightState::colors_at`]).
//!
//! Where the sound comes from:
//! - Windows: WASAPI loopback of the default output
//!   (`armorium_engine::loopback`).
//! - Linux: the monitor of the default output, through `parec` (PipeWire's
//!   pipewire-pulse or PulseAudio; the output's name from `pactl`) or else
//!   `pw-record`.
//!
//! Listening runs on its own thread only while the mode is on and the
//! lighting can be seen; otherwise nothing is captured.

use std::io;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Loudness of the left and right channel, 0.0-1.0, shared between threads.
pub struct Levels([AtomicU32; 2]);

impl Levels {
    const fn new() -> Self {
        Self([AtomicU32::new(0), AtomicU32::new(0)])
    }

    /// The latest loudness, left and right.
    pub fn get(&self) -> [f32; 2] {
        [0, 1].map(|i| f32::from_bits(self.0[i].load(Ordering::Relaxed)))
    }

    fn set(&self, v: [f32; 2]) {
        for (a, x) in self.0.iter().zip(v) {
            a.store(x.to_bits(), Ordering::Relaxed);
        }
    }
}

/// What the listening thread measures.
pub static LEVELS: Levels = Levels::new();

/// Turns samples into a loudness per side: weighted towards the bass (the
/// beat), with a fast rise, a slower fall (the Speed slider) and automatic
/// gain, so quiet and loud music both use the whole range. Silence stays
/// dark: the gain never lifts noise below about -50 dBFS.
pub struct Analyzer {
    /// One-pole low-pass coefficient (~150 Hz).
    lp_k: f32,
    /// Envelope rise and fall per sample.
    attack: f32,
    release: f32,
    rate: f32,
    lp: [f32; 2],
    env: [f32; 2],
    /// Loudest recent envelope (automatic gain); falls back slowly.
    peak: f32,
    peak_fall: f32,
}

/// Quietest peak the gain follows (about -50 dBFS).
const FLOOR: f32 = 0.003;

impl Analyzer {
    /// An analyser for `rate` Hz.
    pub fn new(rate: u32) -> Self {
        let rate = rate.max(8000) as f32;
        let k = |secs: f32| 1.0 - (-1.0 / (secs * rate)).exp();
        let mut a = Self {
            lp_k: 1.0 - (-2.0 * std::f32::consts::PI * 150.0 / rate).exp(),
            attack: k(0.012),
            release: 0.0,
            rate,
            lp: [0.0; 2],
            env: [0.0; 2],
            peak: FLOOR,
            // Half the gain back in about 3 s.
            peak_fall: (0.5f32).powf(1.0 / (3.0 * rate)),
        };
        a.set_reaction(0.5);
        a
    }

    /// Speed slider (0.0-1.0): how fast the light falls back, from about
    /// 0.6 s to 0.06 s (0.2 s in the middle).
    pub fn set_reaction(&mut self, speed: f32) {
        let secs = 0.2 * 3f32.powf(1.0 - 2.0 * speed.clamp(0.0, 1.0));
        self.release = 1.0 - (-1.0 / (secs * self.rate)).exp();
    }

    /// Feeds interleaved samples with `channels` channels: the first two
    /// are left and right (mono feeds both); centre and LFE of surround go
    /// to both sides, the rest is ignored.
    pub fn push(&mut self, samples: &[f32], channels: usize) {
        let ch = channels.max(1);
        for f in samples.chunks_exact(ch) {
            let (mut l, mut r) = (f[0], if ch > 1 { f[1] } else { f[0] });
            if ch >= 4 {
                let mid = 0.7 * (f[2] + f[3]);
                l += mid;
                r += mid;
            }
            self.sample([l, r]);
        }
    }

    /// Time passed with nothing played.
    pub fn idle(&mut self, secs: f32) {
        let n = (secs * self.rate).min(self.rate) as usize;
        for _ in 0..n {
            self.sample([0.0; 2]);
        }
    }

    fn sample(&mut self, x: [f32; 2]) {
        for ((lp, env), x) in self.lp.iter_mut().zip(&mut self.env).zip(x) {
            *lp += self.lp_k * (x - *lp);
            let e = 0.7 * lp.abs() * 2.0 + 0.3 * x.abs();
            let k = if e > *env { self.attack } else { self.release };
            *env += k * (e - *env);
        }
        let loudest = self.env[0].max(self.env[1]);
        self.peak = (self.peak * self.peak_fall).max(loudest).max(FLOOR);
    }

    /// Loudness of left and right, 0.0-1.0.
    pub fn levels(&self) -> [f32; 2] {
        self.env.map(|e| (e / self.peak).clamp(0.0, 1.0).powf(1.4))
    }
}

/// Somewhere samples come from.
trait Source {
    fn rate(&self) -> u32;
    fn channels(&self) -> usize;
    /// What arrived since the last call (may block briefly on Linux).
    fn read(&mut self) -> io::Result<&[f32]>;
}

#[cfg(windows)]
impl Source for armorium_engine::loopback::Loopback {
    fn rate(&self) -> u32 {
        armorium_engine::loopback::Loopback::rate(self)
    }
    fn channels(&self) -> usize {
        armorium_engine::loopback::Loopback::channels(self)
    }
    fn read(&mut self) -> io::Result<&[f32]> {
        armorium_engine::loopback::Loopback::read(self)
    }
}

#[cfg(windows)]
fn open() -> io::Result<Box<dyn Source>> {
    Ok(Box::new(armorium_engine::loopback::Loopback::start()?))
}

/// The default output's monitor, read from `parec` or `pw-record`.
#[cfg(target_os = "linux")]
struct Monitor {
    child: std::process::Child,
    out: std::process::ChildStdout,
    bytes: Vec<u8>,
    buf: Vec<f32>,
}

#[cfg(target_os = "linux")]
const RATE: u32 = 48_000;

#[cfg(target_os = "linux")]
fn open() -> io::Result<Box<dyn Source>> {
    use std::process::{Command, Stdio};
    let rate = RATE.to_string();
    // The default output by name (some PulseAudio versions don't know
    // @DEFAULT_MONITOR@), then the alias, then PipeWire's own recorder.
    let sink = Command::new("pactl")
        .arg("get-default-sink")
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty());
    let named = sink.map(|s| format!("--device={s}.monitor"));
    let parec = |device: &str| {
        vec![
            device.to_string(),
            "--format=float32le".into(),
            "--rate".into(),
            rate.clone(),
            "--channels=2".into(),
            "--latency-msec=20".into(),
            "--raw".into(),
        ]
    };
    let mut tries: Vec<(&str, Vec<String>)> = Vec::new();
    if let Some(d) = &named {
        tries.push(("parec", parec(d)));
    }
    tries.push(("parec", parec("--device=@DEFAULT_MONITOR@")));
    tries.push((
        "pw-record",
        [
            "--format=f32",
            "--rate",
            &rate,
            "--channels=2",
            "-P",
            "{ stream.capture.sink = true }",
            "-",
        ]
        .map(String::from)
        .to_vec(),
    ));
    let mut last = io::Error::other("no parec or pw-record");
    for (exe, args) in tries {
        let mut child = match Command::new(exe)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                last = e;
                continue;
            }
        };
        let Some(out) = child.stdout.take() else {
            continue;
        };
        let mut m = Monitor {
            child,
            out,
            bytes: Vec::new(),
            buf: Vec::new(),
        };
        // A recorder that gives nothing (unknown device) ends at once.
        match m.read() {
            Ok(_) => return Ok(Box::new(m)),
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[cfg(target_os = "linux")]
impl Source for Monitor {
    fn rate(&self) -> u32 {
        RATE
    }
    fn channels(&self) -> usize {
        2
    }
    fn read(&mut self) -> io::Result<&[f32]> {
        use std::io::Read;
        // ~10 ms of stereo f32; the monitor streams silence too.
        let mut chunk = [0u8; 3840];
        let n = self.out.read(&mut chunk)?;
        if n == 0 {
            return Err(io::Error::other("the recorder stopped"));
        }
        self.bytes.extend_from_slice(&chunk[..n]);
        let whole = self.bytes.len() / 4 * 4;
        self.buf.clear();
        self.buf.extend(
            self.bytes[..whole]
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
        );
        self.bytes.drain(..whole);
        Ok(&self.buf)
    }
}

#[cfg(target_os = "linux")]
impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn open() -> io::Result<Box<dyn Source>> {
    Err(io::Error::other("not on this system yet"))
}

/// Starts and stops listening.
#[derive(Default)]
pub struct Capture {
    /// The thread runs while this is set.
    running: Option<Arc<AtomicBool>>,
    /// Speed slider, as f32 bits.
    reaction: Arc<AtomicU32>,
}

impl Capture {
    /// Listens (`on`) or stops; `speed` is the Speed slider.
    pub fn set(&mut self, on: bool, speed: f32) {
        self.reaction.store(speed.to_bits(), Ordering::Relaxed);
        match (on, self.running.is_some()) {
            (true, false) => {
                let run = Arc::new(AtomicBool::new(true));
                let (r, reaction) = (run.clone(), self.reaction.clone());
                let started = std::thread::Builder::new()
                    .name("armorium-music".into())
                    .spawn(move || listen(&r, &reaction));
                if started.is_ok() {
                    self.running = Some(run);
                }
            }
            (false, true) => {
                if let Some(r) = self.running.take() {
                    r.store(false, Ordering::Relaxed);
                }
            }
            _ => {}
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.set(false, 0.5);
    }
}

fn listen(run: &AtomicBool, reaction: &AtomicU32) {
    let mut source: Option<Box<dyn Source>> = None;
    let mut an = Analyzer::new(48_000);
    let mut retry = Instant::now();
    let mut last = Instant::now();
    while run.load(Ordering::Relaxed) {
        let now = Instant::now();
        if source.is_none() && now >= retry {
            match open() {
                Ok(s) => {
                    an = Analyzer::new(s.rate());
                    source = Some(s);
                }
                // No output yet (or it went away): try again.
                Err(_) => retry = now + Duration::from_secs(2),
            }
        }
        an.set_reaction(f32::from_bits(reaction.load(Ordering::Relaxed)));
        let dt = now.duration_since(last).as_secs_f32();
        last = now;
        let mut got = false;
        if let Some(s) = source.as_mut() {
            let ch = s.channels();
            match s.read() {
                Ok(buf) if !buf.is_empty() => {
                    an.push(buf, ch);
                    got = true;
                }
                Ok(_) => {}
                Err(_) => {
                    source = None;
                    retry = now + Duration::from_secs(1);
                }
            }
        }
        if !got {
            an.idle(dt);
        }
        LEVELS.set(an.levels());
        // Windows hands out what has arrived without waiting.
        if cfg!(windows) || source.is_none() {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    LEVELS.set([0.0; 2]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f32, amp: f32, secs: f32, left_only: bool) -> Vec<f32> {
        let n = (48_000.0 * secs) as usize;
        (0..n)
            .flat_map(|i| {
                let v = amp * (2.0 * std::f32::consts::PI * freq * i as f32 / 48_000.0).sin();
                [v, if left_only { 0.0 } else { v }]
            })
            .collect()
    }

    #[test]
    fn loud_bass_lights_up_and_falls_back() {
        let mut a = Analyzer::new(48_000);
        a.push(&tone(80.0, 0.5, 0.5, false), 2);
        let [l, r] = a.levels();
        assert!(l > 0.6 && r > 0.6, "{l} {r}");
        a.idle(1.0);
        assert!(a.levels()[0] < 0.05);
    }

    #[test]
    fn sides_follow_their_channel_and_gain_adapts() {
        let mut a = Analyzer::new(48_000);
        // Quiet music still uses the range: automatic gain.
        a.push(&tone(80.0, 0.02, 0.5, true), 2);
        let [l, r] = a.levels();
        assert!(l > 0.6, "{l}");
        assert!(r < 0.05, "{r}");
    }

    #[test]
    fn silence_and_noise_stay_dark() {
        let mut a = Analyzer::new(48_000);
        a.push(&vec![0.0; 48_000], 2);
        assert_eq!(a.levels(), [0.0; 2]);
        // -66 dBFS hiss stays near dark.
        a.push(&tone(5000.0, 0.0005, 0.5, false), 2);
        assert!(a.levels()[0] < 0.1);
    }

    #[test]
    fn surround_centre_counts_and_reaction_changes_the_fall() {
        let mut a = Analyzer::new(48_000);
        let frames: Vec<f32> = tone(80.0, 0.5, 0.3, false)
            .chunks(2)
            .flat_map(|f| [0.0, 0.0, f[0], 0.0, 0.0, 0.0])
            .collect();
        a.push(&frames, 6);
        assert!(a.levels()[1] > 0.5);
        let (mut slow, mut fast) = (Analyzer::new(48_000), Analyzer::new(48_000));
        slow.set_reaction(0.0);
        fast.set_reaction(1.0);
        for x in [&mut slow, &mut fast] {
            x.push(&tone(80.0, 0.5, 0.3, false), 2);
            x.idle(0.15);
        }
        assert!(slow.levels()[0] > fast.levels()[0] + 0.2);
        LEVELS.set([0.25, 0.75]);
        assert_eq!(LEVELS.get(), [0.25, 0.75]);
        LEVELS.set([0.0; 2]);
    }
}
