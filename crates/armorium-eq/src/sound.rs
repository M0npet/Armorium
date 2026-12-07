//! Sound effects after the equaliser, for a playback output: bass boost,
//! voice clarity, compressor, virtual surround (upmix to 5.1 / 7.1),
//! reverb, a gain per channel and a limiter that keeps the result from
//! clipping.
//!
//! [`SoundState`] is the second line of a device's settings file (the
//! first is the [`EqState`](crate::EqState)); [`SoundProcessor`] runs it.
//! Everything at its neutral value passes audio through untouched.

use crate::{Biquad, Filter, MAX_CHANNELS};

/// Most bass boost / voice clarity, dB.
pub const MAX_BOOST: f32 = 12.0;
/// Range of a channel's gain, dB.
pub const CHANNEL_RANGE: (f32, f32) = (-24.0, 6.0);
/// Names of the channels of a 7.1 output, in Windows' order.
pub const CHANNEL_NAMES: [&str; MAX_CHANNELS] = ["FL", "FR", "C", "LFE", "BL", "BR", "SL", "SR"];
/// Reverb presets: 0 off, 1 room, 2 hall.
pub const REVERBS: u8 = 3;

const BASS_HZ: f64 = 100.0;
const CLARITY_HZ: f64 = 2500.0;
const CLARITY_Q: f64 = 0.9;
const LIMIT: f64 = 0.98;

/// Sound effects of one device.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundState {
    /// Low-shelf boost below 100 Hz, 0..=[`MAX_BOOST`] dB.
    pub bass: f32,
    /// Presence boost around 2.5 kHz, 0..=[`MAX_BOOST`] dB.
    pub clarity: f32,
    /// Compressor amount, 0..=100 %.
    pub compressor: u8,
    /// Spread the front left/right over the other channels.
    pub surround: bool,
    /// 0 off, 1 room, 2 hall.
    pub reverb: u8,
    /// Gain of each channel ([`CHANNEL_NAMES`]), dB.
    pub channels: [f32; MAX_CHANNELS],
}

impl Default for SoundState {
    fn default() -> Self {
        Self {
            bass: 0.0,
            clarity: 0.0,
            compressor: 0,
            surround: false,
            reverb: 0,
            channels: [0.0; MAX_CHANNELS],
        }
    }
}

fn step(db: f32, lo: f32, hi: f32) -> f32 {
    ((db * 2.0).round() / 2.0).clamp(lo, hi)
}

impl SoundState {
    /// Everything at its neutral value: nothing to do.
    pub fn is_neutral(&self) -> bool {
        *self == Self::default()
    }

    /// Sets the bass boost.
    pub fn set_bass(&mut self, db: f32) {
        self.bass = step(db, 0.0, MAX_BOOST);
    }

    /// Sets the voice clarity.
    pub fn set_clarity(&mut self, db: f32) {
        self.clarity = step(db, 0.0, MAX_BOOST);
    }

    /// Sets the compressor amount, %.
    pub fn set_compressor(&mut self, pct: i32) {
        self.compressor = pct.clamp(0, 100) as u8;
    }

    /// Sets the reverb (unknown values turn it off).
    pub fn set_reverb(&mut self, r: i32) {
        self.reverb = if (0..i32::from(REVERBS)).contains(&r) {
            r as u8
        } else {
            0
        };
    }

    /// Sets the gain of channel `i` (ignored when out of range).
    pub fn set_channel(&mut self, i: usize, db: f32) {
        if let Some(c) = self.channels.get_mut(i) {
            *c = step(db, CHANNEL_RANGE.0, CHANNEL_RANGE.1);
        }
    }

    /// One line: `bass,clarity,compressor,surround,reverb,ch1,...,ch8`.
    pub fn to_text(&self) -> String {
        let mut p = vec![
            self.bass.to_string(),
            self.clarity.to_string(),
            self.compressor.to_string(),
            u8::from(self.surround).to_string(),
            self.reverb.to_string(),
        ];
        p.extend(self.channels.iter().map(f32::to_string));
        p.join(",")
    }

