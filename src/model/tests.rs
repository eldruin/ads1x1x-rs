extern crate std;

use super::*;
use embedded_hal::i2c::I2c;
use i2c_target::Controller;

const ADDR: u8 = 0x48;
const US: u64 = 1_000;
const MS: u64 = 1_000_000;

/// The Config register's fields.
fn config(mux: u16, pga: u16, single: bool, dr: u16, comp: u16) -> u16 {
    (mux << 12) | (pga << 9) | (u16::from(single) << 8) | (dr << 5) | comp
}

/// Comparator bits: COMP_MODE, COMP_POL, COMP_LAT, COMP_QUE.
fn comp(window: bool, active_high: bool, latching: bool, queue: u16) -> u16 {
    (u16::from(window) << 4) | (u16::from(active_high) << 3) | (u16::from(latching) << 2) | queue
}

fn write(device: &mut Ads1x1x, bytes: &[u8]) -> Result<(), embedded_hal::i2c::ErrorKind> {
    let address = device.address();
    Controller::new(address, device).write(address, bytes)
}

fn write_reg(device: &mut Ads1x1x, register: u8, value: u16) {
    let [msb, lsb] = value.to_be_bytes();
    write(device, &[register, msb, lsb]).unwrap();
}

fn read_reg(device: &mut Ads1x1x, register: u8) -> u16 {
    let address = device.address();
    let mut bytes = [0; 2];
    Controller::new(address, device)
        .write_read(address, &[register], &mut bytes)
        .unwrap();
    u16::from_be_bytes(bytes)
}

fn code(device: &mut Ads1x1x) -> i16 {
    read_reg(device, CONVERSION) as i16
}

/// A device converting `mux` once at 860 SPS, ±2.048 V, comparator as given.
fn one_shot(device: &mut Ads1x1x, mux: u16, comparator: u16) {
    write_reg(device, CONFIG, OS | config(mux, 2, true, 7, comparator));
}

/// A device converting `mux` continuously at 860 SPS, ±2.048 V, comparator as given, its
/// first conversion done.
fn continuous(device: &mut Ads1x1x, mux: u16, comparator: u16) {
    write_reg(device, CONFIG, config(mux, 2, false, 7, comparator));
    device.advance(POWER_UP + T860);
}

/// One conversion at 860 SPS.
const T860: u64 = 1_000_000_000 / 860;
/// One conversion at 128 SPS.
const T128: u64 = 1_000_000_000 / 128;

const VARIANTS: [Variant; 6] = [
    Variant::Ads1013,
    Variant::Ads1014,
    Variant::Ads1015,
    Variant::Ads1113,
    Variant::Ads1114,
    Variant::Ads1115,
];

#[test]
fn power_up_values() {
    for variant in VARIANTS {
        let mut device = Ads1x1x::new(variant, ADDR);
        assert_eq!(read_reg(&mut device, CONFIG), 0x8583, "{variant:?}");
        assert_eq!(read_reg(&mut device, CONVERSION), 0x0000, "{variant:?}");
        assert_eq!(read_reg(&mut device, LO_THRESH), 0x8000, "{variant:?}");
        assert_eq!(read_reg(&mut device, HI_THRESH), 0x7FFF, "{variant:?}");
        assert!(!device.converting());
        assert!(!device.alert_rdy_low());
    }
}

#[test]
fn pointer_kept_between_reads() {
    let mut device = Ads1x1x::new(Variant::Ads1115, ADDR);
    let mut bus = Controller::new(ADDR, &mut device);
    bus.write(ADDR, &[0x01]).unwrap();
    let mut bytes = [0; 2];
    bus.read(ADDR, &mut bytes).unwrap();
    assert_eq!(bytes, [0x85, 0x83]);
    bus.read(ADDR, &mut bytes).unwrap();
    assert_eq!(bytes, [0x85, 0x83]);
    // The pointer's reserved bits are ignored.
    bus.write(ADDR, &[0xFE]).unwrap();
    bus.read(ADDR, &mut bytes).unwrap();
    assert_eq!(bytes, [0x80, 0x00]);
}

