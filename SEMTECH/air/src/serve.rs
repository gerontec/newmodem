//! The service: receive, store, compare and report.
use crate::{api, decode::Packet, map, net, parse, show, time};
use std::{collections::HashMap, fmt::Write as _, io::{Read, Write}, net::{TcpListener, UdpSocket}, process::{Command, Stdio}, sync::Mutex, thread, time::{Duration, Instant}};

const UDP: u16 = 1704;
const HTTP: u16 = 8097;
const SCHEMA: &str = include_str!("../lora_airplain.sql");
const CONDENSE: &str = include_str!("../condense.sql");
static ALIVE: Mutex<Option<Instant>> = Mutex::new(None);

pub type Home = (f64, f64);

/// Run SQL with the MariaDB client; the rows come back as text.
pub fn sql(cnf: &str, q: &str) -> Result<Vec<Vec<String>>, String> {
    let mut c = Command::new("mariadb").args([&format!("--defaults-file={cnf}"), "-N", "-B", "wagodb"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    c.stdin.take().unwrap().write_all(q.as_bytes()).map_err(|e| e.to_string())?;
    let o = c.wait_with_output().map_err(|e| e.to_string())?;
    if !o.status.success() { return Err(String::from_utf8_lossy(&o.stderr).trim().into()); }
    Ok(String::from_utf8_lossy(&o.stdout).lines().map(|l| l.split('\t').map(|v| if v == "NULL" { String::new() } else { v.into() }).collect()).collect())
}

/// Distance in km and direction in degrees.
pub fn between(a: Home, b: Home) -> (f64, f64) {
    let y = (b.0 - a.0) * 111.2;
    let x = (b.1 - a.1) * 111.32 * a.0.to_radians().cos();
    (x.hypot(y), (x.atan2(y).to_degrees() + 360.0) % 360.0)
}

pub fn run(cnf: &str, home: &str) -> std::io::Result<()> {
    let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, m.to_string());
    let home: Home = home.split_once(',').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))).ok_or(bad("LAT,LON"))?;
    sql(cnf, SCHEMA).map_err(|e| bad(&e))?;
    let web = TcpListener::bind(("0.0.0.0", HTTP))?;
    let socket = UdpSocket::bind(("0.0.0.0", UDP))?;
    let c = cnf.to_string();
    thread::spawn(move || for s in web.incoming().flatten() { let c = c.clone(); thread::spawn(move || answer(s, &c, home)); });
    thread::spawn(move || net::follow_ogn(home));
    thread::spawn(move || loop {
        net::ask_adsb(home, "adsb.fi");
        thread::sleep(Duration::from_secs(60));
    });
    thread::spawn(move || loop {
        // 480 of the 500 requests a day; if they are used up, ask less often
        let ok = net::ask_adsb(home, "adsb.lol");
        thread::sleep(Duration::from_secs(if ok { 180 } else { 900 }));
    });
    let c = cnf.to_string();
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(60));
        if let Err(e) = compare(&c, home) { eprintln!("comparison: {e}"); }
        if let Err(e) = sample(&c, home) { eprintln!("coverage: {e}"); }
        if let Err(e) = flights(&c, home, false) { eprintln!("flights: {e}"); }
        if let Err(e) = flights(&c, home, true) { eprintln!("FLARM flights: {e}"); }
        if let Err(e) = report(&c, home) { eprintln!("report: {e}"); }
    });
    let c = cnf.to_string();
    thread::spawn(move || loop {
        if let Err(e) = sql(&c, CONDENSE) { eprintln!("summary of the days: {e}"); }
        thread::sleep(Duration::from_secs(3600));
    });
    let mut buf = [0u8; 1024];
    loop {
        let (n, _) = socket.recv_from(&mut buf)?;
        let line = String::from_utf8_lossy(&buf[..n]);
        *ALIVE.lock().unwrap() = Some(Instant::now());
        let Some(h) = line.trim().starts_with("PK ").then(|| parse(&line)).flatten() else { continue };
        println!("{}", show(&h));
        let mut q = format!("INSERT INTO lora_airplain SET ts=FROM_UNIXTIME({:.3}), mhz={}, rssi_dbm={}", net::now(), h.mhz, h.dbm);
        let _ = match &h.packet {
            Packet::Flarm { address } => write!(q, ", system='FLARM', address='{address:06X}'"),
            Packet::Other { system, address } => write!(q, ", system='{system}', address='{address:06X}'"),
            Packet::Position(p) => {
                let (d, w) = between(home, (p.lat, p.lon));
                for (k, v) in &p.more { let _ = write!(q, ", {k}={v}"); }
                let shown = !p.more.contains(&("stealth", 1.0));
                if let (Some(alt), true) = (p.alt_m, shown) {
                    net::add(p.address, net::Fix { t: net::now(), source: net::OURS, name: String::new(), model: String::new(), lat: p.lat, lon: p.lon,
                        alt_m: alt as f64, kmh: p.speed_kmh, track: p.track_deg, kind: p.kind, on_868: false, on_1090: false, on_flarm: false, military: false, mlat: false, system: p.system, flight: String::new(), anonymous: false });
                    let _ = write!(q, ", alt_m={alt}");
                }
                if let Some(c) = p.climb_ms { let _ = write!(q, ", climb_ms={c}"); }
                write!(q, ", system='{}', address='{:06X}', kind='{}', lat={}, lon={}, speed_kmh={}, track_deg={}, dist_km={d:.2}, bearing_deg={w:.0}",
                    p.system, p.address, p.kind, p.lat, p.lon, p.speed_kmh, p.track_deg)
            }
        };
        if let Err(e) = sql(cnf, &q) { eprintln!("not stored: {e}"); }
    }
}

