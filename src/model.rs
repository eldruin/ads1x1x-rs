//! A model of the ADS1x1x devices for emulators and tests: a device as its I2C bus, its inputs
//! and its ALERT/RDY pin see it.
//!
//! [`Ads1x1x`] answers the bus through [`I2cTarget`]: the Address Pointer register, the 16-bit
//! registers sent most significant byte first, the Conversion register in two's complement (left
//! justified on the 12-bit devices, its four low bits reading 0), the Config register with its OS
//! bit telling whether a conversion runs, the threshold registers (their four low bits reading 0
//! for Lo_thresh and 1 for Hi_thresh on the 12-bit devices). The six devices
//! ([`Variant`]) differ in their resolution and data rates, the ADS1x15's input multiplexer, the
//! ADS1x14's and ADS1x15's programmable gain amplifier and comparator.
//!
//! Time goes on with [`Ads1x1x::advance`]: a single-shot conversion started by OS in the
//! power-down state, or conversions back to back in continuous-conversion mode, each one taking
//! the multiplexer, gain and data rate of its start and lasting 1 / DR after a 25 µs power-up;
//! the result from the inputs ([`Ads1x1x::set_input`]) at the conversion's end, clipped to full
//! scale; the comparator after each conversion, traditional or window, its queue of one, two or
//! four conversions, latching or not, its polarity, the SMBus Alert Response
//! ([`Ads1x1x::alert_response`]); the conversion-ready function of ALERT/RDY (the OS bit in
//! single-shot mode, an 8 µs pulse after each conversion in continuous-conversion mode); the
//! general call reset ([`Ads1x1x::general_call`]).
//!
//! What the model assumes where the datasheets give no figure:
//!
//! - The oscillator runs at its nominal frequency: a conversion lasts exactly 1 / DR, without the
//!   ±10 % of the data rate's variation. The 25 µs power-up comes before the first conversion
//!   from the power-down state, in either mode. A conversion converts the inputs at its end, with
//!   no noise, offset or gain error; its code is the input divided by the LSB size, rounded to
//!   the nearest code. The inputs are not limited by the supply.
//! - A conversion running when MODE is set to single-shot completes, then the device powers down.
//! - The comparator asserts after the queue's number of successive conversions above Hi_thresh
//!   (or, in window mode, below Lo_thresh), strictly; a non-latching comparator deasserts at the
//!   first conversion below Lo_thresh (traditional) or within the thresholds (window). Disabling
//!   it (COMP_QUE 11b) clears its state. Reading the Conversion register clears a latched
//!   assertion when the first byte is sent. The device answers the Alert Response Address while
//!   its comparator asserts, the last bit 1 when above Hi_thresh and 0 when below Lo_thresh, and
//!   deasserts it.
//! - A write to the Conversion register, and the bits of the Config register a device does not
//!   use, are kept or ignored as the register map shows them: the Config register keeps every bit
//!   written but OS, the Conversion register ignores writes. A byte written past a register's two
//!   bytes is not acknowledged; a byte read past them reads FFh.
//!
//! Not modelled: the analog front end (input impedance, the ESD diodes, the supply), Hs mode, the
//! bus timeout.
//!
//! ```
//! use embedded_hal::i2c::I2c;
//! use i2c_target::Controller;
//! use ads1x1x::model::{Ads1x1x, Variant};
//!
//! let mut device = Ads1x1x::new(Variant::Ads1115, 0x48);
//! device.set_input(2, 1.5);
//! {
//!     let mut bus = Controller::new(0x48, &mut device);
//!     // AIN2 to GND, ±2.048 V, single shot at 860 SPS.
//!     bus.write(0x48, &[0x01, 0xE5, 0xE3]).unwrap();
//! }
//! device.advance(2_000_000);
//! let mut bus = Controller::new(0x48, &mut device);
//! let mut code = [0; 2];
//! bus.write_read(0x48, &[0x00], &mut code).unwrap();
//! assert_eq!(i16::from_be_bytes(code), 24_000);
//! ```

use i2c_target::I2cTarget;

const CONVERSION: u8 = 0;
const CONFIG: u8 = 1;
const LO_THRESH: u8 = 2;
const HI_THRESH: u8 = 3;

const OS: u16 = 0x8000;
const MODE: u16 = 0x0100;
const COMP_MODE: u16 = 0x0010;
const COMP_POL: u16 = 0x0008;
const COMP_LAT: u16 = 0x0004;
const COMP_QUE: u16 = 0x0003;

const CONFIG_RESET: u16 = 0x8583;
const LO_THRESH_RESET: u16 = 0x8000;
const HI_THRESH_RESET: u16 = 0x7FFF;

