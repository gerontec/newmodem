//! Reads which networks an LTE cell belongs to, from its first system
//! information block (SIB1). Receives only.
//!
//! The block comes in subframe 5 of every even frame. The control channel
//! (PDCCH) at its start says where in the shared channel (PDSCH) the block is,
//! which is turbo coded. What several subframes bring is added up until the
//! checksum is right. TS 36.211, 36.212, 36.213 and 36.331; cells with one or
//! two antenna ports.

use super::cells::{C, COLUMNS, Finder, Mib, RATE_HZ, SPACING, STEP, Whole, cycles, mean, tail_biting, tone};
use super::gold::Gold;

/// Samples from the start of a subframe to its primary signal (useful part).
pub const TO_PRIMARY: u64 = 6_933;
/// Samples that [`Sib1::add`] wants before the subframe.
pub const BEFORE: usize = 200;
/// Samples that it wants in all.
pub const WANTED: usize = 16_383;

/// Everyone listens to this for system information.
const EVERYONE: u32 = 0xffff;
/// Subcarriers of the widest cell.
const WIDEST: usize = 1_200;
/// Longest block, with its checksum.
const LONGEST: usize = 2_048;
/// How far into the prefix symbols are taken, for echoes.
const EARLY: f32 = 12.0;
/// How far from the middle the recording is good, in hertz.
const GOOD_HZ: f32 = 7.9e6;

/// A network: country and network code.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Network {
    /// Country, three digits.
    pub mcc: u16,
    /// Network, two or three digits.
    pub mnc: u16,
    /// Whether the network's number has three digits.
    pub three: bool,
}

impl Network {
    /// Who runs it, for the countries around the Alps.
    pub fn name(&self) -> Option<&'static str> {
        Some(match (self.mcc, self.mnc) {
            (262, 1) => "Telekom",
            (262, 2) => "Vodafone",
            (262, 3) => "O2",
            (262, 23) => "1&1",
            (232, 1) => "A1",
            (232, 3) => "Magenta",
            (232, 5) => "Drei",
            (228, 1) => "Swisscom",
            (228, 2) => "Sunrise",
            (228, 3) => "Salt",
            _ => return None,
        })
    }
}

impl core::fmt::Display for Network {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let digits = if self.three { 3 } else { 2 };
        write!(f, "{:03}-{:0digits$}", self.mcc, self.mnc)
    }
}

/// The networks of a cell, the main one first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Networks {
    all: [Network; 6],
    count: usize,
    /// Tracking area code.
    pub area: u16,
    /// Cell identity, 28 bits, one of its kind within the main network.
    pub cell: u32,
}

impl Networks {
    /// All of them.
    pub fn iter(&self) -> impl Iterator<Item = &Network> {
        self.all[..self.count].iter()
    }

    /// Number of the base station (eNB), and of the cell at it. Home base
    /// stations number theirs in another way.
    pub fn station(&self) -> (u32, u8) {
        (self.cell >> 8, self.cell as u8)
    }
}

/// How far [`Sib1::add`] came.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// No assignment in the control channel.
    NoControl,
    /// The assignment was found, but the block is not right yet. Below or
    /// above 0: part of it is that much too low or high for the recording, and
    /// the radio had better be tuned that way.
    NoBlock(i8),
    /// The block is right.
    Read(Networks),
}

/// Where the block is, from the control channel.
#[derive(Clone, Copy, Debug)]
struct Assignment {
    /// Symbols of the control channel.
    control: usize,
    /// Bits of the block with its checksum.
    size: usize,
    /// Which part of the coded block this is.
    version: usize,
    /// Its resource blocks, in both slots.
    blocks: [[bool; 100]; 2],
}

/// Memory, 45 KB. For a `static`.
pub struct Sib1 {
    /// Channel of both ports at every third subcarrier.
    channel: [[C; WIDEST / 3]; 2],
    /// The coded block, summed up: its bits and both parities.
    soft: [[i32; LONGEST + 4]; 3],
    size: usize,
    /// What makes whole numbers of a good size out of them.
    scale: f32,
    late: f32,
    prior: [i32; LONGEST],
    extra: [i32; LONGEST],
}

impl Default for Sib1 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sib1 {
    /// Memory.
    pub const fn new() -> Self {
        Self {
            channel: [[C::ZERO; WIDEST / 3]; 2],
            soft: [[0; LONGEST + 4]; 3],
            size: 0,
            scale: 0.0,
            late: 0.0,
            prior: [0; LONGEST],
            extra: [0; LONGEST],
        }
    }

    /// Starts over, for another cell.
    pub fn clear(&mut self) {
        self.size = 0;
    }

