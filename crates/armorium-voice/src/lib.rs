//! The microphone chain shared by the app and the sound engine.
//!
//! * [`VoiceState`] — the microphone settings of one device, with a
//!   one-line text form that the app writes and the engine reads (the same
//!   way as the equaliser in `armorium-eq`).
//! * [`VoiceProcessor`] — the chain itself for interleaved `f32` audio:
//!
//!   low cut (100 Hz) → noise suppression (RNNoise) → noise gate →
//!   clarity (presence boost at 3 kHz) → compressor → gain.
//!
//!   The microphone is mono: all channels are mixed, processed once and
//!   written back to every channel. Noise suppression runs only at 48 kHz
//!   (what RNNoise was trained for); at other rates the rest of the chain
//!   still works. It never allocates while processing.

use armorium_eq::{Biquad, Filter};
use nnnoiseless::DenoiseState;

/// Samples per noise-suppression frame (10 ms at 48 kHz).
pub const FRAME: usize = DenoiseState::FRAME_SIZE;

/// The only rate noise suppression runs at.
pub const DENOISE_RATE: f64 = 48_000.0;

/// Range of the gate threshold, in dBFS.
pub const GATE_RANGE: (f32, f32) = (-80.0, -20.0);
/// Most clarity boost, in dB.
pub const MAX_CLARITY: f32 = 12.0;
/// Most extra gain, in dB.
pub const MAX_GAIN: f32 = 24.0;

/// Low-cut corner, Hz.
const LOW_CUT_HZ: f64 = 100.0;
/// Centre of the clarity boost, Hz.
const CLARITY_HZ: f64 = 3000.0;
/// Width of the clarity boost.
const CLARITY_Q: f64 = 0.8;
/// How far a closed gate turns the sound down (about -50 dB).
const GATE_FLOOR: f64 = 0.003;

/// A preset: everything except the on switch and the gain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preset {
    /// Noise suppression, %.
    pub denoise: u8,
    /// Noise gate on.
    pub gate: bool,
    /// Gate threshold, dBFS.
    pub gate_db: f32,
    /// Low cut on.
    pub low_cut: bool,
    /// Clarity boost, dB.
    pub clarity: f32,
    /// Compressor amount, %.
    pub compressor: u8,
}

/// Built-in presets, in the order the window shows them: Natural, Clear
/// voice, Noisy room, Broadcast.
pub const PRESETS: [Preset; 4] = [
    Preset {
        denoise: 0,
        gate: false,
        gate_db: -50.0,
        low_cut: true,
        clarity: 0.0,
        compressor: 0,
    },
    Preset {
        denoise: 70,
        gate: false,
        gate_db: -50.0,
        low_cut: true,
        clarity: 3.0,
        compressor: 30,
    },
    Preset {
        denoise: 100,
        gate: true,
        gate_db: -45.0,
        low_cut: true,
        clarity: 2.0,
        compressor: 30,
    },
    Preset {
        denoise: 80,
        gate: true,
        gate_db: -55.0,
        low_cut: true,
        clarity: 5.0,
        compressor: 70,
    },
];

/// Microphone settings of one device.
#[derive(Clone, Debug, PartialEq)]
pub struct VoiceState {
    /// Whether the chain is applied at all.
    pub on: bool,
    /// Noise suppression, 0..=100 % (mix of the cleaned and the original
    /// sound).
    pub denoise: u8,
    /// Noise gate on.
    pub gate: bool,
    /// Gate threshold, dBFS ([`GATE_RANGE`]).
    pub gate_db: f32,
    /// Cut rumble below 100 Hz.
    pub low_cut: bool,
    /// Presence boost at 3 kHz, 0..=[`MAX_CLARITY`] dB.
    pub clarity: f32,
    /// Compressor amount, 0..=100 % (evens out loud and quiet speech).
    pub compressor: u8,
    /// Extra gain after the chain, 0..=[`MAX_GAIN`] dB.
    pub gain: f32,
}

impl Default for VoiceState {
    fn default() -> Self {
        let mut v = Self {
            on: false,
            denoise: 0,
            gate: false,
            gate_db: -50.0,
            low_cut: true,
            clarity: 0.0,
            compressor: 0,
            gain: 0.0,
        };
        v.apply_preset(1);
        v
    }
}