#[test]
fn accessors_and_bytes_outside_a_transfer() {
    let mut device = Ads1x1x::new(Variant::Ads1014, 0x4A);
    assert_eq!(device.variant(), Variant::Ads1014);
    device.set_input(0, 1.0);
    one_shot(&mut device, 0, 3);
    device.advance(POWER_UP + T860);
    assert_eq!(device.conversion_register(), 16_000);
    // Outside a transfer, a byte written is not acknowledged and a byte read is FFh.
    assert!(!I2cTarget::write(&mut device, CONFIG));
    assert_eq!(I2cTarget::read(&mut device, true), 0xFF);
    // So is a byte read in a write transfer, or written in a read transfer.
    assert!(device.start(false));
    assert_eq!(I2cTarget::read(&mut device, true), 0xFF);
    device.stop();
    assert!(device.start(true));
    assert!(!I2cTarget::write(&mut device, CONFIG));
    device.stop();
    assert_eq!(read_reg(&mut device, CONFIG), OS | config(0, 2, true, 7, 3));
}

#[test]
fn other_addresses_not_acknowledged() {
    let mut device = Ads1x1x::new(Variant::Ads1115, 0x4B);
    assert_eq!(device.address(), 0x4B);
    let mut bus = Controller::new(0x4B, &mut device);
    assert!(bus.write(0x48, &[0x01]).is_err());
    assert!(bus.write(0x4B, &[0x01]).is_ok());
}

#[test]
fn single_shot_conversion() {
    let mut device = Ads1x1x::new(Variant::Ads1115, ADDR);
    device.set_input(0, 1.0);
    // AIN0 to GND, ±2.048 V, 128 SPS.
    write_reg(&mut device, CONFIG, 0xC583);
    assert!(device.converting());
    assert_eq!(read_reg(&mut device, CONFIG), 0x4583);
    device.advance(POWER_UP + T128 - 1);
    assert_eq!(read_reg(&mut device, CONFIG), 0x4583);
    assert_eq!(code(&mut device), 0);
    device.advance(1);
    assert!(!device.converting());
    assert_eq!(read_reg(&mut device, CONFIG), 0xC583);
    assert_eq!(code(&mut device), 16_000);
    // Nothing more happens until the next start.
    device.set_input(0, 0.5);
    device.advance(100 * MS);
    assert_eq!(code(&mut device), 16_000);
    assert_eq!(device.now(), POWER_UP + T128 + 100 * MS);
}

#[test]
fn os_has_no_effect_during_a_conversion() {
    let mut device = Ads1x1x::new(Variant::Ads1115, ADDR);
    device.set_input(0, 1.0);
    device.set_input(1, 0.5);
    one_shot(&mut device, 4, 3);
    device.advance(500 * US);
    // A second start on AIN1: the conversion goes on as it began.
    one_shot(&mut device, 5, 3);
    device.advance(POWER_UP + T860 - 500 * US);
    assert!(!device.converting());
    assert_eq!(code(&mut device), 16_000);
    // The Config register kept the bits written.
    assert_eq!(read_reg(&mut device, CONFIG), OS | config(5, 2, true, 7, 3));
    // OS written as 0 starts nothing.
    write_reg(&mut device, CONFIG, config(5, 2, true, 7, 3));
    assert!(!device.converting());
    one_shot(&mut device, 5, 3);
    device.advance(POWER_UP + T860);
    assert_eq!(code(&mut device), 8_000);
}

#[test]
fn inputs_taken_at_the_end_of_a_conversion() {
    let mut device = Ads1x1x::new(Variant::Ads1115, ADDR);
    device.set_input(0, 1.0);
    one_shot(&mut device, 4, 3);
    device.advance(POWER_UP + T860 / 2);
    device.set_input(0, -0.25);
    device.advance(T860);
    assert_eq!(code(&mut device), -4_000);
    assert_eq!(device.input(0), -0.25);
}

#[test]
fn continuous_conversions() {
    let mut device = Ads1x1x::new(Variant::Ads1115, ADDR);
    device.set_input(1, 0.5);
    device.set_input(2, 0.25);
    continuous(&mut device, 5, 3);
    assert_eq!(code(&mut device), 8_000);
    assert!(device.converting());
    assert_eq!(read_reg(&mut device, CONFIG) & OS, 0);
    device.set_input(1, 0.75);
    device.advance(T860);
    assert_eq!(code(&mut device), 12_000);
    // A new multiplexer setting applies from the next conversion.
    device.advance(T860 / 2);
    write_reg(&mut device, CONFIG, config(6, 2, false, 7, 3));
    device.advance(T860 / 2 + 1);
    assert_eq!(code(&mut device), 12_000);
    device.advance(T860);
    assert_eq!(code(&mut device), 4_000);
    // Back to single-shot: the conversion running completes, then the device powers down.
    device.advance(T860 / 2);
    device.set_input(2, 0.125);
    write_reg(&mut device, CONFIG, config(6, 2, true, 7, 3));
    assert!(device.converting());
    device.advance(T860 / 2 + 1);
    assert!(!device.converting());
    assert_eq!(code(&mut device), 2_000);
    assert_eq!(read_reg(&mut device, CONFIG), OS | config(6, 2, true, 7, 3));
}

