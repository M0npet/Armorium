//! Installing and removing the engine on a Windows audio endpoint: the
//! equaliser on a playback output, the voice chain on a microphone.

use crate::registry::{self, Key};
use crate::service::{restart_audio, wait_opens};
use crate::{checksum, settings_path, voice_settings_path, write_settings, write_voice_settings};
use armorium_eq::{engine, EqState};
use armorium_voice::VoiceState;
use std::io;
use std::path::{Path, PathBuf};

/// Playback outputs known to Windows.
const RENDER: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render";
/// Microphones and other inputs known to Windows.
const CAPTURE: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture";
/// Friendly name of an output ("Speakers").
const PKEY_NAME: &str = "{a45c254e-df1c-4efd-8020-67d146a850e0},2";
/// Name of the device the output belongs to ("ROG Theta Ultimate 7.1 …").
const PKEY_DEVICE: &str = "{b3f8fa53-0004-438e-9003-51a46e139bfc},6";
/// Mode effect (MFX) CLSID of an output.
const MFX: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},6";
/// Processing modes the mode effect supports.
const MFX_MODES: &str = "{d3993a3f-99c2-4402-b5ec-a92a0367664b},6";
/// The default processing mode.
const DEFAULT_MODE: &str = "{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}";
/// IID of `IAudioProcessingObject` (the engine's APO interface).
const IID_APO: &str = "{FD7F2B29-24D0-4B5C-B177-592C39F9CA10}";
/// Where the output's own effects are saved while the engine is installed.
const BACKUP: &str = r"SOFTWARE\Armorium\EngineBackup";
/// Marks a value that didn't exist before installing.
const MISSING: &str = "missing:";
/// `REG_MULTI_SZ`.
const REG_MULTI_SZ: u32 = 7;
/// `DeviceState` of an active output.
const ACTIVE: u32 = 1;

fn config_value() -> String {
    format!("{},{}", engine::CONFIG_FMTID, engine::CONFIG_PID)
}

/// `RENDER` or `CAPTURE`, whichever holds endpoint `id`.
fn tree_of(id: &str) -> io::Result<&'static str> {
    [RENDER, CAPTURE]
        .into_iter()
        .find(|t| registry::open(&format!(r"{t}\{id}"), false).is_ok())
        .ok_or_else(|| not_found(format!("no audio endpoint {id}")))
}

/// Whether endpoint `id` is an input (microphone).
pub(crate) fn is_capture(id: &str) -> io::Result<bool> {
    Ok(tree_of(id)? == CAPTURE)
}

fn fx_path(id: &str) -> io::Result<String> {
    Ok(format!(r"{}\{id}\FxProperties", tree_of(id)?))
}

/// The engine class for an endpoint in `tree`.
fn clsid_for(tree: &str) -> &'static str {
    if tree == CAPTURE {
        engine::VOICE_CLSID
    } else {
        engine::CLSID
    }
}

fn not_found(what: String) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, what)
}

/// An audio endpoint: a playback output or an input (microphone).
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    /// Endpoint id, e.g. `{57e97a6b-1c57-421a-98e1-6db525a165ec}`.
    pub id: String,
    /// Output name, e.g. `Speakers`.
    pub name: String,
    /// Device name, e.g. `ROG Theta Ultimate 7.1 gaming headset`.
    pub device: String,
    /// Plugged in and enabled.
    pub active: bool,
    /// An input (microphone) rather than an output.
    pub capture: bool,
}

/// All playback outputs, active ones first.
pub fn find_outputs() -> Vec<Output> {
    find_in(RENDER)
}

/// All inputs (microphones), active ones first.
pub fn find_inputs() -> Vec<Output> {
    find_in(CAPTURE)
}

fn find_in(tree: &str) -> Vec<Output> {
    let Ok(root) = registry::open(tree, false) else {
        return Vec::new();
    };
    let mut out: Vec<Output> = root
        .subkeys()
        .into_iter()
        .filter_map(|id| {
            let key = registry::open(&format!(r"{tree}\{id}"), false).ok()?;
            let props = registry::open(&format!(r"{tree}\{id}\Properties"), false).ok()?;
            Some(Output {
                active: key.get_dword("DeviceState") == Some(ACTIVE),
                name: props.get_string(PKEY_NAME).unwrap_or_default(),
                device: props.get_string(PKEY_DEVICE).unwrap_or_default(),
                capture: tree == CAPTURE,
                id,
            })
        })
        .collect();
    out.sort_by_key(|o| !o.active);
    out
}

