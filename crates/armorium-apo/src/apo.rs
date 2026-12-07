//! The COM side: class factory, the APO object and the DLL exports.
//!
//! Threads: Windows calls `Initialize`, `LockForProcess` and the format
//! queries from its own threads, and `APOProcess` from the real-time audio
//! thread. The audio thread only ever *tries* locks and never allocates,
//! waits or does I/O; a background thread per APO reads the settings file.

use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use armorium_eq::{engine, EqState, Processor, SoundProcessor, SoundState};
use armorium_voice::{VoiceProcessor, VoiceState};

use crate::trace::trace;
use windows::core::{implement, IUnknown, Interface, Ref, Result, BOOL, GUID, HRESULT};
use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_OUTOFMEMORY, E_POINTER, HANDLE,
    PROPERTYKEY, S_FALSE,
};
use windows::Win32::Media::Audio::Apo::{
    APOInitSystemEffects, APOInitSystemEffects2, IAudioMediaType, IAudioProcessingObject,
    IAudioProcessingObjectConfiguration, IAudioProcessingObjectConfiguration_Impl,
    IAudioProcessingObjectRT, IAudioProcessingObjectRT_Impl, IAudioProcessingObject_Impl,
    IAudioSystemEffects, IAudioSystemEffects2, IAudioSystemEffects2_Impl, IAudioSystemEffects_Impl,
    APOERR_FORMAT_NOT_SUPPORTED, APOERR_NUM_CONNECTIONS_INVALID, APO_CONNECTION_DESCRIPTOR,
    APO_CONNECTION_PROPERTY, APO_FLAG, APO_FLAG_BITSPERSAMPLE_MUST_MATCH,
    APO_FLAG_FRAMESPERSECOND_MUST_MATCH, APO_FLAG_INPLACE, APO_REG_PROPERTIES,
    UNCOMPRESSEDAUDIOFORMAT,
};
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{
    CoTaskMemAlloc, CoTaskMemFree, IClassFactory, IClassFactory_Impl,
};

/// CLSID of the equaliser APO (playback).
const CLSID: GUID = GUID::from_u128(engine::CLSID_U128);
/// CLSID of the microphone APO (capture).
const VOICE_CLSID: GUID = GUID::from_u128(engine::VOICE_CLSID_U128);
/// `APO_FLAG_SAMPLESPERFRAME_MUST_MATCH` (missing from the bindings).
const SAMPLES_PER_FRAME_MUST_MATCH: i32 = 2;
/// `BUFFER_SILENT` from `APO_BUFFER_FLAGS`.
const BUFFER_SILENT: i32 = 2;
/// How often the settings file is checked.
const POLL: Duration = Duration::from_millis(100);

// ---------------------------------------------------------------------------
// The two classes the DLL serves.
// ---------------------------------------------------------------------------

/// Which chain an APO runs.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// The equaliser, on a playback output.
    Eq,
    /// The voice chain, on a microphone.
    Voice,
}

impl Kind {
    fn clsid(self) -> GUID {
        match self {
            Kind::Eq => CLSID,
            Kind::Voice => VOICE_CLSID,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Kind::Eq => engine::FRIENDLY_NAME,
            Kind::Voice => engine::VOICE_FRIENDLY_NAME,
        }
    }

    /// Settings file used when the installer stored none.
    fn default_file(self) -> &'static str {
        match self {
            Kind::Eq => "default.txt",
            Kind::Voice => "default-mic.txt",
        }
    }

    /// Settings of this kind with everything off.
    fn off(self) -> Settings {
        match self {
            Kind::Eq => Settings::Eq(EqState::default(), Box::default()),
            Kind::Voice => Settings::Voice(VoiceState::default()),
        }
    }
}

/// Settings of either chain.
#[derive(Clone, Debug, PartialEq)]
enum Settings {
    /// Equaliser and the effects after it.
    Eq(EqState, Box<SoundState>),
    Voice(VoiceState),
}

/// A running chain.
enum Chain {
    Eq(Box<Processor>, Box<SoundProcessor>),
    Voice(Box<VoiceProcessor>),
}

