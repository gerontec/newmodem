//! A base in the manner of DECT for the test of `dect_link.rs`, in the 2.4 GHz
//! band that needs no licence. Sends a packet every 10 ms and listens for our
//! own phone 5 ms later. When that has said goodbye, or was not there for a
//! while, the board starts over: with ESP-IDF's rollback the program from before
//! is back. The settings are those of `cell.rs`.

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
#[path = "../dect_field.rs"]
#[allow(dead_code)]
mod dect_field;
#[path = "../dect_link.rs"]
#[allow(dead_code)]
mod dect_link;

use core::fmt::Write;
use core::ptr::addr_of_mut;

use esp_hal::clock::CpuClock;
use esp_hal::psram::{Psram, PsramConfig, PsramMode, SpiRamFreq};
use esp_hal::rtc_cntl::{Rtc, RwdtStage, RwdtStageAction};
use esp_hal::system::{CpuControl, Stack};
use esp_hal::time::Duration;
use dect_link::{FRAME, HALF, Sender};
use link::Settings;
use radio::{clock, Receiver};
use usb::Usb;

esp_bootloader_esp_idf::esp_app_desc!();

/// `link::Settings`, one after the other with `;` behind each. Filled up with
/// spaces, so that there is room for others.
#[used]
static CONFIG: [u8; 512] = {
    let mut all = [b' '; 512];
    let text = b"LINKCONF:mhz=2403;";
    let mut i = 0;
    while i < text.len() {
        all[i] = text[i];
        i += 1;
    }
    all
};
/// If the program stands still for this long, the board starts over.
const WATCHDOG: u64 = 20;
/// Ticks of [`clock`] in a second.
const TICKS: u64 = 16_000_000;

#[esp_hal::main]
fn main() -> ! {
    let chip = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // First of all, as nothing else would bring the board back.
    let mut rtc = Rtc::new(chip.RTC_TIMER);
    rtc.rwdt.set_timeout(RwdtStage::Stage0, Duration::from_secs(WATCHDOG));
    rtc.rwdt.set_stage_action(RwdtStage::Stage0, RwdtStageAction::ResetSystem);
    rtc.rwdt.enable();
    let _ = write!(Usb, "\r\nbase: started, watchdog {WATCHDOG} s\r\n");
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
    // The packets go to where the stack of this processor is.
    // SAFETY: goes round in a circle, and uses nothing.
    unsafe { core::arch::asm!("rsil a2, 15", "2: j 2b", options(noreturn)) }
}

fn work(mut rtc: Rtc<'static>) {
    let mut set = Settings::new();
    set.mhz = dect_link::MHZ;
    // Not what the compiler knows of it, but what is there.
    // SAFETY: a valid reference.
    let config = unsafe { (&raw const CONFIG).read_volatile() };
    for line in config[9..].split(|&c| c == b';').filter(|l| l.iter().any(|&c| c != b' ')) {
        if !set.set(line) {
            let _ = write!(Usb, "setting refused: {}\r\n", core::str::from_utf8(line).unwrap_or("?").trim());
        }
    }
    let mut receiver = Receiver::new(|_| ());
    radio::choose_power(set.step);
    receiver.tune(set.mhz, -((set.mhz as i64 * set.xtal as i64 + 500_000) / 1_000_000) as i32, |_| ());
    let mut gain = set.gain;
    receiver.gain(Some(gain));
    receiver.filter(48);
    let sender = Sender::new(set.rms as f32 * 1.414);
    let zero = clock() + TICKS / 10;
    // On true time, not on that of the crystal.
    let when = |n: u64| (zero + n * FRAME).wrapping_add_signed((n * FRAME) as i64 * set.xtal as i64 / 1_000_000_000);
    let (mut n, mut heard_last) = (0u64, 0u64);
    // Heard, and wrong bits of those, since the phone came.
    let (mut heard, mut wrong) = (0u32, 0u32);
    let (mut there, mut done) = (false, None::<u64>);
    let mut made = None::<u64>;
    loop {
        rtc.rwdt.feed();
        let at = when(n);
        // Made in the frame before: there is no time for it after listening.
        if made == Some(n) {
            air::play_from(at - dect_link::RISE, dect_link::TX, 1);
        }
        let next = n + 1;
        let field = match (next % 16, done) {
            (_, Some(_)) => dect_link::message(dect_link::MAC, dect_link::RELEASE),
            (0, _) => dect_link::message(dect_link::NAME, dect_link::IDENTITY),
            (8, _) => dect_link::message(dect_link::SYSTEM, 0x6f_0f00_0000 | next / 16 & 0xff_ffff),
            (k, _) if there && k % 2 == 1 && heard < 100 => dect_link::message(dect_link::MAC, dect_link::CONFIRM),
            _ if there => dect_link::message(dect_link::OURS, (heard as u64 & 0xffff) << 24 | wrong.min(0xff_ffff) as u64),
            _ => dect_link::message(dect_link::NAME, dect_link::IDENTITY),
        };
        sender.make(true, field, air::second());
        made = Some(next);
        let due = at + HALF;
        if clock() + 1_600 < due - dect_field::LEAD as u64 {
            if let Ok((began, words)) = receiver.record(due - dect_field::LEAD as u64, dect_link::RX) {
                let expected = due.saturating_sub(began) as usize;
                if let Some(h) = dect_link::hear(words, false, expected, 240) {
                    if !there {
                        (there, heard, wrong) = (true, 0, 0);
                    }
                    (heard, wrong, heard_last) = (heard + 1, wrong + h.wrong, n);
                    if h.field >> 45 == dect_link::MAC && h.field & 0xff_ffff_ffff == dect_link::RELEASE && done.is_none() {
                        done = Some(n + 50);
                    }
                    let better = link::follow(gain, h.level);
                    if better != gain && n % 8 == 0 {
                        gain = better;
                        receiver.gain(Some(gain));
                    }
                }
            }
        }
        // Said goodbye; or gone for 5 s; or never came.
        let patience = if there { 500 } else { set.wait as u64 * 100 };
        if done.is_some_and(|d| n > d) || n - heard_last > patience {
            break;
        }
        n = next;
        while when(n) < clock() + 3_200 {
            n += 1;
        }
    }
    radio::choose_power(0);
    let _ = write!(Usb, "base: done, starting over\r\n");
    esp_hal::system::software_reset()
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    let _ = write!(Usb, "{info}\r\n");
    esp_hal::system::software_reset()
}