/// What is installed on an endpoint.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// The endpoint's mode effect is the engine.
    pub installed: bool,
    /// The mode effect that is there now (the engine's CLSID when
    /// installed, otherwise the endpoint's own one, if any).
    pub effect: Option<String>,
    /// Engine DLL registered with Windows.
    pub dll: Option<String>,
    /// Settings file the engine reads on this output.
    pub settings: Option<String>,
}

/// What is installed on endpoint `output` (an output or a microphone).
///
/// # Errors
///
/// [`ErrorKind::NotFound`](io::ErrorKind::NotFound) when there is no such
/// endpoint; the OS error when its registry keys cannot be read.
pub fn status(output: &str) -> io::Result<Status> {
    let clsid = clsid_for(tree_of(output)?);
    let fx = registry::open(&fx_path(output)?, false)?;
    let dll = registry::open(
        &format!(r"SOFTWARE\Classes\CLSID\{clsid}\InprocServer32"),
        false,
    )
    .ok()
    .and_then(|k| k.get_string(""));
    let effect = fx.get_string(MFX);
    Ok(Status {
        installed: effect
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case(clsid)),
        effect,
        dll,
        settings: fx.get_string(&config_value()),
    })
}

/// Copies the engine next to `%ProgramFiles%\Armorium` under a versioned
/// name and returns its path.
fn copy_dll(source: &Path) -> io::Result<PathBuf> {
    let bytes = std::fs::read(source)?;
    let base = std::env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into());
    let dir = PathBuf::from(base).join("Armorium");
    std::fs::create_dir_all(&dir)?;
    let stem = engine::DLL_NAME.trim_end_matches(".dll");
    let dest = dir.join(format!("{stem}-{:08x}.dll", checksum(&bytes)));
    if !dest.exists() {
        std::fs::write(&dest, &bytes)?;
    }
    Ok(dest)
}

/// Registers both engine classes (equaliser and microphone) of `dll`.
fn register(dll: &Path) -> io::Result<()> {
    register_class(dll, engine::CLSID, engine::FRIENDLY_NAME)?;
    register_class(dll, engine::VOICE_CLSID, engine::VOICE_FRIENDLY_NAME)
}

/// Registers one class of the engine as a COM server and an APO.
fn register_class(dll: &Path, clsid: &str, name: &str) -> io::Result<()> {
    let com = registry::create(&format!(r"SOFTWARE\Classes\CLSID\{clsid}"))?;
    com.set_string("", name)?;
    let server = registry::create(&format!(r"SOFTWARE\Classes\CLSID\{clsid}\InprocServer32"))?;
    server.set_string("", &dll.to_string_lossy())?;
    server.set_string("ThreadingModel", "Both")?;
    let apo = registry::create(&format!(
        r"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\{clsid}"
    ))?;
    apo.set_string("FriendlyName", name)?;
    apo.set_string("Copyright", "Armorium contributors, MIT licence")?;
    for (name, value) in [
        ("MajorVersion", 1),
        ("MinorVersion", 0),
        // In place; channels, rate and sample size must match.
        ("Flags", 15),
        ("MinInputConnections", 1),
        ("MaxInputConnections", 1),
        ("MinOutputConnections", 1),
        ("MaxOutputConnections", 1),
        ("MaxInstances", u32::MAX),
        ("NumAPOInterfaces", 1),
    ] {
        apo.set_dword(name, value)?;
    }
    apo.set_string("APOInterface0", IID_APO)
}

/// Saves the output's own values once (a reinstall keeps the first backup).
fn backup(output: &str, fx: &Key) -> io::Result<()> {
    let path = format!(r"{BACKUP}\{output}");
    if registry::open(&path, false).is_ok() {
        return Ok(());
    }
    let bk = registry::create(&path)?;
    for name in [MFX, MFX_MODES] {
        match fx.get(name) {
            Some((ty, data)) => bk.set_raw(name, ty, &data)?,
            None => bk.set_dword(&format!("{MISSING}{name}"), 1)?,
        }
    }
    Ok(())
}

