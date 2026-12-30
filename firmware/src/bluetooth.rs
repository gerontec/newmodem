//! Listens to one connection of classic Bluetooth: which packets are on the air,
//! on which of the 79 channels, when, how strong and how far off in frequency.
//! It knows them by the 64 bits at their beginning, which follow from the
//! address of the side that leads. What they carry is not read. Only receives.

use super::sweep::transform;
use super::*;
use crate::dect_field::turn;

const COUNT: usize = 16_000;
/// A spectrum of 64 points, 250 kHz apart, every 128 samples.
const POINTS: usize = 64;
const EVERY: usize = 128;
const ROWS: usize = COUNT / EVERY;
const CHANNELS: usize = 16;
/// The part of a recording that is looked through for one beginning.
const SAMPLES: usize = 2_000;
const OUTPUTS: usize = SAMPLES / 2;
/// Outputs a bit, at one every 2 samples and 1 Mbit/s.
const BIT: usize = 8;
const WIDE: usize = 6;
pub const WORDS: usize = 3;

#[derive(Clone, Copy)]
pub struct Order {
    pub seconds: u32,
    pub gain: u8,
    /// The 64 bits, the first one sent highest.
    pub words: [u64; WORDS],
}

struct Found {
    which: usize,
    wrong: u32,
    /// In samples from the beginning of the part.
    start: usize,
    khz: f32,
}

fn half(w: u32, up: u32) -> f32 {
    ((w << up) as i32 >> 22) as f32
}

/// Looks for the words in a part of a recording, `khz` from the middle, at the
/// places `starts`, of 2 samples each.
#[inline(never)]
fn find(part: &[u32], khz: i32, mean: (f32, f32), words: &[u64], starts: core::ops::Range<usize>) -> Option<Found> {
    let (cos, sin) = turn(-khz as f32 / 16_000.0);
    let mut osc = (1.0f32, 0.0f32);
    let mut pairs = [(0.0f32, 0.0f32); OUTPUTS];
    let count = part.len() / 2;
    for (pair, two) in pairs.iter_mut().zip(part.chunks_exact(2)) {
        for &w in two {
            let (a, b) = (half(w, 12) - mean.0, half(w, 22) - mean.1);
            pair.0 += a * osc.0 - b * osc.1;
            pair.1 += a * osc.1 + b * osc.0;
            osc = (osc.0 * cos - osc.1 * sin, osc.0 * sin + osc.1 * cos);
        }
    }
    if count < WIDE + BIT * 66 {
        return None;
    }
    let outputs = count - WIDE + 1;
    for k in 0..outputs {
        pairs[k] = pairs[k..k + WIDE].iter().fold((0.0, 0.0), |s, p| (s.0 + p.0, s.1 + p.1));
    }
    let product = |k: usize| {
        let ((a, b), (c, d)) = (pairs[k], pairs[k + BIT]);
        (a * c + b * d, a * d - b * c)
    };
    let mut change = [0.0f32; OUTPUTS];
    let changes = outputs - BIT;
    for (k, c) in change[..changes].iter_mut().enumerate() {
        let (re, im) = product(k);
        *c = im / (re.abs() + im.abs() + 1e-6);
    }
    let mut best = (0.0f32, 0usize, 0usize);
    for start in starts.start..changes.saturating_sub(63 * BIT).min(starts.end) {
        let at = |bit: usize| change[start + bit * BIT];
        let level = (0..64).map(at).sum::<f32>() / 64.0;
        for (which, word) in words.iter().enumerate() {
            let sum: f32 = (0..64).map(|b| if word << b >> 63 != 0 { at(b) - level } else { level - at(b) }).sum();
            if sum > best.0 {
                best = (sum, start, which);
            }
        }
    }
    let (_, start, which) = best;
    let word = words[which];
    let mut sums = [(0.0f32, 0.0f32); 2];
    let mut soft = [0.0f32; 2];
    for bit in 0..64 {
        let one = (word << bit >> 63) as usize;
        let p = product(start + bit * BIT);
        sums[one] = (sums[one].0 + p.0, sums[one].1 + p.1);
        soft[one] += change[start + bit * BIT];
    }
    let ones = word.count_ones();
    let limit = (soft[1] / ones as f32 + soft[0] / (64 - ones) as f32) / 2.0;
    let wrong = (0..64).filter(|&b| (change[start + b * BIT] > limit) != (word << b >> 63 != 0)).count() as u32;
    // The turn in 1 us, for ones and for zeros: the carrier is in the middle.
    let khz = |p: (f32, f32)| {
        let most = p.0.abs().max(p.1.abs()).max(1e-6);
        let whole = |x: f32| (x / most * 1e9) as i64;
        nrwave::phy::math::angle(whole(p.0), whole(p.1)) as f32 * (1_000.0 / 4_294_967_296.0)
    };
    // By chance 14 wrong ones are as rare as 1 in 300000 places; the time slot
    // tells such a weak packet from noise.
    (wrong <= 14).then(|| Found { which, wrong, start: start * 2, khz: (khz(sums[0]) + khz(sums[1])) / 2.0 })
}

