//! An output's sample rate and bit depth: what Windows' Sound panel calls
//! "Default Format" (Properties → Advanced).
//!
//! The list offers what the device accepts in exclusive mode
//! (`IsFormatSupported`), with the channels it has now. An output whose
//! "Allow applications to take exclusive control" is unticked refuses that
//! question for every format; its formats are asked of the device's
//! streaming pin instead (`IKsFormatSupport`). Setting a format
//! goes through the same COM object the Sound panel uses
//! (`CPolicyConfigClient` / `IPolicyConfig::SetDeviceFormat`, part of
//! Windows but not documented); "reset" gives the driver's default back.
//! Programs playing at that moment reopen their stream.

use std::io;

use windows::core::{Interface, BOOL, GUID, HRESULT, HSTRING, PCWSTR};
use windows::Win32::Media::Audio::{
    Connector, ConnectorType, IAudioClient, IConnector, IDeviceTopology, IMMDevice,
    IMMDeviceEnumerator, IPart, MMDeviceEnumerator, AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED,
    AUDCLNT_SHAREMODE_EXCLUSIVE, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
};

use crate::OutFormat;

use crate::win_err as err;

/// `CPolicyConfigClient`.
const POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const SUBTYPE_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
const SUBTYPE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
/// `WAVE_FORMAT_EXTENSIBLE`.
const EXTENSIBLE: u16 = 0xFFFE;

/// The start of Windows' `IPolicyConfig` (Windows 7 and later); only the
/// first methods are declared, the rest of the table isn't called.
#[windows::core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: windows::core::IUnknown {
    unsafe fn GetMixFormat(&self, id: PCWSTR, format: *mut *mut WAVEFORMATEX) -> HRESULT;
    unsafe fn GetDeviceFormat(
        &self,
        id: PCWSTR,
        default: i32,
        format: *mut *mut WAVEFORMATEX,
    ) -> HRESULT;
    unsafe fn ResetDeviceFormat(&self, id: PCWSTR) -> HRESULT;
    unsafe fn SetDeviceFormat(
        &self,
        id: PCWSTR,
        endpoint: *const WAVEFORMATEX,
        mix: *const WAVEFORMATEX,
    ) -> HRESULT;
}

/// `IKsFormatSupport` of a device's streaming pin (devicetopology.h); the
/// format is a `KSDATAFORMAT` with what follows it ([`KsWave`]).
#[windows::core::interface("3cb4a69d-bb6f-4d2b-95b7-452d2c155db5")]
unsafe trait IKsFormatSupport: windows::core::IUnknown {
    unsafe fn IsFormatSupported(
        &self,
        format: *const KsWave,
        size: u32,
        supported: *mut BOOL,
    ) -> HRESULT;
}

/// `KSDATAFORMAT_WAVEFORMATEX` with the extensible part: a wave format as
/// kernel streaming takes it.
#[repr(C)]
struct KsWave {
    format_size: u32,
    flags: u32,
    sample_size: u32,
    reserved: u32,
    major: GUID,
    sub: GUID,
    specifier: GUID,
    wave: WAVEFORMATEXTENSIBLE,
}

/// `KSDATAFORMAT_TYPE_AUDIO`.
const KS_AUDIO: GUID = GUID::from_u128(0x73647561_0000_0010_8000_00aa00389b71);
/// `KSDATAFORMAT_SPECIFIER_WAVEFORMATEX`.
const KS_WAVEFORMATEX: GUID = GUID::from_u128(0x05589f81_c356_11ce_bf01_00aa0055595a);
/// Parts to walk at most from the output's jack to its streaming pin.
const WALK: u32 = 32;

/// Asks an output which formats it takes.
enum Probe {
    /// Core Audio's exclusive-mode check.
    Exclusive(IAudioClient),
    /// The device's streaming pin, when exclusive mode is switched off.
    Pin(IKsFormatSupport),
}

