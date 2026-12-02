# Architecture

```
 front ends        armorium-cli            (GUI: Slint, planned)
                        │
 registry          armorium-devices::DRIVERS ── finds a DeviceDriver by USB ID
                        │
 device drivers    rog_theta71, ...       implement Device / Lighting / ...
                        │
 chip protocols    armorium-proto::ene     written against I2cBus, ...
                        │
 transport         armorium_core::Transport   USB control transfers
                        │
 platform          libusb / hidapi / OS-specific back ends (planned)
```

## Rules that keep it portable and testable

1. **Drivers never call the OS.** They only use `Transport` (or a bus trait
   built on it). Platform code lives in back ends, so one driver works on
   every OS.
2. **Chip protocols are separate from devices.** The ENE RGB controller
   appears in motherboards, GPUs, RAM and headsets; its register logic is
   written once in `armorium-proto`.
3. **Every byte is unit-tested.** `MockBus` and fake transports record what
   a driver sends; tests compare it with captured traffic.
4. **`armorium-core` has no dependencies.** It is the stable contract between
   drivers and front ends.

## Platforms

| Platform | Planned back end | Notes |
|----------|------------------|-------|
| Linux    | libusb (`rusb`)  | Device-recipient vendor control transfers on endpoint 0 are expected to work without detaching `snd-usb-audio` — to be verified on hardware. Needs a udev rule for non-root access. |
| macOS    | libusb (`rusb`)  | To be verified on hardware. |
| Windows  | open question    | Audio devices are bound to `usbaudio.sys`, and libusb cannot open a device without a WinUSB/libusbK driver. Options being evaluated: HID interface (if the firmware accepts it), a filter driver, or the device's existing vendor driver when installed. |

Platform back ends will be added as separate crates
(`armorium-usb`, ...) behind the `Transport` trait.