impl Scan {
    /// A line for each packet of the connection, and for each dwell how often
    /// every channel was in use by anybody.
    #[inline(never)]
    pub(super) fn bluetooth(&mut self, order: Order) {
        let table: [(f32, f32); POINTS / 2] = core::array::from_fn(|k| turn(-(k as f32) / POINTS as f32));
        let window: [f32; POINTS] = core::array::from_fn(|k| 0.5 - 0.5 * turn(k as f32 / POINTS as f32).0);
        let _ = write!(Usb, "\r\nbt: receive only, gain {}\r\n", order.gain);
        let begun = clock();
        let mut part = 0;
        while clock() - begun < order.seconds as u64 * TICKS {
            // Between two channels, so that none lies on the receiver's own line.
            let first = 2_402 + 16 * part;
            part = (part + 1) % 5;
            self.tune(first * 10 + 75);
            self.receiver.gain(Some(order.gain));
            let (mut busy, mut rows, mut tried, mut clipped) = ([0u32; CHANNELS], 0u32, 0u32, 0u32);
            let end = clock() + TICKS;
            while clock() < end {
                let Ok((started, words)) = self.receiver.record(clock() + 1_600, COUNT) else { continue };
                let sum = words.iter().fold((0.0, 0.0), |s, &w| (s.0 + half(w, 12), s.1 + half(w, 22)));
                let mean = (sum.0 / COUNT as f32, sum.1 / COUNT as f32);
                clipped += words.iter().any(|&w| half(w, 12).abs() > 508.0 || half(w, 22).abs() > 508.0) as u32;
                let mut power = [[0.0f32; CHANNELS]; ROWS];
                for (row, piece) in power.iter_mut().zip(words.chunks_exact(EVERY)) {
                    let mut x: [(f32, f32); POINTS] =
                        core::array::from_fn(|k| ((half(piece[k], 12) - mean.0) * window[k], (half(piece[k], 22) - mean.1) * window[k]));
                    transform(&mut x, &table);
                    for (c, p) in row.iter_mut().enumerate() {
                        // The first channel is 7.5 MHz below the middle.
                        *p = (POINTS + 4 * c - 31..POINTS + 4 * c - 28).map(|k| x[k % POINTS]).map(|x| x.0 * x.0 + x.1 * x.1).sum();
                        *p /= 512.0 * 512.0 * 24.0 * POINTS as f32;
                    }
                }
                rows += ROWS as u32;
                for c in 0..CHANNELS {
                    let quiet = power.chunks_exact(5).map(|five| five.iter().map(|r| r[c]).sum::<f32>() / 5.0).fold(f32::MAX, f32::min);
                    let limit = (quiet * 8.0).max(1e-7);
                    busy[c] += power.iter().filter(|r| r[c] > limit).count() as u32;
                    let mean4 = |at: usize, c: usize| power[at..at + 4].iter().map(|r| r[c]).sum::<f32>() / 4.0;
                    let mut row = 3;
                    while row + 14 < ROWS {
                        let now = mean4(row, c);
                        let before = (power[row - 2][c] + power[row - 3][c]) / 2.0;
                        // One channel alone, not the edge of something wide.
                        let alone = |d: usize| d >= CHANNELS || now > 2.0 * mean4(row, d);
                        if now < limit || now < 8.0 * before || !alone(c.wrapping_sub(1)) || !alone(c + 1) {
                            row += 1;
                            continue;
                        }
                        tried += 1;
                        let from = (row - 3) * EVERY;
                        let to = (from + SAMPLES).min(COUNT);
                        let khz = c as i32 * 1_000 - 7_500;
                        let Some(f) = find(&words[from..to], khz, mean, &order.words, 0..OUTPUTS) else {
                            row += 4;
                            continue;
                        };
                        let start = from + f.start;
                        let level = mean4((start / EVERY + 1).min(ROWS - 4), c);
                        let mut last = start / EVERY + 1;
                        while last < ROWS && power[last][c] > level / 8.0 {
                            last += 1;
                        }
                        // The preamble of 4 bits comes before the word.
                        let _ = write!(
                            Usb,
                            "bt: p w={} ch={} t={} us={} cut={} db={:.1} khz={:.1} wrong={}\r\n",
                            f.which,
                            first + c as u32,
                            started + start as u64 - begun,
                            last * 8 - start / 16 + 4,
                            (last == ROWS) as u8,
                            decibels(level),
                            f.khz,
                            f.wrong
                        );
                        row = last.max(row) + 4;
                    }
                }
            }
            let _ = write!(Usb, "bt: d from={first} rows={rows} tried={tried} clipped={clipped} busy=");
            for b in busy {
                let _ = write!(Usb, "{b},");
            }
            let _ = write!(Usb, "\r\n");
        }
        let _ = write!(Usb, "bt: end\r\n");
    }
}

/// Whom to call: the 64 bits that follow from the lower part of its address,
/// and 28 bits of the address.
#[derive(Clone, Copy)]
pub struct Call {
    pub seconds: u32,
    pub gain: u8,
    pub word: u64,
    pub address: u32,
    /// Offer it a connection as well, with a wrong checksum or a right one.
    pub join: Option<bool>,
    /// And speak to it in that connection.
    pub link: bool,
    /// Stay in it, and pass packets between it and the USB port.
    pub hold: bool,
}

/// The word with the 4 bits before it, at 1 Mbit/s and 40 MS/s.
const CALL: usize = 68 * 40 + 80;
/// Where in it the word begins.
const LEAD: usize = 40 + 4 * 40;

/// The same angle, within half a turn.
fn wrap(x: f32) -> f32 {
    let y = x - x as i32 as f32;
    if y > 0.5 { y - 1.0 } else if y < -0.5 { y + 1.0 } else { y }
}