impl Chain {
    fn new(kind: Kind, rate: f64) -> Self {
        match kind {
            Kind::Eq => Chain::Eq(
                Box::new(Processor::new(rate)),
                Box::new(SoundProcessor::new(rate)),
            ),
            Kind::Voice => Chain::Voice(Box::new(VoiceProcessor::new(rate))),
        }
    }

    /// Takes new settings; settings of the other kind are ignored.
    fn set(&mut self, s: &Settings) {
        match (self, s) {
            (Chain::Eq(p, fx), Settings::Eq(e, s)) => {
                p.set(e);
                fx.set(s);
            }
            (Chain::Voice(p), Settings::Voice(v)) => p.set(v),
            _ => {}
        }
    }

    fn reset(&mut self) {
        match self {
            Chain::Eq(p, fx) => {
                p.reset();
                fx.reset();
            }
            Chain::Voice(p) => p.reset(),
        }
    }

    fn process(&mut self, samples: &mut [f32], channels: usize) {
        match self {
            Chain::Eq(p, fx) => {
                p.process(samples, channels);
                fx.process(samples, channels);
            }
            Chain::Voice(p) => p.process(samples, channels),
        }
    }

    /// Delay in frames.
    fn latency(&self) -> usize {
        match self {
            Chain::Eq(..) => 0,
            Chain::Voice(p) => p.latency(),
        }
    }
}

// ---------------------------------------------------------------------------
// Settings shared between the file watcher and the audio thread.
// ---------------------------------------------------------------------------

/// Latest settings read from the file, with a counter so the audio thread
/// can tell whether they changed.
struct Shared {
    kind: Kind,
    stop: AtomicBool,
    latest: Mutex<(u64, Settings)>,
}

/// Reads the settings file; `None` when it is missing or damaged.
fn read_settings(kind: Kind, path: &Path) -> Option<Settings> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut lines = text.lines().map(str::trim);
    let line = lines.next()?;
    match kind {
        // The effects line is optional (older files have none).
        Kind::Eq => EqState::parse(line).map(|e| {
            let fx = lines.next().and_then(SoundState::parse).unwrap_or_default();
            Settings::Eq(e, Box::new(fx))
        }),
        Kind::Voice => VoiceState::parse(line).map(Settings::Voice),
    }
}

/// Watches `path` until `shared.stop` is set.
fn watch(path: &Path, shared: &Shared) {
    let mut seen: Option<SystemTime> = None;
    let mut first = true;
    while !shared.stop.load(Ordering::Relaxed) {
        let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if first || modified != seen {
            first = false;
            seen = modified;
            // A missing or broken file means "off", never a crash.
            let state = read_settings(shared.kind, path).unwrap_or_else(|| shared.kind.off());
            if let Ok(mut latest) = shared.latest.lock() {
                if latest.1 != state {
                    latest.0 += 1;
                    latest.1 = state;
                }
            }
        }
        std::thread::sleep(POLL);
    }
}

// ---------------------------------------------------------------------------
// The APO.
// ---------------------------------------------------------------------------

/// State used while processing.
struct Engine {
    channels: usize,
    rate: f64,
    chain: Option<Chain>,
    version: u64,
    /// The first block of this stream was traced.
    traced: bool,
}

/// The audio processing object.
#[implement(
    IAudioProcessingObject,
    IAudioProcessingObjectRT,
    IAudioProcessingObjectConfiguration,
    IAudioSystemEffects,
    IAudioSystemEffects2
)]
struct Apo {
    kind: Kind,
    engine: Mutex<Engine>,
    shared: Arc<Shared>,
    watching: AtomicBool,
}

impl Apo {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            engine: Mutex::new(Engine {
                channels: 0,
                rate: 0.0,
                chain: None,
                version: u64::MAX,
                traced: false,
            }),
            shared: Arc::new(Shared {
                kind,
                stop: AtomicBool::new(false),
                latest: Mutex::new((0, kind.off())),
            }),
            watching: AtomicBool::new(false),
        }
    }

    /// Starts the file watcher once.
    fn start_watching(&self, path: PathBuf) {
        if self.watching.swap(true, Ordering::SeqCst) {
            return;
        }
        let shared = self.shared.clone();
        let _ = std::thread::Builder::new()
            .name("armorium-settings-watch".into())
            .spawn(move || watch(&path, &shared));
    }
}

