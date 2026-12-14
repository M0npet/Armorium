//! Games: the program whose window is in front (profiles follow it, see
//! [`armorium_engine::profiles`]), the games installed on this PC (to add
//! to a profile) and their icons.
//!
//! Where installed games are found:
//!
//! - **Steam**: `steamapps/libraryfolders.vdf` lists the libraries; each
//!   `steamapps/appmanifest_<id>.acf` has `name` and `installdir` (the game
//!   is in `steamapps/common/<installdir>`). Windows and Linux.
//! - **Epic Games**: `%ProgramData%\Epic\EpicGamesLauncher\Data\Manifests\
//!   *.item` (JSON: `DisplayName`, `InstallLocation`, `LaunchExecutable`).
//! - **GOG**: `HKLM\SOFTWARE\GOG.com\Games\<id>` (32-bit view): `gameName`,
//!   `path`, `exe`.
//! - **Ubisoft Connect**: `HKLM\SOFTWARE\Ubisoft\Launcher\Installs\<id>`
//!   (32-bit view): `InstallDir`.
//! - **Riot**: `%ProgramData%\Riot Games\Metadata\<product>\
//!   <product>.product_settings.yaml`: `product_install_full_path`.
//! - **Battle.net and the EA app** keep their lists in files of their own
//!   (a protobuf database; an encrypted file), so their games are taken
//!   from the Windows list of installed programs (publisher Blizzard /
//!   Electronic Arts, or their uninstaller), where they usually are.
//!
//! A game counts by its folder: any program under it in front loads the
//! profile, so it does not matter which of its programs Steam starts.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// How often the window in front is looked at.
const EVERY: Duration = Duration::from_millis(500);

/// An icon's pixels: width, height and straight (not premultiplied) RGBA.
#[derive(Clone, Debug)]
pub struct Icon {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

/// A game found on this PC.
#[derive(Clone, Debug)]
pub struct Installed {
    /// As its launcher names it.
    pub name: String,
    /// Its main program, if one was found (for the icon).
    pub exe: Option<PathBuf>,
    /// The folder it is installed in.
    pub folder: PathBuf,
    /// The launcher it came from ("Steam", "Epic Games", ...).
    pub from: &'static str,
    /// Its icon, when the program has one.
    pub icon: Option<Icon>,
}

/// Whether the watcher should look; off while profiles don't follow games.
#[derive(Clone, Default)]
pub struct Front(Arc<AtomicBool>);

impl Front {
    /// Looks from now on (`true`) or rests.
    pub fn set(&self, on: bool) {
        self.0.store(on, Ordering::Relaxed);
    }

    fn on(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Starts the watcher; `report` gets the full path of the program in front
/// (empty: none, the desktop) whenever it changes and stays for two looks,
/// on the watcher's thread. Armorium's own window is passed over: opening
/// it while playing keeps the game's profile.
pub fn spawn(front: Front, report: impl Fn(String) + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name("armorium-front".into())
        .spawn(move || {
            let mut look = Looker::new();
            let mut last = String::new();
            let mut seen: Option<String> = None;
            loop {
                std::thread::sleep(EVERY);
                if !front.on() {
                    seen = None;
                    continue;
                }
                let Some(now) = look.front() else {
                    continue;
                };
                if now == last {
                    seen = None;
                } else if seen.as_deref() == Some(now.as_str()) {
                    last = now.clone();
                    seen = None;
                    report(now);
                } else {
                    seen = Some(now);
                }
            }
        });
}

/// A folder for comparing: lower case, `/` between parts, none at the
/// end.
fn folder_key(path: &Path) -> String {
    let key = path.to_string_lossy().to_lowercase().replace('\\', "/");
    key.trim_end_matches('/').to_string()
}

/// Lower-case file name of a path.
fn stem_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

// ---- The window in front ----------------------------------------------

/// Finds the program in front (keeps what it needs between looks).
struct Looker {
    #[cfg(target_os = "linux")]
    x11: Option<x11::Front>,
}

impl Looker {
    fn new() -> Self {
        Self {
            #[cfg(target_os = "linux")]
            x11: x11::Front::open(),
        }
    }

    /// The program in front; `None` for Armorium itself (or when it can't
    /// be told), an empty path for no window.
    #[cfg(windows)]
    #[allow(unsafe_code, clippy::unused_self)]
    fn front(&mut self) -> Option<String> {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId,
        };
        // SAFETY: plain Win32 calls; the buffer is as long as said and the
        // process handle is closed below.
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return Some(String::new());
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == 0 {
                return Some(String::new());
            }
            if pid == std::process::id() {
                return None;
            }
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return None;
            }
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok =
                QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
            CloseHandle(process);
            (ok != 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
        }
    }

