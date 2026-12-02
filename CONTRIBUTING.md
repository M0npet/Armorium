# Contributing to Armorium

Thanks for helping! The most valuable contribution is **support for a device
you own**. This guide walks through it.

## Ground rules

* **Never ship vendor binaries or code.** Drivers are written from USB
  captures and public documentation. Don't copy code or DLLs from Armoury
  Crate.
* **Never guess at firmware commands.** If something is unknown, return
  `Error::NotImplemented` and document the gap. A wrong vendor request can
  confuse or brick a device.
* **No firmware flashing** in Armorium itself.
* Code, comments and docs are in English so everyone can read them.
* `cargo fmt`, `cargo clippy --all-targets -- -D warnings` and `cargo test`
  must pass (CI checks Windows, Linux and macOS).

## Adding a device

### 1. Capture what the vendor software sends

* **Windows:** install [USBPcap](https://desowin.org/usbpcap/) and
  [Wireshark](https://www.wireshark.org/). Start a capture on the root hub
  your device is on (`USBPcapCMD.exe -d \\.\USBPcapN -A -o capture.pcap`),
  then change one setting at a time in the vendor app, pausing a few seconds
  between changes. Note the time and what you changed.
* **Linux:** `sudo modprobe usbmon`, then capture on `usbmonN` in Wireshark
  while running the vendor software in a Windows VM with USB passthrough.

Write what you learn in `docs/devices/<your-device>.md` — even partial
notes help the next person.

### 2. Reuse a chip protocol if one exists

Look in `crates/armorium-proto`. If your device contains a chip already
there (for example an ENE RGB controller), you only need to implement the
small bus trait it uses (`I2cBus`, ...).

### 3. Write the driver module

Create `crates/armorium-devices/src/<device>/mod.rs`. Use
`rog_theta71` as the template:

1. a `const IDS: &[UsbId]` with your device's USB IDs;
2. a `Driver` struct implementing `DeviceDriver`;
3. a device struct implementing `Device`, returning capability objects
   (`Lighting`, ...);
4. unit tests using `MockBus` or a fake `Transport` that assert the exact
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

The registry tests check that names and USB IDs are unique.

### 5. Open a pull request

Include the device doc, the tests, and say what you tested on real
hardware (OS, firmware version).

## Commit messages

Conventional style: `feat(theta): ...`, `fix(core): ...`, `docs: ...`.
