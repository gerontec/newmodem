//! Receiving bursts of the link, the same for the cell and for the phone.

use crate::link::{self, Modem, BURSTS, ROOM, RX_BURST, SLOT};
use crate::radio::{clock, Receiver};

/// Samples before the moment at which a burst should start.
const EARLY: usize = 1_600;

/// Reads the burst that should start at `at`, if there is one: whether it is
/// right, its signal to noise ratio, and how much later it was, in ticks.
#[inline(never)]
pub fn read(receiver: &mut Receiver, modem: &mut Modem, at: u64, payload: &mut [u8; ROOM]) -> Option<(bool, f32, i64)> {
    if clock() + 1_600 > at - EARLY as u64 {
        return None;
    }
    let (began, words) = receiver.record(at - EARLY as u64, 16_000).ok()?;
    let start = Modem::edge(words, 256, 16_000 - RX_BURST - 64)?;
    let (right, ratio) = modem.receive(words, start, payload);
    Some((right, ratio, began as i64 + start as i64 - at as i64))
}

impl Result {
    /// The mean level of the right bursts in decibels below full scale.
    pub fn level_db(&self) -> f32 {
        nrwave::phy::cells::decibels(self.level)
    }
}

#[derive(Default)]
pub struct Result {
    pub right: u32,
    pub wrong: u32,
    /// The longest that reading one took.
    pub micros: u32,
    /// Sum of the ratios of the right ones divided by their number.
    pub noise: f32,
    /// The mean power of the right ones, 1 for a tone of full scale.
    pub level: f32,
    /// How much later the bursts came in the end.
    pub shift: i64,
}

/// Takes the bursts of the speed test, the first at `at`.
#[inline(never)]
pub fn test(receiver: &mut Receiver, modem: &mut Modem, at: u64) -> Result {
    let mut r = Result::default();
    let mut m = [0; ROOM];
    for i in 0..BURSTS {
        let due = (at + i * SLOT).wrapping_add_signed(r.shift);
        let got = read(receiver, modem, due, &mut m);
        r.micros = r.micros.max(clock().saturating_sub(due) as u32 / 16);
        match got {
            // The very same bits, not only a checksum that fits.
            Some((true, ratio, late)) if m == link::test(i as u16) => {
                r.right += 1;
                r.noise += ratio;
                r.level += modem.level;
                // The crystals differ.
                if late.abs() > 24 {
                    r.shift += late / 2;
                }
            }
            _ => r.wrong += 1,
        }
        // Nobody is sending.
        if i == 30 && r.right == 0 {
            r.wrong = BURSTS as u32;
            break;
        }
    }
    r.noise /= r.right.max(1) as f32;
    r.level /= r.right.max(1) as f32;
    r
}
