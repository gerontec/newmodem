//! A small cell in the manner of LTE, of no operator, at the upper end of the
//! 2.4 GHz Wi-Fi band. It sends its broadcast and waits for our own phone, which
//! has to have the key; then both test how fast the link is, as often as the
//! phone likes. When the phone says so, or when none was there for a while, it
//! starts the board over: with ESP-IDF's rollback the program from before is
//! back.
//!
//! Every 30 ms comes a burst of 0.43 ms and about 1 MHz: both sync signals and
//! the broadcast block. Messages have a form of their own, see `link.rs`: no
//! ordinary phone can use this cell.
//!
//! The settings are a text in the program's image, see [`CONFIG`], which a
//! computer changes before it sends the image to the board.

#![no_std]
#![no_main]
#![feature(asm_experimental_arch)]

#[path = "../radio.rs"]
#[allow(dead_code)]
mod radio;
#[path = "../usb.rs"]
#[allow(dead_code)]
mod usb;
#[path = "../shadow.rs"]
mod shadow;
#[path = "../link.rs"]
#[allow(dead_code)]
mod link;
#[path = "../air.rs"]
#[allow(dead_code)]
mod air;
#[path = "../bursts.rs"]
mod bursts;

use core::fmt::Write;
use core::ptr::addr_of_mut;

use esp_hal::clock::CpuClock;
use esp_hal::psram::{Psram, PsramConfig, PsramMode, SpiRamFreq};
use esp_hal::rtc_cntl::{Rtc, RwdtStage, RwdtStageAction};
use esp_hal::system::{CpuControl, Stack};
use esp_hal::time::Duration;
use bursts::{read as air_read, test as air_test};
use link::{Modem, Settings, BURSTS, PERIOD, ROOM, SLOT, TALK};
use nrwave::crypto::milenage;
use radio::{clock, Receiver};
use usb::Usb;

esp_bootloader_esp_idf::esp_app_desc!();

/// `link::Settings`, one after the other with `;` behind each. Filled up with
/// spaces, so that there is room for others.
#[used]
static CONFIG: [u8; 512] = {
    let mut all = [b' '; 512];
    let text = b"LINKCONF:mhz=2475;";
    let mut i = 0;
    while i < text.len() {
        all[i] = text[i];
        i += 1;
    }
    all
};
/// Before the first burst, for the receiver to be ready.
const BEFORE: u64 = 10;
/// If the program stands still for this long, the board starts over. More than
/// a speed test takes.
const WATCHDOG: u64 = 90;
/// Ticks of [`clock`] in a second.
const TICKS: u64 = 16_000_000;

/// 16-bit pairs at 40 MHz with a peak of 32,000, from `examples/broadcast.rs`.
static SIGNAL: &[u8] = include_bytes!("../../broadcast.bin");

