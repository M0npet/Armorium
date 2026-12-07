//! The graphic equaliser shared by the app and the sound engine.
//!
//! * [`EqState`] — the settings of one device: ten bands from 31 Hz to
//!   16 kHz, a preamp and an on/off switch, with a one-line text form that
//!   the app writes and the engine reads.
//! * [`Biquad`] — one peaking filter (RBJ Audio EQ Cookbook).
//! * [`Processor`] — the whole chain for interleaved `f32` audio with up to
//!   [`MAX_CHANNELS`] channels. It never allocates while processing, so it is
//!   safe to call from a real-time audio thread.
//!
//! * [`sound`] — effects after the equaliser (bass, clarity, compressor,
//!   surround, reverb, channel gains, limiter).
//!
//! No I/O and no dependencies.

pub mod sound;
pub use sound::{SoundProcessor, SoundState};

/// Centre frequencies of the bands, in Hz.
pub const FREQS: [u32; 10] = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];

/// Number of bands.
pub const BANDS: usize = FREQS.len();

/// Gain range of a band and of the preamp, in dB.
pub const MAX_DB: f32 = 12.0;

/// Built-in presets, in the order the window shows them: Flat, Bass boost,
/// Voice, Treble, Footsteps.
pub const PRESETS: [[f32; BANDS]; 5] = [
    [0.0; BANDS],
    [6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [-3.0, -2.0, -1.0, 0.0, 2.0, 3.0, 3.0, 2.0, 0.0, -1.0],
    [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 4.0, 5.0, 6.0],
    [-4.0, -3.0, -2.0, -1.0, 0.0, 1.0, 3.0, 4.0, 3.0, 0.0],
];

/// Equaliser settings of one device.
#[derive(Clone, Debug, PartialEq)]
pub struct EqState {
    /// Whether the equaliser is applied.
    pub on: bool,
    /// Gain before the bands, -12..0 dB, to leave headroom for boosts.
    pub preamp: f32,
    /// Gain of each band, -12..12 dB.
    pub gains: [f32; BANDS],
}

impl Default for EqState {
    fn default() -> Self {
        Self {
            on: false,
            preamp: 0.0,
            gains: [0.0; BANDS],
        }
    }
}

/// Rounds to half a decibel and clamps to `lo..=hi`.
fn step(db: f32, lo: f32, hi: f32) -> f32 {
    ((db * 2.0).round() / 2.0).clamp(lo, hi)
}

impl EqState {
    /// The preset these gains match, or -1 for custom gains.
    pub fn preset(&self) -> i32 {
        PRESETS
            .iter()
            .position(|p| *p == self.gains)
            .map_or(-1, |i| i as i32)
    }

    /// Loads preset `index` and sets the preamp so the loudest boost can't
    /// clip. Unknown indexes are ignored.
    pub fn apply_preset(&mut self, index: usize) {
        let Some(p) = PRESETS.get(index) else { return };
        self.gains = *p;
        let peak = p.iter().copied().fold(0.0, f32::max);
        self.preamp = -peak;
    }

    /// Sets band `i` (ignored when out of range).
    pub fn set_band(&mut self, i: usize, db: f32) {
        if let Some(g) = self.gains.get_mut(i) {
            *g = step(db, -MAX_DB, MAX_DB);
        }
    }

    /// Sets the preamp.
    pub fn set_preamp(&mut self, db: f32) {
        self.preamp = step(db, -MAX_DB, 0.0);
    }

    /// One line for the settings file: `on,preamp,g1,...,g10`.
    pub fn to_text(&self) -> String {
        let mut parts = vec![u8::from(self.on).to_string(), self.preamp.to_string()];
        parts.extend(self.gains.iter().map(f32::to_string));
        parts.join(",")
    }

    /// Reads [`to_text`](Self::to_text); `None` when the line is damaged.
    pub fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.split(',').map(str::trim).collect();
        if parts.len() != 2 + BANDS {
            return None;
        }
        let num = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite());
        let mut eq = Self {
            on: parts[0] == "1",
            ..Self::default()
        };
        eq.set_preamp(num(parts[1])?);
        for (i, p) in parts[2..].iter().enumerate() {
            eq.set_band(i, num(p)?);
        }
        Some(eq)
    }
}

/// Most channels [`Processor`] handles (7.1).
pub const MAX_CHANNELS: usize = 8;

/// Q of every band: about one octave wide, so neighbouring bands blend.
pub const Q: f64 = 1.41;

