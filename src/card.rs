//! Talks to a SIM card or an eSIM chip (eUICC) over its contacts: ISO 7816-3
//! with protocol T=0, TS 102 221, TS 31.102 and, for the chip's own number,
//! SGP.22. Needs no radio.
//!
//! The key never leaves the card. It is given the network's challenge and
//! works out the answers, see [`Card::authenticate`].

use crate::phy::sib1::Network;

/// The wires to the card, one character at a time.
pub trait Contacts {
    /// Resets the card. What it says next is its answer to the reset.
    fn reset(&mut self);
    /// Sends a character. `None` if the card did not take it.
    fn send(&mut self, byte: u8) -> Option<()>;
    /// The next character. `None` if none came in time, or only broken ones.
    fn receive(&mut self) -> Option<u8>;
}

/// Why the card did not do it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Nothing came back: no card, or a wire is loose.
    Silent,
    /// It answers in a way that is not supported here.
    Strange,
    /// It wants its PIN first. That is never sent from here.
    Pin,
    /// It has no profile of a network.
    Empty,
    /// The challenge does not come from the card's own network.
    NotOurs,
    /// It refused, with this status.
    Refused(u16),
}

/// What the card makes of a challenge. Has no `Debug`, as it is secret.
pub enum Answer {
    /// The network is the right one.
    Right {
        /// Proof that the card knows the key, and how long it is.
        response: ([u8; 16], usize),
        /// Key for encryption.
        cipher: [u8; 16],
        /// Key for integrity.
        integrity: [u8; 16],
    },
    /// The challenge is an old one; this tells the network where to go on.
    Again([u8; 14]),
}

/// The most that comes back at once, with its status.
pub const LONGEST: usize = 258;

/// The program for subscribers of networks since 3G starts with this.
const USIM: [u8; 7] = [0xa0, 0, 0, 0, 0x87, 0x10, 0x02];
/// The program that manages the profiles of an eSIM chip.
const MANAGER: [u8; 16] = [0xa0, 0, 0, 5, 0x59, 0x10, 0x10, 0xff, 0xff, 0xff, 0xff, 0x89, 0, 0, 1, 0];
/// Files: list of programs, number of the card, identity, and its network's
/// digits.
const PROGRAMS: u16 = 0x2f00;
const NUMBER: u16 = 0x2fe2;
const IDENTITY: u16 = 0x6f07;
const ADMINISTRATION: u16 = 0x6fad;

/// A card that has been reset.
#[derive(Debug)]
pub struct Card<C> {
    contacts: C,
    buffer: [u8; LONGEST],
}

impl<C: Contacts> Card<C> {
    /// Resets the card and reads what it can do.
    pub fn start(mut contacts: C) -> Result<Self, (Fault, C)> {
        contacts.reset();
        match greeting(&mut contacts) {
            Ok(()) => Ok(Self { contacts, buffer: [0; LONGEST] }),
            Err(why) => Err((why, contacts)),
        }
    }

    /// Gives the wires back.
    pub fn end(self) -> C {
        self.contacts
    }

    /// Passes a command (APDU) on as it is and gives back what comes, the
    /// status last. For programs that manage profiles.
    pub fn pass(&mut self, command: &[u8]) -> Result<&[u8], Fault> {
        let (got, status) = self.transfer(command)?;
        self.buffer[got..got + 2].copy_from_slice(&status.to_be_bytes());
        Ok(&self.buffer[..got + 2])
    }