#[esp_hal::main]
fn main() -> ! {
    let chip = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // First of all, as nothing else would bring the board back.
    let mut rtc = Rtc::new(chip.RTC_TIMER);
    rtc.rwdt.set_timeout(RwdtStage::Stage0, Duration::from_secs(WATCHDOG));
    rtc.rwdt.set_stage_action(RwdtStage::Stage0, RwdtStageAction::ResetSystem);
    rtc.rwdt.enable();
    let _ = write!(Usb, "\r\ncell: started, watchdog {WATCHDOG} s\r\n");
    // The program from before may have left the other processor running, as over
    // the air updates restart this one only. It would not be started again then.
    const OTHER: usize = 0x600c_0000;
    radio::poke(OTHER, 1 << 2);
    radio::poke(OTHER, 0);
    // The program runs from the external memory, if there is some, as the flash is
    // slower.
    let config = PsramConfig { mode: PsramMode::Auto, ram_frequency: SpiRamFreq::Freq80m, ..Default::default() };
    let (outside, size) = Psram::new(chip.PSRAM, config).raw_parts();
    const PAGES: usize = 16;
    if size >= PAGES * 0x1_0000 {
        let words = outside.cast::<u32>();
        let mark = |i: usize| (i as u32).wrapping_mul(0x9e37_79b1);
        let count = PAGES * 0x4000;
        // SAFETY: nobody else has that memory, and the other processor does not
        // run yet.
        let pages = unsafe {
            (0..count).for_each(|i| words.add(i).write_volatile(mark(i)));
            let good = (0..count).all(|i| words.add(i).read_volatile() == mark(i));
            if good { shadow::leave_flash(outside, 0, PAGES) } else { 0 }
        };
        let _ = write!(Usb, "psram: {} KB, the program uses {} KB\r\n", size / 1024, pages * 64);
    }
    static mut STACK: Stack<32_768> = Stack::new();
    let mut second = CpuControl::new(chip.CPU_CTRL);
    // SAFETY: only named here, and this runs once.
    let guard = second.start_app_core(unsafe { &mut *addr_of_mut!(STACK) }, move || work(rtc));
    if guard.is_err() {
        let _ = write!(Usb, "the other processor does not start\r\n");
        esp_hal::system::software_reset();
    }
    core::mem::forget(guard);
    // The signal goes to where the stack of this processor is.
    // SAFETY: goes round in a circle, and uses nothing.
    unsafe { core::arch::asm!("rsil a2, 15", "2: j 2b", options(noreturn)) }
}

fn work(mut rtc: Rtc<'static>) {
    let begun = clock();
    let mut set = Settings::new();
    // Not what the compiler knows of it, but what is there.
    // SAFETY: a valid reference.
    let config = unsafe { (&raw const CONFIG).read_volatile() };
    for line in config[9..].split(|&c| c == b';').filter(|l| l.iter().any(|&c| c != b' ')) {
        if !set.set(line) {
            let _ = write!(Usb, "setting refused: {}\r\n", core::str::from_utf8(line).unwrap_or("?").trim());
        }
    }
    let mut receiver = Receiver::new(|s| { let _ = write!(Usb, "radio: {s}\r\n"); });
    radio::choose_power(set.step);
    receiver.tune(set.mhz, -((set.mhz as i64 * set.xtal as i64 + 500_000) / 1_000_000) as i32, |_| ());
    receiver.gain(Some(set.gain));
    receiver.filter(48);
    static mut MODEM: Modem = Modem::new();
    // SAFETY: only named here, and this runs once.
    let modem = unsafe { &mut *addr_of_mut!(MODEM) };
    let start = begun + BEFORE * TICKS;
    let mut cell = Cell { receiver, modem, sequence: set.sequence as u64 * 32, gain: set.gain, set, wanted: None, talk: None, heard: start, quit: false };
    let mut t = start;
    while !cell.quit && t < cell.heard + set.wait as u64 * TICKS {
        rtc.rwdt.feed();
        if let Some(m) = cell.talk.take() {
            // Working it out takes the time in which the broadcast would come.
            cell.modem.send(&m, set.rms, air::banks());
            air::play(t + TALK, link::TX_BURST);
        } else {
            let count = air::put_signal(SIGNAL, set.peak);
            air::play(t, count);
            if cell.listen(t + TALK) {
                cell.test(t + 2 * PERIOD);
            }
        }
        // On the same beat, however long that took.
        t += (clock() + 5 * link::MS - t).div_ceil(PERIOD) * PERIOD;
    }
    let _ = write!(Usb, "cell: done, starting over\r\n");
    let end = clock() + TICKS / 10;
    while clock() < end {}
    esp_hal::system::software_reset()
}

struct Cell<'a> {
    set: Settings,
    /// The receiver's, as it is now.
    gain: u8,
    receiver: Receiver,
    modem: &'a mut Modem,
    /// Of the last challenge.
    sequence: u64,
    /// The answer that is due, and whether it has come.
    wanted: Option<([u8; 8], bool)>,
    /// What to say next.
    talk: Option<[u8; ROOM]>,
    /// When a phone was there last.
    heard: u64,
    /// The phone wants the cell to go.
    quit: bool,
}