    /// How much later than expected the last subframe with an assignment came,
    /// in samples.
    pub fn late(&self) -> f32 {
        self.late
    }

    /// Takes a recording of subframe 5 of `frame`, which is even. The subframe
    /// starts some [`BEFORE`] samples into it; the cell is `offset_hz` from
    /// the radio's tuning.
    ///
    /// # Panics
    /// If the recording is shorter than [`WANTED`].
    pub fn add(&mut self, finder: &mut Finder, words: &[u32], offset_hz: f32, pci: u16, mib: &Mib, frame: u16) -> Step {
        let scratch = finder.scratch();
        let words = &words[..WANTED];
        if mib.ports > 2 {
            return Step::NoControl;
        }
        let cell = Cell { words, mean: mean(words), pci: pci as usize, blocks: mib.blocks as usize, ports: mib.ports };
        let (start, hz) = cell.lock(BEFORE as f32, offset_hz);
        cell.channel(start, hz, &mut self.channel);
        // All of the control channel, at its longest.
        let wide = 12 * cell.blocks;
        for l in 0..3 {
            for k in 0..wide {
                scratch[l * WIDEST + k] = Whole::keep(cell.element(start, hz, l, k));
            }
        }
        let Some(found) = cell.control(&self.channel, &scratch[..3 * WIDEST], mib, frame) else {
            return Step::NoControl;
        };
        self.late = start + EARLY - BEFORE as f32;
        if self.size != found.size {
            self.size = found.size;
            self.soft.iter_mut().for_each(|s| s.fill(0));
            // The first recording sets it for all; the better ones count more.
            let power = self.channel[0].iter().chain(&self.channel[1]).map(|h| h.power()).sum::<f32>();
            self.scale = 256.0 * 4.0 * cell.blocks as f32 / power.max(1e-30);
        }
        self.collect(&cell, start, hz, &found);
        match self.decode(scratch) {
            Some(networks) => Step::Read(networks),
            None => Step::NoBlock(cell.aside(hz, &found)),
        }
    }

    /// Adds the block's elements to what is there.
    fn collect(&mut self, cell: &Cell, start: f32, hz: f32, found: &Assignment) {
        let mut scrambling = Gold::new(EVERYONE << 14 | 5 << 9 | cell.pci as u32);
        let mut places = Places::new(found.size, found.version);
        let middle = 6 * cell.blocks;
        let (soft, scale) = (&mut self.soft, self.scale);
        let mut put = |x: f32| {
            let x = if scrambling.next_bit() == 1 { -x } else { x };
            let (stream, bit) = places.next();
            soft[stream][bit] += (x * scale).clamp(-65_536.0, 65_536.0) as i32;
        };
        for l in found.control..14 {
            let mut first = None;
            for block in (0..cell.blocks).filter(|&b| found.blocks[l / 7][b]) {
                for k in 12 * block..12 * block + 12 {
                    let sync = matches!(l, 5 | 6) && (middle - 36..middle + 36).contains(&k);
                    if sync || cell.is_pilot(l, k) {
                        continue;
                    }
                    let y = cell.element(start, hz, l, k);
                    match first.take() {
                        None => first = Some((y, k)),
                        Some(a) => cell.pair(&self.channel, a, (y, k)).into_iter().for_each(&mut put),
                    }
                }
            }
        }
    }

    /// Decodes the turbo code. `metrics` holds 4 pairs per bit.
    fn decode(&mut self, metrics: &mut [Whole]) -> Option<Networks> {
        let n = self.size;
        let (_, f1, f2) = *SIZES.iter().find(|s| s.0 as usize == n)?;
        let turn = |i: usize| (f1 as usize * i + f2 as usize * i % n * i) % n;
        let Self { soft, prior, extra, .. } = self;
        // The ends of both halves are spread over all three streams.
        let end = |i: usize| soft[i % 3][n + i / 3];
        let ends = [
            [(end(0), end(1)), (end(2), end(3)), (end(4), end(5))],
            [(end(6), end(7)), (end(8), end(9)), (end(10), end(11))],
        ];
        prior[..n].fill(0);
        for _ in 0..10 {
            half(
                n,
                |i| soft[0][i] + prior[i],
                |i| soft[1][i],
                &ends[0],
                metrics,
                |i, all| {
                    extra[i] = 3 * (all - soft[0][i] - prior[i]) / 4;
                },
            );
            half(
                n,
                |i| soft[0][turn(i)] + extra[turn(i)],
                |i| soft[2][i],
                &ends[1],
                metrics,
                |i, all| {
                    let i = turn(i);
                    prior[i] = 3 * (all - soft[0][i] - extra[i]) / 4;
                },
            );
            let bit = |i: usize| (soft[0][i] + prior[i] + extra[i] < 0) as u32;
            if (0..n).any(|i| bit(i) == 1) && (0..n).fold(0, |crc, i| crc24a(crc, bit(i))) == 0 {
                return networks((0..n - 24).map(bit));
            }
        }
        None
    }
}

