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
 OS driver      Linux kernel module, macOS DriverKit extension;
                Windows: inbox winusb.sys + USB Audio (no own driver)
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

### Driver signing and Windows

Armorium ships no Windows kernel driver. Microsoft only loads kernel
drivers it has signed (attestation needs an EV certificate), and unsigned
ones need test-signing mode with Secure Boot off, which breaks kernel
anti-cheats (Riot Vanguard, BattlEye, ...). Instead, on Windows:

* the firmware's control interface reports the `WINUSB` compatible ID
  through Microsoft OS 2.0 descriptors, so Windows binds its own
  `winusb.sys` with no INF and no signing, and Armorium talks to it from
  user space;
* audio streams through the inbox USB Audio class driver. It only moves
  samples: EQ, gain and lighting run in the device firmware/DSP.

Linux and macOS get Armorium's own drivers (kernel module, DriverKit
extension).

## Platforms

| Platform | Planned back end | Notes |
|----------|------------------|-------|
| Linux    | own kernel module; `rusb` for the control interface | Needs a udev rule for non-root access. |
| macOS    | own DriverKit extension; `rusb` for the control interface | To be verified. |
| Windows  | WinUSB (user space) + inbox USB Audio | No kernel driver, no signing (see above). |
| Windows, stock firmware | `armorium-rtsuapx` (done) | Realtek's RtsUapx driver, signed by Microsoft, already installed by Armoury Crate. Not shipped by Armorium. |

Platform back ends are separate crates behind the `Transport` trait
(`armorium-rtsuapx` today, `armorium-usb` for Linux/macOS next).

### Windows with stock firmware

Until a device runs Armorium firmware with its own WinUSB interface,
`usbaudio.sys` owns it and applications cannot send control requests.
Realtek's own software gets around this with **RtsUapx**, a filter driver
that accepts URBs from user space. It is signed by Microsoft (loads with
Secure Boot, no test-signing) and stays installed as the `RtsUapx` service
once Armoury Crate has been on the machine. `armorium-rtsuapx` uses it as a
`Transport`. Armorium does not ship the driver; `armorium-setup` can
install it as a service from the copy inside Armoury Crate's
`R2Clib64*.dll` (or a file the user picks), after checking its signature.
(ROG Armoury II's older `RtsUpx` is a different driver and is not used.)
