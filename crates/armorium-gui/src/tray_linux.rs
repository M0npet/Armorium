//! Linux side of [`super`]: everything over the session D-Bus, so it works
//! the same on X11 and Wayland.
//!
//! - Icon and menu: StatusNotifierItem (`ksni`). Shown by KDE Plasma,
//!   Xfce, LXQt, Cinnamon, MATE, Budgie, Hyprland/Sway bars (waybar) and
//!   GNOME with the AppIndicator extension (Ubuntu has it by default). If
//!   the desktop has no tray there is no icon, and closing quits as before.
//! - Hotkeys: on Wayland the desktop's GlobalShortcuts portal (KDE Plasma,
//!   GNOME 48+, Hyprland; the desktop asks once), on X11 a key grab.
//! - Messages next to the icon: desktop notifications.
//! - One Armorium: a unix socket in `$XDG_RUNTIME_DIR` that a second one
//!   asks to show the window.

use super::{label, Event, MicMuted, Report, Shared, HOTKEYS};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The app id the portal knows us by (matches the autostart entry).
const APP_ID: &str = "armorium";

/// Where the first Armorium listens.
fn socket() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("armorium-gui.sock")
}

/// Whether another Armorium already runs; if so and `show`, it is asked to
/// show its window.
pub fn other_instance(show: bool) -> bool {
    match UnixStream::connect(socket()) {
        Ok(mut s) => {
            let _ = s.write_all(if show { b"show" } else { b"quiet" });
            true
        }
        Err(_) => false,
    }
}

/// Listens for a second Armorium (removing a socket left by a crash).
fn listen(report: Report) -> Option<PathBuf> {
    let path = socket();
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).ok()?;
    std::thread::Builder::new()
        .name("armorium-instance".into())
        .spawn(move || {
            for s in listener.incoming().flatten() {
                let mut text = String::new();
                let _ = s
                    .set_read_timeout(Some(Duration::from_secs(1)))
                    .and_then(|()| s.take(16).read_to_string(&mut text));
                if text == "show" {
                    report(Event::Show);
                }
            }
        })
        .ok()?;
    Some(path)
}

/// The icon as the tray wants it: ARGB, big-endian.
fn pixmap(size: usize) -> ksni::Icon {
    let data = super::icon_pixels(size)
        .into_iter()
        .flat_map(|[r, g, b, a]| [a, r, g, b])
        .collect();
    ksni::Icon {
        width: size as i32,
        height: size as i32,
        data,
    }
}