/// Makes the call on several channels at once, `khz` from the middle.
fn make_call(word: u64, offsets: &[i32], out: &mut [u32]) {
    let bit = |i: i32| match i {
        // To and fro, the last one the opposite of the first of the word.
        0..4 => ((word >> 63 == 1) == (i % 2 == 0)) as i32 * 2 - 1,
        4..68 => (word << (i - 4) >> 63) as i32 * 2 - 1,
        _ => 0,
    };
    // The same power in all as one alone would have.
    let share = [120.0f32, 120.0, 92.0, 75.0, 65.0, 58.0, 53.0, 49.0, 46.0][offsets.len().min(8)];
    let mut turns = 0.0f32;
    for (n, o) in out[..CALL].iter_mut().enumerate() {
        // Smoothed over a bit and a half, near enough to a Gaussian filter.
        let at = n as i32 - 40;
        let mean = (-20..20).step_by(5).map(|d| bit((at + d).div_euclid(40)) as f32).sum::<f32>() / 8.0;
        turns += mean * 160.0 / 40_000.0;
        turns = wrap(turns);
        let ramp = (n.min(CALL - 1 - n) as f32 / 40.0).min(1.0) * share;
        let (mut re, mut im) = (0.0, 0.0);
        for (k, &khz) in offsets.iter().enumerate() {
            // Each with a phase of its own, or the peaks add up.
            let far = (khz as i64 * n as i64).rem_euclid(40_000) as f32 / 40_000.0;
            let all = turns + far + (k * k) as f32 * 0.17;
            let (c, s) = turn(wrap(all));
            (re, im) = (re + c * ramp, im + s * ramp);
        }
        let part = |x: f32| x.clamp(-500.0, 500.0) as i32 as u32 & 0x3ff;
        *o = part(re) | part(im) << 10;
    }
}

impl Scan {
    /// Calls a device of our own and listens for its answer 625 us later, on the
    /// channel that belongs to it. Transmits, at 2.4 GHz only.
    #[inline(never)]
    pub(super) fn call(&mut self, order: Call) {
        let hop = crate::hop::Hop::new(order.address);
        // The answer comes 15 channels lower, for most places. All that fit when
        // the radio stays where it is: it listens to 16 MHz, and sends 40 wide.
        let fits = |middle: i32, x: u32| {
            let (ask, answer) = (hop.called(x, false) as i32 * 1_000 - middle, hop.called(x, true) as i32 * 1_000 - middle);
            (ask.abs() <= 13_000 && answer.abs() <= 7_500).then_some((ask, answer))
        };
        let count = |m: i32| (0..32).filter(|&x| fits(m, x).is_some()).count();
        let middle = (8..71).map(|m| m * 1_000 + 500).max_by_key(|&m| count(m)).unwrap_or(40_500);
        let mut places = [(0u32, 0i32, 0i32); 8];
        let mut used = 0;
        for x in 0..32 {
            if let (Some((ask, answer)), true) = (fits(middle, x), used < 8) {
                places[used] = (x, ask, answer);
                used += 1;
            }
        }
        let places = &places[..used];
        let _ = write!(Usb, "\r\ncall: at {} MHz, places {places:?}\r\n", 2_402 + middle / 1_000);
        let mut offsets = [0; 8];
        offsets.iter_mut().zip(places).for_each(|(o, p)| *o = p.1);
        make_call(order.word, &offsets[..used], crate::air::second());
        crate::radio::choose_power(4);
        self.tune((24_020 + middle / 100) as u32);
        self.receiver.gain(Some(order.gain));
        let begun = clock();
        let (mut calls, mut heard, mut weak, mut late, mut said) = (0u32, 0u32, 0u32, 0u32, begun);
        let mut slowest = 0;
        while clock() - begun < order.seconds as u64 * TICKS {
            let at = clock() + 2_400;
            if !crate::air::play_from(at, CALL, 1) {
                late += 1;
                continue;
            }
            calls += 1;
            // Its word begins 625 us after ours did; 20 us before and after.
            let due = at + LEAD as u64 * 2 / 5 + 10_000;
            let Ok((from, words)) = self.receiver.record(due - 320, 1_024 + 560) else { continue };
            let t = clock();
            let sum = words.iter().fold((0.0, 0.0), |s, &w| (s.0 + half(w, 12), s.1 + half(w, 22)));
            let mean = (sum.0 / words.len() as f32, sum.1 / words.len() as f32);
            for &(x, _, answer) in places {
                if let Some(f) = find(words, answer, mean, &[order.word], 60..260) {
                    if f.wrong > 6 {
                        weak += 1;
                        continue;
                    }
                    heard += 1;
                    let _ = write!(
                        Usb,
                        "call: ANSWER x={x} ch={} after={:.2} us khz={:.1} wrong={} t={}\r\n",
                        2_402 + (middle + answer) / 1_000,
                        (from as i64 + f.start as i64 - due as i64) as f32 / 16.0 + 625.0,
                        f.khz,
                        f.wrong,
                        (clock() - begun) / 16_000
                    );
                }
            }
            slowest = slowest.max(clock() - t);
            if clock() - said > 5 * TICKS {
                said = clock();
                let _ = write!(Usb, "call: {} s, {calls} calls, {heard} answers, {weak} doubtful, late {late}, work {} us\r\n", (said - begun) / TICKS, slowest / 16);
            }
        }
        crate::radio::choose_power(0);
        let _ = write!(Usb, "call: end, {calls} calls, {heard} answers, {weak} doubtful\r\n");
    }
}

