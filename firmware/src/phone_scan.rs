//! Looks for cells and lists them, for all chips that have a `radio` and a
//! `usb` module.

use core::fmt::Write;

use nrwave::crypto::milenage;
use nrwave::phy::cells::{BEFORE, Finder, Found, Hit, Kind, LOOK, LOOK_STEP, Mib, WANTED, decibels};
use nrwave::phy::sib1::{self, Network, Networks, Sib1, Step};

use crate::radio::{Receiver, clock};
use crate::usb::Usb;

#[path = "caller.rs"]
mod caller;
use crate::dect_field;
#[path = "dect_phone.rs"]
mod dect_phone;
#[path = "sweep.rs"]
mod sweep;
#[path = "bluetooth.rs"]
mod bluetooth;

/// A band: first and last frequency at which cells send, number of the first
/// LTE channel, all in 100 kHz, and its own number.
pub type Band = (u32, u32, u32, u8);
/// How far from its tuning the radio is trusted, and from one tuning to the
/// next, in 100 kHz.
const REACH: i32 = 60;
const HOP: u32 = 120;
/// The gain step. Fixed, so that levels can be compared.
const GAIN: u8 = 78;
/// The receiver's filter: some 16 MHz, against signals 16 MHz away.
const FILTER: u8 = 48;
/// Seconds until the list is written, and error of the crystal.
const SECONDS: u32 = number(option_env!("NEWMODEM_SCAN_SECONDS"), 300) as u32;
const XTAL_PPB: i32 = number(option_env!("NEWMODEM_XTAL_PPB"), 0);
/// Whether to look for NR as well, until told otherwise: `5g on`, `5g off`.
const NR: bool = number(option_env!("NEWMODEM_SCAN_NR"), 1) != 0;
const TICKS: u64 = 16_000_000;

const fn number(text: Option<&str>, default: i32) -> i32 {
    let Some(text) = text else { return default };
    let (bytes, mut i, mut value) = (text.as_bytes(), 0, 0);
    let negative = !bytes.is_empty() && bytes[0] == b'-';
    if negative {
        i = 1;
    }
    assert!(i < bytes.len(), "not a number");
    while i < bytes.len() {
        assert!(bytes[i].is_ascii_digit(), "not a number");
        value = value * 10 + (bytes[i] - b'0') as i32;
        i += 1;
    }
    if negative { -value } else { value }
}

/// A line of the list.
#[derive(Clone, Copy)]
struct Entry {
    kind: Kind,
    /// Middle of the cell, or of an NR cell's primary signal, in 100 kHz.
    at: u32,
    band: u8,
    channel: u32,
    heard: u32,
    last: u64,
    /// When it was last listened to on its own.
    visited: u64,
    /// The best quality, and what was found then.
    quality: f32,
    found: Found,
    mib: Option<(Mib, u64)>,
    /// Whose cell it is, and how often that was tried to read.
    networks: Option<Networks>,
    tries: u32,
    /// Where the radio has to be tuned to for it, in 100 kHz from the middle.
    aside: i32,
    /// Sum of the frequency errors.
    offset_hz: f32,
}

/// When a signal that came at `when` comes next, with `lead` ticks to go
/// before it and time to set up. A slow crystal counts less in the same time.
fn again(when: u64, kind: Kind, lead: u64) -> u64 {
    let period = kind.period();
    let times = (clock() + 1_600 + lead).saturating_sub(when).div_ceil(period);
    let ticks = times * period;
    let next = when + ticks.saturating_add_signed(ticks as i64 / 1_000 * XTAL_PPB as i64 / 1_000_000);
    if next < clock() + 1_000 + lead { next + period } else { next }
}

struct Scan {
    bands: &'static [Band],
    finder: &'static mut Finder,
    sib: &'static mut Sib1,
    receiver: Receiver,
    entries: [Option<Entry>; 32],
    looks: u32,
    /// Band and tuning of the next quick look.
    quick: (usize, u32),
    /// Band and tuning at which the search for NR goes on. Kept from one list
    /// to the next: there is not time for all of them in one.
    nr: (usize, u32),
    /// Whether to look for it.
    with_nr: bool,
    /// What came of an order so far, and its length.
    order: ([u8; 96], usize),
    /// The SIM card in software, and the last sequence number it took.
    sim: Option<SoftSim>,
    /// To compare with a sender of known power, before the next list.
    compare: bool,
    /// Or with [`Self::link`], and what for.
    /// `true` to send the cell home.
    link: Option<bool>,
    /// Or to count strong signals, those above this many dB below full scale.
    geiger: Option<u32>,
    /// Or to listen to DECT phones, at these steps of the gain in turn.
    dect: Option<[u8; 3]>,
    /// Or to be the phone of `dect_link.rs`, for so many seconds.
    dect_call: Option<u32>,
    /// Or to try how far the radio can be tuned.
    sweeps: Option<(u32, u32, usize, Option<bool>)>,
    /// Or to listen to a Bluetooth connection.
    blue: Option<bluetooth::Order>,
    /// Or to call a Bluetooth device of our own.
    ring: Option<bluetooth::Call>,
    settings: crate::link::Settings,
    /// The receiver's for the link, as it is now.
    gain: u8,
    /// How far the radio is tuned off for the cell's crystal and ours.
    khz: i32,
    /// How much longer a second of the cell is on our clock.
    rate: f32,
    /// Primary signals that did not turn out to be a cell.
    unclear: u32,
    /// The network to look for, from a SIM card.
    home: Option<Network>,
}

/// Looks for cells in `bands` and writes a list of them, over and over. Tells
/// which of them a phone with a SIM card of the network `home` would choose.
pub fn run(
    bands: &'static [Band],
    finder: &'static mut Finder,
    sib: &'static mut Sib1,
    receiver: Receiver,
    home: Option<Network>,
) -> ! {
    let first = (0, bands[0].0 + REACH as u32);
    let mut scan = Scan {
        bands,
        finder,
        sib,
        receiver,
        entries: [None; 32],
        looks: 0,
        quick: first,
        nr: first,
        with_nr: NR,
        order: ([0; 96], 0),
        sim: core::str::from_utf8(&crate::link::Settings::new().sim).ok().and_then(SoftSim::read),
        compare: false,
        link: None,
        geiger: None,
        dect: None,
        dect_call: None,
        sweeps: None,
        blue: None,
        ring: None,
        settings: crate::link::Settings::new(),
        gain: GAIN,
        khz: 0,
        rate: 0.0,
        unclear: 0,
        home,
    };
    // Lists of NR and of LTE take turns, each with all of the time. NR first,
    // so that it is not left out where the board often starts anew.
    let mut kind = Kind::Lte;
    loop {
        kind = if scan.with_nr && kind == Kind::Lte { Kind::Nr } else { Kind::Lte };
        let start = clock();
        let _ = write!(Usb, "\r\nscan: receive only, {SECONDS} s, crystal {XTAL_PPB} ppb, 5g {}\r\n", on(scan.with_nr));
        if core::mem::take(&mut scan.compare) {
            scan.compare();
        }
        while let Some(quit) = scan.link.take() {
            scan.link(quit);
        }
        if let Some(below) = scan.geiger.take() {
            scan.geiger(below);
        }
        if let Some(order) = scan.ring.take() {
            match order.join {
                Some(spoil) if order.link => scan.lead(order, spoil),
                Some(spoil) => scan.join(order, spoil),
                None => scan.call(order),
            }
        }
        if let Some(order) = scan.blue.take() {
            scan.bluetooth(order);
        }
        if let Some((first, last, step, divide)) = scan.sweeps.take() {
            scan.sweep(first, last, step, divide);
        }
        if let Some(seconds) = scan.dect_call.take() {
            scan.dect_call(seconds);
        }
        if let Some(steps) = scan.dect.take() {
            scan.dect(steps);
        }
        scan.levels();
        scan.entries = [None; 32];
        (scan.looks, scan.unclear) = (0, 0);
        let end = start + SECONDS as u64 * TICKS;
        let (mut round, mut tunings) = (0, 0);
        'all: loop {
            let mut place = if kind == Kind::Nr { scan.nr } else { first };
            loop {
                let (band, middle) = place;
                if !scan.look_around(kind, bands[band], middle, false, end) {
                    break 'all;
                }
                place = scan.after(place);
                tunings += 1;
                if kind == Kind::Nr {
                    scan.nr = place;
                } else {
                    // Where most cells are, over and over: fading has them
                    // come and go.
                    for _ in 0..4 {
                        let (band, middle) = scan.quick;
                        if !scan.look_around(Kind::Lte, bands[band], middle, true, end) {
                            break 'all;
                        }
                        scan.quick = scan.after(scan.quick);
                    }
                }
                // Those that are known, once more.
                scan.revisit();
                scan.networks(end);
                if place == first {
                    break;
                }
            }
            let n = scan.entries.iter().flatten().count();
            let s = (clock() - start) / TICKS;
            let _ = write!(Usb, "scan: {s} s, round {round}, {kind:?} done, {n} cells\r\n");
            round += 1;
        }
        let _ = write!(Usb, "scan: {kind:?} only, {tunings} tunings looked at\r\n");
        scan.list(start);
    }
}