    /// The program in front (X11, and X11 windows under Wayland).
    #[cfg(target_os = "linux")]
    fn front(&mut self) -> Option<String> {
        let pid = self.x11.as_mut()?.pid()?;
        if pid == 0 {
            return Some(String::new());
        }
        if pid == std::process::id() {
            return None;
        }
        linux_program(pid)
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    #[allow(clippy::unused_self)]
    fn front(&mut self) -> Option<String> {
        None
    }
}

/// The program of process `pid`: for Wine and Proton games their `.exe`
/// from the command line (`Z:\home\...` becomes `/home/...`), otherwise
/// the file the process runs.
#[cfg(target_os = "linux")]
fn linux_program(pid: u32) -> Option<String> {
    let proc = PathBuf::from(format!("/proc/{pid}"));
    if let Ok(cmd) = std::fs::read(proc.join("cmdline")) {
        for arg in cmd.split(|&b| b == 0).take(3) {
            let arg = String::from_utf8_lossy(arg);
            if arg.to_lowercase().ends_with(".exe") {
                return Some(wine_path(&arg));
            }
        }
    }
    std::fs::read_link(proc.join("exe"))
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}

/// A Wine path on drive Z: as a Linux path; others as they are.
#[cfg(any(target_os = "linux", test))]
fn wine_path(path: &str) -> String {
    match path.get(..2) {
        Some(d) if d.eq_ignore_ascii_case("z:") => path[2..].replace('\\', "/"),
        _ => path.to_string(),
    }
}

#[cfg(target_os = "linux")]
mod x11 {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt, Window};
    use x11rb::rust_connection::RustConnection;

    /// A connection to the X server for `_NET_ACTIVE_WINDOW`.
    pub struct Front {
        conn: RustConnection,
        root: Window,
        active: Atom,
        pid: Atom,
    }

    impl Front {
        pub fn open() -> Option<Self> {
            let (conn, screen) = x11rb::connect(None).ok()?;
            let root = conn.setup().roots.get(screen)?.root;
            let atom = |name: &[u8]| -> Option<Atom> {
                Some(conn.intern_atom(false, name).ok()?.reply().ok()?.atom)
            };
            let active = atom(b"_NET_ACTIVE_WINDOW")?;
            let pid = atom(b"_NET_WM_PID")?;
            Some(Self {
                conn,
                root,
                active,
                pid,
            })
        }

        fn card(&self, window: Window, prop: Atom, kind: AtomEnum) -> Option<u32> {
            let reply = self
                .conn
                .get_property(false, window, prop, kind, 0, 1)
                .ok()?
                .reply()
                .ok()?;
            let value = reply.value32()?.next();
            value
        }

        /// The process of the active window; 0 for none.
        pub fn pid(&mut self) -> Option<u32> {
            let window = self.card(self.root, self.active, AtomEnum::WINDOW)?;
            if window == 0 {
                return Some(0);
            }
            self.card(window, self.pid, AtomEnum::CARDINAL)
        }
    }
}

// ---- Installed games --------------------------------------------------

/// Every game found on this PC, by name; each folder once. Slow (reads
/// the launchers' files and the programs' icons): call off the window's
/// thread.
pub fn installed() -> Vec<Installed> {
    let mut all = Vec::new();
    for root in steam_roots() {
        all.extend(steam_games(&root));
    }
    #[cfg(windows)]
    {
        let data = std::env::var_os("ProgramData")
            .map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from);
        all.extend(epic_games(
            &data.join(r"Epic\EpicGamesLauncher\Data\Manifests"),
        ));
        all.extend(riot_games(&data.join(r"Riot Games\Metadata")));
        all.extend(reg::gog());
        all.extend(reg::ubisoft());
        all.extend(reg::uninstall_list());
    }
    let mut seen: Vec<String> = Vec::new();
    all.retain(|g| {
        let key = folder_key(&g.folder);
        if seen.contains(&key) || !g.folder.is_dir() {
            return false;
        }
        seen.push(key);
        true
    });
    for g in &mut all {
        if g.exe.is_none() {
            g.exe = main_exe(&g.folder, &g.name);
        }
        g.icon = g.exe.as_deref().and_then(|e| icon(e, 32));
    }
    all.sort_by_key(|g| g.name.to_lowercase());
    all
}