/// Installs the engine on endpoint `output` for the settings of
/// `device_id`: the equaliser on a playback output, the voice chain on a
/// microphone. `dll` is the freshly built `armorium_apo.dll`. Needs
/// Administrator rights; restarts the Windows Audio service.
///
/// # Errors
///
/// [`ErrorKind::NotFound`](io::ErrorKind::NotFound) when there is no such
/// endpoint; any I/O error copying the DLL or writing the settings file;
/// the OS error when a registry key cannot be written (usually: not
/// Administrator); an error when the Windows Audio service does not start
/// again.
pub fn install(output: &str, device_id: &str, dll: &Path) -> io::Result<Status> {
    let tree = tree_of(output)?;
    let capture = tree == CAPTURE;
    let dest = copy_dll(dll)?;
    register(&dest)?;
    let settings = if capture {
        if crate::read_voice_settings(device_id).is_none() {
            write_voice_settings(device_id, &VoiceState::default())?;
        }
        voice_settings_path(device_id)
    } else {
        if crate::read_settings(device_id).is_none() {
            write_settings(device_id, &EqState::default())?;
        }
        settings_path(device_id)
    };
    let fx = registry::open(&fx_path(output)?, true)?;
    backup(output, &fx)?;
    fx.set_string(MFX, clsid_for(tree))?;
    if fx.get(MFX_MODES).is_none() {
        let modes: Vec<u8> = DEFAULT_MODE
            .encode_utf16()
            .chain([0, 0])
            .flat_map(u16::to_le_bytes)
            .collect();
        fx.set_raw(MFX_MODES, REG_MULTI_SZ, &modes)?;
    }
    fx.set_string(&config_value(), &settings.to_string_lossy())?;
    drop(fx);
    restart_audio()?;
    if let Err(e) = wait_opens(output, capture) {
        // The engine broke the endpoint (no sound at all): put its own
        // effects back rather than leave it silent.
        return Err(match remove(output) {
            Ok(()) => io::Error::other(format!(
                "the sound engine did not start on this output ({e}); its own effects are back"
            )),
            Err(undo) => io::Error::other(format!(
                "the sound engine did not start on this output ({e}), and putting its own effects back failed: {undo}"
            )),
        });
    }
    status(output)
}

/// Puts the endpoint's own effect back (on the ROG Theta microphone:
/// Fortemedia's noise cancelling). Needs Administrator rights; restarts
/// the Windows Audio service.
///
/// # Errors
///
/// [`ErrorKind::NotFound`](io::ErrorKind::NotFound) when there is no such
/// endpoint, or the engine is on it but its saved effects are gone; the OS
/// error when a registry key cannot be written; an error when the Windows
/// Audio service does not start again.
pub fn remove(output: &str) -> io::Result<()> {
    let path = format!(r"{BACKUP}\{output}");
    let fx = registry::open(&fx_path(output)?, true)?;
    match registry::open(&path, false) {
        Ok(bk) => {
            for name in [MFX, MFX_MODES] {
                if let Some((ty, data)) = bk.get(name) {
                    fx.set_raw(name, ty, &data)?;
                } else if bk.get(&format!("{MISSING}{name}")).is_some() {
                    fx.delete_value(name)?;
                }
            }
        }
        Err(_) if status(output)?.installed => {
            return Err(not_found(format!("no saved effects for {output}")));
        }
        Err(_) => {}
    }
    fx.delete_value(&config_value())?;
    drop(fx);
    registry::delete_tree(&path)?;
    restart_audio()
}

/// Endpoints the engine is installed on (each one keeps a backup of its
/// own effects while it is).
pub fn installed() -> Vec<String> {
    registry::open(BACKUP, false)
        .map(|k| k.subkeys())
        .unwrap_or_default()
}

/// Whether the engine should be on, per device rather than per endpoint:
/// Windows gives a headset a new endpoint in another USB port, and the
/// choice has to follow the headset there.
const WANTED: &str = r"SOFTWARE\Armorium\Engine";

fn wanted_value(capture: bool) -> &'static str {
    if capture {
        "Microphone"
    } else {
        "Output"
    }
}