/// The most a packet of one time slot has, in samples to send.
const OFFER: usize = crate::classic::OFFER * 40 + 80;

/// Any packet, `khz` from the middle.
fn make_packet(bits: &[bool], khz: i32, out: &mut [u32]) -> usize {
    let count = bits.len() * 40 + 80;
    let bit = |i: i32| bits.get(i as usize).map_or(0, |&b| b as i32 * 2 - 1);
    let mut turns = 0.0f32;
    for (n, o) in out[..count].iter_mut().enumerate() {
        let at = n as i32 - 40;
        let mean = (-20..20).step_by(5).map(|d| bit((at + d).div_euclid(40)) as f32).sum::<f32>() / 8.0;
        turns = wrap(turns + (mean * 160.0 + khz as f32) / 40_000.0);
        let (c, s) = turn(turns);
        let ramp = (n.min(count - 1 - n) as f32 / 40.0).min(1.0) * 130.0;
        *o = (c * ramp) as i32 as u32 & 0x3ff | ((s * ramp) as i32 as u32 & 0x3ff) << 10;
    }
    count
}

impl Scan {
    /// Calls a device of our own, tells it who leads, and looks whether it
    /// takes that: then it answers once more, 625 us after the offer. With
    /// `spoil` the checksum is wrong, and it must not. Transmits at 2.4 GHz only.
    #[inline(never)]
    pub(super) fn join(&mut self, order: Call, spoil: bool) {
        use crate::{air, classic, radio};
        let hop = crate::hop::Hop::new(order.address);
        let fits = |middle: i32, x: u32| {
            let (ask, answer) = (hop.called(x, false) as i32 * 1_000 - middle, hop.called(x, true) as i32 * 1_000 - middle);
            (ask.abs() <= 13_000 && answer.abs() <= 7_500).then_some((ask, answer))
        };
        // Two places that follow each other, both within reach.
        let near = |m: i32, x: u32| Some((fits(m, x)?, fits(m, (x + 1) % 32)?));
        let all = (8..71).flat_map(|m| (0..32).map(move |x| (m * 1_000 + 500, x)));
        let far = |(m, x): (i32, u32)| near(m, x).map(|(a, b)| a.0.abs().max(b.0.abs()));
        let Some((middle, x)) = all.filter(|&p| far(p).is_some()).min_by_key(|&p| far(p)) else {
            let _ = write!(Usb, "\r\njoin: no two places within reach\r\n");
            return;
        };
        let Some((first, second)) = near(middle, x) else { return };
        let _ = write!(Usb, "\r\njoin: at {} MHz, place {x}: {first:?}, then {second:?}, spoiled {spoil}\r\n", 2_402 + middle / 1_000);
        // Not an address that anybody has.
        let leader = classic::Leader { lap: 0x45_4e01, uap: 0x57, nap: 0x024d };
        let next = (x + 1) % 32;
        let mut bits = classic::offer(order.address & 0xff_ffff, (order.address >> 24) as u8, &leader, 1, 0x123_4560, next);
        if spoil {
            bits.bits[classic::OFFER - 20] ^= true;
            bits.bits[classic::OFFER - 40] ^= true;
            bits.bits[classic::OFFER - 41] ^= true;
        }
        // The call, in bytes to save memory: it is played from where recordings go.
        make_call(order.word, &[first.0], air::second());
        let mut ask = [0u16; CALL];
        for (a, &w) in ask.iter_mut().zip(air::second().iter()) {
            *a = (half(w, 22) as i32 as u8 as u16) | (half(w, 12) as i32 as u8 as u16) << 8;
        }
        // The offer stays in the other piece of memory; there is room behind it.
        let (whole, copy) = air::second().split_at_mut(OFFER);
        make_packet(&bits.bits, second.0, whole);
        radio::choose_power(4);
        self.tune((24_020 + middle / 100) as u32);
        self.receiver.gain(Some(order.gain));
        let begun = clock();
        let (mut calls, mut answers, mut taken, mut late, mut said) = (0u32, 0u32, 0u32, 0u32, begun);
        while clock() - begun < order.seconds as u64 * TICKS {
            for (i, &a) in ask.iter().enumerate() {
                air::put(i, a as i8 as u32 & 0x3ff | ((a >> 8) as i8 as u32 & 0x3ff) << 10);
            }
            let at = clock() + 2_400;
            if !air::play_from(at, CALL, 0) {
                late += 1;
                continue;
            }
            calls += 1;
            let word_at = at + LEAD as u64 * 2 / 5;
            // Its answer to the call.
            let count = 1_024 + 560;
            let Ok((_, words)) = self.receiver.record(word_at + 10_000 - 320, count) else { continue };
            copy[..count].copy_from_slice(words);
            // The offer, whether it answered or not: there is no time to look.
            let good = air::play_from(at + 20_000, OFFER, 1);
            let after = self.receiver.record(word_at + 30_000 - 320, count);
            late += (!good || after.is_err()) as u32;
            let look = |words: &[u32], khz: i32| {
                let sum = words.iter().fold((0.0, 0.0), |s, &w| (s.0 + half(w, 12), s.1 + half(w, 22)));
                let mean = (sum.0 / words.len() as f32, sum.1 / words.len() as f32);
                find(words, khz, mean, &[order.word], 60..260).filter(|f| f.wrong <= 6)
            };
            let one = look(&copy[..count], first.1);
            let two = after.ok().and_then(|(_, words)| look(words, second.1));
            answers += one.is_some() as u32;
            taken += two.is_some() as u32;
            if one.is_some() || two.is_some() {
                let show = |f: &Option<Found>| f.as_ref().map_or((-1, 0.0), |f| (f.wrong as i32, (f.start as f32 - 320.0) / 16.0 + 625.0));
                let _ = write!(Usb, "join: t={} answer={:?} taken={:?}\r\n", (clock() - begun) / 16_000, show(&one), show(&two));
            }
            if clock() - said > 10 * TICKS {
                said = clock();
                let _ = write!(Usb, "join: {} s, {calls} calls, {answers} answers, {taken} taken, late {late}\r\n", (said - begun) / TICKS);
            }
        }
        radio::choose_power(0);
        let _ = write!(Usb, "join: end, {calls} calls, {answers} answers, {taken} taken, late {late}\r\n");
    }
}