    /// Reads [`to_text`](Self::to_text); `None` when the line is damaged.
    pub fn parse(text: &str) -> Option<Self> {
        let p: Vec<&str> = text.split(',').map(str::trim).collect();
        if p.len() != 5 + MAX_CHANNELS {
            return None;
        }
        let num = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite());
        let int = |s: &str| s.parse::<i32>().ok();
        let mut s = Self {
            surround: p[3] == "1",
            ..Self::default()
        };
        s.set_bass(num(p[0])?);
        s.set_clarity(num(p[1])?);
        s.set_compressor(int(p[2])?);
        s.set_reverb(int(p[4])?);
        for (i, v) in p[5..].iter().enumerate() {
            s.set_channel(i, num(v)?);
        }
        Some(s)
    }
}

/// Second-order low shelf (RBJ) at `freq` with `gain_db`, slope 1.
fn low_shelf(freq: f64, gain_db: f64, rate: f64) -> Biquad {
    if gain_db == 0.0 || !(freq > 0.0 && freq < rate / 2.0) {
        return Biquad::IDENTITY;
    }
    let a = 10f64.powf(gain_db / 40.0);
    let w0 = 2.0 * std::f64::consts::PI * freq / rate;
    let (sin, cos) = w0.sin_cos();
    let alpha = sin / 2.0 * 2f64.sqrt();
    let sa = 2.0 * a.sqrt() * alpha;
    let a0 = (a + 1.0) + (a - 1.0) * cos + sa;
    Biquad::from_coeffs(
        a * ((a + 1.0) - (a - 1.0) * cos + sa) / a0,
        2.0 * a * ((a - 1.0) - (a + 1.0) * cos) / a0,
        a * ((a + 1.0) - (a - 1.0) * cos - sa) / a0,
        -2.0 * ((a - 1.0) + (a + 1.0) * cos) / a0,
        ((a + 1.0) + (a - 1.0) * cos - sa) / a0,
    )
}

fn coef(ms: f64, rate: f64) -> f64 {
    (-1.0 / (ms * 0.001 * rate)).exp()
}

fn db_to_lin(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// A fixed delay line.
#[derive(Clone, Debug)]
struct Delay {
    buf: Vec<f64>,
    pos: usize,
}

impl Delay {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            pos: 0,
        }
    }

    /// Pushes `x`, returns the sample from `len` ago.
    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        let y = self.buf[self.pos];
        self.buf[self.pos] = x;
        self.pos = (self.pos + 1) % self.buf.len();
        y
    }

    fn clear(&mut self) {
        self.buf.fill(0.0);
    }
}

/// Feedback comb with damping (Freeverb style).
#[derive(Clone, Debug)]
struct Comb {
    line: Delay,
    store: f64,
}

impl Comb {
    #[inline]
    fn run(&mut self, x: f64, feedback: f64, damp: f64) -> f64 {
        let y = self.line.buf[self.line.pos];
        self.store = y * (1.0 - damp) + self.store * damp;
        self.line.buf[self.line.pos] = x + self.store * feedback;
        self.line.pos = (self.line.pos + 1) % self.line.buf.len();
        y
    }
}

/// Schroeder all-pass.
#[derive(Clone, Debug)]
struct AllPass {
    line: Delay,
}

impl AllPass {
    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        let b = self.line.buf[self.line.pos];
        let y = b - x;
        self.line.buf[self.line.pos] = x + b * 0.5;
        self.line.pos = (self.line.pos + 1) % self.line.buf.len();
        y
    }
}

/// One side (left or right) of the reverb.
#[derive(Clone, Debug)]
struct ReverbSide {
    combs: Vec<Comb>,
    passes: Vec<AllPass>,
}

impl ReverbSide {
    fn new(rate: f64, spread_ms: f64) -> Self {
        let ms = |m: f64| ((m + spread_ms) * 0.001 * rate) as usize;
        Self {
            combs: [25.3, 26.9, 28.9, 30.7, 32.2, 33.8, 35.3, 36.7]
                .into_iter()
                .map(|m| Comb {
                    line: Delay::new(ms(m)),
                    store: 0.0,
                })
                .collect(),
            passes: [12.6, 10.0, 7.7, 5.1]
                .into_iter()
                .map(|m| AllPass {
                    line: Delay::new(ms(m)),
                })
                .collect(),
        }
    }