/// Rounds to half a decibel and clamps to `lo..=hi`.
fn step(db: f32, lo: f32, hi: f32) -> f32 {
    ((db * 2.0).round() / 2.0).clamp(lo, hi)
}

impl VoiceState {
    /// The preset these settings match, or -1.
    pub fn preset(&self) -> i32 {
        let now = Preset {
            denoise: self.denoise,
            gate: self.gate,
            gate_db: self.gate_db,
            low_cut: self.low_cut,
            clarity: self.clarity,
            compressor: self.compressor,
        };
        PRESETS
            .iter()
            .position(|p| *p == now)
            .map_or(-1, |i| i as i32)
    }

    /// Loads preset `index`; the on switch and the gain stay. Unknown
    /// indexes are ignored.
    pub fn apply_preset(&mut self, index: usize) {
        let Some(p) = PRESETS.get(index) else { return };
        self.denoise = p.denoise;
        self.gate = p.gate;
        self.gate_db = p.gate_db;
        self.low_cut = p.low_cut;
        self.clarity = p.clarity;
        self.compressor = p.compressor;
    }

    /// Sets noise suppression, %.
    pub fn set_denoise(&mut self, pct: i32) {
        self.denoise = pct.clamp(0, 100) as u8;
    }

    /// Sets the gate threshold.
    pub fn set_gate_db(&mut self, db: f32) {
        self.gate_db = step(db, GATE_RANGE.0, GATE_RANGE.1);
    }

    /// Sets the clarity boost.
    pub fn set_clarity(&mut self, db: f32) {
        self.clarity = step(db, 0.0, MAX_CLARITY);
    }

    /// Sets the compressor amount, %.
    pub fn set_compressor(&mut self, pct: i32) {
        self.compressor = pct.clamp(0, 100) as u8;
    }

    /// Sets the extra gain.
    pub fn set_gain(&mut self, db: f32) {
        self.gain = step(db, 0.0, MAX_GAIN);
    }

    /// One line for the settings file:
    /// `on,denoise,gate,gate_db,low_cut,clarity,compressor,gain`.
    pub fn to_text(&self) -> String {
        [
            u8::from(self.on).to_string(),
            self.denoise.to_string(),
            u8::from(self.gate).to_string(),
            self.gate_db.to_string(),
            u8::from(self.low_cut).to_string(),
            self.clarity.to_string(),
            self.compressor.to_string(),
            self.gain.to_string(),
        ]
        .join(",")
    }

    /// Reads [`to_text`](Self::to_text); `None` when the line is damaged.
    pub fn parse(text: &str) -> Option<Self> {
        let p: Vec<&str> = text.split(',').map(str::trim).collect();
        if p.len() != 8 {
            return None;
        }
        let num = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite());
        let int = |s: &str| s.parse::<i32>().ok();
        let mut v = Self {
            on: p[0] == "1",
            gate: p[2] == "1",
            low_cut: p[4] == "1",
            ..Self::default()
        };
        v.set_denoise(int(p[1])?);
        v.set_gate_db(num(p[3])?);
        v.set_clarity(num(p[5])?);
        v.set_compressor(int(p[6])?);
        v.set_gain(num(p[7])?);
        Some(v)
    }
}

/// One-pole smoothing coefficient for a time constant of `ms` at `rate`.
fn coef(ms: f64, rate: f64) -> f64 {
    (-1.0 / (ms * 0.001 * rate)).exp()
}