/// Steam's folders: from the registry on Windows, the usual places on
/// Linux.
fn steam_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        if let Some(p) = reg::string(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath", 0) {
            roots.push(PathBuf::from(p));
        }
        if let Some(p) = reg::string(
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Valve\Steam",
            "InstallPath",
            reg::VIEW_32,
        ) {
            roots.push(PathBuf::from(p));
        }
        roots.push(PathBuf::from(r"C:\Program Files (x86)\Steam"));
    }
    #[cfg(target_os = "linux")]
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        roots.push(home.join(".local/share/Steam"));
        roots.push(home.join(".steam/steam"));
        roots.push(home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));
    }
    let mut out: Vec<PathBuf> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for r in roots {
        // Linux has links (`~/.steam/steam`); Windows would get `\\?\`.
        #[cfg(not(windows))]
        let r = std::fs::canonicalize(&r).unwrap_or(r);
        let key = folder_key(&r);
        if r.join("steamapps").is_dir() && !seen.contains(&key) {
            seen.push(key);
            out.push(r);
        }
    }
    out
}

/// One token of Valve's text key-values (`"key" "value"`, `{`, `}`).
#[derive(Debug, PartialEq)]
enum Tok {
    Str(String),
    Open,
    Close,
}

/// Splits Valve's text key-values (`libraryfolders.vdf`, `*.acf`).
fn vdf_tokens(text: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => out.push(Tok::Open),
            '}' => out.push(Tok::Close),
            '"' => {
                let mut s = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some(other) => s.push(other),
                            None => {}
                        },
                        c => s.push(c),
                    }
                }
                out.push(Tok::Str(s));
            }
            '/' if chars.peek() == Some(&'/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Every `"key" "value"` pair of a key-values text, with how deep it is
/// (the top block is 1).
fn vdf_pairs(text: &str) -> Vec<(usize, String, String)> {
    let toks = vdf_tokens(text);
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut i = 0;
    while i < toks.len() {
        match &toks[i] {
            Tok::Open => depth += 1,
            Tok::Close => depth = depth.saturating_sub(1),
            Tok::Str(k) => {
                if let Some(Tok::Str(v)) = toks.get(i + 1) {
                    out.push((depth, k.clone(), v.clone()));
                    i += 1;
                }
            }
        }
        i += 1;
    }
    out
}

/// Steam libraries listed under `root` (and `root` itself).
fn steam_libraries(root: &Path) -> Vec<PathBuf> {
    let mut libs = vec![root.to_path_buf()];
    for file in ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"] {
        let Ok(text) = std::fs::read_to_string(root.join(file)) else {
            continue;
        };
        for (depth, k, v) in vdf_pairs(&text) {
            if depth == 2 && k.eq_ignore_ascii_case("path") {
                let p = PathBuf::from(v);
                if !libs.contains(&p) {
                    libs.push(p);
                }
            }
        }
    }
    libs
}

/// Steam's own tools that are not games.
fn steam_tool(app: &str, name: &str) -> bool {
    const IDS: [&str; 2] = ["228980", "1070560"];
    const NAMES: [&str; 4] = [
        "steamworks common redistributables",
        "proton",
        "steam linux runtime",
        "steamvr",
    ];
    let name = name.to_lowercase();
    IDS.contains(&app) || NAMES.iter().any(|n| name.starts_with(n))
}

/// The games of every Steam library under `root`.
fn steam_games(root: &Path) -> Vec<Installed> {
    let mut out = Vec::new();
    for lib in steam_libraries(root) {
        let apps = lib.join("steamapps");
        let Ok(dir) = std::fs::read_dir(&apps) else {
            continue;
        };
        for entry in dir.flatten() {
            let file = entry.file_name().to_string_lossy().to_lowercase();
            if !(file.starts_with("appmanifest_") && file.ends_with(".acf")) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            if let Some(g) = steam_manifest(&apps, &text) {
                out.push(g);
            }
        }
    }
    out
}

