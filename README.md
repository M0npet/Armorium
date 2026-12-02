# Armorium

Open-source control software for ASUS / ROG peripherals — lighting, audio
and device settings without Armoury Crate. Runs on **Windows, Linux and
macOS**.

> Status: early. The architecture and the first driver (ROG Theta 7.1) are
> in place; talking to real hardware needs the first USB back end. See the
> roadmap below.

## Why

ASUS peripherals are configured through Armoury Crate, which is
Windows-only, heavy, and occasionally refuses to work with a device until it
is "updated". Armorium aims to be what Razer users have with OpenRazer +
Polychromatic: a small, community-maintained tool where anyone who owns a
device can add support for it.

## Supported devices

| Device        | USB ID      | Lighting        | EQ  | Gain |
|---------------|-------------|-----------------|-----|------|
| ROG Theta 7.1 | `0B05:18A9` | logic + USB framing done, OS back end pending | — | — |

Your device is not here? See [CONTRIBUTING.md](CONTRIBUTING.md) — adding one
is a single Rust module.

## Building

Requires Rust 1.80 or newer (<https://rustup.rs>).

```sh
cargo build --release
./target/release/armorium drivers
```

## Project layout

```
crates/
  armorium-core     device model (traits), no dependencies, no I/O
  armorium-proto    reusable chip protocols (ENE RGB, ...) + mock buses
  armorium-devices  one module per device + the driver registry
  armorium-cli      the `armorium` command
docs/
  ARCHITECTURE.md  how the pieces fit together
  devices/         what is known about each device's protocol
```

## Roadmap

1. USB back end (libusb on Linux/macOS; Windows strategy in
   [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#platforms)).
2. ROG Theta 7.1: capture USB→I²C framing, map colour registers, then EQ /
   gain.
3. GUI with [Slint](https://slint.dev) and a tray icon.
4. Background service: turn lighting off when the screen sleeps.

## License

MIT — see [LICENSE](LICENSE). Armorium is not affiliated with ASUS; "ASUS"
and "ROG" are trademarks of ASUSTeK Computer Inc. and are used only to name
the hardware this software works with.
