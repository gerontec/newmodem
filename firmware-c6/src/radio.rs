//! The radio of the ESP32-C6 as a receiver of plain samples.
//!
//! As on the ESP32-S3 (`firmware/src/radio.rs`), an engine that is meant for
//! testing writes what comes out of the converters to memory. Where its
//! registers are is known from the esp-sdr project. The analogue part is
//! brought up by Espressif's library, through `esp-phy`. There is nothing here
//! that switches the transmitter on.

use core::ptr::{read_volatile, write_volatile};

use esp_phy::PhyInitGuard;

/// Most samples in one recording.
pub const LONGEST: usize = 16_383;

/// Where recordings go: a piece of 64 KB between the variables and the stack,
/// which is at the end of the memory. The processor has to stay away from it
/// while the engine writes.
const BANK: usize = 0x4084_0000;
const BANK_END: usize = 0x4085_0000;
const BANK_BIT: u32 = 1 << 10;
/// Which pieces of memory belong to the engine.
const MEMORY_USE: usize = 0x6009_5004;

const CONTROL: usize = 0x600a_9004;
const RUN: u32 = 1 << 31;
const TRIGGER: u32 = 1 << 19;
const DONE: u32 = 1 << 18;
/// A fifth of 80 MS/s.
const RATE_16M: u32 = 3 << 15;
/// Kind of source, and which of its signals.
const SOURCE: usize = 0x600a_9008;
const SIGNALS: usize = 0x600a_9014;

unsafe extern "C" {
    /// The end of the variables, and of the stack.
    static _stack_end: u32;
    fn phy_wifi_enable_set(on: u32);
    fn chip_v7_set_chan(mhz: u32, bandwidth: u32);
    fn phy_set_freq(mhz: u32, khz: i32);
    fn ram_stop_tx_tone(on: u32);
    fn pbus_workmode();
    fn rom_pbus_xpd_tx_off();
    fn ram_pbus_xpd_rx_on(on: u32);
    fn set_rxclk_en(on: u32);
    fn rom_chip_i2c_readReg(block: u32, host: u32, register: u32) -> u8;
    fn rom_chip_i2c_writeReg(block: u32, host: u32, register: u32, value: u32);
}

/// Reads a register.
#[inline(always)]
pub(crate) fn peek(at: usize) -> u32 {
    // SAFETY: only called with registers of the chip.
    unsafe { read_volatile(at as *const u32) }
}

/// Writes a register.
#[inline(always)]
pub(crate) fn poke(at: usize, value: u32) {
    // SAFETY: as above.
    unsafe { write_volatile(at as *mut u32, value) }
}

/// Changes the bits of `mask` in a register of the analogue part.
fn analogue(block: u32, register: u32, mask: u8, bits: u8) {
    // SAFETY: functions in ROM that take turns with the library's.
    unsafe {
        let old = rom_chip_i2c_readReg(block, 1, register);
        rom_chip_i2c_writeReg(block, 1, register, (old & !mask | bits & mask) as u32);
    }
}

/// The system timer: 16 MHz, from the same crystal as the samples.
#[inline(always)]
pub fn clock() -> u64 {
    const ASK: usize = 0x6000_a004;
    const HIGH: usize = 0x6000_a040;
    const LOW: usize = 0x6000_a044;
    poke(ASK, 1 << 30);
    while peek(ASK) & 1 << 29 == 0 {}
    (peek(HIGH) as u64) << 32 | peek(LOW) as u64
}

/// Starts the engine at `at` and waits for it, for 20 ms at most. Returns when
/// it started, and what it said. In RAM, so that nothing is late.
#[esp_hal::ram]
fn engine(at: u64, go: u32) -> (u64, u32) {
    let mut now = clock();
    while now < at {
        now = clock();
    }
    poke(CONTROL, go | RUN);
    poke(CONTROL, go | RUN | TRIGGER);
    poke(CONTROL, go | RUN);
    let mut state = 0;
    while state & DONE == 0 && clock() - now < 320_000 {
        state = peek(CONTROL);
    }
    poke(CONTROL, 0);
    (now, state)
}

/// The receiver.
pub struct Receiver {
    _phy: PhyInitGuard<'static>,
}

