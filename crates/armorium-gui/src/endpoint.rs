//! Windows' side of a device's audio endpoints, shared by the Sound and
//! Microphone tabs: find the endpoint, level and mute, a live meter, and
//! switching Armorium's sound engine on or off for it.

use crate::app::{toast, Toast, STATUS_APP};
use crate::ui::AppWindow;
use slint::ComponentHandle;

/// `*-engine` in the window: what the engine does on an endpoint.
pub const ENGINE_UNAVAILABLE: i32 = 0;
pub const ENGINE_OFF: i32 = 1;
pub const ENGINE_ON: i32 = 2;
pub const ENGINE_BUSY: i32 = 3;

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

/// Switches the engine on (`install`) or off for endpoint `id` in a
/// background thread (restarting Windows Audio takes seconds), shows the
/// result as a toast and then calls `after` on the UI thread.
pub fn switch_engine(
    ui: &AppWindow,
    id: String,
    device: &'static str,
    install: bool,
    after: fn(&AppWindow),
) {
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let r = if install {
            sys::install(&id, device)
        } else {
            sys::remove(&id)
        };
        let _ = weak.upgrade_in_event_loop(move |ui| {
            STATUS_APP.with(|a| {
                if let Some(app) = a.borrow().as_ref() {
                    match r {
                        Ok(()) if install => toast(&ui, app, Toast::EngineOn, ""),
                        Ok(()) => toast(&ui, app, Toast::EngineOff, ""),
                        Err(e) => toast(&ui, app, Toast::EngineFailed, &e),
                    }
                }
            });
            after(&ui);
        });
    });
}

pub use sys::*;

#[cfg(windows)]
mod sys {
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

    pub fn install(id: &str, device: &str) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let dll = exe.with_file_name(armorium_eq::engine::DLL_NAME);
        if !dll.exists() {
            return Err(format!("{} not found", dll.display()));
        }
        armorium_engine::install(id, device, &dll)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub fn remove(id: &str) -> Result<(), String> {
        armorium_engine::remove(id).map_err(|e| e.to_string())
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

    pub struct OutputMeter;

    impl OutputMeter {
        pub fn open(_: &str) -> std::io::Result<Self> {
            Err(std::io::ErrorKind::Unsupported.into())
        }
        pub fn channels(&mut self) -> &[f32] {
            &[]
        }
    }

    impl Meter {
        pub fn start(_: &str) -> std::io::Result<Self> {
            Err(std::io::ErrorKind::Unsupported.into())
        }
        pub fn peak(&self) -> f32 {
            0.0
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
    pub fn install(_: &str, _: &str) -> Result<(), String> {
        Err("Windows only".into())
    }
    pub fn remove(_: &str) -> Result<(), String> {
        Err("Windows only".into())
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
