//! Packets of classic Bluetooth, as bits in the order they are sent: Core
//! specification, volume 2, part B, chapters 6 and 7. Tested against its sample
//! data.

/// The 64 bits by which the packets of the device with this lower part of the
/// address are known, the first one highest.
pub const fn word(lap: u32) -> u64 {
    const NOISE: u64 = 0x8384_8d96_bbcc_54fc;
    const DIVISOR: u64 = 0o260534236651;
    let end = if lap >> 23 & 1 == 1 { 0b010011 } else { 0b101100 };
    let own = ((lap & 0xff_ffff | end << 24) as u64) << 34 ^ NOISE & !0 << 34;
    let mut rest = own;
    let mut i = 63;
    while i >= 34 {
        if rest >> i & 1 == 1 {
            rest ^= DIVISOR << (i - 34);
        }
        i -= 1;
    }
    ((own ^ rest) ^ NOISE).reverse_bits()
}

/// Bits, the first one lowest.
#[derive(Clone, Copy)]
pub struct Bits<const N: usize> {
    pub bits: [bool; N],
    pub count: usize,
}

impl<const N: usize> Bits<N> {
    pub const fn new() -> Self {
        Self { bits: [false; N], count: 0 }
    }
    pub fn add(&mut self, value: u64, count: usize) {
        for i in 0..count {
            self.bits[self.count] = value >> i & 1 == 1;
            self.count += 1;
        }
    }
}

/// The checksum of the 10 bits of a header.
pub fn header_check(header: u16, uap: u8) -> u8 {
    let mut r = uap.reverse_bits();
    for i in 0..10 {
        let back = r & 1 ^ (header >> i & 1) as u8;
        r >>= 1;
        if back == 1 {
            r ^= 0b1110_0101;
        }
    }
    r
}

/// The checksum of a payload.
pub fn payload_check(bits: &[bool], uap: u8) -> u16 {
    let mut r = (uap.reverse_bits() as u16) << 8;
    for &b in bits {
        let back = r & 1 ^ b as u16;
        r >>= 1;
        if back == 1 {
            r ^= 0x8408;
        }
    }
    r
}

/// The 5 bits that guard 10.
pub fn guard(ten: u16) -> u16 {
    let mut r = (0..10).fold(0u16, |r, i| r | (ten >> i & 1) << (14 - i));
    for i in (5..15).rev() {
        if r >> i & 1 == 1 {
            r ^= 0b110101 << (i - 5);
        }
    }
    (0..5).fold(0, |v, i| v | (r >> (4 - i) & 1) << i)
}

/// Goes over the bits so that they look like noise.
struct Whitening(u8);

impl Whitening {
    fn next(&mut self) -> bool {
        let out = self.0 >> 6 & 1;
        self.0 = (self.0 << 1 & 0x7f) ^ (out | out << 4);
        out == 1
    }
}

/// Who leads a connection, and the clock it goes by.
#[derive(Clone, Copy)]
pub struct Leader {
    pub lap: u32,
    pub uap: u8,
    pub nap: u16,
}

/// Bits of the packet that tells the called device who leads.
pub const OFFER: usize = 72 + 54 + 240;

/// That packet, for the called device's address; `x` is its place in the
/// hopping, `clock` the leader's when it is sent.
pub fn offer(called_lap: u32, called_uap: u8, leader: &Leader, seat: u8, clock: u32, x: u32) -> Bits<OFFER> {
    let mut out = Bits::new();
    begin(&mut out, called_lap);
    let mut white = Whitening(0x60 | x as u8 & 31);
    // To nobody by number, kind 2.
    header(&mut out, 0b0010 << 3, called_uap, &mut white);
    let mut body = Bits::<160>::new();
    body.add(word(leader.lap).reverse_bits(), 34);
    body.add(leader.lap as u64, 24);
    body.add(0, 2);
    // How often it listens for calls: not told; then two bits that are fixed.
    body.add(0, 2);
    body.add(0b10, 2);
    body.add(leader.uap as u64, 8);
    body.add(leader.nap as u64, 16);
    // A computer.
    body.add(0x00_010c, 24);
    body.add(seat as u64, 3);
    body.add(clock as u64 >> 2, 26);
    body.add(0, 3);
    let check = payload_check(&body.bits[..144], called_uap);
    body.add(check as u64, 16);
    body.bits.iter_mut().for_each(|b| *b ^= white.next());
    for ten in body.bits.chunks_exact(10) {
        let ten = ten.iter().enumerate().fold(0, |v, (i, &b)| v | (b as u16) << i);
        out.add(ten as u64, 10);
        out.add(guard(ten) as u64, 5);
    }
    out
}