impl Cell<'_> {
    /// Bytes from the digits of the card from place `from` on.
    fn hex(&self, from: usize) -> [u8; 16] {
        let digit = |i: usize| (self.set.sim[i] as char).to_digit(16).unwrap_or(0) as u8;
        core::array::from_fn(|i| digit(from + 2 * i) << 4 | digit(from + 2 * i + 1))
    }

    /// Takes what a phone says at `at`. Returns whether it is to be tested.
    fn listen(&mut self, at: u64) -> bool {
        let mut m = [0; ROOM];
        let Some((true, _, _)) = air_read(&mut self.receiver, self.modem, at, &mut m) else { return false };
        if link::kind(&m).is_some() {
            self.gain = link::follow(self.gain, self.modem.level);
            self.receiver.gain(Some(self.gain));
            self.heard = at;
        }
        match link::kind(&m) {
            Some((link::REQUEST, _)) if m[8..23] == self.set.sim[..15] => {
                let rng = esp_hal::rng::Rng::new();
                let mut random = [0; 16];
                random.chunks_exact_mut(4).for_each(|c| c.copy_from_slice(&rng.random().to_le_bytes()));
                self.sequence += 1;
                let number: [u8; 6] = core::array::from_fn(|i| (self.sequence >> (40 - 8 * i)) as u8);
                let field = [0x80, 0];
                let (key, operator) = (self.hex(16), self.hex(49));
                let a = milenage::answer(&key, &operator, &random, |_| number, field);
                let mut rest = [0; 38];
                rest[..2].copy_from_slice(&self.set.tac.to_le_bytes());
                rest[2..18].copy_from_slice(&random);
                (0..6).for_each(|i| rest[18 + i] = number[i] ^ a.mask[i]);
                rest[24..26].copy_from_slice(&field);
                rest[26..34].copy_from_slice(&a.proof);
                rest[34..].copy_from_slice(&self.set.xtal.to_le_bytes());
                self.wanted = Some((a.response, false));
                self.talk = Some(link::message(link::CHALLENGE, 0, &rest));
            }
            Some((link::RESPONSE, _)) => {
                let right = self.wanted.is_some_and(|w| w.0 == m[8..16]);
                self.wanted = self.wanted.filter(|_| right).map(|w| (w.0, true));
                let kind = if right { link::ACCEPT } else { link::REJECT };
                self.talk = Some(link::message(kind, 0, &self.set.tac.to_le_bytes()));
            }
            // Only for those who have proved who they are.
            Some((link::START, _)) => return self.wanted.is_some_and(|w| w.1),
            Some((link::BYE, _)) => {
                self.wanted = None;
                self.talk = Some(link::message(link::BYE, 0, &[]));
            }
            Some((link::QUIT, _)) => self.quit = self.wanted.is_some_and(|w| w.1),
            _ => {}
        }
        false
    }

    fn test(&mut self, base: u64) {
        let (mut make, mut late) = (0, 0u32);
        for i in 0..BURSTS {
            let t = clock();
            self.modem.send(&link::test(i as u16), self.set.rms, air::banks());
            make = make.max((clock() - t) as u32 / 16);
            late += !air::play(base + i * SLOT, link::TX_BURST) as u32;
        }
        let base = base + BURSTS * SLOT + 2 * PERIOD;
        let r = air_test(&mut self.receiver, self.modem, base);
        let level = (-10.0 * r.level_db()) as u32;
        let mut rest = [0; 28];
        for (out, v) in rest.chunks_exact_mut(4).zip([r.right, r.wrong, make, r.micros, late, (r.noise * 10.0) as u32, level]) {
            out.copy_from_slice(&v.to_le_bytes());
        }
        let base = base + BURSTS * SLOT + 2 * PERIOD;
        for i in 0..link::REPORTS as u16 {
            self.modem.send(&link::message(link::REPORT, i, &rest), self.set.rms, air::banks());
            air::play(base + i as u64 * 2 * SLOT, link::TX_BURST);
        }
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    let _ = write!(Usb, "{info}\r\n");
    esp_hal::system::software_reset()
}
