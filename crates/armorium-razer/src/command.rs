//! Requests and the readers for their answers.
//!
//! Requests come without a transaction ID; [`crate::device::Model::seal`]
//! adds the right one for the device. Numbers in the device's own units
//! (0–255 for brightness and battery) are turned into percent here.

use crate::report::Report;

/// Where a setting is kept: [`NOSTORE`] = until power-off, [`VARSTORE`] =
/// in the device's memory.
pub const VARSTORE: u8 = 0x01;
/// See [`VARSTORE`].
pub const NOSTORE: u8 = 0x00;

/// Which light a lighting command is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Led {
    /// Logo.
    Logo = 0x04,
    /// Key backlight (the whole matrix on keyboards).
    Backlight = 0x05,
    /// Macro-recording indicator.
    Macro = 0x07,
    /// Game-mode indicator; turning it on also turns game mode on.
    Game = 0x08,
}

/// An RGB colour.
pub type Rgb = [u8; 3];

/// Lighting effect of a matrix device (class 0x0F, command 0x02).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Lights off.
    Off,
    /// One colour.
    Static(Rgb),
    /// Breathing: random colours, one colour or two alternating.
    Breathe(Option<Rgb>, Option<Rgb>),
    /// Colour cycle.
    Spectrum,
    /// Rainbow wave; `true` = right to left.
    Wave(bool),
    /// Keys light up when pressed; speed 1 (fast) to 4 (slow).
    Reactive(Rgb, u8),
    /// Random twinkles: random colours, one or two; speed 1–3.
    Starlight(Option<Rgb>, Option<Rgb>, u8),
    /// Show the frame sent with [`frame_row`].
    Custom,
}

/// `0x00/0x81`: firmware version.
pub fn get_firmware() -> Report {
    Report::new(0x00, 0x81, 0x02)
}

/// `0x00/0x82`: serial number.
pub fn get_serial() -> Report {
    Report::new(0x00, 0x82, 0x16)
}

/// `0x05/0x84`: the active on-board profile (newer keyboards keep the
/// lighting per profile).
pub fn get_profile() -> Report {
    Report::new(0x05, 0x84, 0x01)
}

/// `0x0F/0x02`: lighting effect of `led` in `store`.
pub fn set_effect(store: u8, led: Led, effect: Effect) -> Report {
    // Arguments: store, led, effect id, then effect parameters; byte 5 is
    // the number of colours, colours start at byte 6.
    let (size, args): (u8, Vec<u8>) = match effect {
        Effect::Off => (6, vec![store, led as u8, 0x00]),
        Effect::Static(c) => (9, colours(store, led, 0x01, 0, 0, &[c])),
        Effect::Breathe(a, b) => {
            let list: Vec<Rgb> = [a, b].into_iter().flatten().collect();
            if list.is_empty() {
                (6, vec![store, led as u8, 0x02])
            } else {
                let size = 6 + 3 * list.len() as u8;
                (size, colours(store, led, 0x02, list.len() as u8, 0, &list))
            }
        }
        Effect::Spectrum => (6, vec![store, led as u8, 0x03]),
        Effect::Wave(right_to_left) => {
            let direction = if right_to_left { 2 } else { 1 };
            // 0x28: the speed Razer's own software uses (lower is faster).
            (6, vec![store, led as u8, 0x04, direction, 0x28])
        }
        Effect::Reactive(c, speed) => (9, colours(store, led, 0x05, 0, speed.clamp(1, 4), &[c])),
        Effect::Starlight(a, b, speed) => {
            let list: Vec<Rgb> = [a, b].into_iter().flatten().collect();
            let size = 6 + 3 * list.len() as u8;
            (size, colours(store, led, 0x07, 0, speed.clamp(1, 3), &list))
        }
        Effect::Custom => (12, vec![0x00, 0x00, 0x08]),
    };
    Report::new(0x0F, 0x02, size).with_args(&args)
}