impl Drop for Apo {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

/// The settings path the installer stored in the effect properties, or the
/// default file in `%ProgramData%\Armorium\eq`.
fn settings_path(kind: Kind, init: Option<&APOInitSystemEffects>) -> PathBuf {
    let stored = init
        .and_then(|i| i.pAPOSystemEffectsProperties.as_ref())
        .and_then(|store| {
            let key = PROPERTYKEY {
                fmtid: GUID::from_u128(engine::CONFIG_FMTID_U128),
                pid: engine::CONFIG_PID,
            };
            // SAFETY: `store` is a live COM pointer owned by the caller of
            // Initialize; the PROPVARIANT and the string are freed here.
            unsafe {
                let value = store.GetValue(&key).ok()?;
                let text = PropVariantToStringAlloc(&value).ok()?;
                let path = text.to_string().ok();
                CoTaskMemFree(Some(text.0 as *const c_void));
                path
            }
        })
        .filter(|p| !p.is_empty());
    stored.map_or_else(
        || {
            let base = std::env::var_os("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into());
            PathBuf::from(base)
                .join("Armorium")
                .join("eq")
                .join(kind.default_file())
        },
        PathBuf::from,
    )
}

/// Reads the format of a media type; `None` unless it's 32-bit float.
fn float_format(t: &IAudioMediaType) -> Option<UNCOMPRESSEDAUDIOFORMAT> {
    let mut f = UNCOMPRESSEDAUDIOFORMAT::default();
    // SAFETY: `t` is a live COM pointer; `f` is a plain out parameter.
    unsafe { t.GetUncompressedAudioFormat(&mut f).ok()? };
    let ok = f.guidFormatType == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
        && f.dwBytesPerSampleContainer == 4
        && f.dwValidBitsPerSample == 32
        && f.dwSamplesPerFrame > 0
        && f.fFramesPerSecond > 0.0;
    ok.then_some(f)
}

/// Accepts a float format unchanged when it has the same channels and rate
/// as the other side (if the engine gave one): the APO works in place and
/// says so in its flags. Refuses everything else.
fn check_format(
    kind: Kind,
    what: &str,
    opposite: &Ref<'_, IAudioMediaType>,
    requested: &Ref<'_, IAudioMediaType>,
) -> Result<IAudioMediaType> {
    let t = requested.ok()?;
    let req = float_format(t);
    let opp = opposite.as_ref().map(float_format);
    let ok = match (&req, &opp) {
        (Some(r), Some(Some(o))) => {
            r.dwSamplesPerFrame == o.dwSamplesPerFrame && r.fFramesPerSecond == o.fFramesPerSecond
        }
        (Some(_), None) => true,
        // Not float, or the other side isn't: we can't run in place.
        _ => false,
    };
    trace!(
        "{kind:?} {what}: requested {} opposite {} -> {}",
        describe(req.as_ref()),
        opp.map_or_else(|| "none".to_owned(), |o| describe(o.as_ref())),
        if ok { "ok" } else { "refused" }
    );
    if ok {
        Ok(t.clone())
    } else {
        Err(APOERR_FORMAT_NOT_SUPPORTED.into())
    }
}

/// A short description of a format for the trace.
fn describe(f: Option<&UNCOMPRESSEDAUDIOFORMAT>) -> String {
    f.map_or_else(
        || "not float32".to_owned(),
        |f| format!("{}ch {}Hz", f.dwSamplesPerFrame, f.fFramesPerSecond),
    )
}

/// Copies `s` into a fixed UTF-16 field, cut to fit, zero-terminated.
fn wide(s: &str) -> [u16; 256] {
    let mut out = [0u16; 256];
    for (o, c) in out.iter_mut().take(255).zip(s.encode_utf16()) {
        *o = c;
    }
    out
}

impl IAudioProcessingObject_Impl for Apo_Impl {
    fn Reset(&self) -> Result<()> {
        if let Ok(mut e) = self.engine.lock() {
            if let Some(c) = e.chain.as_mut() {
                c.reset();
            }
        }
        Ok(())
    }

    fn GetLatency(&self) -> Result<i64> {
        // In 100-nanosecond units.
        let e = self
            .engine
            .lock()
            .map_err(|_| windows::core::Error::from(E_POINTER))?;
        Ok(match e.chain.as_ref() {
            Some(c) if e.rate > 0.0 => (c.latency() as f64 / e.rate * 1e7) as i64,
            _ => 0,
        })
    }

    fn GetRegistrationProperties(&self) -> Result<*mut APO_REG_PROPERTIES> {
        let props = APO_REG_PROPERTIES {
            clsid: self.kind.clsid(),
            Flags: APO_FLAG(
                APO_FLAG_INPLACE.0
                    | SAMPLES_PER_FRAME_MUST_MATCH
                    | APO_FLAG_FRAMESPERSECOND_MUST_MATCH.0
                    | APO_FLAG_BITSPERSAMPLE_MUST_MATCH.0,
            ),
            szFriendlyName: wide(self.kind.name()),
            szCopyrightInfo: wide("Armorium contributors, MIT licence"),
            u32MajorVersion: 1,
            u32MinorVersion: 0,
            u32MinInputConnections: 1,
            u32MaxInputConnections: 1,
            u32MinOutputConnections: 1,
            u32MaxOutputConnections: 1,
            u32MaxInstances: u32::MAX,
            u32NumAPOInterfaces: 1,
            iidAPOInterfaceList: [IAudioProcessingObject::IID],
        };
        // SAFETY: the caller frees the block with CoTaskMemFree; it is
        // written in full before being returned.
        unsafe {
            let p = CoTaskMemAlloc(std::mem::size_of::<APO_REG_PROPERTIES>())
                as *mut APO_REG_PROPERTIES;
            if p.is_null() {
                return Err(E_OUTOFMEMORY.into());
            }
            p.write(props);
            Ok(p)
        }
    }

    fn Initialize(&self, cbdatasize: u32, pbydata: *const u8) -> Result<()> {
        let size = cbdatasize as usize;
        // APOInitSystemEffects and APOInitSystemEffects2 start with the same
        // fields. APOInitSystemEffects3 (only sent to APOs that implement
        // IAudioSystemEffects3, which this one doesn't) is laid out
        // differently and is never read as one of them.
        let init = if !pbydata.is_null()
            && (size == std::mem::size_of::<APOInitSystemEffects>()
                || size == std::mem::size_of::<APOInitSystemEffects2>())
        {
            // SAFETY: Windows passes a structure of `cbdatasize` bytes that
            // lives for the duration of this call; the size says which one.
            Some(unsafe { &*(pbydata as *const APOInitSystemEffects) })
        } else {
            None
        };
        if size == std::mem::size_of::<APOInitSystemEffects2>() && !pbydata.is_null() {
            // SAFETY: as above.
            let v2 = unsafe { &*(pbydata as *const APOInitSystemEffects2) };
            trace!(
                "{:?} Initialize v2: mode {:?}, discovery only {}",
                self.kind,
                v2.AudioProcessingMode,
                v2.InitializeForDiscoveryOnly.as_bool()
            );
        } else {
            trace!("{:?} Initialize: {size} bytes", self.kind);
        }
        let path = settings_path(self.kind, init);
        trace!("{:?} settings {}", self.kind, path.display());
        self.start_watching(path);
        Ok(())
    }

    fn IsInputFormatSupported(
        &self,
        opposite: Ref<'_, IAudioMediaType>,
        requested: Ref<'_, IAudioMediaType>,
    ) -> Result<IAudioMediaType> {
        check_format(self.kind, "input", &opposite, &requested)
    }

    fn IsOutputFormatSupported(
        &self,
        opposite: Ref<'_, IAudioMediaType>,
        requested: Ref<'_, IAudioMediaType>,
    ) -> Result<IAudioMediaType> {
        check_format(self.kind, "output", &opposite, &requested)
    }

    fn GetInputChannelCount(&self) -> Result<u32> {
        let e = self
            .engine
            .lock()
            .map_err(|_| windows::core::Error::from(E_POINTER))?;
        Ok(e.channels as u32)
    }
}

impl IAudioProcessingObjectConfiguration_Impl for Apo_Impl {
    fn LockForProcess(
        &self,
        ninputs: u32,
        inputs: *const *const APO_CONNECTION_DESCRIPTOR,
        noutputs: u32,
        outputs: *const *const APO_CONNECTION_DESCRIPTOR,
    ) -> Result<()> {
        if ninputs != 1 || noutputs != 1 || inputs.is_null() {
            trace!(
                "{:?} LockForProcess: {ninputs} in, {noutputs} out",
                self.kind
            );
            return Err(APOERR_NUM_CONNECTIONS_INVALID.into());
        }
        // SAFETY: Windows passes `ninputs` valid descriptor pointers.
        let desc = unsafe { (*inputs).as_ref() }.ok_or(windows::core::Error::from(E_POINTER))?;
        let format = desc.pFormat.as_ref().and_then(float_format);
        // SAFETY: Windows passes `noutputs` valid descriptor pointers.
        let out = unsafe { outputs.as_ref().and_then(|o| o.as_ref()) }
            .and_then(|d| d.pFormat.as_ref().and_then(float_format));
        trace!(
            "{:?} LockForProcess: in {} out {}",
            self.kind,
            describe(format.as_ref()),
            describe(out.as_ref())
        );
        let format = format.ok_or(windows::core::Error::from(APOERR_FORMAT_NOT_SUPPORTED))?;
        if out.is_some_and(|o| o.dwSamplesPerFrame != format.dwSamplesPerFrame) {
            return Err(APOERR_FORMAT_NOT_SUPPORTED.into());
        }
        // The watcher normally starts in Initialize; make sure it runs.
        self.start_watching(settings_path(self.kind, None));
        let mut e = self
            .engine
            .lock()
            .map_err(|_| windows::core::Error::from(E_POINTER))?;
        e.channels = format.dwSamplesPerFrame as usize;
        e.rate = f64::from(format.fFramesPerSecond);
        e.chain = Some(Chain::new(self.kind, e.rate));
        e.version = u64::MAX; // load the latest settings on the first block
        e.traced = false;
        Ok(())
    }

    fn UnlockForProcess(&self) -> Result<()> {
        if let Ok(mut e) = self.engine.lock() {
            e.chain = None;
        }
        Ok(())
    }
}

impl IAudioProcessingObjectRT_Impl for Apo_Impl {
    fn APOProcess(
        &self,
        ninputs: u32,
        inputs: *const *const APO_CONNECTION_PROPERTY,
        noutputs: u32,
        outputs: *mut *mut APO_CONNECTION_PROPERTY,
    ) {
        if ninputs != 1 || noutputs != 1 || inputs.is_null() || outputs.is_null() {
            return;
        }
        // A panic must never cross into audiodg.exe.
        let _ = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: one input and one output connection, valid for this call.
            let (input, output) = unsafe {
                match ((*inputs).as_ref(), (*outputs).as_mut()) {
                    (Some(i), Some(o)) => (i, o),
                    _ => return,
                }
            };
            let frames = input.u32ValidFrameCount as usize;
            output.u32ValidFrameCount = input.u32ValidFrameCount;
            output.u32BufferFlags = input.u32BufferFlags;
            // Never wait on the audio thread: if the engine is busy being
            // reconfigured, this block passes through unchanged.
            let Ok(mut e) = self.engine.try_lock() else {
                return;
            };
            let channels = e.channels;
            if channels == 0 || frames == 0 || input.pBuffer == 0 {
                return;
            }
            if let Ok(latest) = self.shared.latest.try_lock() {
                if latest.0 != e.version {
                    e.version = latest.0;
                    if let Some(c) = e.chain.as_mut() {
                        c.set(&latest.1);
                    }
                }
            }
            if !e.traced {
                e.traced = true;
                trace!(
                    "{:?} first block: {frames} frames, {channels} ch, flags {}, in place {}",
                    self.kind,
                    input.u32BufferFlags.0,
                    output.pBuffer == input.pBuffer
                );
            }
            if input.u32BufferFlags.0 == BUFFER_SILENT {
                return;
            }
            // SAFETY: the input buffer holds `frames` frames of `channels`
            // 32-bit floats (format checked in LockForProcess).
            let samples = unsafe {
                std::slice::from_raw_parts_mut(input.pBuffer as *mut f32, frames * channels)
            };
            if let Some(c) = e.chain.as_mut() {
                c.process(samples, channels);
            }
            if output.pBuffer != 0 && output.pBuffer != input.pBuffer {
                // Not in place after all: copy to the output buffer.
                // SAFETY: the output buffer holds at least as many frames.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        input.pBuffer as *const f32,
                        output.pBuffer as *mut f32,
                        frames * channels,
                    );
                }
            }
        }));
    }

    fn CalcInputFrames(&self, outputframes: u32) -> u32 {
        outputframes
    }

    fn CalcOutputFrames(&self, inputframes: u32) -> u32 {
        inputframes
    }
}

