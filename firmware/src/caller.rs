//! The phone's side of our own link at 2475 MHz: finds the cell of
//! `bin/cell.rs`, proves with the SIM card in software who it is, has the cell
//! prove the same, and tests how fast the link is both ways.

use super::*;
use crate::bursts::{self, Result as Count};
use crate::link::{self, Modem, BURSTS, PERIOD, PRIMARY, ROOM, SLOT, TALK};
use crate::{air, radio};

const _: () = assert!(size_of::<Modem>() <= size_of::<Sib1>());

/// To the nearest whole number.
fn nearest(x: f32) -> i32 {
    (x + if x < 0.0 { -0.5 } else { 0.5 }) as i32
}

impl Scan {
    /// Attaches, tests and detaches. `quit` sends the cell home.
    #[inline(never)]
    pub(super) fn link(&mut self, quit: bool) {
        let set = self.settings;
        // There is no room for both; the other one starts over afterwards.
        let shared: *mut Sib1 = self.sib;
        // SAFETY: nothing in here uses `sib`, and both are nothing but numbers,
        // new ones all zeros.
        let modem = unsafe {
            core::ptr::write_bytes(shared, 0, 1);
            &mut *shared.cast::<Modem>()
        };
        let _ = write!(Usb, "scan: link, looking for the cell at {} MHz\r\n", set.mhz);
        // How long the arithmetic takes.
        let t = clock();
        modem.send(&link::test(0), set.rms, air::banks());
        let u = clock();
        if let Ok((_, words)) = self.receiver.record(u + 3_200, 16_000) {
            let v = clock();
            modem.receive(words, 1_600, &mut [0; ROOM]);
            let w = clock();
            let _ = write!(Usb, "scan: link arithmetic: {} us to make a burst, {} us to read one\r\n", (u - t) / 16, (w - v) / 16);
        }
        radio::choose_power(set.step);
        let done = self.link_up(modem, set.gain, set.rms, set.seconds, quit);
        radio::choose_power(0);
        if let Err(why) = done {
            let _ = write!(Usb, "scan: link failed: {why}\r\n");
        }
        // SAFETY: as above; `modem` is not used any more.
        unsafe { core::ptr::write_bytes(shared, 0, 1) };
        let _ = write!(Usb, "scan: link end\r\n");
    }

    fn tune_link(&mut self, khz: i32, gain: u8) {
        let error = (self.settings.mhz as i64 * 1_000 * -(XTAL_PPB as i64) / 1_000_000_000) as i32;
        self.receiver.tune(self.settings.mhz, khz + error, |_| ());
        self.receiver.gain(Some(gain));
        self.receiver.filter(FILTER);
    }

    /// Looks for the broadcast until `end`: when its primary signal came, and
    /// how many hertz off.
    #[inline(never)]
    fn search(&mut self, end: u64) -> Option<(u64, f32)> {
        let start = clock();
        let mut n = 0;
        while clock() < end {
            let wish = start + n * (PERIOD + LOOK_STEP);
            n += 1;
            let now = clock() + 1_600;
            let at = wish + now.saturating_sub(wish).div_ceil(PERIOD) * PERIOD;
            let Ok((at, words)) = self.receiver.record(at, LOOK) else { continue };
            self.finder.load(words);
            let mut best = (Hit { quality: 0.0, nid2: 0, at: 0 }, 0.0);
            // The cell knows the error of its crystal; if not, look further.
            let wide = if n < 150 { 2 } else { 10 };
            for step in -wide..=wide {
                let hz = step as f32 * 5_000.0;
                let hit = self.finder.primary(Kind::Lte, hz);
                if hit.quality > best.0.quality {
                    best = (hit, hz);
                }
            }
            if best.0.quality < Kind::Lte.threshold() || best.0.nid2 != 2 {
                continue;
            }
            let when = at + best.0.at as u64;
            for _ in 0..3 {
                if let Some((when, found)) = self.sync(when, best.1) {
                    return Some((when, best.1 + found.offset_hz));
                }
            }
        }
        None
    }

    /// `ticks` of the cell after `when`, on our own clock.
    fn ahead(&self, when: u64, ticks: u64) -> u64 {
        (when + ticks).wrapping_add_signed((ticks as f32 * self.rate) as i64)
    }