/// A recording of a cell.
struct Cell<'a> {
    words: &'a [u32],
    mean: C,
    pci: usize,
    blocks: usize,
    ports: u8,
}

impl Cell<'_> {
    /// Subcarrier `k` in symbol `l` of the subframe.
    fn element(&self, start: f32, hz: f32, l: usize, k: usize) -> C {
        let from_middle = self.place(k);
        if (hz + from_middle).abs() > GOOD_HZ {
            return C::ZERO;
        }
        let at = start + (l / 7) as f32 * 8_000.0 + 250.0 / 3.0 + (l % 7) as f32 * STEP;
        tone(self.words, self.mean, at, hz, from_middle)
    }

    /// Hertz from the middle, where nothing is sent.
    fn place(&self, k: usize) -> f32 {
        let k = k as i32 - 6 * self.blocks as i32;
        (k + (k >= 0) as i32) as f32 * SPACING
    }

    /// Whether part of the block is too low (-1) or too high (1).
    fn aside(&self, hz: f32, found: &Assignment) -> i8 {
        for block in (0..self.blocks).filter(|&b| found.blocks[0][b] || found.blocks[1][b]) {
            if hz + self.place(12 * block) < -GOOD_HZ {
                return -1;
            }
            if hz + self.place(12 * block + 11) > GOOD_HZ {
                return 1;
            }
        }
        0
    }

    /// Whether this is kept free for pilots.
    fn is_pilot(&self, l: usize, k: usize) -> bool {
        let first = match l % 7 {
            0 => 0,
            4 => 3,
            _ => return false,
        };
        if self.ports == 1 { k % 6 == (self.pci + first) % 6 } else { k % 3 == self.pci % 3 }
    }

    /// Calls `with` with the subcarrier and the channel at each pilot.
    fn pilots(&self, start: f32, hz: f32, l: usize, port: usize, mut with: impl FnMut(usize, C)) {
        let symbol = l % 7;
        let first = (self.pci + if (symbol == 0) == (port == 0) { 0 } else { 3 }) % 6;
        let (slot, id) = (10 + l as u32 / 7, self.pci as u32);
        let mut bits = Gold::new((1 << 10) * (7 * (slot + 1) + symbol as u32 + 1) * (2 * id + 1) + 2 * id + 1);
        bits.skip_bits(2 * (110 - self.blocks));
        for m in 0..2 * self.blocks {
            let r = C(1.0 - 2.0 * bits.next_bit() as f32, 1.0 - 2.0 * bits.next_bit() as f32);
            let k = 6 * m + first;
            with(k, self.element(start, hz, l, k) * r.conj());
        }
    }

    /// Start and frequency, made exact with the pilots of two symbols.
    fn lock(&self, start: f32, hz: f32) -> (f32, f32) {
        let mut early = [C::ZERO; WIDEST / 6];
        let (mut slope, mut turn, mut last) = (C::ZERO, C::ZERO, C::ZERO);
        self.pilots(start, hz, 0, 0, |k, h| {
            // Two more hertz places lie between those next to the middle.
            slope = slope + h * last.conj();
            last = h;
            early[k / 6] = h;
        });
        self.pilots(start, hz, 7, 0, |k, h| turn = turn + h * early[k / 6].conj());
        let late = -cycles(slope) * RATE_HZ / (6.0 * SPACING);
        (start + late - EARLY, hz + cycles(turn) * RATE_HZ / 8_000.0)
    }

    /// The channel, from all pilots of the subframe.
    fn channel(&self, start: f32, hz: f32, out: &mut [[C; WIDEST / 3]; 2]) {
        for (port, out) in out.iter_mut().enumerate().take(self.ports as usize) {
            out.fill(C::ZERO);
            for l in [0, 4, 7, 11] {
                self.pilots(start, hz, l, port, |k, h| out[k / 3] = out[k / 3] + h.scale(0.5));
            }
            // Over neighbours, for less noise.
            let n = 4 * self.blocks;
            let mut before = out[0];
            for i in 0..n {
                let (now, next) = (out[i], out[(i + 1).min(n - 1)]);
                out[i] = before.scale(0.25) + now.scale(0.5) + next.scale(0.25);
                before = now;
            }
        }
    }

    /// The four bits that two neighbours carry; positive is 0.
    fn pair(&self, channel: &[[C; WIDEST / 3]; 2], (y0, k0): (C, usize), (y1, k1): (C, usize)) -> [f32; 4] {
        let h = |port: usize, k: usize| {
            let x = ((k as f32 - (self.pci % 3) as f32) / 3.0).max(0.0);
            let m = (x as usize).min(4 * self.blocks - 2);
            let part = (x - m as f32).min(1.0);
            channel[port][m].scale(1.0 - part) + channel[port][m + 1].scale(part)
        };
        let (x0, x1) = if self.ports == 1 {
            (h(0, k0).conj() * y0, h(0, k1).conj() * y1)
        } else {
            // Alamouti's scheme over two subcarriers.
            let a = (h(0, k0) + h(0, k1)).scale(0.5);
            let b = (h(1, k0) + h(1, k1)).scale(0.5);
            (a.conj() * y0 + b * y1.conj(), a.conj() * y1 - b * y0.conj())
        };
        [x0.0, x0.1, x1.0, x1.1]
    }

    /// Looks for the assignment of the system information in the control
    /// channel, of which `grid` has three symbols.
    fn control(&self, channel: &[[C; WIDEST / 3]; 2], grid: &[Whole], mib: &Mib, frame: u16) -> Option<Assignment> {
        let n = self.blocks;
        let wide = 12 * n;
        // Groups of four elements that others use, by symbol and by the first
        // subcarrier: those of the length of the control channel,
        let mut taken = [[false; WIDEST / 2]; 3];
        for i in 0..4 {
            taken[0][(6 * (self.pci % (2 * n)) + i * n / 2 * 6) % wide / 2] = true;
        }
        // and those of the acknowledgements.
        let is_group = |l: usize, k: usize| if l == 0 { k % 6 == 0 } else { k % 4 == 0 };
        let first = taken;
        let free = |l: usize| (0..wide).step_by(2).filter(move |&k| is_group(l, k) && !first[l][k / 2]);
        let count = [0, 1, 2].map(|l| free(l).count());
        let groups = [n.div_ceil(48), n.div_ceil(16), n.div_ceil(8), n.div_ceil(4)][mib.phich_size as usize & 3];
        for i in 0..3 {
            let l = if mib.phich_long { i } else { 0 };
            for m in 0..groups {
                let at = (self.pci * count[l] / count[0] + m + i * count[l] / 3) % count[l];
                let k = free(l).nth(at)?;
                taken[l][k / 2] = true;
            }
        }
        for control in (1..=3).rev() {
            let length = control + (n <= 10) as usize;
            if length > 3 || mib.phich_long && length < 3 {
                continue;
            }
            // The groups in their order, and which of them holds which part.
            let mut order = [0u16; 8 * WIDEST / 12];
            let mut count = 0;
            for k in (0..wide).step_by(2) {
                for (l, taken) in taken.iter().enumerate().take(length) {
                    if is_group(l, k) && !taken[k / 2] {
                        order[count] = (l * WIDEST + k) as u16;
                        count += 1;
                    }
                }
            }
            let mut holds = [0u16; 8 * WIDEST / 12];
            let rows = count.div_ceil(32);
            let mut i = 0;
            for &column in &COLUMNS {
                for row in 0..rows {
                    if let Some(part) = (32 * row + column as usize).checked_sub(32 * rows - count) {
                        holds[part] = order[(i + count - self.pci % count) % count];
                        i += 1;
                    }
                }
            }
            // The places where everyone looks.
            for (elements, first) in [(8, 0), (8, 8), (4, 0), (4, 4), (4, 8), (4, 12)] {
                if 9 * (first + elements) > count {
                    continue;
                }
                let mut scrambling = Gold::new(5 << 9 | self.pci as u32);
                scrambling.skip_bits(72 * first);
                let mut soft = [0.0f32; 576];
                for (part, out) in soft[..72 * elements].chunks_exact_mut(8).enumerate() {
                    let at = holds[9 * first + part] as usize;
                    let (l, from) = (at / WIDEST, at % WIDEST);
                    // In the first symbol pilots lie in between, always as
                    // many as for two ports.
                    let mut ks = (from..from + 6).filter(|k| l > 0 || k % 3 != self.pci % 3);
                    for out in out.chunks_exact_mut(4) {
                        let (a, b) = (ks.next()?, ks.next()?);
                        let of = |k: usize| (grid[l * WIDEST + k].kept(), k);
                        out.copy_from_slice(&self.pair(channel, of(a), of(b)));
                    }
                    for x in out {
                        if scrambling.next_bit() == 1 {
                            *x = -*x;
                        }
                    }
                }
                for short in [false, true] {
                    let bits = if short { short_size(n) } else { long_size(n) };
                    let whole = bits + 16;
                    let mut coded = [0.0f32; 144];
                    for (i, x) in soft[..72 * elements].iter().enumerate() {
                        coded[i % (3 * whole)] += x;
                    }
                    let got = tail_biting(&coded[..3 * whole], whole);
                    let data = (got >> 16) as u32;
                    if data == 0 || super::crc::crc16(&data.to_be_bytes()) as u32 ^ EVERYONE != got as u32 & 0xffff {
                        continue;
                    }
                    let found = if short { short_form(data, n, length, frame) } else { long_form(data, n, length) };
                    if found.is_some() {
                        return found;
                    }
                }
            }
        }
        None
    }
}

