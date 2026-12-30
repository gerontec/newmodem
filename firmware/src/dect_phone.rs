//! The phone's side of the connection in `dect_link.rs`: finds the base of
//! `bin/dect_base.rs`, has it confirm, stays for as long as wanted, and tells
//! every second how it was.

use super::*;
use crate::dect_link::{self, FRAME, HALF, IDENTITY, Sender, hear, message};
use crate::{air, link, radio};

/// Text that goes out a little with every frame, so that nothing waits for it.
struct Text {
    bytes: [u8; 400],
    from: usize,
    to: usize,
}

impl Write for Text {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for &b in s.as_bytes() {
            if self.to < self.bytes.len() {
                self.bytes[self.to] = b;
                self.to += 1;
            }
        }
        Ok(())
    }
}

impl Text {
    fn some(&mut self) {
        let to = (self.from + 40).min(self.to);
        let _ = Usb.write_str(core::str::from_utf8(&self.bytes[self.from..to]).unwrap_or("?"));
        self.from = to;
        if self.from == self.to {
            (self.from, self.to) = (0, 0);
        }
    }
}

impl Scan {
    #[inline(never)]
    pub(super) fn dect_call(&mut self, seconds: u32) {
        const LEAD: usize = dect_field::LEAD;
        let set = self.settings;
        let mhz = dect_link::MHZ;
        let _ = write!(Usb, "\r\ndectcall: looking for the base at {mhz} MHz\r\n");
        let error = (mhz as i64 * 1_000 * -(XTAL_PPB as i64) / 1_000_000_000) as i32;
        let mut gain = set.gain;
        self.receiver.tune(mhz, error, |_| ());
        self.receiver.gain(Some(gain));
        self.receiver.filter(FILTER);
        let half = |w: u32, up: u32| (w << up) as i32 >> 22;
        // Anywhere in the frame; at several gains.
        let begun = clock();
        let mut found = None;
        let mut tries = 0u64;
        // To see why, if there is none: rises of the power, the highest, packets of any kind.
        let (mut rises, mut top, mut any) = (0u32, 0i32, [0u32; 2]);
        while found.is_none() && clock() < begun + 20 * TICKS {
            if tries % 40 == 39 {
                gain = if gain >= 68 { 28 } else { gain + 10 };
                self.receiver.gain(Some(gain));
            }
            tries += 1;
            let at = begun + ((clock() + 1_600 - begun) / FRAME + 1) * FRAME + tries * 7 % 25 * FRAME / 25;
            let Ok((began, words)) = self.receiver.record(at, 16_000) else { continue };
            let mean = words.iter().fold((0, 0), |s, &w| (s.0 + half(w, 12), s.1 + half(w, 22)));
            let (i0, q0) = (mean.0 / 16_000, mean.1 / 16_000);
            let power = |k: usize| words[k..k + 64].iter().map(|&w| (half(w, 12) - i0).pow(2) + (half(w, 22) - q0).pow(2)).sum::<i32>();
            let quiet = (0..240).map(|k| power(k * 64)).min().unwrap_or(0).max(64);
            for k in 1..145 {
                if power(k * 64) < 6 * quiet || power(k * 64 - 64) >= 6 * quiet {
                    continue;
                }
                rises += 1;
                top = top.max(power(k * 64 + 64));
                let from = (k * 64).saturating_sub(LEAD);
                if let Some(f) = dect_field::read(&words[from..], 0, k * 64 - from, 300) {
                    any[f.base as usize] += 1;
                    if any[0] + any[1] < 4 {
                        let _ = write!(Usb, "dectcall: read base={} {:012x} start {}\r\n", f.base, f.bits, f.start as i32 - (k * 64 - from) as i32);
                    }
                }
                let end = (from + dect_link::RX).min(words.len());
                if let Some(h) = hear(&words[from..end], true, k * 64 - from, 160) {
                    if h.field == message(dect_link::NAME, IDENTITY) {
                        found = Some(began + (from + h.start) as u64);
                        break;
                    }
                }
            }
        }
        let Some(mut next) = found else {
            let _ = write!(Usb, "dectcall: no base heard, {tries} looks, {rises} rises, highest {:.1} dBFS, packets {any:?}\r\ndectcall: end\r\n", decibels(top as f32 / 64.0 / 262_144.0));
            return;
        };
        let _ = write!(Usb, "dectcall: found after {} ms, gain {gain}\r\n", (clock() - begun) / 16_000);
        radio::choose_power(set.step);
        let sender = Sender::new(set.rms as f32 * 1.414);
        let mut text = Text { bytes: [0; 400], from: 0, to: 0 };
        let t = clock();
        sender.make(false, message(dect_link::MAC, dect_link::REQUEST), air::second());
        let _ = write!(Usb, "dectcall: a packet takes {} us to make\r\n", (clock() - t) / 16);
        while next < clock() + 32_000 {
            next += FRAME;
        }
        // Ours is slower or faster than the base by this many ticks a frame.
        let mut rate = 0.0f32;
        let mut due = next as f64;
        let (mut up, mut since) = (None::<u64>, clock());
        let asked = clock();
        let (mut frame, mut silent, mut second, mut bye) = (0u32, 0u32, 0u32, 0u32);
        let (mut ok, mut lost, mut wrong, mut late_play) = (0u32, 0u32, 0u32, 0u32);
        let (mut khz, mut level) = (0.0f32, 0.0f32);
        let (mut least, mut most, mut work) = (f32::MAX, f32::MIN, 0u64);
        let mut make = 0u64;
        let (mut base_ok, mut base_wrong) = (0u32, 0u32);
        // For the drift: the first arrival of the connection.
        let mut first = None::<(f64, u32)>;
        let why = loop {
            let at = due as u64;
            let mut got = None;
            if clock() + 800 < at - LEAD as u64 {
                if let Ok((began, words)) = self.receiver.record(at - LEAD as u64, dect_link::RX) {
                    let t = clock();
                    got = hear(words, true, at.saturating_sub(began) as usize, 240).map(|h| (h, began));
                    work = work.max(clock() - t);
                }
            }
            if let Some((h, began)) = got {
                let came = began as f64 + h.start as f64;
                let off = (came - due) as f32;
                (least, most) = (least.min(off), most.max(off));
                rate += off * 0.002;
                due += off as f64 * 0.1;
                (ok, wrong, silent) = (ok + 1, wrong + h.wrong, 0);
                (khz, level) = (khz + h.khz, level + h.level);
                let rest = h.field & 0xff_ffff_ffff;
                match h.field >> 45 {
                    dect_link::MAC if rest == dect_link::CONFIRM && up.is_none() => {
                        up = Some(clock());
                        since = clock();
                        first = Some((came, frame));
                        (ok, lost, wrong, khz, level) = (0, 0, 0, 0.0, 0.0);
                        (least, most) = (f32::MAX, f32::MIN);
                        let _ = write!(text, "dectcall: connected after {} ms\r\n", (clock() - asked) / 16_000);
                    }
                    dect_link::MAC if rest == dect_link::RELEASE && bye > 0 => break "released",
                    dect_link::OURS => (base_ok, base_wrong) = ((rest >> 24) as u32, rest as u32 & 0xff_ffff),
                    _ => {}
                }
                if frame % 8 == 0 {
                    let better = link::follow(gain, h.level);
                    if better != gain {
                        gain = better;
                        self.receiver.gain(Some(gain));
                    }
                }
            } else {
                (lost, silent) = (lost + 1, silent + 1);
            }
            let field = if bye > 0 {
                message(dect_link::MAC, dect_link::RELEASE)
            } else if up.is_none() {
                message(dect_link::MAC, dect_link::REQUEST)
            } else {
                message(dect_link::NAME, IDENTITY)
            };
            // The one made in the frame before, as there is no time for it after
            // listening.
            if frame > 0 {
                late_play += !air::play_from(at + HALF - dect_link::RISE, dect_link::TX, 1) as u32;
            }
            let t = clock();
            sender.make(false, field, air::second());
            make = make.max(clock() - t);
            if up.is_some() && clock() - since >= TICKS && bye == 0 {
                since += TICKS;
                second += 1;
                let n = ok.max(1) as f32;
                // Against true time, the crystals' known errors taken off.
                let ppm = first.map_or(0.0, |(t, f)| (due - t) / ((frame - f) as f64 * FRAME as f64) - 1.0) * 1e6 - XTAL_PPB as f64 / 1e3;
                let _ = write!(
                    text,
                    "dectcall: s={second} ok={ok} lost={lost} wrong={wrong} khz={:.2} ppm={ppm:.3} early_ns={:.0} late_ns={:.0} dbfs={:.1} gain={gain} base_ok={base_ok} base_wrong={base_wrong} missed={late_play} work_us={} make_us={}\r\n",
                    khz / n,
                    least * 62.5,
                    most * 62.5,
                    decibels(level / n),
                    work / 16,
                    make / 16
                );
                (ok, lost, wrong, late_play, khz, level, work) = (0, 0, 0, 0, 0.0, 0.0, 0);
                (least, most) = (f32::MAX, f32::MIN);
            }
            text.some();
            if silent > 300 {
                break "the base is gone";
            }
            if up.is_none() && clock() - asked > 10 * TICKS {
                break "not confirmed";
            }
            bye += (second >= seconds) as u32;
            if bye > 200 {
                break "no answer to the release";
            }
            frame += 1;
            due += FRAME as f64 + rate as f64;
        };
        radio::choose_power(0);
        while text.to > 0 {
            text.some();
        }
        let _ = write!(Usb, "dectcall: {why} after {second} s\r\ndectcall: end\r\n");
    }
}