    /// Hears the next broadcast of our cell.
    #[inline(never)]
    fn sync(&mut self, when: u64, hz: f32) -> Option<(u64, Found)> {
        let next = self.ahead(when, (clock() + 6_400 + BEFORE as u64 - when).div_ceil(PERIOD) * PERIOD);
        let (at, words) = self.receiver.record(next - BEFORE as u64, WANTED).ok()?;
        self.finder.load(words);
        let hit = self.finder.primary(Kind::Lte, hz);
        let found = self.finder.identify(words, hit.at, Kind::Lte, hit.nid2, hz)?;
        (found.pci == 500 && found.mib.is_some()).then_some((at + hit.at as u64, found))
    }

    /// Says something and waits for one of the answers.
    #[inline(never)]
    fn ask(&mut self, modem: &mut Modem, when: &mut u64, rms: i32, what: &[u8; ROOM], want: u8) -> Result<[u8; ROOM], &'static str> {
        let (mut heard, mut sent, mut edges) = (0, 0, 0);
        for _ in 0..12 {
            if let Some((at, _)) = self.sync(*when, 0.0) {
                *when = at;
                heard += 1;
            }
            let start = *when - PRIMARY;
            modem.send(what, rms, air::banks());
            let n = (clock() + 3_200 - start - TALK).div_ceil(PERIOD);
            let at = self.ahead(start, n * PERIOD + TALK);
            if !air::play(at, link::TX_BURST) {
                continue;
            }
            let mut m = [0; ROOM];
            sent += 1;
            let got = bursts::read(&mut self.receiver, modem, at + PERIOD, &mut m);
            if let Some((right, ratio, late)) = got {
                edges += 1;
                if !right {
                    let (ratio, level) = (decibels(ratio), decibels(modem.level));
                    let _ = write!(Usb, "scan: link burst wrong, SNR {ratio:.1} dB, {level:.1} dBFS, {late} ticks late\r\n");
                }
            }
            if let Some((true, _, _)) = got {
                self.gain = link::follow(self.gain, modem.level);
                self.receiver.gain(Some(self.gain));
                match link::kind(&m) {
                    Some((k, _)) if k == want => return Ok(m),
                    Some((link::REJECT, _)) => return Err("the cell refuses the card"),
                    _ => {}
                }
            }
        }
        let _ = write!(Usb, "scan: link: {heard} broadcasts heard, {sent} bursts sent, {edges} bursts came\r\n");
        Err("no answer")
    }

    #[inline(never)]
    fn link_up(&mut self, modem: &mut Modem, gain: u8, rms: i32, seconds: u32, quit: bool) -> Result<(), &'static str> {
        self.gain = gain;
        let end = clock() + 60 * TICKS;
        self.rate = 0.0;
        self.tune_link(0, gain);
        let (_, hz) = self.search(end).ok_or("no cell")?;
        let khz = nearest(hz / 1_000.0);
        self.khz = khz;
        self.tune_link(khz, gain);
        let (mut when, rest) = self.search(end).ok_or("cell lost")?;
        // Both crystals make the radio's frequency and the clock.
        self.rate = XTAL_PPB as f32 / 1e9 - (khz as f32 * 1e3 + rest) / (self.settings.mhz as f32 * 1e6);
        let began = clock();
        let _ = write!(Usb, "scan: link cell 500 found, {} Hz off, {} Hz after tuning\r\n", hz as i32, rest as i32);
        let Some(identity) = self.sim.as_ref().map(|s| s.identity) else { return Err("no card") };
        let request = link::message(link::REQUEST, 0, &identity);
        let m = self.ask(modem, &mut when, rms, &request, link::CHALLENGE)?;
        let tac = u16::from_le_bytes([m[8], m[9]]);
        let mut challenge = [0; 32];
        challenge.copy_from_slice(&m[10..42]);
        let answer = self.sim.as_mut().ok_or("no card")?.answer(&challenge)?;
        let level = decibels(modem.level);
        // The cell takes the error of its crystal out of the frequency, not of its
        // clock.
        self.rate -= i32::from_le_bytes([m[42], m[43], m[44], m[45]]) as f32 / 1e9;
        let _ = write!(Usb, "scan: link TAC {tac}, the cell has the key, burst {level:.1} dBFS, now gain {}\r\n", self.gain);
        if tac != self.settings.tac {
            return Err("another area");
        }
        self.ask(modem, &mut when, rms, &link::message(link::RESPONSE, 0, &answer), link::ACCEPT)?;
        let _ = write!(Usb, "scan: link attached after {} ms\r\n", (clock() - began) / link::MS);
        if quit {
            // It does not answer that.
            let _ = self.ask(modem, &mut when, rms, &link::message(link::QUIT, 0, &[]), 0);
            let _ = write!(Usb, "scan: link cell sent home\r\n");
            return Ok(());
        }
        // With what a block takes, so that it ends in time.
        let end = clock() + seconds.max(8) as u64 * TICKS - 2 * BURSTS * SLOT - TICKS / 2;
        let mut failed = 0;
        while clock() < end && failed < 10 {
            // `quit` or an empty line from the computer.
            if self.ordered(Kind::Lte) {
                break;
            }
            match self.block(modem, &mut when, rms) {
                Ok(()) => failed = 0,
                Err(why) => {
                    failed += 1;
                    let _ = write!(Usb, "scan: link block lost: {why}\r\n");
                }
            }
        }
        self.ask(modem, &mut when, rms, &link::message(link::BYE, 0, &[]), link::BYE)?;
        let _ = write!(Usb, "scan: link detached after {} ms\r\n", (clock() - began) / link::MS);
        if failed == 10 { Err("the test did not start") } else { Ok(()) }
    }

    /// Bursts one way, then the other.
    #[inline(never)]
    fn block(&mut self, modem: &mut Modem, when: &mut u64, rms: i32) -> Result<(), &'static str> {
        let mut drift = 0;
        if let Some((at, found)) = self.sync(*when, 0.0) {
            *when = at;
            drift = found.offset_hz as i32;
            let off = nearest(found.offset_hz / 1_000.0);
            if drift.abs() > 600 {
                // The crystals get warm and change; the clock with them.
                self.khz += off;
                self.tune_link(self.khz, self.gain);
                self.rate -= off as f32 * 1e3 / (self.settings.mhz as f32 * 1e6);
            }
        }
        let start = *when - PRIMARY;
        modem.send(&link::message(link::START, 0, &[]), rms, air::banks());
        let n = (clock() + 3_200 - start - TALK).div_ceil(PERIOD);
        if !air::play(self.ahead(start, n * PERIOD + TALK), link::TX_BURST) {
            return Err("late");
        }
        let from = (n + 2) * PERIOD;
        let first = self.ahead(start, from);
        let down = bursts::test(&mut self.receiver, modem, first);
        // Whether the cell has heard us shows in the first bursts.
        if down.right == 0 {
            return Err("no bursts");
        }
        let from = from + BURSTS * SLOT + 2 * PERIOD;
        let (mut late, mut make) = (0, 0);
        for i in 0..BURSTS {
            let t = clock();
            modem.send(&link::test(i as u16), rms, air::banks());
            make = make.max((clock() - t) as u32 / 16);
            late += !air::play(self.ahead(start, from + i * SLOT), link::TX_BURST) as u32;
        }
        let from = from + BURSTS * SLOT + 2 * PERIOD;
        tell("down", &down);
        self.gain = link::follow(self.gain, down.level);
        self.receiver.gain(Some(self.gain));
        let mut m = [0; ROOM];
        for i in 0..link::REPORTS {
            let at = self.ahead(start, from + 2 * i * SLOT);
            let got = bursts::read(&mut self.receiver, modem, at, &mut m);
            if got.is_some_and(|g| g.0) && link::kind(&m).is_some_and(|k| k.0 == link::REPORT) {
                let v = |n: usize| u32::from_le_bytes([m[n], m[n + 1], m[n + 2], m[n + 3]]);
                tell("up", &Count { right: v(8), wrong: v(12), micros: v(20), noise: v(28) as f32 / 10.0, level: 0.0, shift: 0 });
                let up = v(32) as f32 / -10.0;
                let _ = write!(Usb, "scan: link received: phone {:.1} dBFS, cell {up:.1} dBFS, now gain {}, {drift} Hz off, tuned by {} kHz, {} ticks late\r\n", down.level_db(), self.gain, self.khz, down.shift);
                let _ = write!(
                    Usb,
                    "scan: link making a burst: phone {make} us, cell {} us; not sent in time: {late} and {}\r\n",
                    v(16),
                    v(24)
                );
                // Until it has said so often enough and listens again.
                let quiet = self.ahead(start, from + 2 * link::REPORTS * SLOT);
                while clock() < quiet {}
                return Ok(());
            }
        }
        Err("no report")
    }
}

#[inline(never)]
fn tell(way: &str, c: &Count) {
    let bits = c.right as u64 * (ROOM as u64 - 8) * 8;
    let _ = write!(
        Usb,
        "scan: link {way}: {} of {BURSTS} bursts right, {} kbit/s, SNR {:.1} dB, {} us to read one\r\n",
        c.right,
        bits * link::MS / (BURSTS * SLOT),
        decibels(c.noise),
        c.micros
    );
}
