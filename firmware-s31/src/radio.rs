//! The radio of the ESP32-S31 as a receiver of plain samples.
//!
//! **Not yet tried on a board.** As on the ESP32-C6 (`firmware-c6`), an engine
//! that is meant for testing writes what comes out of the converters to
//! memory. Where its registers are is known from the esp-sdr project. The
//! analogue part is brought up by Espressif's library, through `esp-phy`.
//! There is nothing here that switches the transmitter on.

use core::ptr::{read_volatile, write_volatile};

use esp_phy::PhyInitGuard;

/// Most samples in one recording.
pub const LONGEST: usize = 16_383;

/// The half of the memory that belongs to the engine while it writes, all of
/// it. The variables and the stack have to be below.
pub const BANK: usize = 0x2f04_0000;
/// Where in there recordings go.
const SAMPLES: usize = 0x2f06_0000;
/// Words that fit there; the memory of the ROM is behind.
const ROOM: u32 = 26_624;
/// Samples at the start that are thrown away.
const SETTLE: u32 = 256;
/// Who owns that memory.
const MEMORY_USE: usize = 0x2058_6114;
const MEMORY_CLOCK: usize = 0x2058_603c;

const CONTROL: usize = 0x2010_9004;
const RUN: u32 = 1 << 31;
const TRIGGER: u32 = 1 << 19;
const CLEAR: u32 = 1 << 18;
const ENABLE: u32 = 1 << 17;
/// Bits of [`CONTROL`] that are ours. The others have to stay as they are.
const OURS: u32 = 0x803f_ffff;
/// The rate, the source, and how many words have been written.
const MODE: usize = 0x2010_9008;
const WRITTEN: u32 = 0x1_ffff;
const SIGNALS: usize = 0x2010_9018;

unsafe extern "C" {
    /// The end of the variables.
    static _stack_end: u32;
    fn phy_chip_set_chan(mhz: u32, bandwidth: u32);
    fn phy_set_freq(mhz: u32, khz: i32);
    fn phy_stop_tx_tone(on: u32);
    fn phy_pbus_workmode();
    fn phy_pbus_xpd_tx_off();
    fn phy_pbus_xpd_rx_on(on: u32);
    fn phy_set_rxclk_en(on: u32);
    fn phy_force_rx_gain(on: u32, step: u32);
    fn phy_i2c_readReg(block: u32, host: u32, register: u32) -> u8;
    fn phy_i2c_writeReg(block: u32, host: u32, register: u32, value: u32);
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
        let old = phy_i2c_readReg(block, 1, register);
        phy_i2c_writeReg(block, 1, register, (old & !mask | bits & mask) as u32);
    }
}

/// The system timer: 16 MHz, from the same crystal as the samples.
#[inline(always)]
pub fn clock() -> u64 {
    const ASK: usize = 0x2039_9004;
    const HIGH: usize = 0x2039_9040;
    const LOW: usize = 0x2039_9044;
    poke(ASK, 1 << 30);
    while peek(ASK) & 1 << 29 == 0 {}
    (peek(HIGH) as u64) << 32 | peek(LOW) as u64
}

/// Changes the bits of `mask` in a register.
fn change(at: usize, mask: u32, bits: u32) {
    poke(at, peek(at) & !mask | bits);
}

/// Starts the engine at `at` and waits until it has written `count` words, for
/// 20 ms at most. Returns when it started, when it was done, and how many
/// words there are. In RAM, so that nothing is late, and without touching the
/// memory of the engine.
#[esp_hal::ram]
fn engine(at: u64, idle: u32, count: u32) -> (u64, u64, u32) {
    let mut start = clock();
    while start < at {
        start = clock();
    }
    poke(CONTROL, idle | RUN);
    poke(CONTROL, idle | RUN | TRIGGER);
    poke(CONTROL, idle | RUN);
    let mut now = start;
    let mut written = 0;
    // It goes round in circles, so it has to be stopped in time.
    while written < count && now - start < 320_000 {
        written = peek(MODE) & WRITTEN;
        now = clock();
    }
    poke(CONTROL, idle);
    (start, now, written)
}

/// The receiver.
pub struct Receiver {
    _phy: PhyInitGuard<'static>,
    /// What [`CONTROL`] holds between recordings.
    idle: u32,
    /// The divider that makes 16 MS/s.
    divider: u32,
}