/// What the tray service holds.
struct Item {
    shared: Arc<Mutex<Shared>>,
    report: Report,
    mic_muted: MicMuted,
    /// The microphone when the menu last opened (`None`: not there).
    muted: Option<bool>,
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        APP_ID.into()
    }

    fn title(&self) -> String {
        "Armorium".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        [22, 32, 48, 64].into_iter().map(pixmap).collect()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "Armorium".into(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        (self.report)(Event::Show);
    }

    fn menu_about_to_show(&mut self) {
        let mic = self.shared.lock().ok().and_then(|s| s.mic);
        self.muted = mic.and_then(self.mic_muted);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{CheckmarkItem, StandardItem};
        use ksni::MenuItem;

        let (labels, profiles, active) = match self.shared.lock() {
            Ok(s) => (s.labels.clone(), s.profiles.clone(), s.active),
            Err(_) => (Vec::new(), Vec::new(), -1),
        };
        // "_" would underline the next letter.
        let text = |s: String| s.replace('_', "__");
        let mut m: Vec<MenuItem<Self>> = vec![StandardItem {
            label: text(label(&labels, 0)),
            activate: Box::new(|t: &mut Self| (t.report)(Event::Show)),
            ..Default::default()
        }
        .into()];
        if !profiles.is_empty() {
            m.push(MenuItem::Separator);
            m.push(
                StandardItem {
                    label: text(label(&labels, 3)),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
            for (i, p) in profiles.into_iter().enumerate() {
                m.push(
                    CheckmarkItem {
                        label: text(p),
                        checked: active == i as i32,
                        activate: Box::new(move |t: &mut Self| (t.report)(Event::Profile(i))),
                        ..Default::default()
                    }
                    .into(),
                );
            }
        }
        m.push(MenuItem::Separator);
        m.push(
            CheckmarkItem {
                label: text(label(&labels, 1)),
                enabled: self.muted.is_some(),
                checked: self.muted == Some(true),
                activate: Box::new(|t: &mut Self| (t.report)(Event::MuteMic)),
                ..Default::default()
            }
            .into(),
        );
        m.push(MenuItem::Separator);
        m.push(
            StandardItem {
                label: text(label(&labels, 2)),
                icon_name: "application-exit".into(),
                activate: Box::new(|t: &mut Self| (t.report)(Event::Exit)),
                ..Default::default()
            }
            .into(),
        );
        m
    }

    /// The panel went away (e.g. Plasma restarted): keep the service, the
    /// icon comes back with the panel.
    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        true
    }
}

/// Starts the tray service. Right after sign-in (`wait`) the panel may
/// not be there yet: keep trying for that long.
fn icon(
    shared: Arc<Mutex<Shared>>,
    report: Report,
    mic_muted: MicMuted,
    wait: Duration,
) -> Option<ksni::blocking::Handle<Item>> {
    use ksni::blocking::TrayMethods;

    let until = Instant::now() + wait;
    loop {
        let item = Item {
            shared: shared.clone(),
            report: report.clone(),
            mic_muted,
            muted: None,
        };
        match item.spawn() {
            Ok(h) => return Some(h),
            // No tray on this desktop (yet).
            Err(ksni::Error::Watcher(_)) if Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(500));
            }
            Err(_) => return None,
        }
    }
}

/// The running Linux tray parts.
pub struct Inner {
    icon: Option<ksni::blocking::Handle<Item>>,
    socket: Option<PathBuf>,
    report: Report,
    /// Hotkeys act only while this is set.
    hotkeys_on: Arc<AtomicBool>,
    /// The hotkey thread was started (it can't be stopped, only muted).
    hotkeys_started: AtomicBool,
    /// Id of the last notification, replaced by the next one.
    notified: Arc<AtomicU32>,
}

/// Starts what this desktop offers; never `None` (the socket alone keeps
/// Armorium single).
pub fn spawn(
    shared: Arc<Mutex<Shared>>,
    mic_muted: MicMuted,
    hotkeys: bool,
    wait: Duration,
    report: Report,
) -> Inner {
    let inner = Inner {
        icon: icon(shared, report.clone(), mic_muted, wait),
        socket: listen(report.clone()),
        report,
        hotkeys_on: Arc::new(AtomicBool::new(false)),
        hotkeys_started: AtomicBool::new(false),
        notified: Arc::new(AtomicU32::new(0)),
    };
    if hotkeys {
        inner.hotkeys(true);
    }
    inner
}

impl Inner {
    /// Whether the desktop shows the icon.
    pub fn has_icon(&self) -> bool {
        self.icon.is_some()
    }

    /// The menu's contents changed.
    pub fn refresh(&self) {
        if let Some(h) = &self.icon {
            h.update(|_| {});
        }
    }

    /// Hotkeys on (started the first time) or off.
    pub fn hotkeys(&self, on: bool) {
        self.hotkeys_on.store(on, Ordering::Relaxed);
        if on && !self.hotkeys_started.swap(true, Ordering::Relaxed) {
            let (flag, report) = (self.hotkeys_on.clone(), self.report.clone());
            let _ = std::thread::Builder::new()
                .name("armorium-hotkeys".into())
                .spawn(move || hotkeys::run(flag, report));
        }
    }