impl IAudioSystemEffects_Impl for Apo_Impl {}

impl IAudioSystemEffects2_Impl for Apo_Impl {
    fn GetEffectsList(
        &self,
        effects: *mut *mut GUID,
        count: *mut u32,
        _event: HANDLE,
    ) -> Result<()> {
        trace!("{:?} GetEffectsList", self.kind);
        if effects.is_null() || count.is_null() {
            return Err(E_POINTER.into());
        }
        // No effects Windows needs to know about by name.
        // SAFETY: checked for null above.
        unsafe {
            *effects = std::ptr::null_mut();
            *count = 0;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Class factory and DLL exports.
// ---------------------------------------------------------------------------

#[implement(IClassFactory)]
struct Factory(Kind);

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<'_, IUnknown>,
        iid: *const GUID,
        object: *mut *mut c_void,
    ) -> Result<()> {
        if object.is_null() || iid.is_null() {
            trace!("{:?} CreateInstance: null pointer", self.0);
            return Err(E_POINTER.into());
        }
        // SAFETY: checked for null above.
        let wanted = unsafe {
            *object = std::ptr::null_mut();
            *iid
        };
        let apo: IUnknown = Apo::new(self.0).into();
        if let Some(outer) = outer.as_ref() {
            // The audio engine aggregates APOs: hand back the non-delegating
            // IUnknown of an aggregate around the APO.
            trace!("{:?} CreateInstance aggregated {wanted:?}", self.0);
            if wanted != IUnknown::IID {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            let inner = crate::aggregate::create(outer.as_raw(), &apo)?;
            // SAFETY: checked for null above.
            unsafe { *object = inner };
            return Ok(());
        }
        // SAFETY: `iid` and `object` are valid per the COM contract.
        let hr = unsafe { apo.query(iid, object) };
        trace!("{:?} CreateInstance {wanted:?} -> {hr:?}", self.0);
        hr.ok()
    }

    fn LockServer(&self, _lock: BOOL) -> Result<()> {
        Ok(())
    }
}

/// COM entry point: hands out the class factory for [`CLSID`] (equaliser)
/// or [`VOICE_CLSID`] (microphone).
///
/// # Safety
/// Called by COM with valid pointers.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    clsid: *const GUID,
    iid: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    if clsid.is_null() || iid.is_null() || object.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked for null above.
    unsafe {
        *object = std::ptr::null_mut();
        let kind = if *clsid == CLSID {
            Kind::Eq
        } else if *clsid == VOICE_CLSID {
            Kind::Voice
        } else {
            trace!("DllGetClassObject: unknown class {:?}", *clsid);
            return CLASS_E_CLASSNOTAVAILABLE;
        };
        let factory: IClassFactory = Factory(kind).into();
        let hr = factory.query(iid, object);
        trace!("DllGetClassObject {kind:?} {:?} -> {hr:?}", *iid);
        hr
    }
}

/// COM entry point: never unload. File watchers stop a moment after their
/// APO is released, so unloading while they finish would crash audiodg.
#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}