/// The engine did not finish; holds the words it wrote.
#[derive(Debug)]
pub struct Stuck(#[allow(dead_code)] pub u32);

impl Receiver {
    /// Brings the radio up, and tells `report` how far it is. The transmitter
    /// stays off.
    ///
    /// # Panics
    /// If the program's variables or its stack reach into the memory for
    /// recordings, or if no divider makes 16 MS/s.
    pub fn new(mut report: impl FnMut(&str)) -> Self {
        let here = 0u32;
        assert!(&raw const _stack_end as usize + 16_384 <= BANK, "variables in the way");
        assert!((&raw const here as usize) < BANK, "stack in the way");
        let phy = esp_phy::enable_phy();
        report("library is up");
        // The clocks of the radio and of the engine.
        poke(0x2010_9c04, u32::MAX);
        change(0x2010_9c08, 0, 1 << 31);
        change(0x2010_9c14, 0, 0xe400);
        change(0x2010_9c0c, 0xff00_f000, 0x4400_4000);
        change(0x2010_9c10, 0, 1 << 31);
        change(0x2010_9c10, 1 << 31, 0);
        change(MEMORY_CLOCK, 0, 1);
        // The way from the converters to the engine.
        change(0x2010_08cc, 0x0078_0000, 0);
        change(0x2010_70b8, 7, 1);
        change(0x2010_0800, 0, 1 << 2);
        change(0x2010_900c, 1 << 31, 0);
        change(SIGNALS, 0x00ff_ffff, 24 | 25 << 6 | 26 << 12 | 27 << 18 | 1 << 24);
        let idle = peek(CONTROL) & !OURS | ROOM | ENABLE;
        let mut s = Self { _phy: phy, idle, divider: 0 };
        s.tune(2_412, 0, &mut report);
        // Which divider makes 16 MS/s is not written anywhere: find out.
        s.divider = (0..16)
            .find(|&d| {
                s.divider = d;
                // The timer has 16 MHz as well: as many ticks as words.
                matches!(s.run(0, 8_000), (start, end, n)
                    if n >= 8_000 && (end - start).abs_diff(n as u64) < 160)
            })
            .expect("a divider for 16 MS/s");
        report("rate found");
        s
    }

    /// Tunes to `mhz` and `khz`, with the transmitter off. Tells `report`
    /// how far it is.
    pub fn tune(&mut self, mhz: u32, khz: i32, mut report: impl FnMut(&str)) {
        // SAFETY: the library is set up, and this is the only thread.
        unsafe {
            // Calibrates on a channel it knows, then goes where we want.
            phy_chip_set_chan(2_412, 0);
            report("channel");
            phy_set_freq(mhz, khz);
            report("frequency");
            phy_stop_tx_tone(1);
            phy_pbus_workmode();
            phy_pbus_xpd_tx_off();
            phy_pbus_xpd_rx_on(1);
            phy_set_rxclk_en(1);
        }
        report("receiver on");
        self.gain(None);
        let start = clock();
        while clock() - start < 48_000 {}
    }

    /// Holds the gain at a step, or lets the hardware find it.
    pub fn gain(&mut self, step: Option<u8>) {
        // SAFETY: as above.
        unsafe { phy_force_rx_gain(step.is_some() as u32, step.unwrap_or(0) as u32) };
    }

    /// Narrows the receiver's filter until the next tuning: 0 is about 54 MHz
    /// wide, 32 about 18 and 48 about 15 (measured by the esp-sdr project).
    /// What is wider than the sample rate folds onto the recording.
    pub fn filter(&mut self, code: u8) {
        analogue(0x67, 4, 0x3f, code);
        analogue(0x67, 5, 0x3f, code);
    }

    /// Runs the engine for `count` words, from `at` on.
    fn run(&mut self, at: u64, count: u32) -> (u64, u64, u32) {
        change(MODE, 0x01fe_0000, self.divider << 21 | 3 << 17);
        poke(MEMORY_USE, 0xff00_0000);
        // SAFETY: only orders reads and writes.
        unsafe { core::arch::asm!("fence") };
        poke(CONTROL, self.idle | CLEAR);
        poke(CONTROL, self.idle);
        let done = engine(at, self.idle, count);
        poke(MEMORY_USE, 0);
        // SAFETY: as above. Now the memory belongs to the processor again.
        unsafe { core::arch::asm!("fence") };
        done
    }

    /// Records `count` samples, the first at `at` on the [`clock`]. They stay
    /// in place until the next recording. Also returns when it started.
    pub fn record(&mut self, at: u64, count: usize) -> Result<(u64, &'static [u32]), Stuck> {
        assert!(count <= LONGEST);
        let all = count as u32 + SETTLE;
        let (started, _, written) = self.run(at - SETTLE as u64, all);
        if written < all || written >= ROOM {
            return Err(Stuck(written));
        }
        let first = SAMPLES + SETTLE as usize * 4;
        // SAFETY: nothing else uses the bank, and the engine has stopped.
        Ok((started + SETTLE as u64, unsafe { core::slice::from_raw_parts(first as *const u32, count) }))
    }
}