/// Effect arguments with a colour list: `[store, led, effect, param, speed,
/// count, colours...]`.
fn colours(store: u8, led: Led, effect: u8, param: u8, speed: u8, list: &[Rgb]) -> Vec<u8> {
    let mut args = vec![store, led as u8, effect, param, speed, list.len() as u8];
    for c in list {
        args.extend_from_slice(c);
    }
    args
}

/// `0x0F/0x03`: one row of a custom frame, columns `first..=last`, three
/// bytes per key. Shown after [`Effect::Custom`].
///
/// # Panics
///
/// When `rgb` holds more than 25 keys (one message is 80 bytes).
pub fn frame_row(row: u8, first: u8, rgb: &[Rgb]) -> Report {
    assert!(!rgb.is_empty() && rgb.len() <= 25, "row too long");
    let last = first + rgb.len() as u8 - 1;
    let mut args = vec![0, 0, row, first, last];
    for c in rgb {
        args.extend_from_slice(c);
    }
    // 0x47: the data size Razer uses for every row, whatever its length.
    Report::new(0x0F, 0x03, 0x47).with_args(&args)
}

/// `0x0F/0x04`: brightness 0–100 %.
pub fn set_brightness(store: u8, led: Led, percent: u8) -> Report {
    Report::new(0x0F, 0x04, 0x03).with_args(&[store, led as u8, from_percent(percent)])
}

/// `0x0F/0x84`: brightness.
pub fn get_brightness(store: u8, led: Led) -> Report {
    Report::new(0x0F, 0x84, 0x03).with_args(&[store, led as u8])
}

/// `0x03/0x00`: a single LED on or off (game mode, macro indicator).
pub fn set_led(store: u8, led: Led, on: bool) -> Report {
    Report::new(0x03, 0x00, 0x03).with_args(&[store, led as u8, u8::from(on)])
}

/// `0x03/0x80`: a single LED's state.
pub fn get_led(store: u8, led: Led) -> Report {
    Report::new(0x03, 0x80, 0x03).with_args(&[store, led as u8])
}

/// `0x03/0x02`: blinking (`true`) or steady macro indicator.
pub fn set_led_blink(store: u8, led: Led, blink: bool) -> Report {
    Report::new(0x03, 0x02, 0x03).with_args(&[store, led as u8, u8::from(blink)])
}

/// `0x04/0x05`: DPI on both axes (100–50 000 is what the protocol takes;
/// the device's own limit is lower).
pub fn set_dpi(store: u8, x: u16, y: u16) -> Report {
    let [xh, xl] = x.to_be_bytes();
    let [yh, yl] = y.to_be_bytes();
    Report::new(0x04, 0x05, 0x07).with_args(&[store, xh, xl, yh, yl, 0, 0])
}

/// `0x04/0x85`: DPI.
pub fn get_dpi(store: u8) -> Report {
    Report::new(0x04, 0x85, 0x07).with_args(&[store])
}

/// `0x04/0x06`: DPI stages (up to 5) and which one is active (1-based).
///
/// # Panics
///
/// When there are more than 5 stages or none.
pub fn set_stages(store: u8, active: u8, stages: &[(u16, u16)]) -> Report {
    assert!(!stages.is_empty() && stages.len() <= 5, "1-5 stages");
    let mut args = vec![store, active, stages.len() as u8];
    for (i, (x, y)) in stages.iter().enumerate() {
        args.push(i as u8);
        args.extend_from_slice(&x.to_be_bytes());
        args.extend_from_slice(&y.to_be_bytes());
        args.extend_from_slice(&[0, 0]);
    }
    Report::new(0x04, 0x06, 0x26).with_args(&args)
}

/// `0x04/0x86`: DPI stages.
pub fn get_stages(store: u8) -> Report {
    Report::new(0x04, 0x86, 0x26).with_args(&[store])
}