impl Scan {
    /// How long it takes to go to another channel.
    fn step_times(&mut self) {
        let (mut sum, mut most) = (0, 0);
        for k in 0..32u32 {
            let t = clock();
            self.receiver.step(2_410 + k * 7 % 60, 500);
            let t = clock() - t;
            (sum, most) = (sum + t, most.max(t));
        }
        let t = clock();
        self.tune(24_195);
        let whole = clock() - t;
        let _ = write!(Usb, "link: another channel takes {} us, at most {}; with all measurements {} us\r\n", sum / 512, most / 16, whole / 16);
    }

    /// Calls, offers a connection, and then speaks to the device as the one who
    /// leads. If it is in the connection, it answers 625 us later, with the word
    /// of our address. With `spoil` the offer is wrong, and it must not.
    #[inline(never)]
    pub(super) fn lead(&mut self, order: Call, spoil: bool) {
        use crate::{air, classic, hop::Hop, radio};
        let leader = classic::Leader { lap: 0x45_4e01, uap: 0x57, nap: 0x024d };
        let (theirs, ours) = (Hop::new(order.address), Hop::new(0x5745_4e01));
        let _ = write!(Usb, "\r\nlink: spoiled {spoil}\r\n");
        self.step_times();
        let khz = |channel: u32, middle: i32| channel as i32 * 1_000 - middle;
        let fits = |middle: i32, x: u32| {
            let (ask, answer) = (khz(theirs.called(x, false), middle), khz(theirs.called(x, true), middle));
            (ask.abs() <= 13_000 && answer.abs() <= 7_500).then_some((ask, answer))
        };
        let near = |m: i32, x: u32| Some((fits(m, x)?, fits(m, (x + 1) % 32)?));
        let all = (8..71).flat_map(|m| (0..32).map(move |x| (m * 1_000 + 500, x)));
        let far = |(m, x): (i32, u32)| near(m, x).map(|(a, b)| a.0.abs().max(b.0.abs()));
        let Some((middle, x)) = all.filter(|&p| far(p).is_some()).min_by_key(|&p| far(p)) else { return };
        let Some((first, second)) = near(middle, x) else { return };
        // A time of ours at which the next question and its answer are within
        // reach; the offer tells the device that it is that time.
        let within = |t: u32| khz(ours.connected(t + 4), middle).abs() <= 9_500 && khz(ours.connected(t + 6), middle).abs() <= 6_500;
        // The device waits 20 ms for the first question: a time after which many
        // of them fit.
        let many = |t: u32| (8..60).step_by(4).filter(|k| within(t + k)).count();
        let time = (0x12_0000u32..0x16_0000).step_by(4).filter(|&t| within(t)).max_by_key(|&t| many(t)).unwrap_or(0x12_0000);
        let (question, reply) = (khz(ours.connected(time + 4), middle), khz(ours.connected(time + 6), middle));
        let _ = write!(Usb, "link: at {} MHz, places {x} {first:?}, {second:?}, then {question}, {reply} at {time:#x}\r\n", 2_402 + middle / 1_000);
        let mut bits = classic::offer(order.address & 0xff_ffff, (order.address >> 24) as u8, &leader, 1, time, (x + 1) % 32);
        if spoil {
            [20, 40, 41].iter().for_each(|&k| bits.bits[classic::OFFER - k] ^= true);
        }
        const POLL: usize = classic::SHORT * 40 + 80;
        let small = |w: u32| (half(w, 22) as i32 as u8 as u16) | (half(w, 12) as i32 as u8 as u16) << 8;
        let put = |i: usize, a: u16| air::put(i, a as i8 as u32 & 0x3ff | ((a >> 8) as i8 as u32 & 0x3ff) << 10);
        make_call(order.word, &[first.0], air::second());
        let mut ask = [0u16; CALL];
        ask.iter_mut().zip(air::second().iter()).for_each(|(a, &w)| *a = small(w));
        let mut poll = [0u16; POLL];
        make_packet(&classic::poll(&leader, 1, time + 4).bits, question, air::second());
        poll.iter_mut().zip(air::second().iter()).for_each(|(a, &w)| *a = small(w));
        make_packet(&bits.bits, second.0, air::second());
        let word = classic::word(leader.lap);
        radio::choose_power(4);
        self.tune((24_020 + middle / 100) as u32);
        self.receiver.gain(Some(order.gain));
        let begun = clock();
        let (mut calls, mut taken, mut linked, mut said) = (0u32, 0u32, 0u32, begun);
        // Which of the three came too late, and the least time left for the last.
        let (mut late, mut spare) = ([0u32; 3], i64::MAX);
        while clock() - begun < order.seconds as u64 * TICKS {
            ask.iter().enumerate().for_each(|(i, &a)| put(i, a));
            let at = clock() + 2_400;
            let word_at = at + LEAD as u64 * 2 / 5;
            const LONG: usize = 1_024 + 560;
            let sent = air::play_from(at, CALL, 0);
            // The recording only takes the start of this memory, so the rest
            // of the last packet can be there long before it.
            poll.iter().enumerate().skip(LONG).for_each(|(i, &a)| put(i, a));
            let offered = air::play_from(at + 20_000, OFFER, 1);
            let Ok((_, words)) = self.receiver.record(word_at + 30_000 - 320, LONG) else { continue };
            let copy = &mut air::second()[OFFER..][..LONG];
            copy.copy_from_slice(words);
            poll.iter().enumerate().take(LONG).for_each(|(i, &a)| put(i, a));
            // Two slots after the offer.
            spare = spare.min((at + 40_000 - 1_600) as i64 - clock() as i64);
            let asked = air::play_from(at + 40_000, POLL, 0);
            let Ok((_, words)) = self.receiver.record(word_at + 50_000 - 320, LONG) else { continue };
            calls += 1;
            late.iter_mut().zip([sent, offered, asked]).for_each(|(l, good)| *l += !good as u32);
            let look = |words: &[u32], khz: i32, word: u64| {
                let sum = words.iter().fold((0.0, 0.0), |s, &w| (s.0 + half(w, 12), s.1 + half(w, 22)));
                let mean = (sum.0 / words.len() as f32, sum.1 / words.len() as f32);
                find(words, khz, mean, &[word], 60..260).filter(|f| f.wrong <= 6)
            };
            let last = look(words, reply, word);
            let two = look(&air::second()[OFFER..][..LONG], second.1, order.word);
            if order.hold && (two.is_some() || last.is_some()) {
                let (got, answers) = self.hold(&leader, middle, time, at + 20_000, begun + order.seconds as u64 * TICKS, last.is_some());
                linked += (answers > 0) as u32;
                taken += 1;
                if got {
                    let _ = write!(Usb, "link: connection over after {answers} answers\r\n");
                }
                make_packet(&bits.bits, second.0, air::second());
                continue;
            }
            taken += two.is_some() as u32;
            linked += last.is_some() as u32;
            if two.is_some() || last.is_some() {
                let show = |f: &Option<Found>| f.as_ref().map_or((-1, 0.0), |f| (f.wrong as i32, (f.start as f32 - 320.0) / 16.0 + 625.0));
                let _ = write!(Usb, "link: t={} taken={:?} LINKED={:?}\r\n", (clock() - begun) / 16_000, show(&two), show(&last));
            }
            if clock() - said > 10 * TICKS {
                said = clock();
                let _ = write!(Usb, "link: {} s, {calls} calls, {taken} taken, {linked} linked, late {late:?}, spare {spare}\r\n", (said - begun) / TICKS);
            }
        }
        radio::choose_power(0);
        let _ = write!(Usb, "link: end, {calls} calls, {taken} taken, {linked} linked, late {late:?}, spare {spare}\r\n");
    }
}