#[test]
fn data_rates() {
    for (variant, rates) in [(Variant::Ads1115, RATES_16), (Variant::Ads1015, RATES_12)] {
        for (dr, rate) in rates.iter().enumerate() {
            let mut device = Ads1x1x::new(variant, ADDR);
            let time = 1_000_000_000 / u64::from(*rate);
            write_reg(&mut device, CONFIG, OS | config(4, 2, true, dr as u16, 3));
            device.advance(POWER_UP + time - 1);
            assert!(device.converting(), "{variant:?} DR {dr}");
            device.advance(1);
            assert!(!device.converting(), "{variant:?} DR {dr}");
        }
    }
    assert_eq!(RATES_16, [8, 16, 32, 64, 128, 250, 475, 860]);
    assert_eq!(RATES_12, [128, 250, 490, 920, 1600, 2400, 3300, 3300]);
}

#[test]
fn full_scale_ranges() {
    let mut device = Ads1x1x::new(Variant::Ads1115, ADDR);
    device.set_input(0, 0.2);
    for (pga, expected) in [1067, 1600, 3200, 6400, 12_800, 25_600, 25_600, 25_600]
        .into_iter()
        .enumerate()
    {
        write_reg(&mut device, CONFIG, OS | config(0, pga as u16, true, 7, 3));
        device.advance(POWER_UP + T860);
        assert_eq!(code(&mut device), expected, "PGA {pga}");
    }
}

#[test]
fn codes_and_clipping() {
    let mut device = Ads1x1x::new(Variant::Ads1115, ADDR);
    let convert = |device: &mut Ads1x1x, ain0: f32, ain1: f32| {
        device.set_input(0, ain0);
        device.set_input(1, ain1);
        one_shot(device, 0, 3);
        device.advance(POWER_UP + T860);
        read_reg(device, CONVERSION)
    };
    let lsb = 2.048 / 32_768.0;
    assert_eq!(convert(&mut device, 1.0 + lsb, 1.0), 0x0001);
    assert_eq!(convert(&mut device, 1.0, 1.0 + lsb), 0xFFFF);
    assert_eq!(convert(&mut device, 0.0, 0.0), 0x0000);
    assert_eq!(convert(&mut device, 2.048 - lsb, 0.0), 0x7FFF);
    assert_eq!(convert(&mut device, 2.048, 0.0), 0x7FFF);
    assert_eq!(convert(&mut device, 5.0, 0.0), 0x7FFF);
    assert_eq!(convert(&mut device, 0.0, 2.048), 0x8000);
    assert_eq!(convert(&mut device, 0.0, 5.0), 0x8000);
    assert_eq!(convert(&mut device, 0.7, 0.0), 11_200);
    assert_eq!(convert(&mut device, f32::NAN, 0.0), 0x0000);
}

#[test]
fn multiplexer() {
    let mut device = Ads1x1x::new(Variant::Ads1115, ADDR);
    for (index, volts) in [1.0, 0.5, 0.25, 0.125].into_iter().enumerate() {
        device.set_input(index, volts);
    }
    for (mux, expected) in [8_000, 14_000, 6_000, 2_000, 16_000, 8_000, 4_000, 2_000]
        .into_iter()
        .enumerate()
    {
        one_shot(&mut device, mux as u16, 3);
        device.advance(POWER_UP + T860);
        assert_eq!(code(&mut device), expected, "MUX {mux}");
    }
}

#[test]
fn devices_without_multiplexer_or_gain() {
    for variant in [Variant::Ads1113, Variant::Ads1114] {
        let mut device = Ads1x1x::new(variant, ADDR);
        device.set_input(0, 1.0);
        device.set_input(1, 0.25);
        device.set_input(2, 2.0);
        // AIN2 to GND asked: AIN0 to AIN1 converted.
        one_shot(&mut device, 6, 3);
        device.advance(POWER_UP + T860);
        assert_eq!(code(&mut device), 12_000, "{variant:?}");
        // ±0.256 V asked: the ADS1113 stays at ±2.048 V.
        write_reg(&mut device, CONFIG, OS | config(0, 5, true, 7, 3));
        device.advance(POWER_UP + T860);
        let expected = if variant == Variant::Ads1113 {
            12_000
        } else {
            0x7FFF
        };
        assert_eq!(code(&mut device), expected, "{variant:?}");
    }
}