    /// One command, one answer: its length and the status.
    fn transfer(&mut self, command: &[u8]) -> Result<(usize, u16), Fault> {
        let (head, rest) = command.split_first_chunk::<4>().ok_or(Fault::Strange)?;
        // What the fifth byte says is either how much is sent or how much is
        // wanted. What is wanted after sending is not said in this protocol.
        let (length, data) = match rest {
            [] => (0, &[][..]),
            &[wanted] => (wanted, &[][..]),
            [length, data @ ..] => {
                let data = data.get(..*length as usize).filter(|d| !d.is_empty() && command.len() <= 6 + d.len());
                (*length, data.ok_or(Fault::Strange)?)
            }
        };
        let wanted = match rest {
            [0] => 256,
            &[wanted] => wanted as usize,
            _ => 0,
        };
        let io = &mut self.contacts;
        for &byte in head.iter().chain(&[length]) {
            io.send(byte).ok_or(Fault::Silent)?;
        }
        let (mut sent, mut got) = (0, 0);
        loop {
            let said = io.receive().ok_or(Fault::Silent)?;
            // How many characters go over at once: all, or one.
            let count = match said {
                // It needs more time.
                0x60 => continue,
                _ if said == head[1] => usize::MAX,
                _ if said == !head[1] => 1,
                0x61..=0x6f | 0x90..=0x9f => {
                    let second = io.receive().ok_or(Fault::Silent)?;
                    return Ok((got, u16::from_be_bytes([said, second])));
                }
                _ => return Err(Fault::Strange),
            };
            if data.is_empty() {
                if got == wanted {
                    return Err(Fault::Strange);
                }
                for _ in 0..count.min(wanted - got) {
                    self.buffer[got] = io.receive().ok_or(Fault::Silent)?;
                    got += 1;
                }
            } else {
                if sent == data.len() {
                    return Err(Fault::Strange);
                }
                for &byte in &data[sent..sent + count.min(data.len() - sent)] {
                    io.send(byte).ok_or(Fault::Silent)?;
                    sent += 1;
                }
            }
        }
    }

    /// Sends a command, fetches all of its answer and has the card's status
    /// say that it worked.
    fn ask(&mut self, command: &[u8]) -> Result<&[u8], Fault> {
        let (mut got, mut status) = self.transfer(command)?;
        for _ in 0..2 {
            let mut again = [0; 5];
            match status >> 8 {
                // Something is there to be fetched.
                0x61 => again = [0, 0xc0, 0, 0, status as u8],
                // It was asked for too much or too little.
                0x6c => {
                    again[..4].copy_from_slice(&command[..4]);
                    again[4] = status as u8;
                }
                _ => break,
            }
            (got, status) = self.transfer(&again)?;
        }
        match status {
            0x9000 | 0x9100..=0x91ff => Ok(&self.buffer[..got]),
            0x6982 => Err(Fault::Pin),
            0x9862 => Err(Fault::NotOurs),
            _ => Err(Fault::Refused(status)),
        }
    }

    fn select_file(&mut self, file: u16) -> Result<(), Fault> {
        let [a, b] = file.to_be_bytes();
        self.ask(&[0, 0xa4, 0, 4, 2, a, b]).map(|_| ())
    }

    fn select_program(&mut self, name: &[u8]) -> Result<(), Fault> {
        let mut command = [0; 21];
        command[..5].copy_from_slice(&[0, 0xa4, 4, 4, name.len() as u8]);
        command.get_mut(5..5 + name.len()).ok_or(Fault::Strange)?.copy_from_slice(name);
        self.ask(&command[..5 + name.len()]).map(|_| ())
    }

    /// The number of the card or profile (ICCID): 20 digits, the last of which
    /// may be missing (15).
    pub fn number(&mut self) -> Result<[u8; 20], Fault> {
        self.select_file(0x3f00)?;
        self.select_file(NUMBER)?;
        let n = self.ask(&[0, 0xb0, 0, 0, 10])?;
        let n = n.first_chunk::<10>().ok_or(Fault::Strange)?;
        Ok(core::array::from_fn(|i| n[i / 2] >> (4 * (i % 2)) & 15))
    }

    /// The number of an eSIM chip (EID), which it has even without a profile.
    pub fn chip(&mut self) -> Result<[u8; 16], Fault> {
        self.select_program(&MANAGER)?;
        match self.ask(&[0x80, 0xe2, 0x91, 0, 6, 0xbf, 0x3e, 3, 0x5c, 1, 0x5a])? {
            [0xbf, 0x3e, 18, 0x5a, 16, id @ ..] => id.try_into().map_err(|_| Fault::Strange),
            _ => Err(Fault::Strange),
        }
    }