/// One `appmanifest_<id>.acf` of the library folder `apps`.
fn steam_manifest(apps: &Path, text: &str) -> Option<Installed> {
    let (mut app, mut name, mut dir) = (String::new(), String::new(), String::new());
    for (depth, k, v) in vdf_pairs(text) {
        if depth != 1 {
            continue;
        }
        match k.to_lowercase().as_str() {
            "appid" => app = v,
            "name" => name = v,
            "installdir" => dir = v,
            _ => {}
        }
    }
    if name.is_empty() || dir.is_empty() || steam_tool(&app, &name) {
        return None;
    }
    Some(Installed {
        name,
        exe: None,
        folder: apps.join("common").join(dir),
        from: "Steam",
        icon: None,
    })
}

/// The Epic Games launcher's manifests in `dir`.
#[cfg_attr(not(windows), allow(dead_code))]
fn epic_games(dir: &Path) -> Vec<Installed> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| stem_of(&e.path()).ends_with(".item"))
        .filter_map(|e| epic_item(&std::fs::read_to_string(e.path()).ok()?))
        .collect()
}

/// One Epic `.item` file; tools (Unreal Engine) and unfinished installs
/// are left out.
fn epic_item(text: &str) -> Option<Installed> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    if v.get("bIsIncompleteInstall")
        .and_then(serde_json::Value::as_bool)
        == Some(true)
    {
        return None;
    }
    if let Some(cats) = v.get("AppCategories").and_then(|c| c.as_array()) {
        if !cats.iter().any(|c| c.as_str() == Some("games")) {
            return None;
        }
    }
    let (name, folder, exe) = (
        s("DisplayName"),
        s("InstallLocation"),
        s("LaunchExecutable"),
    );
    if name.is_empty() || folder.is_empty() {
        return None;
    }
    let folder = PathBuf::from(folder);
    Some(Installed {
        name,
        exe: (!exe.is_empty()).then(|| folder.join(exe)),
        folder,
        from: "Epic Games",
        icon: None,
    })
}

/// Riot's products in `dir` (`Metadata`): VALORANT, League of Legends...
#[cfg_attr(not(windows), allow(dead_code))]
fn riot_games(dir: &Path) -> Vec<Installed> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let product = e.file_name().to_string_lossy().to_string();
        if product.starts_with("Riot Client") || product.starts_with("riot_client") {
            continue;
        }
        let file = e.path().join(format!("{product}.product_settings.yaml"));
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        if let Some(g) = riot_settings(&product, &text) {
            out.push(g);
        }
    }
    out
}

/// One Riot `product_settings.yaml`.
fn riot_settings(product: &str, text: &str) -> Option<Installed> {
    let path = text.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        (k.trim() == "product_install_full_path")
            .then(|| v.trim().trim_matches(['"', '\'']).to_string())
    })?;
    if path.is_empty() {
        return None;
    }
    let base = product.split('.').next().unwrap_or(product);
    let name = match base {
        "valorant" => "VALORANT".to_string(),
        "league_of_legends" => "League of Legends".to_string(),
        "bacon" => "Legends of Runeterra".to_string(),
        "lion" => "2XKO".to_string(),
        _ => Path::new(&path)
            .file_name()
            .map_or_else(|| base.to_string(), |n| n.to_string_lossy().into_owned()),
    };
    Some(Installed {
        name,
        exe: None,
        folder: PathBuf::from(path),
        from: "Riot",
        icon: None,
    })
}

/// Parts of program names that are not the game itself.
const NOT_THE_GAME: [&str; 26] = [
    "unins",
    "crash",
    "report",
    "setup",
    "redist",
    "vcredist",
    "dxsetup",
    "directx",
    "prereq",
    "easyanticheat",
    "eac_",
    "battleye",
    "be_service",
    "uninstall",
    "helper",
    "cefprocess",
    "dotnet",
    "installer",
    "updater",
    "overlay",
    "benchmark",
    "cleanup",
    "vconsole",
    "python",
    "launcher",
    "webhelper",
];

