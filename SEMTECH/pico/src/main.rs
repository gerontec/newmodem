//! 868 MHz receiver for light aircraft on the Waveshare Pico-LoRa-SX1262.
//! Receive only: FLARM, ADS-L and OGN trackers on 868.2 and 868.4 MHz.
//!
//! Core 1 serves the radio and passes raw packets on, core 0 only serves USB.
//! The program `air` on the computer checks and decodes them.
#![no_std]
#![no_main]

use core::fmt::Write as _;
use embedded_hal::digital::{InputPin, OutputPin};
use embedded_hal::spi::{SpiBus, MODE_0};
use hal::{fugit::RateExtU32, multicore::{Multicore, Stack}, pac, Clock};
use heapless::{spsc::{Consumer, Producer, Queue}, String};
use panic_halt as _;
use rp2040_hal as hal;
use usb_device::{class_prelude::UsbBusAllocator, prelude::*};
use usbd_serial::SerialPort;

#[link_section = ".boot2"]
#[used]
pub static BOOT2_FIRMWARE: [u8; 256] = rp2040_boot2::BOOT_LOADER_W25Q080;

static CORE1_STACK: Stack<8192> = Stack::new();
const BW_234K: u8 = 0x0A;
const BW_467K: u8 = 0x09;

struct Radio<S, C, R, B> { spi: S, cs: C, rst: R, busy: B, timer: hal::Timer }

impl<S: SpiBus, C: OutputPin, R: OutputPin, B: InputPin> Radio<S, C, R, B> {
    fn us(&self) -> u32 { self.timer.get_counter_low() }
    fn wait(&self, us: u32) { let t = self.us(); while self.us().wrapping_sub(t) < us {} }

    /// One SPI command; the answer replaces the contents of `b`.
    fn cmd(&mut self, b: &mut [u8]) {
        let t = self.us();
        while self.busy.is_high().unwrap_or(false) && self.us().wrapping_sub(t) < 50_000 {}
        let _ = self.cs.set_low();
        let _ = self.spi.transfer_in_place(b);
        let _ = self.spi.flush();
        let _ = self.cs.set_high();
        self.wait(1); // BUSY rises up to 600 ns after CS
    }

    fn init(&mut self) {
        let _ = self.cs.set_high();
        let _ = self.rst.set_low();
        self.wait(2_000);
        let _ = self.rst.set_high();
        self.wait(10_000);
        self.cmd(&mut [0x80, 0x00]); // standby RC
        self.cmd(&mut [0x97, 0x02, 0x00, 0x01, 0x40]); // TCXO on DIO3, 1.8 V, 5 ms
        self.cmd(&mut [0x07, 0x00, 0x00]); // clear errors from the start without TCXO
        self.cmd(&mut [0x89, 0x7F]); // calibrate all blocks
        self.wait(10_000);
        self.cmd(&mut [0x96, 0x01]); // DC-DC
        self.cmd(&mut [0x9D, 0x01]); // DIO2 drives the antenna switch
        self.cmd(&mut [0x8A, 0x00]); // GFSK
        // Fixed length, 16 bit sync word, no preamble detector, no checksum, no whitening
        self.cmd(&mut [0x8C, 0x00, 0x20, 0x00, 0x10, 0x00, 0x00, LEN as u8, 0x01, 0x00]);
        self.cmd(&mut [0x8F, 0x00, 0x00]); // buffer base addresses
        self.cmd(&mut [0x08, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0]); // all flags on, no pins
        self.cmd(&mut [0x0D, 0x08, 0xAC, 0x96]); // boosted RX gain
    }

    /// The PLL takes over a new frequency only when it is started again, so set
    /// it in standby. The step through FS avoids losing the lock on the way to RX.
    fn tune(&mut self, hz: u32) {
        self.cmd(&mut [0x80, 0x01]); // standby XOSC
        let f = (((hz as u64) << 25) / 32_000_000) as u32;
        let b = f.to_be_bytes();
        self.cmd(&mut [0x86, b[0], b[1], b[2], b[3]]);
        self.cmd(&mut [0xC1]);
        self.wait(100);
        self.cmd(&mut [0x82, 0xFF, 0xFF, 0xFF]); // receive, continuous
    }

