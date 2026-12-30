//! The phone of a private link in the 2.4 GHz band, for two boards: attaches to
//! the cell of `cell.rs`, proves with a SIM card in software who it is, has the
//! cell prove the same, and tests the speed both ways. That is on the order
//! `link` from the computer, see `../caller.rs`; the transmitter is on for that
//! only. Else it does what `cells.rs` does, and only receives.
//!
//! Needs no external memory (PSRAM), but looks for it at every start. If there
//! is some, all of it is tested, and the program runs from there instead of the
//! slower flash.
//!
//! It starts by itself, tells what it is doing, and writes the list after
//! [`SECONDS`]; then it starts over. Any byte on the USB port has it write the
//! list at once.
//!
//! Set when it is built: `NEWMODEM_SCAN_SECONDS` (300), and
//! `NEWMODEM_XTAL_PPB`, the error of the board's crystal in 1e-9 (0), less
//! than 0 if it is slow. The list says what it should be. Beyond some 2500 off
//! no cell is found. `NEWMODEM_SERIAL=1` has it write to the first serial port
//! as well, for boards whose USB socket is there.

#![no_std]
#![no_main]
#![feature(asm_experimental_arch)]

#[path = "../radio.rs"]
#[allow(dead_code)]
mod radio;
#[path = "../bursts.rs"]
mod bursts;
#[path = "../link.rs"]
#[allow(dead_code)]
mod link;
#[path = "../air.rs"]
#[allow(dead_code)]
mod air;
#[path = "../dect_field.rs"]
mod dect_field;
#[path = "../dect_link.rs"]
#[allow(dead_code)]
mod dect_link;
#[path = "../phone_scan.rs"]
mod scan;
#[path = "../classic.rs"]
mod classic;
#[path = "../hop.rs"]
mod hop;
#[path = "../shadow.rs"]
mod shadow;
#[path = "../usb.rs"]
#[allow(dead_code)]
mod usb;

use core::fmt::Write;
use core::ptr::addr_of_mut;

use esp_hal::clock::CpuClock;
use esp_hal::psram::{Psram, PsramConfig, PsramMode, SpiRamFreq};
use esp_hal::system::{CpuControl, Stack};
use nrwave::phy::{cells::Finder, sib1::Sib1};

esp_bootloader_esp_idf::esp_app_desc!();

/// Bands that send to phones where the radio can hear it. Band 3 starts at
/// 1805 MHz, but the radio does not.
const BANDS: &[scan::Band] = &[(18_400, 18_800, 1_550, 3), (21_100, 21_700, 0, 1), (26_200, 26_900, 2_750, 7)];

#[esp_hal::main]
fn main() -> ! {
    let chip = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let config = PsramConfig { mode: PsramMode::Auto, ram_frequency: SpiRamFreq::Freq80m, ..Default::default() };
    let (outside, size) = Psram::new(chip.PSRAM, config).raw_parts();
    // SAFETY: nobody else has that memory, and the other processor has not been
    // started.
    let memory = (size >= PAGE).then(|| unsafe { Outside::find(outside, size) });
    static mut STACK: Stack<40_960> = Stack::new();
    let mut second = CpuControl::new(chip.CPU_CTRL);
    // SAFETY: only named here, and this runs once.
    let guard = second.start_app_core(unsafe { &mut *addr_of_mut!(STACK) }, move || work(memory));
    core::mem::forget(guard);
    // Recordings go to where the stack of this processor is.
    // SAFETY: goes round in a circle, and uses nothing.
    unsafe { core::arch::asm!("rsil a2, 15", "2: j 2b", options(noreturn)) }
}

/// A piece of memory as the caches show it.
const PAGE: usize = 0x1_0000;

/// What was found out about the external memory.
#[derive(Clone, Copy)]
struct Outside {
    size: usize,
    /// Words that did not read back as written, of both patterns.
    errors: u32,
    /// Ticks of 16 MHz to write and to read all of it once.
    write: u64,
    read: u64,
    /// Pages that the program takes there. 0 if it stays in the flash.
    program: usize,
}

impl Outside {
    /// Writes and reads all `size` bytes at `start`, and moves the program there
    /// if there was no error.
    ///
    /// # Safety
    /// Nobody else may use that memory, and the other processor must not run.
    unsafe fn find(start: *mut u8, size: usize) -> Self {
        let words = start.cast::<u32>();
        let mut it = Self { size, errors: 0, write: 0, read: 0, program: 0 };
        // Every word differs from the others, and every bit is once 0 and once 1.
        for flip in [0, u32::MAX] {
            let pattern = |i: usize| (i as u32).wrapping_mul(0x9e37_79b1) ^ flip;
            let began = radio::clock();
            // SAFETY: the memory is ours.
            (0..size / 4).for_each(|i| unsafe { words.add(i).write_volatile(pattern(i)) });
            let written = radio::clock();
            // SAFETY: as above. The cache is far smaller than the memory.
            let wrong = (0..size / 4).filter(|&i| unsafe { words.add(i).read_volatile() } != pattern(i));
            it.errors += wrong.count() as u32;
            (it.write, it.read) = (written - began, radio::clock() - written);
        }
        if it.errors == 0 {
            // SAFETY: promised to this function.
            it.program = unsafe { shadow::leave_flash(start, 0, size / PAGE) };
        }
        it
    }

    fn tell(&self) {
        // Bytes in 1e-6 s are MB/s.
        let speed = |ticks: u64| self.size as u64 * 16 / ticks.max(1);
        let _ = write!(
            usb::Usb,
            "\r\npsram: {} KB found, all tested with 2 patterns: {} errors, write {} MB/s, read {} MB/s\r\n",
            self.size / 1_024,
            self.errors,
            speed(self.write),
            speed(self.read)
        );
        let _ = match self.program {
            0 => write!(usb::Usb, "psram: not used, the program stays in the flash\r\n"),
            pages => write!(usb::Usb, "psram: the program runs from there, {} KB\r\n", pages * 64),
        };
    }
}

fn work(memory: Option<Outside>) {
    match memory {
        Some(memory) => memory.tell(),
        None => _ = write!(usb::Usb, "\r\npsram: none, the program runs from the flash\r\n"),
    }
    static mut FINDER: Finder = Finder::new();
    // Where the bootloader was, up to what the ROM keeps: the engine that plays
    // needs what is below. `Sib1::new()` is all zeros.
    const SIB: usize = 0x3fce_0000;
    const _: () = assert!(SIB + size_of::<Sib1>() < 0x3fce_d710);
    // SAFETY: nobody else has that memory.
    unsafe { core::ptr::write_bytes(SIB as *mut Sib1, 0, 1) };
    // SAFETY: only named here, and this runs once.
    let (finder, sib) = unsafe { (&mut *addr_of_mut!(FINDER), &mut *(SIB as *mut Sib1)) };
    scan::run(BANDS, finder, sib, radio::Receiver::new(|_| ()), None)
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    loop {
        let _ = write!(usb::Usb, "{info}\r\n");
        esp_hal::delay::Delay::new().delay_millis(1_000);
    }
}