/// Sends bits quickly: a turn of a circle in 1024 steps, as samples, and what
/// each bit adds to the angle, by itself and its neighbours.
struct Shaper {
    circle: &'static [u32],
    curve: &'static [u32],
}

impl Shaper {
    /// Takes the second piece of memory for its tables.
    fn new() -> Self {
        let (circle, rest) = crate::air::second().split_at_mut(1_024);
        for (i, w) in circle.iter_mut().enumerate() {
            let (c, s) = turn(wrap(i as f32 / 1_024.0));
            *w = (c * 130.0) as i32 as u32 & 0x3ff | ((s * 130.0) as i32 as u32 & 0x3ff) << 10;
        }
        let curve = &mut rest[..27 * 40];
        for (k, forty) in curve.chunks_exact_mut(40).enumerate() {
            let of = [k / 9, k / 3 % 3, k % 3].map(|v| v as i32 - 1);
            for (j, w) in forty.iter_mut().enumerate() {
                let sum: i32 = (-20..20).step_by(5).map(|d| of[((j as i32 + d).div_euclid(40) + 1) as usize]).sum();
                *w = (sum as f32 / 8.0 * 160.0 / 40_000.0 * 4_294_967_296.0) as i32 as u32;
            }
        }
        Self { circle, curve }
    }

    /// Into the first piece of memory. Returns how many samples.
    #[esp_hal::ram]
    fn put(&self, bits: &[bool], khz: i32) -> usize {
        let carrier = ((khz as i64 * 4_294_967_296) / 40_000) as u32;
        let of = |i: usize| if i == 0 || i > bits.len() { 1 } else { bits[i - 1] as usize * 2 };
        let (mut angle, mut n) = (0u32, 0);
        for i in 0..bits.len() + 2 {
            let k = (if i == 0 { 1 } else { of(i - 1) }) * 9 + of(i) * 3 + of(i + 1);
            for &c in &self.curve[k * 40..k * 40 + 40] {
                angle = angle.wrapping_add(c).wrapping_add(carrier);
                crate::air::put(n, self.circle[(angle >> 22) as usize]);
                n += 1;
            }
        }
        n
    }
}

