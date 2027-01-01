//! Public flight data for comparison: the live feed of the Open Glider Network and
//! adsb.lol. Only aircraft that we heard ourselves are looked up.
use std::{collections::{HashMap, HashSet, VecDeque}, io::{BufRead, BufReader, Write}, net::{TcpStream, ToSocketAddrs}, process::Command, sync::Mutex, thread, time::{Duration, SystemTime, UNIX_EPOCH}};

#[derive(Clone)]
pub struct Fix { pub t: f64, pub source: &'static str, pub name: String, pub model: String, pub lat: f64, pub lon: f64, pub alt_m: f64, pub kmh: f64, pub track: f64, pub kind: &'static str,
    /// Heard by OGN on 868 MHz, so we could have heard it too
    pub on_868: bool,
    /// ADS-B on 1090 MHz, received by OGN
    pub on_1090: bool,
    /// FLARM, received by OGN
    pub on_flarm: bool,
    /// Callsign, sent in the open on 1090 MHz: "DLH5KL"
    pub flight: String,
    /// In the device list of OGN, but the owner does not want the registration to be shown
    pub anonymous: bool }

/// The source of positions from our own receiver: not for comparison
pub const OURS: &str = "antenna";

type Tracks = HashMap<u32, VecDeque<Fix>>;
pub static TRACKS: Mutex<Option<Tracks>> = Mutex::new(None);

pub fn now() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) }

/// Text from outside: only harmless characters, at most 20.
fn clean(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || " -./".contains(*c)).take(20).collect::<String>().trim().into()
}

fn curl(url: &str) -> Option<Vec<u8>> {
    let o = Command::new("curl").args(["-sf", "-m", "30", "-A", "Mozilla/5.0", url]).output().ok()?;
    o.status.success().then_some(o.stdout)
}

/// Jumps of an address, as times: some devices with a fault report places all over the map, day and night.
static JUMPS: Mutex<Option<HashMap<u32, VecDeque<f64>>>> = Mutex::new(None);

/// More than 3 km, and faster than any aircraft with FLARM.
fn jump(a: &Fix, b: &Fix) -> bool {
    let (y, x) = ((b.lat - a.lat) * 111.2, (b.lon - a.lon) * 111.32 * a.lat.to_radians().cos());
    let km = x.hypot(y);
    km > 3.0 && km / (b.t - a.t).abs().max(1.0) * 3600.0 > 800.0
}

/// Three jumps within an hour: not a real flight.
fn ghost(address: u32, t: f64) -> bool {
    JUMPS.lock().unwrap().as_ref().and_then(|j| j.get(&address)).is_some_and(|q| q.iter().filter(|x| t - **x < 3600.0).count() >= 3)
}

pub fn add(address: u32, f: Fix) {
    let mut g = TRACKS.lock().unwrap();
    let t = g.get_or_insert_with(HashMap::new);
    let q = t.entry(address).or_default();
    if f.on_868 && q.iter().rev().find(|o| o.on_868).is_some_and(|o| jump(o, &f)) {
        let mut j = JUMPS.lock().unwrap();
        let j = j.get_or_insert_with(HashMap::new).entry(address).or_default();
        j.push_back(f.t);
        if j.len() > 3 { j.pop_front(); }
    }
    q.push_back(f);
    if q.len() > 200 { q.pop_front(); }
    if t.len() > 5000 { let old = now() - 1800.0; t.retain(|_, q| q.back().is_some_and(|f| f.t > old)); }
}

/// The report closest in time, moved along its track to the time t.
pub fn at(address: u32, t: f64) -> Option<(Fix, f64)> {
    let g = TRACKS.lock().unwrap();
    let mut f = g.as_ref()?.get(&address)?.iter().filter(|f| f.source != OURS).min_by(|a, b| (a.t - t).abs().total_cmp(&(b.t - t).abs()))?.clone();
    let dt = t - f.t;
    if dt.abs() > 60.0 { return None; }
    let km = f.kmh * dt / 3600.0;
    f.lat += km * f.track.to_radians().cos() / 111.2;
    f.lon += km * f.track.to_radians().sin() / (111.32 * f.lat.to_radians().cos());
    Some((f, dt))
}

/// All aircraft that OGN heard on 868 MHz in flight at the time t.
pub fn flying(t: f64) -> Vec<(u32, Fix)> {
    TRACKS.lock().unwrap().iter().flatten().filter_map(|(a, q)| {
        let f = q.iter().filter(|f| f.on_868).min_by(|a, b| (a.t - t).abs().total_cmp(&(b.t - t).abs()))?;
        ((f.t - t).abs() < 30.0 && f.kmh > 20.0 && !ghost(*a, t)).then(|| (*a, f.clone()))
    }).collect()
}

