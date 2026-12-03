# Armorium

Open-source control software for ASUS / ROG peripherals — lighting, audio
and device settings without Armoury Crate. Runs on **Windows, Linux and
macOS**.

> Status: early. The first driver (ROG Theta 7.1) controls the headset's
> lighting (off, reset, effects, colour) on Windows without Armoury Crate.
> See the roadmap below.

## Why

ASUS peripherals are configured through Armoury Crate, which is
Windows-only, heavy, and occasionally refuses to work with a device until it
is "updated". Armorium aims to be what Razer users have with OpenRazer +
Polychromatic: a small, community-maintained tool where anyone who owns a
device can add support for it.

## Supported devices

| Device        | USB ID      | Lighting        | EQ  | Gain |
|---------------|-------------|-----------------|-----|------|
| ROG Theta 7.1 | `0B05:18A9` | off / reset / effects / colour on Windows | — | — |

Your device is not here? See [CONTRIBUTING.md](CONTRIBUTING.md) — adding one
is a single Rust module.

## Building

Requires Rust 1.80 or newer (<https://rustup.rs>).

```sh
cargo build --release
./target/release/armorium drivers
./target/release/armorium theta led off --dry-run   # print the USB requests only
./target/release/armorium theta led modes
./target/release/armorium theta led effect static --dry-run
./target/release/armorium theta led color 255 0 64 --save --dry-run
```

On Windows, run `armorium theta led ...` from an elevated prompt. It
talks to the headset through Realtek's RtsUapx driver (signed by
Microsoft), which ASUS Armoury Crate installs as the `RtsUapx` service;
Armoury Crate itself does not need to run. See
[`crates/armorium-rtsuapx`](crates/armorium-rtsuapx/src/lib.rs).

### Desktop app

```sh
cargo run --release -p armorium-gui            # elevated prompt on Windows
cargo run --release -p armorium-gui -- --demo  # no headset needed
```

The app (Slint, needs Rust 1.95+) has a Synapse-style sidebar and a
Lighting page with a live preview of both ear cups, the PC-driven
animations, the headset's own effects, a colour picker, speed and
brightness. On Linux it builds with `libfontconfig-dev` and
`libxkbcommon-dev` installed.

## Project layout

```
crates/
  armorium-core     device model (traits), no dependencies, no I/O
  armorium-proto    reusable chip protocols (ENE RGB, ...) + mock buses
  armorium-devices  one module per device + the driver registry
  armorium-rtsuapx  Windows back end (Realtek RtsUapx driver)
  armorium-cli      the `armorium` command
  armorium-gui      the desktop app (Slint)
docs/
  ARCHITECTURE.md  how the pieces fit together
  devices/         what is known about each device's protocol
```

## Roadmap

1. USB back end for Linux/macOS (see
   [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#platforms)).
2. ROG Theta 7.1: name the effects and their speeds, then gain.
3. Desktop app: equaliser (Equalizer APO), tray icon.
4. Background service: turn lighting off when the screen sleeps.

## License

MIT — see [LICENSE](LICENSE). Armorium is not affiliated with ASUS; "ASUS"
and "ROG" are trademarks of ASUSTeK Computer Inc. and are used only to name
the hardware this software works with.
