//! Windows' side of a device's audio endpoints, for the Sound and
//! Microphone tabs: find the endpoint, level and mute, the meters, the
//! output's format, hearing yourself, and Armorium's sound engine on it.

/// Fortemedia's capture effect (ASUS AI noise cancelling), as installed by
/// Armoury Crate.
#[cfg_attr(not(windows), allow(dead_code))]
const FORTEMEDIA: &str = "{8608AE68-1680-4050-BED3-DCFFCC63E217}";
/// Windows' own mode effect on a USB output.
#[cfg_attr(not(windows), allow(dead_code))]
const WINDOWS_MFX: &str = "{13AB3EBD-137E-4903-9D89-60BE8277FD17}";

/// `*-effect` in the window for the effect `clsid` in the slot:
/// 0 nothing, 1 Fortemedia, 2 another program's, 3 Windows' own.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn effect_kind(clsid: Option<&str>) -> i32 {
    match clsid {
        None | Some("") => 0,
        Some(c) if c.eq_ignore_ascii_case(FORTEMEDIA) => 1,
        Some(c) if c.eq_ignore_ascii_case(WINDOWS_MFX) => 3,
        Some(_) => 2,
    }
}

pub use sys::*;

#[cfg(windows)]
mod sys {
    pub use armorium_engine::monitor::Monitor;
    use armorium_engine::volume;
    pub use volume::{Meter, OutputMeter};

    /// The active endpoint (an input when `capture`) whose device name
    /// contains `pattern`.
    pub fn find(pattern: &str, capture: bool) -> Option<String> {
        let all = if capture {
            armorium_engine::find_inputs()
        } else {
            armorium_engine::find_outputs()
        };
        all.into_iter()
            .find(|o| o.active && o.device.contains(pattern))
            .map(|o| o.id)
    }

    pub fn level(id: &str) -> Option<(f32, bool)> {
        volume::get(id).ok()
    }

    pub fn set_level(id: &str, level: f32) -> std::io::Result<()> {
        volume::set_level(id, level)
    }

    pub fn set_mute(id: &str, mute: bool) -> std::io::Result<()> {
        volume::set_mute(id, mute)
    }

    /// Engine installed, and what the effect slot holds otherwise.
    pub fn engine(id: &str) -> Option<(bool, i32)> {
        let s = armorium_engine::status(id).ok()?;
        Some((s.installed, super::effect_kind(s.effect.as_deref())))
    }

    /// One engine change at a time: the switch in the window and the
    /// keeper below both restart Windows Audio.
    static ENGINE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// How often the keeper looks at the headset's endpoints.
    const KEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