/// Bits that number a run of blocks out of `n`.
fn run_bits(n: usize) -> usize {
    let runs = n * (n + 1) / 2;
    (usize::BITS - (runs - 1).leading_zeros()) as usize
}

/// Start and length of the run with number `value` out of `n` blocks.
fn run(value: usize, n: usize) -> Option<(usize, usize)> {
    let (long, first) = (value / n + 1, value % n);
    let (first, long) =
        if long + first > n { (n.checked_sub(1 + first)?, (n + 2).checked_sub(long)?) } else { (first, long) };
    (first + long <= n).then_some((first, long))
}

/// Length of format 1A.
fn long_size(n: usize) -> usize {
    let bits = 15 + run_bits(n);
    // These lengths would be ambiguous.
    bits + matches!(bits, 12 | 14 | 16 | 20 | 24 | 26 | 32 | 40 | 44 | 56) as usize
}

/// Steps of format 1C, and in how many of them it counts.
fn short_steps(n: usize) -> (usize, usize) {
    let step = if n < 50 { 2 } else { 4 };
    (step, spread(n, false).1 / step)
}

/// Length of format 1C.
fn short_size(n: usize) -> usize {
    (n >= 50) as usize + run_bits(short_steps(n).1) + 5
}

/// Gap between the two halves of what is spread, and how many blocks are.
fn spread(n: usize, second: bool) -> (usize, usize) {
    let (one, two) = match n {
        ..=10 => (n.div_ceil(2), 0),
        11 => (4, 0),
        12..=19 => (8, 0),
        20..=26 => (12, 0),
        27..=44 => (18, 0),
        45..=49 => (27, 0),
        50..=63 => (27, 9),
        64..=79 => (32, 16),
        _ => (48, 16),
    };
    if second && two > 0 { (two, n / (2 * two) * 2 * two) } else { (one, 2 * one.min(n - one)) }
}