#[test]
fn twelve_bit_results() {
    let mut device = Ads1x1x::new(Variant::Ads1015, ADDR);
    let convert = |device: &mut Ads1x1x, ain0: f32| {
        device.set_input(0, ain0);
        write_reg(device, CONFIG, OS | config(4, 2, true, 4, 3));
        device.advance(POWER_UP + 1_000_000_000 / 1600);
        read_reg(device, CONVERSION)
    };
    assert_eq!(convert(&mut device, 1.0), 0x3E80);
    assert_eq!(convert(&mut device, -1.0), 0xC180);
    assert_eq!(convert(&mut device, 0.001), 0x0010);
    assert_eq!(convert(&mut device, 3.0), 0x7FF0);
    assert_eq!(convert(&mut device, -3.0), 0x8000);
}

#[test]
fn twelve_bit_thresholds() {
    let mut device = Ads1x1x::new(Variant::Ads1015, ADDR);
    write_reg(&mut device, LO_THRESH, 0xFFFF);
    write_reg(&mut device, HI_THRESH, 0x0000);
    assert_eq!(read_reg(&mut device, LO_THRESH), 0xFFF0);
    assert_eq!(read_reg(&mut device, HI_THRESH), 0x000F);
    let mut device = Ads1x1x::new(Variant::Ads1115, ADDR);
    write_reg(&mut device, LO_THRESH, 0xFFFF);
    write_reg(&mut device, HI_THRESH, 0x0000);
    assert_eq!(read_reg(&mut device, LO_THRESH), 0xFFFF);
    assert_eq!(read_reg(&mut device, HI_THRESH), 0x0000);
}

#[test]
fn transfers() {
    let mut device = Ads1x1x::new(Variant::Ads1115, ADDR);
    device.set_input(0, 1.0);
    one_shot(&mut device, 4, 3);
    device.advance(POWER_UP + T860);
    // The Conversion register ignores writes.
    write_reg(&mut device, CONVERSION, 0x1234);
    assert_eq!(code(&mut device), 16_000);
    // A third data byte is not acknowledged; the register took the first two.
    assert!(write(&mut device, &[LO_THRESH, 0x12, 0x34, 0x56]).is_err());
    assert_eq!(read_reg(&mut device, LO_THRESH), 0x1234);
    // One data byte writes nothing.
    write(&mut device, &[LO_THRESH, 0x56]).unwrap();
    assert_eq!(read_reg(&mut device, LO_THRESH), 0x1234);
    // A byte read past the register reads FFh; a one-byte read gives the high byte.
    let mut bus = Controller::new(ADDR, &mut device);
    let mut bytes = [0; 3];
    bus.read(ADDR, &mut bytes).unwrap();
    assert_eq!(bytes, [0x12, 0x34, 0xFF]);
    let mut byte = [0; 1];
    bus.read(ADDR, &mut byte).unwrap();
    assert_eq!(byte, [0x12]);
}

/// An ADS1115 with Lo_thresh 0.5 V and Hi_thresh 0.75 V at ±2.048 V.
fn comparator_device() -> Ads1x1x {
    let mut device = Ads1x1x::new(Variant::Ads1115, ADDR);
    write_reg(&mut device, LO_THRESH, 8_000);
    write_reg(&mut device, HI_THRESH, 12_000);
    device
}

#[test]
fn traditional_comparator() {
    let mut device = comparator_device();
    device.set_input(0, 1.0);
    continuous(&mut device, 4, comp(false, false, false, 0));
    assert!(device.comparator_asserted());
    assert!(device.alert_rdy_low());
    // Above Lo_thresh: still asserted.
    device.set_input(0, 0.6);
    device.advance(T860);
    assert!(device.alert_rdy_low());
    // Below Lo_thresh: released.
    device.set_input(0, 0.4);
    device.advance(T860);
    assert!(!device.alert_rdy_low());
    // Below Lo_thresh does not assert in traditional mode.
    device.set_input(0, 0.1);
    device.advance(10 * T860);
    assert!(!device.alert_rdy_low());
    // Exactly at Hi_thresh does not assert.
    device.set_input(0, 0.75);
    device.advance(T860);
    assert!(!device.alert_rdy_low());
}