/// Add public flight data to the rows of the last minutes.
fn compare(cnf: &str, home: Home) -> Result<(), String> {
    let rows = sql(cnf, "SELECT id, address, UNIX_TIMESTAMP(ts), lat, lon FROM lora_airplain WHERE ts > NOW() - INTERVAL 4 MINUTE AND net_source IS NULL")?;
    if rows.is_empty() { return Ok(()); }
    let mut q = String::new();
    for r in rows {
        let (Ok(a), Ok(t)) = (u32::from_str_radix(&r[1], 16), r[2].parse()) else { continue };
        let Some((f, dt)) = net::at(a, t) else { continue };
        let _ = write!(q, "UPDATE lora_airplain SET net_source='{}', net_name='{}', net_model='{}', net_lat={:.6}, net_lon={:.6}, net_alt_m={:.0}, net_dt_s={dt:.1}, kind=COALESCE(kind,NULLIF('{}',''))",
            f.source, f.name, f.model, f.lat, f.lon, f.alt_m, f.kind);
        if let (Ok(la), Ok(lo)) = (r[3].parse(), r[4].parse()) {
            let _ = write!(q, ", diff_m={:.0}", between((la, lo), (f.lat, f.lon)).0 * 1000.0);
        } else {
            let (d, w) = between(home, (f.lat, f.lon));
            let _ = write!(q, ", dist_km={d:.2}, bearing_deg={w:.0}");
        }
        let _ = writeln!(q, " WHERE id={};", r[0]);
    }
    if q.is_empty() { Ok(()) } else { sql(cnf, &q).map(|_| ()) }
}

/// Coverage: which of the aircraft in the air one minute ago did we hear?
fn sample(cnf: &str, home: Home) -> Result<(), String> {
    let t = net::now() - 60.0;
    let sky = net::flying(t);
    if sky.is_empty() { return Ok(()); }
    let ours: HashMap<u32, String> = sql(cnf, &format!("SELECT address, MAX(rssi_dbm) FROM lora_airplain WHERE ts BETWEEN FROM_UNIXTIME({:.0}) AND FROM_UNIXTIME({:.0}) GROUP BY address", t - 30.0, t + 30.0))?
        .into_iter().filter_map(|r| Some((u32::from_str_radix(&r[0], 16).ok()?, r[1].clone()))).collect();
    let rows: Vec<String> = sky.iter().filter_map(|(a, f)| {
        let (d, w) = between(home, (f.lat, f.lon));
        let us = ours.get(a);
        (d < 100.0).then(|| format!("(FROM_UNIXTIME({t:.0}),{:.0},{d:.2},{w:.0},{},{},'{a:06X}')", f.alt_m, us.is_some() as u8, us.map_or("NULL", |s| s)))
    }).collect();
    if rows.is_empty() { return Ok(()); }
    sql(cnf, &format!("INSERT INTO lora_airplain_sky (ts, alt_m, dist_km, bearing_deg, heard, rssi_dbm, address) VALUES {}", rows.join(","))).map(|_| ())
}