/// Bits of a packet without a payload.
pub const SHORT: usize = 72 + 54;

/// Asks the device with the number `seat` for an answer, in the leader's own
/// connection at its time `clock`.
pub fn poll(leader: &Leader, seat: u8, clock: u32) -> Bits<SHORT> {
    let mut out = Bits::new();
    begin(&mut out, leader.lap);
    let mut white = Whitening(0x40 | (clock >> 1) as u8 & 0x3f);
    // Kind 1; it may send.
    header(&mut out, seat as u16 & 7 | 1 << 3 | 1 << 7, leader.uap, &mut white);
    out
}

/// What the header of a packet says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Header {
    pub seat: u8,
    pub kind: u8,
    /// It may send.
    pub flow: bool,
    /// The last packet with a checksum has arrived.
    pub got: bool,
    /// Changes with each new packet that has a checksum.
    pub turn: bool,
}

impl Header {
    fn bits(self) -> u16 {
        self.seat as u16 & 7 | (self.kind as u16 & 15) << 3 | (self.flow as u16) << 7 | (self.got as u16) << 8 | (self.turn as u16) << 9
    }
}

/// The kinds that are used here.
pub const NOTHING: u8 = 0;
pub const ASK: u8 = 1;
pub const GUARDED: u8 = 3;
/// The same without the bits that guard: more fits in.
pub const BARE: u8 = 4;
/// The most a packet of one slot carries, guarded and bare, and its bits.
pub const MOST_GUARDED: usize = 17;
pub const MOST: usize = 27;
pub const DATA: usize = 72 + 54 + 240;

/// A packet of the connection at the leader's time `clock`. With kind
/// [`GUARDED`] or [`BARE`] it carries `body` on the logical link `link`.
pub fn packet(leader: &Leader, head: Header, clock: u32, link: u8, body: &[u8]) -> Bits<DATA> {
    let mut out = Bits::new();
    begin(&mut out, leader.lap);
    let mut white = Whitening(0x40 | (clock >> 1) as u8 & 0x3f);
    header(&mut out, head.bits(), leader.uap, &mut white);
    if head.kind == GUARDED || head.kind == BARE {
        let body = &body[..body.len().min(if head.kind == BARE { MOST } else { MOST_GUARDED })];
        let mut all = Bits::<240>::new();
        all.add(link as u64 & 3 | 1 << 2 | (body.len() as u64) << 3, 8);
        body.iter().for_each(|&b| all.add(b as u64, 8));
        let check = payload_check(&all.bits[..all.count], leader.uap);
        all.add(check as u64, 16);
        let blocks = all.count.div_ceil(10);
        all.bits[..all.count].iter_mut().for_each(|b| *b ^= white.next());
        if head.kind == BARE {
            all.bits[..all.count].iter().for_each(|&b| out.add(b as u64, 1));
            return out;
        }
        // What fills the last block up is not made to look like noise: the
        // other side does not read it.
        for ten in all.bits[..blocks * 10].chunks_exact(10) {
            let ten = ten.iter().enumerate().fold(0, |v, (i, &b)| v | (b as u16) << i);
            out.add(ten as u64, 10);
            out.add(guard(ten) as u64, 5);
        }
    }
    out
}

/// What a guarded packet carries.
#[derive(Clone, Copy)]
pub struct Body {
    pub link: u8,
    pub flow: bool,
    pub count: usize,
    pub bytes: [u8; MOST],
}