#[test]
fn comparator_queue() {
    for (queue, needed) in [(0, 1), (1, 2), (2, 4)] {
        let mut device = comparator_device();
        device.set_input(0, 0.1);
        continuous(&mut device, 4, comp(false, false, false, queue));
        device.set_input(0, 1.0);
        device.advance((needed - 1) * T860);
        assert!(!device.alert_rdy_low(), "queue {queue}");
        device.advance(T860);
        assert!(device.alert_rdy_low(), "queue {queue}");
        // A conversion within the thresholds starts the count again.
        let mut device = comparator_device();
        device.set_input(0, 0.1);
        continuous(&mut device, 4, comp(false, false, false, queue));
        for _ in 1..needed {
            device.set_input(0, 1.0);
            device.advance(T860);
            device.set_input(0, 0.6);
            device.advance(T860);
        }
        assert!(!device.alert_rdy_low(), "queue {queue}");
    }
}

#[test]
fn latching_comparator() {
    let mut device = comparator_device();
    device.set_input(0, 1.0);
    continuous(&mut device, 4, comp(false, false, true, 0));
    device.set_input(0, 0.1);
    device.advance(3 * T860);
    assert!(device.alert_rdy_low());
    // Reading the Conversion register releases it.
    assert_eq!(code(&mut device), 1_600);
    assert!(!device.alert_rdy_low());
    device.advance(T860);
    assert!(!device.alert_rdy_low());
    // Reading another register does not.
    device.set_input(0, 1.0);
    device.advance(T860);
    assert!(device.alert_rdy_low());
    read_reg(&mut device, CONFIG);
    assert!(device.alert_rdy_low());
}

#[test]
fn window_comparator_and_alert_response() {
    let mut device = comparator_device();
    device.set_input(0, 0.25);
    continuous(&mut device, 4, comp(true, false, true, 0));
    assert!(device.alert_rdy_low());
    assert_eq!(device.alert_response(), Some(0x90));
    assert!(!device.alert_rdy_low());
    assert_eq!(device.alert_response(), None);
    device.set_input(0, 1.0);
    device.advance(T860);
    assert_eq!(device.alert_response(), Some(0x91));
    // Non-latching: released within the window.
    let mut device = comparator_device();
    device.set_input(0, 1.0);
    continuous(&mut device, 4, comp(true, false, false, 0));
    assert!(device.alert_rdy_low());
    device.set_input(0, 0.6);
    device.advance(T860);
    assert!(!device.alert_rdy_low());
    device.set_input(0, 0.1);
    device.advance(T860);
    assert!(device.alert_rdy_low());
}

#[test]
fn polarity_and_disabled_comparator() {
    let mut device = comparator_device();
    device.set_input(0, 0.1);
    continuous(&mut device, 4, comp(false, true, false, 0));
    // Active high: low while not asserted.
    assert!(device.alert_rdy_low());
    device.set_input(0, 1.0);
    device.advance(T860);
    assert!(device.comparator_asserted());
    assert!(!device.alert_rdy_low());
    // Disabled: high impedance, the comparator cleared.
    write_reg(
        &mut device,
        CONFIG,
        config(4, 2, false, 7, comp(false, true, false, 3)),
    );
    assert!(!device.alert_rdy_low());
    assert!(!device.comparator_asserted());
    device.advance(10 * T860);
    assert!(!device.alert_rdy_low());
    assert_eq!(device.alert_response(), None);
}

#[test]
fn devices_without_comparator() {
    for variant in [Variant::Ads1013, Variant::Ads1113] {
        let mut device = Ads1x1x::new(variant, ADDR);
        write_reg(&mut device, LO_THRESH, 0);
        write_reg(&mut device, HI_THRESH, 0);
        device.set_input(0, 1.0);
        continuous(&mut device, 0, comp(false, false, true, 0));
        assert!(!device.comparator_asserted(), "{variant:?}");
        assert!(!device.alert_rdy_low(), "{variant:?}");
        assert_eq!(device.alert_response(), None);
    }
}