/// Where the blocks from `first` on are in both slots, if they are spread.
fn spread_blocks(n: usize, second: bool, first: usize, long: usize) -> Option<[[bool; 100]; 2]> {
    let (gap, all) = spread(n, second);
    let unit = if second && n >= 50 { 2 * gap } else { all };
    let group = match n {
        ..=10 => 1,
        11..=26 => 2,
        27..=63 => 3,
        _ => 4,
    };
    // Written into four columns row by row, and read by columns.
    let rows = unit.div_ceil(4 * group) * group;
    let empty = 4 * rows - unit;
    let mut order = [0usize; 128];
    let mut next = 0;
    for row in 0..rows {
        for column in 0..4 {
            // The last rows of the second and the fourth column have gaps.
            if column % 2 == 1 && row >= rows - empty / 2 {
                continue;
            }
            let before = column * rows - [0, 0, empty / 2, empty / 2][column];
            *order.get_mut(next)? = before + row;
            next += 1;
        }
    }
    let mut out = [[false; 100]; 2];
    for block in first..first + long {
        if block >= all {
            return None;
        }
        for (slot, out) in out.iter_mut().enumerate() {
            let at = (order[block % unit] + slot * unit / 2) % unit;
            let at = if at < unit / 2 { at } else { at + gap - unit / 2 };
            *out.get_mut(at + block / unit * unit)? = true;
        }
    }
    Some(out)
}