/// The power-up before a conversion from the power-down state.
const POWER_UP: u64 = 25_000;
/// The conversion-ready pulse in continuous-conversion mode.
const READY_PULSE: u64 = 8_000;

/// The data rates of the 12-bit devices, by DR[2:0].
const RATES_12: [u32; 8] = [128, 250, 490, 920, 1600, 2400, 3300, 3300];
/// The data rates of the 16-bit devices, by DR[2:0].
const RATES_16: [u32; 8] = [8, 16, 32, 64, 128, 250, 475, 860];
/// The full-scale ranges, by PGA[2:0], in millivolts.
const RANGES: [u16; 8] = [6144, 4096, 2048, 1024, 512, 256, 256, 256];
/// The general call reset command.
const GENERAL_CALL_RESET: u8 = 0x06;

/// A device of the family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// 12 bits, one input pair, ±2.048 V.
    Ads1013,
    /// 12 bits, one input pair, gain amplifier and comparator.
    Ads1014,
    /// 12 bits, input multiplexer, gain amplifier and comparator.
    Ads1015,
    /// 16 bits, one input pair, ±2.048 V.
    Ads1113,
    /// 16 bits, one input pair, gain amplifier and comparator.
    Ads1114,
    /// 16 bits, input multiplexer, gain amplifier and comparator.
    Ads1115,
}

impl Variant {
    fn is_12_bit(self) -> bool {
        matches!(self, Self::Ads1013 | Self::Ads1014 | Self::Ads1015)
    }

    fn has_mux(self) -> bool {
        matches!(self, Self::Ads1015 | Self::Ads1115)
    }

    /// The gain amplifier and the comparator.
    fn has_comparator(self) -> bool {
        !matches!(self, Self::Ads1013 | Self::Ads1113)
    }
}

/// What a conversion takes from the Config register at its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Setup {
    mux: u8,
    pga: u8,
    dr: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    PowerDown,
    PowerUp { left: u64 },
    Converting { left: u64, setup: Setup },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Writing { count: u8, msb: u8 },
    Reading { sent: u8, value: u16 },
}

/// An ADS1x1x: its I2C bus, its inputs and its ALERT/RDY pin.
#[derive(Debug, Clone)]
pub struct Ads1x1x {
    variant: Variant,
    address: u8,
    inputs: [f32; 4],
    pointer: u8,
    conversion: u16,
    config: u16,
    lo_thresh: u16,
    hi_thresh: u16,
    state: State,
    now: u64,
    /// Successive conversions beyond a threshold.
    queue: u8,
    asserted: bool,
    /// The comparator asserted above Hi_thresh.
    above: bool,
    pulse: u64,
    phase: Phase,
}

impl Ads1x1x {
    /// A device at its 7-bit address (48h to 4Bh by its ADDR pin), just powered up, its inputs
    /// at 0 V.
    pub fn new(variant: Variant, address: u8) -> Self {
        let mut device = Self {
            variant,
            address,
            inputs: [0.0; 4],
            pointer: CONVERSION,
            conversion: 0,
            config: CONFIG_RESET,
            lo_thresh: 0,
            hi_thresh: 0,
            state: State::PowerDown,
            now: 0,
            queue: 0,
            asserted: false,
            above: false,
            pulse: 0,
            phase: Phase::Idle,
        };
        device.power_on_reset();
        device
    }

    /// The device's variant.
    pub fn variant(&self) -> Variant {
        self.variant
    }

    /// The device's 7-bit address.
    pub fn address(&self) -> u8 {
        self.address
    }

    /// The time since power-up, in nanoseconds.
    pub fn now(&self) -> u64 {
        self.now
    }

    /// Sets the voltage of AIN0 to AIN3 (`index` 0 to 3, panics above) against GND, in volts.
    pub fn set_input(&mut self, index: usize, volts: f32) {
        self.inputs[index] = volts;
    }

    /// The voltage of AIN0 to AIN3 (`index` 0 to 3, panics above) against GND, in volts.
    pub fn input(&self, index: usize) -> f32 {
        self.inputs[index]
    }

    /// A conversion runs or is about to.
    pub fn converting(&self) -> bool {
        self.state != State::PowerDown
    }

    /// The Conversion register.
    pub fn conversion_register(&self) -> u16 {
        self.conversion
    }

    /// The Config register as a read gives it.
    pub fn config_register(&self) -> u16 {
        self.read_register(CONFIG)
    }

