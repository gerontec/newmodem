//! Lists the LTE and 5G NR cells that the board hears, much as `iwlist scan`
//! does for Wi-Fi, and whose LTE cells they are. It only receives: nothing in here switches the transmitter
//! on. Needs no external memory.
//!
//! It starts by itself, tells what it is doing, and writes the list after
//! [`SECONDS`]; then it starts over. Any byte on the USB port has it write the
//! list at once.
//!
//! Set when it is built: `NEWMODEM_SCAN_SECONDS` (300), and
//! `NEWMODEM_XTAL_PPB`, the error of the board's crystal in 1e-9 (0), less
//! than 0 if it is slow. The list says what it should be. Beyond some 2500 off
//! no cell is found.

#![no_std]
#![no_main]
#![feature(asm_experimental_arch)]

#[path = "../radio.rs"]
#[allow(dead_code)]
mod radio;
#[path = "../scan.rs"]
mod scan;
#[path = "../usb.rs"]
#[allow(dead_code)]
mod usb;

use core::fmt::Write;
use core::ptr::addr_of_mut;

use esp_hal::clock::CpuClock;
use esp_hal::system::{CpuControl, Stack};
use nrwave::phy::{cells::Finder, sib1::Sib1};

esp_bootloader_esp_idf::esp_app_desc!();

/// Bands that send to phones where the radio can hear it. Band 3 starts at
/// 1805 MHz, but the radio does not.
const BANDS: &[scan::Band] = &[(18_400, 18_800, 1_550, 3), (21_100, 21_700, 0, 1), (26_200, 26_900, 2_750, 7)];

#[esp_hal::main]
fn main() -> ! {
    let chip = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    static mut STACK: Stack<24_576> = Stack::new();
    let mut second = CpuControl::new(chip.CPU_CTRL);
    // SAFETY: only named here, and this runs once.
    let guard = second.start_app_core(unsafe { &mut *addr_of_mut!(STACK) }, work);
    core::mem::forget(guard);
    // Recordings go to where the stack of this processor is.
    // SAFETY: goes round in a circle, and uses nothing.
    unsafe { core::arch::asm!("rsil a2, 15", "2: j 2b", options(noreturn)) }
}

fn work() {
    static mut FINDER: Finder = Finder::new();
    static mut SIB: Sib1 = Sib1::new();
    // SAFETY: only named here, and this runs once.
    let (finder, sib) = unsafe { (&mut *addr_of_mut!(FINDER), &mut *addr_of_mut!(SIB)) };
    scan::run(BANDS, finder, sib, radio::Receiver::new(|_| ()), None)
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    loop {
        let _ = write!(usb::Usb, "{info}\r\n");
        esp_hal::delay::Delay::new().delay_millis(1_000);
    }
}