fn db_to_lin(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// Noise gate, compressor and gain: everything after noise suppression.
#[derive(Clone, Debug)]
struct Dynamics {
    rate: f64,
    gate_on: bool,
    gate_thr: f64,
    gate_env: f64,
    gate_gain: f64,
    hold: usize,
    hold_len: usize,
    env_release: f64,
    gate_open: f64,
    gate_close: f64,
    clarity: Filter,
    comp_on: bool,
    comp_thr_db: f64,
    comp_slope: f64,
    makeup_db: f64,
    comp_env: f64,
    comp_att: f64,
    comp_rel: f64,
    gain: f64,
}

impl Dynamics {
    fn new(rate: f64) -> Self {
        Self {
            rate,
            gate_on: false,
            gate_thr: 0.0,
            gate_env: 0.0,
            gate_gain: 1.0,
            hold: 0,
            hold_len: (0.08 * rate) as usize,
            env_release: coef(50.0, rate),
            gate_open: coef(1.0, rate),
            gate_close: coef(60.0, rate),
            clarity: Filter::new(Biquad::IDENTITY),
            comp_on: false,
            comp_thr_db: 0.0,
            comp_slope: 0.0,
            makeup_db: 0.0,
            comp_env: 0.0,
            comp_att: coef(5.0, rate),
            comp_rel: coef(150.0, rate),
            gain: 1.0,
        }
    }

    fn set(&mut self, s: &VoiceState) {
        self.gate_on = s.gate;
        self.gate_thr = db_to_lin(f64::from(s.gate_db));
        self.clarity.set(Biquad::peaking(
            CLARITY_HZ,
            f64::from(s.clarity),
            CLARITY_Q,
            self.rate,
        ));
        let k = f64::from(s.compressor) / 100.0;
        self.comp_on = s.compressor > 0;
        self.comp_thr_db = -12.0 - 18.0 * k;
        let ratio = 1.0 + 5.0 * k;
        self.comp_slope = 1.0 - 1.0 / ratio;
        // Make up about half of what the compressor takes off loud speech.
        self.makeup_db = -self.comp_thr_db * self.comp_slope * 0.5;
        self.gain = db_to_lin(f64::from(s.gain));
    }

    fn reset(&mut self) {
        self.gate_env = 0.0;
        self.gate_gain = 1.0;
        self.hold = 0;
        self.clarity.reset();
        self.comp_env = 0.0;
    }

    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        let mut y = x;
        if self.gate_on {
            let a = x.abs();
            self.gate_env = if a > self.gate_env {
                a
            } else {
                self.gate_env * self.env_release
            };
            if self.gate_env >= self.gate_thr {
                self.hold = self.hold_len;
            } else if self.hold > 0 {
                self.hold -= 1;
            }
            let (target, c) = if self.hold > 0 {
                (1.0, self.gate_open)
            } else {
                (GATE_FLOOR, self.gate_close)
            };
            self.gate_gain = target + (self.gate_gain - target) * c;
            y *= self.gate_gain;
        }
        y = self.clarity.run(y);
        if self.comp_on {
            let a = y.abs();
            let c = if a > self.comp_env {
                self.comp_att
            } else {
                self.comp_rel
            };
            self.comp_env = a + (self.comp_env - a) * c;
            let level = 20.0 * (self.comp_env + 1e-9).log10();
            let over = (level - self.comp_thr_db).max(0.0);
            y *= db_to_lin(self.makeup_db - over * self.comp_slope);
        }
        (y * self.gain).clamp(-1.0, 1.0)
    }
}

/// Applies a [`VoiceState`] to interleaved `f32` microphone audio.
pub struct VoiceProcessor {
    state: VoiceState,
    low_cut: Filter,
    dynamics: Dynamics,
    /// Present at 48 kHz only.
    denoiser: Option<Box<DenoiseState<'static>>>,
    input: [f32; FRAME],
    output: [f32; FRAME],
    pos: usize,
    /// The previous frame after the low cut: RNNoise answers one frame
    /// late, so this is what its output lines up with.
    dry: [f32; FRAME],
    scaled: [f32; FRAME],
    wet: [f32; FRAME],
    voice: f32,
}

impl VoiceProcessor {
    /// A processor for audio at `rate` Hz, off.
    pub fn new(rate: f64) -> Self {
        let mut p = Self {
            state: VoiceState::default(),
            low_cut: Filter::new(Biquad::IDENTITY),
            dynamics: Dynamics::new(rate),
            denoiser: (rate == DENOISE_RATE).then(DenoiseState::new),
            input: [0.0; FRAME],
            output: [0.0; FRAME],
            pos: 0,
            dry: [0.0; FRAME],
            scaled: [0.0; FRAME],
            wet: [0.0; FRAME],
            voice: 0.0,
        };
        p.low_cut_for(rate);
        p
    }

