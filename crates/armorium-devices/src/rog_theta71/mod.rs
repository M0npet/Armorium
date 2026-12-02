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
//! * Lighting logic: done, see [`ThetaLighting`].
//! * USB → I²C writes: done, through Realtek's UAC Extension Unit
//!   (unit `0x19`, see [`UsbI2cBus`]). I²C reads are not implemented yet.
//! * Platform back end that actually sends the class requests: pending
//!   (see `docs/ARCHITECTURE.md`).
//! * Equaliser / gain: not started.

mod usb_i2c;

pub use usb_i2c::{UsbI2cBus, THETA_EXT_UNIT};

use armorium_core::{
    Capability, Device, DeviceDriver, DeviceInfo, Error, Lighting, LightingMode, Result, Transport,
    UsbId,
};
use armorium_proto::{ene::EneController, i2c::I2cBus};

/// USB IDs handled by this driver.
pub const IDS: &[UsbId] = &[UsbId::new(0x0B05, 0x18A9)];

/// I²C addresses of the two ENE lighting controllers.
pub const ENE_ADDRESSES: [u8; 2] = [0xCC, 0xCE];

/// Modes seen in ASUS's lighting library. Raw mode 1 is what ASUS uses for
/// "off" (together with zeroed colours); the colour registers and the names
/// of the other modes will be added as they are mapped.
const MODES: &[LightingMode] = &[LightingMode {
    id: "mode-1",
    raw: 1,
}];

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
                bus: UsbI2cBus::new(transport),
            },
        }))
    }
}

/// An opened Theta 7.1.
pub struct Theta {
    info: DeviceInfo,
    lighting: ThetaLighting<UsbI2cBus>,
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

/// Theta lighting: the same command goes to both ENE controllers.
///
/// Generic over the bus so it can be tested with
/// [`armorium_proto::i2c::MockBus`].
pub struct ThetaLighting<B: I2cBus> {
    bus: B,
}

impl<B: I2cBus> ThetaLighting<B> {
    fn for_each_controller(
        &mut self,
        mut op: impl FnMut(&mut EneController<'_, B>) -> Result<()>,
    ) -> Result<()> {
        for addr in ENE_ADDRESSES {
            op(&mut EneController::new(&mut self.bus, addr))?;
        }
        Ok(())
    }
}

impl<B: I2cBus> Lighting for ThetaLighting<B> {
    fn modes(&self) -> &[LightingMode] {
        MODES
    }

    fn set_mode(&mut self, mode: &LightingMode) -> Result<()> {
        if !MODES.contains(mode) {
            return Err(Error::Protocol(format!("unknown mode {:?}", mode.id)));
        }
        // Note: ASUS's "off" also zeroes the colour registers before
        // applying. Those registers are not mapped yet.
        self.for_each_controller(|ene| ene.set_mode(mode.raw))
    }

    fn reset(&mut self) -> Result<()> {
        self.for_each_controller(|ene| ene.reset_effect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use armorium_proto::i2c::MockBus;

    #[test]
    fn reset_reaches_both_controllers() {
        let mut l = ThetaLighting {
            bus: MockBus::default(),
        };
        l.reset().unwrap();
        let addrs: Vec<u8> = l.bus.writes.iter().map(|w| w.0).collect();
        assert_eq!(addrs, vec![0xCC, 0xCC, 0xCE, 0xCE]);
    }

    #[test]
    fn unknown_mode_is_rejected() {
        let mut l = ThetaLighting {
            bus: MockBus::default(),
        };
        let bogus = LightingMode {
            id: "rainbow",
            raw: 9,
        };
        assert!(l.set_mode(&bogus).is_err());
        assert!(l.bus.writes.is_empty());
    }
}
