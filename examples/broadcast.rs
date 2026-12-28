//! Works out the signal that `firmware/src/bin/cell.rs` sends, writes it to
//! the file that is named, and checks that the cell lister can read it.
//!
//! The cell: PCI 500, 6 resource blocks, one antenna, frame 512. It has no
//! operator, as the block with the operator's number (SIB1) is not sent.

use nrwave::phy::cells::{Finder, Kind};
use nrwave::phy::{crc::crc16, gold::Gold};
use std::f64::consts::{FRAC_1_SQRT_2, TAU};

type C = (f64, f64);
const PCI: u32 = 500;
/// Seconds of a symbol without its prefix.
const USEFUL: f64 = 1.0 / 15e3;
const TS: f64 = 1.0 / 30.72e6;
const RATE: f64 = 40e6;

fn turn(cycles: f64) -> C {
    ((cycles * TAU).cos(), (cycles * TAU).sin())
}

/// Sequence of 31 for the secondary signal, 1 or -1.
fn sequence(taps: &[usize]) -> Vec<f64> {
    let mut x = vec![0, 0, 0, 0, 1];
    while x.len() < 31 {
        let i = x.len() - 5;
        x.push(taps.iter().map(|t| x[i + t]).sum::<usize>() % 2);
    }
    x.iter().map(|&b| 1.0 - 2.0 * b as f64).collect()
}

