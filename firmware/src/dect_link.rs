//! Both sides of a connection in the manner of DECT between our own two boards,
//! at the lower end of the 2.4 GHz band that needs no licence. Frames of 10 ms,
//! packets of 424 bits at 1.152 Mbit/s with Gaussian frequency shift keying,
//! the phone 5 ms after the base. Instead of speech there is known noise, to
//! count wrong bits. It is not for real DECT equipment, which cannot hear it.

use crate::dect_field::{self, checksum, read};

/// Ticks of 16 MHz.
pub const FRAME: u64 = 160_000;
pub const HALF: u64 = 80_000;
/// Middle of the channel, 1.728 MHz wide: 2402.1 to 2403.9 MHz.
pub const MHZ: u32 = 2_403;
/// Header kinds: who the base is, about the system, about the connection, and
/// ours: how well the other side is heard.
pub const NAME: u64 = 3;
pub const SYSTEM: u64 = 4;
pub const MAC: u64 = 6;
pub const OURS: u64 = 5;
/// Not that of any maker.
pub const IDENTITY: u64 = 0x7e58;
/// Messages about the connection.
pub const REQUEST: u64 = 0x00 << 32;
pub const CONFIRM: u64 = 0x04 << 32;
pub const RELEASE: u64 = 0x0f << 32;

pub fn message(kind: u64, rest: u64) -> u64 {
    kind << 45 | rest & 0xff_ffff_ffff
}

/// Bits of a packet after the sync word and the control field.
pub const NOISE: usize = 324;
const BITS: usize = 96 + NOISE + 4;
/// Samples at 40 MHz of a rise or fall, and of all.
const RAMP: usize = 40;
pub const TX: usize = (BITS * 625).div_ceil(18) + 2 * RAMP;
/// Samples at 16 MHz to record from [`dect_field::LEAD`] before a packet on.
pub const RX: usize = dect_field::LEAD + BITS * 125 / 9 + 320;
/// From the first sample that is played to the first bit, in ticks.
pub const RISE: u64 = RAMP as u64 * 2 / 5;

/// What is sent instead of speech.
fn noise(base: bool) -> impl Iterator<Item = bool> {
    let mut state = if base { 0x6465_6374u32 } else { 0x7068_6f6e };
    core::iter::repeat_with(move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state >> 31 != 0
    })
}

/// All bits of a packet.
fn bits(base: bool, field: u64) -> impl Iterator<Item = bool> {
    let sync = if base { 0xaaaa_e98au32 } else { !0xaaaa_e98a };
    let all = field << 16 | checksum(field) as u64;
    (0..32).rev().map(move |i| sync >> i & 1 != 0).chain((0..64).rev().map(move |i| all >> i & 1 != 0)).chain(noise(base).take(NOISE + 4))
}

const FINE: usize = 64;
pub struct Sender {
    /// A turn as words for the converter: the real part lowest.
    circle: [u32; 1024],
    /// How far the filter has come from one bit to the next.
    step: [i32; FINE],
    amplitude: f32,
}

fn word(re: f32, im: f32) -> u32 {
    let part = |x: f32| (x + if x < 0.0 { -0.5 } else { 0.5 }) as i32 as u32 & 0x3ff;
    part(re) | part(im) << 10
}

impl Sender {
    pub fn new(amplitude: f32) -> Self {
        let mut circle = [0; 1024];
        let (mut c, mut s) = (1.0f64, 0.0f64);
        // Of 1/1024 of a turn.
        let (dc, ds) = (0.999_981_175_282_601_1, 0.006_135_884_649_154_475);
        for w in circle.iter_mut() {
            *w = word(c as f32 * amplitude, s as f32 * amplitude);
            (c, s) = (c * dc - s * ds, s * dc + c * ds);
        }
        // Integral of the Gaussian with a bandwidth of half the bit rate, from
        // half a bit before the edge to half a bit after it.
        let bell = |t: f32| {
            let y = 1.0 - 7.118 * t * t / 256.0;
            (0..8).fold(y, |y, _| y * y)
        };
        let mut step = [0; FINE];
        let mut sum = 0.0;
        let total: f32 = (0..FINE).map(|i| bell((i as f32 + 0.5) / FINE as f32 - 0.5)).sum();
        for (i, v) in step.iter_mut().enumerate() {
            sum += bell((i as f32 + 0.5) / FINE as f32 - 0.5);
            *v = (sum / total * 32_768.0) as i32;
        }
        Self { circle, step, amplitude }
    }

