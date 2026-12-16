# Changelog

All notable changes to Armorium. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions
follow [Semantic Versioning](https://semver.org/) (before 1.0, a minor
version may change settings files or the command line).

## [Unreleased]

## [0.0.6] - 2026-12-16

### Fixed

- The sound engine stays on the ROG Theta by itself. Whether it is on is
  kept for the headset (`HKLM\SOFTWARE\Armorium\Engine\<device>`), not for
  one Windows endpoint, and Armorium checks the headset every 5 seconds:
  plugged into another USB port (a new endpoint), after a driver update
  that put the output's own effects back, or after an update of Armorium,
  the engine goes back on without a click. On by default for the output;
  the switch on the Sound tab and `armorium eq|mic install|remove` keep
  the choice. An endpoint where it fails is left alone (no endless
  restarts of Windows Audio). Backups of endpoints Windows forgot are
  removed.

## [0.0.5] - 2026-12-16

### Changed

- The desktop app is drawn with Armorium's own toolkit (`armorium-ui`)
  instead of Slint: the same tabs, tray, hotkeys, updates and start at
  sign-in, a smaller exe and no Slint licence to carry. The old Slint app
  (`armorium-gui`) is gone.
- The installer ships `armorium-app.exe`. Updating from 0.0.4 or older
  removes `armorium-gui.exe` and points "Start with Windows" at the new
  program, with its settings as they were.

### Added

- First Razer support: `armorium razer` reads and sets lighting effects,
  brightness and per-key frames, game mode and the macro LED on the
  Huntsman V3 Pro (TKL), and DPI, DPI stages, polling rate, sleep timer,
  low-battery level and battery on the DeathAdder V3 Pro, without Razer
  Synapse or a driver of Armorium's own (`armorium-razer`). `--dry-run`
  prints the requests.
- `armorium razer actuation|rapid|continuous-rapid|snap-tap` set the
  actuation point, Rapid Trigger and Snap Tap of the Huntsman V3 Pro;
  `razer tracking` the lift-off and landing distance of the DeathAdder V3
  Pro; `razer mic …` gain, mute, high-pass filter, limiter, auto gain,
  noise gate, peaking light and dial of the Seiren V3 Chroma (its own
  64-byte report).
- Razer devices in the app: a card for each connected Huntsman V3 Pro,
  DeathAdder V3 Pro and Seiren V3 Chroma under the headset, with its own
  page — keyboard lighting (effect, colour, brightness), actuation point,
  Rapid Trigger, continuous Rapid Trigger and Snap Tap for all keys, game
  mode and the macro LED; mouse DPI stages, polling rate, battery, sleep
  timer, low-battery warning and lift-off level; the Seiren's gain, mute,
  low cut, peak light, limiter / auto gain and what its dial turns. The
  app says so when Razer Synapse answers in its place.
- Your own hotkeys are typed into a field that shows the keys as they are
  pressed; text fields have a caret, selection and the clipboard.
- On Linux the window has Armorium's icon in the taskbar.

- Profiles follow the game whose window is in front, not every game that
  runs: Alt+Tab out of a game and its profile goes, come back and it
  returns (`armorium-app`).
- A default profile: it is loaded when no game is in front.
- Ticks for what a profile loads: lighting, sound, microphone.
- Games are added from the ones installed on this PC (Steam, Epic Games,
  GOG, Ubisoft Connect, Riot; Battle.net and EA app games from the
  Windows list of installed programs), with their names and icons; any
  program in a game's folder counts. A program can still be picked or
  typed in.

### Changed

- The profiles file keeps each game as `game=name<TAB>program<TAB>folder`
  and gets `default=` and `parts=` lines; files with the old `games=`
  line are still read.

## [0.0.4] - 2026-12-07

### Fixed

- With the sound engine on, the output played nothing: Windows couldn't
  open any stream on it (`E_NOTIMPL`). The audio engine creates effect
  APOs inside a COM aggregate, and the engine's class factory refused
  that. It now supports aggregation; the microphone engine, which uses
  the same factory, gets the same fix.
- Turning the sound engine on or off sometimes left the PC without
  sound until Windows Audio was started by hand: the service was started
  once, right after the stop, and a slow stop (or two restarts at the
  same moment) made that start fail. It now waits until the service has
  stopped, starts it again with retries until it runs, and two restarts
  take turns.