impl Probe {
    /// # Safety
    /// COM is set up on this thread.
    unsafe fn open(dev: &IMMDevice) -> io::Result<Self> {
        // SAFETY: (caller) COM calls on live interfaces.
        unsafe {
            let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).map_err(err)?;
            let any = wave(48_000, 16, 16, 2, 3, false);
            let hr = client.IsFormatSupported(
                AUDCLNT_SHAREMODE_EXCLUSIVE,
                &any as *const _ as *const WAVEFORMATEX,
                None,
            );
            if hr != AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED {
                return Ok(Self::Exclusive(client));
            }
            let topology: IDeviceTopology = dev.Activate(CLSCTX_ALL, None).map_err(err)?;
            let jack = topology
                .GetConnector(0)
                .and_then(|c| c.GetConnectedTo())
                .and_then(|c| c.cast::<IPart>())
                .map_err(err)?;
            let mut left = WALK;
            streaming_pin(&jack, &mut left)
                .map(Self::Pin)
                .ok_or_else(|| io::Error::other("exclusive mode is off and the pin wasn't found"))
        }
    }

    /// Whether the output takes `w`.
    fn takes(&self, w: &WAVEFORMATEXTENSIBLE) -> bool {
        match self {
            // SAFETY: a live interface; the format outlives the call.
            Self::Exclusive(client) => unsafe {
                client
                    .IsFormatSupported(
                        AUDCLNT_SHAREMODE_EXCLUSIVE,
                        w as *const _ as *const WAVEFORMATEX,
                        None,
                    )
                    .is_ok()
            },
            Self::Pin(pin) => {
                let ks = KsWave {
                    format_size: size_of::<KsWave>() as u32,
                    flags: 0,
                    sample_size: u32::from(w.Format.nBlockAlign),
                    reserved: 0,
                    major: KS_AUDIO,
                    sub: w.SubFormat,
                    specifier: KS_WAVEFORMATEX,
                    wave: *w,
                };
                let mut yes = BOOL(0);
                // SAFETY: a live interface; the format and the answer
                // outlive the call.
                let hr = unsafe { pin.IsFormatSupported(&ks, ks.format_size, &mut yes) };
                hr.is_ok() && yes.as_bool()
            }
        }
    }
}

/// The streaming pin sound enters the device by, looked for upstream of
/// `part` (through at most `left` parts).
///
/// # Safety
/// COM is set up on this thread.
unsafe fn streaming_pin(part: &IPart, left: &mut u32) -> Option<IKsFormatSupport> {
    if *left == 0 {
        return None;
    }
    *left -= 1;
    // SAFETY: (caller) COM calls on live interfaces; the out pointer is a
    // local.
    unsafe {
        let connector = (part.GetPartType().ok()? == Connector)
            .then(|| part.cast::<IConnector>().ok())
            .flatten();
        if let Some(c) = &connector {
            if c.GetType().ok()? == ConnectorType::Software_IO {
                let mut raw = std::ptr::null_mut();
                part.Activate(CLSCTX_ALL.0, &IKsFormatSupport::IID, Some(&mut raw))
                    .ok()?;
                return (!raw.is_null()).then(|| IKsFormatSupport::from_raw(raw));
            }
        }
        let incoming = part.EnumPartsIncoming().ok();
        let count = incoming
            .as_ref()
            .and_then(|l| l.GetCount().ok())
            .unwrap_or(0);
        for i in 0..count {
            let found = incoming
                .as_ref()
                .and_then(|l| l.GetPart(i).ok())
                .and_then(|p| streaming_pin(&p, left));
            if found.is_some() {
                return found;
            }
        }
        // A connector at the edge of one of the driver's filters: the pin
        // is in the filter before it.
        if count == 0 {
            let before = connector?.GetConnectedTo().ok()?.cast::<IPart>().ok()?;
            return streaming_pin(&before, left);
        }
        None
    }
}

/// Core Audio's id of output `id` (`{57e97a6b-…}`).
fn full_id(id: &str) -> HSTRING {
    HSTRING::from(format!("{{0.0.0.00000000}}.{id}"))
}

fn com() {
    // SAFETY: sets up COM for this thread; repeated calls are harmless.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

fn policy() -> io::Result<IPolicyConfig> {
    // SAFETY: creating a system COM object.
    unsafe { CoCreateInstance(&POLICY_CONFIG, None, CLSCTX_ALL).map_err(err) }
}

/// A PCM (or 32-bit float for the mix) WAVEFORMATEXTENSIBLE.
fn wave(
    rate: u32,
    bits: u16,
    container: u16,
    channels: u16,
    mask: u32,
    float: bool,
) -> WAVEFORMATEXTENSIBLE {
    let block = channels * container / 8;
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: EXTENSIBLE,
            nChannels: channels,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * u32::from(block),
            nBlockAlign: block,
            wBitsPerSample: container,
            cbSize: 22,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 {
            wValidBitsPerSample: bits,
        },
        dwChannelMask: mask,
        SubFormat: if float { SUBTYPE_FLOAT } else { SUBTYPE_PCM },
    }
}