/// `0x00/0x05`: polling rate 125, 500 or 1000 Hz. `None` for other rates.
pub fn set_poll_rate(hz: u16) -> Option<Report> {
    let code = match hz {
        1000 => 0x01,
        500 => 0x02,
        125 => 0x08,
        _ => return None,
    };
    Some(Report::new(0x00, 0x05, 0x01).with_args(&[code]))
}

/// `0x00/0x85`: polling rate.
pub fn get_poll_rate() -> Report {
    Report::new(0x00, 0x85, 0x01)
}

/// `0x07/0x80`: battery level.
pub fn get_battery() -> Report {
    Report::new(0x07, 0x80, 0x02)
}

/// `0x07/0x84`: whether it is charging.
pub fn get_charging() -> Report {
    Report::new(0x07, 0x84, 0x02)
}

/// `0x07/0x03`: seconds without use before the device sleeps (60–900).
pub fn set_idle(seconds: u16) -> Report {
    Report::new(0x07, 0x03, 0x02).with_args(&seconds.clamp(60, 900).to_be_bytes())
}

/// `0x07/0x83`: idle time.
pub fn get_idle() -> Report {
    Report::new(0x07, 0x83, 0x02)
}

/// `0x07/0x01`: low-battery warning level in percent (at least 5 %).
///
/// `OpenRazer` stops at 25 %, but Razer Synapse 4 set 30 % on a `DeathAdder`
/// V3 Pro and the device kept it, so there is no upper limit here; a
/// device that does not take a value refuses it.
pub fn set_low_battery(percent: u8) -> Report {
    let raw = (u16::from(percent.min(100)) * 255 / 100) as u8;
    Report::new(0x07, 0x01, 0x01).with_args(&[raw.max(0x0C)])
}

/// `0x07/0x81`: low-battery warning level.
pub fn get_low_battery() -> Report {
    Report::new(0x07, 0x81, 0x01)
}

/// Mouse sensor lift-off (class `0x0B`), as Razer Synapse 4 sets it on a
/// `DeathAdder` V3 Pro: sensor class 0, sensor 4 (the proximity sensor).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tracking {
    /// "Smart Tracking": one distance, 1 (low) to 3 (high).
    Symmetric(u8),
    /// "Asymmetric cut-off": stop tracking at `lift_off` (2–26), start
    /// again at `landing` (1–25, below `lift_off`).
    Asymmetric {
        /// Lift-off distance.
        lift_off: u8,
        /// Landing distance.
        landing: u8,
    },
}

/// Sensor class and ID of the lift-off sensor.
const SENSOR: [u8; 2] = [0, 4];

/// The requests that set `t`, in order. `None` when a value is out of
/// range.
///
/// Checked on a `DeathAdder` V3 Pro (firmware 1.01): [`Tracking::Symmetric`]
/// is taken and read back. For [`Tracking::Asymmetric`] the device answers
/// "ok" to every request, but [`get_sensor_config`] still returns the same
/// bytes afterwards — not confirmed yet.
pub fn set_tracking(t: Tracking) -> Option<Vec<Report>> {
    let on = Report::new(0x0B, 0x03, 3).with_args(&[SENSOR[0], SENSOR[1], 1]);
    // Lift setting: mode 1 = one cut-off height, 4 = two (hysteresis).
    let lift = |mode: u8, height: u8| {
        Report::new(0x0B, 0x0B, 4).with_args(&[SENSOR[0], SENSOR[1], mode, height])
    };
    Some(match t {
        Tracking::Symmetric(d) if (1..=3).contains(&d) => vec![on, lift(1, d - 1)],
        Tracking::Asymmetric { lift_off, landing }
            if (2..=26).contains(&lift_off) && (1..lift_off).contains(&landing) =>
        {
            let config = Report::new(0x0B, 0x05, 10).with_args(&[
                SENSOR[0],
                SENSOR[1],
                lift_off - 1,
                landing - 1,
            ]);
            vec![on, lift(4, 0), config]
        }
        _ => return None,
    })
}