#[test]
fn conversion_ready_in_continuous_mode() {
    let mut device = Ads1x1x::new(Variant::Ads1115, ADDR);
    write_reg(&mut device, HI_THRESH, 0x8000);
    write_reg(&mut device, LO_THRESH, 0x0000);
    write_reg(
        &mut device,
        CONFIG,
        config(4, 2, false, 7, comp(false, false, false, 0)),
    );
    device.advance(POWER_UP + T860 - 1);
    assert!(!device.alert_rdy_low());
    device.advance(1);
    assert!(device.alert_rdy_low());
    device.advance(READY_PULSE - 1);
    assert!(device.alert_rdy_low());
    device.advance(1);
    assert!(!device.alert_rdy_low());
    device.advance(T860 - READY_PULSE);
    assert!(device.alert_rdy_low());
    // No comparator alert in this mode.
    assert!(!device.comparator_asserted());
    assert_eq!(device.alert_response(), None);
}

#[test]
fn conversion_ready_in_single_shot_mode() {
    let mut device = Ads1x1x::new(Variant::Ads1015, ADDR);
    write_reg(&mut device, HI_THRESH, 0x8000);
    write_reg(&mut device, LO_THRESH, 0x0000);
    write_reg(
        &mut device,
        CONFIG,
        config(4, 2, true, 7, comp(false, false, false, 0)),
    );
    // The pin follows OS: low while no conversion runs.
    assert!(device.alert_rdy_low());
    write_reg(&mut device, CONFIG, OS | config(4, 2, true, 7, 0));
    assert!(!device.alert_rdy_low());
    device.advance(POWER_UP + 1_000_000_000 / 3300);
    assert!(device.alert_rdy_low());
    // Active high.
    write_reg(
        &mut device,
        CONFIG,
        OS | config(4, 2, true, 7, comp(false, true, false, 0)),
    );
    assert!(device.alert_rdy_low());
    device.advance(POWER_UP + 1_000_000_000 / 3300);
    assert!(!device.alert_rdy_low());
}

#[test]
fn general_call_reset() {
    let mut device = Ads1x1x::new(Variant::Ads1115, ADDR);
    device.set_input(0, 1.0);
    write_reg(&mut device, LO_THRESH, 8_000);
    write_reg(&mut device, HI_THRESH, 12_000);
    continuous(&mut device, 4, comp(false, false, true, 0));
    assert!(device.alert_rdy_low());
    write(&mut device, &[HI_THRESH]).unwrap();
    device.general_call(0x04);
    assert!(device.converting());
    device.general_call(GENERAL_CALL_RESET);
    assert!(!device.converting());
    assert!(!device.alert_rdy_low());
    assert_eq!(read_reg(&mut device, CONFIG), 0x8583);
    assert_eq!(read_reg(&mut device, CONVERSION), 0);
    assert_eq!(read_reg(&mut device, LO_THRESH), 0x8000);
    assert_eq!(read_reg(&mut device, HI_THRESH), 0x7FFF);
    // The inputs stay.
    assert_eq!(device.input(0), 1.0);
    one_shot(&mut device, 4, 3);
    device.advance(POWER_UP + T860);
    assert_eq!(code(&mut device), 16_000);
}

/// The driver against the model.
mod driver {
    use super::std::sync::{Arc, Mutex};
    use super::{ADDR, MS, T860, US};
    use crate::model::{Ads1x1x as Model, Variant};
    use crate::{
        channel, Ads1x1x, ComparatorLatching, ComparatorMode, ComparatorPolarity, ComparatorQueue,
        DataRate16Bit, Error, FullScaleRange, TargetAddr,
    };
    use embedded_hal::i2c::ErrorKind;
    use i2c_target::{Controller, I2cTarget};

    #[derive(Clone)]
    struct Shared(Arc<Mutex<Model>>);

    impl I2cTarget for Shared {
        fn start(&mut self, read: bool) -> bool {
            self.0.lock().unwrap().start(read)
        }

        fn write(&mut self, byte: u8) -> bool {
            self.0.lock().unwrap().write(byte)
        }

        fn read(&mut self, ack: bool) -> u8 {
            self.0.lock().unwrap().read(ack)
        }

        fn stop(&mut self) {
            self.0.lock().unwrap().stop();
        }
    }

    fn model(variant: Variant) -> (Shared, Controller<Shared>) {
        model_at(variant, ADDR)
    }

    fn model_at(variant: Variant, address: u8) -> (Shared, Controller<Shared>) {
        let shared = Shared(Arc::new(Mutex::new(Model::new(variant, address))));
        let bus = Controller::new(address, shared.clone());
        (shared, bus)
    }