    /// The comparator asserts ALERT/RDY.
    pub fn comparator_asserted(&self) -> bool {
        self.asserted
    }

    /// ALERT/RDY is driven low; released (high through its pull-up) otherwise.
    pub fn alert_rdy_low(&self) -> bool {
        let config = self.config;
        if !self.variant.has_comparator() || config & COMP_QUE == COMP_QUE {
            return false;
        }
        let active = if self.ready_mode() {
            if config & MODE == 0 {
                self.pulse > 0
            } else {
                !self.converting()
            }
        } else {
            self.asserted
        };
        active != (config & COMP_POL != 0)
    }

    /// A read of the SMBus Alert Response Address (`0x0C`): while its comparator asserts, the
    /// device answers with its address in bits 7:1 and bit 0 set above Hi_thresh, clear below
    /// Lo_thresh, and deasserts; otherwise it does not answer. Of several devices answering, the
    /// lowest address wins the bus.
    pub fn alert_response(&mut self) -> Option<u8> {
        if !self.variant.has_comparator()
            || self.config & COMP_QUE == COMP_QUE
            || self.ready_mode()
            || !self.asserted
        {
            return None;
        }
        self.asserted = false;
        Some((self.address << 1) | u8::from(self.above))
    }

    /// A byte written to the general call address (`0x00`): `06h` resets the device to its
    /// power-up state, aborting the conversion in progress.
    pub fn general_call(&mut self, byte: u8) {
        if byte == GENERAL_CALL_RESET {
            self.power_on_reset();
        }
    }

    /// Lets `ns` nanoseconds go by.
    pub fn advance(&mut self, ns: u64) {
        let mut left = ns;
        while left > 0 {
            let step = self.next_event().map_or(left, |next| next.min(left));
            self.step(step);
            left -= step;
        }
    }

    /// Powers the device up again: the registers back to their power-up values, the device
    /// powered down, ALERT/RDY released. The inputs stay.
    pub fn power_on_reset(&mut self) {
        self.pointer = CONVERSION;
        self.conversion = 0;
        self.config = CONFIG_RESET;
        self.lo_thresh = self.threshold(LO_THRESH, LO_THRESH_RESET);
        self.hi_thresh = self.threshold(HI_THRESH, HI_THRESH_RESET);
        self.state = State::PowerDown;
        self.clear_comparator();
        self.pulse = 0;
    }

    fn clear_comparator(&mut self) {
        self.queue = 0;
        self.asserted = false;
        self.above = false;
    }

    /// A threshold as the register keeps it.
    fn threshold(&self, register: u8, value: u16) -> u16 {
        match (self.variant.is_12_bit(), register) {
            (false, _) => value,
            (true, HI_THRESH) => value | 0x000F,
            (true, _) => value & 0xFFF0,
        }
    }

    /// ALERT/RDY is a conversion-ready pin.
    fn ready_mode(&self) -> bool {
        self.hi_thresh & 0x8000 != 0 && self.lo_thresh & 0x8000 == 0
    }

    fn read_register(&self, register: u8) -> u16 {
        match register {
            CONVERSION => self.conversion,
            CONFIG if self.converting() => self.config & !OS,
            CONFIG => self.config | OS,
            LO_THRESH => self.lo_thresh,
            _ => self.hi_thresh,
        }
    }

    fn write_register(&mut self, register: u8, value: u16) {
        match register {
            CONVERSION => {}
            CONFIG => {
                self.config = value & !OS;
                if self.state == State::PowerDown && (value & MODE == 0 || value & OS != 0) {
                    self.state = State::PowerUp { left: POWER_UP };
                }
                if self.config & COMP_QUE == COMP_QUE {
                    self.clear_comparator();
                }
            }
            LO_THRESH => self.lo_thresh = self.threshold(LO_THRESH, value),
            _ => self.hi_thresh = self.threshold(HI_THRESH, value),
        }
    }

    fn setup(&self) -> Setup {
        Setup {
            mux: ((self.config >> 12) & 0x07) as u8,
            pga: ((self.config >> 9) & 0x07) as u8,
            dr: ((self.config >> 5) & 0x07) as u8,
        }
    }

    fn conversion_time(&self, setup: Setup) -> u64 {
        let rates = if self.variant.is_12_bit() {
            RATES_12
        } else {
            RATES_16
        };
        1_000_000_000 / u64::from(rates[usize::from(setup.dr)])
    }