/// Aircraft with 1090 MHz, or those with FLARM within 11 km: extend the row of a flight, or begin a new one.
/// Every pass with FLARM counts on its own: 5 minutes without a report within 11 km begin a new one.
/// It gets the flag `missing` when we received no packet, and the minutes of the coverage, all and heard.
fn flights(cnf: &str, home: Home, flarm: bool) -> Result<(), String> {
    let (table, max_km, gap) = if flarm { ("lora_airplain_flarm", 11.0, 5) } else { ("lora_airplain_flight", 100.0, 30) };
    let mut q = String::new();
    for p in net::passes(home, net::now() - 150.0, flarm, max_km) { // longer than the minute between two calls
        let f = &p.near;
        let (km, dir) = between(home, (f.lat, f.lon));
        if km > max_km { continue; }
        let (a, same) = (p.address, format!("address='{:06X}' AND last_at > FROM_UNIXTIME({:.0}) - INTERVAL {gap} MINUTE", p.address, p.first));
        let text = |s: &str| format!("NULLIF('{s}','')");
        // Jets are not in the device list: registration and type from the register, if the owner allows it
        let known = |c: &str| if flarm || f.anonymous { "NULL".into() } else { format!("(SELECT {c} FROM lora_airplain_register WHERE address='{:06X}' AND hidden=0)", p.address) };
        let (name, model, kind) = (format!("COALESCE({},{})", text(&f.name), known("registration")), format!("COALESCE({},{})", text(&f.model), known("model")), text(f.kind));
        // min_km last: MariaDB assigns from left to right
        let _ = writeln!(q, "UPDATE {table} SET last_at=GREATEST(last_at,FROM_UNIXTIME({:.0})), name=COALESCE({name},name), model=COALESCE({model},model), kind=COALESCE({kind},kind), \
            min_at=IF({km:.2}<min_km,FROM_UNIXTIME({:.0}),min_at), min_alt_m=IF({km:.2}<min_km,{:.0},min_alt_m), min_dir_deg=IF({km:.2}<min_km,{dir:.0},min_dir_deg), min_km=LEAST(min_km,{km:.2}) \
            WHERE {same} ORDER BY last_at DESC LIMIT 1;", p.last, f.t, f.alt_m);
        let _ = writeln!(q, "INSERT INTO {table} (address, name, model, kind, first_at, last_at, min_at, min_km, min_alt_m, min_dir_deg) \
            SELECT '{a:06X}', {name}, {model}, {kind}, FROM_UNIXTIME({:.0}), FROM_UNIXTIME({:.0}), FROM_UNIXTIME({:.0}), {km:.2}, {:.0}, {dir:.0} FROM DUAL \
            WHERE NOT EXISTS (SELECT 1 FROM {table} WHERE {same});", p.first, p.last, f.t, f.alt_m);
        // 1 only as long as the aircraft never sent its position itself
        if !flarm { let _ = writeln!(q, "UPDATE lora_airplain_flight SET mlat=LEAST(COALESCE(mlat,1),{}) WHERE {same} ORDER BY last_at DESC LIMIT 1;", p.mlat as u8); }
        if !flarm && !f.flight.is_empty() {
            let _ = writeln!(q, "UPDATE lora_airplain_flight SET flight='{}' WHERE {same} AND NOT EXISTS (SELECT 1 FROM lora_airplain_register r WHERE r.address='{a:06X}' AND hidden=1) ORDER BY last_at DESC LIMIT 1;", f.flight);
        }
    }
    if !flarm {
        // Military: by the range of the address, otherwise by the register. There, a civil registration
        // (A7-HHJ, RA-82034) means an aircraft of the state, such as those of governments.
        q += "UPDATE lora_airplain_flight f SET military=COALESCE((SELECT country FROM lora_airplain_military_range m WHERE m.military=1 AND CONV(f.address,16,10) BETWEEN m.first AND m.last LIMIT 1), \
            (SELECT IF(r.registration REGEXP '^([A-Z0-9]{1,2}-[A-Z]{3,4}|RA-[0-9]+)$', 'XS', COALESCE((SELECT country FROM lora_airplain_military_range m WHERE m.military=0 AND CONV(f.address,16,10) BETWEEN m.first AND m.last LIMIT 1), 'ZZ')) \
            FROM lora_airplain_register r WHERE r.address=CONVERT(f.address USING ascii) AND r.military=1)) WHERE last_at > NOW() - INTERVAL 10 MINUTE;";
    }
    if flarm {
        let minutes = |what: &str| format!("(SELECT {what} FROM lora_airplain_sky s WHERE s.address=f.address AND s.dist_km<={max_km} \
            AND s.ts BETWEEN f.first_at - INTERVAL 30 SECOND AND f.last_at + INTERVAL 30 SECOND)");
        let _ = write!(q, "UPDATE lora_airplain_flarm f SET minutes={}, minutes_heard={}, missing = NOT EXISTS (SELECT 1 FROM lora_airplain l WHERE l.address=f.address \
            AND l.ts BETWEEN f.first_at - INTERVAL 1 MINUTE AND f.last_at + INTERVAL 1 MINUTE) WHERE last_at > NOW() - INTERVAL 10 MINUTE;", minutes("COUNT(*)"), minutes("COALESCE(SUM(s.heard),0)"));
    }
    if q.is_empty() { Ok(()) } else { sql(cnf, &q).map(|_| ()) }
}

