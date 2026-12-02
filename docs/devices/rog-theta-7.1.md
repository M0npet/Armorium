# ROG Theta 7.1 (`0B05:18A9`)

## Hardware

* USB audio bridge: Realtek ALC4020 (8051 core, 64 KiB SPI flash).
* Codec / amplifiers (ASUS spec sheet): SupremeFX S1220A, 4× ESS 9601.
* Lighting: two ENE RGB controllers on the bridge's I²C bus.

## Lighting

Confirmed on hardware (firmware 0034) by driving ASUS's own lighting
library and observing the result:

| Item                | Value |
|---------------------|-------|
| ENE addresses       | `0xCC`, `0xCE` (8-bit form) |
| Select register     | SMBus command `0x00`, 2 bytes, high byte first |
| Read/write register | SMBus command `0x01`, 1 byte |
| `0x8021`            | mode / effect |
| `0x802F`            | write `1` to apply |
| `0x80A0`            | write `2` to reset the effect |
| "Off"               | mode `1` + colours zeroed + apply |

ASUS's library also frames each lighting session with two vendor calls
(arguments `3` at the start, `2` at the end). Their meaning on the wire is
unknown.

## Unknown — help wanted

* **USB → I²C framing**: which vendor `bRequest` / `wValue` / `wIndex` /
  payload carry an I²C write or read. Needs a USB capture while lighting is
  changed.
* Colour registers and the list of effects.
* Access to the codec / amplifiers (EQ, gain). ASUS's library exposes
  separate "DSP" register read/write functions.
* Windows transport (the device is owned by `usbaudio.sys`).

## How to capture (Windows)

```powershell
winget install --id desowin.USBPcap -e
# reboot, then in an elevated PowerShell:
& "C:\Program Files\USBPcap\USBPcapCMD.exe"          # find the hub with 0B05:18A9
& "C:\Program Files\USBPcap\USBPcapCMD.exe" -d \\.\USBPcapN -A -o theta.pcap
```

Stop audio playback on the headset while capturing, change one lighting
setting at a time with a few seconds between changes, then press Ctrl+C.
