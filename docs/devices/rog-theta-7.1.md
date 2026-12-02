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

## USB → I²C

Taken from a static analysis of Realtek's `R2Clib64.dll` (class
`CExtUnit`), cross-checked against the bridge firmware. Implemented in
`armorium_proto::rtk_xu`.

* The AudioControl interface (0, UAC1) has an Extension Unit with
  `bUnitID 0x19` and `wExtensionCode 0x0BDA` (Realtek). Descriptor:
  `0F 24 08 19 DA 0B 01 13 02 03 00 00 01 01 00`.
* All traffic is UAC class `SET_CUR` (`bmRequestType 0x21`, `bRequest 0x01`)
  with `wIndex 0x1900`:
  * `wValue 0x0A00`: 8-byte command `[group, opcode, p0 LE, len LE, 0, 0]`;
  * `wValue 0x0B00`: data in 8-byte chunks, last one zero-padded.
* I²C super write: opcode `0xB2`, `p0` = 8-bit slave address, data =
  `[0x00, addr_len, register (big-endian)…, zero padding to 8, payload]`.
  Example, ENE `0xCC` register `0x01` ← `0x05`:

  ```text
  SET_CUR 0x0A00: 00 B2 CC 00 09 00 00 00
  SET_CUR 0x0B00: 00 01 01 00 00 00 00 00
  SET_CUR 0x0B00: 05 00 00 00 00 00 00 00
  ```
* ASUS's lighting library passes "bus 2" for the Theta, for which no bus
  selection is written to the bridge's XDATA.

Not confirmed on the wire yet (a USB capture would settle it).

## Unknown — help wanted

* I²C reads (opcode `0xF2`): layout of the reply in `GET_CUR 0x0B00`.
* Colour registers and the list of effects.
* Access to the codec / amplifiers (EQ, gain). ASUS's library exposes
  separate "DSP" register read/write functions.
* Sending class requests to the AudioControl interface while the OS audio
  driver owns it (`usbaudio.sys` on Windows, `snd-usb-audio` on Linux).

## How to capture (Windows)

```powershell
winget install --id desowin.USBPcap -e
# reboot, then in an elevated PowerShell:
& "C:\Program Files\USBPcap\USBPcapCMD.exe"          # find the hub with 0B05:18A9
& "C:\Program Files\USBPcap\USBPcapCMD.exe" -d \\.\USBPcapN -A -o theta.pcap
```

Stop audio playback on the headset while capturing, change one lighting
setting at a time with a few seconds between changes, then press Ctrl+C.