    #[inline]
    fn run(&mut self, x: f64, feedback: f64, damp: f64) -> f64 {
        let mut y = 0.0;
        for c in &mut self.combs {
            y += c.run(x, feedback, damp);
        }
        for a in &mut self.passes {
            y = a.run(y);
        }
        y
    }

    fn clear(&mut self) {
        for c in &mut self.combs {
            c.line.clear();
            c.store = 0.0;
        }
        for a in &mut self.passes {
            a.line.clear();
        }
    }
}

/// Applies a [`SoundState`] to interleaved `f32` audio. Allocates only in
/// [`new`](Self::new).
#[derive(Clone, Debug)]
pub struct SoundProcessor {
    rate: f64,
    state: SoundState,
    active: bool,
    bass: [Filter; MAX_CHANNELS],
    clarity: [Filter; MAX_CHANNELS],
    gains: [f64; MAX_CHANNELS],
    // Surround: side and back copies of the front, delayed.
    side: [Delay; 2],
    back: [Delay; 2],
    // Compressor (linked over all channels).
    comp_on: bool,
    comp_thr_db: f64,
    comp_slope: f64,
    makeup_db: f64,
    comp_env: f64,
    comp_att: f64,
    comp_rel: f64,
    // Reverb.
    reverb: [ReverbSide; 2],
    feedback: f64,
    damp: f64,
    wet: f64,
    // Limiter (linked).
    lim_gain: f64,
    lim_rel: f64,
}

impl SoundProcessor {
    /// A processor for audio at `rate` Hz, neutral.
    pub fn new(rate: f64) -> Self {
        let ms = |m: f64| (m * 0.001 * rate) as usize;
        Self {
            rate,
            state: SoundState::default(),
            active: false,
            bass: [Filter::new(Biquad::IDENTITY); MAX_CHANNELS],
            clarity: [Filter::new(Biquad::IDENTITY); MAX_CHANNELS],
            gains: [1.0; MAX_CHANNELS],
            side: [Delay::new(ms(8.0)), Delay::new(ms(8.0))],
            back: [Delay::new(ms(15.0)), Delay::new(ms(17.0))],
            comp_on: false,
            comp_thr_db: 0.0,
            comp_slope: 0.0,
            makeup_db: 0.0,
            comp_env: 0.0,
            comp_att: coef(10.0, rate),
            comp_rel: coef(200.0, rate),
            reverb: [ReverbSide::new(rate, 0.0), ReverbSide::new(rate, 0.5)],
            feedback: 0.0,
            damp: 0.3,
            wet: 0.0,
            lim_gain: 1.0,
            lim_rel: coef(100.0, rate),
        }
    }

    /// The settings in use.
    pub fn state(&self) -> &SoundState {
        &self.state
    }

    /// Switches to new settings. Doesn't allocate.
    pub fn set(&mut self, s: &SoundState) {
        if s.reverb != self.state.reverb {
            for r in &mut self.reverb {
                r.clear();
            }
        }
        self.state = s.clone();
        self.active = !s.is_neutral();
        let shelf = low_shelf(BASS_HZ, f64::from(s.bass), self.rate);
        let presence = Biquad::peaking(CLARITY_HZ, f64::from(s.clarity), CLARITY_Q, self.rate);
        for f in &mut self.bass {
            f.set(shelf);
        }
        for f in &mut self.clarity {
            f.set(presence);
        }
        for (g, db) in self.gains.iter_mut().zip(s.channels) {
            *g = db_to_lin(f64::from(db));
        }
        let k = f64::from(s.compressor) / 100.0;
        self.comp_on = s.compressor > 0;
        self.comp_thr_db = -10.0 - 20.0 * k;
        self.comp_slope = 1.0 - 1.0 / (1.0 + 3.0 * k);
        self.makeup_db = -self.comp_thr_db * self.comp_slope * 0.5;
        (self.feedback, self.wet) = match s.reverb {
            1 => (0.70, 0.12),
            2 => (0.84, 0.20),
            _ => (0.0, 0.0),
        };
    }

    /// Forgets everything heard so far.
    pub fn reset(&mut self) {
        for f in self.bass.iter_mut().chain(self.clarity.iter_mut()) {
            f.reset();
        }
        for d in self.side.iter_mut().chain(self.back.iter_mut()) {
            d.clear();
        }
        for r in &mut self.reverb {
            r.clear();
        }
        self.comp_env = 0.0;
        self.lim_gain = 1.0;
    }