/// Parts of folder names a game's own program isn't in.
const NOT_GAME_FOLDERS: [&str; 7] = [
    "redist",
    "prereq",
    "directx",
    "installer",
    "easyanticheat",
    "battleye",
    "support",
];

/// Words of a name, lower case, letters and digits only, 3+ long.
fn words(name: &str) -> Vec<String> {
    name.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3)
        .map(str::to_lowercase)
        .collect()
}

/// The game's main program in `folder`: an `.exe` near the top that
/// isn't an installer, a crash reporter or anti-cheat; one with a word of
/// the game's name or folder in it first, then the largest. Only for the
/// icon: profiles match the whole folder.
fn main_exe(folder: &Path, name: &str) -> Option<PathBuf> {
    let mut hints = words(name);
    if let Some(f) = folder.file_name() {
        hints.extend(words(&f.to_string_lossy()));
    }
    let mut best: Option<((bool, u64), PathBuf)> = None;
    let mut todo = vec![(folder.to_path_buf(), 0u8)];
    let mut looked = 0usize;
    while let Some((dir, depth)) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            looked += 1;
            if looked > 4000 {
                return best.map(|(_, p)| p);
            }
            let path = e.path();
            let Ok(kind) = e.file_type() else {
                continue;
            };
            let file = stem_of(&path);
            if kind.is_dir() {
                if depth < 3 && !NOT_GAME_FOLDERS.iter().any(|n| file.contains(n)) {
                    todo.push((path, depth + 1));
                }
                continue;
            }
            if !file.ends_with(".exe") || NOT_THE_GAME.iter().any(|n| file.contains(n)) {
                continue;
            }
            let stem = file
                .trim_end_matches(".exe")
                .replace(|c: char| !c.is_alphanumeric(), "");
            let named = hints.iter().any(|h| stem.contains(h.as_str()));
            let score = (named, e.metadata().map_or(0, |m| m.len()));
            if best.as_ref().is_none_or(|(s, _)| score > *s) {
                best = Some((score, path));
            }
        }
    }
    best.map(|(_, p)| p)
}

// ---- The registry (Windows) -------------------------------------------

#[cfg(windows)]
mod reg {
    #![allow(unsafe_code)]

