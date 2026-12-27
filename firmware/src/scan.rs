//! Looks for cells and lists them, for all chips that have a `radio` and a
//! `usb` module.

use core::fmt::Write;

use nrwave::phy::cells::{BEFORE, Finder, Found, Hit, Kind, LOOK, LOOK_STEP, Mib, WANTED, decibels};
use nrwave::phy::sib1::{self, Network, Networks, Sib1, Step};

use crate::radio::{Receiver, clock};
use crate::usb::Usb;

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
    let mut scan = Scan {
        bands,
        finder,
        sib,
        receiver,
        entries: [None; 32],
        looks: 0,
        quick: (0, bands[0].0 + REACH as u32),
        unclear: 0,
        home,
    };
    loop {
        let start = clock();
        let _ = write!(Usb, "\r\nscan: receive only, {SECONDS} s, crystal {XTAL_PPB} ppb\r\n");
        scan.levels();
        scan.entries = [None; 32];
        (scan.looks, scan.unclear) = (0, 0);
        let end = start + SECONDS as u64 * TICKS;
        let mut round = 0;
        'all: loop {
            // LTE more often than NR, which takes twice as long.
            for kind in [Kind::Lte, if round % 3 == 0 { Kind::Nr } else { Kind::Lte }] {
                for &band in bands {
                    let mut middle = band.0 + REACH as u32;
                    while middle < band.1 + REACH as u32 {
                        if !scan.look_around(kind, band, middle, false, end) {
                            break 'all;
                        }
                        // Where most cells are, over and over: fading has
                        // them come and go.
                        for _ in 0..4 {
                            let (band, middle) = scan.quick;
                            if !scan.look_around(Kind::Lte, bands[band], middle, true, end) {
                                break 'all;
                            }
                            scan.quick = if middle + HOP < bands[band].1 + REACH as u32 {
                                (band, middle + HOP)
                            } else {
                                let next = (band + 1) % bands.len();
                                (next, bands[next].0 + REACH as u32)
                            };
                        }
                        // Those that are known, once more.
                        scan.revisit();
                        scan.networks(end);
                        middle += HOP;
                    }
                }
                let n = scan.entries.iter().flatten().count();
                let s = (clock() - start) / TICKS;
                let _ = write!(Usb, "scan: {s} s, round {round}, {kind:?} done, {n} cells\r\n");
            }
            round += 1;
        }
        scan.list(start);
    }
}

impl Scan {
    /// Tells how much comes in: around three channels of 2.4 GHz Wi-Fi, to see
    /// that the receiver works, at a quiet place, and in all bands.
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

    /// Looks at all channels around one tuning for a whole period of the
    /// signal, or `quick`ly at the usual ones only. Returns `false` once time is
    /// up or a byte came.
    fn look_around(&mut self, kind: Kind, band: Band, middle: u32, quick: bool, end: u64) -> bool {
        self.tune(middle);
        // Where an NR cell may have its block: at 1200 N + 50 M kHz, with an M
        // of 1, 3 or 5. The 50 kHz that this is off are looked at as well.
        let first = (band.0 as i32 - middle as i32).max(-REACH);
        let last = (band.1 as i32 - middle as i32).min(REACH);
        let from = clock();
        for phase in 0..kind.period().div_ceil(LOOK_STEP) {
            if clock() > end || Usb.poll().is_some() {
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
                    let _ = write!(Usb, " ({} ms)\r\n", (clock() - from) / 16_000);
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

fn write_networks(networks: &Networks) {
    for (i, n) in networks.iter().enumerate() {
        let _ = write!(Usb, "{}{} [{n}]", if i > 0 { ", " } else { " " }, n.name().unwrap_or("unknown"));
    }
}
