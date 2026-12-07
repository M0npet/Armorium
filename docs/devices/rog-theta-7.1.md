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
| `0x8021`            | mode / effect: `1` static (also used for "off"), `2`–`14` other effects |
| `0x8022`…           | speed / direction |
| `0x802F`            | write `1` to apply |
| `0x80A0`            | `2` resets the effect; `3`, `0x55`, `0xAA` store the setting |
| `0x80A1`            | configuration stored with the setting (`01 02 00`, then zeros) |
| `0x8160 + 3·i`      | colour of LED `i` (2 LEDs per controller), bytes **R, B, G** |
| `0x8166`…`0x8168`   | `0xCC` only: ASUS's stored user colour (R, B, G) |
| `0x8169`            | `0xCC` only: `1` = user colour above is set |

**Off**, for each controller: `0x8020←0`, `0x802F←1`, `0x8021←1`, colours
of both LEDs ← 0, `0x8022` ← three zero words and a zero byte; then
`0x802F←1` on both and *store*.

**Reset**: customer control `4`; `0x80A0←2` on both; 20 ms;
`0x802F←1` on both; *store*; customer control `5`.

**Store**: `0x80A1` ← blocks `01 02 00`, `00 00 00`, `00 00 00` on each
controller; `0x80A0←3` on both, `0x80A0←0x55` on both, 30 ms,
`0x80A0←0xAA` on both, 30 ms.

**Effect `n`** (1–14): customer control `4`; for each controller
`0x8020←0`, `0x802F←1`, `0x8021←n`, `0x8022` ← three zero words and a zero
byte; `0x802F←1` on both; *store*; customer control `5`.

**Colour** (R, G, B; not stored): on `0xCC` select `0x8166`, block
`R B G`, then byte `1`; on each controller select `0x8160` and write the
block `R B G` twice (both LEDs); `0x802F←1` on both. Shown in the current
effect (static shows it as is).

**Per-LED colours** (not stored; `CAH73::SetLEDColors` with 4 colours,
read from the disassembly and checked on the headset): as *Colour*, but
the user colour is LED 0's and each LED gets its own block: `0xCC` LED 0,
`0xCC` LED 1, `0xCE` LED 0, `0xCE` LED 1 (the controller moves to the next
LED after each block). `0xCC` lights the **left** ear cup, `0xCE` the
**right** one; both LEDs of a controller light the same logo, so the
headset has two zones. Armorium's `frame` (for PC-driven animation) sends
only the two selects, four blocks and the two applies (10 requests).
Measured on the headset (2026-12-03): about 76 such frames a second, about
56 for ASUS-exact frames; Armorium animates at 30.

**Colour correction.** The LEDs make green and blue much brighter than
red, so raw values look wrong (`FF8000` shows yellow). Armorium sends
`gain · x^gamma` per channel: R `1.0 · x^2.2`, G `0.45 · x^1.3`,
B `0.55 · x^2.2`, tuned by eye on firmware 0034 (`ColorCorrection::THETA`;
`--raw` in the CLI turns it off, as ASUS does).

Not for the Theta in ASUS's library: `SetCustomEffect` (devices 6, 7, 9
only). `SetLEDFrame` writes one byte to `0x80F2` on both controllers
(meaning unknown).

**Colour, stored**: for each controller `0x8160` ← `R B G` twice,
`0x8022` ← three zero words and a zero byte; `0xCC`: `0x8166` ← `R B G`,
byte `1`; `0x802F←1` on both; customer control `4`; *store*; customer
control `5`.

Every session is framed by customer control `3` before and `2` after.
ASUS ignores the results of the customer-control calls.

Before every change ASUS reads the current mode (`0x8021`) and does
nothing if it is `0`; Armorium skips that read for now.

Hardware logs of all sequences (the mode read left out):
`crates/armorium-devices/src/rog_theta71/testdata/`.

## USB → I²C

Captured from ASUS's software on Windows (hooking the requests it hands to
the RtsUapx driver). All are vendor requests to the device on endpoint 0:

| What                   | Setup                                  | Data |
|------------------------|----------------------------------------|------|
| I²C write              | `40 3E <slave7> 00 00 <N> ..` (`wIndex = N << 8`) | `[command, N bytes]` |
| I²C read (not used yet)| select the register with an I²C write (command `0x00`), then OUT `40 3D <slave7> 00 00 02 ..` with `[82 00 00]`, then IN `C0 3D <slave7> 00 00 02 ..`, 2 bytes; the first is the register value | |
| Customer control `n`   | `40 6A <n> 00 00 00 ..`                 | none |

Example, ENE `0xCC`, select register `0x8020`:
`40 3E 66 00 00 02 00 00` + `00 80 20`.

The Realtek UAC Extension Unit (`bUnitID 0x19`, `wExtensionCode 0x0BDA`,
`armorium_proto::rtk_xu`) exists too, but ASUS only uses it to identify the
bridge; firmware 0034 stalls I²C writes sent through it.

## Firmware

* The bridge runs Keil C51 code from a 64 KiB SPI flash; the version is the
  USB `bcdDevice` (`REV_0034` in the Windows hardware ID).
* ASUS publishes firmware 0034 as `Theta_v0034.zip` with its update tool
  (`USB_Audio_FW_Update_Tool_ASUS.exe`, image in its resources). The tool
  backs up (`-dumpspi`), writes (`-write`) and verifies (`-verify`) through
  a temporary Realtek driver. `armorium firmware update` drives that tool;
  Armorium itself never writes the flash and ships no image.
* The image has no signature or CRC; the boot loader, the USB descriptors
  and the configuration block at `0xF000` are the same in every image and
  must never change, so a bad write can always be redone.

## Unknown — help wanted

* What each effect `2`–`14` looks like, and the speed / direction
  registers (`0x8022`…) for them.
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