impl Scan {
    /// Tells how much comes in: around three channels of 2.4 GHz Wi-Fi, to see
    /// that the receiver works, at a quiet place, and in all bands.
    #[inline(never)]
    fn levels(&mut self) {
        for (name, at) in [("Wi-Fi", 24_120), ("Wi-Fi", 24_370), ("Wi-Fi", 24_620), ("quiet", 28_200)] {
            self.level(name, at);
        }
        for band in self.bands {
            let mut middle = band.0 + REACH as u32;
            while middle < band.1 + REACH as u32 {
                let name = match band.3 {
                    1 => "band 1",
                    3 => "band 3",
                    7 => "band 7",
                    _ => "band",
                };
                self.level(name, middle);
                middle += HOP;
            }
        }
    }

    /// At several steps of the gain: how strong the short packets of our own
    /// sender come in on Wi-Fi channel 11 (28 bytes at 6 Mbit/s last 64 us), and
    /// how strong an LTE channel does, which links the steps to each other.
    #[inline(never)]
    fn compare(&mut self) {
        let half = |w: u32, up: u32| (w << up) as i32 >> 22;
        for step in [GAIN, 68, 58, 48, 38, 28] {
            self.tune(24_620);
            self.receiver.gain(Some(step));
            let (mut found, mut count, mut clipped) = ([0f32; 128], 0, 0);
            for _ in 0..1_500 {
                let Ok((_, words)) = self.receiver.record(clock() + 1_600, LOOK) else { continue };
                // Power of every microsecond.
                let mut us = [0u32; LOOK / 16];
                for (p, part) in us.iter_mut().zip(words.chunks_exact(16)) {
                    *p = part.iter().map(|&w| (half(w, 22).pow(2) + half(w, 12).pow(2)) as u32).sum::<u32>() / 16;
                }
                let Some((top, &most)) = us.iter().enumerate().max_by_key(|x| x.1) else { continue };
                let strong = |i: &usize| us[*i] > most / 6;
                let from = (0..top).rev().take_while(strong).last().unwrap_or(top);
                let to = (top..us.len()).take_while(strong).last().unwrap_or(top) + 1;
                if from == 0 || to == us.len() || !(60..=68).contains(&(to - from)) || count == found.len() {
                    continue;
                }
                let inner = &us[from + 2..to - 2];
                found[count] = inner.iter().sum::<u32>() as f32 / inner.len() as f32 / (512.0 * 512.0);
                count += 1;
                let edge = |w: &u32| half(*w, 22).abs() > 508 || half(*w, 12).abs() > 508;
                clipped += words[from * 16..to * 16].iter().any(edge) as u32;
            }
            let found = &mut found[..count];
            found.sort_unstable_by(f32::total_cmp);
            let part = |n: usize| found.get(count * n / 10).map_or(-99.0, |&p| decibels(p));
            let _ = write!(
                Usb,
                "scan: cal gain {step}: {count} packets of 64 us, {:.1} dBFS (10 to 90 %: {:.1} to {:.1}), {clipped} clipped\r\n",
                part(5),
                part(1),
                part(9)
            );
            self.tune(26_500);
            self.receiver.gain(Some(step));
            let mut sum = 0.0;
            for _ in 0..200 {
                let Ok((_, words)) = self.receiver.record(clock() + 1_600, LOOK) else { continue };
                let n = words.len() as f32;
                let (mut i, mut q, mut p) = (0i32, 0i32, 0u64);
                for &w in words {
                    let (a, b) = (half(w, 22), half(w, 12));
                    (i, q, p) = (i + a, q + b, p + (a * a + b * b) as u64);
                }
                let (i, q) = (i as f32 / n, q as f32 / n);
                sum += (p as f32 / n - i * i - q * q) / (512.0 * 512.0) / 200.0;
            }
            let _ = write!(Usb, "scan: cal gain {step}: LTE 2650 MHz {:.1} dBFS\r\n", decibels(sum));
        }
    }

