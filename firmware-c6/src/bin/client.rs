//! The receiving half of a phone: asks a SIM card or an eSIM chip which network
//! it belongs to, then looks for cells and tells which one of that network it
//! would call. It does not call: nothing in here switches the transmitter on.
//! For the ESP32-C6.
//!
//! Wires: RST GPIO18, CLK GPIO19, I/O GPIO20, with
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
use esp_hal::gpio::{DriveMode, Flex};
use esp_hal::ledc::channel::{self, ChannelIFace};
use esp_hal::ledc::timer::{self, TimerIFace};
use esp_hal::ledc::{LSGlobalClkSource, Ledc, LowSpeed};
use esp_hal::pcnt::Pcnt;
use esp_hal::pcnt::channel::EdgeMode;
use esp_hal::time::Rate;
use nrwave::phy::{cells::Finder, sib1::Sib1};

esp_bootloader_esp_idf::esp_app_desc!();

/// Bands that send to phones where the radio can hear it. It starts at some
/// 1950 MHz, above band 3.
const BANDS: &[scan::Band] = &[(21_100, 21_700, 0, 1), (26_200, 26_900, 2_750, 7)];

#[esp_hal::main]
fn main() -> ! {
    let chip = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // The card's clock: 80 MHz, halved, in 16 steps. The library takes the
    // source for 40 MHz and makes twice of what it is asked for.
    let mut ledc = Ledc::new(chip.LEDC);
    ledc.set_global_slow_clock(LSGlobalClkSource::APBClk);
    let mut timer = ledc.timer::<LowSpeed>(timer::Number::Timer0);
    let (duty, frequency) = (timer::config::Duty::Duty4Bit, Rate::from_khz(contacts::CLOCK_KHZ / 2));
    timer.configure(timer::config::Config { duty, clock_source: timer::LSClockSource::APBClk, frequency }).unwrap();
    let mut pin = Flex::new(chip.GPIO19);
    pin.set_input_enable(true);
    let (level, pin) = pin.split();
    let mut card_clock = ledc.channel(channel::Number::Channel0, pin);
    let config = |duty_pct| channel::config::Config { timer: &timer, duty_pct, drive_mode: DriveMode::PushPull };
    card_clock.configure(config(50)).unwrap();
    // Counts what arrives at the pin.
    let counter = Pcnt::new(chip.PCNT);
    counter.unit0.channel0.set_edge_signal(level);
    counter.unit0.channel0.set_input_mode(EdgeMode::Hold, EdgeMode::Increment);
    counter.unit0.resume();
    let wires = contacts::Wires::new(Flex::new(chip.GPIO18), Flex::new(chip.GPIO20));
    let home = client::home(wires, || counter.unit0.value(), "RST GPIO18, CLK GPIO19, I/O GPIO20");
    // It is not needed any more, and the radio likes it quiet.
    card_clock.configure(config(0)).unwrap();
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