/// Coefficients of one biquad, normalised so `a0 == 1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Biquad {
    /// A filter that passes the signal unchanged.
    pub const IDENTITY: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    /// Peaking filter: `gain_db` at `freq` Hz, width `q`, for audio sampled
    /// at `rate` Hz. Frequencies at or above Nyquist give [`Self::IDENTITY`].
    pub fn peaking(freq: f64, gain_db: f64, q: f64, rate: f64) -> Self {
        if gain_db == 0.0 || !(freq > 0.0 && freq < rate / 2.0) || q <= 0.0 {
            return Self::IDENTITY;
        }
        let a = 10f64.powf(gain_db / 40.0);
        let w0 = 2.0 * std::f64::consts::PI * freq / rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        Self {
            b0: (1.0 + alpha * a) / a0,
            b1: -2.0 * cos / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha / a) / a0,
        }
    }

    /// Coefficients already normalised so `a0 == 1`.
    pub(crate) fn from_coeffs(b0: f64, b1: f64, b2: f64, a1: f64, a2: f64) -> Self {
        Self { b0, b1, b2, a1, a2 }
    }

    /// Second-order high-pass at `freq` Hz with width `q` (0.707 =
    /// Butterworth). Frequencies outside `0..Nyquist` give
    /// [`Self::IDENTITY`].
    pub fn high_pass(freq: f64, q: f64, rate: f64) -> Self {
        if !(freq > 0.0 && freq < rate / 2.0) || q <= 0.0 {
            return Self::IDENTITY;
        }
        let w0 = 2.0 * std::f64::consts::PI * freq / rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 + cos) / 2.0 / a0,
            b1: -(1.0 + cos) / a0,
            b2: (1.0 + cos) / 2.0 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    /// Gain of the filter at `freq` Hz, in dB.
    pub fn response_db(&self, freq: f64, rate: f64) -> f64 {
        let w = 2.0 * std::f64::consts::PI * freq / rate;
        // |H(e^jw)| with z^-1 = e^-jw.
        let (c1, s1) = (w.cos(), -w.sin());
        let (c2, s2) = ((2.0 * w).cos(), -(2.0 * w).sin());
        let num = (
            self.b0 + self.b1 * c1 + self.b2 * c2,
            self.b1 * s1 + self.b2 * s2,
        );
        let den = (
            1.0 + self.a1 * c1 + self.a2 * c2,
            self.a1 * s1 + self.a2 * s2,
        );
        let mag2 = (num.0 * num.0 + num.1 * num.1) / (den.0 * den.0 + den.1 * den.1);
        10.0 * mag2.log10()
    }
}

/// Filter memory of one band on one channel (transposed direct form II).
#[derive(Clone, Copy, Debug, Default)]
struct Memory {
    z1: f64,
    z2: f64,
}

impl Memory {
    #[inline]
    fn run(&mut self, f: &Biquad, x: f64) -> f64 {
        let y = f.b0 * x + self.z1;
        self.z1 = f.b1 * x - f.a1 * y + self.z2;
        self.z2 = f.b2 * x - f.a2 * y;
        y
    }
}

/// One [`Biquad`] with its memory, for a single channel.
#[derive(Clone, Copy, Debug)]
pub struct Filter {
    coeffs: Biquad,
    memory: Memory,
}

impl Filter {
    /// A filter with empty memory.
    pub fn new(coeffs: Biquad) -> Self {
        Self {
            coeffs,
            memory: Memory::default(),
        }
    }

    /// Changes the coefficients and keeps the memory (no click).
    pub fn set(&mut self, coeffs: Biquad) {
        self.coeffs = coeffs;
    }

    /// Forgets the memory.
    pub fn reset(&mut self) {
        self.memory = Memory::default();
    }

    /// Filters one sample.
    #[inline]
    pub fn run(&mut self, x: f64) -> f64 {
        if self.coeffs == Biquad::IDENTITY {
            return x;
        }
        self.memory.run(&self.coeffs, x)
    }
}

/// Applies an [`EqState`] to interleaved `f32` audio.
#[derive(Clone, Debug)]
pub struct Processor {
    rate: f64,
    state: EqState,
    gain: f64,
    filters: [Biquad; BANDS],
    memory: [[Memory; BANDS]; MAX_CHANNELS],
}

impl Processor {
    /// A processor for audio at `rate` Hz, starting flat and off.
    pub fn new(rate: f64) -> Self {
        let mut p = Self {
            rate,
            state: EqState::default(),
            gain: 1.0,
            filters: [Biquad::IDENTITY; BANDS],
            memory: [[Memory::default(); BANDS]; MAX_CHANNELS],
        };
        p.set(&EqState::default());
        p
    }

