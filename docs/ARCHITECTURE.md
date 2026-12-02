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

## Full stack (project decision, 2026-12)

Armorium owns the whole chain: no ASUS software, no vendor drivers, no
inbox class drivers where we can replace them.

```
 app            Armorium (CLI / Slint GUI)
 OS driver      Armorium driver per OS (Windows kernel driver, Linux
                kernel module, macOS DriverKit extension)
 USB            our descriptors (audio + a dedicated control interface)
 firmware       Armorium firmware for the device's MCU (Theta: ALC4020/8051)
 chips          codec / amplifiers / ENE lighting, driven over I²C
```

* **Firmware first.** It defines the USB interface every driver talks to,
  so the control interface (lighting, EQ, gain, settings saved in flash) is
  designed in firmware, not inherited from Realtek's Extension Unit
  protocol. The Realtek XU path (`armorium_proto::rtk_xu`) stays as the way
  to drive devices that still run stock firmware.
* **Bootloader and the flash update area are never modified**, so a bad
  image can always be reflashed. A device is only flashed once its recovery
  path is known.

### Driver signing

Armorium drivers are not signed by Microsoft; users install them at their
own risk. On Windows an unsigned (or self-signed) kernel driver only loads
with `bcdedit /set testsigning on`, which requires Secure Boot to be off.
Some kernel anti-cheats (Riot Vanguard, BattlEye, ...) refuse to run in
test-signing mode. The installer must say this before installing.

## Platforms

| Platform | Planned back end | Notes |
|----------|------------------|-------|
| Linux    | own kernel module; `rusb` for the control interface | Needs a udev rule for non-root access. |
| macOS    | own DriverKit extension; `rusb` for the control interface | To be verified. |
| Windows  | own kernel driver | Unsigned → test-signing mode (see above). |

Platform back ends will be added as separate crates
(`armorium-usb`, ...) behind the `Transport` trait.
