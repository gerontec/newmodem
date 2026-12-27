//! Lists the LTE and 5G NR cells that the board hears, much as `iwlist scan`
//! does for Wi-Fi, and whose LTE cells they are. It only receives: nothing in here switches the
//! transmitter on. For the ESP32-S31; not yet tried on one.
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

mod radio;
#[path = "../../firmware/src/scan.rs"]
mod scan;
#[path = "../../firmware/src/usb.rs"]
#[allow(dead_code)]
mod usb;

use core::fmt::Write;
use core::ptr::addr_of_mut;

use esp_hal::clock::CpuClock;
use nrwave::phy::{cells::Finder, sib1::Sib1};

esp_bootloader_esp_idf::esp_app_desc!();

/// The band that sends to phones where the radio can hear it. Its oscillator
/// does not reach band 1, as far as the esp-sdr project found.
const BANDS: &[scan::Band] = &[(26_200, 26_900, 2_750, 7)];

#[esp_hal::main]
fn main() -> ! {
    // The engine takes the upper half of the memory for itself while it
    // writes, and that is where the stack is. So the program goes on with one
    // below it.
    // SAFETY: nothing on the old stack is used again, `radio` checks that no
    // variable is that high, and `run` does not return.
    unsafe {
        core::arch::asm!(
            "mv sp, {top}",
            "jr {run}",
            top = in(reg) radio::BANK,
            run = in(reg) run as extern "C" fn() -> !,
            options(noreturn),
        )
    }
}

extern "C" fn run() -> ! {
    let _chip = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let _ = write!(usb::Usb, "\r\ncells: starting the radio\r\n");
    static mut FINDER: Finder = Finder::new();
    static mut SIB: Sib1 = Sib1::new();
    // SAFETY: only named here, and this runs once.
    let (finder, sib) = unsafe { (&mut *addr_of_mut!(FINDER), &mut *addr_of_mut!(SIB)) };
    scan::run(
        BANDS,
        finder,
        sib,
        radio::Receiver::new(|s| {
            let _ = write!(usb::Usb, "cells: {s}\r\n");
        }),
        None,
    )
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    loop {
        let _ = write!(usb::Usb, "{info}\r\n");
        esp_hal::delay::Delay::new().delay_millis(1_000);
    }
}