    fn low_cut_for(&mut self, rate: f64) {
        self.low_cut.set(if self.state.low_cut {
            Biquad::high_pass(LOW_CUT_HZ, std::f64::consts::FRAC_1_SQRT_2, rate)
        } else {
            Biquad::IDENTITY
        });
    }

    /// The settings in use.
    pub fn state(&self) -> &VoiceState {
        &self.state
    }

    /// Whether noise suppression can run (the rate is 48 kHz).
    pub fn can_denoise(&self) -> bool {
        self.denoiser.is_some()
    }

    /// Delay the chain adds, in frames: two noise-suppression frames at
    /// 48 kHz (the buffer and RNNoise itself), none otherwise.
    pub fn latency(&self) -> usize {
        if self.denoiser.is_some() {
            2 * FRAME
        } else {
            0
        }
    }

    /// RNNoise's estimate that the last frame held speech, 0..1.
    pub fn voice_probability(&self) -> f32 {
        self.voice
    }

    /// Switches to new settings. Doesn't allocate.
    pub fn set(&mut self, state: &VoiceState) {
        if state.on && !self.state.on {
            self.reset();
        }
        self.state = state.clone();
        self.low_cut_for(self.dynamics.rate);
        self.dynamics.set(state);
    }

    /// Forgets everything heard so far (after a gap in the stream).
    pub fn reset(&mut self) {
        self.low_cut.reset();
        self.dynamics.reset();
        self.input = [0.0; FRAME];
        self.output = [0.0; FRAME];
        self.dry = [0.0; FRAME];
        self.pos = 0;
    }

    /// Processes `samples` in place: interleaved frames of `channels`
    /// channels. Nothing happens while the chain is off.
    pub fn process(&mut self, samples: &mut [f32], channels: usize) {
        if !self.state.on || channels == 0 {
            return;
        }
        let inv = 1.0 / channels as f32;
        if self.denoiser.is_some() {
            for frame in samples.chunks_exact_mut(channels) {
                self.input[self.pos] = frame.iter().sum::<f32>() * inv;
                frame.fill(self.output[self.pos]);
                self.pos += 1;
                if self.pos == FRAME {
                    self.pos = 0;
                    self.run_frame();
                }
            }
        } else {
            for frame in samples.chunks_exact_mut(channels) {
                let x = f64::from(frame.iter().sum::<f32>() * inv);
                let y = self.dynamics.run(self.low_cut.run(x)) as f32;
                frame.fill(y);
            }
        }
    }