    /// Like a Geiger counter, for radio signals: goes round the 2.4 GHz band that
    /// the chip is specified for, and counts signals stronger than `below` dB
    /// below full scale. A line for every [`STAY`], with the strongest one; until
    /// a line comes from the computer. Only receives.
    #[inline(never)]
    fn geiger(&mut self, below: u32) {
        /// 16 MHz each, on Wi-Fi channels 1, 6 and 11 and halfway: 2404 to 2482 MHz.
        const PLACES: [u32; 6] = [24_120, 24_245, 24_370, 24_495, 24_620, 24_745];
        /// Low, so that strong signals fit.
        const STEP: u8 = 28;
        const STAY: u64 = TICKS / 5;
        /// Samples of one recording, 1 ms, and of one value of the power, 1 us.
        const COUNT: usize = 16_000;
        const PART: usize = 16;
        /// Microseconds that a signal may drop out for.
        const GAP: usize = 3;
        /// The least that a signal lasts. The converter gives some ten samples of
        /// full scale by itself, about ten times a minute; no packet in this band
        /// is as short.
        const LEAST: usize = 8;
        const FULL: f32 = (512 * 512 * PART) as f32;
        let half = |w: u32, up: u32| (w << up) as i32 >> 22;
        // A tenth of a decibel is not needed: 10^(-1/10) for each.
        let limit = ((0..below.min(60)).fold(1.0f32, |p, _| p * 0.794_328_2) * FULL) as u32;
        let _ = write!(Usb, "\r\ngeiger: receive only, 2404 to 2482 MHz, gain {STEP}, above -{below} dBFS\r\n");
        loop {
            for at in PLACES {
                self.tune(at);
                self.receiver.gain(Some(STEP));
                let (mut heard, mut count, mut busy) = (0, 0, 0);
                // The strongest: mean power, length, turn from sample to sample, clipped.
                let mut best = (0u32, 0usize, (0i64, 0i64), false);
                let mut floor = u32::MAX;
                // The converter's own constant part, from the recording before.
                let mut own: Option<(i32, i32)> = None;
                let end = clock() + STAY;
                while clock() < end {
                    while let Some(byte) = Usb.poll() {
                        if byte == b'\n' {
                            let _ = write!(Usb, "\r\ngeiger: end\r\n");
                            return;
                        }
                    }
                    let Ok((_, words)) = self.receiver.record(clock() + 160, COUNT) else { continue };
                    let sum = words.iter().fold((0, 0), |s, &w| (s.0 + half(w, 22), s.1 + half(w, 12)));
                    let mean = (sum.0 / COUNT as i32, sum.1 / COUNT as i32);
                    let Some((i0, q0)) = own.replace(mean) else { continue };
                    let mut power = [0u32; COUNT / PART];
                    for (p, part) in power.iter_mut().zip(words.chunks_exact(PART)) {
                        *p = part.iter().map(|&w| ((half(w, 22) - i0).pow(2) + (half(w, 12) - q0).pow(2)) as u32).sum();
                    }
                    heard += power.len();
                    for ten in power.chunks_exact(10) {
                        floor = floor.min(ten.iter().sum::<u32>() / 10);
                    }
                    let mut us = 0;
                    while us < power.len() {
                        if power[us] < limit {
                            us += 1;
                            continue;
                        }
                        let (from, mut to) = (us, us + 1);
                        // Goes on until it is 6 dB weaker, or one at the limit counts as many.
                        while us < power.len() && us < to + GAP {
                            if power[us] >= limit / 4 {
                                to = us + 1;
                            }
                            us += 1;
                        }
                        let long = to - from;
                        if long < LEAST {
                            continue;
                        }
                        count += 1;
                        busy += long;
                        let mean = power[from..to].iter().sum::<u32>() / long as u32;
                        if mean <= best.0 {
                            continue;
                        }
                        let signal = &words[from * PART..to * PART];
                        let mut turn = (0i64, 0i64);
                        for two in signal.windows(2) {
                            let (a, b) = (half(two[0], 22) - i0, half(two[0], 12) - q0);
                            let (c, d) = (half(two[1], 22) - i0, half(two[1], 12) - q0);
                            turn.0 += (a * c + b * d) as i64;
                            // The imaginary part of a sample is the lower one.
                            turn.1 += (b * c - a * d) as i64;
                        }
                        let edge = |w: &u32| half(*w, 22).abs() > 508 || half(*w, 12).abs() > 508;
                        best = (mean, long, turn, signal.iter().any(edge));
                    }
                }
                let (mean, long, turn, clipped) = best;
                let _ = write!(
                    Usb,
                    "geiger: {at} heard={heard} n={count} busy={busy} floor={:.1} top={:.1} us={long} re={} im={} clip={}\r\n",
                    decibels(floor as f32 / FULL),
                    decibels(mean as f32 / FULL),
                    turn.0 / 256,
                    turn.1 / 256,
                    clipped as u8
                );
            }
        }
    }