/// Channels and channel mask of a format Windows handed out (freed here).
///
/// # Safety
/// `p` is a format from Core Audio, or null.
unsafe fn take(p: *mut WAVEFORMATEX) -> Option<(OutFormat, u16, u32)> {
    if p.is_null() {
        return None;
    }
    // SAFETY: (caller) a valid format; packed → read unaligned.
    let f: WAVEFORMATEX = unsafe { std::ptr::read_unaligned(p) };
    let (bits, mask) = if f.wFormatTag == EXTENSIBLE && f.cbSize >= 22 {
        // SAFETY: cbSize says the extensible part is there.
        let x: WAVEFORMATEXTENSIBLE =
            unsafe { std::ptr::read_unaligned(p as *const WAVEFORMATEXTENSIBLE) };
        // SAFETY: every member of the union is a u16.
        let valid = unsafe { x.Samples.wValidBitsPerSample };
        (
            if valid == 0 { f.wBitsPerSample } else { valid },
            x.dwChannelMask,
        )
    } else {
        (f.wBitsPerSample, 0)
    };
    // SAFETY: Core Audio allocated it with CoTaskMemAlloc.
    unsafe { CoTaskMemFree(Some(p as *const _)) };
    Some((
        OutFormat {
            rate: f.nSamplesPerSec,
            bits,
        },
        f.nChannels.max(1),
        mask,
    ))
}

/// The output's format now, with its channels and channel mask.
fn device_format(id: &str) -> io::Result<(OutFormat, u16, u32)> {
    com();
    let pc = policy()?;
    let wid = full_id(id);
    let mut p = std::ptr::null_mut();
    // SAFETY: a live object, a valid string and an out pointer.
    unsafe {
        pc.GetDeviceFormat(PCWSTR(wid.as_ptr()), 0, &mut p)
            .ok()
            .map_err(err)?;
        take(p).ok_or_else(|| io::Error::other("no device format"))
    }
}

/// The output's sample rate and bit depth now.
///
/// # Errors
///
/// The COM error when the endpoint or its format cannot be read.
pub fn current(id: &str) -> io::Result<OutFormat> {
    device_format(id).map(|(f, _, _)| f)
}

/// The formats the output accepts, lowest first.
///
/// # Errors
///
/// The COM error when the endpoint cannot be opened or its format read.
pub fn supported(id: &str) -> io::Result<Vec<OutFormat>> {
    let (_, channels, mask) = device_format(id)?;
    // SAFETY: COM calls on live interfaces; the formats outlive the calls.
    unsafe {
        let en: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(err)?;
        let dev = en.GetDevice(&full_id(id)).map_err(err)?;
        let probe = Probe::open(&dev)?;
        let mut out = Vec::new();
        for &bits in &crate::OUT_BITS {
            for &rate in &crate::OUT_RATES {
                // 24 bit may come packed (3 bytes) or in 4.
                let fits = crate::containers(bits)
                    .iter()
                    .any(|&c| probe.takes(&wave(rate, bits, c, channels, mask, false)));
                if fits {
                    out.push(OutFormat { rate, bits });
                }
            }
        }
        Ok(out)
    }
}

/// Makes `format` the output's format (like the Sound panel does).
///
/// # Errors
///
/// An error when the output does not accept `format`, the COM error when
/// Windows refuses the change, and an error when Windows keeps another
/// format afterwards.
pub fn set(id: &str, format: OutFormat) -> io::Result<()> {
    let (_, channels, mask) = device_format(id)?;
    let pc = policy()?;
    let wid = full_id(id);
    // SAFETY: COM calls on live interfaces; the formats outlive the calls.
    unsafe {
        let en: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(err)?;
        let dev = en.GetDevice(&wid).map_err(err)?;
        let probe = Probe::open(&dev)?;
        // The container the device takes for this depth.
        let container = crate::containers(format.bits)
            .into_iter()
            .find(|&c| probe.takes(&wave(format.rate, format.bits, c, channels, mask, false)))
            .ok_or_else(|| io::Error::other(format!("{} is not supported", format.label())))?;
        let endpoint = wave(format.rate, format.bits, container, channels, mask, false);
        // The shared-mode mix stays 32-bit float, at the new rate.
        let mix = wave(format.rate, 32, 32, channels, mask, true);
        pc.SetDeviceFormat(
            PCWSTR(wid.as_ptr()),
            &endpoint as *const _ as *const WAVEFORMATEX,
            &mix as *const _ as *const WAVEFORMATEX,
        )
        .ok()
        .map_err(err)?;
    }
    match current(id) {
        Ok(now) if now == format => Ok(()),
        Ok(now) => Err(io::Error::other(format!(
            "Windows kept {} instead of {}",
            now.label(),
            format.label()
        ))),
        Err(e) => Err(e),
    }
}

/// Gives the output the driver's default format back.
///
/// # Errors
///
/// The COM error when Windows refuses the change.
pub fn reset(id: &str) -> io::Result<()> {
    com();
    let pc = policy()?;
    let wid = full_id(id);
    // SAFETY: a live object and a valid string.
    unsafe { pc.ResetDeviceFormat(PCWSTR(wid.as_ptr())).ok().map_err(err) }
}
