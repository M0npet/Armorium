# ROG Theta 7.1 (`0B05:18A9`)

## Hardware

* USB audio bridge: Realtek ALC4020 (8051 core, 64 KiB SPI flash).
* Codec / amplifiers (ASUS spec sheet): SupremeFX S1220A, 4× ESS 9601.
* Lighting: two ENE RGB controllers on the bridge's I²C bus.

## Lighting

Confirmed on hardware (firmware 0034, 2026-12-03): Armorium's sequences
turn the lighting off and reset it. They are byte-for-byte what ASUS's
lighting library (`AudioLEDCtrl`, class `CAH73`, "AH73_71") sends, checked
against a capture of its traffic.

| Item                | Value |
|---------------------|-------|
| ENE addresses       | `0xCC`, `0xCE` (8-bit form; 7-bit `0x66`, `0x67`) |
| SMBus command `0x00`| select register, 2 bytes, high byte first |
| SMBus command `0x01`| 1 byte at the selected register |
| SMBus command `0x02`| 2 bytes at the selected register |
| SMBus command `0x03`| block write `[len, bytes…]` (ASUS uses `len` 3) |
| `0x8020`            | direct control |
| `0x8021`            | mode / effect (`1` for "off") |
| `0x8022`…           | speed / direction |
| `0x802F`            | write `1` to apply |
| `0x80A0`            | `2` resets the effect; `3`, `0x55`, `0xAA` store the setting |
| `0x80A1`            | configuration stored with the setting (`01 02 00`, then zeros) |
| `0x8160 + 3·i`      | colour of LED `i` (2 LEDs per controller) |

**Off**, for each controller: `0x8020←0`, `0x802F←1`, `0x8021←1`, colours
of both LEDs ← 0, `0x8022` ← three zero words and a zero byte; then
`0x802F←1` on both and *store*.

**Reset**: customer control `4`; `0x80A0←2` on both; 20 ms;
`0x802F←1` on both; *store*; customer control `5`.

**Store**: `0x80A1` ← blocks `01 02 00`, `00 00 00`, `00 00 00` on each
controller; `0x80A0←3` on both, `0x80A0←0x55` on both, 30 ms,
`0x80A0←0xAA` on both, 30 ms.

Every session is framed by customer control `3` before and `2` after.
ASUS ignores the results of the customer-control calls.

Before off/reset ASUS reads the current mode (`0x8021`) and does nothing
if it is `0`; Armorium skips that read for now.

Hardware logs of both sequences:
`crates/armorium-devices/src/rog_theta71/testdata/`.

## USB → I²C

Captured from ASUS's software on Windows (hooking the requests it hands to
the RtsUapx driver). All are vendor requests to the device on endpoint 0:

| What                   | Setup                                  | Data |
|------------------------|----------------------------------------|------|
| I²C write              | `40 3E <slave7> 00 00 <N> ..` (`wIndex = N << 8`) | `[command, N bytes]` |
| I²C read (not used yet)| OUT `40 3D` with `[82 00 00]`, then IN `C0 3D`, 2 bytes | |
| Customer control `n`   | `40 6A <n> 00 00 00 ..`                 | none |

Example, ENE `0xCC`, select register `0x8020`:
`40 3E 66 00 00 02 00 00` + `00 80 20`.

The Realtek UAC Extension Unit (`bUnitID 0x19`, `wExtensionCode 0x0BDA`,
`armorium_proto::rtk_xu`) exists too, but ASUS only uses it to identify the
bridge; firmware 0034 stalls I²C writes sent through it.

## Unknown — help wanted

* Layout of I²C reads (`0x3D`).
* Colour registers in use and the list of effects.
* Access to the codec (I²C slave `0x1C`) for output gain. The Theta has no
  hardware EQ.
* Linux: whether `snd-usb-audio` lets vendor requests through usbfs
  without detaching the audio interfaces.

## How to capture (Windows)

```powershell
winget install --id desowin.USBPcap -e
# reboot, then in an elevated PowerShell:
& "C:\Program Files\USBPcap\USBPcapCMD.exe"          # find the hub with 0B05:18A9
& "C:\Program Files\USBPcap\USBPcapCMD.exe" -d \\.\USBPcapN -A -o theta.pcap
```

Stop audio playback on the headset while capturing, change one lighting
setting at a time with a few seconds between changes, then press Ctrl+C.