/// Reads a packet whose time and frequency are known from the one before:
/// its word, up to 0.5 us from `start`, then the bits behind it. Returns how
/// many of the word are wrong, where it is, its frequency, and the bits.
#[inline(never)]
fn follow(words: &[u32], start: usize, khz: f32, mean: (f32, f32), word: u64, out: &mut [bool]) -> (u32, usize, f32, usize) {
    let (cos, sin) = turn(wrap(-khz / 16_000.0));
    let mut osc = (1.0f32, 0.0f32);
    // 4 samples each: a bit is 4 of them, and 3 are added up.
    let mut quarters = [(0.0f32, 0.0f32); 4 * 366 + 8];
    let from = start - 8;
    let mut count = 0;
    for (q, four) in quarters.iter_mut().zip(words[from..].chunks_exact(4)) {
        for &w in four {
            let (a, b) = (half(w, 12) - mean.0, half(w, 22) - mean.1);
            *q = (q.0 + a * osc.0 - b * osc.1, q.1 + a * osc.1 + b * osc.0);
            osc = (osc.0 * cos - osc.1 * sin, osc.0 * sin + osc.1 * cos);
        }
        count += 1;
    }
    for k in 0..count - 2 {
        let (b, c) = (quarters[k + 1], quarters[k + 2]);
        quarters[k] = (quarters[k].0 + b.0 + c.0, quarters[k].1 + b.1 + c.1);
    }
    let change = |k: usize| {
        let (p, q) = (quarters[k], quarters[k + 4]);
        (p.0 * q.0 + p.1 * q.1, p.0 * q.1 - p.1 * q.0)
    };
    let one = |b: usize| word << b >> 63 != 0;
    let score = |s: usize| (0..64).map(|b| if one(b) { change(s + 4 * b).1 } else { -change(s + 4 * b).1 }).sum::<f32>();
    let (mut best, mut most) = (0, f32::MIN);
    for s in 0..5 {
        let now = score(s);
        if now > most {
            (best, most) = (s, now);
        }
    }
    let mut sums = [(0.0f32, 0.0f32); 2];
    let mut wrong = 0;
    for b in 0..64 {
        let c = change(best + 4 * b);
        let s = &mut sums[one(b) as usize];
        *s = (s.0 + c.0, s.1 + c.1);
        wrong += ((c.1 > 0.0) != one(b)) as u32;
    }
    let angle = |p: (f32, f32)| {
        let most = p.0.abs().max(p.1.abs()).max(1e-6);
        let whole = |x: f32| (x / most * 1e9) as i64;
        nrwave::phy::math::angle(whole(p.0), whole(p.1)) as f32 * (1_000.0 / 4_294_967_296.0)
    };
    let off = (angle(sums[0]) + angle(sums[1])) / 2.0;
    let n = out.len().min((count - 6 - best) / 4 - 64);
    for (i, o) in out[..n].iter_mut().enumerate() {
        *o = change(best + 4 * (64 + i)).1 > 0.0;
    }
    (wrong, from + 4 * best, khz + off, n)
}