    /// A desktop notification (replacing the previous one).
    pub fn balloon(&self, text: String) {
        let last = self.notified.clone();
        std::thread::spawn(move || {
            let Ok(conn) = zbus::blocking::Connection::session() else {
                return;
            };
            let hints: HashMap<&str, zbus::zvariant::Value> = HashMap::new();
            let reply = conn.call_method(
                Some("org.freedesktop.Notifications"),
                "/org/freedesktop/Notifications",
                Some("org.freedesktop.Notifications"),
                "Notify",
                &(
                    "Armorium",
                    last.load(Ordering::Relaxed),
                    "",
                    "Armorium",
                    text.as_str(),
                    Vec::<&str>::new(),
                    hints,
                    3000i32,
                ),
            );
            if let Ok(id) = reply.and_then(|m| m.body().deserialize::<u32>()) {
                last.store(id, Ordering::Relaxed);
            }
        });
    }

    /// Removes the icon and the socket.
    pub fn close(&self) {
        if let Some(h) = &self.icon {
            h.shutdown().wait();
        }
        if let Some(p) = &self.socket {
            let _ = std::fs::remove_file(p);
        }
    }
}

mod hotkeys {
    //! Ctrl+Alt+M / Ctrl+Alt+P: the GlobalShortcuts portal on Wayland, a
    //! key grab on X11.

    use super::{Event, Report, APP_ID, HOTKEYS};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

    /// Event for hotkey `id` (1 microphone, 2 next profile).
    fn event(id: i32) -> Option<Event> {
        match id {
            1 => Some(Event::HotkeyMuteMic),
            2 => Some(Event::HotkeyNextProfile),
            _ => None,
        }
    }

    pub fn run(on: Arc<AtomicBool>, report: Report) {
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland");
        let result = if wayland {
            portal(&on, &report)
        } else if std::env::var_os("DISPLAY").is_some() {
            x11(&on, &report)
        } else {
            Err("no X11 or Wayland session".into())
        };
        if let Err(e) = result {
            report(Event::HotkeysUnavailable(e));
        }
    }

    fn s(e: impl std::fmt::Display) -> String {
        e.to_string()
    }

    const DESKTOP: &str = "org.freedesktop.portal.Desktop";
    const PATH: &str = "/org/freedesktop/portal/desktop";

    /// Calls a portal method that answers with a Request: waits for its
    /// Response and returns the results.
    fn request(
        conn: &Connection,
        n: u32,
        call: impl FnOnce(&str) -> zbus::Result<zbus::Message>,
    ) -> Result<HashMap<String, OwnedValue>, String> {
        let sender = conn
            .unique_name()
            .ok_or("no D-Bus name")?
            .trim_start_matches(':')
            .replace('.', "_");
        let token = format!("armorium{n}");
        let path = format!("{PATH}/request/{sender}/{token}");
        // Subscribe before calling, or the answer may be missed.
        let req = Proxy::new(conn, DESKTOP, path, "org.freedesktop.portal.Request").map_err(s)?;
        let mut answers = req.receive_signal("Response").map_err(s)?;
        call(&token).map_err(s)?;
        let msg = answers.next().ok_or("no answer from the portal")?;
        let (code, results): (u32, HashMap<String, OwnedValue>) =
            msg.body().deserialize().map_err(s)?;
        match code {
            0 => Ok(results),
            1 => Err("not allowed".into()),
            _ => Err("the portal refused".into()),
        }
    }