    /// Listens to DECT cordless phones, 1880 to 1900 MHz: all ten carriers fit
    /// into one tuning. Finds bursts, and tells once a second on which carrier
    /// and at which place in the frame of 10 ms they came, how long and how
    /// strong they were; until a line comes from the computer. Only receives,
    /// and looks at the power and the frequency only, not at what is sent.
    #[inline(never)]
    fn dect(&mut self, steps: [u8; 3]) {
        /// The middle, in 100 kHz, and carrier 0 with the way to the next, in kHz.
        const MIDDLE: u32 = 18_896;
        const FIRST: i32 = 1_897_344;
        const NEXT: i32 = 1_728;
        /// 10 ms, and from one recording to the next: goes through the frame in
        /// steps of 0.25 ms, so that packets of up to 0.7 ms fit in somewhere.
        const FRAME: u64 = TICKS / 100;
        const HOP: u64 = TICKS / 4_000 * 19;
        const COUNT: usize = 16_000;
        const PART: usize = 16;
        const GAP: usize = 3;
        /// The shortest packet lasts 83 us, one of speech 368 or more.
        const LEAST: usize = 60;
        const FULL: f32 = (512 * 512 * PART) as f32;
        #[derive(Clone, Copy)]
        struct Bearer {
            carrier: i32,
            /// Start in the frame, in us.
            at: u32,
            long: u32,
            count: u32,
            power: u32,
            /// Sum of the distances from the carrier, in kHz.
            off: i32,
            clipped: bool,
        }
        let half = |w: u32, up: u32| (w << up) as i32 >> 22;
        let _ = write!(Usb, "\r\ndect: receive only, 1880 to 1900 MHz, gain {steps:?}\r\n");
        self.tune(MIDDLE);
        let mut step = steps[0];
        self.receiver.gain(Some(step));
        self.receiver.filter(FILTER);
        let zero = clock();
        let mut at = zero;
        // `decode 10` reads control fields for 10 s; any other line ends this.
        let (mut line, mut typed) = ([0u8; 16], 0);
        'second: loop {
            // One after the other, a second each, to compare weak and strong ones.
            if steps[0] != steps[1] {
                step = steps[(steps.iter().position(|&s| s == step).unwrap_or(0) + 1) % 3];
                self.receiver.gain(Some(step));
                let ready = clock() + TICKS / 200;
                while clock() < ready {}
            }
            let mut bearers = [None::<Bearer>; 24];
            let (mut windows, mut bursts, mut other, mut floor) = (0u32, 0u32, 0u32, u32::MAX);
            let end = clock() + TICKS;
            while clock() < end {
                while let Some(byte) = Usb.poll() {
                    if byte != b'\n' {
                        if let Some(place) = line.get_mut(typed) {
                            *place = byte;
                            typed += 1;
                        }
                        continue;
                    }
                    let order = core::mem::take(&mut typed);
                    let Some(digits) = line[..order].strip_prefix(b"decode ") else {
                        let _ = write!(Usb, "\r\ndect: end\r\n");
                        return;
                    };
                    let digits = digits.iter().take(3).filter(|c| c.is_ascii_digit());
                    self.decode(step, digits.fold(0, |n, c| n * 10 + (c - b'0') as u32).clamp(1, 300));
                    at = clock();
                    continue 'second;
                }
                while at < clock() + 1_600 {
                    at += HOP;
                }
                let Ok((started, words)) = self.receiver.record(at, COUNT) else { continue };
                windows += 1;
                let sum = words.iter().fold((0, 0), |s, &w| (s.0 + half(w, 22), s.1 + half(w, 12)));
                let (i0, q0) = (sum.0 / COUNT as i32, sum.1 / COUNT as i32);
                let mut power = [0u32; COUNT / PART];
                for (p, part) in power.iter_mut().zip(words.chunks_exact(PART)) {
                    *p = part.iter().map(|&w| ((half(w, 22) - i0).pow(2) + (half(w, 12) - q0).pow(2)) as u32).sum();
                }
                let quiet = power.chunks_exact(10).map(|ten| ten.iter().sum::<u32>() / 10).min().unwrap_or(0);
                floor = floor.min(quiet);
                // 9 dB above the quietest 10 us; at least two steps of the converter.
                let limit = quiet.saturating_mul(8).max(PART as u32 * 8);
                let mut us = 0;
                while us < power.len() {
                    if power[us] < limit {
                        us += 1;
                        continue;
                    }
                    let (from, mut to) = (us, us + 1);
                    while us < power.len() && us < to + GAP {
                        if power[us] >= limit / 2 {
                            to = us + 1;
                        }
                        us += 1;
                    }
                    // Cut off by the recording: comes again at another place.
                    if from == 0 || to == power.len() || to - from < LEAST {
                        continue;
                    }
                    bursts += 1;
                    let signal = &words[from * PART..to * PART];
                    let mut turn = (0i64, 0i64);
                    for two in signal.windows(2) {
                        let (a, b) = (half(two[0], 22) - i0, half(two[0], 12) - q0);
                        let (c, d) = (half(two[1], 22) - i0, half(two[1], 12) - q0);
                        turn.0 += (a * c + b * d) as i64;
                        // The imaginary part of a sample is the lower one.
                            turn.1 += (b * c - a * d) as i64;
                    }
                    let khz = MIDDLE as i32 * 100
                        + (nrwave::phy::math::angle(turn.0, turn.1) as i64 * 16_000 >> 32) as i32;
                    let carrier = (FIRST - khz + NEXT / 2).div_euclid(NEXT);
                    let off = khz - (FIRST - carrier * NEXT);
                    if !(0..10).contains(&carrier) || off.abs() > 300 {
                        other += 1;
                        continue;
                    }
                    let phase = ((started - zero) % FRAME) as u32 / 16;
                    let phase = (phase + from as u32) % 10_000;
                    let long = (to - from) as u32;
                    let mean = (power[from..to].iter().map(|&p| p as u64).sum::<u64>() / long as u64) as u32;
                    let edge = |w: &u32| half(*w, 22).abs() > 508 || half(*w, 12).abs() > 508;
                    let clipped = signal.iter().any(edge);
                    let same = |b: &Bearer| {
                        let apart = b.at.abs_diff(phase);
                        b.carrier == carrier && apart.min(10_000 - apart) < 40 && b.long.abs_diff(long) < 40
                    };
                    if let Some(b) = bearers.iter_mut().flatten().find(|b| same(b)) {
                        b.count += 1;
                        b.power = b.power.max(mean);
                        b.off += off;
                        b.clipped |= clipped;
                    } else if let Some(free) = bearers.iter_mut().find(|b| b.is_none()) {
                        *free = Some(Bearer { carrier, at: phase, long, count: 1, power: mean, off, clipped });
                    }
                }
            }
            for b in bearers.iter().flatten() {
                let _ = write!(
                    Usb,
                    "dect: c={} at={} us={} n={} top={:.1} off={} clip={}\r\n",
                    b.carrier,
                    b.at,
                    b.long,
                    b.count,
                    decibels(b.power as f32 / FULL),
                    b.off / b.count as i32,
                    b.clipped as u8
                );
            }
            let _ = write!(
                Usb,
                "dect: second gain={step} windows={windows} bursts={bursts} other={other} floor={:.1}\r\n",
                decibels(floor as f32 / FULL)
            );
        }
    }

    /// Follows DECT packets for some `seconds` and reads their control fields,
    /// not what they carry. Lists every message once, with how often it came,
    /// and how many packets of each sender were lost.
    #[inline(never)]
    fn decode(&mut self, step: u8, seconds: u32) {
        use dect_field::{Field, LEAD, SAMPLES, read};
        const MIDDLE: u32 = 18_896;
        const FRAME: u64 = TICKS / 100;
        const COUNT: usize = 16_000;
        const PART: usize = 16;
        /// The search goes round the frame in 13 places, 7 of them at a time.
        const PLACES: u64 = 13;
        /// Frames after which a silent sender is given up.
        const PATIENCE: u32 = 50;
        #[derive(Clone, Copy)]
        struct Track {
            carrier: i32,
            base: bool,
            next: u64,
            first: u32,
            last: u32,
            heard: u32,
            lost: u32,
            /// Not listened to, for lack of time.
            skipped: u32,
            silent: u32,
            live: bool,
        }
        #[derive(Clone, Copy)]
        struct Message {
            track: u8,
            bits: u64,
            first: u32,
            count: u32,
        }
        let half = |w: u32, up: u32| (w << up) as i32 >> 22;
        let khz = |carrier: i32| 1_897_344 - carrier * 1_728 - MIDDLE as i32 * 100;
        let _ = write!(Usb, "\r\ndecode: control fields only, {seconds} s\r\n");
        self.tune(MIDDLE);
        self.receiver.gain(Some(step));
        self.receiver.filter(FILTER);
        let mut tracks = [None::<Track>; 12];
        let mut messages = [None::<Message>; 160];
        let (mut full, mut searches, mut place) = (0u32, 0u32, 0u64);
        let zero = clock();
        let end = zero + seconds as u64 * TICKS;
        let ms = |at: u64| (at.saturating_sub(zero) / (TICKS / 1_000)) as u32;
        let mut searched = zero;
        // Ticks: how often, all together, the longest. For a recording for one
        // packet, reading it, a recording for the search, and looking through it.
        let mut times = [(0u32, 0u64, 0u64); 4];
        let mut took = |what: usize, from: u64| {
            let t = clock() - from;
            times[what] = (times[what].0 + 1, times[what].1 + t, times[what].2.max(t));
        };
        let mut note = |track: usize, field: &Field, at: u64| {
            let same = |m: &&mut Message| m.track == track as u8 && m.bits == field.bits;
            if let Some(m) = messages.iter_mut().flatten().find(same) {
                m.count += 1;
            } else if let Some(free) = messages.iter_mut().find(|m| m.is_none()) {
                *free = Some(Message { track: track as u8, bits: field.bits, first: ms(at), count: 1 });
            } else {
                full += 1;
            }
        };
        while clock() < end {
            // Those whose time has passed.
            let now = clock() + 1_600;
            let mut soon: Option<usize> = None;
            for i in 0..tracks.len() {
                let Some(t) = tracks[i].as_mut().filter(|t| t.live) else { continue };
                while t.next < now + LEAD as u64 {
                    t.next += FRAME;
                    t.skipped += 1;
                }
                let next = t.next;
                if soon.is_none_or(|s| tracks[s].is_some_and(|s| next < s.next)) {
                    soon = Some(i);
                }
            }
            let talk = tracks.iter().flatten().any(|t| t.live && !t.base);
            // With a phone on the air it comes first; without, look for one.
            let search = soon.is_none() || !talk || clock() - searched > TICKS / 5;
            if !search {
                let i = soon.unwrap_or(0);
                let Some(t) = tracks[i].as_mut() else { continue };
                let Ok((started, words)) = self.receiver.record(t.next - LEAD as u64, SAMPLES) else { continue };
                took(0, started);
                let from = clock();
                let field = read(words, khz(t.carrier), LEAD, 24);
                took(1, from);
                match field {
                    Some(f) if f.base == t.base => {
                        let at = started + f.start as u64;
                        (t.heard, t.silent, t.last, t.next) = (t.heard + 1, 0, ms(at), at + FRAME);
                        note(i, &f, at);
                    }
                    _ => {
                        (t.lost, t.silent, t.next) = (t.lost + 1, t.silent + 1, t.next + FRAME);
                        if t.silent > PATIENCE {
                            // It was gone since then.
                            (t.lost, t.live) = (t.lost - t.silent, false);
                        }
                    }
                }
                continue;
            }
            place = (place + 7) % PLACES;
            let mut at = zero + (now - zero) / FRAME * FRAME + place * FRAME / PLACES;
            if at < now {
                at += FRAME;
            }
            // Meanwhile the ones that are known.
            if let Some(i) = soon {
                if let Some(t) = tracks[i].as_mut().filter(|t| t.next + 12_000 < at) {
                    if let Ok((started, words)) = self.receiver.record(t.next - LEAD as u64, SAMPLES) {
                        took(0, started);
                let from = clock();
                let field = read(words, khz(t.carrier), LEAD, 24);
                took(1, from);
                match field {
                            Some(f) if f.base == t.base => {
                                let at = started + f.start as u64;
                                (t.heard, t.silent, t.last, t.next) = (t.heard + 1, 0, ms(at), at + FRAME);
                                note(i, &f, at);
                            }
                            _ => {
                                (t.lost, t.silent, t.next) = (t.lost + 1, t.silent + 1, t.next + FRAME);
                                if t.silent > PATIENCE {
                                    (t.lost, t.live) = (t.lost - t.silent, false);
                                }
                            }
                        }
                    }
                }
            }
            while at < clock() + 160 {
                at += FRAME;
            }
            let Ok((started, words)) = self.receiver.record(at, COUNT) else { continue };
            searched = clock();
            took(2, started);
            searches += 1;
            let sum = words.iter().fold((0, 0), |s, &w| (s.0 + half(w, 22), s.1 + half(w, 12)));
            let (i0, q0) = (sum.0 / COUNT as i32, sum.1 / COUNT as i32);
            let mut power = [0u32; COUNT / PART];
            for (p, part) in power.iter_mut().zip(words.chunks_exact(PART)) {
                *p = part.iter().map(|&w| ((half(w, 22) - i0).pow(2) + (half(w, 12) - q0).pow(2)) as u32).sum();
            }
            let quiet = power.chunks_exact(10).map(|ten| ten.iter().sum::<u32>() / 10).min().unwrap_or(0);
            let limit = quiet.saturating_mul(8).max(PART as u32 * 8);
            let mut us = 0;
            while us + 115 < power.len() {
                if power[us] < limit {
                    us += 1;
                    continue;
                }
                let from = us;
                let strong = power[from..from + 60].iter().filter(|&&p| p >= limit / 2).count();
                if from == 0 || strong < 55 {
                    // Under way already, or a short disturbance.
                    us += 1;
                    while from == 0 && us < power.len() && power[us] >= limit / 2 {
                        us += 1;
                    }
                    continue;
                }
                let mut turn = (0i64, 0i64);
                for two in words[from * PART..(from + 80) * PART].windows(2) {
                    let (a, b) = (half(two[0], 22) - i0, half(two[0], 12) - q0);
                    let (c, d) = (half(two[1], 22) - i0, half(two[1], 12) - q0);
                    turn.0 += (a * c + b * d) as i64;
                    // The imaginary part of a sample is the lower one.
                            turn.1 += (b * c - a * d) as i64;
                }
                let off = (nrwave::phy::math::angle(turn.0, turn.1) as i64 * 16_000 >> 32) as i32;
                let carrier = (khz(0) - off + 864).div_euclid(1_728);
                // Some stations send 16 bits, 14 us, more before the packet.
                let begin = (from * PART).saturating_sub(LEAD / 2);
                if let Some(f) = read(&words[begin..], khz(carrier), from * PART - begin + 120, 240).filter(|_| (0..10).contains(&carrier)) {
                    let at = started + (begin + f.start) as u64;
                    let near = |t: &Track| {
                        let apart = (at + FRAME).abs_diff(t.next) % FRAME;
                        t.live && t.carrier == carrier && t.base == f.base && apart.min(FRAME - apart) < 800
                    };
                    let known = tracks.iter().position(|t| t.as_ref().is_some_and(near));
                    let i = known.or_else(|| tracks.iter().position(|t| t.is_none()));
                    if let Some(i) = i {
                        let t = tracks[i].get_or_insert(Track {
                            carrier,
                            base: f.base,
                            next: at + FRAME,
                            first: ms(at),
                            last: 0,
                            heard: 0,
                            lost: 0,
                            skipped: 0,
                            silent: 0,
                            live: true,
                        });
                        (t.heard, t.silent, t.last, t.next) = (t.heard + 1, 0, ms(at), at + FRAME);
                        note(i, &f, at);
                    }
                }
                us = from + 90;
                while us < power.len() && power[us] >= limit / 2 {
                    us += 1;
                }
            }
            took(3, searched);
        }
        for (i, t) in tracks.iter().enumerate() {
            let Some(t) = t else { continue };
            let _ = write!(
                Usb,
                "decode: track={i} c={} base={} first={} last={} heard={} lost={} skipped={}\r\n",
                t.carrier, t.base as u8, t.first, t.last, t.heard, t.lost, t.skipped
            );
        }
        for m in messages.iter().flatten() {
            let _ = write!(Usb, "decode: msg={} first={} n={} bits={:012x}\r\n", m.track, m.first, m.count, m.bits);
        }
        for (name, (n, sum, most)) in ["record", "read", "record_search", "search"].iter().zip(times) {
            let mean = sum as f32 / n.max(1) as f32 / 16.0;
            let _ = write!(Usb, "decode: time={name} n={n} mean_us={mean:.1} max_us={:.1}\r\n", most as f32 / 16.0);
        }
        let _ = write!(Usb, "decode: done searches={searches} dropped={full}\r\n");
    }

    /// Mean and highest power of 40 recordings of 0.5 ms, 7 ms apart.
    fn level(&mut self, name: &str, at: u32) {
        self.tune(at);
        let (mut sum, mut most, mut count) = (0.0, 0.0f32, 0);
        let from = clock() + 1_600;
        for i in 0..40 {
            let Ok((_, words)) = self.receiver.record(from + i * 112_000, LOOK) else { continue };
            // Both halves of a sample are whole numbers of 10 bits.
            let half = |w: u32, up: u32| (w << up) as i32 >> 22;
            let (mut i, mut q, mut power) = (0i32, 0i32, 0u64);
            for &w in words {
                let (a, b) = (half(w, 22), half(w, 12));
                (i, q, power) = (i + a, q + b, power + (a * a + b * b) as u64);
            }
            let n = words.len() as f32;
            let (i, q) = (i as f32 / n, q as f32 / n);
            // Without the constant part, which is the converter's own.
            let power = (power as f32 / n - i * i - q * q) / (512.0 * 512.0);
            (sum, most, count) = (sum + power, most.max(power), count + 1);
        }
        let _ = write!(
            Usb,
            "level: {name} {}.{} MHz: mean {:.1} dBFS, highest {:.1}\r\n",
            at / 10,
            at % 10,
            decibels(sum / count.max(1) as f32),
            decibels(most)
        );
    }

    /// Takes orders, a line each: `5g on` and `5g off`; `cal` compares
    /// with a sender of known power; `geiger 28` counts signals above -28 dBFS;
    /// an empty one has the list written at once. Returns whether this list ends here.
    fn ordered(&mut self, kind: Kind) -> bool {
        while let Some(byte) = Usb.poll() {
            let (line, n) = &mut self.order;
            if byte != b'\r' && byte != b'\n' {
                if let Some(place) = line.get_mut(*n) {
                    *place = byte;
                    *n += 1;
                }
                continue;
            }
            let (line, n) = core::mem::replace(&mut self.order, ([0; 96], 0));
            match &line[..n] {
                b"" => return true,
                b"cal" => {
                    self.compare = true;
                    return true;
                }
                b"link" | b"quit" => {
                    self.link = Some(n == 4 && line[0] == b'q');
                    return true;
                }
                line if line.starts_with(b"geiger ") => {
                    let digits = line[7..].iter().take(2).filter(|c| c.is_ascii_digit());
                    self.geiger = Some(digits.fold(0, |n, c| n * 10 + (c - b'0') as u32));
                    return true;
                }
                // `btcall 45 70`, the word and the address, both hexadecimal.
                line if line.starts_with(b"btcall ") => {
                    let mut parts = core::str::from_utf8(&line[7..]).unwrap_or("").split(' ');
                    let mut number = || parts.next().and_then(|w| w.parse::<u32>().ok());
                    if let (Some(seconds @ 1..=300), Some(gain @ 20..=78)) = (number(), number()) {
                        let mut hex = || parts.next().and_then(|w| u64::from_str_radix(w, 16).ok());
                        if let (Some(word), Some(address)) = (hex(), hex()) {
                            let what = parts.next();
                            let (join, link) = (what.map(|w| w.ends_with("spoil")), what.is_some_and(|w| w.starts_with("link") || w.starts_with("hold")));
                            let hold = what.is_some_and(|w| w.starts_with("hold"));
                            self.ring = Some(bluetooth::Call { seconds, gain: gain as u8, word, address: address as u32, join, link, hold });
                            return true;
                        }
                    }
                }
                // `bt 100 48` and three words of 16 hexadecimal digits.
                line if line.starts_with(b"bt ") => {
                    let mut parts = core::str::from_utf8(&line[3..]).unwrap_or("").split(' ');
                    let mut number = || parts.next().and_then(|w| w.parse::<u32>().ok());
                    if let (Some(seconds @ 1..=300), Some(gain @ 20..=78)) = (number(), number()) {
                        let words = core::array::from_fn(|_| parts.next().and_then(|w| u64::from_str_radix(w, 16).ok()).unwrap_or(0));
                        if !words.contains(&0) {
                            self.blue = Some(bluetooth::Order { seconds, gain: gain as u8, words });
                            return true;
                        }
                    }
                }
                // `sweep 1500 3300 5`, and `whole` or `divided` behind it.
                line if line.starts_with(b"sweep ") => {
                    let mut words = core::str::from_utf8(&line[6..]).unwrap_or("").split(' ');
                    let mut number = || words.next().and_then(|w| w.parse::<u32>().ok());
                    if let (Some(first @ 1_000..), Some(last @ ..=4_000), Some(step @ 1..)) = (number(), number(), number()) {
                        let divide = match words.next() {
                            Some("whole") => Some(false),
                            Some("divided") => Some(true),
                            _ => None,
                        };
                        self.sweeps = Some((first, last, step as usize, divide));
                        return true;
                    }
                }
                line if line.starts_with(b"dectcall ") => {
                    let digits = line[9..].iter().take(3).filter(|c| c.is_ascii_digit());
                    self.dect_call = Some(digits.fold(0, |n, c| n * 10 + (c - b'0') as u32).clamp(1, 300));
                    return true;
                }
                line if line.starts_with(b"dect ") => {
                    // `dect 48`, or three steps: `dect 284868`.
                    let two = |i: usize| match line.get(5 + 2 * i..7 + 2 * i) {
                        Some(&[a @ b'0'..=b'9', b @ b'0'..=b'9']) => Some(((a - b'0') * 10 + b - b'0').clamp(20, GAIN)),
                        _ => None,
                    };
                    let first = two(0).unwrap_or(48);
                    self.dect = Some(match (two(1), two(2)) {
                        (Some(b), Some(c)) => [first, b, c],
                        _ => [first; 3],
                    });
                    return true;
                }
                line if line.starts_with(b"set ") => {
                    let line = &line[4..];
                    let right = self.settings.set(line);
                    if line.starts_with(b"sim=") && right {
                        self.sim = core::str::from_utf8(&self.settings.sim).ok().and_then(SoftSim::read);
                    }
                    let name = line.split(|&c| c == b'=').next().and_then(|n| core::str::from_utf8(n).ok());
                    let _ = write!(Usb, "\r\nscan: set {} {}\r\n", name.unwrap_or("?"), if right { "ok" } else { "refused" });
                    continue;
                }
                b"5g on" => self.with_nr = true,
                b"5g off" => self.with_nr = false,
                b"sim" => {
                    let _ = match &self.sim {
                        Some(s) => write!(Usb, "\r\nscan: sim {}\r\n", core::str::from_utf8(&s.identity).unwrap_or("?")),
                        None => write!(Usb, "\r\nscan: sim none\r\n"),
                    };
                    continue;
                }
                line if line.starts_with(b"auth ") => {
                    let answer = match (&mut self.sim, hex::<32>(&line[5..])) {
                        (Some(s), Some(challenge)) => s.answer(&challenge),
                        _ => Err("no card, or not 64 digits"),
                    };
                    let _ = match answer {
                        Ok(r) => write!(Usb, "\r\nscan: sim res {:016x}\r\n", u64::from_be_bytes(r)),
                        Err(why) => write!(Usb, "\r\nscan: sim refused: {why}\r\n"),
                    };
                    continue;
                }
                _ => {
                    let _ = write!(Usb, "\r\nscan: orders are 5g on, 5g off, cal, geiger DB, dect GAIN, or an empty line\r\n");
                    continue;
                }
            }
            let _ = write!(Usb, "\r\nscan: 5g {}\r\n", on(self.with_nr));
            if kind == Kind::Nr && !self.with_nr {
                return true;
            }
        }
        false
    }

    /// The tuning after this one, and after the last the first.
    fn after(&self, (band, middle): (usize, u32)) -> (usize, u32) {
        if middle + HOP < self.bands[band].1 + REACH as u32 {
            return (band, middle + HOP);
        }
        let next = (band + 1) % self.bands.len();
        (next, self.bands[next].0 + REACH as u32)
    }

    /// Looks at all channels around one tuning for a whole period of the
    /// signal, or `quick`ly at the usual ones only. Returns `false` once time is
    /// up or an order ends the list.
    fn look_around(&mut self, kind: Kind, band: Band, middle: u32, quick: bool, end: u64) -> bool {
        self.tune(middle);
        // Where an NR cell may have its block: at 1200 N + 50 M kHz, with an M
        // of 1, 3 or 5. The 50 kHz that this is off are looked at as well.
        let first = (band.0 as i32 - middle as i32).max(-REACH);
        let last = (band.1 as i32 - middle as i32).min(REACH);
        let from = clock();
        for phase in 0..kind.period().div_ceil(LOOK_STEP) {
            if clock() > end || self.ordered(kind) {
                return false;
            }
            // The next time that this part of the period comes round.
            let now = clock() + 1_600;
            let wish = from + phase * LOOK_STEP;
            let at = wish + now.saturating_sub(wish).div_ceil(kind.period()) * kind.period();
            let Ok((at, words)) = self.receiver.record(at, LOOK) else { continue };
            self.looks += 1;
            self.finder.load(words);
            // The best three that are better than their neighbours.
            let mut best = [(Hit { quality: 0.0, nid2: 0, at: 0 }, 0i32); 3];
            for step in first..=last {
                // Bands are shared out in steps of 5 MHz, in band 3 not quite.
                let apart = (middle as i32 + step + 1) % 25;
                if quick && !(apart == 1 || band.3 == 3 && apart <= 2) {
                    continue;
                }
                let hz = match kind {
                    Kind::Lte => step * 100_000,
                    Kind::Nr => {
                        let khz = (middle as i32 + step) * 100 + 50;
                        if !matches!(khz % 1_200, 50 | 150 | 250) {
                            continue;
                        }
                        khz * 1_000 - middle as i32 * 100_000
                    }
                };
                let hit = self.finder.primary(kind, hz as f32);
                if hit.quality < kind.threshold() {
                    continue;
                }
                if let Some(near) = best.iter_mut().find(|b| b.0.quality > 0.0 && (b.1 - hz).abs() < 1_000_000) {
                    if hit.quality > near.0.quality {
                        *near = (hit, hz);
                    }
                } else if let Some(worst) = best.iter_mut().min_by(|a, b| a.0.quality.total_cmp(&b.0.quality)) {
                    if hit.quality > worst.0.quality {
                        *worst = (hit, hz);
                    }
                }
            }
            for (hit, hz) in best.into_iter().filter(|b| b.0.quality > 0.0) {
                self.identify(kind, band, middle, hit, hz, at + hit.at as u64);
            }
        }
        true
    }

    /// Listens to one known cell for a moment: the one heard longest ago of
    /// those without a broadcast block, or else of all.
    fn revisit(&mut self) {
        let order = |e: &Entry| (e.mib.is_some() || e.kind == Kind::Nr, e.visited);
        let Some(e) = self.entries.iter_mut().flatten().min_by_key(|e| order(e)) else { return };
        e.visited = clock();
        let (kind, at, last, hz) = (e.kind, e.at, e.last, if e.kind == Kind::Nr { 50_000 } else { 0 });
        let Some(&band) = self.bands.iter().find(|b| b.3 == e.band) else { return };
        self.tune(at);
        let mut heard = 0;
        for _ in 0..40 {
            // Its signal in the middle of the recording, as far as is known.
            let next = again(last, kind, LOOK as u64 / 2);
            let Ok((start, words)) = self.receiver.record(next - LOOK as u64 / 2, LOOK) else { continue };
            self.finder.load(words);
            let hit = self.finder.primary(kind, hz as f32);
            if hit.quality > kind.threshold() {
                self.identify(kind, band, at, hit, hz, start + hit.at as u64);
                heard += 1;
                if heard == 4 {
                    break;
                }
            }
        }
    }

    /// Reads whose cell it is, of the one tried least of those that have shown
    /// their broadcast block.
    #[inline(never)]
    fn networks(&mut self, end: u64) {
        let open = |e: &Entry| e.kind == Kind::Lte && e.networks.is_none() && e.mib.is_some() && e.tries < 6;
        let Some(place) = (0..self.entries.len())
            .filter(|&i| self.entries[i].as_ref().is_some_and(open))
            .min_by_key(|&i| self.entries[i].map_or(0, |e| e.tries))
        else {
            return;
        };
        let Some(e) = &mut self.entries[place] else { return };
        e.tries += 1;
        let (at, pci, last, mut aside) = (e.at, e.found.pci, e.last, e.aside);
        let from = clock();
        let over = move || clock() > end || clock() - from > 12 * TICKS;
        // Its frame and the exact time, afresh.
        self.tune(at);
        let mut fresh = None;
        while fresh.is_none() && !over() {
            let next = again(last, Kind::Lte, BEFORE as u64);
            let Ok((start, words)) = self.receiver.record(next - BEFORE as u64, WANTED) else { continue };
            self.finder.load(words);
            let hit = self.finder.primary(Kind::Lte, 0.0);
            if hit.quality < Kind::Lte.threshold() / 2.0 {
                continue;
            }
            let Some(f) = self.finder.identify(words, hit.at, Kind::Lte, hit.nid2, 0.0) else { continue };
            if f.pci == pci {
                fresh = f.mib.map(|m| (m, start + hit.at as u64, f.offset_hz));
            }
        }
        let Some((mib, primary, offset_hz)) = fresh else { return };
        // The start of subframe 5 in the next even frame.
        let mut first = primary - sib1::TO_PRIMARY + if mib.frame % 2 == 1 { 240_000 } else { 80_000 };
        let mut frame = mib.frame + mib.frame % 2;
        self.sib.clear();
        let mut tuned = 0;
        while !over() {
            if tuned != aside {
                self.tune((at as i32 + aside) as u32);
                tuned = aside;
            }
            let next = again(first, Kind::Nr, sib1::BEFORE as u64);
            // The block comes as often as NR's primary signal.
            let times = (next - first + Kind::Nr.period() / 2) / Kind::Nr.period();
            let Ok((start, words)) = self.receiver.record(next - sib1::BEFORE as u64, sib1::WANTED) else { continue };
            (first, frame) = (start + sib1::BEFORE as u64, ((frame as u64 + 2 * times) % 1_024) as u16);
            let hz = offset_hz - tuned as f32 * 100_000.0;
            let step = self.sib.add(self.finder, words, hz, pci, &mib, frame);
            if step != Step::NoControl {
                first = first.saturating_add_signed(self.sib.late() as i64);
            }
            match step {
                Step::NoControl => (),
                Step::NoBlock(side) => aside = (aside + 40 * side as i32).clamp(-40, 40),
                Step::Read(networks) => {
                    if let Some(e) = &mut self.entries[place] {
                        e.networks = Some(networks);
                    }
                    let _ = write!(Usb, "scan: PCI {pci} belongs to");
                    write_networks(&networks);
                    let (station, cell) = networks.station();
                    let _ = write!(Usb, " eNB {station} cell {cell} TAC {} ({} ms)\r\n", networks.area, (clock() - from) / 16_000);
                    break;
                }
            }
        }
        if let Some(e) = &mut self.entries[place] {
            e.aside = aside;
        }
    }

    /// Records the cell again when its signals come, and notes what it is.
    fn identify(&mut self, kind: Kind, band: Band, middle: u32, hit: Hit, hz: i32, when: u64) {
        let (mut known, mut mib) = (None::<Found>, None);
        for _ in 0..6 {
            let next = again(when, kind, BEFORE as u64);
            let Ok((at, words)) = self.receiver.record(next - BEFORE as u64, WANTED) else { continue };
            // Where it is by now, as the crystal is only known so well.
            self.finder.load(words);
            let now = self.finder.primary(kind, hz as f32);
            if now.quality < kind.threshold() / 2.0 {
                continue;
            }
            let Some(found) = self.finder.identify(words, now.at, kind, now.nid2, hz as f32) else { continue };
            if known.is_some_and(|k| k.pci != found.pci) {
                continue;
            }
            mib = mib.or(found.mib.map(|m| (m, at + now.at as u64)));
            if known.is_none_or(|k| found.fit > k.fit) {
                known = Some(found);
            }
            if kind == Kind::Nr || mib.is_some() {
                break;
            }
        }
        let Some(found) = known else {
            self.unclear += 1;
            return;
        };
        let at = (middle as i32 + hz.div_euclid(100_000)) as u32;
        let channel = match kind {
            Kind::Lte => band.2 + at - band.0,
            Kind::Nr => ((middle as i32 * 100 + hz / 1_000) / 5) as u32,
        };
        let same = |e: &Entry| e.kind == kind && e.channel == channel && e.found.pci == found.pci;
        let new = Entry {
            kind,
            at,
            band: band.3,
            channel,
            heard: 0,
            last: when,
            visited: 0,
            quality: 0.0,
            found,
            mib: None,
            networks: None,
            tries: 0,
            aside: 0,
            offset_hz: 0.0,
        };
        let place = match self.entries.iter().position(|e| e.as_ref().is_some_and(same)) {
            Some(i) => i,
            None => {
                let Some(i) = self.entries.iter().position(|e| e.is_none()) else { return };
                let mhz = at as f32 / 10.0;
                let _ = write!(Usb, "scan: new {kind:?} cell, {mhz:.1} MHz, PCI {}\r\n", found.pci);
                self.entries[i] = Some(new);
                i
            }
        };
        if let Some(e) = &mut self.entries[place] {
            e.heard += 1;
            e.last = when;
            e.offset_hz += found.offset_hz;
            e.mib = mib.or(e.mib);
            if hit.quality > e.quality {
                (e.quality, e.found) = (hit.quality, found);
            }
        }
    }

    /// Tunes, with the crystal's error taken into account.
    fn tune(&mut self, at: u32) {
        let mhz = at / 10;
        let error = (at as i64 * 100 * -(XTAL_PPB as i64) + 500_000_000 * -(XTAL_PPB.signum() as i64)) / 1_000_000_000;
        self.receiver.tune(mhz, (at % 10 * 100) as i32 + error as i32, |_| ());
        self.receiver.gain(Some(GAIN));
        self.receiver.filter(FILTER);
    }

    /// Writes the list, the best first.
    #[inline(never)]
    fn list(&mut self, start: u64) {
        self.entries.sort_unstable_by(|a, b| {
            let level = |e: &Option<Entry>| e.map_or(f32::MIN, |e| e.found.power_db);
            level(b).total_cmp(&level(a))
        });
        // The converter shows strong cells once more 16 or 32 MHz away.
        let image = |e: &Entry| {
            self.entries.iter().flatten().any(|o| {
                let apart = o.at.abs_diff(e.at);
                o.kind == e.kind
                    && o.found.pci == e.found.pci
                    && o.quality > e.quality
                    && matches!(apart, 158..=162 | 318..=322)
            })
        };
        let now = clock();
        let cells = self.entries.iter().flatten().filter(|e| !image(e));
        let _ = write!(
            Usb,
            "\r\nair0      Scan completed after {} s: {} cells ({} looks, {} signals unclear)\r\n",
            (now - start) / TICKS,
            cells.clone().count(),
            self.looks,
            self.unclear
        );
        let (mut sum, mut count) = (0.0, 0);
        for (i, e) in cells.enumerate() {
            let offset = e.offset_hz / e.heard as f32;
            sum += offset / (e.at as f32 * 100_000.0) * 1e9;
            count += 1;
            let (name, arfcn) = if e.kind == Kind::Lte { ("LTE", "EARFCN") } else { ("5G NR", "NR-ARFCN") };
            let band = if e.kind == Kind::Lte { "B" } else { "n" };
            let _ = write!(Usb, "          Cell {:02} - {name}  PCI: {}\r\n", i + 1, e.found.pci);
            let mhz = e.at as f32 / 10.0 + if e.kind == Kind::Nr { 0.05 } else { 0.0 };
            let _ = write!(
                Usb,
                "                    Frequency:{mhz:.2} MHz ({arfcn} {}, Band {band}{})\r\n",
                e.channel, e.band
            );
            let snr = decibels(e.quality / (1.0 - e.quality.min(0.999)));
            let _ = write!(
                Usb,
                "                    Quality={:.0}/100  Signal level={:.0} dBFS (relative)  SNR={snr:.0} dB\r\n",
                e.quality * 100.0,
                e.found.power_db
            );
            if let Some(networks) = &e.networks {
                let _ = write!(Usb, "                    Operator:");
                write_networks(networks);
                let _ = write!(Usb, " (SIB1, CRC ok)\r\n");
                let (station, cell) = networks.station();
                let _ = write!(
                    Usb,
                    "                    Station: eNB={station} cell={cell} TAC={} ECI={}\r\n",
                    networks.area, networks.cell
                );
            } else if e.kind == Kind::Lte {
                let _ = write!(Usb, "                    Operator: not decoded\r\n");
            }
            if let Some((m, _)) = e.mib {
                let mhz = [1.4, 3.0, 5.0, 10.0, 15.0, 20.0]
                    [[6, 15, 25, 50, 75, 100].iter().position(|&b| b == m.blocks).unwrap_or(0)];
                let _ = write!(
                    Usb,
                    "                    Broadcast (MIB, CRC ok): Bandwidth={mhz} MHz  Antenna ports={}  SFN={}\r\n",
                    m.ports, m.frame
                );
            } else {
                let _ = write!(Usb, "                    Broadcast: not decoded\r\n");
            }
            let _ = write!(
                Usb,
                "                    Heard {} times, last {} s ago  Offset={offset:+.0} Hz\r\n",
                e.heard,
                (now - e.last) / TICKS
            );
        }
        if count > 0 {
            // A slow crystal has cells show up too high.
            let ppb = XTAL_PPB - (sum / count as f32) as i32;
            let _ = write!(Usb, "crystal: {ppb} ppb by these cells (built with {XTAL_PPB})\r\n");
        }
        if let Some(home) = self.home {
            // The list starts with the strongest.
            let ours = |e: &&Entry| e.networks.is_some_and(|n| n.iter().any(|&n| n == home));
            let _ = write!(Usb, "client: network {} [{home}]: ", home.name().unwrap_or("unknown"));
            let _ = match self.entries.iter().flatten().filter(|e| !image(e)).find(ours) {
                Some(e) => write!(
                    Usb,
                    "PCI {} at {}.{} MHz is the cell to call. Stops here: receive only\r\n",
                    e.found.pci,
                    e.at / 10,
                    e.at % 10
                ),
                None => write!(Usb, "no cell of it heard\r\n"),
            };
        }
        let _ = write!(Usb, "END\r\n");
    }
}

