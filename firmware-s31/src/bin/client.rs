//! The receiving half of a phone: asks a SIM card or an eSIM chip which network
//! it belongs to, then looks for cells and tells which one of that network it
//! would call. It does not call: nothing in here switches the transmitter on.
//! For the ESP32-S31; not yet tried on one.
//!
//! Wires: RST IO18, CLK IO19, I/O IO17, with
//! 10 kiloohms from I/O to the supply of 3 V. Without a card it lists the cells
//! only, like `cells`, unless `NEWMODEM_HOME` names a network (26201) when it is
//! built. The rest is set up as for `cells`.

#![no_std]
#![no_main]

#[path = "../radio.rs"]
mod radio;
#[path = "../../../firmware/src/scan.rs"]
mod scan;
#[path = "../../../firmware/src/client.rs"]
mod client;
#[path = "../../../firmware/src/contacts.rs"]
mod contacts;
#[path = "../../../firmware/src/usb.rs"]
#[allow(dead_code)]
mod usb;

use core::fmt::Write;
use core::ptr::addr_of_mut;

use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Flex, Level};
use esp_hal::rmt::{LoopMode, PulseCode, Rmt, RmtConfig, TxConfig};
use esp_hal::pcnt::Unit;
use esp_hal::pcnt::channel::EdgeMode;
use esp_hal::time::Rate;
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
    let chip = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // The card's clock: 80 MHz, 16 periods high and 16 low.
    let rmt = Rmt::new(chip.RMT, RmtConfig::default()).unwrap();
    let mut pin = Flex::new(chip.GPIO19);
    pin.set_input_enable(true);
    let (level, pin) = pin.split();
    let half = (80_000 / contacts::CLOCK_KHZ / 2) as u16;
    let config = TxConfig::default().with_tick_rate(Rate::from_mhz(80));
    let mut card_clock = rmt.tx_channel(chip.RMT_CH0, config).unwrap().with_pin(pin);
    let periods = [PulseCode::new(Level::High, half, Level::Low, half); 40];
    let running = card_clock.transmit_loop(&periods, LoopMode::Infinite).unwrap();
    // Counts what arrives at the pin.
    let counter = Unit::new(chip.PCNT0_UNIT0);
    counter.channel0.set_edge_signal(level);
    counter.channel0.set_input_mode(EdgeMode::Hold, EdgeMode::Increment);
    counter.resume();
    let wires = contacts::Wires::new(Flex::new(chip.GPIO18), Flex::new(chip.GPIO17));
    let home = client::home(wires, || counter.value(), "RST IO18, CLK IO19, I/O IO17");
    // It is not needed any more, and the radio likes it quiet.
    drop(running);
    let _ = write!(usb::Usb, "\r\nclient: starting the radio\r\n");
    static mut FINDER: Finder = Finder::new();
    static mut SIB: Sib1 = Sib1::new();
    // SAFETY: only named here, and this runs once.
    let (finder, sib) = unsafe { (&mut *addr_of_mut!(FINDER), &mut *addr_of_mut!(SIB)) };
    scan::run(
        BANDS,
        finder,
        sib,
        radio::Receiver::new(|s| {
            let _ = write!(usb::Usb, "client: {s}\r\n");
        }),
        home.or(client::PRESET),
    )
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    loop {
        let _ = write!(usb::Usb, "{info}\r\n");
        esp_hal::delay::Delay::new().delay_millis(1_000);
    }
}