/// The newest report of every aircraft in the air, at most a minute old.
pub fn everything(t: f64) -> Vec<(u32, Fix)> {
    TRACKS.lock().unwrap().iter().flatten().filter_map(|(a, q)| {
        let f = q.iter().max_by(|a, b| a.t.total_cmp(&b.t))?;
        // Paragliders can stand still in the wind; the ones on the ground are not wanted
        let slow = matches!(f.kind, "paraglider" | "hang glider" | "balloon" | "helicopter");
        (t - f.t < 60.0 && !ghost(*a, t) && (f.kmh > 20.0 || slow && f.kmh > 3.0)).then(|| {
            let mut f = f.clone();
            // Name and type can be in an older report
            for o in q.iter().rev() {
                if f.name.is_empty() { f.name = o.name.clone(); }
                if f.flight.is_empty() { f.flight = o.flight.clone(); }
                if f.model.is_empty() { f.model = o.model.clone(); }
                if f.kind.is_empty() { f.kind = o.kind; }
            }
            (*a, f)
        })
    }).collect()
}

/// The way of an aircraft past the receiver: first and last report, and the closest point.
pub struct Pass { pub address: u32, pub first: f64, pub last: f64, pub near: Fix }

/// Closest point of a track, on a straight line between two reports at most 90 s apart.
fn closest(home: (f64, f64), track: &[Fix]) -> Option<Fix> {
    let km = |f: &Fix| ((f.lon - home.1) * 111.32 * home.0.to_radians().cos(), (f.lat - home.0) * 111.2);
    let far = |f: &Fix| { let (x, y) = km(f); x.hypot(y) };
    let between = track.windows(2).filter(|w| w[1].t - w[0].t <= 90.0).map(|w| {
        let ((x, y), (u, v)) = (km(&w[0]), km(&w[1]));
        let (dx, dy) = (u - x, v - y);
        let k = if dx == 0.0 && dy == 0.0 { 0.0 } else { (-(x * dx + y * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0) };
        let mix = |a: f64, b: f64| a + k * (b - a);
        Fix { t: mix(w[0].t, w[1].t), lat: mix(w[0].lat, w[1].lat), lon: mix(w[0].lon, w[1].lon), alt_m: mix(w[0].alt_m, w[1].alt_m), ..w[0].clone() }
    });
    track.iter().cloned().chain(between).min_by(|a, b| far(a).total_cmp(&far(b)))
}

/// Aircraft in flight since the time `since` that send on 1090 MHz (some also send on 868 MHz), or those with FLARM.
/// Only those in the OGN feed: there we know who does not want to be tracked.
pub fn passes(home: (f64, f64), since: f64, flarm: bool) -> Vec<Pass> {
    TRACKS.lock().unwrap().iter().flatten().filter_map(|(a, q)| {
        if !q.iter().any(|f| if flarm { f.on_flarm } else { f.on_1090 }) || ghost(*a, now()) { return None; }
        // Helicopters and paragliders with FLARM can be slow in the air
        let flies = |f: &Fix| f.kmh > 20.0 || flarm && f.kmh > 3.0 && matches!(f.kind, "paraglider" | "hang glider" | "balloon" | "helicopter");
        let mut track: Vec<Fix> = q.iter().filter(|f| f.source != OURS && f.t > since && flies(f)).cloned().collect();
        track.sort_by(|a, b| a.t.total_cmp(&b.t));
        let mut near = closest(home, &track)?;
        for o in q.iter().rev() {
            if near.name.is_empty() { near.name = o.name.clone(); }
            if near.flight.is_empty() { near.flight = o.flight.clone(); }
            near.anonymous |= o.anonymous;
            if near.model.is_empty() { near.model = o.model.clone(); }
            if near.kind.is_empty() { near.kind = o.kind; }
        }
        Some(Pass { address: *a, first: track.first()?.t, last: track.last()?.t, near })
    }).collect()
}

/// adsb.lol, asked only while we hear aircraft or somebody looks at the map.
pub fn ask_adsb(home: (f64, f64)) {
    // Town, not house: two decimals are enough
    let url = format!("https://api.adsb.lol/v2/point/{:.2}/{:.2}/60", home.0, home.1);
    let Some(d) = curl(&url).and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { return eprintln!("no answer from adsb.lol") };
    let t = now();
    for a in d["ac"].as_array().into_iter().flatten() {
        let n = |k: &str| a[k].as_f64();
        let (Some(Ok(id)), Some(lat), Some(lon)) = (a["hex"].as_str().map(|h| u32::from_str_radix(h, 16)), n("lat"), n("lon")) else { continue };
        let s = |k: &str| clean(a[k].as_str().unwrap_or(""));
        add(id, Fix { t: t - n("seen_pos").unwrap_or(0.0), source: "adsb.lol", name: if s("r").is_empty() { s("flight") } else { s("r") }, model: s("t"),
            lat, lon, alt_m: n("alt_geom").or(n("alt_baro")).unwrap_or(0.0) * 0.3048, kmh: n("gs").unwrap_or(0.0) * 1.852, track: n("track").unwrap_or(0.0), kind: "", on_868: false, on_1090: false, on_flarm: false, flight: String::new(), anonymous: false });
    }
}

/// The device list of OGN: names, who does not want to be tracked, and who does not want to be named.
#[allow(clippy::type_complexity)]
fn devices() -> Option<(HashMap<u32, (String, String)>, HashSet<u32>, HashSet<u32>)> {
    let text = String::from_utf8_lossy(&curl("https://ddb.glidernet.org/download/")?).into_owned();
    let (mut names, mut hidden, mut anonymous) = (HashMap::new(), HashSet::new(), HashSet::new());
    for l in text.lines() {
        let f: Vec<&str> = l.split(',').map(|x| x.trim_matches('\'')).collect();
        let (Some(Ok(id)), true) = (f.get(1).map(|h| u32::from_str_radix(h, 16)), f.len() >= 7) else { continue };
        if f[5] != "Y" { hidden.insert(id); }
        else if f[6] == "Y" { names.insert(id, (clean(f[3]), clean(f[2]))); }
        else { anonymous.insert(id); }
    }
    (names.len() > 1000).then_some((names, hidden, anonymous))
}

/// The callsign behind the category of the aircraft: "A3:DLH5KL".
fn callsign(l: &str) -> String {
    l.split_whitespace().filter_map(|w| w.split_once(':')).find(|(c, _)| matches!(c.as_bytes(), [b'A'..=b'D', b'0'..=b'7']))
        .map(|(_, s)| s.chars().filter(char::is_ascii_alphanumeric).take(8).collect()).unwrap_or_default()
}

/// "…:/135249h4826.73N\01056.95E^189/086/A=005010 !W23! id213D117A …"
fn aprs(l: &str) -> Option<(u32, Fix)> {
    let p = l.split_once(":/")?.1;
    let id = u32::from_str_radix(l.split(" id").nth(1)?.get(2..8)?, 16).ok()?;
    // Bits 7 and 6: the owner does not want to be shown or tracked
    let flags = u8::from_str_radix(l.split(" id").nth(1)?.get(..2)?, 16).ok()?;
    if flags & 0xC0 != 0 { return None; }
    let n = |a: usize, b: usize| p.get(a..b)?.trim().parse::<f64>().ok();
    if p.get(6..7)? != "h" { return None; }
    let w = p.split_once("!W").and_then(|x| x.1.get(..2)).unwrap_or("00");
    let extra = |i: usize| w.get(i..i + 1).and_then(|c| c.parse::<f64>().ok()).unwrap_or(0.0) / 1000.0;
    let lat = n(7, 9)? + (n(9, 14)? + extra(0)) / 60.0;
    let lon = n(16, 19)? + (n(19, 24)? + extra(1)) / 60.0;
    let day = now().rem_euclid(86400.0);
    let sent = n(0, 2)? * 3600.0 + n(2, 4)? * 60.0 + n(4, 6)?;
    let age = (day - sent + 43200.0).rem_euclid(86400.0) - 43200.0;
    Some((id, Fix { t: now() - age, source: "OGN", name: String::new(), model: String::new(),
        lat: if p.get(14..15)? == "S" { -lat } else { lat }, lon: if p.get(24..25)? == "W" { -lon } else { lon },
        alt_m: p.split_once("/A=")?.1.get(..6)?.parse::<f64>().ok()? * 0.3048,
        kmh: n(30, 33).unwrap_or(0.0) * 1.852, track: n(26, 29).unwrap_or(0.0),
        kind: ["", "glider", "tow plane", "helicopter", "skydiver", "drop plane", "hang glider", "paraglider", "aeroplane", "jet", "", "balloon", "airship", "drone", "", "fixed object"][(flags >> 2 & 15) as usize],
        on_868: l.split_once('>').is_some_and(|x| ["OGFLR", "OGNTRK", "OGADSL"].iter().any(|s| x.1.starts_with(s))),
        on_1090: l.split_once('>').is_some_and(|x| x.1.starts_with("OGADSB")),
        on_flarm: l.split_once('>').is_some_and(|x| x.1.starts_with("OGFLR")),
        flight: callsign(p), anonymous: false }))
}

/// Connect to the first OGN server that has room; a full one says so and hangs up.
fn connect() -> std::io::Result<BufReader<TcpStream>> {
    let mut last = std::io::Error::other("no address");
    for a in "aprs.glidernet.org:14580".to_socket_addrs()? {
        let run = || -> std::io::Result<BufReader<TcpStream>> {
            let c = TcpStream::connect_timeout(&a, Duration::from_secs(10))?;
            c.set_read_timeout(Some(Duration::from_secs(90)))?;
            let (mut r, mut l) = (BufReader::new(c), String::new());
            r.read_line(&mut l)?;
            if l.starts_with("# aprsc") { Ok(r) } else { Err(std::io::Error::other(format!("{a}: {}", l.trim()))) }
        };
        match run() { Ok(r) => return Ok(r), Err(e) => last = e }
    }
    Err(last)
}

/// Follow the live feed of OGN, receive only.
pub fn follow_ogn(home: (f64, f64)) {
    let (mut list, mut loaded) = (None, 0.0);
    loop {
        if list.is_none() || now() - loaded > 80000.0 { // a new device list every day
            list = devices().or(list);
            loaded = now();
        }
        // Without the list we would not know who does not want to be tracked
        if let Some((names, hidden, anonymous)) = &list {
            let run = || -> std::io::Result<()> {
                let r = connect()?;
                let mut c = r.get_ref().try_clone()?;
                writeln!(c, "user N0CALL pass -1 vers air 0.1 filter r/{:.1}/{:.1}/100", home.0, home.1)?;
                let (start, mut ping) = (now(), now());
                for l in r.lines() {
                    let l = l?;
                    if let Some((id, mut f)) = aprs(&l) {
                        if hidden.contains(&id) { continue; }
                        if let Some((n, m)) = names.get(&id) { (f.name, f.model) = (n.clone(), m.clone()); }
                        if anonymous.contains(&id) { f.anonymous = true; f.flight.clear(); }
                        add(id, f);
                    }
                    if now() - ping > 240.0 { ping = now(); writeln!(c, "# alive")?; }
                    if now() - start > 86400.0 { break; } // for the device list
                }
                Ok(())
            };
            if let Err(e) = run() { eprintln!("OGN: {e}"); }
        }
        thread::sleep(Duration::from_secs(60));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closest_point_between_two_reports() {
        // A jet from west to east, 11.12 km north of the receiver; it passes between the reports
        let f = |t: f64, lon: f64| Fix { t, source: "OGN", name: String::new(), model: String::new(), lat: 47.78, lon, alt_m: 11000.0, kmh: 900.0, track: 90.0, kind: "jet", on_868: false, on_1090: false, on_flarm: false, flight: String::new(), anonymous: false };
        let near = closest((47.68, 11.58), &[f(0.0, 11.48), f(60.0, 11.68)]).unwrap();
        assert!((near.t - 30.0).abs() < 0.1 && (near.lon - 11.58).abs() < 1e-6);
        // Not across a long gap
        assert_eq!(closest((47.68, 11.58), &[f(0.0, 11.48), f(600.0, 11.69)]).unwrap().t, 0.0);
    }
    #[test]
    fn jumping_device_is_no_flight() {
        let f = |t: f64, lat: f64| Fix { t, source: "OGN", name: String::new(), model: String::new(), lat, lon: 11.58, alt_m: 1000.0, kmh: 250.0, track: 0.0, kind: "jet", on_868: true, on_1090: false, on_flarm: true, flight: String::new(), anonymous: false };
        let t = now();
        for i in 0..5 { let i = i as f64; add(1, f(t - 50.0 + 10.0 * i, 47.0 + 0.5 * (i % 2.0))); add(2, f(t - 50.0 + 10.0 * i, 47.0 + 0.006 * i)); }
        assert!(ghost(1, t) && !ghost(2, t));
        assert_eq!(flying(t - 10.0).iter().map(|x| x.0).collect::<Vec<_>>(), [2]);
    }
    #[test]
    fn aprs_line() {
        let (id, f) = aprs(r"ICA3D117A>OGFLR,qAS,EDMA:/135249h4826.73N\01056.95E^189/086/A=005010 !W23! id213D117A +079fpm +0.5rot 22.8dB").unwrap();
        assert_eq!((id, f.track, f.alt_m.round()), (0x3D117A, 189.0, 1527.0));
        assert!(f.on_868 && f.on_flarm && !f.on_1090);
        assert_eq!(f.flight, "");
        let (_, jet) = aprs(r"ICA3C65CB>OGADSB,qAS,AVX1063:/082924h4832.19N/01145.29E^028/375/A=012312 !W60! id253C65CB +3648fpm FL129.38 A3:DLH5KL Sq1000").unwrap();
        assert!(jet.on_1090 && jet.flight == "DLH5KL");
        assert!((f.lat - 48.44553).abs() < 1e-5 && (f.lon - 10.94922).abs() < 1e-5 && (f.kmh - 159.3).abs() < 0.1);
    }
}
