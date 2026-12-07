//! Level, mute and the live peak of an audio endpoint (Windows Core Audio):
//! the microphone's sensitivity and mute switch, and the output volume.
//!
//! Endpoints are named by the same id as everywhere else in this crate
//! (`{c0fbc82e-…}`); Windows' own device id adds the flow in front of it.

use std::io;

use windows::core::{Interface, HSTRING};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::{
    eCapture, eConsole, IAudioClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_SHAREMODE_SHARED,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
};

use crate::win_err as err;

/// Windows' device id of endpoint `id`: `{0.0.0.00000000}.` for outputs,
/// `{0.0.1.00000000}.` for inputs.
fn device_id(id: &str) -> io::Result<String> {
    let capture = crate::windows::is_capture(id)?;
    let flow = if capture { 1 } else { 0 };
    Ok(format!(
        "{{0.0.{flow}.00000000}}.{}",
        id.to_ascii_lowercase()
    ))
}

fn device(id: &str) -> io::Result<IMMDevice> {
    let full = device_id(id)?;
    // SAFETY: plain COM calls; the result of CoInitializeEx is ignored on
    // purpose (the thread may already be in another apartment, which
    // works just as well for these calls).
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(err)?;
        en.GetDevice(&HSTRING::from(full)).map_err(err)
    }
}

fn activate<T: Interface>(id: &str) -> io::Result<T> {
    let dev = device(id)?;
    // SAFETY: `dev` is a live endpoint.
    unsafe { dev.Activate::<T>(CLSCTX_ALL, None).map_err(err) }
}

/// Level (0.0..=1.0, as Windows' slider shows it) and mute of `id`.
///
/// # Errors
///
/// The COM error when the endpoint cannot be found or read.
pub fn get(id: &str) -> io::Result<(f32, bool)> {
    let v: IAudioEndpointVolume = activate(id)?;
    // SAFETY: `v` is a live interface.
    unsafe {
        let level = v.GetMasterVolumeLevelScalar().map_err(err)?;
        let mute = v.GetMute().map_err(err)?.as_bool();
        Ok((level, mute))
    }
}

/// Sets the level of `id` (clamped to 0.0..=1.0).
///
/// # Errors
///
/// The COM error when the endpoint cannot be found or changed.
pub fn set_level(id: &str, level: f32) -> io::Result<()> {
    let v: IAudioEndpointVolume = activate(id)?;
    // SAFETY: `v` is a live interface; no event context.
    unsafe {
        v.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null())
            .map_err(err)
    }
}

/// Mutes or unmutes `id`.
///
/// # Errors
///
/// The COM error when the endpoint cannot be found or changed.
pub fn set_mute(id: &str, mute: bool) -> io::Result<()> {
    let v: IAudioEndpointVolume = activate(id)?;
    // SAFETY: `v` is a live interface; no event context.
    unsafe { v.SetMute(mute, std::ptr::null()).map_err(err) }
}

/// The id of Windows' default microphone, in this crate's form.
pub fn default_input() -> Option<String> {
    // SAFETY: plain COM calls; the id string is freed here.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = en.GetDefaultAudioEndpoint(eCapture, eConsole).ok()?;
        let p = dev.GetId().ok()?;
        let full = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        full?.rsplit_once('.').map(|(_, id)| id.to_string())
    }
}

/// Listens to an input so its peak can be shown while no other program
/// records from it (Windows only measures endpoints that are in use).
/// Dropping it stops listening.
pub struct Meter {
    client: IAudioClient,
    meter: IAudioMeterInformation,
}

impl Meter {
    /// Starts listening to endpoint `id`.
    ///
    /// # Errors
    ///
    /// The COM error when the endpoint cannot be found or opened (for example
    /// another program holds it in exclusive mode).
    pub fn start(id: &str) -> io::Result<Self> {
        let dev = device(id)?;
        // SAFETY: COM calls on live interfaces; the mix format is freed
        // after Initialize copied it.
        unsafe {
            let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).map_err(err)?;
            let format = client.GetMixFormat().map_err(err)?;
            // 0.2 s shared-mode buffer; nobody reads it, the engine just
            // drops what overflows. Only the meter matters.
            let r = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 2_000_000, 0, format, None);
            CoTaskMemFree(Some(format as *const _));
            r.map_err(err)?;
            client.Start().map_err(err)?;
            let meter: IAudioMeterInformation = dev.Activate(CLSCTX_ALL, None).map_err(err)?;
            Ok(Self { client, meter })
        }
    }

    /// Peak since the last call, 0.0..=1.0.
    pub fn peak(&self) -> f32 {
        // SAFETY: `meter` is a live interface.
        unsafe { self.meter.GetPeakValue().unwrap_or(0.0) }
    }
}

impl Drop for Meter {
    fn drop(&mut self) {
        // SAFETY: `client` is a live, started client.
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

/// Per-channel peak meter of an output. Windows measures an output while
/// anything plays on it (no stream of our own needed); silent, it reads 0.
pub struct OutputMeter {
    meter: IAudioMeterInformation,
    peaks: Vec<f32>,
}

impl OutputMeter {
    /// Opens the meter of output `id`.
    ///
    /// # Errors
    ///
    /// The COM error when the endpoint cannot be found or has no meter.
    pub fn open(id: &str) -> io::Result<Self> {
        let dev = device(id)?;
        // SAFETY: COM calls on a live device.
        unsafe {
            let meter: IAudioMeterInformation = dev.Activate(CLSCTX_ALL, None).map_err(err)?;
            let n = meter.GetMeteringChannelCount().map_err(err)? as usize;
            Ok(Self {
                meter,
                peaks: vec![0.0; n],
            })
        }
    }

    /// Peak of each channel since the last call, 0.0..=1.0, in the
    /// output's channel order.
    pub fn channels(&mut self) -> &[f32] {
        // SAFETY: `meter` is a live interface; the slice has one value per
        // metered channel.
        if unsafe { self.meter.GetChannelsPeakValues(&mut self.peaks) }.is_err() {
            self.peaks.fill(0.0);
        }
        &self.peaks
    }
}