    /// 100 kchip/s, 50 kHz deviation, as FLARM, ADS-L and OGN trackers send.
    fn setup(&mut self, bw: u8) {
        self.cmd(&mut [0x80, 0x01]);
        self.cmd(&mut [0x98, 0xD7, 0xDB]); // image calibration 863-870 MHz
        self.wait(5_000);
        self.cmd(&mut [0x8B, 0x00, 0x28, 0x00, 0x00, bw, 0x00, 0xCC, 0xCD]);
    }

    fn listen(&mut self, hz: u32, sync: [u8; 2]) {
        self.cmd(&mut [0x80, 0x01]);
        self.cmd(&mut [0x0D, 0x06, 0xC0, sync[0], sync[1]]);
        self.cmd(&mut [0x02, 0xFF, 0xFF]);
        self.tune(hz);
        self.wait(1_000);
    }

    /// In receive mode? Waits for the start of the TCXO.
    fn receiving(&mut self) -> bool {
        let t = self.us();
        loop {
            let mut st = [0xC0, 0];
            self.cmd(&mut st);
            if st[1] >> 4 & 7 == 5 { return true; }
            if self.us().wrapping_sub(t) > 15_000 { return false; }
        }
    }

    fn errors(&mut self) -> u16 {
        let mut e = [0x17, 0, 0, 0];
        self.cmd(&mut e);
        u16::from_be_bytes([e[2], e[3]])
    }

    /// A packet, if one is complete: bytes after the sync word and the level.
    fn packet(&mut self) -> Option<([u8; LEN], i32)> {
        let mut f = [0x12, 0, 0, 0];
        self.cmd(&mut f);
        if f[3] & 0x02 == 0 { return None; }
        let mut l = [0x14, 0, 0, 0, 0];
        self.cmd(&mut l);
        let mut p = [0x13, 0, 0, 0];
        self.cmd(&mut p);
        let mut b = [0u8; LEN + 3];
        (b[0], b[1]) = (0x1E, p[3]);
        self.cmd(&mut b);
        self.cmd(&mut [0x02, 0xFF, 0xFF]);
        let mut d = [0u8; LEN];
        d.copy_from_slice(&b[3..]);
        Some((d, -(l[4] as i32) / 2))
    }

    /// Instantaneous level in -dBm * 2 (smaller = stronger).
    fn raw(&mut self) -> u8 {
        let mut b = [0x15, 0, 0];
        self.cmd(&mut b);
        b[2]
    }
    fn dbm(&mut self) -> i32 { -(self.raw() as i32) / 2 }
}

struct Out<'a>(Producer<'a, u8, 16384>);
impl core::fmt::Write for Out<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for b in s.bytes() { let _ = self.0.enqueue(b); } // full: drop, never block
        Ok(())
    }
}

/// "868.3" -> Hz, without floating point.
fn parse_mhz(s: &str) -> Option<u32> {
    let (a, b) = s.split_once('.').unwrap_or((s, ""));
    let mut hz = a.parse::<u32>().ok()?.checked_mul(1_000_000)?;
    let mut w = 100_000;
    for c in b.chars().take(6) { hz = hz.checked_add(c.to_digit(10)? * w)?; w /= 10; }
    (150_000_000..=1_300_000_000).contains(&hz).then_some(hz)
}


/// Bytes after the 16 bit sync word: 6 more sync bytes and at most 52 of data,
/// all still Manchester coded.
const LEN: usize = 58;
const SYNC_A: [u8; 2] = [0x55, 0x99]; // FLARM and ADS-L
const SYNC_O: [u8; 2] = [0xAA, 0x66]; // OGN tracker
const TAILS: [(&str, [u8; 2], [u8; 6]); 3] = [
    ("FLARM", SYNC_A, [0xA5, 0xA9, 0x55, 0x66, 0x65, 0x96]),
    ("ADSL", SYNC_A, [0x95, 0xA6, 0x9A, 0x65, 0xA9, 0x6A]),
    ("OGN", SYNC_O, [0x55, 0xA5, 0x96, 0x99, 0x96, 0x5A]),
];
const PLAN: [(u32, [u8; 2]); 6] = [
    (868_200_000, SYNC_A), (868_400_000, SYNC_A), (868_200_000, SYNC_O),
    (868_200_000, SYNC_A), (868_400_000, SYNC_A), (868_400_000, SYNC_O),
];
const DWELL_US: u32 = 1_300_000;

