//! ASUS ROG Theta 7.1 USB headset (`0B05:18A9`).
//!
//! ## Hardware
//!
//! * Realtek ALC4020 USB audio bridge (8051 core) running ASUS firmware.
//! * SupremeFX S1220A codec and four ESS 9601 amplifiers (per ASUS specs).
//! * Two ENE RGB controllers on the bridge's I²C bus, at `0xCC` and `0xCE`
//!   (the 8-bit address form, as passed by ASUS's lighting library).
//!
//! ## Status
//!
//! * Lighting off / reset: done and confirmed on hardware (firmware 0034).
//!   The sequences are byte-for-byte what ASUS's lighting library sends;
//!   `testdata/*.trace` are logs of them running on a real headset.
//! * USB → I²C writes: Realtek vendor requests, see [`VendorBus`].
//!   I²C reads are not implemented yet.
//! * Colours and effects: not mapped yet.
//! * Equaliser / gain: not started (the Theta has no hardware EQ).

mod vendor_bus;

pub use vendor_bus::VendorBus;

use armorium_core::{
    Capability, Device, DeviceDriver, DeviceInfo, Error, Lighting, LightingMode, Result, Transport,
    UsbId,
};
use armorium_proto::ene::{
    EneController, REG_APPLY, REG_COLORS, REG_DIRECT, REG_EFFECT_RESET, REG_MODE, REG_SAVE_CONFIG,
    REG_SPEED,
};
use std::{thread::sleep, time::Duration};

/// USB IDs handled by this driver.
pub const IDS: &[UsbId] = &[UsbId::new(0x0B05, 0x18A9)];

/// I²C addresses of the two ENE lighting controllers.
pub const ENE_ADDRESSES: [u8; 2] = [0xCC, 0xCE];

/// Number of LEDs per ENE controller.
const LEDS_PER_CONTROLLER: usize = 2;

/// Mode ASUS writes for "off" (together with zeroed colours).
const MODE_OFF: u8 = 1;

/// Named modes will be added once their full register sequences are
/// captured; until then only [`Lighting::off`] and [`Lighting::reset`] work.
const MODES: &[LightingMode] = &[];

/// Registry entry for the Theta 7.1.
pub struct Driver;

impl DeviceDriver for Driver {
    fn name(&self) -> &'static str {
        "rog-theta-7.1"
    }

    fn supported_ids(&self) -> &'static [UsbId] {
        IDS
    }

    fn open(&self, usb_id: UsbId, transport: Box<dyn Transport>) -> Result<Box<dyn Device>> {
        Ok(Box::new(Theta {
            info: DeviceInfo {
                name: "ROG Theta 7.1",
                usb_id,
            },
            lighting: ThetaLighting {
                bus: VendorBus::new(transport),
            },
        }))
    }
}

/// An opened Theta 7.1.
pub struct Theta {
    info: DeviceInfo,
    lighting: ThetaLighting,
}

impl Device for Theta {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn capabilities(&self) -> &[Capability] {
        &[Capability::Lighting]
    }

    fn lighting(&mut self) -> Option<&mut dyn Lighting> {
        Some(&mut self.lighting)
    }
}

/// Theta lighting. The sequences mirror ASUS's `CAH73::SetOFF` and
/// `CAH73::EffectReset` (AudioLEDCtrl, "AH73_71").
pub struct ThetaLighting {
    bus: VendorBus,
}

impl ThetaLighting {
    fn ene(&mut self, addr: u8) -> EneController<'_, VendorBus> {
        EneController::new(&mut self.bus, addr)
    }

    /// Writes `value` to `reg` on each controller in turn.
    fn write_both(&mut self, reg: u16, value: u8) -> Result<()> {
        for addr in ENE_ADDRESSES {
            self.ene(addr).write_reg(reg, value)?;
        }
        Ok(())
    }

    /// Stores the current setting in the controllers, so it survives a
    /// power cycle.
    fn save(&mut self) -> Result<()> {
        for addr in ENE_ADDRESSES {
            let mut ene = self.ene(addr);
            ene.select(REG_SAVE_CONFIG)?;
            for block in [[1, 2, 0], [0, 0, 0], [0, 0, 0]] {
                ene.write_block(&block)?;
            }
        }
        self.write_both(REG_EFFECT_RESET, 3)?;
        self.write_both(REG_EFFECT_RESET, 0x55)?;
        sleep(Duration::from_millis(30));
        self.write_both(REG_EFFECT_RESET, 0xAA)?;
        sleep(Duration::from_millis(30));
        Ok(())
    }

    fn off_body(&mut self) -> Result<()> {
        for addr in ENE_ADDRESSES {
            let mut ene = self.ene(addr);
            ene.write_reg(REG_DIRECT, 0)?;
            ene.write_reg(REG_APPLY, 1)?;
            ene.write_reg(REG_MODE, MODE_OFF)?;
            ene.select(REG_COLORS)?;
            for _ in 0..LEDS_PER_CONTROLLER {
                ene.write_block(&[0, 0, 0])?;
            }
            ene.select(REG_SPEED)?;
            for _ in 0..3 {
                ene.write_word([0, 0])?;
            }
            ene.write_byte(0)?;
        }
        self.write_both(REG_APPLY, 1)?;
        self.save()
    }

    fn reset_body(&mut self) -> Result<()> {
        // ASUS ignores the result of this call.
        let _ = self.bus.customer_control(4);
        self.write_both(REG_EFFECT_RESET, 2)?;
        sleep(Duration::from_millis(20));
        self.write_both(REG_APPLY, 1)?;
        self.save()?;
        let _ = self.bus.customer_control(5);
        Ok(())
    }

    /// Frames `body` the way ASUS does: customer control 3 before, 2 after
    /// (always sent, results ignored, as in ASUS's library).
    fn session(&mut self, body: fn(&mut Self) -> Result<()>) -> Result<()> {
        let _ = self.bus.customer_control(3);
        let result = body(self);
        let _ = self.bus.customer_control(2);
        result
    }
}