    /// Selects the subscriber's program and reads the network it belongs to.
    /// The number of the subscriber is left out on purpose.
    pub fn home(&mut self) -> Result<Network, Fault> {
        self.select_file(0x3f00)?;
        self.select_file(PROGRAMS)?;
        let mut name = ([0; 16], 0);
        for record in 1..=16 {
            let line = match self.ask(&[0, 0xb2, record, 4, 0]) {
                Ok(line) => line,
                Err(Fault::Refused(0x6a83)) => break,
                Err(why) => return Err(why),
            };
            if let [0x61, _, 0x4f, length, rest @ ..] = line {
                if let Some(id) = rest.get(..*length as usize).filter(|id| id.starts_with(&USIM) && id.len() <= 16) {
                    name.0[..id.len()].copy_from_slice(id);
                    name.1 = id.len();
                    break;
                }
            }
        }
        if name.1 == 0 {
            return Err(Fault::Empty);
        }
        self.select_program(&name.0[..name.1])?;
        self.select_file(ADMINISTRATION)?;
        // Some cards do not say how long the network's code is.
        let three = matches!(self.ask(&[0, 0xb0, 0, 0, 0])?, [_, _, _, l, ..] if l & 15 == 3);
        self.select_file(IDENTITY)?;
        let i = self.ask(&[0, 0xb0, 0, 0, 9])?;
        let i = i.first_chunk::<9>().ok_or(Fault::Strange)?;
        // A length and half a byte come first.
        let digit = |n: usize| (i[1 + (n + 1) / 2] >> (4 * ((n + 1) % 2)) & 15) as u16;
        if (0..5 + three as usize).any(|n| digit(n) > 9) {
            return Err(Fault::Strange);
        }
        let two = 10 * digit(3) + digit(4);
        Ok(Network {
            mcc: 100 * digit(0) + 10 * digit(1) + digit(2),
            mnc: if three { 10 * two + digit(5) } else { two },
            three,
        })
    }

    /// Has the card answer a network's challenge (RAND and AUTN). Works after
    /// [`Card::home`].
    pub fn authenticate(&mut self, challenge: &[u8; 16], token: &[u8; 16]) -> Result<Answer, Fault> {
        let mut command = [0; 39];
        command[..6].copy_from_slice(&[0, 0x88, 0, 0x81, 34, 16]);
        command[6..22].copy_from_slice(challenge);
        command[22] = 16;
        command[23..].copy_from_slice(token);
        let got = self.ask(&command)?;
        let answer = parse(got).ok_or(Fault::Strange);
        // Nothing secret is to stay behind.
        self.buffer.fill(0);
        answer
    }
}

fn parse(got: &[u8]) -> Option<Answer> {
    let (&kind, rest) = got.split_first()?;
    let (&length, rest) = rest.split_first()?;
    let (first, rest) = rest.split_at_checked(length as usize)?;
    match kind {
        0xdb => {
            let mut response = [0; 16];
            response.get_mut(..first.len())?.copy_from_slice(first);
            let [16, rest @ ..] = rest else { return None };
            let (cipher, rest) = rest.split_first_chunk::<16>()?;
            let [16, rest @ ..] = rest else { return None };
            let integrity = rest.first_chunk::<16>()?;
            Some(Answer::Right { response: (response, first.len()), cipher: *cipher, integrity: *integrity })
        }
        0xdc => Some(Answer::Again(first.try_into().ok()?)),
        _ => None,
    }
}

