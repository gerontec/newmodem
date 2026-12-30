//! Check and decode the packets of light aircraft on 868 MHz.
use crate::parity::PARITY;

#[derive(Debug, PartialEq)]
pub enum Packet {
    /// Only the address can be read, the rest is encrypted.
    Flarm { address: u32 },
    Position(Position),
    /// Correct packet without a position, such as telemetry.
    Other { system: &'static str, address: u32 },
}

#[derive(Debug, PartialEq)]
pub struct Position {
    pub system: &'static str,
    pub address: u32,
    pub kind: &'static str,
    pub lat: f64,
    pub lon: f64,
    pub alt_m: Option<i32>,
    pub speed_kmh: f64,
    pub track_deg: f64,
    pub climb_ms: Option<f64>,
    /// The other fields, as in the packet: name of the column and value
    pub more: Vec<(&'static str, f64)>,
}

/// Manchester: 01 = 1, 10 = 0. Returns the data and the positions of invalid pairs.
fn manchester(chips: &[u8]) -> (Vec<u8>, Vec<usize>) {
    let (mut data, mut bad) = (vec![0u8; chips.len() / 2], vec![]);
    for i in 0..data.len() * 8 {
        match chips[i / 4] >> (6 - 2 * (i % 4)) & 3 {
            1 => data[i / 8] |= 0x80 >> (i % 8),
            2 => {}
            _ => bad.push(i),
        }
    }
    (data, bad)
}

/// Try all values of the invalid bits, at most four of them, until the check passes.
fn repair(chips: &[u8], check: impl Fn(&[u8]) -> bool) -> Option<Vec<u8>> {
    let (data, bad) = manchester(chips);
    if bad.len() > 4 { return None; }
    (0..1u32 << bad.len()).find_map(|m| {
        let mut d = data.clone();
        for (k, i) in bad.iter().enumerate() {
            if m >> k & 1 == 1 { d[i / 8] |= 0x80 >> (i % 8); }
        }
        check(&d).then_some(d)
    })
}

/// `chips`: what follows the 64 chip sync word.
pub fn decode(name: &str, chips: &[u8]) -> Option<Packet> {
    match name {
        "FLARM" => repair(chips.get(..52)?, |d| ccitt(d) == u16::from_be_bytes([d[24], d[25]])).map(|d| Packet::Flarm { address: u32::from_le_bytes([d[0], d[1], d[2], 0]) }),
        "ADSL" => repair(chips.get(..48)?, |d| crc24(d) == 0).map(|d| adsl(&d)),
        "OGN" => repair(chips.get(..52)?, parity).map(|d| ogn(&d)).or_else(|| flarm_in_ogn(chips)),
        _ => None,
    }
}

/// The gateway looks for the last 24 chips of the OGN sync word. Those are also in
/// FLARM packets, two chips behind the FLARM sync word: put these two in front.
fn flarm_in_ogn(chips: &[u8]) -> Option<Packet> {
    let shifted: Vec<u8> = (0..52).map(|i| if i == 0 { 2 } else { chips[i - 1] & 3 } << 6 | chips[i] >> 2).collect();
    decode("FLARM", &shifted)
}

/// The second half of the sync word is part of the checksum.
fn ccitt(d: &[u8]) -> u16 {
    [0x31, 0xFA, 0xB6].iter().chain(&d[..24]).fold(0xFFFF, |mut c, b| {
        c ^= (*b as u16) << 8;
        for _ in 0..8 { c = if c & 0x8000 != 0 { c << 1 ^ 0x1021 } else { c << 1 }; }
        c
    })
}

/// Zero for a correct packet including its three checksum bytes. Same as in ADS-B.
fn crc24(d: &[u8]) -> u32 {
    d.iter().fold(0u32, |mut c, b| {
        c |= *b as u32;
        for _ in 0..8 {
            if c & 0x8000_0000 != 0 { c ^= 0xFFFA_0480; }
            c <<= 1;
        }
        c
    }) >> 8
}

fn parity(d: &[u8]) -> bool {
    // All zero passes every check but is not a packet
    d.iter().any(|b| *b != 0) && PARITY.iter().all(|row| {
        row.iter().enumerate().map(|(i, w)| {
            let b: [u8; 4] = std::array::from_fn(|k| d.get(4 * i + k).copied().unwrap_or(0));
            (u32::from_le_bytes(b) & w).count_ones()
        }).sum::<u32>() % 2 == 0
    })
}

fn words<const N: usize>(d: &[u8]) -> [u32; N] {
    std::array::from_fn(|i| u32::from_le_bytes([d[4 * i], d[4 * i + 1], d[4 * i + 2], d[4 * i + 3]]))
}

const DELTA: u32 = 0x9E37_79B9;

fn mix(y: u32, z: u32, s: u32) -> u32 {
    ((z >> 5 ^ y << 2).wrapping_add(y >> 3 ^ z << 4)) ^ ((s ^ y).wrapping_add(z))
}

/// XXTEA with key 0 and 6 rounds: scrambling, not a secret.
fn descramble(w: &mut [u32; 5]) {
    let mut sum = DELTA.wrapping_mul(6);
    let mut y = w[0];
    for _ in 0..6 {
        for p in (0..5).rev() {
            w[p] = w[p].wrapping_sub(mix(y, w[(p + 4) % 5], sum));
            y = w[p];
        }
        sum = sum.wrapping_sub(DELTA);
    }
}

fn adsl(d: &[u8]) -> Packet {
    let mut w: [u32; 5] = words(&d[1..21]);
    descramble(&mut w);
    let b: Vec<u8> = w.iter().flat_map(|x| x.to_le_bytes()).collect();
    let address = u32::from_le_bytes([b[1], b[2], b[3], b[4]]) >> 6 & 0xFF_FFFF;
    if b[0] != 0x02 { return Packet::Other { system: "ADS-L", address }; }
    let p = &b[7..18];
    let s24 = |x: &[u8]| i32::from_le_bytes([0, x[0], x[1], x[2]]);
    let climb = (p[9] as u32 & 0x7F) << 2 | p[8] as u32 >> 6;
    let c = ranges(climb & 0xFF, 6) as f64 * 0.125;
    Packet::Position(Position {
        system: "ADS-L",
        address,
        kind: match b[6] & 0x1F {
            1 | 2 => "aeroplane", 3 => "helicopter", 4 => "glider", 5 => "balloon", 6 => "ultralight",
            7 => "hang/paraglider", 8 => "skydiver", 9 => "VTOL", 10 => "gyrocopter", 11..=13 => "drone", _ => "unknown",
        },
        lat: (s24(p) >> 1) as f64 * 360.0 / 4_294_967_296.0,
        lon: s24(&p[3..]) as f64 * 360.0 / 4_294_967_296.0,
        alt_m: Some(ranges((p[8] as u32 & 0x3F) << 8 | p[7] as u32, 12) as i32 - 320),
        speed_kmh: ranges(p[6] as u32, 6) as f64 * 0.25 * 3.6,
        track_deg: ((p[10] as u32) << 1 | p[9] as u32 >> 7) as f64 * 360.0 / 512.0,
        climb_ms: (climb != 0x100).then_some(if climb & 0x100 != 0 { -c } else { c }),
        more: [
            ("addr_type", b[1] & 0x3F), ("relay", b[4] >> 7), ("flight_state", b[5] >> 6), ("emergency", b[6] >> 5),
            ("source_integrity", b[18] & 3), ("design_assurance", b[18] >> 2 & 3), ("navig_integrity", b[18] >> 4),
            ("horiz_accuracy", b[19] & 7), ("vert_accuracy", b[19] >> 3 & 3), ("vel_accuracy", b[19] >> 5 & 3), ("spoofing", b[19] >> 7),
        ].map(|(n, v)| (n, v as f64)).into_iter().chain([("sent_s", (b[5] & 0x3F) as f64 * 0.25)]).collect(),
    })
}

fn ogn(d: &[u8]) -> Packet {
    let w: [u32; 5] = words(d);
    let address = w[0] & 0xFF_FFFF;
    // "Other" content, or encrypted by its owner
    if w[0] >> 26 & 1 == 1 || w[0] >> 30 & 1 == 1 { return Packet::Other { system: "OGN", address }; }
    let mut p = [w[1], w[2], w[3], w[4]];
    for v in p.chunks_mut(2) { // TEA with key 0 and 8 rounds: whitening, not a secret
        let mut sum = DELTA.wrapping_mul(8);
        for _ in 0..8 {
            v[1] = v[1].wrapping_sub(v[0] << 4 ^ v[0].wrapping_add(sum) ^ v[0] >> 5);
            v[0] = v[0].wrapping_sub(v[1] << 4 ^ v[1].wrapping_add(sum) ^ v[1] >> 5);
            sum = sum.wrapping_sub(DELTA);
        }
    }
    let s24 = |x: u32| (x << 8) as i32 >> 8;
    let climb = p[3] >> 10 & 0x1FF;
    let c = ranges(climb & 0xFF, 6) as f64 * 0.1;
    Packet::Position(Position {
        system: "OGN",
        address,
        kind: match p[3] >> 20 & 15 {
            1 => "glider", 2 => "tow plane", 3 => "helicopter", 4 => "skydiver", 5 => "drop plane", 6 => "hang glider",
            7 => "paraglider", 8 => "aeroplane", 9 => "jet", 11 => "balloon", 12 => "airship", 13 => "drone",
            14 => "ground vehicle", 15 => "fixed object", _ => "unknown",
        },
        lat: (s24(p[0]) * 8 + 4) as f64 / 600_000.0,
        lon: (s24(p[1]) * 16 + 8) as f64 / 600_000.0,
        alt_m: Some(ranges(p[2] & 0x3FFF, 12) as i32),
        speed_kmh: ranges(p[2] >> 14 & 0x3FF, 8) as f64 * 0.1 * 3.6,
        track_deg: (p[3] & 0x3FF) as f64 * 360.0 / 1024.0,
        climb_ms: (climb != 0x100).then_some(if climb & 0x100 != 0 { -c } else { c }),
        more: {
            let turn = p[2] >> 24;
            let t = ranges(turn & 0x7F, 5) as f64 * 0.1;
            let baro = (((p[1] >> 30 & 1) << 8 | p[3] >> 24) as i32) << 23 >> 23;
            let mut m = vec![
                ("addr_type", (w[0] >> 24 & 3) as f64), ("relay", (w[0] >> 28 & 3) as f64), ("emergency", (w[0] >> 31) as f64),
                ("sent_s", (p[0] >> 24 & 63) as f64), ("fix_quality", (p[0] >> 30) as f64), ("fix_mode", (p[1] >> 31) as f64),
                ("dop", 1.0 + ranges(p[1] >> 24 & 63, 4) as f64 * 0.1), ("stealth", (p[3] >> 19 & 1) as f64),
            ];
            if turn != 0x80 { m.push(("turn_dps", if turn & 0x80 != 0 { -t } else { t })); }
            if baro != 0 { m.push(("baro_diff_m", baro as f64)); }
            m
        },
    })
}

/// FANET, the radio network of paragliders. `d` is the whole packet; the receiver has
/// tested its checksum. Format: github.com/3s1d/fanet-stm32, protocol.md
pub fn fanet(d: &[u8]) -> Option<Packet> {
    let head = *d.first()?;
    let address = (*d.get(1)? as u32) << 16 | (*d.get(3)? as u32) << 8 | *d.get(2)? as u32;
    let mut at = 4;
    if head & 0x80 != 0 {
        let ext = *d.get(4)?;
        at += 1 + if ext & 0x20 != 0 { 3 } else { 0 } + if ext & 0x10 != 0 { 4 } else { 0 };
    }
    let p = d.get(at..)?;
    let kind = head & 0x3F;
    if !matches!((kind, p.len()), (1, 11..) | (7, 7..)) { return Some(Packet::Other { system: "FANET", address }); }
    let s24 = |x: &[u8]| (i32::from_le_bytes([0, x[0], x[1], x[2]]) >> 8) as f64;
    let (lat, lon) = (s24(p) / 93206.0, s24(&p[3..]) / 46603.0);
    if lat.abs() > 90.0 || lon.abs() > 180.0 || (lat == 0.0 && lon == 0.0) { return Some(Packet::Other { system: "FANET", address }); }
    let relay = ("relay", (head >> 6 & 1) as f64);
    // The pilot decides whether others may show the position ("online tracking")
    let hide = |online: bool| ("stealth", !online as u8 as f64);
    // 7 bits with sign, and a bit for a larger step
    let signed = |b: u8, step: f64| ((b << 1) as i8 >> 1) as f64 * if b & 0x80 != 0 { step } else { 1.0 };
    if kind == 7 {
        let state = p[6] >> 4;
        return Some(Packet::Position(Position {
            system: "FANET", address, lat, lon, alt_m: None, speed_kmh: 0.0, track_deg: 0.0, climb_ms: None,
            kind: match state {
                1 => "walking", 2 => "vehicle", 3 => "bike", 4 => "boat", 8 => "needs a ride", 9 => "landed well",
                12 => "needs technician", 13 => "needs medical help", 14 | 15 => "distress call", _ => "on the ground",
            },
            more: vec![relay, hide(p[6] & 1 == 1), ("flight_state", 1.0), ("emergency", if state >= 12 { state as f64 } else { 0.0 })],
        }));
    }
    let t = u16::from_le_bytes([p[6], p[7]]);
    let mut more = vec![relay, hide(t >> 15 == 1), ("flight_state", 2.0)];
    if let Some(b) = p.get(11) { more.push(("turn_dps", signed(*b, 4.0) * 0.25)); }
    if let Some(b) = p.get(12) { more.push(("baro_diff_m", signed(*b, 4.0))); }
    Some(Packet::Position(Position {
        system: "FANET", address, lat, lon,
        kind: ["unknown", "paraglider", "hang glider", "balloon", "glider", "aeroplane", "helicopter", "drone"][(t >> 12 & 7) as usize],
        alt_m: Some((t & 0x7FF) as i32 * if t >> 11 & 1 == 1 { 4 } else { 1 }),
        speed_kmh: (p[8] & 0x7F) as f64 * 0.5 * if p[8] & 0x80 != 0 { 5.0 } else { 1.0 },
        climb_ms: Some(signed(p[9], 5.0) * 0.1),
        track_deg: p[10] as f64 * 360.0 / 256.0,
        more,
    }))
}

/// Number with a step that doubles in each of four ranges.
fn ranges(v: u32, bits: u32) -> u32 {
    let (t, r) = (1 << bits, v >> bits & 3);
    let v = v & (t - 1);
    match r { 0 => v, 1 => t + 1 + (v << 1), 2 => 3 * t + 2 + (v << 2), _ => 7 * t + 4 + (v << 3) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chips(d: &[u8]) -> Vec<u8> {
        d.iter().flat_map(|b| [b >> 4, b & 15]).map(|n| (0..4).fold(0, |c, i| c << 2 | if n >> (3 - i) & 1 == 1 { 1 } else { 2 })).collect()
    }

    /// The checksum against a published ADS-B message.
    #[test]
    fn checksum_of_a_real_adsb_message() {
        let m = 0x8D4840D6202CC371C32CE0576098u128.to_be_bytes();
        assert_eq!(crc24(&m[2..]), 0);
        let mut wrong = m;
        wrong[5] ^= 1;
        assert_ne!(crc24(&wrong[2..]), 0);
    }

    #[test]
    fn adsl_position() {
        // Glider, 47.5 N 11.25 E, 1500 m, 25 m/s, 90 degrees, -2 m/s
        let mut b = [0u8; 20];
        b[0] = 0x02;
        b[1..5].copy_from_slice(&(0x3D1234u32 << 6 | 5).to_le_bytes());
        b[6] = 4;
        let ang = |deg: f64, bits: i32| ((deg * 2f64.powi(bits) / 360.0).round() as i32).to_le_bytes();
        b[7..10].copy_from_slice(&ang(47.5, 25)[..3]);
        b[10..13].copy_from_slice(&ang(11.25, 24)[..3]);
        b[13] = 0x40 | ((100 - 65) / 2) as u8; // second range: 65 + 2 n quarter metres per second
        let (alt, climb, track) = (1820u32, 0x100 | 16u32, 128u32);
        b[14] = alt as u8;
        b[15] = (alt >> 8) as u8 | (climb as u8 & 3) << 6;
        b[16] = (climb >> 2) as u8 | (track as u8 & 1) << 7;
        b[17] = (track >> 1) as u8;
        let mut w: [u32; 5] = words(&b);
        let mut sum = 0u32;
        let mut z = w[4];
        for _ in 0..6 {
            sum = sum.wrapping_add(DELTA);
            for p in 0..5 {
                w[p] = w[p].wrapping_add(mix(w[(p + 1) % 5], z, sum));
                z = w[p];
            }
        }
        let mut d = vec![0u8];
        d.extend(w.iter().flat_map(|x| x.to_le_bytes()));
        let mut e = d.clone();
        e.extend([0, 0, 0]);
        d.extend(&crc24(&e).to_be_bytes()[1..]);
        let mut c = chips(&d);
        c[9] ^= 0x40; // one wrong chip must be repaired
        let Some(Packet::Position(p)) = decode("ADSL", &c) else { panic!() };
        assert_eq!((p.address, p.kind, p.alt_m, p.track_deg, p.climb_ms), (0x3D1234, "glider", Some(1500), 90.0, Some(-2.0)));
        assert!((p.lat - 47.5).abs() < 2e-5 && (p.lon - 11.25).abs() < 3e-5 && (p.speed_kmh - 90.0).abs() < 1.0, "{p:?}");
        c[20] ^= 0xC0; // a wrong bit must be refused
        assert_eq!(decode("ADSL", &c), None);
    }

    #[test]
    fn fanet_position() {
        // Paraglider 11:431F, 47.5 N 11.25 E, 2400 m, 36 km/h, -1.2 m/s, 90 degrees, shown online
        let (lat, lon) = ((47.5f64 * 93206.0) as i32, (11.25f64 * 46603.0) as i32);
        let t: u16 = 1 << 15 | 1 << 12 | 1 << 11 | 600;
        let mut d = vec![0x01, 0x11, 0x1F, 0x43];
        d.extend(&lat.to_le_bytes()[..3]);
        d.extend(&lon.to_le_bytes()[..3]);
        d.extend(t.to_le_bytes());
        d.extend([72, (-12i8 as u8) & 0x7F, 64]);
        let Some(Packet::Position(p)) = fanet(&d) else { panic!() };
        assert_eq!((p.address, p.kind, p.alt_m, p.speed_kmh, p.track_deg), (0x11431F, "paraglider", Some(2400), 36.0, 90.0));
        assert!((p.lat - 47.5).abs() < 2e-5 && (p.lon - 11.25).abs() < 3e-5 && (p.climb_ms.unwrap() + 1.2).abs() < 1e-9);
        assert!(p.more.contains(&("stealth", 0.0)));
        d[11] &= 0x7F; // the pilot does not want to be shown
        let Some(Packet::Position(p)) = fanet(&d) else { panic!() };
        assert!(p.more.contains(&("stealth", 1.0)));
        for n in 0..d.len() { fanet(&d[..n]); } // short packets must not stop the program
    }

    #[test]
    fn noise_is_refused() {
        let mut x = 1u32;
        for _ in 0..20_000 {
            let d: Vec<u8> = (0..26).map(|_| { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x as u8 }).collect();
            assert_eq!(decode("ADSL", &chips(&d)), None);
            assert_eq!(decode("OGN", &chips(&d)), None);
        }
    }
}
