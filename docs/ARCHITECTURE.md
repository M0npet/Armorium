# Architecture

Armorium is a Cargo workspace. Each crate is one layer that can be read and
tested on its own; only the front ends and the platform crates touch the
operating system.

```
 front ends       armorium-gui (Slint app)        armorium-cli (`armorium`)
                        │                                │
 device layer     armorium-devices::DRIVERS ── finds a driver by USB ID
                  rog_theta71, ...         implement Device / Lighting / ...
                        │
 chip protocols   armorium-proto::ene      ENE RGB controller over I2cBus
                        │
 transport        armorium_core::Transport          USB control requests
                        │
 platform         armorium-rtsuapx         Windows: Realtek's RtsUapx driver

 sound            armorium-eq, armorium-voice     pure DSP, no I/O
                  armorium-apo             the DSP inside Windows' audio engine
                  armorium-engine          installs the APO, files, profiles,
                                           volume, loopback, monitoring
 setup            armorium-setup           RtsUapx and firmware packages
                  armorium-installer       Windows installer and updater
```

## Crates

| Crate | What it is | OS access |
|---|---|---|
| `armorium-core` | Device model: `Device`, `Lighting`, `Transport`, `Error`, colours and the animation maths (`anim`). No dependencies. | none |
| `armorium-proto` | Chip protocols written against small bus traits (`ene` for the ENE RGB controller, `rtk_xu` for Realtek's extension unit), with mock buses for tests. | none |
| `armorium-devices` | One module per device and the driver registry `DRIVERS`. | none |
| `armorium-rtsuapx` | `Transport` for Windows through the RtsUapx filter driver (`wire` builds the requests and is tested on every OS). | Windows |
| `armorium-eq` | Equaliser and sound effects: settings, filter design (RBJ biquads), real-time processors. | none |
| `armorium-voice` | Microphone chain: low cut, RNNoise, gate, clarity, compressor, gain. | none |
| `armorium-apo` | `armorium_apo.dll`, a COM audio processing object that runs `armorium-eq` on outputs and `armorium-voice` on microphones inside `audiodg.exe`. | Windows |
| `armorium-engine` | Puts the APO on an endpoint and takes it off again (with a backup of the endpoint's own effects), reads and writes the settings files, profiles, volume and mute, output format, WASAPI loopback and monitoring. | Windows; the file formats everywhere |
| `armorium-setup` | Finds RtsUapx inside ASUS's `R2Clib64*.dll`, checks and installs it as a service; reads official ASUS firmware packages and runs ASUS's tool to write them. | Windows; parsing everywhere |
| `armorium-cli` | The `armorium` command. | through the crates above |
| `armorium-gui` | The desktop app. | Windows and Linux desktop APIs |
| `armorium-ui` | Our own small UI toolkit (window, software drawing, text, frame model, one-line text editing, the clipboard on Windows). It is replacing Slint. | winit, softbuffer, tiny-skia, cosmic-text |
| `armorium-app` | The desktop app on `armorium-ui`. It takes over from `armorium-gui` tab by tab: the device header (with its profile menu: load, save, new, manage), the Lighting tab (with the headset, built in or your own from the `headset` folder), the Sound, Microphone and Device tabs (profiles: the game in front, a default profile, what each loads, games picked from the launchers' lists with their icons; driver and firmware) and the Settings page (language, window background, animated window glow, interface size, headset picture, tray, start at sign-in and your own hotkeys, updates) so far; it also lives in the tray (menu, hotkeys, hiding instead of closing, `--tray`) and keeps to one running copy. Shares the modules that don't draw (lighting model, settings, device thread, music, power events, looking for updates, the tray, the hotkeys and start at sign-in) with `armorium-gui` until that crate goes. | armorium-ui |
| `armorium-installer` | `armorium-installer.exe` (installs, updates, uninstalls) and `armorium-pack` (appends the app to it as a zip). | Windows |

## Rules that keep it portable and testable

1. **Drivers never call the OS.** They use `Transport` (or a bus trait on
   top of it), so one driver works with every platform back end.
2. **Chip protocols are separate from devices.** The ENE controller is in
   motherboards, graphics cards, memory and headsets; its register logic is
   written once in `armorium-proto`.
3. **Every byte is tested.** Mock buses and fake transports record what a
   driver sends; tests compare it with captured traffic.
4. **DSP has no I/O.** `armorium-eq` and `armorium-voice` are plain Rust
   that the tests drive with generated signals; neutral settings leave the
   samples bit for bit unchanged.
5. **Windows code is fenced.** Everything that calls Win32 or COM is behind
   `cfg(windows)` in its own module; `unsafe` is denied in the workspace and
   allowed only in those modules, each block with a `// SAFETY:` comment.

## The desktop app

`armorium-gui` is one Slint window (`ui/app.slint`, the tabs in
`ui/tabs/`). `main.rs` builds the shared `App` state and wires each area;
each area lives in its own module:

| Module | Area |
|---|---|
| `lighting`, `model`, `music`, `power` | Lighting tab, preview, music analysis, lights off while away |
| `eq`, `sound`, `mic`, `endpoint` | Sound and Microphone tabs (Windows' side through `armorium-engine`) |
| `profiles`, `games` | Profiles and switching them for games |
| `setup` | Device → Driver and firmware |
| `settings`, `picture` | `gui.txt`, your own headset picture |
| `window`, `desktop`, `tray`, `tray_linux`, `autostart`, `hotkey` | Window chrome, tray, autostart, hotkeys |
| `connection`, `elevate` | Connecting to the headset, running as Administrator |
| `update`, `release` | Looking for and installing new releases |
| `worker`, `timer` | The device thread |

The UI thread never waits on a device. Work that blocks runs on named
threads and reports back with `slint::invoke_from_event_loop`:

| Thread | Job |
|---|---|
| `armorium-device` | Owns the headset. Gets `Command`s over a channel, sends lighting frames (30 per second, timed with a high-resolution waitable timer on Windows), reopens the headset after sleep. |
| `armorium-music` | Captures what the PC plays (WASAPI loopback, or `parec` / `pw-record` on Linux) while the lighting follows the music; publishes two levels in atomics. |
| `armorium-games` | Every 2 seconds, looks for the games named in profiles. |
| `armorium-power` | Screen, lock and sleep notifications (Windows). |
| `armorium-tray` | Windows: tray icon, its menu and the hotkeys (a hidden window and its messages). |
| `armorium-hotkeys` | Linux: hotkeys through the GlobalShortcuts portal (Wayland) or X11. The tray icon is a D-Bus StatusNotifierItem (`ksni`). |
| `armorium-monitor` | Plays the microphone back to the headset ("Hear yourself"). |
| `armorium-instance` | Lets a second start show the running window (Linux socket). |

Nothing is drawn while the window is minimised or in the tray. Timers that
only watch for changes tick a few times a second; the preview runs at 30
frames per second only while something moves, and only the lit parts of
the headset picture are repainted.

## The sound engine (Windows)

Windows applies effects to an output or a microphone through audio
processing objects (APOs) listed in the endpoint's registry key. Armorium
ships its own APO, `armorium_apo.dll`, with two COM classes: "Armorium
Equalizer" for outputs and "Armorium Microphone" for microphones.

1. **Install** (`armorium-engine`, as Administrator): copy the DLL to
   `%ProgramFiles%\Armorium` under a name with a hash of its contents,
   register the classes, back up the endpoint's own effect (for example
   ASUS's noise cancelling) to `HKLM\SOFTWARE\Armorium\EngineBackup`, put
   Armorium's class in its place with the path of the settings file, and
   restart the Windows Audio service. **Remove** restores the backup.
2. **Settings** are text files in `%ProgramData%\Armorium\eq`
   (`<device>.txt` for the output, `<device>-mic.txt` for the microphone,
   `<device>-profiles.txt`). The app and the CLI write them; the APO
   watches its file (thread `armorium-settings-watch`) and picks changes up
   within 100 ms.
3. **Processing** happens in `audiodg.exe` on the real-time audio thread:
   samples are float32, changed in place, with no allocation and no
   blocking (the audio thread only tries the settings lock). Panics are
   caught at the COM boundary.

The installer switches installed endpoints over to a new DLL on updates and
takes the engine off everything on uninstall.

## Driver and firmware (Windows)

The ROG Theta 7.1 runs Realtek's USB audio firmware, so `usbaudio.sys` owns
it and programs can't send it control requests. Realtek's **RtsUapx**
filter driver (signed by Microsoft) forwards USB requests from user space;
ASUS Armoury Crate installs it. `armorium-rtsuapx` uses it as a `Transport`.

Armorium never ships or downloads ASUS or Realtek files.
`armorium-setup` finds RtsUapx inside `R2Clib64*.dll` from Armoury Crate on
the PC (or a file the user picks), checks the Microsoft signature and
installs it as a service, marking it as installed by Armorium so that only
that copy is ever removed. Firmware updates take an official ASUS package
named by the user, back up the flash, write it with ASUS's own tool and
verify it.

## Settings and data

| What | Where |
|---|---|
| App settings (`gui.txt`), your headset picture | `%APPDATA%\Armorium` on Windows, `~/.config/armorium` elsewhere |
| Sound engine settings and profiles | `%ProgramData%\Armorium\eq` |
| Setup marker, firmware backups, install log | `%ProgramData%\Armorium\setup` |
| Program | `%ProgramFiles%\Armorium` |

All of them are plain text (mostly `key=value` lines), so they can be read
and fixed by hand.

## Errors

Libraries return their own error types (`armorium_core::Error`,
`profiles::Error`, `firmware::PackageError`) or `std::io::Error` where the
error comes from the OS; every public function that can fail documents when
in an `# Errors` section. The front ends turn errors into text for the
user: the CLI prints them, the app shows them as toasts. Bad input from
devices, files or the user is an error, not a panic; the few `expect`s
left are for broken invariants and say so in a `# Panics` section.

## Platforms

| Platform | Device access | Sound |
|---|---|---|
| Windows | `armorium-rtsuapx` (stock firmware) | own APO |
| Linux | planned: lighting through an OpenRGB driver for the headset | planned: PipeWire filter chains |
| macOS | not yet | not planned |

Armorium ships no kernel driver: on Windows, Microsoft loads only kernel
drivers it has signed, and test-signing breaks kernel anti-cheats. A later
option is firmware patches on top of ASUS's (never touching the boot loader
or the flash update area, so the headset can always be reflashed), first
tried in an emulator.