    /// The settings in use.
    pub fn state(&self) -> &EqState {
        &self.state
    }

    /// Switches to new settings. The filter memory is kept, so changes while
    /// audio plays don't click. Doesn't allocate.
    pub fn set(&mut self, state: &EqState) {
        self.state = state.clone();
        self.gain = 10f64.powf(f64::from(state.preamp) / 20.0);
        for (i, f) in self.filters.iter_mut().enumerate() {
            *f = Biquad::peaking(f64::from(FREQS[i]), f64::from(state.gains[i]), Q, self.rate);
        }
    }

    /// Forgets the filter memory (after a gap in the stream).
    pub fn reset(&mut self) {
        self.memory = [[Memory::default(); BANDS]; MAX_CHANNELS];
    }

    /// Processes `samples` in place: interleaved frames of `channels`
    /// channels. Channels beyond [`MAX_CHANNELS`] pass through unchanged;
    /// nothing happens while the equaliser is off.
    pub fn process(&mut self, samples: &mut [f32], channels: usize) {
        if !self.state.on || channels == 0 {
            return;
        }
        let used = channels.min(MAX_CHANNELS);
        let active: [bool; BANDS] = std::array::from_fn(|i| self.filters[i] != Biquad::IDENTITY);
        for frame in samples.chunks_exact_mut(channels) {
            for (ch, s) in frame.iter_mut().take(used).enumerate() {
                let mem = &mut self.memory[ch];
                let mut x = f64::from(*s) * self.gain;
                for b in 0..BANDS {
                    if active[b] {
                        x = mem[b].run(&self.filters[b], x);
                    }
                }
                *s = x as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_recognised_and_leave_headroom() {
        let mut eq = EqState::default();
        assert_eq!(eq.preset(), 0);
        eq.apply_preset(1);
        assert_eq!(eq.preset(), 1);
        assert_eq!(eq.preamp, -6.0);
        eq.set_band(3, 2.3);
        assert_eq!(eq.gains[3], 2.5);
        assert_eq!(eq.preset(), -1);
        eq.apply_preset(99);
        assert_eq!(eq.gains[3], 2.5);
        for p in PRESETS {
            assert!(p.iter().all(|g| g.abs() <= MAX_DB));
        }
    }

    #[test]
    fn bands_and_preamp_are_clamped() {
        let mut eq = EqState::default();
        eq.set_band(0, 40.0);
        eq.set_band(1, -40.0);
        eq.set_band(BANDS, 5.0);
        eq.set_preamp(3.0);
        assert_eq!(eq.gains[0], 12.0);
        assert_eq!(eq.gains[1], -12.0);
        assert_eq!(eq.preamp, 0.0);
    }

    #[test]
    fn text_round_trip() {
        let mut eq = EqState {
            on: true,
            ..EqState::default()
        };
        eq.apply_preset(4);
        eq.set_band(9, -1.5);
        assert_eq!(EqState::parse(&eq.to_text()), Some(eq));
        assert_eq!(EqState::parse("1,0,1,2"), None);
        assert_eq!(EqState::parse("1,0,a,0,0,0,0,0,0,0,0,0"), None);
        assert_eq!(EqState::parse("1,NaN,0,0,0,0,0,0,0,0,0,0"), None);
    }

    #[test]
    fn peaking_filter_hits_its_gain_at_the_centre() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            for (f, g) in [(31.0, 6.0), (1000.0, -9.0), (16_000.0, 12.0)] {
                let bq = Biquad::peaking(f, g, Q, rate);
                assert!(
                    (bq.response_db(f, rate) - g).abs() < 0.01,
                    "{f} Hz at {rate}"
                );
                // Far from the centre the filter is almost flat.
                let far = if f < 1000.0 { f * 32.0 } else { f / 32.0 };
                assert!(
                    bq.response_db(far, rate).abs() < 0.3,
                    "{f} Hz far at {rate}"
                );
            }
        }
        assert_eq!(Biquad::peaking(1000.0, 0.0, Q, 48_000.0), Biquad::IDENTITY);
        assert_eq!(
            Biquad::peaking(30_000.0, 6.0, Q, 48_000.0),
            Biquad::IDENTITY
        );
    }

    /// RMS of a sine at `freq` after the processor, relative to before, in dB.
    fn measured_db(p: &mut Processor, freq: f64, channels: usize) -> Vec<f64> {
        let rate = 48_000.0;
        let n = 48_000;
        let mut buf = vec![0f32; n * channels];
        for i in 0..n {
            let v = (2.0 * std::f64::consts::PI * freq * i as f64 / rate).sin() as f32 * 0.25;
            for c in 0..channels {
                buf[i * channels + c] = v;
            }
        }
        // Process in small blocks, like an audio engine does.
        for block in buf.chunks_mut(480 * channels) {
            p.process(block, channels);
        }
        let skip = n / 2; // let the filters settle
        (0..channels)
            .map(|c| {
                let rms = |f: &dyn Fn(usize) -> f64| {
                    ((skip..n).map(|i| f(i).powi(2)).sum::<f64>() / (n - skip) as f64).sqrt()
                };
                let out = rms(&|i| f64::from(buf[i * channels + c]));
                20.0 * (out / (0.25 / 2f64.sqrt())).log10()
            })
            .collect()
    }

    #[test]
    fn processor_applies_bands_and_preamp_to_every_channel() {
        let mut eq = EqState {
            on: true,
            ..EqState::default()
        };
        eq.set_band(5, 6.0); // 1 kHz
        eq.set_preamp(-3.0);
        let mut p = Processor::new(48_000.0);
        p.set(&eq);
        for db in measured_db(&mut p, 1000.0, 8) {
            assert!((db - 3.0).abs() < 0.3, "{db}");
        }
        p.reset();
        for db in measured_db(&mut p, 125.0, 2) {
            // 125 Hz is three octaves away: only the preamp is left.
            assert!((db + 3.0).abs() < 0.3, "{db}");
        }
    }

    #[test]
    fn processor_off_or_flat_is_transparent() {
        let mut p = Processor::new(48_000.0);
        let mut eq = EqState::default();
        eq.set_band(0, 12.0);
        p.set(&eq); // off
        let mut buf = [0.5f32, -0.5, 0.25, -0.25];
        p.process(&mut buf, 2);
        assert_eq!(buf, [0.5, -0.5, 0.25, -0.25]);
        let flat = EqState {
            on: true,
            ..EqState::default()
        };
        p.set(&flat);
        p.process(&mut buf, 2);
        assert_eq!(buf, [0.5, -0.5, 0.25, -0.25]);
        // More channels than supported: the extra ones pass through.
        let mut wide = vec![0.5f32; 10];
        let mut boost = flat.clone();
        boost.set_preamp(-6.0);
        p.set(&boost);
        p.process(&mut wide, 10);
        assert!(wide[0] < 0.3 && wide[7] < 0.3);
        assert_eq!(&wide[8..], &[0.5, 0.5]);
    }
}

/// Identifiers shared by the Windows sound engine (`armorium-apo`) and the
/// code that installs it.
pub mod engine {
    /// CLSID of the Armorium APO, as written in the registry.
    pub const CLSID: &str = "{CA11D14F-DC0B-4F0F-ACA3-1B24ACDF252D}";
    /// [`CLSID`] as a number (for `GUID::from_u128`).
    pub const CLSID_U128: u128 = 0xCA11D14F_DC0B_4F0F_ACA3_1B24ACDF252D;
    /// Property set of the endpoint's effect properties where the installer
    /// stores the path of the settings file the APO reads.
    pub const CONFIG_FMTID: &str = "{AC965BB3-F68A-4AA6-9937-38E95D399709}";
    /// [`CONFIG_FMTID`] as a number.
    pub const CONFIG_FMTID_U128: u128 = 0xAC965BB3_F68A_4AA6_9937_38E95D399709;
    /// Property id of the settings path inside [`CONFIG_FMTID`].
    pub const CONFIG_PID: u32 = 1;
    /// Name of the engine DLL.
    pub const DLL_NAME: &str = "armorium_apo.dll";
    /// Name the engine reports to Windows.
    pub const FRIENDLY_NAME: &str = "Armorium Equalizer";
    /// File name of a device's settings in the engine folder
    /// (`%ProgramData%\Armorium\eq`).
    pub fn settings_file(device_id: &str) -> String {
        format!("{device_id}.txt")
    }

    /// CLSID of the microphone engine (same DLL, second class): it runs
    /// the voice chain of `armorium-voice` on a capture endpoint.
    pub const VOICE_CLSID: &str = "{559A705E-F506-4EA4-A189-118C9D335A72}";
    /// [`VOICE_CLSID`] as a number.
    pub const VOICE_CLSID_U128: u128 = 0x559A705E_F506_4EA4_A189_118C9D335A72;
    /// Name the microphone engine reports to Windows.
    pub const VOICE_FRIENDLY_NAME: &str = "Armorium Microphone";
    /// File name of a device's microphone settings in the engine folder.
    pub fn voice_settings_file(device_id: &str) -> String {
        format!("{device_id}-mic.txt")
    }
}
