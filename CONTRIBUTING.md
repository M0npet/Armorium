# Contributing to Armorium

Thanks for helping! Bug reports, translations and code are all welcome. The
most valuable contribution is **support for a device you own**; the second
half of this guide walks through it.

## Ground rules

* **Never add vendor binaries or code.** No DLLs, drivers, firmware images
  or decompiled code from ASUS, Realtek or anyone else, not even in tests.
  Drivers are written from USB captures and public documentation.
* **Never guess at device commands.** If something is unknown, return
  `Error::NotImplemented` and document the gap. A wrong vendor request can
  confuse or brick a device.
* **Firmware is written only from the vendor's official package, with the
  vendor's tool**, after a backup and with the user's confirmation (see
  `armorium-setup`). Armorium doesn't patch or build firmware.
* Code, comments, commit messages and docs are in English.

## Building

Rust 1.95 or newer for the app (1.80 for the libraries and the CLI).

* **Windows:** the MSVC build tools with the Windows SDK. The app, the CLI
  and the sound engine need an elevated prompt to talk to devices.
* **Linux:** `libfontconfig-dev` and `libxkbcommon-dev` (Debian/Ubuntu
  names).

```sh
cargo run -p armorium-app -- --demo    # the app without a headset
cargo run -p armorium-cli -- help      # the command line
```

`--dry-run` on the `theta led` commands prints the USB requests instead of
sending them, with no device and no Administrator rights.

## Checks

CI runs these on Linux and Windows; please run them before a pull request:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --workspace \
    --exclude armorium-app --exclude armorium-cli --exclude armorium-installer
```

The lints are set once for the whole workspace in the root `Cargo.toml`
(`[workspace.lints]`): `unsafe` is denied except in the modules that call
Windows or C, every public item has docs, and every public function that
can fail or panic says when in `# Errors` / `# Panics`. Windows-only code
is checked by the Windows CI job; on Windows you can run the same with
`cargo clippy --release -p armorium-app -p armorium-ui -p armorium-apo -p armorium-cli
-p armorium-engine -p armorium-setup -p armorium-installer`.

Style that the lints don't catch:

* Name constants with their unit (`STORE_PAUSE: Duration`, `MAX_DB`), not
  bare numbers in the code.
* Each file starts with `//!`: what it is for and how it works.
* Every `unsafe` block has a `// SAFETY:` comment.
* Code on the audio thread (`armorium-apo`, the `process` functions in
  `armorium-eq` and `armorium-voice`) doesn't allocate, lock or block.

## Translations

The app's texts are in `crates/armorium-app/lang/<code>/LC_MESSAGES/armorium-app.po`
(English is the key). See [the translations guide](crates/armorium-app/lang/README.md)
to fix a translation or add a language.

## Adding a device

### 1. Capture what the vendor software sends

* **Windows:** install [USBPcap](https://desowin.org/usbpcap/) and
  [Wireshark](https://www.wireshark.org/). Start a capture on the root hub
  your device is on (`USBPcapCMD.exe -d \\.\USBPcapN -A -o capture.pcap`),
  then change one setting at a time in the vendor app, pausing a few seconds
  between changes. Note the time and what you changed.
* **Linux:** `sudo modprobe usbmon`, then capture on `usbmonN` in Wireshark
  while running the vendor software in a Windows VM with USB passthrough.

Write what you learn in `docs/devices/<your-device>.md`; even partial notes
help the next person. [The ROG Theta 7.1 notes](docs/devices/rog-theta-7.1.md)
are an example.

### 2. Reuse a chip protocol if one exists

Look in `crates/armorium-proto`. If your device contains a chip already
there (for example an ENE RGB controller), you only implement the small bus
trait it uses (`I2cBus`, ...).

### 3. Write the driver module

Create `crates/armorium-devices/src/<device>/mod.rs`, with `rog_theta71` as
the template:

1. a `const IDS: &[UsbId]` with your device's USB IDs;
2. a `Driver` struct implementing `DeviceDriver`;
3. a device struct implementing `Device`, returning capability objects
   (`Lighting`, ...);
4. unit tests with `MockBus` or a fake `Transport` that assert the exact
   bytes sent.

### 4. Register it

Add the module to `crates/armorium-devices/src/lib.rs`:

```rust
pub mod your_device;

pub static DRIVERS: &[&dyn DeviceDriver] = &[
    &rog_theta71::Driver,
    &your_device::Driver,
];
```

The registry tests check that names and USB IDs are unique. To show the
device in the app: the app drives one device today (`LIGHT_DEVICE` in
`crates/armorium-app/src/main.rs`); a list of devices in the sidebar comes
with the next devices.

### 5. Open a pull request

Include the device notes and the tests, and say what you tried on real
hardware (OS, firmware version).

## Commits and pull requests

* Conventional commit messages: `feat(theta): ...`, `fix(gui): ...`,
  `perf: ...`, `docs: ...`. The body says why, not only what.
* One topic per pull request; add a line to `CHANGELOG.md` under
  "Unreleased" for anything a user would notice.
* Security problems: see [SECURITY.md](SECURITY.md), not a public issue.