/// `0x0B/0x8B`: lift setting (mode and height).
pub fn get_lift() -> Report {
    Report::new(0x0B, 0x8B, 4).with_args(&SENSOR)
}

/// `0x0B/0x85`: sensor configuration (the asymmetric distances).
pub fn get_sensor_config() -> Report {
    Report::new(0x0B, 0x85, 10).with_args(&SENSOR)
}

/// Tracking from the [`get_lift`] and [`get_sensor_config`] answers;
/// `None` for a mode Synapse does not use on this mouse. The asymmetric
/// distances are read the way they are written, which hardware has not
/// confirmed (see [`set_tracking`]).
pub fn tracking(lift: &Report, config: &Report) -> Option<Tracking> {
    let (mode, height) = (lift.args()[2], lift.args()[3]);
    match mode {
        1 => Some(Tracking::Symmetric(height + 1)),
        4 => Some(Tracking::Asymmetric {
            lift_off: config.args()[2] + 1,
            landing: config.args()[3] + 1,
        }),
        _ => None,
    }
}

/// 0–100 % → 0–255.
fn from_percent(percent: u8) -> u8 {
    ((u16::from(percent.min(100)) * 255 + 50) / 100) as u8
}

/// 0–255 → 0–100 %.
pub fn to_percent(raw: u8) -> u8 {
    ((u16::from(raw) * 100 + 127) / 255) as u8
}

// --- Answers -------------------------------------------------------------

/// Firmware version `major.minor`.
pub fn firmware(a: &Report) -> (u8, u8) {
    (a.args()[0], a.args()[1])
}

/// Serial number (printable ASCII, trimmed).
pub fn serial(a: &Report) -> String {
    a.args()[..22]
        .iter()
        .take_while(|&&b| b != 0)
        .filter(|b| b.is_ascii_graphic())
        .map(|&b| char::from(b))
        .collect()
}

/// Active profile number.
pub fn profile(a: &Report) -> u8 {
    a.args()[0]
}

/// Brightness in percent.
pub fn brightness(a: &Report) -> u8 {
    to_percent(a.args()[2])
}

/// A single LED's state.
pub fn led(a: &Report) -> bool {
    a.args()[2] != 0
}

/// DPI `(x, y)`.
pub fn dpi(a: &Report) -> (u16, u16) {
    let b = a.args();
    (
        u16::from_be_bytes([b[1], b[2]]),
        u16::from_be_bytes([b[3], b[4]]),
    )
}

/// DPI stages: active (1-based) and each `(x, y)`.
pub fn stages(a: &Report) -> (u8, Vec<(u16, u16)>) {
    let b = a.args();
    let count = usize::from(b[2]).min(5);
    let list = (0..count)
        .map(|i| {
            let s = &b[3 + i * 7..];
            (
                u16::from_be_bytes([s[1], s[2]]),
                u16::from_be_bytes([s[3], s[4]]),
            )
        })
        .collect();
    (b[1], list)
}

/// Polling rate in Hz (0 when the code is unknown).
pub fn poll_rate(a: &Report) -> u16 {
    match a.args()[0] {
        0x01 => 1000,
        0x02 => 500,
        0x08 => 125,
        _ => 0,
    }
}

/// Battery level in percent.
pub fn battery(a: &Report) -> u8 {
    to_percent(a.args()[1])
}

/// Charging or not.
pub fn charging(a: &Report) -> bool {
    a.args()[1] != 0
}

/// Idle time in seconds.
pub fn idle(a: &Report) -> u16 {
    u16::from_be_bytes([a.args()[0], a.args()[1]])
}

