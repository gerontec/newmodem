//! The chip's own USB serial port, written to and read from without waiting
//! for ever.

use core::fmt;

use nrwave::remote::Line;

use crate::radio::{clock, peek, poke};

/// Where the port's registers are: on the ESP32-S31, which alone has `f`
/// (floating point), on the ESP32-C6, and on the ESP32-S3.
const BASE: usize = if cfg!(target_feature = "f") {
    0x2039_1000
} else if cfg!(target_arch = "riscv32") {
    0x6000_f000
} else {
    0x6003_8000
};
const FIFO: usize = BASE;
const STATE: usize = BASE + 4;
const ROOM: u32 = 1 << 1;
const WAITING: u32 = 1 << 2;
const FLUSH: u32 = 1;
/// The number of the USB frame, which a host counts up every millisecond.
const FRAME: usize = BASE + 0x24;
const FRAME_NUMBER: u32 = 0x7ff;

/// Text is not written at all: there is no host, as on a battery, where even
/// asking whether there is room for it may take time the phone does not have.
static MUTE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Looks for 3 ms whether a host is there, and writes text from now on only
/// if one is. Returns whether one is.
pub fn look_for_host() -> bool {
    let before = peek(FRAME) & FRAME_NUMBER;
    let start = clock();
    while clock() - start < 48_000 {}
    let there = peek(FRAME) & FRAME_NUMBER != before;
    MUTE.store(!there, core::sync::atomic::Ordering::Relaxed);
    there
}

/// Ticks to wait for someone to take or send the next bytes: 2 s.
const PATIENCE: u64 = 32_000_000;
/// The same for text, which may go unread: 0.1 s.
const PATIENCE_TEXT: u64 = 1_600_000;

/// Whether text also goes to the first serial port, and orders come from there:
/// always on the ESP32-C6 and S31, on the ESP32-S3 when built with
/// `NEWMODEM_SERIAL=1`, for boards whose USB socket is there.
const WITH_SERIAL: bool = cfg!(target_arch = "riscv32") || option_env!("NEWMODEM_SERIAL").is_some();

/// The registers of the first serial port.
const SERIAL: usize = if cfg!(target_feature = "f") { 0x2038_a000 } else { 0x6000_0000 };

/// Writes text to the first serial port as well, at the 115200 baud that the
/// ROM leaves it at: many boards have their USB socket there.
fn to_serial(text: &str) {
    const FIFO: usize = SERIAL;
    const STATE: usize = FIFO + 0x1c;
    let start = clock();
    for byte in text.bytes() {
        while peek(STATE) >> 16 & 0xff > 120 {
            if clock() - start > PATIENCE {
                return;
            }
        }
        poke(FIFO, byte as u32);
    }
}

/// The port. There is one, and one thread that uses it.
pub struct Usb;

/// Nothing came, or nobody took anything, for too long.
#[derive(Clone, Copy, Debug)]
pub struct Silence;

impl Usb {
    /// The next byte, if there is one.
    pub fn poll(&mut self) -> Option<u8> {
        if WITH_SERIAL && peek(SERIAL + 0x1c) & 0xff != 0 {
            return Some(peek(SERIAL) as u8);
        }
        (peek(STATE) & WAITING != 0).then(|| peek(FIFO) as u8)
    }

    fn send(&mut self, bytes: &[u8], patience: u64) -> Result<(), Silence> {
        for part in bytes.chunks(64) {
            let start = clock();
            while peek(STATE) & ROOM == 0 {
                if clock() - start > patience {
                    return Err(Silence);
                }
            }
            part.iter().for_each(|&b| poke(FIFO, b as u32));
            poke(STATE, peek(STATE) | FLUSH);
        }
        Ok(())
    }
}

impl Line for Usb {
    type Error = Silence;

    fn read(&mut self, bytes: &mut [u8]) -> Result<(), Silence> {
        for byte in bytes {
            let start = clock();
            *byte = loop {
                match self.poll() {
                    Some(b) => break b,
                    None if clock() - start > PATIENCE => return Err(Silence),
                    None => {}
                }
            };
        }
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), Silence> {
        self.send(bytes, PATIENCE)
    }
}

impl fmt::Write for Usb {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if WITH_SERIAL {
            to_serial(s);
        }
        // It does not matter if nobody is listening. Once nobody has, as on
        // a battery, nothing waits for anybody again until there is room.
        static GONE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
        let gone = GONE.load(core::sync::atomic::Ordering::Relaxed);
        if MUTE.load(core::sync::atomic::Ordering::Relaxed) || gone && peek(STATE) & ROOM == 0 {
            return Ok(());
        }
        let sent = self.send(s.as_bytes(), PATIENCE_TEXT);
        GONE.store(sent.is_err(), core::sync::atomic::Ordering::Relaxed);
        Ok(())
    }
}
