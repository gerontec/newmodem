//! air: show the light aircraft that the Pico hears on 868 MHz.
//!
//! air [PORT]      reads the lines of the Pico from a serial port, or a log from standard input
//! air serve DB.CNF LAT,LON
//!                 service: takes the lines of the roof gateway from UDP port 1704, writes
//!                 them to the MariaDB table lora_airplain, compares them with public flight
//!                 data and shows a report on http port 8097. LAT,LON: the receiver
mod api;
mod decode;
mod map;
mod parity;
mod net;
mod serve;

use decode::{decode, fanet, Packet};
use std::{fs::File, io::{stdin, BufRead, BufReader, Read}, process::Command};

fn time() -> String {
    Command::new("date").arg("+%F %T").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

fn hex(s: &str) -> Option<Vec<u8>> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()).collect()
}

/// One line from a receiver: "PK name kHz dBm hex".
pub struct Heard { pub mhz: f64, pub dbm: i32, pub packet: Packet }

/// None for a packet that fails its check.
fn parse(line: &str) -> Option<Heard> {
    let f: Vec<&str> = line.split_whitespace().collect();
    let [_, name, khz, dbm, data] = f[..] else { return None };
    Some(Heard {
        mhz: khz.parse::<f64>().ok()? / 1000.0,
        dbm: dbm.parse().ok()?,
        packet: if name == "FANET" { fanet(&hex(data)?)? } else { decode(name, hex(data)?.get(6..)?)? },
    })
}

fn show(h: &Heard) -> String {
    let head = format!("{:.1} MHz {} dBm", h.mhz, h.dbm);
    match &h.packet {
        Packet::Flarm { address } => format!("FLARM  {head}  {address:06X}, checksum correct, content encrypted"),
        Packet::Other { system, address } => format!("{system:<6} {head}  {address:06X}  no position in this packet"),
        Packet::Position(p) => format!("{:<6} {head}  {:06X} {}  {:.5} {:.5}  {}  {:.0} km/h  {:.0} deg{}",
            p.system, p.address, p.kind, p.lat, p.lon, p.alt_m.map_or("on the ground".into(), |a| format!("{a} m")), p.speed_kmh, p.track_deg,
            p.climb_ms.map(|c| format!("  {c:+.1} m/s")).unwrap_or_default()),
    }
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "serve") && args.len() == 4 {
        return serve::run(&args[2], &args[3]);
    }
    let port = args.get(1).cloned();
    let input: Box<dyn Read> = match &port {
        Some(p) => {
            Command::new("stty").args(["-F", p, "raw", "-echo"]).status()?;
            Box::new(File::open(p)?)
        }
        None => Box::new(stdin()),
    };
    let (mut good, mut bad) = (0, 0);
    for line in BufReader::new(input).split(b'\n') {
        let line = String::from_utf8_lossy(&line?).trim().to_string();
        let Some(i) = line.find("PK ") else { continue };
        if line[i..].starts_with("PK noise") { continue; }
        let t = if port.is_some() { time() } else { line[..i].trim().to_string() };
        match parse(&line[i..]) {
            Some(h) => { good += 1; println!("{t} {}", show(&h)); }
            None => { bad += 1; println!("{t} {}  damaged", line[i..].split_whitespace().skip(1).take(3).collect::<Vec<_>>().join(" ")); }
        }
    }
    println!("{good} packets correct, {bad} damaged");
    Ok(())
}