/// Low-battery warning level in percent.
pub fn low_battery(a: &Report) -> u8 {
    to_percent(a.args()[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_have_the_documented_layout() {
        let r = set_effect(VARSTORE, Led::Backlight, Effect::Static([255, 0, 0]));
        assert_eq!((r.class(), r.id(), r.size()), (0x0F, 0x02, 9));
        assert_eq!(r.args()[..9], [1, 5, 1, 0, 0, 1, 255, 0, 0]);

        let r = set_effect(
            VARSTORE,
            Led::Backlight,
            Effect::Breathe(Some([1, 2, 3]), Some([4, 5, 6])),
        );
        assert_eq!(r.size(), 12);
        assert_eq!(r.args()[..12], [1, 5, 2, 2, 0, 2, 1, 2, 3, 4, 5, 6]);

        let r = set_effect(VARSTORE, Led::Backlight, Effect::Wave(false));
        assert_eq!(r.args()[..5], [1, 5, 4, 1, 0x28]);

        let r = set_effect(VARSTORE, Led::Backlight, Effect::Starlight(None, None, 9));
        assert_eq!(
            (r.size(), r.args()[2], r.args()[4], r.args()[5]),
            (6, 7, 3, 0)
        );

        let r = set_effect(VARSTORE, Led::Backlight, Effect::Custom);
        assert_eq!((r.size(), r.args()[..3].to_vec()), (12, vec![0, 0, 8]));
    }

    #[test]
    fn dpi_and_stages_round_trip() {
        let r = set_dpi(VARSTORE, 1600, 800);
        assert_eq!(dpi(&r), (1600, 800));
        let r = set_stages(VARSTORE, 2, &[(400, 400), (1600, 1600), (26000, 26000)]);
        assert_eq!(r.size(), 0x26);
        assert_eq!(
            stages(&r),
            (2, vec![(400, 400), (1600, 1600), (26000, 26000)])
        );
    }

    #[test]
    fn percent_conversions() {
        assert_eq!(from_percent(100), 255);
        assert_eq!(from_percent(0), 0);
        assert_eq!(to_percent(255), 100);
        assert_eq!(to_percent(from_percent(37)), 37);
        assert_eq!(set_low_battery(1).args()[0], 0x0C);
        assert_eq!(low_battery(&set_low_battery(30)), 30);
        assert_eq!(set_low_battery(15).args()[0], 38);
    }

    #[test]
    fn tracking_requests() {
        let r = set_tracking(Tracking::Symmetric(2)).unwrap();
        assert_eq!(r[0].args()[..3], [0, 4, 1]);
        assert_eq!((r[1].class(), r[1].id()), (0x0B, 0x0B));
        assert_eq!(r[1].args()[..4], [0, 4, 1, 1]);
        assert_eq!(tracking(&r[1], &r[1]), Some(Tracking::Symmetric(2)));

        let t = Tracking::Asymmetric {
            lift_off: 13,
            landing: 12,
        };
        let r = set_tracking(t).unwrap();
        assert_eq!(r[1].args()[..4], [0, 4, 4, 0]);
        assert_eq!(r[2].args()[..4], [0, 4, 12, 11]);
        assert_eq!(tracking(&r[1], &r[2]), Some(t));

        assert!(set_tracking(Tracking::Symmetric(4)).is_none());
        let bad = Tracking::Asymmetric {
            lift_off: 5,
            landing: 5,
        };
        assert!(set_tracking(bad).is_none());
    }

    #[test]
    fn idle_is_clamped() {
        assert_eq!(idle(&set_idle(10)), 60);
        assert_eq!(idle(&set_idle(5000)), 900);
        assert_eq!(idle(&set_idle(300)), 300);
    }

    #[test]
    fn frame_row_layout() {
        let r = frame_row(2, 0, &[[1, 2, 3], [4, 5, 6]]);
        assert_eq!(
            (r.size(), r.args()[..11].to_vec()),
            (0x47, vec![0, 0, 2, 0, 1, 1, 2, 3, 4, 5, 6])
        );
    }

    #[test]
    fn poll_rate_codes() {
        assert_eq!(poll_rate(&set_poll_rate(1000).unwrap()), 1000);
        assert_eq!(poll_rate(&set_poll_rate(125).unwrap()), 125);
        assert!(set_poll_rate(250).is_none());
    }
}
