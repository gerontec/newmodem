//! Plays samples at a given moment through the engine that is the twin of the
//! one that records. Only for the 2.4 GHz band, where no licence is needed,
//! see `link::MHZ`.

use crate::radio::{self, clock, peek, poke};

const CONTROL: usize = 0x6003_3d64;
/// Cycles of the processor for a sample at 40 MHz.
const CYCLES: u32 = 6;
/// Two pieces of memory that the engine can read, and their bits. To the
/// linker they are the first stack, which nobody uses any more.
const BANKS: [(usize, u32); 2] = [(0x3fcc_0000, 1 << 1), (0x3fcd_0000, 1 << 2)];
const BANK: usize = 16_384;
/// Samples that are lost when it goes from one to the other.
const HOLE: usize = 24;

/// All of it, for four samples at a time. Not while the engine runs.
pub fn banks() -> [&'static mut [[u32; 4]]; 2] {
    // SAFETY: nothing of ours is there, see above, and nobody keeps this.
    BANKS.map(|b| unsafe { core::slice::from_raw_parts_mut(b.0 as *mut [u32; 4], BANK / 4) })
}

/// Sets a sample. Not while the engine runs.
#[inline(always)]
pub fn put(i: usize, word: u32) {
    if i < 2 * BANK {
        // SAFETY: nothing of ours is there, see above.
        unsafe { ((BANKS[i / BANK].0) as *mut u32).add(i % BANK).write_volatile(word) };
    }
}

/// The broadcast, from 16-bit pairs with a peak of 32,000. Returns its length.
pub fn put_signal(signal: &[u8], peak: i32) -> usize {
    for (i, s) in signal.chunks_exact(4).enumerate() {
        let part = |lo: u8, hi: u8| (i16::from_le_bytes([lo, hi]) as i32 * peak >> 15) as u32 & 0x3ff;
        put(i, part(s[0], s[1]) | part(s[2], s[3]) << 10);
    }
    signal.len() / 4
}

/// Sends `count` samples at `at`, or nothing if it is too late for that.
pub fn play(at: u64, count: usize) -> bool {
    play_from(at, count, 0)
}

/// The second piece alone, for up to [`SECOND`] samples: a recording uses the
/// first one and leaves them alone.
pub const SECOND: usize = BANK - HOLE;
pub fn second() -> &'static mut [u32] {
    // SAFETY: nothing of ours is there, see above, and nobody keeps this.
    unsafe { core::slice::from_raw_parts_mut(BANKS[1].0 as *mut u32, BANK) }
}

/// As [`play`], from the piece of memory `first` on.
#[esp_hal::ram]
pub fn play_from(at: u64, count: usize, first: usize) -> bool {
    if clock() + 1_600 > at {
        return false;
    }
    while clock() < at - 1_500 {}
    let used = peek(radio::MEMORY_USE);
    let free = used & !0xf;
    radio::turn_to_transmit();
    // From here on count cycles, which is finer.
    let left = at.saturating_sub(clock()) as u32 * 15;
    let start = cycles().wrapping_add(left);
    let mut from = 0;
    for bank in BANKS.into_iter().skip(first) {
        if from >= count {
            break;
        }
        let begin = start.wrapping_add(from as u32 * CYCLES);
        let go = radio::RUN | (count - from).min(BANK - HOLE) as u32;
        wait(begin.wrapping_sub(70));
        poke(CONTROL, 0);
        poke(radio::MEMORY_USE, free | bank.1);
        wait(begin);
        poke(CONTROL, go);
        poke(CONTROL, go | radio::TRIGGER);
        poke(CONTROL, go);
        from += BANK;
    }
    wait(start.wrapping_add(count as u32 * CYCLES));
    poke(CONTROL, 0);
    radio::turn_to_receive();
    poke(radio::MEMORY_USE, used);
    true
}

#[inline(always)]
pub fn cycles() -> u32 {
    let count: u32;
    // SAFETY: reads a counter.
    unsafe { core::arch::asm!("rsr.ccount {0}", out(reg) count, options(nomem, nostack)) };
    count
}

#[inline(always)]
fn wait(until: u32) {
    while (until.wrapping_sub(cycles()) as i32) > 0 {}
}