    /// Runs a one-shot read to its result, the model advancing 100 µs between the polls.
    fn wait<T>(model: &Shared, mut read: impl FnMut() -> nb::Result<T, Error<ErrorKind>>) -> T {
        for _ in 0..10_000 {
            match read() {
                Ok(value) => return value,
                Err(nb::Error::WouldBlock) => model.0.lock().unwrap().advance(100 * US),
                Err(nb::Error::Other(error)) => panic!("{error:?}"),
            }
        }
        panic!("no result");
    }

    #[test]
    fn driver_reads_each_channel() {
        let (model, bus) = model(Variant::Ads1115);
        for (index, volts) in [1.0, 0.5, 0.25, 0.125].into_iter().enumerate() {
            model.0.lock().unwrap().set_input(index, volts);
        }
        let mut adc = Ads1x1x::new_ads1115(bus, TargetAddr::default());
        assert_eq!(wait(&model, || adc.read(channel::SingleA0)), 16_000);
        assert_eq!(wait(&model, || adc.read(channel::SingleA1)), 8_000);
        assert_eq!(wait(&model, || adc.read(channel::SingleA2)), 4_000);
        assert_eq!(wait(&model, || adc.read(channel::SingleA3)), 2_000);
        assert_eq!(wait(&model, || adc.read(channel::DifferentialA0A1)), 8_000);
        assert_eq!(wait(&model, || adc.read(channel::DifferentialA0A3)), 14_000);
        assert_eq!(wait(&model, || adc.read(channel::DifferentialA1A3)), 6_000);
        assert_eq!(wait(&model, || adc.read(channel::DifferentialA2A3)), 2_000);
        // A second read of a channel converts it again.
        model.0.lock().unwrap().set_input(3, 0.0625);
        assert_eq!(wait(&model, || adc.read(channel::SingleA3)), 1_000);
        assert_eq!(wait(&model, || adc.read(channel::SingleA3)), 1_000);
    }

    #[test]
    fn driver_measurement_in_progress() {
        let (model, bus) = model(Variant::Ads1115);
        let mut adc = Ads1x1x::new_ads1115(bus, TargetAddr::default());
        assert!(!adc.is_measurement_in_progress().unwrap());
        assert!(matches!(
            adc.read(channel::SingleA0),
            Err(nb::Error::WouldBlock)
        ));
        assert!(adc.is_measurement_in_progress().unwrap());
        model.0.lock().unwrap().advance(10 * MS);
        assert!(!adc.is_measurement_in_progress().unwrap());
    }

    #[test]
    fn driver_sets_range_and_data_rate() {
        let (model, bus) = model(Variant::Ads1115);
        model.0.lock().unwrap().set_input(0, 1.0);
        let mut adc = Ads1x1x::new_ads1115(bus, TargetAddr::default());
        adc.set_full_scale_range(FullScaleRange::Within4_096V)
            .unwrap();
        adc.set_data_rate(DataRate16Bit::Sps860).unwrap();
        assert_eq!(model.0.lock().unwrap().config_register() & !0x8000, 0x03E3);
        assert_eq!(wait(&model, || adc.read(channel::SingleA0)), 8_000);
        let start = model.0.lock().unwrap().now();
        assert_eq!(wait(&model, || adc.read(channel::SingleA1)), 0);
        let time = model.0.lock().unwrap().now() - start;
        assert!((T860..T860 + 300 * US).contains(&time), "{time}");
        for (range, expected) in [
            (FullScaleRange::Within6_144V, 5_333),
            (FullScaleRange::Within2_048V, 16_000),
            (FullScaleRange::Within1_024V, 32_000),
            (FullScaleRange::Within0_512V, 32_767),
            (FullScaleRange::Within0_256V, 32_767),
        ] {
            adc.set_full_scale_range(range).unwrap();
            assert_eq!(wait(&model, || adc.read(channel::SingleA1)), 0);
            assert_eq!(
                wait(&model, || adc.read(channel::SingleA0)),
                expected,
                "{range:?}"
            );
        }
    }