    /// The code of the inputs for a conversion, as the Conversion register keeps it.
    fn code(&self, setup: Setup) -> u16 {
        let [ain0, ain1, ain2, ain3] = self.inputs;
        let volts = if self.variant.has_mux() {
            match setup.mux {
                0 => ain0 - ain1,
                1 => ain0 - ain3,
                2 => ain1 - ain3,
                3 => ain2 - ain3,
                4 => ain0,
                5 => ain1,
                6 => ain2,
                _ => ain3,
            }
        } else {
            ain0 - ain1
        };
        let range = if self.variant.has_comparator() {
            RANGES[usize::from(setup.pga)]
        } else {
            RANGES[2]
        };
        let full: i32 = if self.variant.is_12_bit() {
            2048
        } else {
            32768
        };
        let codes_per_volt = full as f32 * 1000.0 / f32::from(range);
        let scaled = (volts * codes_per_volt).clamp(-(full as f32), full as f32);
        let rounded = if scaled < 0.0 {
            scaled - 0.5
        } else {
            scaled + 0.5
        };
        let code = (rounded as i32).clamp(-full, full - 1);
        if self.variant.is_12_bit() {
            ((code << 4) as i16) as u16
        } else {
            code as i16 as u16
        }
    }

    /// The comparator after a conversion.
    fn compare(&mut self) {
        if !self.variant.has_comparator() || self.config & COMP_QUE == COMP_QUE {
            return;
        }
        if self.ready_mode() {
            if self.config & MODE == 0 {
                self.pulse = READY_PULSE;
            }
            return;
        }
        let value = self.conversion as i16;
        let above = value > self.hi_thresh as i16;
        let below = value < self.lo_thresh as i16;
        let window = self.config & COMP_MODE != 0;
        if above || (window && below) {
            self.queue = self.queue.saturating_add(1);
            let needed = 1 << (self.config & COMP_QUE);
            if self.queue >= needed {
                self.asserted = true;
                self.above = above;
            }
        } else {
            self.queue = 0;
        }
        if self.config & COMP_LAT == 0 {
            let release = if window { !above && !below } else { below };
            if release {
                self.asserted = false;
            }
        }
    }

    /// The time to the next event, `None` when nothing happens until a command.
    fn next_event(&self) -> Option<u64> {
        let state = match self.state {
            State::PowerDown => None,
            State::PowerUp { left } | State::Converting { left, .. } => Some(left.max(1)),
        };
        let pulse = (self.pulse > 0).then_some(self.pulse);
        match (state, pulse) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Lets `ns` go by, up to the next event.
    fn step(&mut self, ns: u64) {
        self.now += ns;
        self.pulse = self.pulse.saturating_sub(ns);
        match self.state {
            State::PowerDown => {}
            State::PowerUp { left } if left > ns => {
                self.state = State::PowerUp { left: left - ns };
            }
            State::PowerUp { .. } => self.start_conversion(),
            State::Converting { left, setup } if left > ns => {
                self.state = State::Converting {
                    left: left - ns,
                    setup,
                };
            }
            State::Converting { setup, .. } => {
                self.conversion = self.code(setup);
                if self.config & MODE == 0 {
                    self.start_conversion();
                } else {
                    self.state = State::PowerDown;
                }
                self.compare();
            }
        }
    }

    fn start_conversion(&mut self) {
        let setup = self.setup();
        self.state = State::Converting {
            left: self.conversion_time(setup),
            setup,
        };
    }
}

impl I2cTarget for Ads1x1x {
    fn start(&mut self, read: bool) -> bool {
        self.phase = if read {
            let value = self.read_register(self.pointer);
            Phase::Reading { sent: 0, value }
        } else {
            Phase::Writing { count: 0, msb: 0 }
        };
        true
    }

    fn write(&mut self, byte: u8) -> bool {
        let Phase::Writing { count, msb } = self.phase else {
            return false;
        };
        match count {
            0 => self.pointer = byte & 0x03,
            1 => {}
            2 => self.write_register(self.pointer, u16::from_be_bytes([msb, byte])),
            _ => return false,
        }
        self.phase = Phase::Writing {
            count: count + 1,
            msb: byte,
        };
        true
    }

    fn read(&mut self, _ack: bool) -> u8 {
        let Phase::Reading { sent, value } = self.phase else {
            return 0xFF;
        };
        self.phase = Phase::Reading {
            sent: sent.saturating_add(1),
            value,
        };
        match sent {
            0 => {
                if self.pointer == CONVERSION && self.config & COMP_LAT != 0 {
                    self.asserted = false;
                }
                (value >> 8) as u8
            }
            1 => value as u8,
            _ => 0xFF,
        }
    }

    fn stop(&mut self) {
        self.phase = Phase::Idle;
    }
}

#[cfg(test)]
mod tests;