/// Reads the answer to a reset. Goes on only with cards that start with T=0
/// at the usual speed.
fn greeting(io: &mut impl Contacts) -> Result<(), Fault> {
    let mut next = || io.receive().ok_or(Fault::Silent);
    // The other way of coding characters is not supported.
    if next()? != 0x3b {
        return Err(Fault::Strange);
    }
    let first = next()?;
    let mut check = first;
    let (mut present, mut protocol, mut group, mut checked) = (first >> 4, None, 1, false);
    while present != 0 {
        let mut more = 0;
        for place in 0..4 {
            if present >> place & 1 == 0 {
                continue;
            }
            let byte = next()?;
            check ^= byte;
            match (group, place) {
                // It insists on a speed of its own.
                (2, 0) => return Err(Fault::Strange),
                (_, 3) => {
                    more = byte >> 4;
                    // The first is what the card starts with.
                    protocol.get_or_insert(byte & 15);
                    // With any other than T=0 a checksum ends it.
                    checked |= byte & 15 != 0;
                }
                _ => {}
            }
        }
        present = more;
        group += 1;
    }
    for _ in 0..first & 15 {
        check ^= next()?;
    }
    if checked && check != next()? || protocol.unwrap_or(0) != 0 {
        return Err(Fault::Strange);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::milenage;
    use std::collections::VecDeque;
    use std::vec::Vec;

    /// A card as it looks from its contacts. Has the keys of TS 35.208, test
    /// set 1, and a made-up identity in the test network 001-01.
    struct Fake {
        out: VecDeque<u8>,
        heard: Vec<u8>,
        ready: Vec<u8>,
        file: u16,
        profile: bool,
    }

    const KEY: u128 = 0x465b5ce8b199b49faa5f0a2ee238a6bc;
    const OPERATOR: u128 = 0xcd63cb71954a9f4e48a5994e37a02baf;

    impl Fake {
        fn new(profile: bool) -> Self {
            Self { out: VecDeque::new(), heard: Vec::new(), ready: Vec::new(), file: 0, profile }
        }

        /// Whether the command brings data with it.
        fn brings(ins: u8) -> bool {
            matches!(ins, 0xa4 | 0x88 | 0xe2)
        }

        fn status(&mut self, s: u16) {
            self.out.extend(s.to_be_bytes());
        }

        fn give(&mut self, all: &[u8]) {
            let wanted = self.heard[4] as usize;
            if wanted != all.len() {
                return self.status(0x6c00 | all.len() as u16);
            }
            // Asks for time first.
            self.out.push_back(0x60);
            self.out.push_back(self.heard[1]);
            self.out.extend(all);
            self.status(0x9000);
        }

        fn act(&mut self) {
            let data = self.heard[5..].to_vec();
            match self.heard[1] {
                0xa4 if self.heard[2] == 4 => {
                    let known = data == MANAGER || self.profile && data.starts_with(&USIM) && data.len() == 16;
                    self.ready = vec![0x62, 0];
                    self.status(if known { 0x6102 } else { 0x6a82 });
                }
                0xa4 => {
                    self.file = u16::from_be_bytes([data[0], data[1]]);
                    self.ready = vec![0x62, 0];
                    self.status(0x6102);
                }
                0xc0 => {
                    let all = core::mem::take(&mut self.ready);
                    self.give(&all);
                }
                0xb2 if self.profile && self.heard[2] == 1 => {
                    let mut line = vec![0x61, 18, 0x4f, 16];
                    line.extend(USIM);
                    line.extend([0xff; 9]);
                    line.extend([0xff; 6]);
                    self.give(&line);
                }
                0xb2 => self.status(0x6a83),
                0xb0 => match self.file {
                    NUMBER => self.give(&[0x98, 0x94, 0x10, 0, 0, 0, 0, 0, 0x10, 0xf2]),
                    ADMINISTRATION => self.give(&[0, 0, 0, 2]),
                    IDENTITY => self.give(&[8, 0x09, 0x10, 0x10, 0x32, 0x54, 0x76, 0x98, 0x10]),
                    _ => self.status(0x6a82),
                },
                0xe2 => {
                    self.ready = vec![0xbf, 0x3e, 18, 0x5a, 16];
                    self.ready.extend([0x89; 16]);
                    self.status(0x6115);
                }
                0x88 => {
                    let token = &data[18..];
                    let a = milenage::answer(
                        &KEY.to_be_bytes(),
                        &OPERATOR.to_be_bytes(),
                        data[1..17].try_into().unwrap(),
                        |mask| core::array::from_fn(|i| token[i] ^ mask[i]),
                        [token[6], token[7]],
                    );
                    if a.proof != token[8..] {
                        return self.status(0x9862);
                    }
                    self.ready = vec![0xdb, 8];
                    self.ready.extend(a.response);
                    self.ready.push(16);
                    self.ready.extend(a.cipher);
                    self.ready.push(16);
                    self.ready.extend(a.integrity);
                    self.status(0x6100 | self.ready.len() as u16);
                }
                _ => self.status(0x6d00),
            }
        }
    }

    impl Contacts for Fake {
        fn reset(&mut self) {
            self.out.clear();
            self.heard.clear();
            // T=0, then T=15 with a voltage, two characters of its own.
            let body = [0x92, 0x96, 0x80, 0x1f, 0xc6, 1, 2];
            self.out.push_back(0x3b);
            self.out.extend(body);
            self.out.push_back(body.iter().fold(0, |a, b| a ^ b));
        }

        fn send(&mut self, byte: u8) -> Option<()> {
            assert!(self.out.is_empty(), "both talk at once");
            self.heard.push(byte);
            let head = &self.heard;
            if head.len() < 5 {
                return Some(());
            }
            let length = if Self::brings(head[1]) { head[4] as usize } else { 0 };
            if head.len() == 5 + length {
                self.act();
                self.heard.clear();
            } else if head[1] == 0x88 {
                // This one takes its data one at a time.
                self.out.push_back(!0x88);
            } else if head.len() == 5 {
                self.out.push_back(head[1]);
            }
            Some(())
        }

        fn receive(&mut self) -> Option<u8> {
            self.out.pop_front()
        }
    }

    fn start(profile: bool) -> Card<Fake> {
        Card::start(Fake::new(profile)).map_err(|(why, _)| why).unwrap()
    }

    #[test]
    fn reads_a_card() {
        let mut card = start(true);
        assert_eq!(card.number().unwrap()[..6], [8, 9, 4, 9, 0, 1]);
        assert_eq!(card.home(), Ok(Network { mcc: 1, mnc: 1, three: false }));
        assert_eq!(card.chip(), Ok([0x89; 16]));
    }

    #[test]
    fn answers_a_challenge() {
        let mut card = start(true);
        card.home().unwrap();
        let challenge = 0x23553cbe9637a89d218ae64dae47bf35u128.to_be_bytes();
        // Hidden number, field and proof of the standard's test set.
        let mut token = [0; 16];
        let (number, mask) = ([0xff, 0x9b, 0xb4, 0xd0, 0xb6, 0x07], [0xaa, 0x68, 0x9c, 0x64, 0x83, 0x70]);
        (0..6).for_each(|i| token[i] = number[i] ^ mask[i]);
        token[6..8].copy_from_slice(&[0xb9; 2]);
        token[8..].copy_from_slice(&0x4a9ffac354dfafb3u64.to_be_bytes());
        let Ok(Answer::Right { response, cipher, integrity }) = card.authenticate(&challenge, &token) else {
            panic!("no answer")
        };
        assert_eq!(response.0[..response.1], 0xa54211d5e3ba50bfu64.to_be_bytes());
        assert_eq!(cipher, 0xb40ba9a3c58b2a05bbf0d987b21bf8cbu128.to_be_bytes());
        assert_eq!(integrity, 0xf769bcd751044604127672711c6d3441u128.to_be_bytes());
        assert_eq!(card.buffer, [0; LONGEST]);
        // A made-up one is refused.
        assert!(matches!(card.authenticate(&challenge, &[7; 16]), Err(Fault::NotOurs)));
    }

    #[test]
    fn knows_an_empty_chip_and_a_missing_one() {
        let mut card = start(false);
        assert_eq!(card.home(), Err(Fault::Empty));
        assert_eq!(card.chip(), Ok([0x89; 16]));
        struct Nothing;
        impl Contacts for Nothing {
            fn reset(&mut self) {}
            fn send(&mut self, _: u8) -> Option<()> {
                Some(())
            }
            fn receive(&mut self) -> Option<u8> {
                None
            }
        }
        assert!(matches!(Card::start(Nothing), Err((Fault::Silent, _))));
    }

    #[test]
    fn passes_commands_on() {
        let mut card = start(true);
        assert_eq!(card.pass(&[0, 0xa4, 0, 4, 2, 0x3f, 0]), Ok(&[0x61, 2][..]));
        assert_eq!(card.pass(&[0, 0xc0, 0, 0, 2]), Ok(&[0x62, 0, 0x90, 0][..]));
        assert_eq!(card.pass(&[0, 0xa4, 0, 4, 9, 1]), Err(Fault::Strange));
        assert_eq!(card.pass(&[0]), Err(Fault::Strange));
    }
}
