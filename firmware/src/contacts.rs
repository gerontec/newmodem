//! The wires to a SIM card or an eSIM chip: ISO 7816-3, bit by bit. The card's
//! clock comes from elsewhere and has to be [`CLOCK_KHZ`]. Its supply is on
//! all the time.

use esp_hal::gpio::{DriveMode, Flex, OutputConfig, Pull};
use nrwave::card::Contacts;

use crate::radio::clock;

/// The card's clock. Between 1 and 5 MHz.
pub const CLOCK_KHZ: u32 = 2_500;
/// Ticks (16 MHz) of a number of bits, in tenths of a bit: one takes 372
/// periods of the card's clock.
const fn bits(tenths: u32) -> u64 {
    tenths as u64 * 372 * 16_000 / CLOCK_KHZ as u64 / 10
}
/// How long the card may think: 9600 bits.
const PATIENCE: u64 = bits(96_000);
/// How often a broken character is said again.
const TRIES: u32 = 4;

fn until(when: u64) {
    while clock() < when {}
}

/// The wires.
pub struct Wires<'a> {
    reset: Flex<'a>,
    line: Flex<'a>,
    /// When this side may talk again.
    free: u64,
}

impl<'a> Wires<'a> {
    /// `line` needs a resistor of some 10 kiloohms to the card's supply.
    pub fn new(mut reset: Flex<'a>, mut line: Flex<'a>) -> Self {
        reset.set_low();
        reset.set_output_enable(true);
        // Both sides only ever pull it low.
        line.set_high();
        line.apply_output_config(&OutputConfig::default().with_drive_mode(DriveMode::OpenDrain).with_pull(Pull::Up));
        line.set_input_enable(true);
        line.set_output_enable(true);
        Self { reset, line, free: 0 }
    }

    /// Whether the data line is high when nobody talks, and follows this side.
    pub fn works(&mut self) -> bool {
        self.reset.set_low();
        let mut follows = true;
        for high in [true, false, true] {
            self.line.set_level(high.into());
            until(clock() + bits(10));
            follows &= self.line.is_high() == high;
        }
        follows
    }

    /// Holds the card in reset, so that it is quiet.
    pub fn rest(&mut self) {
        self.reset.set_low();
        self.line.set_high();
    }
}

impl Contacts for Wires<'_> {
    fn reset(&mut self) {
        self.rest();
        // More than 400 periods of its clock.
        until(clock() + bits(50));
        self.reset.set_high();
    }

    fn send(&mut self, byte: u8) -> Option<()> {
        let odd = byte.count_ones() & 1;
        // A start bit, the lowest bit first, and an even number of ones.
        let frame = (byte as u32) << 1 | odd << 9 | 1 << 10;
        for _ in 0..TRIES {
            until(self.free);
            let start = clock();
            for i in 0..11 {
                self.line.set_level((frame >> i & 1 == 1).into());
                if i < 10 {
                    until(start + bits(10 * (i + 1)));
                }
            }
            // The card pulls the line low if it did not get it.
            until(start + bits(110));
            let taken = self.line.is_high();
            self.free = start + bits(if taken { 120 } else { 140 });
            if taken {
                return Some(());
            }
        }
        None
    }

    fn receive(&mut self) -> Option<u8> {
        for _ in 0..TRIES {
            let begun = clock();
            while self.line.is_high() {
                if clock() - begun > PATIENCE {
                    return None;
                }
            }
            let start = clock();
            let mut got = 0;
            for i in 0..9 {
                until(start + bits(15 + 10 * i));
                got |= (self.line.is_high() as u32) << i;
            }
            // The other way round it takes a little longer.
            self.free = start + bits(170);
            if got.count_ones() & 1 == 0 {
                // Its last bit has to be over before the next can be seen.
                until(start + bits(102));
                return Some(got as u8);
            }
            until(start + bits(105));
            self.line.set_low();
            until(start + bits(120));
            self.line.set_high();
            until(start + bits(125));
        }
        None
    }
}