fn main() {
    let (nid1, nid2) = (PCI as usize / 3, PCI as usize % 3);
    let sync = |n: usize| if n < 31 { n as i32 - 31 } else { n as i32 - 30 };
    let root = [25, 29, 34][nid2];
    let first: Vec<(i32, C)> = (0..62)
        .map(|n| {
            let m = n + (n >= 31) as usize;
            (sync(n), turn(-((root * m * (m + 1) % 126) as f64) / 126.0))
        })
        .collect();

    // TS 36.211, 6.11.2, first half of the frame.
    let (s, c, z) = (sequence(&[2, 0]), sequence(&[3, 0]), sequence(&[4, 2, 1, 0]));
    let q = nid1 / 30;
    let q = (nid1 + q * (q + 1) / 2) / 30;
    let m = nid1 + q * (q + 1) / 2;
    let (m0, m1) = (m % 31, (m % 31 + m / 31 + 1) % 31);
    let second: Vec<(i32, C)> = (0..62)
        .map(|k| {
            let n = k / 2;
            let v = if k % 2 == 0 {
                s[(n + m0) % 31] * c[(n + nid2) % 31]
            } else {
                s[(n + m1) % 31] * c[(n + nid2 + 3) % 31] * z[(n + m0 % 8) % 31]
            };
            (sync(k), (v, 0.0))
        })
        .collect();

    // The block: 6 resource blocks, PHICH normal and one, frame 512.
    let data: u32 = 0b010 << 18 | (512 / 4) << 10;
    let message = (data as u64) << 16 | crc16(&data.to_be_bytes()[1..]) as u64;
    let bit = |i: usize| (message >> (39 - i % 40) & 1) as u32;
    let columns = [
        1, 17, 9, 25, 5, 21, 13, 29, 3, 19, 11, 27, 7, 23, 15, 31, 0, 16, 8, 24, 4, 20, 12, 28, 2, 18, 10, 26, 6, 22,
        14, 30,
    ];
    let mut coded = vec![];
    for generator in [0o133u32, 0o171, 0o165] {
        for column in columns {
            for i in [column - 24, column + 8].into_iter().filter(|&i| i >= 0) {
                let register = (0..7).fold(0, |a, d| a | bit(i as usize + 40 - d) << (6 - d));
                coded.push(((register & generator).count_ones() & 1) as u8);
            }
        }
    }
    let mut scrambling = Gold::new(PCI);
    let mut soft = |j: usize| (1.0 - 2.0 * (coded[j % 120] ^ scrambling.next_bit()) as f64) * FRAC_1_SQRT_2;
    let symbols: Vec<C> = (0..240).map(|i| (soft(2 * i), soft(2 * i + 1))).collect();
    let shift = PCI as usize % 6;
    let mut grid = [[(0.0, 0.0); 72]; 4];
    let mut symbols = symbols.into_iter();
    for (l, row) in grid.iter_mut().enumerate() {
        for (k, x) in row.iter_mut().enumerate() {
            // Room is left for the pilots of four antennas.
            if l > 1 || k % 3 != shift % 3 {
                *x = symbols.next().unwrap();
            }
        }
    }
    assert!(symbols.next().is_none());
    let mut bits = Gold::new(1024 * 15 * (2 * PCI + 1) + 2 * PCI + 1);
    bits.skip_bits(208);
    for m in 0..12 {
        let mut b = || (1.0 - 2.0 * bits.next_bit() as f64) * FRAC_1_SQRT_2;
        grid[0][6 * m + shift] = (b(), b());
    }

    // Symbols one after the other, with some silence around for the filter.
    let mut parts = vec![(144.0, second), (144.0, first)];
    for (l, row) in grid.iter().enumerate() {
        let tones = row.iter().enumerate().map(|(k, &d)| (k as i32 - 36 + (k >= 36) as i32, d)).collect();
        parts.push((if l == 0 { 160.0 } else { 144.0 }, tones));
    }
    const EDGE: usize = 40;
    let mut out: Vec<C> = vec![(0.0, 0.0); EDGE];
    let (mut at, mut primary) = (0.0, 0.0);
    for (i, (prefix, tones)) in parts.iter().enumerate() {
        let useful = at + prefix * TS;
        if i == 1 {
            primary = useful;
        }
        at = useful + USEFUL;
        while ((out.len() - EDGE) as f64) < at * RATE {
            let t = (out.len() - EDGE) as f64 / RATE - useful;
            out.push(tones.iter().fold((0.0, 0.0), |a, &(k, d)| {
                let w = turn(k as f64 * 15e3 * t);
                (a.0 + d.0 * w.0 - d.1 * w.1, a.1 + d.0 * w.1 + d.1 * w.0)
            }));
        }
    }
    out.resize(out.len() + EDGE, (0.0, 0.0));
    // Low pass of 2 us, for the steps between the symbols.
    let tap = |n: i32| {
        let x = n as f64;
        let sinc = if n == 0 { 1.0 } else { (TAU * 1.2e6 / RATE * x).sin() / (TAU * 1.2e6 / RATE * x) };
        sinc * (0.42 + 0.5 * (TAU * x / 82.0).cos() + 0.08 * (2.0 * TAU * x / 82.0).cos())
    };
    let taps: Vec<f64> = (-40..=40).map(tap).collect();
    let smooth: Vec<C> = (0..out.len() as i32)
        .map(|i| {
            taps.iter().enumerate().fold((0.0, 0.0), |a, (n, w)| {
                let x = out.get((i + n as i32 - 40) as usize).copied().unwrap_or_default();
                (a.0 + w * x.0, a.1 + w * x.1)
            })
        })
        .collect();
    let peak = smooth.iter().map(|x| x.0.abs().max(x.1.abs())).fold(0.0, f64::max);
    let mean = smooth.iter().map(|x| x.0 * x.0 + x.1 * x.1).sum::<f64>() / smooth.len() as f64;
    let bytes: Vec<u8> = smooth
        .iter()
        .flat_map(|x| [x.0, x.1])
        .flat_map(|v| ((v / peak * 32_000.0).round() as i16).to_le_bytes())
        .collect();
    let file = std::env::args().nth(1).expect("name of the file to write");
    std::fs::write(&file, &bytes).unwrap();
    println!("{} samples, mean {:.1} dB below a tone of full scale", smooth.len(), 10.0 * (peak * peak / mean).log10());

    // As the receiver would record it: 16 MHz, 2 MHz beside the middle, with
    // the hole where the sender changes the memory.
    let words: Vec<u32> = (0..12_000)
        .map(|n| {
            let t = (n as f64 / 16e6 - 500e-6) * RATE + (primary * RATE + EDGE as f64) - 0.0;
            let i = t.floor();
            let hole = (16_360.0..16_384.0).contains(&i);
            let x = if i < 0.0 || hole { (0.0, 0.0) } else { smooth.get(i as usize).copied().unwrap_or_default() };
            let w = turn(2.0e6 / 16e6 * n as f64);
            let q = |v: f64| (v / peak * 200.0).round() as i32 as u32 & 0x3ff;
            q(x.0 * w.0 - x.1 * w.1) << 10 | q(x.0 * w.1 + x.1 * w.0)
        })
        .collect();
    let mut finder = Box::new(Finder::new());
    let words = &words[8_000 - 2_000..];
    finder.load(&[words, &[0; 8_000]].concat());
    let hit = finder.primary(Kind::Lte, 2.0e6);
    println!("{hit:?}");
    let all = [words, &[0; 8_000]].concat();
    let found = finder.identify(&all, hit.at, Kind::Lte, hit.nid2, 2.0e6).expect("a cell");
    println!("{found:?}");
    assert!(found.pci as u32 == PCI && found.mib.is_some());
}