    fn portal(on: &AtomicBool, report: &Report) -> Result<(), String> {
        let conn = Connection::session().map_err(s)?;
        // xdg-desktop-portal 1.19+: tell it who we are (older ones don't
        // have this; then it guesses).
        let _ = conn.call_method(
            Some(DESKTOP),
            PATH,
            Some("org.freedesktop.host.portal.Registry"),
            "Register",
            &(APP_ID, HashMap::<&str, Value>::new()),
        );
        let gs = Proxy::new(
            &conn,
            DESKTOP,
            PATH,
            "org.freedesktop.portal.GlobalShortcuts",
        )
        .map_err(s)?;
        let created = request(&conn, 1, |token| {
            let opts: HashMap<&str, Value> = HashMap::from([
                ("handle_token", Value::from(token)),
                ("session_handle_token", Value::from("armorium")),
            ]);
            gs.call_method("CreateSession", &(opts,))
        })?;
        // Some portals give the handle as a path, some as a string.
        let handle = created.get("session_handle").ok_or("no session")?;
        let session: OwnedObjectPath =
            match OwnedObjectPath::try_from(handle.try_clone().map_err(s)?) {
                Ok(p) => p,
                Err(_) => {
                    let text: String = handle.try_clone().map_err(s)?.try_into().map_err(s)?;
                    ObjectPath::try_from(text).map_err(s)?.into()
                }
            };
        let names = [
            ("mic", "Mute or unmute the microphone", "CTRL+ALT+m"),
            ("profile", "Load the next profile", "CTRL+ALT+p"),
        ];
        // Listen before binding: a press right after the dialog counts.
        let mut presses = gs.receive_signal("Activated").map_err(s)?;
        request(&conn, 2, |token| {
            let list: Vec<(&str, HashMap<&str, Value>)> = names
                .iter()
                .map(|(id, desc, keys)| {
                    (
                        *id,
                        HashMap::from([
                            ("description", Value::from(*desc)),
                            ("preferred_trigger", Value::from(*keys)),
                        ]),
                    )
                })
                .collect();
            let opts: HashMap<&str, Value> = HashMap::from([("handle_token", Value::from(token))]);
            gs.call_method("BindShortcuts", &(&session, list, "", opts))
        })?;
        for msg in &mut presses {
            let Ok((_, id, _, _)) =
                msg.body()
                    .deserialize::<(OwnedObjectPath, String, u64, HashMap<String, OwnedValue>)>()
            else {
                continue;
            };
            let n = if id == "mic" { 1 } else { 2 };
            if on.load(Ordering::Relaxed) {
                if let Some(e) = event(n) {
                    report(e);
                }
            }
        }
        Ok(())
    }

    fn x11(on: &AtomicBool, report: &Report) -> Result<(), String> {
        use x11rb::connection::Connection as _;
        use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, ModMask};
        use x11rb::protocol::Event as XEvent;

        let (conn, screen) = x11rb::connect(None).map_err(s)?;
        let root = conn.setup().roots[screen].root;
        let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
        let map = conn
            .get_keyboard_mapping(min, max - min + 1)
            .map_err(s)?
            .reply()
            .map_err(s)?;
        let per = usize::from(map.keysyms_per_keycode).max(1);
        // Keysyms of lower-case letters are their ASCII codes.
        let keycode = |vk: u32| {
            let sym = vk + 0x20;
            map.keysyms
                .chunks(per)
                .position(|k| k.first() == Some(&sym))
                .map(|i| min + i as u8)
        };
        let base = ModMask::CONTROL | ModMask::M1;
        let mut codes = Vec::new();
        for (id, vk, name) in HOTKEYS {
            let Some(code) = keycode(vk) else { continue };
            // The grab must also match with Caps Lock and Num Lock on.
            let mut ok = true;
            for extra in [
                ModMask::from(0u16),
                ModMask::LOCK,
                ModMask::M2,
                ModMask::LOCK | ModMask::M2,
            ] {
                ok &= conn
                    .grab_key(
                        true,
                        root,
                        base | extra,
                        code,
                        GrabMode::ASYNC,
                        GrabMode::ASYNC,
                    )
                    .map_err(s)?
                    .check()
                    .is_ok();
            }
            if ok {
                codes.push((code, id));
            } else {
                report(Event::HotkeyTaken(name.to_string()));
            }
        }
        conn.flush().map_err(s)?;
        loop {
            if let XEvent::KeyPress(k) = conn.wait_for_event().map_err(s)? {
                let id = codes
                    .iter()
                    .find(|(c, _)| *c == k.detail)
                    .map(|(_, id)| *id);
                if let (Some(e), true) = (id.and_then(event), on.load(Ordering::Relaxed)) {
                    report(e);
                }
            }
        }
    }
}