struct SoftSim {
    identity: [u8; 15],
    key: [u8; 16],
    operator: [u8; 16],
    last: [u8; 6],
}

impl SoftSim {
    fn read(text: &str) -> Option<Self> {
        let mut parts = text.split(' ');
        Some(Self {
            identity: parts.next()?.as_bytes().try_into().ok()?,
            key: hex(parts.next()?.as_bytes())?,
            operator: hex(parts.next()?.as_bytes())?,
            last: [0; 6],
        })
    }

    /// As a card does it: checks that the challenge (RAND, AUTN) comes from
    /// someone with the key and is new, and only then answers.
    #[inline(never)]
    fn answer(&mut self, challenge: &[u8; 32]) -> Result<[u8; 8], &'static str> {
        let (random, token) = challenge.split_at(16);
        let random = random.try_into().map_err(|_| "length")?;
        let mut sequence = [0; 6];
        let unhide = |mask: [u8; 6]| core::array::from_fn(|i| token[i] ^ mask[i]);
        let a = milenage::answer(&self.key, &self.operator, random, unhide, [token[6], token[7]]);
        sequence.iter_mut().enumerate().for_each(|(i, s)| *s = token[i] ^ a.mask[i]);
        if a.proof != token[8..] {
            return Err("the sender does not have the key");
        }
        if sequence <= self.last {
            return Err("this challenge is old");
        }
        self.last = sequence;
        Ok(a.response)
    }
}

/// Bytes from exactly `2 * N` digits.
fn hex<const N: usize>(text: &[u8]) -> Option<[u8; N]> {
    let mut out = [0; N];
    if text.len() != 2 * N {
        return None;
    }
    for (o, two) in out.iter_mut().zip(text.chunks_exact(2)) {
        *o = ((two[0] as char).to_digit(16)? << 4 | (two[1] as char).to_digit(16)?) as u8;
    }
    Some(out)
}

fn on(yes: bool) -> &'static str {
    if yes { "on" } else { "off" }
}

fn write_networks(networks: &Networks) {
    for (i, n) in networks.iter().enumerate() {
        let _ = write!(Usb, "{}{} [{n}]", if i > 0 { ", " } else { " " }, n.name().unwrap_or("unknown"));
    }
}
