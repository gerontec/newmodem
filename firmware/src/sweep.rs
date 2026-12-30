//! Finds out how far the radio can be tuned: a spectrum of 16 MHz at every step,
//! far beyond what the chip is specified for. Where the oscillator does not
//! follow any more, known signals stop to move. Only receives.

use super::*;
use crate::dect_field::turn;

const POINTS: usize = 128;

/// `table` has half as many turns as there are points.
pub fn transform<const N: usize>(x: &mut [(f32, f32); N], table: &[(f32, f32)]) {
    for i in 0..N {
        let j = i.reverse_bits() >> (usize::BITS - N.ilog2());
        if i < j {
            x.swap(i, j);
        }
    }
    let mut size = 2;
    while size <= N {
        for from in (0..N).step_by(size) {
            for k in 0..size / 2 {
                let ((a, b), (c, s)) = (x[from + k + size / 2], table[k * N / size]);
                let t = (a * c - b * s, a * s + b * c);
                let u = x[from + k];
                x[from + k] = (u.0 + t.0, u.1 + t.1);
                x[from + k + size / 2] = (u.0 - t.0, u.1 - t.1);
            }
        }
        size *= 2;
    }
}

impl Scan {
    /// From `first` to `last` MHz in steps of `step`. A line each: 128 powers from
    /// the lowest frequency to the highest, 125 kHz apart, in half decibels
    /// below full scale as two hexadecimal digits. `divide` holds the divider of 6/5
    /// on or off; else it is on below 2210 MHz.
    #[inline(never)]
    pub(super) fn sweep(&mut self, first: u32, last: u32, step: usize, divide: Option<bool>) {
        const COUNT: usize = 8_192;
        let half = |w: u32, up: u32| ((w << up) as i32 >> 22) as f32;
        let table: [(f32, f32); POINTS / 2] = core::array::from_fn(|k| turn(-(k as f32) / POINTS as f32));
        let window: [f32; POINTS] = core::array::from_fn(|k| 0.5 - 0.5 * turn(k as f32 / POINTS as f32).0);
        let _ = write!(Usb, "\r\nsweep: receive only, {first} to {last} MHz, gain 68\r\n");
        for mhz in (first..=last).step_by(step) {
            self.receiver.tune_by(divide.unwrap_or(mhz < 2_210), mhz, 0, |_| ());
            self.receiver.filter(FILTER);
            self.receiver.gain(Some(68));
            let mut sum = [0.0f32; POINTS];
            let mut count = 0;
            for _ in 0..12 {
                let Ok((_, words)) = self.receiver.record(clock() + 1_600, COUNT) else { continue };
                let mean = words.iter().fold((0.0, 0.0), |s, &w| (s.0 + half(w, 12), s.1 + half(w, 22)));
                let (i0, q0) = (mean.0 / COUNT as f32, mean.1 / COUNT as f32);
                for part in words.chunks_exact(POINTS) {
                    let mut x: [(f32, f32); POINTS] =
                        core::array::from_fn(|k| ((half(part[k], 12) - i0) * window[k], (half(part[k], 22) - q0) * window[k]));
                    transform(&mut x, &table);
                    sum.iter_mut().zip(&x).for_each(|(s, x)| *s += x.0 * x.0 + x.1 * x.1);
                    count += 1;
                }
            }
            let _ = write!(Usb, "sweep: {mhz} ");
            for k in 0..POINTS {
                let p = sum[(k + POINTS / 2) % POINTS] / count.max(1) as f32 / (512.0 * 512.0 * 48.0 * POINTS as f32);
                let _ = write!(Usb, "{:02x}", (-2.0 * decibels(p.max(1e-12))).clamp(0.0, 255.0) as u8);
            }
            let _ = write!(Usb, "\r\n");
        }
        let _ = write!(Usb, "sweep: end\r\n");
    }
}