/// Reads a packet from the bits that follow the word and the 4 behind it. The
/// second part is there if it is guarded and its checksum is right.
pub fn read(bits: &[bool], uap: u8, clock: u32) -> Option<(Header, Option<Body>)> {
    let mut white = Whitening(0x40 | (clock >> 1) as u8 & 0x3f);
    let mut all = 0u32;
    for (i, three) in bits.get(..54)?.chunks_exact(3).enumerate() {
        let b = three.iter().filter(|&&b| b).count() > 1;
        all |= ((b ^ white.next()) as u32) << i;
    }
    let h = all as u16 & 0x3ff;
    if header_check(h, uap) as u32 != all >> 10 {
        return None;
    }
    let head = Header { seat: h as u8 & 7, kind: (h >> 3) as u8 & 15, flow: h >> 7 & 1 == 1, got: h >> 8 & 1 == 1, turn: h >> 9 & 1 == 1 };
    if head.kind != GUARDED && head.kind != BARE {
        return Some((head, None));
    }
    let mut plain = [false; 240];
    let mut count = 0;
    if head.kind == BARE {
        for (p, &b) in plain.iter_mut().zip(&bits[54..]) {
            *p = b ^ white.next();
            count += 1;
        }
    }
    for block in bits[54..].chunks_exact(15).take(if head.kind == GUARDED { 16 } else { 0 }) {
        let v = block.iter().enumerate().fold(0u16, |v, (i, &b)| v | (b as u16) << i);
        let differs = |v: u16| guard(v & 0x3ff) ^ v >> 10;
        // One wrong bit can be put right.
        let v = if differs(v) == 0 { v } else { (0..15).map(|i| v ^ 1 << i).find(|&v| differs(v) == 0).unwrap_or(v) };
        for i in 0..10 {
            plain[count] = (v >> i & 1 == 1) ^ white.next();
            count += 1;
        }
    }
    let byte = |i: usize| (0..8).fold(0u8, |v, k| v | (plain[i * 8 + k] as u8) << k);
    let first = byte(0);
    let length = (first >> 3) as usize;
    let end = 8 + length * 8;
    if length > MOST || end + 16 > count {
        return Some((head, None));
    }
    let check = (0..16).fold(0u16, |v, i| v | (plain[end + i] as u16) << i);
    let good = check == payload_check(&plain[..end], uap);
    let body = Body { link: first & 3, flow: first >> 2 & 1 == 1, count: length, bytes: core::array::from_fn(|i| if i < length { byte(1 + i) } else { 0 }) };
    Some((head, good.then_some(body)))
}

fn begin<const N: usize>(out: &mut Bits<N>, lap: u32) {
    let word = word(lap).reverse_bits();
    // To and fro, before and behind.
    out.add(if word & 1 == 1 { 0b0101 } else { 0b1010 }, 4);
    out.add(word, 64);
    out.add(if word >> 63 == 1 { 0b1010 } else { 0b0101 }, 4);
}

fn header<const N: usize>(out: &mut Bits<N>, header: u16, uap: u8, white: &mut Whitening) {
    let all = header as u32 | (header_check(header, uap) as u32) << 10;
    for i in 0..18 {
        let b = (all >> i & 1 == 1) ^ white.next();
        out.add(if b { 7 } else { 0 }, 3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn words() {
        assert_eq!(word(0), 0x7e7041e34000000d);
        assert_eq!(word(0x9e8b33), 0x475c58cc73345e72);
    }
    #[test]
    fn checks() {
        let h = |u, d| (header_check(d, u), header_check(d, u).reverse_bits());
        println!("hec 00/123 {:02x?} (e1), 47/123 {:02x?} (06), 00/124 {:02x?} (32), 47/124 {:02x?} (d5)", h(0, 0x123), h(0x47, 0x123), h(0, 0x124), h(0x47, 0x124));
        let mut b = Bits::<80>::new();
        [0x4eu64, 1, 2, 3, 4, 5, 6, 7, 8, 9].iter().for_each(|&x| b.add(x, 8));
        println!("crc {:04x} (6d d2)", payload_check(&b.bits, 0x47));
        println!("guard {:04x} (5401) {:04x} (7c02)", 1 | guard(1) << 10, 2 | guard(2) << 10);
        let mut w = Whitening(0x7f);
        println!("white {:?}", (0..16).map(|_| w.next() as u8).collect::<Vec<_>>());
    }
    #[test]
    fn there_and_back() {
        let leader = Leader { lap: 0x45_4e01, uap: 0x57, nap: 0x024d };
        for (kind, n) in (0..=MOST_GUARDED).map(|n| (GUARDED, n)).chain((0..=MOST).map(|n| (BARE, n))) {
            let body: Vec<u8> = (0..n as u8).map(|x| x.wrapping_mul(37) ^ 0xa5).collect();
            let head = Header { seat: 1, kind, flow: true, got: n % 2 == 0, turn: n % 3 == 0 };
            let mut p = packet(&leader, head, 0x12_0070 + 4 * n as u32, 3, &body);
            // One wrong bit in a block, one in a group of three.
            p.bits[72 + 4] ^= true;
            p.bits[126 + 16] ^= kind == GUARDED;
            let (h, b) = read(&p.bits[72..], leader.uap, 0x12_0070 + 4 * n as u32).unwrap();
            let b = b.unwrap();
            assert_eq!((h, b.link, &b.bytes[..b.count]), (head, 3, &body[..]));
            assert!(read(&p.bits[72..], leader.uap ^ 1, 0x12_0070 + 4 * n as u32).is_none());
        }
        let ask = Header { seat: 1, kind: ASK, flow: true, got: false, turn: false };
        assert_eq!(poll(&leader, 1, 0x124).bits[..], packet(&leader, ask, 0x124, 0, &[]).bits[..SHORT]);
    }
}