    use super::Installed;
    use std::path::PathBuf;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
        HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY, RRF_RT_REG_EXPAND_SZ,
        RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY, RRF_SUBKEY_WOW6464KEY,
    };

    /// The 32-bit view of the registry (`WOW6432Node`).
    pub const VIEW_32: u32 = 32;
    /// The 64-bit view.
    pub const VIEW_64: u32 = 64;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// A text value; `view` is 0 (as this program sees it), 32 or 64.
    pub fn string(root: HKEY, key: &str, value: &str, view: u32) -> Option<String> {
        let flags = RRF_RT_REG_SZ
            | RRF_RT_REG_EXPAND_SZ
            | match view {
                VIEW_32 => RRF_SUBKEY_WOW6432KEY,
                VIEW_64 => RRF_SUBKEY_WOW6464KEY,
                _ => 0,
            };
        let (key, value) = (wide(key), wide(value));
        let mut buf = vec![0u16; 1024];
        let mut bytes = (buf.len() * 2) as u32;
        // SAFETY: the buffer is `bytes` long; strings are NUL-terminated.
        let r = unsafe {
            RegGetValueW(
                root,
                key.as_ptr(),
                value.as_ptr(),
                flags,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if r != ERROR_SUCCESS {
            return None;
        }
        let n = (bytes as usize / 2).min(buf.len());
        let s = String::from_utf16_lossy(&buf[..n]);
        let s = s.trim_end_matches('\0').trim().to_string();
        (!s.is_empty()).then_some(s)
    }

    /// Names of the keys under `key`.
    pub fn subkeys(root: HKEY, key: &str, view: u32) -> Vec<String> {
        let access = KEY_READ
            | match view {
                VIEW_32 => KEY_WOW64_32KEY,
                VIEW_64 => KEY_WOW64_64KEY,
                _ => 0,
            };
        let key = wide(key);
        let mut h: HKEY = std::ptr::null_mut();
        let mut out = Vec::new();
        // SAFETY: the handle is closed below; the name buffer is `len` long.
        unsafe {
            if RegOpenKeyExW(root, key.as_ptr(), 0, access, &mut h) != ERROR_SUCCESS {
                return out;
            }
            for i in 0.. {
                let mut name = [0u16; 256];
                let mut len = name.len() as u32;
                let r = RegEnumKeyExW(
                    h,
                    i,
                    name.as_mut_ptr(),
                    &mut len,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                if r != ERROR_SUCCESS {
                    break;
                }
                out.push(String::from_utf16_lossy(&name[..len as usize]));
            }
            RegCloseKey(h);
        }
        out
    }

    /// GOG games.
    pub fn gog() -> Vec<Installed> {
        const KEY: &str = r"SOFTWARE\GOG.com\Games";
        subkeys(HKEY_LOCAL_MACHINE, KEY, VIEW_32)
            .into_iter()
            .filter_map(|id| {
                let k = format!(r"{KEY}\{id}");
                let get = |v| string(HKEY_LOCAL_MACHINE, &k, v, VIEW_32);
                let folder = PathBuf::from(get("path")?);
                Some(Installed {
                    name: get("gameName").or_else(|| get("startMenu"))?,
                    exe: get("exe").map(PathBuf::from),
                    folder,
                    from: "GOG",
                    icon: None,
                })
            })
            .collect()
    }

    /// Ubisoft Connect games (named after their folders).
    pub fn ubisoft() -> Vec<Installed> {
        const KEY: &str = r"SOFTWARE\Ubisoft\Launcher\Installs";
        subkeys(HKEY_LOCAL_MACHINE, KEY, VIEW_32)
            .into_iter()
            .filter_map(|id| {
                let k = format!(r"{KEY}\{id}");
                let folder = PathBuf::from(string(HKEY_LOCAL_MACHINE, &k, "InstallDir", VIEW_32)?);
                let name = folder.file_name()?.to_string_lossy().into_owned();
                Some(Installed {
                    name,
                    exe: None,
                    folder,
                    from: "Ubisoft Connect",
                    icon: None,
                })
            })
            .collect()
    }

    /// Battle.net and EA app games from the list of installed programs.
    pub fn uninstall_list() -> Vec<Installed> {
        const KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
        let mut out = Vec::new();
        for (root, view) in [
            (HKEY_LOCAL_MACHINE, VIEW_64),
            (HKEY_LOCAL_MACHINE, VIEW_32),
            (HKEY_CURRENT_USER, 0),
        ] {
            for id in subkeys(root, KEY, view) {
                let k = format!(r"{KEY}\{id}");
                let get = |v| string(root, &k, v, view).unwrap_or_default();
                let (name, folder) = (get("DisplayName"), get("InstallLocation"));
                if name.is_empty() || folder.is_empty() {
                    continue;
                }
                if let Some(from) =
                    super::store_of(&name, &get("Publisher"), &get("UninstallString"))
                {
                    out.push(Installed {
                        name,
                        exe: None,
                        folder: PathBuf::from(folder.trim_matches('"')),
                        from,
                        icon: None,
                    });
                }
            }
        }
        out
    }
}

/// Which launcher an entry of the Windows list of installed programs
/// belongs to, if it is a Battle.net or an EA app game (not the launcher
/// itself).
#[cfg_attr(not(windows), allow(dead_code))]
fn store_of(name: &str, publisher: &str, uninstall: &str) -> Option<&'static str> {
    let (name, publisher, uninstall) = (
        name.to_lowercase(),
        publisher.to_lowercase(),
        uninstall.to_lowercase(),
    );
    let launcher = ["battle.net", "ea app", "origin", "ea desktop"];
    if launcher.contains(&name.as_str()) {
        return None;
    }
    if uninstall.contains("battle.net") || publisher.starts_with("blizzard") {
        Some("Battle.net")
    } else if uninstall.contains("eainstaller")
        || uninstall.contains("ea desktop")
        || publisher.starts_with("electronic arts")
    {
        Some("EA app")
    } else {
        None
    }
}

// ---- Icons ------------------------------------------------------------

/// The icon of program `exe`, about `size` pixels (Windows; none
/// elsewhere).
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn icon(exe: &Path, size: u32) -> Option<Icon> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DestroyIcon, GetIconInfo, PrivateExtractIconsW, HICON, ICONINFO,
    };

    /// The 32-bit pixels of `bmp`, top row first (BGRA).
    unsafe fn bits(bmp: HBITMAP, w: i32, h: i32) -> Option<Vec<u8>> {
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut out = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(std::ptr::null_mut());
        let n = GetDIBits(
            dc,
            bmp,
            0,
            h as u32,
            out.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(std::ptr::null_mut(), dc);
        (n != 0).then_some(out)
    }

    let path: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut handle: HICON = std::ptr::null_mut();
    // SAFETY: plain Win32 calls; every handle made here is freed below.
    unsafe {
        let n = PrivateExtractIconsW(
            path.as_ptr(),
            0,
            size as i32,
            size as i32,
            &mut handle,
            std::ptr::null_mut(),
            1,
            0,
        );
        if n == 0 || n == u32::MAX || handle.is_null() {
            return None;
        }
        let mut info: ICONINFO = std::mem::zeroed();
        let got = GetIconInfo(handle, &mut info) != 0;
        let mut result = None;
        if got && !info.hbmColor.is_null() {
            let mut bm: BITMAP = std::mem::zeroed();
            let ok = GetObjectW(
                info.hbmColor,
                std::mem::size_of::<BITMAP>() as i32,
                (&raw mut bm).cast(),
            ) != 0;
            let (w, h) = (bm.bmWidth, bm.bmHeight);
            if ok && w > 0 && h > 0 && w <= 256 && h <= 256 {
                if let Some(mut px) = bits(info.hbmColor, w, h) {
                    // Old icons have no alpha: the mask says what shows.
                    if px.chunks(4).all(|p| p[3] == 0) {
                        if let Some(mask) = bits(info.hbmMask, w, h) {
                            for (p, m) in px.chunks_mut(4).zip(mask.chunks(4)) {
                                p[3] = if m[0] == 0 { 255 } else { 0 };
                            }
                        }
                    }
                    for p in px.chunks_mut(4) {
                        p.swap(0, 2);
                    }
                    result = Some(Icon {
                        w: w as u32,
                        h: h as u32,
                        rgba: px,
                    });
                }
            }
        }
        if got {
            if !info.hbmColor.is_null() {
                DeleteObject(info.hbmColor);
            }
            if !info.hbmMask.is_null() {
                DeleteObject(info.hbmMask);
            }
        }
        DestroyIcon(handle);
        result
    }
}

