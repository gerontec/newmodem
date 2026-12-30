//! The PC's side of the private link between two ESP32-S3: writes the settings
//! into the cell's image, and has the phone attach, test and detach, over and
//! over, with a log.
mod settings;

use std::io::{ErrorKind, Read, Write};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
type Port = Box<dyn serialport::SerialPort>;

const HELP: &str = "newmodem-link image IN OUT [--conf FILE]   writes the settings into the cell's image; nothing is built
newmodem-link run [ROUNDS] --port PORT [--conf FILE] [--log FILE]
                                           attach, speed test, detach, start over (0 rounds: until told otherwise)
Without a file, or without a line in it, the built-in values are used. The phone is given the file
anew before each round. `link = off` in it ends the loop: the cell is sent home in the next free slot.";

struct Options {
    rest: Vec<String>,
    conf: Option<String>,
    port: Option<String>,
    log: Option<String>,
}

fn main() -> Res<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let mut o = Options { rest: vec![], conf: None, port: None, log: None };
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a}: value missing"));
        match a.as_str() {
            "--conf" => o.conf = Some(value()?),
            "--port" => o.port = Some(value()?),
            "--log" => o.log = Some(value()?),
            _ => o.rest.push(a),
        }
    }
    match command.as_str() {
        "image" => image(&o),
        "run" => run(&o),
        _ => {
            println!("{HELP}");
            Ok(())
        }
    }
}

/// The file's text, nothing if there is none.
fn conf(o: &Options) -> Res<String> {
    let Some(path) = &o.conf else { return Ok(String::new()) };
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        r => r.map_err(|e| format!("{path}: {e}").into()),
    }
}

fn image(o: &Options) -> Res<()> {
    let [from, to] = &o.rest[..] else { return Err(HELP.into()) };
    let conf = conf(o)?;
    let mut set = settings::settings(&conf)?;
    set.retain(|(k, _)| k != "seconds");
    if let Some(x) = settings::value(&conf, "cell_xtal") {
        set.push(("xtal".into(), x));
    }
    // Challenges must not repeat, so they count on from the time of day.
    set.push(("sequence".into(), SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs().to_string()));
    let mut image = std::fs::read(from)?;
    settings::patch(&mut image, &set)?;
    Ok(std::fs::write(to, image)?)
}

fn open(o: &Options) -> Res<Port> {
    let port = o.port.as_ref().ok_or("--port is missing")?;
    let mut s = serialport::new(port, 115_200).timeout(Duration::from_millis(50)).open()?;
    // In this order, or the board is reset.
    s.write_request_to_send(false)?;
    s.write_data_terminal_ready(false)?;
    std::thread::sleep(Duration::from_millis(100));
    s.clear(serialport::ClearBuffer::Input)?;
    Ok(s)
}