- If the endpoint doesn't open after the engine went on it (no sound at
  all), the engine is taken off again and its own effects are put back,
  with an error that says so. The same after an update moves the engine
  to a new DLL.
- Two Armoriums could run at once when they were started close together
  (sign-in and a click, a double click, or two through the UAC prompt):
  the one that comes second now shows the first and quits.
- The engine accepted an input and an output with different channel
  counts although it only works in place; it now refuses them, as its
  registration says.
- Sound tab → Output: the mute row was labelled "Вимкнути мікрофон" in
  Ukrainian.

### Added

- `armorium-apo` answers to `IAudioSystemEffects2` (with no named
  effects).
- An optional trace of what Windows asks the engine: create an empty
  `%ProgramData%\Armorium\apo-trace.log` that `audiodg.exe` may write to.
- `cargo run -p armorium-apo --example harness` drives the engine DLL the
  way the audio engine does, without installing it.

## [0.0.3] - 2026-12-07

### Fixed

- Updating from Settings → Updates always failed with "the download is
  damaged": the downloaded installer's checksum was compared with the one
  in `SHA256SUMS.txt` with upper and lower case counting as different.
  Versions 0.0.1 and 0.0.2 can't update themselves because of this;
  install 0.0.3 by hand once.

## [0.0.2] - 2026-12-07

### Added

- The device in the sidebar shows a picture of the headset, its logo lit
  in the lighting colour; your own `icon.png` / `icon-glow.png` in the
  headset folder replace it.

### Fixed

- Turning the sound engine on for an output or a microphone failed with
  "Access is denied" even as Administrator: Armorium asked Windows for more
  rights on the device's effects key than Windows gives Administrators.

## [0.0.1] - 2026-12-07

First public version. One device: the ASUS ROG Theta 7.1 headset
(`0B05:18A9`), on Windows through Realtek's RtsUapx driver.

### Lighting

- Static colour, seven animations driven from the PC (breathe, rainbow,
  wave, cycle, strobe, flicker, starry) and the headset's 13 built-in
  effects; one colour per ear cup.
- Music mode: each ear cup follows its side of what the PC plays.
- Colour correction for the headset's LEDs; a startup colour stored in the
  headset.
- Lights off while the screen is off, the PC is locked or asleep (per
  device), and back at once after waking.

### Sound and microphone (Windows)

- Armorium's own sound engine (an audio processing object): 10-band
  equaliser with presets, bass boost, voice clarity, compressor, virtual
  7.1, reverb, per-channel gain, limiter.
- Microphone chain: noise suppression (RNNoise), noise gate, low cut,
  clarity, compressor, gain, presets; hear yourself.
- Volume, mute and the output format from the app; the engine goes on and
  off per device and gives the device its own effects back.

### Profiles

- Sound and lighting saved together; switched from the app, the tray, a
  hotkey, or automatically while a game runs.

### Desktop app

- Slint app with a device sidebar, a live preview of the headset, Acrylic,
  Mica or solid background; English, Ukrainian and German.
- Tray icon, start with the system, global hotkeys, notifications on
  Windows and Linux (X11 and Wayland); one running copy.
- Runs as Administrator on Windows (asks once through UAC).
- Looks for new releases once a day and updates itself on Windows.

### Driver and firmware (Windows)

- Installs RtsUapx from ASUS Armoury Crate's files on the PC (or a file the
  user picks) after checking its Microsoft signature; removes only its own
  copy.
- Shows the headset's firmware version; writes ASUS's official firmware
  package with ASUS's tool, after backing up the flash.

### Command line

- `armorium` with `theta led`, `eq`, `sound`, `mic`, `profile`, `setup`
  and `firmware` commands; `--dry-run` prints USB requests without a
  device.

### Windows installer

- One exe with the app inside: Start menu entry, Settings → Apps entry,
  silent mode (`/S`), clean uninstall; `SHA256SUMS.txt` with every release.

[Unreleased]: https://github.com/M0npet/armorium/compare/v0.0.4...HEAD
[0.0.4]: https://github.com/M0npet/armorium/compare/v0.0.3...v0.0.4
[0.0.3]: https://github.com/M0npet/armorium/compare/v0.0.2...v0.0.3
[0.0.2]: https://github.com/M0npet/armorium/compare/v0.0.1...v0.0.2
[0.0.1]: https://github.com/M0npet/armorium/releases/tag/v0.0.1
