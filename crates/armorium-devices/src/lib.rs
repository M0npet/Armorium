//! # armorium-devices
//!
//! One module per supported device family, plus [`DRIVERS`], the list every
//! front end iterates over.
//!
//! **Adding a device?** Create a module next to `rog_theta71`, implement
//! [`armorium_core::DeviceDriver`], and add it to [`DRIVERS`]. The full
//! walk-through is in `CONTRIBUTING.md`.

use armorium_core::{DeviceDriver, UsbId};

pub mod rog_theta71;

/// Every driver Armorium knows about.
pub static DRIVERS: &[&dyn DeviceDriver] = &[&rog_theta71::Driver];

/// Finds the driver for a USB ID, if any.
pub fn driver_for(id: UsbId) -> Option<&'static dyn DeviceDriver> {
    DRIVERS
        .iter()
        .copied()
        .find(|d| d.supported_ids().contains(&id))
}

/// Finds a driver by its command-line name.
pub fn driver_by_name(name: &str) -> Option<&'static dyn DeviceDriver> {
    DRIVERS.iter().copied().find(|d| d.name() == name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn driver_names_are_unique() {
        let mut seen = HashSet::new();
        for d in DRIVERS {
            assert!(seen.insert(d.name()), "duplicate driver name {}", d.name());
        }
    }

    #[test]
    fn usb_ids_are_claimed_once() {
        let mut seen = HashSet::new();
        for d in DRIVERS {
            for id in d.supported_ids() {
                assert!(seen.insert(*id), "{id} claimed by two drivers");
            }
        }
    }

    #[test]
    fn theta_is_found_by_usb_id() {
        let d = driver_for(UsbId::new(0x0B05, 0x18A9)).expect("Theta driver");
        assert_eq!(d.name(), "rog-theta-7.1");
    }
}