#[cfg(not(windows))]
pub fn icon(_exe: &Path, _size: u32) -> Option<Icon> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_files() {
        let lib = r#"
"libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
		"apps"
		{
			"228980"		"0"
		}
	}
	"1"
	{
		"path"		"E:\\SteamLibrary"
		// a comment
	}
}"#;
        let paths: Vec<String> = vdf_pairs(lib)
            .into_iter()
            .filter(|(d, k, _)| *d == 2 && k == "path")
            .map(|(_, _, v)| v)
            .collect();
        assert_eq!(paths, [r"C:\Program Files (x86)\Steam", r"E:\SteamLibrary"]);

        let acf = r#"
"AppState"
{
	"appid"		"730"
	"universe"		"1"
	"name"		"Counter-Strike 2"
	"StateFlags"		"4"
	"installdir"		"Counter-Strike Global Offensive"
	"UserConfig"
	{
		"name"		"not this one"
	}
}"#;
        let apps = Path::new("/lib/steamapps");
        let g = steam_manifest(apps, acf).unwrap();
        assert_eq!(g.name, "Counter-Strike 2");
        assert_eq!(
            g.folder,
            Path::new("/lib/steamapps/common/Counter-Strike Global Offensive")
        );
        let tool = acf
            .replace("\"730\"", "\"228980\"")
            .replace("Counter-Strike 2", "Steamworks Common Redistributables");
        assert!(steam_manifest(apps, &tool).is_none());
    }

    #[test]
    fn epic_riot_and_the_list() {
        let item = r#"{"FormatVersion":0,"bIsIncompleteInstall":false,
            "LaunchExecutable":"nuclearthrone.exe","AppCategories":["public","games","applications"],
            "DisplayName":"Nuclear Throne","InstallLocation":"D:\\Epic Games\\NuclearThrone"}"#;
        let g = epic_item(item).unwrap();
        assert_eq!(g.name, "Nuclear Throne");
        assert_eq!(
            g.exe.unwrap(),
            Path::new(r"D:\Epic Games\NuclearThrone").join("nuclearthrone.exe")
        );
        let engine = item.replace(r#""public","games","applications""#, r#""engines""#);
        assert!(epic_item(&engine).is_none());
        let half = item.replace(
            "\"bIsIncompleteInstall\":false",
            "\"bIsIncompleteInstall\":true",
        );
        assert!(epic_item(&half).is_none());

        let yaml = "product_install_full_path: \"C:/Riot Games/VALORANT/live\"\nproduct_install_root: \"C:/Riot Games\"\n";
        let g = riot_settings("valorant.live", yaml).unwrap();
        assert_eq!(g.name, "VALORANT");
        assert_eq!(g.folder, Path::new("C:/Riot Games/VALORANT/live"));

        assert_eq!(
            store_of("Diablo IV", "Blizzard Entertainment", ""),
            Some("Battle.net")
        );
        assert_eq!(
            store_of(
                "Overwatch",
                "",
                r#""C:\ProgramData\Battle.net\Agent\Blizzard Uninstaller.exe" --lang=enUS --uid=prometheus"#
            ),
            Some("Battle.net")
        );
        assert_eq!(store_of("Battle.net", "Blizzard Entertainment", ""), None);
        assert_eq!(
            store_of("Apex Legends", "Electronic Arts", ""),
            Some("EA app")
        );
        assert_eq!(store_of("7-Zip", "Igor Pavlov", ""), None);
    }

    #[test]
    fn main_program_and_wine_paths() {
        let dir = std::env::temp_dir().join(format!("armorium-games-{}", std::process::id()));
        let bin = dir.join("Game/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(dir.join("unins000.exe"), vec![0u8; 5000]).unwrap();
        std::fs::write(dir.join("Game/UnityCrashHandler64.exe"), vec![0u8; 3000]).unwrap();
        std::fs::write(bin.join("game.exe"), vec![0u8; 2000]).unwrap();
        std::fs::write(bin.join("tool.exe"), vec![0u8; 100]).unwrap();
        assert_eq!(main_exe(&dir, "Some Game"), Some(bin.join("game.exe")));
        // A program named like the game wins over a larger one.
        std::fs::write(bin.join("vengeance.exe"), vec![0u8; 50]).unwrap();
        assert_eq!(main_exe(&dir, "Vengeance"), Some(bin.join("vengeance.exe")));
        // Nothing from a redistributables folder.
        let redist = dir.join("Redistributables");
        std::fs::create_dir_all(&redist).unwrap();
        std::fs::write(redist.join("Big.exe"), vec![0u8; 90_000]).unwrap();
        assert_eq!(main_exe(&dir, "Some Game"), Some(bin.join("game.exe")));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(main_exe(Path::new("/no/such/folder"), "x"), None);

        assert_eq!(
            wine_path(r"Z:\home\mk\Games\osu\osu!.exe"),
            "/home/mk/Games/osu/osu!.exe"
        );
        assert_eq!(wine_path(r"C:\Games\x.exe"), r"C:\Games\x.exe");
    }

    /// Lists what this PC has: `cargo test -p armorium-app print_installed
    /// -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads this PC's launchers"]
    fn print_installed() {
        for g in installed() {
            println!(
                "{:<16} {:<40} {} | exe: {} | icon: {}",
                g.from,
                g.name,
                g.folder.display(),
                g.exe
                    .as_ref()
                    .map_or("-".into(), |e| e.display().to_string()),
                g.icon
                    .as_ref()
                    .map_or("-".into(), |i| format!("{}x{}", i.w, i.h)),
            );
        }
    }

    /// Shows the program in front three times a second for 3 s:
    /// `cargo test -p armorium-app print_front -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads this PC's windows"]
    fn print_front() {
        let mut look = Looker::new();
        for _ in 0..9 {
            println!("{:?}", look.front());
            std::thread::sleep(Duration::from_millis(330));
        }
    }
}