/// The engine did not finish; holds its control register.
#[derive(Debug)]
pub struct Stuck(#[allow(dead_code)] pub u32);

impl Receiver {
    /// Brings the radio up, and tells `report` how far it is. The transmitter
    /// stays off.
    ///
    /// # Panics
    /// If the program's variables or its stack reach into the memory for
    /// recordings.
    pub fn new(mut report: impl FnMut(&str)) -> Self {
        let here = 0u32;
        assert!(&raw const _stack_end as usize <= BANK, "variables in the way");
        assert!(&raw const here as usize > BANK_END + 16_384, "stack in the way");
        // All clocks of the radio, which `esp-phy` leaves to its caller, and
        // those of the engine.
        poke(0x600a_9804, u32::MAX);
        poke(0x600a_9814, 0x7_ffff);
        poke(0x600a_980c, u32::MAX);
        const SLOW_CLOCKS: usize = 0x600a_f018;
        poke(SLOW_CLOCKS, peek(SLOW_CLOCKS) | 0xf);
        let phy = esp_phy::enable_phy();
        report("library is up");
        // SAFETY: after the library has been set up.
        unsafe { phy_wifi_enable_set(1) };
        let mut s = Self { _phy: phy };
        s.tune(2_412, 0, report);
        s
    }

    /// Tunes to `mhz` and `khz`, with the transmitter off. Tells `report`
    /// how far it is.
    pub fn tune(&mut self, mhz: u32, khz: i32, mut report: impl FnMut(&str)) {
        // The oscillator does not reach the lower bands by itself, but can be
        // divided by 6/5.
        const DIVIDED: u8 = 1 << 3;
        let wanted = (mhz * 1_000) as i32 + khz;
        let divide = wanted < 2_210_000;
        let own = if divide { wanted + (wanted + 2) / 5 } else { wanted };
        analogue(0x62, 16, DIVIDED, 0);
        // SAFETY: the library is set up, and this is the only thread.
        unsafe {
            // Calibrates on a channel it knows, then goes where we want.
            chip_v7_set_chan(2_412, 0);
            report("channel");
            phy_set_freq(own as u32 / 1_000, own % 1_000);
            report("frequency");
            ram_stop_tx_tone(1);
            pbus_workmode();
            rom_pbus_xpd_tx_off();
            ram_pbus_xpd_rx_on(1);
            set_rxclk_en(1);
        }
        report("receiver on");
        self.gain(None);
        analogue(0x62, 16, DIVIDED, if divide { DIVIDED } else { 0 });
        let start = clock();
        while clock() - start < 48_000 {}
    }

    /// Holds the gain at a step, or lets the hardware find it.
    pub fn gain(&mut self, step: Option<u8>) {
        // Bit 23 holds the step in the high byte. It has to be seen to rise.
        const GAIN: usize = 0x600a_702c;
        let free = peek(GAIN) & 0x007f_ffff;
        poke(GAIN, free);
        if let Some(step) = step {
            poke(GAIN, free | (step as u32) << 24);
            esp_hal::delay::Delay::new().delay_micros(2);
            poke(GAIN, free | (step as u32) << 24 | 1 << 23);
            esp_hal::delay::Delay::new().delay_micros(2);
        }
    }

    /// Narrows the receiver's filter until the next tuning: 0 is about 54 MHz
    /// wide, 32 about 20 and 48 about 15 (measured by the esp-sdr project).
    /// What is wider than the sample rate folds onto the recording.
    pub fn filter(&mut self, code: u8) {
        analogue(0x67, 4, 0x3f, code);
        analogue(0x67, 5, 0x3f, code);
    }

    /// Records `count` samples, the first at `at` on the [`clock`]. They stay
    /// in place until the next recording. Also returns when it started.
    pub fn record(&mut self, at: u64, count: usize) -> Result<(u64, &'static [u32]), Stuck> {
        assert!(count <= LONGEST);
        let before = peek(MEMORY_USE);
        poke(CONTROL, 0);
        poke(SIGNALS, peek(SIGNALS) & !0x01ff_ffff | 1 << 6 | 2 << 12 | 3 << 18);
        poke(SOURCE, peek(SOURCE) & !0x7_8000 | 15 << 15);
        let go = RATE_16M | count as u32;
        // Clears what is left of the last time.
        poke(CONTROL, go | DONE);
        poke(MEMORY_USE, before & !0xf00 | BANK_BIT);
        let (started, state) = engine(at, go);
        poke(MEMORY_USE, before);
        // Only now does the memory belong to the processor again.
        peek(MEMORY_USE);
        if state & DONE == 0 {
            return Err(Stuck(state));
        }
        // SAFETY: nothing else uses the bank, and the engine has stopped.
        Ok((started, unsafe { core::slice::from_raw_parts(BANK as *const u32, count) }))
    }
}
