//! Hearing your own voice in the headset ("sidetone", Armoury's
//! "microphone monitoring"): the microphone is captured and played on the
//! output right away, with a level of its own.
//!
//! Both streams are WASAPI shared mode. The microphone is opened in the
//! output's mix format and Windows converts rate and channels
//! (`AUTOCONVERTPCM`), so samples are only copied and scaled. The capture
//! side is event-driven (10 ms packets); the output keeps at most ~30 ms
//! queued, older audio is dropped instead of letting the delay grow.
//!
//! What you hear went through the microphone's effects (Armorium's voice
//! chain, if installed: +20 ms with noise suppression). A muted
//! microphone is silent here too. If a device disappears, the monitor
//! tries again every 2 s until it is stopped.

use std::io;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    IAudioCaptureClient, IAudioClient, IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

use crate::win_err as err;

/// A running monitor. Dropping it stops it.
pub struct Monitor {
    stop: Arc<AtomicBool>,
    gain: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl Monitor {
    /// Plays microphone `input` on output `output` (endpoint ids as in the
    /// registry, `{c0fbc82e-…}`) at `level` 0..1 (see [`crate::monitor_gain`]).
    /// Fails if the first try to open both doesn't work.
    ///
    /// # Errors
    ///
    /// The COM error when the microphone or the output cannot be opened on
    /// the first try. Later failures are retried inside the playback thread.
    pub fn start(input: &str, output: &str, level: f32) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let gain = Arc::new(AtomicU32::new(crate::monitor_gain(level).to_bits()));
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("armorium-monitor".into())
            .spawn({
                let (input, output) = (input.to_string(), output.to_string());
                let (stop, gain) = (stop.clone(), gain.clone());
                move || run(&input, &output, &stop, &gain, tx)
            })?;
        match rx.recv() {
            Ok(Ok(())) => Ok(Self {
                stop,
                gain,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                stop.store(true, Ordering::Relaxed);
                let _ = thread.join();
                Err(e)
            }
            Err(_) => Err(io::Error::other("monitor thread ended")),
        }
    }

    /// Changes the level (0..1) while running.
    pub fn set_level(&self, level: f32) {
        self.gain
            .store(crate::monitor_gain(level).to_bits(), Ordering::Relaxed);
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The thread: opens both streams, copies until stopped, reopens after
/// errors. The first open's result goes to `first`.
fn run(
    input: &str,
    output: &str,
    stop: &AtomicBool,
    gain: &AtomicU32,
    first: mpsc::Sender<io::Result<()>>,
) {
    // SAFETY: COM is set up for this thread only.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut first = Some(first);
    while !stop.load(Ordering::Relaxed) {
        let r = Streams::open(input, output);
        let ok = r.is_ok();
        match r {
            Ok(mut s) => {
                if let Some(tx) = first.take() {
                    let _ = tx.send(Ok(()));
                }
                // Returns on an error (device gone) or when stopped.
                let _ = s.pump(stop, gain);
            }
            Err(e) => {
                if let Some(tx) = first.take() {
                    let _ = tx.send(Err(e));
                    return;
                }
            }
        }
        // Wait 2 s before the next try, checking the stop flag.
        for _ in 0..if ok { 4 } else { 20 } {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Both open streams.
struct Streams {
    capture_client: IAudioClient,
    capture: IAudioCaptureClient,
    render_client: IAudioClient,
    render: IAudioRenderClient,
    event: HANDLE,
    channels: usize,
    /// Frames the output may hold before new audio is dropped.
    max_queued: u32,
    buffer_frames: u32,
    buf: Vec<f32>,
}

impl Streams {
    fn open(input: &str, output: &str) -> io::Result<Self> {
        // SAFETY: COM calls on live interfaces; the mix format stays alive
        // (and is read unaligned: the struct is packed) until freed below.
        unsafe {
            let en: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(err)?;
            let out = en
                .GetDevice(&HSTRING::from(format!("{{0.0.0.00000000}}.{output}")))
                .map_err(err)?;
            let mic = en
                .GetDevice(&HSTRING::from(format!("{{0.0.1.00000000}}.{input}")))
                .map_err(err)?;
            let render_client: IAudioClient = out.Activate(CLSCTX_ALL, None).map_err(err)?;
            let capture_client: IAudioClient = mic.Activate(CLSCTX_ALL, None).map_err(err)?;

            let format = render_client.GetMixFormat().map_err(err)?;
            let f: WAVEFORMATEX = std::ptr::read_unaligned(format);
            let float = f.wBitsPerSample == 32
                && (f.wFormatTag == 3
                    || (f.wFormatTag == 0xFFFE && {
                        let x: WAVEFORMATEXTENSIBLE =
                            std::ptr::read_unaligned(format as *const WAVEFORMATEXTENSIBLE);
                        let sub = x.SubFormat;
                        sub.data1 == 3
                    }));
            let opened = (|| -> io::Result<()> {
                if !float {
                    return Err(io::Error::other("the output's mix format is not float"));
                }
                // Output: 40 ms buffer, filled when the microphone delivers.
                render_client
                    .Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 400_000, 0, format, None)
                    .map_err(err)?;
                // Microphone: in the output's format, 10 ms packets.
                capture_client
                    .Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                        100_000,
                        0,
                        format,
                        None,
                    )
                    .map_err(err)
            })();
            CoTaskMemFree(Some(format as *const _));
            opened?;

            let event = CreateEventW(None, false, false, None).map_err(err)?;
            let streams = (|| -> io::Result<Self> {
                capture_client.SetEventHandle(event).map_err(err)?;
                let capture: IAudioCaptureClient = capture_client.GetService().map_err(err)?;
                let render: IAudioRenderClient = render_client.GetService().map_err(err)?;
                let buffer_frames = render_client.GetBufferSize().map_err(err)?;
                let channels = usize::from(f.nChannels).max(1);
                let rate = f.nSamplesPerSec;
                Ok(Self {
                    capture_client: capture_client.clone(),
                    capture,
                    render_client: render_client.clone(),
                    render,
                    event,
                    channels,
                    max_queued: (rate * 30 / 1000).min(buffer_frames),
                    buffer_frames,
                    buf: Vec::new(),
                })
            })();
            if streams.is_err() {
                let _ = CloseHandle(event);
            }
            let s = streams?;
            // 10 ms of silence first, so the output doesn't starve at once.
            s.write_silence((f.nSamplesPerSec / 100).min(s.buffer_frames))?;
            s.render_client.Start().map_err(err)?;
            s.capture_client.Start().map_err(err)?;
            Ok(s)
        }
    }

    fn write_silence(&self, frames: u32) -> io::Result<()> {
        // SAFETY: the buffer holds `frames` frames until ReleaseBuffer;
        // the SILENT flag makes Windows ignore its contents.
        unsafe {
            self.render.GetBuffer(frames).map_err(err)?;
            self.render
                .ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)
                .map_err(err)
        }
    }

    /// Copies microphone packets to the output until stopped or an error.
    fn pump(&mut self, stop: &AtomicBool, gain: &AtomicU32) -> io::Result<()> {
        while !stop.load(Ordering::Relaxed) {
            // SAFETY: a live event handle.
            let woke = unsafe { WaitForSingleObject(self.event, 200) };
            if woke != WAIT_OBJECT_0 {
                continue;
            }
            self.read()?;
            if self.buf.is_empty() {
                continue;
            }
            let g = f32::from_bits(gain.load(Ordering::Relaxed));
            // SAFETY: COM calls on live clients; GetBuffer hands out
            // `frames * channels` f32 samples until ReleaseBuffer.
            unsafe {
                let queued = self.render_client.GetCurrentPadding().map_err(err)?;
                let room = self.max_queued.saturating_sub(queued);
                let have = (self.buf.len() / self.channels) as u32;
                // Too much queued: drop the oldest of the new audio.
                let frames = have.min(room);
                if frames == 0 {
                    continue;
                }
                let skip = (have - frames) as usize * self.channels;
                let data = self.render.GetBuffer(frames).map_err(err)? as *mut f32;
                let out = std::slice::from_raw_parts_mut(data, frames as usize * self.channels);
                crate::monitor_mix(&self.buf[skip..], out, g);
                self.render.ReleaseBuffer(frames, 0).map_err(err)?;
            }
        }
        Ok(())
    }

    /// Everything the microphone delivered, interleaved f32 in the
    /// output's format (zeros while it is silent).
    fn read(&mut self) -> io::Result<()> {
        self.buf.clear();
        // SAFETY: GetBuffer hands out `frames * channels` f32 samples (the
        // stream was opened in a float format), valid until ReleaseBuffer.
        unsafe {
            while self.capture.GetNextPacketSize().map_err(err)? > 0 {
                let mut data: *mut u8 = std::ptr::null_mut();
                let (mut frames, mut flags) = (0u32, 0u32);
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                    .map_err(err)?;
                let n = frames as usize * self.channels;
                if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                    self.buf.resize(self.buf.len() + n, 0.0);
                } else {
                    let bytes = std::slice::from_raw_parts(data, n * 4);
                    self.buf.extend(
                        bytes
                            .chunks_exact(4)
                            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                    );
                }
                self.capture.ReleaseBuffer(frames).map_err(err)?;
            }
        }
        Ok(())
    }
}

impl Drop for Streams {
    fn drop(&mut self) {
        // SAFETY: live clients and our own event handle.
        unsafe {
            let _ = self.capture_client.Stop();
            let _ = self.render_client.Stop();
            let _ = CloseHandle(self.event);
        }
    }
}
