//! Which of the 79 channels classic Bluetooth is on, after the Core
//! specification, volume 2, part B, 2.6. Checked against a recorded connection.

/// Address of the side that sets the pace: its lowest 28 bits.
#[derive(Clone, Copy)]
pub struct Hop {
    a: u32,
    b: u32,
    c: u32,
    d: u32,
    e: u32,
}

impl Hop {
    pub const fn new(address: u32) -> Self {
        let mut c = 0;
        let mut e = 0;
        let mut i = 0;
        while i < 7 {
            if i < 5 {
                c |= (address >> (2 * i) & 1) << i;
            }
            e |= (address >> (2 * i + 1) & 1) << i;
            i += 1;
        }
        Self { a: address >> 23 & 31, b: address >> 19 & 15, c, d: address >> 10 & 511, e }
    }

    #[inline(always)]
    fn select(a: u32, b: u32, c: u32, d: u32, sum: u32, x: u32, y: u32) -> u32 {
        const PAIRS: [(u32, u32); 14] =
            [(0, 1), (2, 3), (1, 2), (3, 4), (0, 4), (1, 3), (0, 2), (3, 4), (1, 4), (0, 3), (2, 4), (1, 3), (0, 3), (1, 2)];
        let mut z = (x + a) % 32 ^ b;
        let control = d | (c ^ y * 31) << 9;
        for (i, (p, q)) in PAIRS.iter().enumerate().rev() {
            let t = (z >> p ^ z >> q) & control >> i & 1;
            z ^= t << p | t << q;
        }
        z + sum + 32 * y
    }

    /// In a connection, at the pace-setter's clock (28 bits, 312.5 us a step);
    /// without regard to channels that are left out.
    #[inline(always)]
    pub fn connected(&self, clock: u32) -> u32 {
        self.within(clock, 79) % 79 * 2 % 79
    }

    /// The same when only `few` channels are in use, one after the other from
    /// `low` on. The answer comes on the channel of the question then.
    pub fn connected_few(&self, clock: u32, low: u32, few: u32) -> u32 {
        let clock = clock & !3;
        let whole = self.connected(clock);
        if (low..low + few).contains(&whole) {
            return whole;
        }
        // The even ones first, then the odd ones.
        let (k, even) = (self.within(clock, few) % few, low + low % 2);
        let evens = (low + few - even).div_ceil(2);
        if k < evens { even + 2 * k } else { low + 1 - low % 2 + 2 * (k - evens) }
    }

    #[inline(always)]
    fn within(&self, clock: u32, few: u32) -> u32 {
        let f = (clock >> 7 & 0x1f_ffff) * 16 % few;
        let (a, c) = (self.a ^ clock >> 21 & 31, self.c ^ clock >> 16 & 31);
        Self::select(a, self.b, c, self.d ^ clock >> 7 & 511, self.e + f, clock >> 2 & 31, clock >> 1 & 1)
    }

    /// Where the called side listens, or with `answer` where it answers a call
    /// that it heard there: `x` is one of 32 places.
    pub fn called(&self, x: u32, answer: bool) -> u32 {
        Self::select(self.a, self.b, self.c, self.d, self.e, x, answer as u32) % 79 * 2 % 79
    }
}