/// Does the synthesizer lock here, and what does the receiver hear?
fn pll<S: SpiBus, C: OutputPin, R: OutputPin, B: InputPin>(r: &mut Radio<S, C, R, B>, o: &mut Out) {
    let mut mhz = 860;
    while mhz <= 1300 {
        r.cmd(&mut [0x80, 0x01]);
        r.cmd(&mut [0x07, 0x00, 0x00]);
        r.tune(mhz * 1_000_000);
        let ok = r.receiving();
        r.wait(2_000);
        let mut sum = 0;
        for _ in 0..512 { sum += r.dbm(); r.wait(20); }
        let _ = write!(o, "pll {} MHz receive {} errors {:04x} mean {} dBm\r\n", mhz, ok as u8, r.errors(), sum / 512);
        mhz += 10;
    }
}

/// Count short bursts for 10 s: a transponder reply on 1090 MHz lasts 64 or 120 us.
fn count<S: SpiBus, C: OutputPin, R: OutputPin, B: InputPin>(r: &mut Radio<S, C, R, B>, o: &mut Out, hz: u32) {
    r.setup(BW_467K);
    r.tune(hz);
    let ok = r.receiving();
    r.wait(2_000);
    let mut sum = 0;
    for _ in 0..1024 { sum += r.dbm(); }
    let floor = sum / 1024;
    let (mut n, mut top, mut len) = (0u32, -200, [0u32; 4]);
    let (t0, mut on, mut start, mut last) = (r.us(), 0u32, 0, 0);
    while r.us().wrapping_sub(t0) < 10_000_000 {
        let v = r.dbm();
        let now = r.us();
        n += 1;
        top = top.max(v);
        if v >= floor + 10 {
            if on == 0 { start = now; }
            on += 1;
            last = now;
        } else if on > 0 && now.wrapping_sub(last) > 15 {
            let w = last.wrapping_sub(start);
            if on >= 4 { len[match w { 0..=39 => 0, 40..=89 => 1, 90..=150 => 2, _ => 3 }] += 1; }
            on = 0;
        }
    }
    let _ = write!(o, "count {} Hz receive {} floor {} max {} dBm, {} samples/s, bursts <40us {} 40-90us {} 90-150us {} longer {}\r\n",
        hz, ok as u8, floor, top, n / 10, len[0], len[1], len[2], len[3]);
    r.setup(BW_234K);
}

fn radio_task<S: SpiBus, C: OutputPin, R: OutputPin, B: InputPin>(
    mut r: Radio<S, C, R, B>, mut o: Out, mut rx: Consumer<u8, 128>,
) -> ! {
    let mut line: String<64> = String::new();
    let mut raw = false; // print every packet, also noise
    r.init();
    r.setup(BW_234K);
    loop {
        // level per frequency: strongest, sum and number of samples
        let mut level = [(-200i32, 0i64, 0i64); 2];
        let (mut syncs, mut real, mut not_rx) = ([0u32; 2], 0u32, 0u32);
        for (hz, sync) in PLAN {
            r.listen(hz, sync);
            if !r.receiving() { not_rx += 1; }
            let l = &mut level[(hz == 868_400_000) as usize];
            let t = r.us();
            while r.us().wrapping_sub(t) < DWELL_US {
                let v = r.dbm();
                *l = (l.0.max(v), l.1 + v as i64, l.2 + 1);
                let Some((d, dbm)) = r.packet() else { continue };
                syncs[(sync == SYNC_O) as usize] += 1;
                let mut name = "noise";
                for (n, s, tail) in TAILS {
                    let bad: u32 = tail.iter().zip(&d).map(|(a, b)| (a ^ b).count_ones()).sum();
                    if s == sync && bad <= 5 { name = n; }
                }
                if name != "noise" { real += 1; }
                if raw || name != "noise" {
                    let _ = write!(o, "PK {} {} {} ", name, hz / 1000, dbm);
                    for b in d { let _ = write!(o, "{:02X}", b); }
                    let _ = write!(o, "\r\n");
                }
            }
        }
        let e = r.errors();
        let _ = write!(o, "alive 868.2: mean {} max {} dBm, 868.4: mean {} max {} dBm, chance syncs {}+{}, packets {}, not in rx {}, errors {:04x}\r\n",
            level[0].1 / level[0].2, level[0].0, level[1].1 / level[1].2, level[1].0, syncs[0], syncs[1], real, not_rx, e);

        while let Some(c) = rx.dequeue() {
            if c != b'\r' && c != b'\n' { let _ = line.push(c as char); continue; }
            let l = line.trim();
            if l == "boot" {
                hal::rom_data::reset_to_usb_boot(0, 0);
            } else if l == "raw" {
                raw = !raw;
            } else if l == "pll" {
                pll(&mut r, &mut o);
            } else if let Some(f) = l.strip_prefix("count ").and_then(parse_mhz) {
                count(&mut r, &mut o, f);
            } else if !l.is_empty() {
                let _ = write!(o, "pico868: raw | pll | count <MHz> | boot\r\n");
            }
            line.clear();
        }
    }
}