    /// Processes `samples` in place: interleaved frames of `channels`
    /// channels (channels beyond [`MAX_CHANNELS`] pass through).
    pub fn process(&mut self, samples: &mut [f32], channels: usize) {
        if !self.active || channels == 0 {
            return;
        }
        let used = channels.min(MAX_CHANNELS);
        let mut x = [0f64; MAX_CHANNELS];
        for frame in samples.chunks_exact_mut(channels) {
            for (v, s) in x.iter_mut().zip(frame.iter()).take(used) {
                *v = f64::from(*s);
            }
            if self.state.surround && used >= 6 {
                let (l, r) = (x[0], x[1]);
                x[2] += 0.35 * (l + r);
                let (bl, br) = (self.back[0].run(l - 0.5 * r), self.back[1].run(r - 0.5 * l));
                x[4] += 0.5 * bl;
                x[5] += 0.5 * br;
                if used >= 8 {
                    x[6] += 0.6 * self.side[0].run(l);
                    x[7] += 0.6 * self.side[1].run(r);
                }
            }
            for ((v, b), c) in x[..used]
                .iter_mut()
                .zip(self.bass.iter_mut())
                .zip(self.clarity.iter_mut())
            {
                *v = c.run(b.run(*v));
            }
            if self.comp_on {
                let peak = x[..used].iter().fold(0.0f64, |m, v| m.max(v.abs()));
                let c = if peak > self.comp_env {
                    self.comp_att
                } else {
                    self.comp_rel
                };
                self.comp_env = peak + (self.comp_env - peak) * c;
                let level = 20.0 * (self.comp_env + 1e-9).log10();
                let over = (level - self.comp_thr_db).max(0.0);
                let g = db_to_lin(self.makeup_db - over * self.comp_slope);
                for v in &mut x[..used] {
                    *v *= g;
                }
            }
            if self.wet > 0.0 {
                let mono = x[..used].iter().sum::<f64>() / used as f64;
                let wl = self.reverb[0].run(mono, self.feedback, self.damp) * self.wet;
                let wr = self.reverb[1].run(mono, self.feedback, self.damp) * self.wet;
                for (ch, v) in x[..used].iter_mut().enumerate() {
                    if ch != 3 {
                        *v += if ch % 2 == 0 { wl } else { wr };
                    }
                }
            }
            for (v, g) in x[..used].iter_mut().zip(self.gains) {
                *v *= g;
            }
            // Limiter: instant attack, 100 ms release.
            let peak = x[..used].iter().fold(0.0f64, |m, v| m.max(v.abs()));
            let released = 1.0 + (self.lim_gain - 1.0) * self.lim_rel;
            let cap = if peak > LIMIT { LIMIT / peak } else { 1.0 };
            self.lim_gain = released.min(cap);
            for (s, v) in frame.iter_mut().zip(x.iter()).take(used) {
                *s = (v * self.lim_gain) as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    #[test]
    fn text_round_trip_and_clamping() {
        let mut s = SoundState::default();
        assert!(s.is_neutral());
        s.set_bass(20.0);
        s.set_clarity(3.3);
        s.set_compressor(150);
        s.set_reverb(9);
        s.set_channel(3, -40.0);
        s.set_channel(8, 1.0);
        s.surround = true;
        assert_eq!(
            (s.bass, s.clarity, s.compressor, s.reverb),
            (12.0, 3.5, 100, 0)
        );
        assert_eq!(s.channels[3], -24.0);
        assert_eq!(SoundState::parse(&s.to_text()), Some(s));
        assert_eq!(SoundState::parse("1,2"), None);
        assert_eq!(SoundState::parse("x,0,0,0,0,0,0,0,0,0,0,0,0"), None);
    }

    fn sine(freq: f64, amp: f64, n: usize, ch: usize) -> Vec<f32> {
        (0..n * ch)
            .map(|i| ((2.0 * PI * freq * (i / ch) as f64 / 48_000.0).sin() * amp) as f32)
            .collect()
    }

    fn rms(x: &[f32], ch: usize, c: usize, from: usize) -> f64 {
        let v: Vec<f64> = x.chunks(ch).skip(from).map(|f| f64::from(f[c])).collect();
        (v.iter().map(|s| s * s).sum::<f64>() / v.len() as f64).sqrt()
    }

    fn run(p: &mut SoundProcessor, mut x: Vec<f32>, ch: usize) -> Vec<f32> {
        for b in x.chunks_mut(480 * ch) {
            p.process(b, ch);
        }
        x
    }

    #[test]
    fn neutral_is_bit_exact() {
        let mut p = SoundProcessor::new(48_000.0);
        let x = sine(440.0, 0.5, 4800, 8);
        assert_eq!(run(&mut p, x.clone(), 8), x);
    }

    #[test]
    fn bass_boost_lifts_lows_only() {
        let mut s = SoundState::default();
        s.set_bass(6.0);
        let db = |f: f64| {
            let mut p = SoundProcessor::new(48_000.0);
            p.set(&s);
            let y = run(&mut p, sine(f, 0.1, 48_000, 2), 2);
            20.0 * (rms(&y, 2, 0, 24_000) / (0.1 / 2f64.sqrt())).log10()
        };
        assert!((db(30.0) - 6.0).abs() < 0.5, "{}", db(30.0));
        assert!(db(3000.0).abs() < 0.2, "{}", db(3000.0));
    }

    #[test]
    fn channel_gain_and_limiter() {
        let mut s = SoundState::default();
        s.set_channel(1, -6.0);
        let mut p = SoundProcessor::new(48_000.0);
        p.set(&s);
        let y = run(&mut p, sine(500.0, 0.2, 4800, 2), 2);
        let ratio = rms(&y, 2, 1, 0) / rms(&y, 2, 0, 0);
        assert!((20.0 * ratio.log10() + 6.0).abs() < 0.05);
        s.set_channel(0, 6.0);
        p.set(&s);
        let y = run(&mut p, sine(500.0, 0.9, 4800, 2), 2);
        assert!(y.iter().all(|v| v.abs() <= LIMIT as f32 + 1e-6));
    }

    #[test]
    fn surround_fills_the_other_channels() {
        let mut s = SoundState {
            surround: true,
            ..SoundState::default()
        };
        let mut x = sine(300.0, 0.3, 9600, 8);
        for f in x.chunks_mut(8) {
            f[2..].fill(0.0);
        }
        let mut p = SoundProcessor::new(48_000.0);
        p.set(&s);
        let y = run(&mut p, x.clone(), 8);
        for c in [2, 4, 5, 6, 7] {
            assert!(rms(&y, 8, c, 2400) > 0.05, "channel {c}");
        }
        assert_eq!(rms(&y, 8, 3, 0), 0.0); // LFE untouched
                                           // Stereo outputs: nothing to spread to, sound unchanged.
        s.set_bass(0.0);
        let mut p = SoundProcessor::new(48_000.0);
        p.set(&s);
        let st = sine(300.0, 0.3, 4800, 2);
        assert_eq!(run(&mut p, st.clone(), 2), st);
    }

    #[test]
    fn reverb_leaves_a_decaying_tail() {
        let mut s = SoundState::default();
        s.set_reverb(2);
        let mut p = SoundProcessor::new(48_000.0);
        p.set(&s);
        let mut x = vec![0f32; 2 * 96_000];
        x[0] = 0.8;
        x[1] = 0.8;
        let y = run(&mut p, x, 2);
        let early = rms(&y, 2, 0, 2400);
        let tail: Vec<f32> = y[2 * 72_000..].to_vec();
        assert!(early > 1e-4, "{early}");
        assert!(rms(&tail, 2, 0, 0) < early / 10.0);
        assert!(y.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn compressor_evens_out_levels() {
        let level = |amp: f64, comp: i32| {
            let mut s = SoundState::default();
            s.set_compressor(comp);
            let mut p = SoundProcessor::new(48_000.0);
            p.set(&s);
            rms(&run(&mut p, sine(200.0, amp, 48_000, 2), 2), 2, 0, 24_000)
        };
        let comp = 20.0 * (level(0.5, 100) / level(0.05, 100)).log10();
        assert!(comp < 12.0, "{comp}");
    }
}