/// Whether the engine should be on the output (the microphone when
/// `capture`) of `device_id`; `None` when nobody has said yet.
pub fn wanted(device_id: &str, capture: bool) -> Option<bool> {
    registry::open(&format!(r"{WANTED}\{device_id}"), false)
        .ok()?
        .get_dword(wanted_value(capture))
        .map(|v| v != 0)
}

/// Keeps whether the engine should be on the output (the microphone when
/// `capture`) of `device_id`. Needs Administrator rights.
///
/// # Errors
///
/// The OS error when the registry key cannot be written.
pub fn set_wanted(device_id: &str, capture: bool, on: bool) -> io::Result<()> {
    registry::create(&format!(r"{WANTED}\{device_id}"))?
        .set_dword(wanted_value(capture), u32::from(on))
}

/// What [`keep`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    /// The device's endpoint is already as it should be, or isn't there.
    Nothing,
    /// The engine was put on this endpoint.
    Installed(String),
    /// The engine was taken off this endpoint.
    Removed(String),
}

/// Backups of endpoints Windows has forgotten (the engine can't be on
/// them any more).
fn forget_gone() {
    for id in installed() {
        if tree_of(&id).is_err() {
            let _ = registry::delete_tree(&format!(r"{BACKUP}\{id}"));
        }
    }
}

/// Makes the active endpoint of the device whose name contains `pattern`
/// (its microphone when `capture`) match what [`wanted`] says, installing
/// or removing the engine as needed. Never said: on for an output; on for
/// a microphone only when the engine is already on one. Needs
/// Administrator rights; restarts Windows Audio only when it changes
/// something.
///
/// # Errors
///
/// As [`install`] and [`remove`].
pub fn keep(pattern: &str, device_id: &str, capture: bool, dll: &Path) -> io::Result<Kept> {
    forget_gone();
    let tree = if capture { CAPTURE } else { RENDER };
    let Some(endpoint) = find_in(tree)
        .into_iter()
        .find(|o| o.active && o.device.contains(pattern))
    else {
        return Ok(Kept::Nothing);
    };
    let on = status(&endpoint.id)?.installed;
    let want = match wanted(device_id, capture) {
        Some(w) => w,
        None => {
            let w = !capture || on || installed().iter().any(|id| is_capture(id).unwrap_or(false));
            // Kept so the default doesn't change under the user later.
            let _ = set_wanted(device_id, capture, w);
            w
        }
    };
    match (want, on) {
        (true, false) => {
            install(&endpoint.id, device_id, dll)?;
            Ok(Kept::Installed(endpoint.id))
        }
        (false, true) => {
            remove(&endpoint.id)?;
            Ok(Kept::Removed(endpoint.id))
        }
        _ => Ok(Kept::Nothing),
    }
}

/// After an update of Armorium: points the engine classes at the new
/// `dll` (copied under its own versioned name) and restarts the Windows
/// Audio service so the endpoints load it. Does nothing (`Ok(false)`) when
/// the engine isn't installed anywhere or already uses this DLL. Needs
/// Administrator rights.
///
/// # Errors
///
/// Any I/O error copying the DLL; the OS error when the class cannot be
/// registered; an error when the Windows Audio service does not start
/// again.
pub fn refresh_dll(dll: &Path) -> io::Result<bool> {
    if installed().is_empty() {
        return Ok(false);
    }
    let dest = copy_dll(dll)?;
    let current = registry::open(
        &format!(r"SOFTWARE\Classes\CLSID\{}\InprocServer32", engine::CLSID),
        false,
    )
    .ok()
    .and_then(|k| k.get_string(""));
    if current.is_some_and(|c| Path::new(&c) == dest) {
        return Ok(false);
    }
    register(&dest)?;
    restart_audio()?;
    // An endpoint the new engine breaks gets its own effects back.
    let mut broken = Vec::new();
    for id in installed() {
        let capture = is_capture(&id).unwrap_or(false);
        if let Err(e) = wait_opens(&id, capture) {
            broken.push(format!("{id} ({e})"));
            let _ = remove(&id);
        }
    }
    if broken.is_empty() {
        Ok(true)
    } else {
        Err(io::Error::other(format!(
            "the new sound engine did not start on {}; their own effects are back",
            broken.join(", ")
        )))
    }
}