/// Flights within 25 km for the monthly report, one row per radio system and one for all of them.
fn report(cnf: &str, home: Home) -> Result<(), String> {
    let mut q = String::new();
    for (system, p) in net::by_system(home, net::now() - 150.0, 25.0) { // longer than the minute between two calls
        let (km, dir) = between(home, (p.near.lat, p.near.lon));
        // 0 is "unknown" in the feed, north is 360
        let track = if p.near.track > 0.0 { format!("{:.0}", p.near.track) } else { "NULL".into() };
        let same = format!("system='{system}' AND address='{:06X}' AND last_at > FROM_UNIXTIME({:.0}) - INTERVAL 30 MINUTE", p.address, p.first);
        // min_km last: MariaDB assigns from left to right
        let _ = writeln!(q, "UPDATE lora_airplain_report SET last_at=GREATEST(last_at,FROM_UNIXTIME({:.0})), track_deg=IF({km:.2}<min_km,{track},track_deg), dir_deg=IF({km:.2}<min_km,{dir:.0},dir_deg), \
            min_km=LEAST(min_km,{km:.2}) WHERE {same} ORDER BY last_at DESC LIMIT 1;", p.last);
        let _ = writeln!(q, "INSERT INTO lora_airplain_report (system, address, first_at, last_at, min_km, track_deg, dir_deg) \
            SELECT '{system}', '{:06X}', FROM_UNIXTIME({:.0}), FROM_UNIXTIME({:.0}), {km:.2}, {track}, {dir:.0} FROM DUAL \
            WHERE NOT EXISTS (SELECT 1 FROM lora_airplain_report WHERE {same});", p.address, p.first, p.last);
    }
    // Rows from the minutes before we knew that the device reports impossible places
    for a in net::ghosts() {
        for table in ["lora_airplain_report", "lora_airplain_flarm"] {
            let _ = writeln!(q, "DELETE FROM {table} WHERE address='{a:06X}' AND last_at > NOW() - INTERVAL 1 HOUR;");
        }
    }
    if q.is_empty() { Ok(()) } else { sql(cnf, &q).map(|_| ()) }
}