/// Reads an assignment of format 1A.
fn long_form(data: u32, n: usize, control: usize) -> Option<Assignment> {
    let mut left = long_size(n);
    let mut take = |bits: usize| {
        left -= bits;
        (data >> left) as usize & ((1 << bits) - 1)
    };
    if take(1) == 0 {
        return None;
    }
    let spread = take(1) == 1;
    let (first, long) = run(take(run_bits(n)), n)?;
    let coding = take(5);
    take(3);
    let second = take(1) == 1;
    let version = take(2);
    let wide = take(2) & 1;
    // Blocks for everyone have the size of 2 or 3 resource blocks.
    const TWO: [u16; 27] = [
        32, 56, 72, 104, 120, 144, 176, 224, 256, 296, 328, 376, 440, 488, 552, 600, 632, 696, 776, 840, 904, 1_000,
        1_064, 1_128, 1_192, 1_256, 1_480,
    ];
    const THREE: [u16; 27] = [
        56, 88, 144, 176, 208, 224, 256, 328, 392, 456, 504, 584, 680, 744, 840, 904, 968, 1_064, 1_160, 1_288, 1_384,
        1_480, 1_608, 1_736, 1_800, 1_864, 2_216,
    ];
    let size = *[TWO, THREE][wide].get(coding)? as usize + 24;
    let blocks = if spread {
        spread_blocks(n, second && n >= 50, first, long)?
    } else {
        let mut one = [false; 100];
        one[first..first + long].fill(true);
        [one; 2]
    };
    (size <= LONGEST).then_some(Assignment { control, size, version, blocks })
}

/// Reads an assignment of format 1C.
fn short_form(data: u32, n: usize, control: usize, frame: u16) -> Option<Assignment> {
    const SIZE: [u16; 32] = [
        40, 56, 72, 120, 136, 144, 176, 208, 224, 256, 280, 296, 328, 336, 392, 488, 552, 600, 632, 696, 776, 840, 904,
        1_000, 1_064, 1_128, 1_224, 1_288, 1_384, 1_480, 1_608, 1_736,
    ];
    let (step, steps) = short_steps(n);
    let bits = run_bits(steps);
    let second = n >= 50 && data >> (5 + bits) & 1 == 1;
    let (first, long) = run(data as usize >> 5 & ((1 << bits) - 1), steps)?;
    Some(Assignment {
        control,
        size: SIZE[data as usize & 31] as usize + 24,
        // 0, 2, 3 and 1, from frame to frame.
        version: [0, 2, 3, 1][frame as usize / 2 % 4],
        blocks: spread_blocks(n, second, first * step, long * step)?,
    })
}

/// Places of the coded bits in the order in which they are sent, TS 36.212
/// section 5.1.4.1.
struct Places {
    rows: usize,
    empty: usize,
    at: usize,
}

impl Places {
    fn new(size: usize, version: usize) -> Self {
        let rows = (size + 4).div_ceil(32);
        // A sixth of the way round in the buffer per version, and some.
        let at = rows * (2 * (3 * 32 * rows).div_ceil(8 * rows) * version + 2);
        Self { rows, empty: 32 * rows - size - 4, at }
    }

    /// Stream and bit.
    fn next(&mut self) -> (usize, usize) {
        loop {
            let all = 32 * self.rows;
            let at = self.at % (3 * all);
            self.at = at + 1;
            let (stream, k) = if at < all { (0, at) } else { (1 + (at - all) % 2, (at - all) / 2) };
            // The columns are those of the other code, turned by half.
            let column = COLUMNS[(k / self.rows + 16) % 32] as usize;
            let place = (column + 32 * (k % self.rows) + (stream == 2) as usize) % all;
            if let Some(bit) = place.checked_sub(self.empty) {
                return (stream, bit);
            }
        }
    }
}