fn read_some(s: &mut Port, buf: &mut Vec<u8>) -> Res<()> {
    let mut b = [0; 4096];
    match s.read(&mut b) {
        Ok(n) => buf.extend(&b[..n]),
        Err(e) if e.kind() == ErrorKind::TimedOut => {}
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

/// Gives the phone a setting, which it confirms. In the middle of its list of
/// cells it looks for orders only now and then.
fn tell(s: &mut Port, key: &str, value: &str) -> Res<()> {
    for _ in 0..4 {
        s.write_all(format!("set {key}={value}\n").as_bytes())?;
        let (t, mut buf) = (Instant::now(), Vec::new());
        while t.elapsed() < Duration::from_secs(5) {
            read_some(s, &mut buf)?;
            let text = String::from_utf8_lossy(&buf);
            if text.contains(&format!("scan: set {key} ok")) {
                return Ok(());
            }
            if text.contains(&format!("scan: set {key} refused")) {
                return Err(format!("the phone refuses {key} = {value}").into());
            }
        }
    }
    Err(format!("the phone does not confirm {key}").into())
}

/// The number behind `key`.
fn number(l: &str, key: &str) -> Option<f64> {
    let r = l.split_once(key)?.1;
    r.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).next()?.parse().ok()
}

/// What the phone reports, by how the line begins.
const EVENTS: [(&str, &str); 9] = [
    ("cell 500", "found"), ("cell sent", "cell sent home"), ("TAC", "checked"), ("attached", "attached"), ("detached", "detached"),
    ("failed", "failed"), ("block lost", "lost"), ("making", "arithmetic"), ("received", "level"),
];

fn run(o: &Options) -> Res<()> {
    let rounds: u32 = o.rest.first().map_or(Ok(0), |s| s.parse())?;
    let mut log = match &o.log {
        Some(path) => Some(std::fs::OpenOptions::new().create(true).append(true).open(path)?),
        None => None,
    };
    if let Some(f) = log.as_mut().filter(|f| f.metadata().is_ok_and(|m| m.len() == 0)) {
        f.write_all(b"unix_time,round,event,down_kbit_s,up_kbit_s,down_right,up_right,down_snr_db,up_snr_db,text\n")?;
    }
    let off = || conf(o).is_ok_and(|c| settings::value(&c, "link").as_deref() == Some("off"));
    let mut s = open(o)?;
    let (mut round, mut stopped) = (0, false);
    while (rounds == 0 || round < rounds) && !stopped {
        round += 1;
        let set = settings::settings(&conf(o)?)?;
        let seconds = settings::seconds(&set);
        for (k, v) in &set {
            tell(&mut s, k, v)?;
        }
        s.write_all(b"link\n")?;
        let mut note = |event: &str, values: &str, text: &str| -> Res<()> {
            let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
            let line = format!("{now},{round},{event},{values},{}\n", text.replace(',', ";"));
            print!("{line}");
            log.as_mut().map_or(Ok(()), |f| f.write_all(line.as_bytes()))?;
            Ok(())
        };
        const NONE: &str = ",,,,,";
        let (t, mut buf, mut down) = (Instant::now(), Vec::new(), None);
        let (mut sum, mut blocks, mut lost, mut good, mut home) = ([0.0; 2], 0, 0, false, false);
        'round: loop {
            if !stopped && off() {
                // Passed on in the next free slot, after the block that is on.
                stopped = true;
                s.write_all(b"quit\n")?;
                note("stop", NONE, "link = off")?;
            }
            if t.elapsed() > Duration::from_secs(seconds as u64 + 90) {
                note("failed", NONE, "the phone does not answer")?;
                break;
            }
            read_some(&mut s, &mut buf)?;
            while let Some(n) = buf.iter().position(|&b| b == b'\n') {
                let line = String::from_utf8_lossy(&buf.drain(..=n).collect::<Vec<_>>()).trim().to_string();
                let Some((_, l)) = line.split_once("scan: link ") else { continue };
                let values = || Some((number(l, ", ")?, number(l, ": ")?, number(l, "SNR ")?));
                if l.starts_with("down:") {
                    down = values();
                } else if l.starts_with("up:") {
                    if let (Some(d), Some(u)) = (down.take(), values()) {
                        blocks += 1;
                        sum = [sum[0] + d.0, sum[1] + u.0];
                        note("test", &format!("{},{},{},{},{},{}", d.0, u.0, d.1, u.1, d.2, u.2), "")?;
                    }
                } else if l.starts_with("end") {
                    let n = f64::from(blocks.max(1));
                    note("mean", &format!("{:.0},{:.0},,,,", sum[0] / n, sum[1] / n), &format!("{blocks} blocks, {lost} lost"))?;
                    if !stopped || home {
                        break 'round;
                    }
                } else if let Some((_, event)) = EVENTS.iter().find(|e| l.starts_with(e.0)) {
                    home |= l.starts_with("cell sent");
                    lost += l.starts_with("block lost") as u32;
                    good |= l.starts_with("attached");
                    note(event, NONE, l)?;
                }
            }
        }
        if !good {
            // No cell there: do not hurry.
            std::thread::sleep(Duration::from_secs(5));
        }
    }
    Ok(())
}