    #[test]
    fn driver_continuous_mode() {
        let (model, bus) = model(Variant::Ads1115);
        model.0.lock().unwrap().set_input(2, 0.25);
        let adc = Ads1x1x::new_ads1115(bus, TargetAddr::default());
        let Ok(mut adc) = adc.into_continuous() else {
            panic!("into_continuous");
        };
        adc.select_channel(channel::SingleA2).unwrap();
        assert!(adc.is_measurement_in_progress().unwrap());
        model.0.lock().unwrap().advance(20 * MS);
        assert_eq!(adc.read().unwrap(), 4_000);
        model.0.lock().unwrap().set_input(2, -0.5);
        model.0.lock().unwrap().advance(10 * MS);
        assert_eq!(adc.read().unwrap(), -8_000);
        let Ok(mut adc) = adc.into_one_shot() else {
            panic!("into_one_shot");
        };
        model.0.lock().unwrap().advance(10 * MS);
        assert!(!adc.is_measurement_in_progress().unwrap());
        assert!(!model.0.lock().unwrap().converting());
    }

    #[test]
    fn driver_twelve_bits() {
        let (model, bus) = model(Variant::Ads1015);
        model.0.lock().unwrap().set_input(0, 0.25);
        model.0.lock().unwrap().set_input(1, 1.0);
        let mut adc = Ads1x1x::new_ads1015(bus, TargetAddr::default());
        assert_eq!(wait(&model, || adc.read(channel::SingleA1)), 1_000);
        assert_eq!(wait(&model, || adc.read(channel::DifferentialA0A1)), -750);
        model.0.lock().unwrap().set_input(0, 3.0);
        assert_eq!(wait(&model, || adc.read(channel::SingleA0)), 2_047);
    }

    #[test]
    fn driver_comparator() {
        let (model, bus) = model_at(Variant::Ads1015, 0x49);
        model.0.lock().unwrap().set_input(0, 0.25);
        let mut adc = Ads1x1x::new_ads1015(bus, TargetAddr::Vdd);
        adc.set_low_threshold_raw(500).unwrap();
        adc.set_high_threshold_raw(750).unwrap();
        adc.set_comparator_mode(ComparatorMode::Window).unwrap();
        adc.set_comparator_polarity(ComparatorPolarity::ActiveHigh)
            .unwrap();
        adc.set_comparator_latching(ComparatorLatching::Latching)
            .unwrap();
        adc.set_comparator_queue(ComparatorQueue::One).unwrap();
        let Ok(mut adc) = adc.into_continuous() else {
            panic!("into_continuous");
        };
        adc.select_channel(channel::SingleA0).unwrap();
        model.0.lock().unwrap().advance(5 * MS);
        assert!(model.0.lock().unwrap().comparator_asserted());
        // Active high: the pin is not pulled low while asserted.
        assert!(!model.0.lock().unwrap().alert_rdy_low());
        // Reading the result releases the latch, until the next conversion.
        assert_eq!(adc.read().unwrap(), 250);
        assert!(!model.0.lock().unwrap().comparator_asserted());
        model.0.lock().unwrap().advance(MS);
        assert_eq!(model.0.lock().unwrap().alert_response(), Some(0x92));
        model.0.lock().unwrap().set_input(0, 0.6);
        model.0.lock().unwrap().advance(MS);
        assert_eq!(model.0.lock().unwrap().alert_response(), None);
        model.0.lock().unwrap().set_input(0, 1.0);
        model.0.lock().unwrap().advance(MS);
        assert_eq!(model.0.lock().unwrap().alert_response(), Some(0x93));
        adc.disable_comparator().unwrap();
        model.0.lock().unwrap().advance(MS);
        assert!(!model.0.lock().unwrap().comparator_asserted());
    }

    #[test]
    fn driver_conversion_ready_pin() {
        let (model, bus) = model(Variant::Ads1115);
        let mut adc = Ads1x1x::new_ads1115(bus, TargetAddr::default());
        adc.set_comparator_queue(ComparatorQueue::One).unwrap();
        adc.use_alert_rdy_pin_as_ready().unwrap();
        adc.set_data_rate(DataRate16Bit::Sps860).unwrap();
        let Ok(_adc) = adc.into_continuous() else {
            panic!("into_continuous");
        };
        let mut pulses = 0;
        let mut was_low = false;
        for _ in 0..(10 * MS / US) {
            model.0.lock().unwrap().advance(US);
            let low = model.0.lock().unwrap().alert_rdy_low();
            if low && !was_low {
                pulses += 1;
            }
            was_low = low;
        }
        // 10 ms at 860 SPS after the power-up.
        assert_eq!(pulses, ((10 * MS - super::POWER_UP) / T860) as i32);
    }
}