/// One of the two halves of the turbo code: calls `out` with each bit and how
/// sure it is, positive for 0. `ends` are the last three bits and parities.
fn half(
    n: usize,
    bit: impl Fn(usize) -> i32,
    parity: impl Fn(usize) -> i32,
    ends: &[(i32, i32); 3],
    metrics: &mut [Whole],
    mut out: impl FnMut(usize, i32),
) {
    // From state `s` with bit `b`: the next state and the parity bit.
    const NEXT: [[(u8, bool); 2]; 8] = {
        let mut t = [[(0, false); 2]; 8];
        let mut s = 0;
        while s < 8 {
            let (s1, s2, s3) = (s >> 2 & 1, s >> 1 & 1, s & 1);
            let mut b = 0;
            while b < 2 {
                let a = b ^ s2 ^ s3;
                t[s][b] = ((a << 2 | s1 << 1 | s2) as u8, a ^ s1 ^ s3 == 1);
                b += 1;
            }
            s += 1;
        }
        t
    };
    // Twice what it is, to stay whole.
    let gain = |b: usize, p: bool, x: i32, z: i32| if b == 0 { x } else { -x } + if p { -z } else { z };
    const NEVER: i32 = -(1 << 29);
    let mut now = [NEVER; 8];
    now[0] = 0;
    for (i, kept) in metrics.chunks_exact_mut(4).enumerate().take(n) {
        kept.iter_mut().zip(now.chunks_exact(2)).for_each(|(k, m)| *k = Whole(m[0], m[1]));
        let (x, z) = (bit(i), parity(i));
        let mut next = [NEVER; 8];
        for (s, ways) in NEXT.iter().enumerate() {
            for (b, &(to, p)) in ways.iter().enumerate() {
                let m = now[s] + gain(b, p, x, z);
                if m > next[to as usize] {
                    next[to as usize] = m;
                }
            }
        }
        // Only differences count.
        let top = next.iter().fold(NEVER, |a, &m| a.max(m));
        now = next.map(|m| (m - top).max(NEVER));
    }
    // At the end the state goes to 0, by bits that keep the register empty.
    let mut after = [NEVER; 8];
    after[0] = 0;
    for &(x, z) in ends.iter().rev() {
        let mut before = [NEVER; 8];
        for (s, ways) in NEXT.iter().enumerate() {
            for (b, &(to, p)) in ways.iter().enumerate() {
                if to < 4 {
                    before[s] = before[s].max(after[to as usize] + gain(b, p, x, z));
                }
            }
        }
        after = before;
    }
    for (i, kept) in metrics.chunks_exact(4).enumerate().take(n).rev() {
        let (x, z) = (bit(i), parity(i));
        let (mut before, mut best) = ([NEVER; 8], [NEVER; 2]);
        for (s, ways) in NEXT.iter().enumerate() {
            for (b, &(to, p)) in ways.iter().enumerate() {
                let m = after[to as usize] + gain(b, p, x, z);
                before[s] = before[s].max(m);
                let kept = if s % 2 == 0 { kept[s / 2].0 } else { kept[s / 2].1 };
                best[b] = best[b].max(kept + m);
            }
        }
        out(i, (best[0] - best[1]) / 2);
        let top = before.iter().fold(NEVER, |a, &m| a.max(m));
        after = before.map(|m| (m - top).max(NEVER));
    }
}

/// CRC24A, one bit on.
fn crc24a(crc: u32, bit: u32) -> u32 {
    (crc << 1 & 0xff_ffff) ^ if crc >> 23 ^ bit == 1 { 0x86_4cfb } else { 0 }
}

/// The networks in a message of the broadcast, TS 36.331.
fn networks(mut bits: impl Iterator<Item = u32>) -> Option<Networks> {
    let mut take = |n: usize| (0..n).try_fold(0, |a, _| Some(a << 1 | bits.next()? as u16));
    // A message of the first version, and that it is SIB1.
    if take(2)? != 0b01 {
        return None;
    }
    // Three parts, and one within the first, that may be missing.
    take(4)?;
    let mut out = Networks { count: take(3)? as usize + 1, ..Networks::default() };
    let mut mcc = 0;
    for one in out.all.get_mut(..out.count)? {
        let digit = |value: u16| (value < 10).then_some(value);
        // The country is left out if it is the one before.
        if take(1)? == 1 {
            mcc = 100 * digit(take(4)?)? + 10 * digit(take(4)?)? + digit(take(4)?)?;
        }
        let three = take(1)? == 1;
        let mut mnc = 10 * digit(take(4)?)? + digit(take(4)?)?;
        if three {
            mnc = 10 * mnc + digit(take(4)?)?;
        }
        // Whether the cell is reserved for the operator.
        take(1)?;
        *one = Network { mcc, mnc, three };
    }
    out.area = take(16)?;
    out.cell = (take(12)? as u32) << 16 | take(16)? as u32;
    Some(out)
}

