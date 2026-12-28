//! Tries the waveform of the private link (`firmware/src/link.rs`) on a PC: a
//! burst with noise, an offset in frequency and a clock that is 30 ppm off.
//!
//! `cargo run --release --example link --features std`

#[path = "../firmware/src/link.rs"]
#[allow(dead_code)]
mod link;

use link::{Modem, ROOM, RX_BURST, TX_BURST};

/// The two 10-bit parts of a word, one of them at bit 22 and one at bit 12 from
/// the top.
fn part(w: u32, up: u32) -> f64 {
    ((w << up) as i32 >> 22) as f64
}

fn main() {
    let mut modem = Box::new(Modem::new());
    let mut sent = [0u8; ROOM];
    for (i, b) in sent.iter_mut().enumerate() {
        *b = (i * 37 + i / 7) as u8;
    }
    let mut banks = vec![[0u32; 4]; 8_192];
    let (a, b) = banks.split_at_mut(4_096);
    modem.send(&sent, 130, [a, b]);
    let mut tx: Vec<u32> = (0..TX_BURST).map(|i| banks[i / 4][i % 4]).collect();
    // The hole where the sender changes the memory.
    tx[16_360..16_384].fill(0);

    let mut seed = 1u64;
    let mut noise = || {
        let mut one = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 40) as f64 / 16_777_216.0
        };
        (0..12).map(|_| one()).sum::<f64>() - 6.0
    };
    for (hz, rough, size) in [(0.0, 2.0, 1.0), (400.0, 10.0, 1.0), (-600.0, 40.0, 1.0), (300.0, 1.0, 0.1)] {
        let at = |i: f64| match tx.get(i as usize) {
            Some(&w) if i >= 0.0 => (part(w, 22), part(w, 12)),
            _ => (0.0, 0.0),
        };
        let rx: Vec<u32> = (0..16_000)
            .map(|n| {
                let t = (n as f64 - 1_605.3) * 2.5 * (1.0 + 30e-6);
                let (i, f) = (t.floor(), t.fract().abs());
                let f = if t < 0.0 { 1.0 - f } else { f };
                let (a, b) = (at(i), at(i + 1.0));
                let x = (a.0 * (1.0 - f) + b.0 * f, a.1 * (1.0 - f) + b.1 * f);
                let (s, c) = (std::f64::consts::TAU * hz * n as f64 / 16e6 + 1.0).sin_cos();
                let word = |v: f64| v.round().clamp(-511.0, 511.0) as i32 as u32 & 0x3ff;
                let re = (x.0 * c - x.1 * s) * size + rough * noise() - 5.0;
                let im = (x.0 * s + x.1 * c) * size + rough * noise() + 7.0;
                word(im) | word(re) << 10
            })
            .collect();
        let start = Modem::edge(&rx, 256, 16_000 - RX_BURST - 64).expect("a burst");
        let mut got = [0; ROOM];
        let (right, ratio) = modem.receive(&rx, start, &mut got);
        println!("{hz} Hz off, noise {rough}, size {size}: starts at {start}, right: {right}, SNR {:.1} dB", 10.0 * ratio.log10());
        assert!(right && got == sent);
    }
}
