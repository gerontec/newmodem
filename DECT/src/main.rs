//! The PC's side of the DECT programs on the ESP32-S3: watches the band, reads
//! control fields, and has the board call the base of our own DECT-like link.
use std::io::{ErrorKind, Read, Write};
use std::time::{Duration, Instant};

type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
type Port = Box<dyn serialport::SerialPort>;

const HELP: &str = "newmodem-dect listen SECONDS --port PORT [--gain 48 | --gain 284868]   bursts at 1880 to 1900 MHz; receives only
newmodem-dect decode SECONDS --port PORT [--gain 48]                  control fields, no speech; receives only
newmodem-dect call SECONDS --port PORT                                the link to our own base at 2403 MHz; transmits
SECONDS: 1 to 300";

fn open(port: &str) -> Res<Port> {
    let mut s = serialport::new(port, 115_200).timeout(Duration::from_millis(50)).open()?;
    // In this order, or the board is reset.
    s.write_request_to_send(false)?;
    s.write_data_terminal_ready(false)?;
    std::thread::sleep(Duration::from_millis(100));
    s.clear(serialport::ClearBuffer::Input)?;
    Ok(s)
}

/// Lines from the board until `each` returns true, or for `limit`. Gives `order`
/// until something with `mark` comes back: the board listens only now and then.
fn talk(s: &mut Port, order: &str, mark: &str, limit: Duration, mut each: impl FnMut(&str) -> bool) -> Res<()> {
    let (begun, mut asked, mut seen, mut buf) = (Instant::now(), None::<Instant>, false, Vec::new());
    while begun.elapsed() < limit + if seen { Duration::ZERO } else { Duration::from_secs(60) } {
        if !seen && asked.is_none_or(|t| t.elapsed() > Duration::from_secs(15)) {
            s.write_all(format!("{order}\n").as_bytes())?;
            asked = Some(Instant::now());
        }
        let mut b = [0; 4096];
        match s.read(&mut b) {
            Ok(n) => buf.extend(&b[..n]),
            Err(e) if e.kind() == ErrorKind::TimedOut => {}
            Err(e) => return Err(e.into()),
        }
        while let Some(n) = buf.iter().position(|&b| b == b'\n') {
            let line = String::from_utf8_lossy(&buf.drain(..=n).collect::<Vec<_>>()).trim().to_string();
            let Some(i) = line.find(mark) else { continue };
            seen = true;
            if each(&line[i + mark.len()..]) {
                return Ok(());
            }
        }
    }
    if seen { Ok(()) } else { Err("the board does not answer".into()) }
}

/// What a control field says (header of 8 bits, message of 40), after EN 300 175-3.
fn meaning(base: bool, bits: u64) -> String {
    let t = bits & 0xff_ffff_ffff;
    let nibble = |n: u32| t >> (36 - 4 * n) & 15;
    let mac = || match nibble(0) {
        0 | 1 => format!("connection control, command {}", nibble(1)),
        3 => "quality report".into(),
        5 => format!(
            "ENCRYPTION {} {}",
            ["start", "stop", "command 2", "command 3"][(nibble(1) >> 2) as usize],
            ["request", "confirm", "grant", "step 3"][(nibble(1) & 3) as usize]
        ),
        n => format!("MAC control, kind {n}"),
    };
    match (bits >> 45 & 7, base) {
        (0 | 1, _) => "signalling (not evaluated)".into(),
        (2 | 3, _) => "identity of the base".into(),
        (4, _) if nibble(0) == 3 => {
            let yes = |a: u32| if t >> (47 - a) & 1 != 0 { "yes" } else { "no" };
            format!("capabilities: authentication required {}, standard encryption supported {}", yes(36), yes(37))
        }
        (4, _) => format!("system information, kind {}", nibble(0)),
        (7, true) => "paging".into(),
        (6, _) | (7, false) => mac(),
        (n, _) => format!("reserved ({n})"),
    }
}

/// A line of the decoder in words. `sides` keeps who is a base.
fn decoded(l: &str, sides: &mut Vec<(u32, bool)>) -> Option<String> {
    let v = |key: &str| l.split_whitespace().find_map(|w| w.strip_prefix(key)?.strip_prefix('='));
    let n = |key: &str| v(key)?.parse::<u32>().ok();
    let side = |b| if b { "base" } else { "phone" };
    if let Some(i) = n("track") {
        let base = n("base")? == 1;
        sides.push((i, base));
        let mhz = 1897.344 - 1.728 * f64::from(n("c")?);
        return Some(format!("sender {i}: {} at {mhz:.3} MHz, {} read, {} not readable, {} not listened to", side(base), n("heard")?, n("lost")?, n("skipped")?));
    }
    let i = n("msg")?;
    let base = sides.iter().find(|s| s.0 == i)?.1;
    let bits = u64::from_str_radix(v("bits")?, 16).ok()?;
    Some(format!("  {:6.2} s  sender {i} {:5} {:4}x  {bits:012x}  {}", f64::from(n("first")?) / 1e3, side(base), n("n")?, meaning(base, bits)))
}

fn main() -> Res<()> {
    let (mut args, mut rest, mut port, mut gain) = (std::env::args().skip(1), vec![], None, "48".to_string());
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a}: value missing"));
        match a.as_str() {
            "--port" => port = Some(value()?),
            "--gain" => gain = value()?,
            _ => rest.push(a),
        }
    }
    let seconds = rest.get(1).and_then(|s| s.parse::<u64>().ok()).filter(|s| (1..=300).contains(s));
    let (Some(command), Some(seconds), Some(port)) = (rest.first(), seconds, port) else {
        println!("{HELP}");
        return Ok(());
    };
    if !matches!(gain.len(), 2 | 6) || !gain.bytes().all(|b| b.is_ascii_digit()) {
        return Err("--gain: 20 to 78, or three in turn: 284868".into());
    }
    let mut s = open(&port)?;
    let limit = Duration::from_secs(seconds);
    match command.as_str() {
        "listen" => {
            let mut end = None::<Instant>;
            talk(&mut s, &format!("dect {gain}"), "dect: ", limit + Duration::from_secs(60), |l| {
                println!("{l}");
                *end.get_or_insert_with(|| Instant::now() + limit) < Instant::now()
            })?;
            s.write_all(b"\n")?;
        }
        "decode" => {
            talk(&mut s, &format!("dect {gain}"), "dect: ", Duration::from_secs(60), |l| l.starts_with("second"))?;
            let mut sides = vec![];
            talk(&mut s, &format!("decode {seconds}"), "decode: ", limit + Duration::from_secs(30), |l| {
                println!("{}", decoded(l, &mut sides).unwrap_or(l.into()));
                l.starts_with("done")
            })?;
            s.write_all(b"\n")?;
        }
        "call" => talk(&mut s, &format!("dectcall {seconds}"), "dectcall: ", limit + Duration::from_secs(60), |l| {
            println!("{l}");
            l == "end"
        })?,
        _ => println!("{HELP}"),
    }
    s.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explains_messages() {
        assert_eq!(meaning(false, 0xc0_50_0000_0000), "ENCRYPTION start request");
        assert_eq!(meaning(true, 0xc0_52_0000_0000), "ENCRYPTION start grant");
        assert!(meaning(true, 0x80_30_0000_0400).ends_with("supported yes"));
        let mut s = vec![];
        assert!(decoded("track=0 c=4 base=1 first=5 last=9990 heard=90 lost=10 skipped=0", &mut s).unwrap().contains("base at 1890.432"));
        assert!(decoded("msg=0 first=5 n=3 bits=600000007e58", &mut s).unwrap().contains("identity"));
    }
}