impl Lighting for ThetaLighting {
    fn modes(&self) -> &[LightingMode] {
        MODES
    }

    fn set_mode(&mut self, mode: &LightingMode) -> Result<()> {
        if !MODES.contains(mode) {
            return Err(Error::Protocol(format!("unknown mode {:?}", mode.id)));
        }
        Err(Error::NotImplemented("ROG Theta 7.1 lighting modes"))
    }

    fn reset(&mut self) -> Result<()> {
        self.session(Self::reset_body)
    }

    fn off(&mut self) -> Result<()> {
        self.session(Self::off_body)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use armorium_core::ControlRequest;
    use std::{cell::RefCell, rc::Rc};

    /// `(bmRequestType, bRequest, wValue, wIndex, data)` of each transfer.
    pub(crate) type Log = Rc<RefCell<Vec<(u8, u8, u16, u16, Vec<u8>)>>>;

    pub(crate) struct Recorder(pub(crate) Log);

    impl Transport for Recorder {
        fn control_out(&mut self, r: ControlRequest, data: &[u8]) -> Result<()> {
            self.0.borrow_mut().push((
                r.bm_request_type(),
                r.request,
                r.value,
                r.index,
                data.to_vec(),
            ));
            Ok(())
        }

        fn control_in(&mut self, _r: ControlRequest, _b: &mut [u8]) -> Result<usize> {
            unreachable!("the Theta driver does not read yet")
        }
    }

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    fn between<'a>(line: &'a str, open: &str) -> &'a str {
        let start = line.find(open).unwrap() + open.len();
        &line[start..start + line[start..].find(']').unwrap()]
    }

    /// Parses a hardware log line such as
    /// `002 I2CW tail[40 3E 66 00 00 02 00 00] data[00 80 20]`, where
    /// `tail` is the 8 setup bytes RtsUapx received.
    fn parse_trace(trace: &str) -> Vec<(u8, u8, u16, u16, Vec<u8>)> {
        trace
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .map(|l| {
                let t = hex(between(l, "tail["));
                (
                    t[0],
                    t[1],
                    u16::from_le_bytes([t[2], t[3]]),
                    u16::from_le_bytes([t[4], t[5]]),
                    hex(between(l, "data[")),
                )
            })
            .collect()
    }

    fn run(op: impl FnOnce(&mut dyn Lighting) -> Result<()>) -> Vec<(u8, u8, u16, u16, Vec<u8>)> {
        let log = Log::default();
        let mut dev = Driver
            .open(IDS[0], Box::new(Recorder(log.clone())))
            .unwrap();
        op(dev.lighting().unwrap()).unwrap();
        let out = log.borrow().clone();
        out
    }

    #[test]
    fn off_matches_hardware_log() {
        let got = run(|l| l.off());
        assert_eq!(got.len(), 54);
        assert_eq!(got, parse_trace(include_str!("testdata/off.trace")));
    }

    #[test]
    fn reset_matches_hardware_log() {
        let got = run(|l| l.reset());
        assert_eq!(got.len(), 32);
        assert_eq!(got, parse_trace(include_str!("testdata/reset.trace")));
    }

    #[test]
    fn modes_are_not_available_yet() {
        let mut dev = Driver
            .open(IDS[0], Box::new(Recorder(Log::default())))
            .unwrap();
        let bogus = LightingMode {
            id: "rainbow",
            raw: 9,
        };
        assert!(dev.lighting().unwrap().set_mode(&bogus).is_err());
    }
}
