//! What the PC plays, as samples: WASAPI loopback capture of the default
//! output (what you hear). Used by the lighting that follows the music.
//!
//! Loopback only delivers packets while something plays; [`Loopback::read`]
//! returns nothing in between.

use std::io;

use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
};

fn err(e: windows::core::Error) -> io::Error {
    io::Error::other(e.to_string())
}

/// Sample encoding of the mix format.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Encoding {
    F32,
    I16,
    I24,
    I32,
}

/// A running loopback capture. Dropping it stops capturing.
pub struct Loopback {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    channels: usize,
    rate: u32,
    encoding: Encoding,
    buf: Vec<f32>,
}

impl Loopback {
    /// Starts capturing the default output.
    pub fn start() -> io::Result<Self> {
        // SAFETY: COM calls on live interfaces; the mix format is read
        // (unaligned: the struct is packed) before it is freed.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let en: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(err)?;
            let dev = en.GetDefaultAudioEndpoint(eRender, eConsole).map_err(err)?;
            let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).map_err(err)?;
            let format = client.GetMixFormat().map_err(err)?;
            let f: WAVEFORMATEX = std::ptr::read_unaligned(format);
            let (tag, bits) = (f.wFormatTag, f.wBitsPerSample);
            // WAVE_FORMAT_EXTENSIBLE: the real type is in SubFormat, whose
            // first field is the plain format tag (3 float, 1 PCM).
            let kind = if tag == 0xFFFE {
                let x: WAVEFORMATEXTENSIBLE =
                    std::ptr::read_unaligned(format as *const WAVEFORMATEXTENSIBLE);
                let sub = x.SubFormat;
                sub.data1 as u16
            } else {
                tag
            };
            let encoding = match (kind, bits) {
                (3, 32) => Some(Encoding::F32),
                (1, 16) => Some(Encoding::I16),
                (1, 24) => Some(Encoding::I24),
                (1, 32) => Some(Encoding::I32),
                _ => None,
            };
            // 0.2 s shared-mode buffer, read every ~10 ms.
            let r = client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                2_000_000,
                0,
                format,
                None,
            );
            CoTaskMemFree(Some(format as *const _));
            r.map_err(err)?;
            let encoding = encoding
                .ok_or_else(|| io::Error::other(format!("unsupported mix format {kind}/{bits}")))?;
            let capture: IAudioCaptureClient = client.GetService().map_err(err)?;
            client.Start().map_err(err)?;
            Ok(Self {
                client,
                capture,
                channels: usize::from(f.nChannels).max(1),
                rate: f.nSamplesPerSec,
                encoding,
                buf: Vec::new(),
            })
        }
    }

    /// Channels of the samples [`read`](Self::read) gives.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Sample rate in Hz.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Everything captured since the last call, interleaved `f32`
    /// (empty while nothing plays).
    pub fn read(&mut self) -> io::Result<&[f32]> {
        self.buf.clear();
        let width = match self.encoding {
            Encoding::I16 => 2,
            Encoding::I24 => 3,
            Encoding::F32 | Encoding::I32 => 4,
        };
        // SAFETY: GetBuffer hands out `frames * channels` samples of the mix
        // format, valid until ReleaseBuffer.
        unsafe {
            while self.capture.GetNextPacketSize().map_err(err)? > 0 {
                let mut data: *mut u8 = std::ptr::null_mut();
                let (mut frames, mut flags) = (0u32, 0u32);
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                    .map_err(err)?;
                let n = frames as usize * self.channels;
                if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                    self.buf.extend(std::iter::repeat_n(0.0, n));
                } else {
                    let bytes = std::slice::from_raw_parts(data, n * width);
                    let enc = self.encoding;
                    self.buf
                        .extend(bytes.chunks_exact(width).map(|b| match enc {
                            Encoding::F32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                            Encoding::I16 => f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0,
                            Encoding::I24 => {
                                i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32 / 2_147_483_648.0
                            }
                            Encoding::I32 => {
                                i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32
                                    / 2_147_483_648.0
                            }
                        }));
                }
                self.capture.ReleaseBuffer(frames).map_err(err)?;
            }
        }
        Ok(&self.buf)
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        // SAFETY: `client` is a live, started client.
        unsafe {
            let _ = self.client.Stop();
        }
    }
}
