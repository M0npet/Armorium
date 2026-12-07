//! Drives `armorium_apo.dll` the way the Windows audio engine does, outside
//! audiodg, and prints the result of every step.
//!
//! ```text
//! cargo run --release -p armorium-apo --example harness -- [path\to\armorium_apo.dll] [channels] [agg]
//! ```
//!
//! Windows only. Needs no Administrator rights and touches no audio device.

#[cfg(not(windows))]
fn main() {
    eprintln!("the harness runs on Windows only");
}

#[cfg(windows)]
fn main() {
    win::run();
}

#[cfg(windows)]
#[allow(unsafe_code, missing_docs, clippy::too_many_lines)]
mod win {
    use std::ffi::c_void;
    use std::mem::ManuallyDrop;

    use armorium_eq::engine;
    use windows::core::{implement, IUnknown, Interface, Ref, Result, BOOL, GUID, HRESULT, PCSTR};
    use windows::Win32::Media::Audio::Apo::{
        APOInitBaseStruct, APOInitSystemEffects2, IAudioMediaType, IAudioMediaType_Impl,
        IAudioProcessingObject, IAudioProcessingObjectConfiguration,
        IAudioProcessingObjectNotifications, IAudioProcessingObjectRT, IAudioProcessingObjectVBR,
        IAudioSystemEffects, IAudioSystemEffects2, IAudioSystemEffects3,
        APO_CONNECTION_BUFFER_TYPE_EXTERNAL, APO_CONNECTION_DESCRIPTOR, APO_CONNECTION_PROPERTY,
        BUFFER_VALID, UNCOMPRESSEDAUDIOFORMAT,
    };
    use windows::Win32::Media::Audio::{
        WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0,
    };
    use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
    use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
    use windows::Win32::System::Com::{
        CoInitializeEx, CoTaskMemFree, IClassFactory, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    /// `AUDIO_SIGNALPROCESSINGMODE_DEFAULT`.
    const MODE_DEFAULT: GUID = GUID::from_u128(0xc18e2f7e_933d_4965_b7d1_1eef228d2af3);

    /// A float media type, like the one the audio engine hands out.
    #[implement(IAudioMediaType)]
    struct MediaType {
        wfx: Box<WAVEFORMATEXTENSIBLE>,
    }

    fn media_type(channels: u16, rate: u32) -> IAudioMediaType {
        let block = channels * 4;
        let wfx = WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
                nChannels: channels,
                nSamplesPerSec: rate,
                nAvgBytesPerSec: rate * u32::from(block),
                nBlockAlign: block,
                wBitsPerSample: 32,
                cbSize: 22,
            },
            Samples: WAVEFORMATEXTENSIBLE_0 {
                wValidBitsPerSample: 32,
            },
            dwChannelMask: mask(channels),
            SubFormat: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
        };
        MediaType { wfx: Box::new(wfx) }.into()
    }

    fn mask(channels: u16) -> u32 {
        match channels {
            1 => 0x4,
            2 => 0x3,
            6 => 0x3f,
            8 => 0x63f,
            _ => 0,
        }
    }

    impl IAudioMediaType_Impl for MediaType_Impl {
        fn IsCompressedFormat(&self) -> Result<BOOL> {
            Ok(false.into())
        }
        fn IsEqual(&self, _other: Ref<'_, IAudioMediaType>) -> Result<u32> {
            Ok(0)
        }
        fn GetAudioFormat(&self) -> *mut WAVEFORMATEX {
            std::ptr::addr_of!(self.wfx.Format).cast_mut()
        }
        fn GetUncompressedAudioFormat(&self, out: *mut UNCOMPRESSEDAUDIOFORMAT) -> Result<()> {
            let f = self.wfx.Format;
            let mask = self.wfx.dwChannelMask;
            // SAFETY: the caller passes a valid out pointer.
            unsafe {
                *out = UNCOMPRESSEDAUDIOFORMAT {
                    guidFormatType: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
                    dwSamplesPerFrame: u32::from(f.nChannels),
                    dwBytesPerSampleContainer: 4,
                    dwValidBitsPerSample: 32,
                    fFramesPerSecond: f.nSamplesPerSec as f32,
                    dwChannelMask: mask,
                };
            }
            Ok(())
        }
    }

    fn show<T>(step: &str, r: &Result<T>) {
        match r {
            Ok(_) => println!("OK    {step}"),
            Err(e) => println!("FAIL  {step}: {:#010x} {}", e.code().0, e.message()),
        }
    }

    fn channels_of(t: &IAudioMediaType) -> u32 {
        let mut f = UNCOMPRESSEDAUDIOFORMAT::default();
        // SAFETY: `t` is a live media type; `f` is a plain out parameter.
        unsafe {
            t.GetUncompressedAudioFormat(&mut f)
                .map_or(0, |()| f.dwSamplesPerFrame)
        }
    }

    type GetClassObject =
        unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;

    pub fn run() {
        let args: Vec<String> = std::env::args().collect();
        let dll = args
            .get(1)
            .cloned()
            .unwrap_or_else(|| "target\\release\\armorium_apo.dll".into());
        let ch: u16 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(8);
        println!("DLL {dll}, {ch} channels, 48000 Hz float");
        // SAFETY: a test driver: every pointer handed to the DLL points at
        // live locals that outlive the call.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let wide: Vec<u16> = dll.encode_utf16().chain([0]).collect();
            let lib = LoadLibraryW(windows::core::PCWSTR(wide.as_ptr()));
            show("LoadLibrary", &lib);
            let Ok(lib) = lib else { return };
            let Some(proc_) = GetProcAddress(lib, PCSTR(c"DllGetClassObject".as_ptr().cast()))
            else {
                println!("FAIL  no DllGetClassObject");
                return;
            };
            let get: GetClassObject = std::mem::transmute(proc_);
            let clsid = GUID::from_u128(engine::CLSID_U128);
            let mut raw = std::ptr::null_mut();
            let hr = get(&clsid, &IClassFactory::IID, &mut raw);
            show("DllGetClassObject", &hr.ok());
            if hr.is_err() {
                return;
            }
            let factory = IClassFactory::from_raw(raw);
            let aggregated = args.get(3).is_some_and(|a| a == "agg");
            // As the audio engine does: inside an aggregate, with some
            // controlling object (here a stand-in that only counts).
            let outer: IUnknown = media_type(2, 48000).cast().unwrap();
            let unk: Result<IUnknown> = if aggregated {
                factory.CreateInstance(&outer)
            } else {
                factory.CreateInstance(None::<&IUnknown>)
            };
            show(
                if aggregated {
                    "CreateInstance (aggregated)"
                } else {
                    "CreateInstance"
                },
                &unk,
            );
            let Ok(unk) = unk else { return };

            // Which interfaces the object answers to.
            for (name, iid) in [
                ("IAudioProcessingObject", IAudioProcessingObject::IID),
                ("IAudioProcessingObjectRT", IAudioProcessingObjectRT::IID),
                (
                    "IAudioProcessingObjectConfiguration",
                    IAudioProcessingObjectConfiguration::IID,
                ),
                ("IAudioSystemEffects", IAudioSystemEffects::IID),
                ("IAudioSystemEffects2", IAudioSystemEffects2::IID),
                ("IAudioSystemEffects3", IAudioSystemEffects3::IID),
                (
                    "IAudioProcessingObjectNotifications",
                    IAudioProcessingObjectNotifications::IID,
                ),
                ("IAudioProcessingObjectVBR", IAudioProcessingObjectVBR::IID),
            ] {
                let mut p = std::ptr::null_mut();
                let hr = unk.query(&iid, &mut p);
                if !p.is_null() {
                    IUnknown::from_raw(p);
                }
                println!("QI    {name}: {}", if hr.is_ok() { "yes" } else { "no" });
            }

            let apo: IAudioProcessingObject = unk.cast().unwrap();
            let cfg: IAudioProcessingObjectConfiguration = unk.cast().unwrap();
            let rt: IAudioProcessingObjectRT = unk.cast().unwrap();

            let reg = apo.GetRegistrationProperties();
            show("GetRegistrationProperties", &reg);
            if let Ok(p) = reg {
                let r = &*p;
                let name = String::from_utf16_lossy(&r.szFriendlyName);
                println!(
                    "      name={} flags={} ifaces={} in={}..{} out={}..{}",
                    name.trim_end_matches('\0'),
                    r.Flags.0,
                    r.u32NumAPOInterfaces,
                    r.u32MinInputConnections,
                    r.u32MaxInputConnections,
                    r.u32MinOutputConnections,
                    r.u32MaxOutputConnections
                );
                CoTaskMemFree(Some(p as *const c_void));
            }

            let init = APOInitSystemEffects2 {
                APOInit: APOInitBaseStruct {
                    cbSize: std::mem::size_of::<APOInitSystemEffects2>() as u32,
                    clsid,
                },
                AudioProcessingMode: MODE_DEFAULT,
                ..Default::default()
            };
            show(
                "Initialize(APOInitSystemEffects2)",
                &apo.Initialize(std::slice::from_raw_parts(
                    std::ptr::addr_of!(init).cast::<u8>(),
                    std::mem::size_of_val(&init),
                )),
            );
            show("GetLatency", &apo.GetLatency());

            let t = media_type(ch, 48000);
            let stereo = media_type(2, 48000);
            for (step, r) in [
                (
                    "IsInputFormatSupported(None, N)",
                    apo.IsInputFormatSupported(None, &t),
                ),
                (
                    "IsOutputFormatSupported(None, N)",
                    apo.IsOutputFormatSupported(None, &t),
                ),
                (
                    "IsInputFormatSupported(N, N)",
                    apo.IsInputFormatSupported(&t, &t),
                ),
                (
                    "IsOutputFormatSupported(N, N)",
                    apo.IsOutputFormatSupported(&t, &t),
                ),
                (
                    "IsOutputFormatSupported(in 2, out N)",
                    apo.IsOutputFormatSupported(&stereo, &t),
                ),
                (
                    "IsInputFormatSupported(out N, in 2)",
                    apo.IsInputFormatSupported(&t, &stereo),
                ),
            ] {
                show(step, &r);
                if let Ok(s) = r {
                    println!("      -> suggested {} ch", channels_of(&s));
                }
            }

            // Lock and process one 10 ms block, in place.
            const FRAMES: usize = 480;
            let n = FRAMES * usize::from(ch);
            let mut buf: Vec<f32> = (0..n)
                .map(|i| ((i / usize::from(ch)) as f32 * 0.0575).sin() * 0.25)
                .collect();
            let before: f32 = buf.iter().map(|v| v.abs()).sum();
            let desc = APO_CONNECTION_DESCRIPTOR {
                Type: APO_CONNECTION_BUFFER_TYPE_EXTERNAL,
                pBuffer: buf.as_mut_ptr() as usize,
                u32MaxFrameCount: FRAMES as u32,
                pFormat: ManuallyDrop::new(Some(t.clone())),
                u32Signature: 0x4150_4f43,
            };
            let pd: *const APO_CONNECTION_DESCRIPTOR = &desc;
            let lock = cfg.LockForProcess(&[pd], &[pd]);
            show("LockForProcess", &lock);
            show("GetInputChannelCount", &apo.GetInputChannelCount());
            if lock.is_ok() {
                // Give the settings watcher a moment.
                std::thread::sleep(std::time::Duration::from_millis(300));
                let mut prop = APO_CONNECTION_PROPERTY {
                    pBuffer: buf.as_mut_ptr() as usize,
                    u32ValidFrameCount: FRAMES as u32,
                    u32BufferFlags: BUFFER_VALID,
                    u32Signature: 0x4150_4f43,
                };
                let pin: *const APO_CONNECTION_PROPERTY = &prop;
                let mut pout: *mut APO_CONNECTION_PROPERTY = &mut prop;
                for _ in 0..3 {
                    rt.APOProcess(1, &pin, 1, &mut pout);
                }
                let after: f32 = buf.iter().map(|v| v.abs()).sum();
                println!(
                    "OK    APOProcess x3: level before {before:.1}, after {after:.1}, frames {} flags {}",
                    prop.u32ValidFrameCount, prop.u32BufferFlags.0
                );
                show("UnlockForProcess", &cfg.UnlockForProcess());
            }
            ManuallyDrop::into_inner(desc.pFormat);
            println!("done");
        }
    }
}