#[hal::entry]
fn main() -> ! {
    let mut pac = pac::Peripherals::take().unwrap();
    let mut wd = hal::Watchdog::new(pac.WATCHDOG);
    let clocks = hal::clocks::init_clocks_and_plls(
        12_000_000, pac.XOSC, pac.CLOCKS, pac.PLL_SYS, pac.PLL_USB, &mut pac.RESETS, &mut wd,
    ).ok().unwrap();
    let mut sio = hal::Sio::new(pac.SIO);
    let pins = hal::gpio::Pins::new(pac.IO_BANK0, pac.PADS_BANK0, sio.gpio_bank0, &mut pac.RESETS);
    let timer = hal::Timer::new(pac.TIMER, &mut pac.RESETS, &clocks);

    let sck = pins.gpio10.into_function::<hal::gpio::FunctionSpi>();
    let mosi = pins.gpio11.into_function::<hal::gpio::FunctionSpi>();
    let miso = pins.gpio12.into_function::<hal::gpio::FunctionSpi>();
    let spi = hal::Spi::<_, _, _, 8>::new(pac.SPI1, (mosi, miso, sck))
        .init(&mut pac.RESETS, clocks.peripheral_clock.freq(), 8.MHz(), MODE_0);
    let radio = Radio {
        spi,
        cs: pins.gpio3.into_push_pull_output_in_state(hal::gpio::PinState::High),
        rst: pins.gpio15.into_push_pull_output_in_state(hal::gpio::PinState::High),
        busy: pins.gpio2.into_floating_input(),
        timer,
    };

    static mut OUTQ: Queue<u8, 16384> = Queue::new();
    static mut INQ: Queue<u8, 128> = Queue::new();
    // SAFETY: main runs once; each queue is split into exactly one pair.
    let (op, mut oc) = unsafe { (*core::ptr::addr_of_mut!(OUTQ)).split() };
    let (mut ip, ic) = unsafe { (*core::ptr::addr_of_mut!(INQ)).split() };

    let mut mc = Multicore::new(&mut pac.PSM, &mut pac.PPB, &mut sio.fifo);
    let _ = mc.cores()[1].spawn(CORE1_STACK.take().unwrap(), move || radio_task(radio, Out(op), ic));

    let bus = UsbBusAllocator::new(hal::usb::UsbBus::new(
        pac.USBCTRL_REGS, pac.USBCTRL_DPRAM, clocks.usb_clock, true, &mut pac.RESETS,
    ));
    let mut serial = SerialPort::new(&bus);
    let mut dev = UsbDeviceBuilder::new(&bus, UsbVidPid(0x2e8a, 0x000a))
        .strings(&[StringDescriptors::default().manufacturer("gerontec").product("pico868").serial_number("868")])
        .unwrap().device_class(usbd_serial::USB_CLASS_CDC).build();

    let mut buf = [0u8; 64];
    let (mut len, mut pos) = (0, 0);
    loop {
        if dev.poll(&mut [&mut serial]) {
            let mut b = [0u8; 64];
            if let Ok(k) = serial.read(&mut b) { for c in &b[..k] { let _ = ip.enqueue(*c); } }
        }
        if dev.state() != UsbDeviceState::Configured { continue; }
        if pos == len {
            pos = 0;
            len = 0;
            while len < 63 { match oc.dequeue() { Some(c) => { buf[len] = c; len += 1; } None => break } }
        }
        if pos < len { if let Ok(k) = serial.write(&buf[pos..len]) { pos += k; } }
        let _ = serial.flush();
    }
}