    fn engine_dll() -> Result<std::path::PathBuf, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let dll = exe.with_file_name(armorium_eq::engine::DLL_NAME);
        if dll.exists() {
            Ok(dll)
        } else {
            Err(format!("{} not found", dll.display()))
        }
    }

    /// Switches the engine on for endpoint `id` and keeps that choice for
    /// `device`, so the keeper puts it back on any endpoint the device
    /// gets later.
    pub fn install(id: &str, device: &str, capture: bool) -> Result<(), String> {
        let _one = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
        let dll = engine_dll()?;
        armorium_engine::set_wanted(device, capture, true).map_err(|e| e.to_string())?;
        armorium_engine::install(id, device, &dll)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Switches the engine off and keeps that choice for `device`.
    pub fn remove(id: &str, device: &str, capture: bool) -> Result<(), String> {
        let _one = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
        armorium_engine::set_wanted(device, capture, false).map_err(|e| e.to_string())?;
        armorium_engine::remove(id).map_err(|e| e.to_string())
    }

    /// Keeps the engine as the user chose on the headset whose device name
    /// contains `pattern` (`device` is its settings name): at start, and
    /// whenever Windows gives it another endpoint (another USB port) or
    /// something puts the endpoint's own effects back (a driver update).
    /// `report(capture, install, result)` hears each change. An endpoint
    /// where it failed is left alone until it changes, so Windows Audio
    /// isn't restarted over and over.
    pub fn keep_engine(
        pattern: &'static str,
        device: &'static str,
        report: impl Fn(bool, bool, Result<(), String>) + Send + 'static,
    ) {
        std::thread::spawn(move || {
            let mut failed: [Option<String>; 2] = [None, None];
            loop {
                for capture in [false, true] {
                    let slot = usize::from(capture);
                    let now = find(pattern, capture);
                    if now.is_none() || now == failed[slot] {
                        continue;
                    }
                    let _one = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
                    let result = engine_dll().and_then(|dll| {
                        armorium_engine::keep(pattern, device, capture, &dll)
                            .map_err(|e| e.to_string())
                    });
                    drop(_one);
                    match result {
                        Ok(armorium_engine::Kept::Nothing) => failed[slot] = None,
                        Ok(armorium_engine::Kept::Installed(_)) => {
                            failed[slot] = None;
                            report(capture, true, Ok(()));
                        }
                        Ok(armorium_engine::Kept::Removed(_)) => {
                            failed[slot] = None;
                            report(capture, false, Ok(()));
                        }
                        Err(e) => {
                            failed[slot] = now;
                            report(capture, true, Err(e));
                        }
                    }
                }
                std::thread::sleep(KEEP_EVERY);
            }
        });
    }

    /// The formats output `id` takes and the one it has now.
    pub fn formats(
        id: &str,
    ) -> Option<(
        Vec<armorium_engine::OutFormat>,
        Option<armorium_engine::OutFormat>,
    )> {
        use armorium_engine::format;
        let list = format::supported(id).ok()?;
        Some((list, format::current(id).ok()))
    }

    /// Sets output `id`'s format; `None` = the driver's default.
    pub fn set_format(id: &str, f: Option<armorium_engine::OutFormat>) -> Result<(), String> {
        use armorium_engine::format;
        match f {
            Some(f) => format::set(id, f),
            None => format::reset(id),
        }
        .map_err(|e| e.to_string())
    }
}

#[cfg(not(windows))]
mod sys {
    //! Other systems: no level, mute or engine yet (PipeWire later).

    pub struct Meter;

    impl Meter {
        pub fn start(_: &str) -> std::io::Result<Self> {
            Err(std::io::ErrorKind::Unsupported.into())
        }
        pub fn peak(&self) -> f32 {
            0.0
        }
    }

    pub struct Monitor;

    impl Monitor {
        pub fn start(_: &str, _: &str, _: f32) -> std::io::Result<Self> {
            Err(std::io::ErrorKind::Unsupported.into())
        }
        pub fn set_level(&self, _: f32) {}
    }

    pub struct OutputMeter;

    impl OutputMeter {
        pub fn open(_: &str) -> std::io::Result<Self> {
            Err(std::io::ErrorKind::Unsupported.into())
        }
        pub fn channels(&mut self) -> &[f32] {
            &[]
        }
    }

    pub fn find(_: &str, _: bool) -> Option<String> {
        None
    }
    pub fn level(_: &str) -> Option<(f32, bool)> {
        None
    }
    pub fn set_level(_: &str, _: f32) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
    pub fn set_mute(_: &str, _: bool) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
    pub fn engine(_: &str) -> Option<(bool, i32)> {
        None
    }
    pub fn install(_: &str, _: &str, _: bool) -> Result<(), String> {
        Err("Windows only".into())
    }
    pub fn remove(_: &str, _: &str, _: bool) -> Result<(), String> {
        Err("Windows only".into())
    }
    pub fn keep_engine(
        _: &'static str,
        _: &'static str,
        _: impl Fn(bool, bool, Result<(), String>) + Send + 'static,
    ) {
    }
    pub fn formats(
        _: &str,
    ) -> Option<(
        Vec<armorium_engine::OutFormat>,
        Option<armorium_engine::OutFormat>,
    )> {
        None
    }
    pub fn set_format(_: &str, _: Option<armorium_engine::OutFormat>) -> Result<(), String> {
        Err("Windows only".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_kinds() {
        assert_eq!(effect_kind(None), 0);
        assert_eq!(effect_kind(Some("")), 0);
        assert_eq!(
            effect_kind(Some("{8608ae68-1680-4050-bed3-dcffcc63e217}")),
            1
        );
        assert_eq!(
            effect_kind(Some("{13AB3EBD-137E-4903-9D89-60BE8277FD17}")),
            3
        );
        assert_eq!(
            effect_kind(Some("{00000000-0000-0000-0000-000000000001}")),
            2
        );
    }
}
