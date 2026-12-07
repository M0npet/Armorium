# Armorium

Open-source control software for ASUS / ROG peripherals: lighting, sound,
microphone and device settings without Armoury Crate. Written in Rust, with
a Slint desktop app, a command-line tool and a Windows installer.

![Lighting](docs/images/lighting.png)

> **Status: early (0.0.1).** One device so far, the ROG Theta 7.1 headset.
> Lighting is tested on real hardware. The sound engine (equaliser,
> effects, microphone) is written and unit-tested, but it has not yet been
> heard on a real headset. Expect rough edges and
> [report them](https://github.com/M0npet/armorium/issues).

## Why

ASUS peripherals are set up through Armoury Crate, which runs only on
Windows, is heavy, and sometimes won't work with a device until it has been
"updated". Armorium aims to be for ASUS what OpenRazer and Polychromatic are
for Razer: a small, community-maintained tool that anyone who owns a device
can add support for.

## What it does

| | ROG Theta 7.1 (`0B05:18A9`) |
|---|---|
| **Lighting** | Static colour, 7 animations driven from the PC (breathe, rainbow, wave, cycle, strobe, flicker, starry), lighting that follows the music, the headset's 13 built-in effects, one colour per ear cup, colour correction for its LEDs, a startup colour stored in the headset. Lights off while the screen is off, the PC is locked or asleep. |
| **Sound** (Windows) | 10-band equaliser with presets, bass boost, voice clarity, compressor, virtual 7.1, reverb, per-channel gain, volume, output format. Runs in Armorium's own sound engine inside Windows' audio service. |
| **Microphone** (Windows) | Noise suppression (RNNoise), noise gate, low cut, clarity, compressor, gain, presets, level and mute, hearing yourself. |
| **Profiles** | Sound and lighting saved together, switched by hand, from the tray or a hotkey, or automatically while a game runs. |
| **Driver and firmware** (Windows) | Installs Realtek's RtsUapx driver from ASUS files already on the PC; shows the firmware version and writes ASUS's official firmware package with ASUS's own tool, after backing up the flash. |
| **Desktop** | Tray icon, start with the system, global hotkeys, notifications; English, Ukrainian and German. |

Platforms:

| | Windows 10/11 | Linux | macOS |
|---|---|---|---|
| App, tray, autostart, hotkeys | yes | yes (X11 and Wayland) | app only |
| Headset lighting | yes | not yet (planned through OpenRGB) | not yet |
| Sound engine, microphone | yes | not yet (planned through PipeWire) | no |
| Installer, automatic updates | yes | build from source | build from source |

Your device is not here? See [CONTRIBUTING.md](CONTRIBUTING.md): a device
is one Rust module.

![Sound](docs/images/sound.png)

## Install (Windows)

Download `Armorium-Setup-<version>-x64.exe` from
[Releases](https://github.com/M0npet/armorium/releases) and run it. The
installer isn't code-signed yet, so Windows SmartScreen may warn about it;
`SHA256SUMS.txt` next to it has its checksum.

Armorium runs as Administrator: Windows only lets elevated programs talk to
the headset and change the audio engine. Settings → Updates looks for a new
release once a day and installs it for you. To remove Armorium, use
Settings → Apps; this takes the sound engine off every device and gives
them their own effects back.

**Armorium ships no ASUS or Realtek files and downloads nothing from
ASUS.** The headset is reached through Realtek's RtsUapx driver (signed by
Microsoft), which Armoury Crate installs. If it is missing, Device → Driver
and firmware takes it from Armoury Crate's files on the PC (or a file you
pick), checks its signature and installs it; Armoury Crate can be removed
afterwards.

## Build from source

Rust 1.95 or newer (<https://rustup.rs>). Windows needs the MSVC build tools;
Linux needs `libfontconfig-dev` and `libxkbcommon-dev` (Debian/Ubuntu names).

```sh
cargo run --release -p armorium-gui -- --demo   # the app, no headset needed
cargo run --release -p armorium-gui             # the app (elevated prompt on Windows)
cargo build --release -p armorium-cli           # the `armorium` command
./target/release/armorium help
./target/release/armorium theta led color 255 0 64 --dry-run   # prints the USB requests only
```

The Windows installer:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\package.ps1   # dist\Armorium-Setup-<version>-x64.exe
```

Pushing a tag `vX.Y.Z` (the version in `Cargo.toml`) builds the installer on
GitHub Actions and publishes it as a release.

## Documentation

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): how the crates, threads and
  the sound engine fit together.
- [docs/devices/rog-theta-7.1.md](docs/devices/rog-theta-7.1.md): what is
  known about the headset's protocol.
- [CONTRIBUTING.md](CONTRIBUTING.md): building, checks, translations,
  adding a device.
- [CHANGELOG.md](CHANGELOG.md), [SECURITY.md](SECURITY.md).

## Roadmap

1. Test the sound engine and the microphone chain on real hardware.
2. Linux: headset lighting (OpenRGB), equaliser and microphone (PipeWire).
3. ROG Theta 7.1: names and speeds of the built-in effects, an effect
   editor.
4. More ASUS devices.

## License

MIT, see [LICENSE](LICENSE). The licences of the libraries and fonts
Armorium uses are listed in `THIRD-PARTY-LICENSES.txt`, which comes with
every release. The app is built with [Slint](https://slint.dev) under its
Royalty-free License 2.0 (attribution in Settings → About).

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev)

Armorium is not affiliated with or endorsed by ASUS. ASUS, ROG and their
logos are trademarks of ASUSTeK Computer Inc. and are used only to name the
hardware Armorium works with.
