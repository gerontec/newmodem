//! The card's part of a client: finds out which network the SIM card or eSIM
//! chip belongs to. The scan then looks for a cell of it. It ends there: a
//! phone would call the cell next, but nothing here switches the transmitter
//! on.
//!
//! Before the scan starts, and for as long as they keep coming, commands for
//! the card (APDU) are taken as lines in hex and answered the same way. A
//! program on the computer can manage the profiles of an eSIM chip like that.

use core::fmt::Write;

use nrwave::card::{Card, Fault, LONGEST};
use nrwave::phy::sib1::Network;

use crate::contacts::{CLOCK_KHZ, Wires};
use crate::radio::clock;
use crate::usb::Usb;

const TICKS: u64 = 16_000_000;
/// How long to wait for the first command, and for the next one.
const FIRST: u64 = 3 * TICKS;
const NEXT: u64 = 30 * TICKS;

/// The network to look for if no card tells, from `NEWMODEM_HOME` when this is
/// built: country and network code, such as 26201.
pub const PRESET: Option<Network> = match option_env!("NEWMODEM_HOME") {
    None => None,
    Some(text) => {
        let (digits, mut i, mut value) = (text.as_bytes(), 0, 0);
        assert!(digits.len() == 5 || digits.len() == 6, "five or six digits");
        while i < digits.len() {
            assert!(digits[i].is_ascii_digit(), "not a number");
            value = 10 * value + (digits[i] - b'0') as u32;
            i += 1;
        }
        let part = if digits.len() == 6 { 1_000 } else { 100 };
        Some(Network { mcc: (value / part) as u16, mnc: (value % part) as u16, three: part == 1_000 })
    }
};

/// Writes the last four digits only: the rest says who the subscriber is.
fn write_end(what: &str, digits: impl Iterator<Item = u8> + Clone) {
    let _ = write!(Usb, "card: {what} ends in ");
    let count = digits.clone().count();
    digits.skip(count.saturating_sub(4)).for_each(|d| _ = write!(Usb, "{d:x}"));
    let _ = write!(Usb, "\r\n");
}

/// Reads the card and gives its network. `periods` tells how many periods of
/// the card's clock its pin has seen so far, and `pins` names all of them.
pub fn home(mut wires: Wires, periods: impl Fn() -> i16, pins: &str) -> Option<Network> {
    let (before, start) = (periods(), clock());
    while clock() - start < TICKS / 1_000 {}
    let khz = periods().wrapping_sub(before);
    let _ = write!(Usb, "\r\ncard: {pins}\r\ncard: clock {khz} kHz at its pin, should be {CLOCK_KHZ}\r\n");
    // The time of a bit hangs on it.
    if (khz as i32 - CLOCK_KHZ as i32).unsigned_abs() > CLOCK_KHZ / 50 {
        let _ = write!(Usb, "card: that is wrong, leaving the card alone\r\n");
        return None;
    }
    if !wires.works() {
        let _ = write!(Usb, "card: the I/O line does not move, look for a short circuit\r\n");
        return None;
    }
    let mut card = match Card::start(wires) {
        Ok(card) => card,
        Err((why, mut wires)) => {
            wires.rest();
            let _ = match why {
                Fault::Silent => write!(Usb, "card: no answer, nothing connected?\r\n"),
                why => write!(Usb, "card: not usable: {why:?}\r\n"),
            };
            return None;
        }
    };
    if let Ok(id) = card.chip() {
        write_end("eSIM chip; its number (EID)", id.into_iter().flat_map(|b| [b >> 4, b & 15]));
    }
    if let Ok(number) = card.number() {
        write_end("number of the profile (ICCID)", number.into_iter().filter(|&d| d < 10));
    }
    let home = card.home();
    match &home {
        Ok(n) => {
            let _ = write!(Usb, "card: home network {} [{n}]\r\n", n.name().unwrap_or("unknown"));
            // One that nobody sent. A card that works finds that out.
            let _ = match card.authenticate(&[0x5a; 16], &[0xa5; 16]) {
                Err(Fault::NotOurs) => write!(Usb, "card: refuses a made-up challenge, as it should\r\n"),
                Err(why) => write!(Usb, "card: made-up challenge: {why:?}\r\n"),
                Ok(_) => write!(Usb, "card: takes a made-up challenge, which is odd\r\n"),
            };
        }
        Err(Fault::Empty) => _ = write!(Usb, "card: no profile on it yet\r\n"),
        Err(Fault::Pin) => _ = write!(Usb, "card: wants its PIN; switch that off in a phone first\r\n"),
        Err(why) => _ = write!(Usb, "card: cannot read its network: {why:?}\r\n"),
    }
    let _ = write!(Usb, "card: ready for commands in hex\r\n");
    let changed = obey(&mut card);
    // A profile may have been put on it or switched.
    let home = if changed {
        Card::start(card.end()).map(|mut again| {
            let home = again.home();
            again.end().rest();
            home
        })
    } else {
        card.end().rest();
        Ok(home)
    };
    home.ok()?.ok()
}

/// Passes commands on until none come any more. Whether there were any.
fn obey(card: &mut Card<Wires>) -> bool {
    let (mut command, mut digits, mut any) = ([0u8; LONGEST + 4], 0, false);
    let mut last = clock();
    while clock() - last < if any { NEXT } else { FIRST } {
        let Some(byte) = Usb.poll() else { continue };
        last = clock();
        if let Some(digit) = (byte as char).to_digit(16) {
            if let Some(to) = command.get_mut(digits / 2) {
                *to = *to << 4 | digit as u8;
            }
            digits += 1;
        } else if matches!(byte, b'\r' | b'\n') && digits > 0 {
            any = true;
            let whole = digits % 2 == 0 && digits / 2 <= command.len();
            match if whole { card.pass(&command[..digits / 2]) } else { Err(Fault::Strange) } {
                Ok(answer) => answer.iter().for_each(|b| _ = write!(Usb, "{b:02x}")),
                Err(why) => _ = write!(Usb, "error {why:?}"),
            }
            let _ = write!(Usb, "\r\n");
            digits = 0;
            last = clock();
        }
    }
    any
}