fn answer(mut c: std::net::TcpStream, cnf: &str, home: Home) -> std::io::Result<()> {
    c.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut b = [0u8; 2048];
    let n = c.read(&mut b)?;
    let q = String::from_utf8_lossy(&b[..n]);
    let path = q.split_whitespace().nth(1).unwrap_or("/");
    if path.starts_with("/api/") {
        let silent = ALIVE.lock().unwrap().map(|t| t.elapsed().as_secs());
        let (code, body) = api::answer(path, cnf, home, silent);
        return write!(c, "HTTP/1.1 {code} -\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    }
    let today = time();
    // Only digits and dashes reach the database
    let day = match path { "/" => today.get(..10), p => p.strip_prefix('/').filter(|d| d.len() == 10 && d.bytes().all(|b| b.is_ascii_digit() || b == b'-')) };
    let (code, body) = match if path == "/map" { Some(map::page(cnf)) } else { day.map(|d| page(cnf, d)) } {
        Some(Ok(p)) => ("200 OK", p),
        Some(Err(e)) => { eprintln!("report: {e}"); ("503 Service Unavailable", "database not available".into()) }
        None => ("404 Not Found", "not found".into()),
    };
    write!(c, "HTTP/1.1 {code}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

fn table(o: &mut String, title: &str, head: &str, rows: Vec<Vec<String>>) {
    let _ = write!(o, "<h2>{title}</h2>");
    if rows.is_empty() { *o += "<p>None on this day.</p>"; return; }
    let _ = write!(o, "<div><table><tr>{}</tr>", head.split('|').map(|h| format!("<th>{h}")).collect::<String>());
    for r in rows { let _ = write!(o, "<tr>{}</tr>", r.iter().map(|v| format!("<td>{}", if v.is_empty() { "–" } else { v })).collect::<String>()); }
    *o += "</table></div>";
}

fn page(cnf: &str, day: &str) -> Result<String, String> {
    let on = format!("ts >= '{day}' AND ts < '{day}' + INTERVAL 1 DAY");
    let state = match *ALIVE.lock().unwrap() {
        Some(t) if t.elapsed().as_secs() < 60 => "receiving".to_string(),
        Some(t) => format!("<b>no message for {} minutes</b>", t.elapsed().as_secs() / 60),
        None => "<b>no message since the service was started</b>".into(),
    };
    let mut o = format!("<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content='width=device-width'><meta http-equiv=refresh content=30><title>Light aircraft on 868 MHz</title>\
<style>body{{font:16px/1.5 system-ui,sans-serif;max-width:68rem;margin:2rem auto;padding:0 1rem;color:#1c2b24;background:#fff}}h1{{font-size:1.5rem}}h2{{font-size:1.1rem;color:#0b5a3a;margin-top:2rem}}div{{overflow-x:auto}}table{{border-collapse:collapse}}td,th{{padding:.3rem .9rem .3rem 0;border-bottom:1px solid #cbd5cf;text-align:left;white-space:nowrap}}</style>\
<h1>Light aircraft on 868 MHz, {day}</h1><p>Roof gateway: {state}. <a href='/map'>Map of the reception</a></p>");
    table(&mut o, "Aircraft", "First|Last|System|Address|Registration|Model|Packets|Strongest|Nearest|Farthest|Height|Compared with|Position differs by", sql(cnf, &format!(
        "SELECT TIME_FORMAT(MIN(ts),'%H:%i:%s'), TIME_FORMAT(MAX(ts),'%H:%i:%s'), system, address, MAX(net_name), COALESCE(NULLIF(MAX(net_model),''), MAX(kind)), COUNT(*), \
         CONCAT(MAX(rssi_dbm),' dBm'), CONCAT(ROUND(MIN(dist_km),1),' km'), CONCAT(ROUND(MAX(dist_km),1),' km'), \
         CONCAT(ROUND(AVG(COALESCE(alt_m,net_alt_m))),' m'), GROUP_CONCAT(DISTINCT net_source SEPARATOR ', '), CONCAT(ROUND(AVG(diff_m)),' m') \
         FROM lora_airplain WHERE {on} GROUP BY system, address ORDER BY MAX(ts) DESC"))?);
    o += "<p>FLARM packets contain only an address that can be read. Their place and height come from the public data.</p>";
    table(&mut o, "Level and distance", "Distance|Packets|Weakest|Mean|Strongest", sql(cnf, &format!(
        "SELECT CONCAT(5*FLOOR(dist_km/5),' to ',5*FLOOR(dist_km/5)+5,' km'), COUNT(*), CONCAT(MIN(rssi_dbm),' dBm'), CONCAT(ROUND(AVG(rssi_dbm)),' dBm'), CONCAT(MAX(rssi_dbm),' dBm') \
         FROM lora_airplain WHERE {on} AND dist_km IS NOT NULL GROUP BY FLOOR(dist_km/5) ORDER BY FLOOR(dist_km/5)"))?);
    table(&mut o, "Packets per hour", "Hour|FLARM|FANET|ADS-L|OGN|Aircraft", sql(cnf, &format!(
        "SELECT DATE_FORMAT(ts,'%H:00'), SUM(system='FLARM'), SUM(system='FANET'), SUM(system='ADS-L'), SUM(system='OGN'), COUNT(DISTINCT address) FROM lora_airplain WHERE {on} GROUP BY 1 ORDER BY 1"))?);
    o += "<h2>Days</h2><p>";
    for d in sql(cnf, "SELECT DISTINCT DATE(ts) FROM lora_airplain ORDER BY 1 DESC LIMIT 30")? { let _ = write!(o, "<a href='/{0}'>{0}</a> ", d[0]); }
    Ok(o + "</p></html>")
}