    /// Makes a packet. Returns how many samples it has.
    #[inline(never)]
    pub fn make(&self, base: bool, field: u64, out: &mut [u32]) -> usize {
        /// A quarter of the bit rate up or down, as part of 2^32 a sample.
        const SHIFT: i64 = (288_000i64 << 32) / 40_000_000;
        let level = |b: bool| if b { 1i32 } else { -1 };
        let mut bits = bits(base, field).map(level);
        let mut phase = 0u32;
        // From the middle of one bit to that of the next the filter goes over
        // from the one to the other.
        let mut now = bits.next().unwrap_or(1);
        let mut next = now;
        // Place between the two middles, in 625ths of a bit.
        let mut place = 312u32;
        let turn = |x: i32| (SHIFT as i32 >> 15) * x;
        for w in out[..TX].iter_mut() {
            let part = self.step[(place as usize * FINE) / 625];
            let x = now * 32_768 + (next - now) * part;
            *w = self.circle[(phase >> 22) as usize];
            phase = phase.wrapping_add(turn(x) as u32);
            place += 18;
            if place >= 625 {
                place -= 625;
                now = next;
                next = bits.next().unwrap_or(now);
            }
        }
        for i in 0..RAMP {
            let half = |w: u32, up: u32| ((w << up) as i32 >> 22) as f32;
            let less = i as f32 / RAMP as f32;
            for k in [i, TX - 1 - i] {
                out[k] = word(half(out[k], 22) * less, half(out[k], 12) * less);
            }
        }
        let _ = self.amplitude;
        TX
    }
}

/// A packet as it was heard.
#[derive(Clone, Copy, Debug)]
pub struct Heard {
    pub field: u64,
    /// The sample at which it began, in sixteenths.
    pub start: usize,
    /// Wrong bits out of [`NOISE`].
    pub wrong: u32,
    /// How far off the carrier was.
    pub khz: f32,
    /// Its power, 1 for a tone of full scale.
    pub level: f32,
}

/// Reads the packet of the `base`, or of the phone, that should begin at the
/// sample `expected`, at most `near` away from it.
#[inline(never)]
pub fn hear(words: &[u32], base: bool, expected: usize, near: usize) -> Option<Heard> {
    let found = read(words, 0, expected, near).filter(|f| f.base == base)?;
    let half = |w: u32, up: u32| (w << up) as i32 >> 22;
    let start = found.start;
    let end = (start + BITS * 125 / 9).min(words.len());
    // The phase turns both ways as often, so that the mean is the converter's own.
    let mean = words[start..end].iter().fold((0, 0), |s, &w| (s.0 + half(w, 12), s.1 + half(w, 22)));
    let count = (end - start) as i32;
    let (i0, q0) = (mean.0 / count, mean.1 / count);
    let power = words[start..end].iter().step_by(8).map(|&w| (half(w, 12) - i0).pow(2) + (half(w, 22) - q0).pow(2)).sum::<i32>();
    let level = power as f32 / (count / 8) as f32 / (512.0 * 512.0);
    // Between two bits.
    let edge = |bit: usize| {
        let from = start + bit * 125 / 9;
        words.get(from..from + 12).map(|w| w.iter().fold((0, 0), |s, &w| (s.0 + half(w, 12) - i0, s.1 + half(w, 22) - q0)))
    };
    let mut last = edge(0)?;
    // The turn during ones and during zeros.
    let mut turns = [(0i64, 0i64); 2];
    let mut soft = [(0i32, 0i32); 96 + NOISE];
    for (bit, (s, b)) in soft.iter_mut().zip(bits(base, found.bits)).enumerate() {
        let Some(next) = edge(bit + 1) else { break };
        let (a, c) = (last, next);
        *s = (a.0 * c.0 + a.1 * c.1, a.0 * c.1 - a.1 * c.0);
        let t = &mut turns[b as usize];
        (t.0, t.1) = (t.0 + s.0 as i64, t.1 + s.1 as i64);
        last = next;
    }
    let angle = |t: (i64, i64)| nrwave::phy::math::angle(t.0, t.1);
    let off = angle(turns[0]) / 2 + angle(turns[1]) / 2;
    // The known bits shift it by themselves: found without noise on a PC.
    let own = if base { 5.4 } else { 6.7 };
    // Back by that much, then what turns forward is a one.
    let (c, s) = dect_field::turn(-(off as f32) / 4_294_967_296.0);
    let wrong = soft[96..].iter().zip(noise(base)).filter(|((re, im), b)| (*re as f32 * s + *im as f32 * c > 0.0) != *b).count() as u32;
    Some(Heard { field: found.bits, start, wrong, khz: off as f32 * (1_152.0 / 4_294_967_296.0) + own, level })
}