impl Scan {
    /// Stays in a connection as the one who leads, whose time was `time` at the
    /// tick `zero`. Keeps the time, asks, repeats and confirms; what the packets
    /// carry comes from the USB port, as `tx LINK HEX`, and goes there, as
    /// `hold: rx LINK HEX`. Returns whether there was a connection, and how many
    /// packets came.
    #[inline(never)]
    fn hold(&mut self, leader: &crate::classic::Leader, middle: i32, time: u32, zero: u64, until: u64, linked: bool) -> (bool, u32) {
        use crate::{air, classic, hop::Hop};
        const LONG: usize = 320 + 366 * 16 + 40;
        const PLACES: usize = 8;
        let shaper = Shaper::new();
        let hop = Hop::new((leader.uap as u32) << 24 | leader.lap);
        let word = classic::word(leader.lap);
        // Fewer channels, all around the middle, from this time on; the device
        // answers on the channel of the question then.
        let low = ((middle - 9_500) / 1_000) as u32;
        const FEW: u32 = 20;
        let mut fewer = u32::MAX;
        let khz = |t: u32, fewer: u32| if t & !3 >= fewer { hop.connected_few(t, low, FEW) } else { hop.connected(t) } as i32 * 1_000 - middle;
        let tick = |t: u32| zero + (t - time) as u64 * 5_000;
        let mut queue = [(0u8, 0usize, [0u8; classic::MOST]); PLACES];
        let (mut first, mut waiting) = (0usize, 0usize);
        let mut line = [0u8; 80];
        let mut filled = 0;
        let (mut linked, mut answers) = (linked, linked as u32);
        let (mut got, mut turn, mut theirs) = (false, true, None);
        let (mut asked, mut broken, mut late, mut busy) = (0u32, 0u32, 0u32, 0u64);
        let begun = clock();
        let mut near = (0usize, 0.0f32);
        let (mut heard, mut said) = (begun, begun);
        if linked {
            let _ = write!(Usb, "hold: linked\r\n");
        }
        loop {
            let now = clock();
            // The device gives up after 20 s; without a first answer sooner.
            let patience = if linked { 20 * TICKS } else { TICKS / 40 };
            if now > until || now - heard > patience {
                if linked {
                    let _ = write!(Usb, "hold: end after {} ms, {asked} asked, {answers} answers, {broken} broken, late {late}, work {} us\r\n", (now - begun) / 16_000, busy / 16);
                }
                return (linked, answers);
            }
            while let Some(b) = Usb.poll() {
                if b != b'\n' && b != b'\r' {
                    line[filled.min(79)] = b;
                    filled = (filled + 1).min(79);
                    continue;
                }
                let text = core::str::from_utf8(&line[..filled]).unwrap_or("");
                filled = 0;
                let mut parts = text.split(' ');
                let what = parts.next();
                if what == Some("few") && fewer == u32::MAX && waiting < PLACES {
                    // In 4 s, given in slots; then the channels, one bit each.
                    let at = (time + ((clock() - zero) / 5_000) as u32 + 12_800) & !3;
                    let map = ((1u128 << FEW) - 1) << low;
                    let mut bytes = [0u8; classic::MOST];
                    bytes[0] = 60 << 1;
                    bytes[1..5].copy_from_slice(&(at >> 1).to_le_bytes());
                    bytes[5] = 1;
                    bytes[6..16].copy_from_slice(&map.to_le_bytes()[..10]);
                    queue[(first + waiting) % PLACES] = (3, 16, bytes);
                    waiting += 1;
                    fewer = at;
                }
                if what == Some("end") {
                    let _ = write!(Usb, "hold: told to end\r\n");
                    return (linked, answers);
                }
                if what != Some("tx") {
                    continue;
                }
                let (link, hex) = (parts.next().and_then(|w| w.parse::<u8>().ok()).unwrap_or(0), parts.next().unwrap_or(""));
                let count = hex.len() / 2;
                if !(1..=3).contains(&link) || count > classic::MOST || waiting == PLACES {
                    let _ = write!(Usb, "hold: refused\r\n");
                    continue;
                }
                let bytes = core::array::from_fn(|i| hex.get(2 * i..2 * i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(0));
                queue[(first + waiting) % PLACES] = (link, count, bytes);
                waiting += 1;
            }
            // 1.2 ms to make the packet; then the first time that is in reach.
            let mut t = (time + ((clock() + 19_200 - zero) / 5_000) as u32 + 4) & !3;
            while khz(t, fewer).abs() > 13_000 || khz(t + 2, fewer).abs() > 7_500 {
                t += 4;
            }
            let carries = linked && waiting > 0;
            let head = classic::Header { seat: 1, kind: match (carries, queue[first].0) {
                (false, _) => classic::ASK,
                (_, 3) => classic::GUARDED,
                _ => classic::BARE,
            }, flow: true, got, turn };
            let (link, count, bytes) = queue[first];
            let packet = classic::packet(leader, head, t, link, &bytes[..count]);
            let length = shaper.put(&packet.bits[..packet.count], khz(t, fewer));
            if !air::play_from(tick(t), length, 0) {
                late += 1;
                continue;
            }
            asked += 1;
            // Confirmed is only what comes now.
            got = false;
            let due = tick(t + 2) + LEAD as u64 * 2 / 5;
            let Ok((_, words)) = self.receiver.record(due - 320, LONG) else { continue };
            let work = clock();
            let sum = words.iter().fold((0.0, 0.0), |s, &w| (s.0 + half(w, 12), s.1 + half(w, 22)));
            let mean = (sum.0 / words.len() as f32, sum.1 / words.len() as f32);
            let channel = khz(t + 2, fewer);
            let mut bits = [false; 298];
            // The first one is looked for, the others follow it.
            let found = if near.0 == 0 {
                find(&words[..1_584], channel, mean, &[word], 60..260).filter(|f| f.wrong <= 6).map(|f| (f.start, f.khz))
            } else {
                Some(near)
            };
            let Some(guess) = found else { continue };
            let (wrong, start, is, n) = follow(words, guess.0, channel as f32 + guess.1, mean, word, &mut bits);
            if wrong > 6 {
                continue;
            }
            near = (((start as i32 - guess.0 as i32).signum() + guess.0 as i32).clamp(120, 520) as usize, guess.1 + (is - channel as f32 - guess.1) / 8.0);
            busy = busy.max(clock() - work);
            let read = bits.get(4..n).and_then(|b| classic::read(b, leader.uap, t + 2));
            if !linked {
                let _ = write!(Usb, "hold: linked\r\n");
                linked = true;
            }
            answers += 1;
            heard = clock();
            let Some((head, body)) = read else {
                broken += 1;
                got = false;
                continue;
            };
            if carries && head.got {
                (first, waiting, turn) = ((first + 1) % PLACES, waiting - 1, !turn);
                let _ = write!(Usb, "hold: sent {waiting}\r\n");
            }
            got = body.is_some();
            broken += ((head.kind == classic::GUARDED || head.kind == classic::BARE) && body.is_none()) as u32;
            if let Some(b) = body.filter(|_| theirs != Some(head.turn)) {
                theirs = Some(head.turn);
                let _ = write!(Usb, "hold: rx {} ", b.link);
                b.bytes[..b.count].iter().for_each(|x| { let _ = write!(Usb, "{x:02x}"); });
                let _ = write!(Usb, " t={}\r\n", (clock() - begun) / 16_000);
            } else if head.kind > classic::ASK && head.kind != classic::GUARDED && head.kind != classic::BARE {
                let _ = write!(Usb, "hold: kind {} not read\r\n", head.kind);
            }
            if clock() - said > 5 * TICKS {
                said = clock();
                let _ = write!(Usb, "hold: {} s, {asked} asked, {answers} answers, {broken} broken, late {late}, wrong {wrong}, {:.0} kHz, at {:.2} us, work {} us, few {}\r\n", (said - begun) / TICKS, is - channel as f32, (start as f32 - 320.0) / 16.0 + 625.0, busy / 16, fewer != u32::MAX);
                busy = 0;
            }
        }
    }
}