    /// One frame at 48 kHz: `input` → `output`.
    fn run_frame(&mut self) {
        for (s, x) in self.scaled.iter_mut().zip(self.input) {
            *s = self.low_cut.run(f64::from(x)) as f32;
        }
        // `scaled` holds the low-cut frame; `dry` the one before it.
        let k = f32::from(self.state.denoise) / 100.0;
        match self.denoiser.as_mut() {
            Some(d) if k > 0.0 => {
                let current = self.scaled;
                for s in &mut self.scaled {
                    *s *= 32768.0;
                }
                self.voice = d.process_frame(&mut self.wet, &self.scaled);
                for i in 0..FRAME {
                    self.output[i] = self.wet[i] / 32768.0 * k + self.dry[i] * (1.0 - k);
                }
                self.dry = current;
            }
            _ => {
                self.output = self.dry;
                self.dry = self.scaled;
            }
        }
        for y in &mut self.output {
            *y = self.dynamics.run(f64::from(*y)) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    #[test]
    fn presets_text_and_clamping() {
        let mut v = VoiceState::default();
        assert!(!v.on);
        assert_eq!(v.preset(), 1);
        v.apply_preset(3);
        assert_eq!(v.preset(), 3);
        v.set_clarity(4.3);
        assert_eq!(v.clarity, 4.5);
        assert_eq!(v.preset(), -1);
        v.apply_preset(42);
        assert_eq!(v.clarity, 4.5);
        v.set_gate_db(-200.0);
        v.set_gain(99.0);
        v.set_denoise(150);
        v.set_compressor(-3);
        assert_eq!(
            (v.gate_db, v.gain, v.denoise, v.compressor),
            (-80.0, 24.0, 100, 0)
        );
        v.on = true;
        assert_eq!(VoiceState::parse(&v.to_text()), Some(v));
        assert_eq!(VoiceState::parse("1,2,3"), None);
        assert_eq!(VoiceState::parse("1,x,0,-50,1,0,0,0"), None);
        assert_eq!(VoiceState::parse("1,50,0,NaN,1,0,0,0"), None);
    }

    fn on(f: impl FnOnce(&mut VoiceState)) -> VoiceState {
        let mut v = VoiceState {
            on: true,
            denoise: 0,
            gate: false,
            low_cut: false,
            clarity: 0.0,
            compressor: 0,
            ..VoiceState::default()
        };
        f(&mut v);
        v
    }

    fn sine(freq: f64, amp: f64, n: usize, rate: f64) -> Vec<f32> {
        (0..n)
            .map(|i| ((2.0 * PI * freq * i as f64 / rate).sin() * amp) as f32)
            .collect()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    /// Runs mono audio through `p` in 10 ms blocks.
    fn run(p: &mut VoiceProcessor, mut x: Vec<f32>, block: usize) -> Vec<f32> {
        for b in x.chunks_mut(block) {
            p.process(b, 1);
        }
        x
    }

    #[test]
    fn off_is_untouched_and_plain_on_is_a_delay() {
        let mut p = VoiceProcessor::new(48_000.0);
        let x = sine(440.0, 0.3, 4800, 48_000.0);
        assert_eq!(run(&mut p, x.clone(), 480), x);
        p.set(&on(|_| {}));
        assert_eq!(p.latency(), 960);
        let y = run(&mut p, x.clone(), 441);
        assert!(y[..960].iter().all(|&v| v == 0.0));
        assert_eq!(&y[960..], &x[..x.len() - 960]);
        // Other rates: no delay, no noise suppression.
        let mut p = VoiceProcessor::new(44_100.0);
        assert!(!p.can_denoise());
        p.set(&on(|_| {}));
        let x = sine(440.0, 0.3, 1000, 44_100.0);
        assert_eq!(run(&mut p, x.clone(), 100), x);
    }

    #[test]
    fn stereo_input_is_mixed_to_mono() {
        let mut p = VoiceProcessor::new(16_000.0);
        p.set(&on(|_| {}));
        let mut buf = [0.4f32, 0.2, -0.2, 0.0];
        p.process(&mut buf, 2);
        assert_eq!(buf, [0.3, 0.3, -0.1, -0.1]);
    }

    #[test]
    fn low_cut_removes_rumble_and_keeps_voice() {
        let mut p = VoiceProcessor::new(48_000.0);
        p.set(&on(|v| v.low_cut = true));
        let rumble = run(&mut p, sine(30.0, 0.5, 48_000, 48_000.0), 480);
        p.reset();
        let voice = run(&mut p, sine(1000.0, 0.5, 48_000, 48_000.0), 480);
        let ref_rms = 0.5 / 2f64.sqrt();
        assert!(rms(&rumble[24_000..]) < ref_rms * 0.15);
        assert!((rms(&voice[24_000..]) / ref_rms - 1.0).abs() < 0.02);
    }

    #[test]
    fn gate_closes_on_quiet_noise_and_opens_on_speech() {
        let rate = 48_000.0;
        let mut p = VoiceProcessor::new(rate);
        p.set(&on(|v| {
            v.gate = true;
            v.gate_db = -40.0;
        }));
        // -60 dBFS hiss, then a loud tone.
        let mut x = sine(5000.0, 0.001, 24_000, rate);
        x.extend(sine(500.0, 0.3, 24_000, rate));
        let y = run(&mut p, x, 480);
        assert!(rms(&y[12_000..24_000]) < 0.001 / 2f64.sqrt() * 0.01);
        let loud = rms(&y[36_000..]);
        assert!((loud / (0.3 / 2f64.sqrt()) - 1.0).abs() < 0.02, "{loud}");
    }

    #[test]
    fn compressor_evens_out_levels_and_gain_boosts() {
        let rate = 16_000.0;
        let level = |amp: f64, comp: i32| {
            let mut p = VoiceProcessor::new(rate);
            p.set(&on(|v| v.set_compressor(comp)));
            rms(&run(&mut p, sine(300.0, amp, 16_000, rate), 160)[8000..])
        };
        let raw = 20.0 * (level(0.5, 0) / level(0.05, 0)).log10();
        let comp = 20.0 * (level(0.5, 100) / level(0.05, 100)).log10();
        assert!((raw - 20.0).abs() < 0.1);
        assert!(comp < 10.0, "{comp}");
        let mut p = VoiceProcessor::new(rate);
        p.set(&on(|v| v.set_gain(6.0)));
        let y = run(&mut p, sine(300.0, 0.1, 16_000, rate), 160);
        assert!((rms(&y) / rms(&sine(300.0, 0.1, 16_000, rate)) - 2.0).abs() < 0.01);
        // Gain never pushes past full scale.
        p.set(&on(|v| v.set_gain(24.0)));
        let y = run(&mut p, sine(300.0, 0.9, 1600, rate), 160);
        assert!(y.iter().all(|v| v.abs() <= 1.0));
    }

    /// A noisy "voice": a 200 Hz buzz with harmonics, switching on and off
    /// every 300 ms, over steady white noise.
    fn noisy_voice(n: usize, rate: f64) -> (Vec<f32>, Vec<f32>) {
        let mut seed = 0x1234_5678u32;
        let mut noise = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (f64::from(seed) / f64::from(u32::MAX) - 0.5) * 0.1
        };
        let mut clean = Vec::with_capacity(n);
        let mut mixed = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f64 / rate;
            let talking = (t / 0.3) as usize % 2 == 0;
            let v = if talking {
                (1..6)
                    .map(|h| (2.0 * PI * 200.0 * f64::from(h) * t).sin() * 0.15 / f64::from(h))
                    .sum::<f64>()
            } else {
                0.0
            };
            clean.push(v as f32);
            mixed.push((v + noise()) as f32);
        }
        (clean, mixed)
    }

    #[test]
    fn noise_suppression_lowers_noise_in_the_pauses() {
        let rate = 48_000.0;
        let n = 4 * 48_000;
        let (_, mixed) = noisy_voice(n, rate);
        let pause = |y: &[f32]| {
            // Pauses: 0.3-0.6 s, 0.9-1.2 s, ... skip the first two seconds
            // while RNNoise learns the noise; shift by the chain's delay.
            let mut v = Vec::new();
            for k in [7usize, 9, 11] {
                let a = (k as f64 * 0.3 * rate) as usize + 960 + 4800;
                v.extend_from_slice(&y[a..a + 4800]);
            }
            rms(&v)
        };
        let mut p = VoiceProcessor::new(rate);
        p.set(&on(|_| {}));
        let plain = pause(&run(&mut p, mixed.clone(), 480));
        let mut p = VoiceProcessor::new(rate);
        p.set(&on(|v| v.set_denoise(100)));
        let cleaned = run(&mut p, mixed, 480);
        let quiet = pause(&cleaned);
        assert!(20.0 * (quiet / plain).log10() < -10.0, "{plain} -> {quiet}");
        assert!(cleaned.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn denoised_sound_lines_up_with_the_dry_sound() {
        // At part strength the cleaned and the original sound are mixed;
        // if they were out of step they would comb-filter. Find the delay
        // of the full chain on a sweep (no repeating period) and check it
        // is the reported latency.
        let rate = 48_000.0;
        let n = 96_000;
        let x: Vec<f32> = (0..n)
            .map(|i| {
                let t = f64::from(i) / rate;
                // 200 Hz -> 3.2 kHz over two seconds, exponential.
                let phase = 2.0 * PI * 200.0 * 2.0 / 16f64.ln() * (16f64.powf(t / 2.0) - 1.0);
                (phase.sin() * 0.3) as f32
            })
            .collect();
        for strength in [100, 50] {
            let mut p = VoiceProcessor::new(rate);
            p.set(&on(|v| v.set_denoise(strength)));
            let y = run(&mut p, x.clone(), 480);
            let mut best = (0usize, f64::MIN);
            for lag in 0..2400 {
                let c: f64 = (48_000..72_000)
                    .map(|i| f64::from(y[i]) * f64::from(x[i - lag]))
                    .sum();
                if c > best.1 {
                    best = (lag, c);
                }
            }
            assert_eq!(best.0, p.latency(), "strength {strength}");
        }
    }
}