/// Sizes of the turbo code that such blocks can have, and the factors of its
/// interleaver: TS 36.212, table 5.1.3-3.
const SIZES: &[(u16, u16, u16)] = &[
    (40, 3, 10),
    (48, 7, 12),
    (56, 19, 42),
    (64, 7, 16),
    (72, 7, 18),
    (80, 11, 20),
    (88, 5, 22),
    (96, 11, 24),
    (104, 7, 26),
    (112, 41, 84),
    (120, 103, 90),
    (128, 15, 32),
    (136, 9, 34),
    (144, 17, 108),
    (152, 9, 38),
    (160, 21, 120),
    (168, 101, 84),
    (200, 13, 50),
    (232, 85, 58),
    (248, 33, 62),
    (280, 103, 210),
    (304, 37, 76),
    (320, 21, 120),
    (352, 21, 44),
    (360, 133, 90),
    (400, 151, 40),
    (416, 25, 52),
    (464, 247, 58),
    (480, 89, 180),
    (512, 31, 64),
    (528, 17, 66),
    (576, 65, 96),
    (608, 37, 76),
    (624, 41, 234),
    (656, 185, 82),
    (704, 155, 44),
    (720, 79, 120),
    (768, 217, 48),
    (800, 17, 80),
    (864, 17, 48),
    (928, 15, 58),
    (992, 65, 124),
    (1024, 31, 64),
    (1088, 171, 204),
    (1152, 35, 72),
    (1184, 19, 74),
    (1216, 39, 76),
    (1248, 19, 78),
    (1280, 199, 240),
    (1312, 21, 82),
    (1408, 43, 88),
    (1504, 49, 846),
    (1632, 25, 102),
    (1760, 27, 110),
    (1824, 29, 114),
    (1888, 45, 354),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interleavers_reach_every_bit() {
        for &(n, f1, f2) in SIZES {
            let (n, f1, f2) = (n as usize, f1 as usize, f2 as usize);
            let mut seen = vec![false; n];
            (0..n).for_each(|i| seen[(f1 * i + f2 * i * i) % n] = true);
            assert!(seen.into_iter().all(|s| s), "{n}");
        }
    }

    /// Encodes a block and returns its three streams.
    fn encode(bits: &[u32]) -> [Vec<u32>; 3] {
        let n = bits.len();
        let &(_, f1, f2) = SIZES.iter().find(|s| s.0 as usize == n).unwrap();
        let run = |order: &dyn Fn(usize) -> usize| {
            let (mut s, mut parity, mut ends) = ([0; 3], vec![], vec![]);
            for i in 0..n + 3 {
                let back = s[1] ^ s[2];
                let bit = if i < n { bits[order(i)] } else { back };
                let a = bit ^ back;
                let z = a ^ s[0] ^ s[2];
                if i < n {
                    parity.push(z)
                } else {
                    ends.extend([bit, z])
                }
                s = [a, s[0], s[1]];
            }
            (parity, ends)
        };
        let (one, mut ends) = run(&|i| i);
        let (two, more) = run(&|i| (f1 as usize * i + f2 as usize * i * i) % n);
        ends.extend(more);
        let mut out = [bits.to_vec(), one, two];
        ends.iter().enumerate().for_each(|(i, &b)| out[i % 3].push(b));
        out
    }

    #[test]
    fn reads_the_networks_through_noise() {
        // SIB1 with 262-01 and 262-23, area 0x1234, cell 0xabcde03, and
        // anything after them.
        let text = concat!(
            "01", "0000", "001", "1", "0010", "0110", "0010", "0", "0000", "0001", "1", "0", "0", "0010", "0011", "1",
            "0001001000110100", "1010101111001101111000000011"
        );
        let mut bits: Vec<u32> = text.bytes().map(|b| (b - b'0') as u32).collect();
        bits.extend((bits.len()..176).map(|i| (i * i / 5 % 2) as u32));
        let crc = bits.iter().fold(0, |c, &b| crc24a(c, b));
        bits.extend((0..24).rev().map(|i| crc >> i & 1));
        let coded = encode(&bits);
        let mut random = 1u32;
        let mut noise = || {
            (0..12)
                .map(|_| {
                    random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (random >> 16) as f32 / 65_536.0
                })
                .sum::<f32>()
                - 6.0
        };
        let mut sib = Box::new(Sib1::new());
        sib.size = 200;
        for version in [0, 2, 3, 1] {
            let mut places = Places::new(200, version);
            for _ in 0..400 {
                let (stream, bit) = places.next();
                sib.soft[stream][bit] += ((1.0 - 2.0 * coded[stream][bit] as f32 + noise()) * 256.0) as i32;
            }
        }
        let got = sib.decode(&mut vec![Whole::ZERO; 4 * LONGEST]).unwrap();
        let text: Vec<String> = got.iter().map(|n| n.to_string()).collect();
        assert_eq!(text, ["262-01", "262-23"]);
        assert_eq!((got.area, got.station()), (0x1234, (0xabcde, 3)));
    }

    #[test]
    fn assignments_have_the_right_lengths() {
        assert_eq!([6, 15, 25, 50, 75, 100].map(long_size), [21, 22, 25, 27, 27, 28]);
        assert_eq!([6, 15, 25, 50, 75, 100].map(short_size), [8, 10, 12, 13, 14, 15]);
        // Spread blocks reach each block once.
        for (n, second) in
            [(6, false), (15, false), (25, false), (50, false), (50, true), (75, true), (100, false), (100, true)]
        {
            let all = spread(n, second).1;
            for slot in spread_blocks(n, second, 0, all).unwrap() {
                assert_eq!(slot.iter().filter(|&&b| b).count(), all, "{n} {second}");
            }
        }
    }
}
