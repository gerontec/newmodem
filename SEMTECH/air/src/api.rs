//! The JSON API below /api/v1. Read only; described in openapi.json.
use crate::{net, serve::{between, sql, Home}};
use serde_json::{json, Map, Value};
use std::{collections::HashMap, sync::atomic::{AtomicU64, Ordering}};

/// Aircraft whose owner or device does not want to be shown are left out everywhere.
const SHOWN: &str = "COALESCE(stealth,0)=0";
static ASKED: AtomicU64 = AtomicU64::new(0);

/// Rows as JSON objects; numbers become numbers, except in the columns that are text.
fn objects(cnf: &str, columns: &[&str], q: &str) -> Result<Vec<Value>, String> {
    const TEXT: [&str; 12] = ["owner", "flight", "operator", "operator_country", "address", "system", "kind", "registration", "model", "time", "source", "country"];
    Ok(sql(cnf, q)?.into_iter().map(|r| Value::Object(columns.iter().zip(r).map(|(c, v)| (c.to_string(), match v {
        v if v.is_empty() => Value::Null,
        v if TEXT.contains(c) => json!(v),
        v => v.parse::<f64>().map_or(Value::Null, |x| if x.fract() == 0.0 { json!(x as i64) } else { json!(x) }),
    })).collect::<Map<_, _>>())).collect())
}

fn query(path: &str) -> (&str, HashMap<&str, &str>) {
    let (p, q) = path.split_once('?').unwrap_or((path, ""));
    (p, q.split('&').filter_map(|x| x.split_once('=')).collect())
}

/// Status and body of the answer.
pub fn answer(path: &str, cnf: &str, home: Home, silent_s: Option<u64>) -> (u16, String) {
    let (p, q) = query(path);
    let number = |k: &str, default: u32, max: u32| match q.get(k) {
        None => Some(default),
        Some(v) => v.parse::<u32>().ok().filter(|n| (1..=max).contains(n)),
    };
    let bad = |m: &str| (400, json!({ "error": m }).to_string());
    let rest = p.strip_prefix("/api/").unwrap_or("");
    let r: Result<Value, String> = match rest {
        "openapi.json" => return (200, include_str!("../openapi.json").into()),
        "v1/status" => status(cnf, home, silent_s),
        "v1/aircraft" => match number("minutes", 60, 1440) { Some(m) => aircraft(cnf, m), None => return bad("minutes must be 1 to 1440") },
        "v1/sky" => sky(cnf, home),
        "v1/flights" => match (number("minutes", 60, 1440), number("km", 100, 100)) {
            (Some(m), Some(km)) => flights(cnf, m, km),
            _ => return bad("minutes must be 1 to 1440, km 1 to 100"),
        },
        "v1/flarm" => match number("minutes", 60, 1440) { Some(m) => flarm(cnf, m), None => return bad("minutes must be 1 to 1440") },
        "v1/coverage" => coverage(cnf),
        "v1/report" => report(cnf),
        "v1/days" => days(cnf),
        "v1/military" => military(cnf),
        "v1/packets" => match number("limit", 50, 500) { Some(n) => packets(cnf, n), None => return bad("limit must be 1 to 500") },
        r => match r.strip_prefix("v1/aircraft/").and_then(|x| x.strip_suffix("/track")) {
            // Only six hex digits reach the database
            Some(a) if a.len() == 6 && a.bytes().all(|b| b.is_ascii_hexdigit()) => match number("minutes", 60, 1440) {
                Some(m) => track(cnf, a, m),
                None => return bad("minutes must be 1 to 1440"),
            },
            _ => return (404, json!({ "error": "not found" }).to_string()),
        },
    };
    match r {
        Ok(v) => (200, v.to_string()),
        Err(e) => { eprintln!("api: {e}"); (503, json!({ "error": "database not available" }).to_string()) }
    }
}

/// Flights within 25 km by month, radio system and direction of flight, with averages; sums of the years after more than one year.
fn report(cnf: &str) -> Result<Value, String> {
    // The current month from the single rows, older months from their counts
    const COUNTS: &str = "(SELECT month, system, heading, flights FROM lora_airplain_month WHERE month < DATE_FORMAT(CURDATE(),'%Y-%m-01') \
        UNION ALL SELECT DATE(DATE_FORMAT(CURDATE(),'%Y-%m-01')), system, COALESCE(FLOOR((track_deg+45)/90) MOD 4, 9), 1 FROM lora_airplain_report WHERE archive = 0 AND first_at >= DATE_FORMAT(CURDATE(),'%Y-%m-01')) m";
    // Days of the period so far; today counts as a whole day. December 2026 has only its last day
    let rows = |len: u32, start: &str, unit: &str, more: &str| objects(cnf, &["time", "system", "flights", "north", "east", "south", "west", "unknown", "daily"], &format!(
        "SELECT LEFT(month,{len}), system, SUM(flights), SUM(IF(heading=0,flights,0)), SUM(IF(heading=1,flights,0)), SUM(IF(heading=2,flights,0)), SUM(IF(heading=3,flights,0)), SUM(IF(heading=9,flights,0)), \
         ROUND(SUM(flights)/DATEDIFF(LEAST(CURDATE() + INTERVAL 1 DAY, MIN({start}) + INTERVAL 1 {unit}), MIN({start})), 1) \
         FROM {COUNTS} {more} GROUP BY 1, 2 ORDER BY 1 DESC, system"));
    // Averages over finished months and years only: a month that has just begun would pull them down
    let average = objects(cnf, &["system", "daily", "monthly", "yearly"], &format!(
        "SELECT system, ROUND(SUM(flights)/(DATEDIFF(CURDATE(),'2027-01-01')+1), 1), \
         ROUND(SUM(IF(month < DATE_FORMAT(CURDATE(),'%Y-%m-01'),flights,0))/NULLIF(TIMESTAMPDIFF(MONTH,'2027-01-01',CURDATE()),0), 1), \
         ROUND(SUM(IF(YEAR(month) < YEAR(CURDATE()),flights,0))/NULLIF(YEAR(CURDATE())-2027,0), 1) FROM {COUNTS} WHERE month >= '2027-01-01' GROUP BY 1 ORDER BY 1"))?;
    Ok(json!({ "since": "2027-01-01", "km": 25, "average": average, "months": rows(7, "month", "MONTH", "")?.into_iter().map(|mut r| { if r["time"] == "2026-12" { r["daily"] = r["flights"].clone(); } r }).collect::<Vec<_>>(),
        "years": rows(4, "MAKEDATE(YEAR(month),1)", "YEAR", "WHERE CURDATE() >= '2028-01-01' AND month >= '2027-01-01'")? }))
}

/// The last 30 finished days for the RSS feed: flights within 25 km by radio system, and how many aircraft we heard.
fn days(cnf: &str) -> Result<Value, String> {
    objects(cnf, &["time", "system", "flights", "aircraft_heard"], &format!(
        "SELECT d, system, n, (SELECT COUNT(DISTINCT address) FROM lora_airplain WHERE ts >= d AND ts < d + INTERVAL 1 DAY AND {SHOWN}) \
         FROM (SELECT DATE(first_at) d, system, COUNT(*) n FROM lora_airplain_report WHERE archive = 0 AND first_at >= GREATEST('2027-01-01', CURDATE() - INTERVAL 30 DAY) AND first_at < CURDATE() GROUP BY 1, 2) x ORDER BY d DESC, system")).map(Value::from)
}

/// Military flights with 1090 MHz by month and country; country ALL: all flights, civil ones too, to compare.
fn military(cnf: &str) -> Result<Value, String> {
    objects(cnf, &["time", "country", "km25", "km100", "km100_mlat"],
        "SELECT LEFT(month,7), country, km25, km100, km100_mlat FROM lora_airplain_military_month WHERE month < DATE_FORMAT(CURDATE(),'%Y-%m-01') \
         UNION ALL SELECT LEFT(CURDATE(),7), 'ALL', COALESCE(SUM(min_km <= 25),0), COUNT(*), COALESCE(SUM(mlat = 1),0) FROM lora_airplain_flight WHERE archive = 0 AND min_at >= DATE_FORMAT(CURDATE(),'%Y-%m-01') \
         UNION ALL SELECT LEFT(CURDATE(),7), military, SUM(min_km <= 25), COUNT(*), COALESCE(SUM(mlat = 1),0) FROM lora_airplain_flight WHERE archive = 0 AND min_at >= DATE_FORMAT(CURDATE(),'%Y-%m-01') AND military IS NOT NULL GROUP BY military \
         ORDER BY 1 DESC, 4 DESC").map(Value::from)
}

fn status(cnf: &str, home: Home, silent_s: Option<u64>) -> Result<Value, String> {
    let systems = objects(cnf, &["system", "packets", "aircraft"],
        "SELECT system, COUNT(*), COUNT(DISTINCT address) FROM lora_airplain WHERE ts >= CURDATE() GROUP BY system ORDER BY system")?;
    // Town, not house: two decimals are enough
    let round = |x: f64| (x * 100.0).round() / 100.0;
    Ok(json!({ "receiving": silent_s.is_some_and(|s| s < 60), "last_message_s": silent_s, "today": systems,
        "receiver": { "lat": round(home.0), "lon": round(home.1) } }))
}

fn aircraft(cnf: &str, minutes: u32) -> Result<Value, String> {
    let c = ["address", "system", "kind", "registration", "model", "first_unix", "last_unix", "packets", "rssi_max_dbm", "lat", "lon", "alt_m", "dist_km", "bearing_deg"];
    // Place and height: from the last packet that has a position
    let last = |x: &str| format!("SUBSTRING_INDEX(GROUP_CONCAT({x} ORDER BY ts DESC),',',1)");
    objects(cnf, &c, &format!(
        "SELECT address, GROUP_CONCAT(DISTINCT system ORDER BY system SEPARATOR '+'), MAX(kind), MAX(net_name), MAX(net_model), \
         ROUND(UNIX_TIMESTAMP(MIN(ts))), ROUND(UNIX_TIMESTAMP(MAX(ts))), COUNT(*), MAX(rssi_dbm), {}, {}, {}, {}, {} \
         FROM lora_airplain WHERE ts > NOW() - INTERVAL {minutes} MINUTE AND {SHOWN} GROUP BY address ORDER BY MAX(ts) DESC",
        last("COALESCE(lat,net_lat)"), last("COALESCE(lon,net_lon)"), last("COALESCE(alt_m,net_alt_m)"), last("dist_km"), last("bearing_deg"))).map(Value::from)
}

/// Aircraft with 1090 MHz, mostly jets, with the point closest to the receiver.
fn flights(cnf: &str, minutes: u32, km: u32) -> Result<Value, String> {
    objects(cnf, &["address", "flight", "operator", "operator_country", "owner", "registration", "model", "kind", "first_unix", "last_unix", "min_unix", "min_km", "min_alt_m", "min_dir_deg"], &format!(
        "SELECT f.address, flight, o.name, o.country, IF(f.name IS NULL, NULL, r.owner), f.name, f.model, kind, UNIX_TIMESTAMP(first_at), UNIX_TIMESTAMP(last_at), UNIX_TIMESTAMP(min_at), min_km, min_alt_m, min_dir_deg \
         FROM lora_airplain_flight f LEFT JOIN lora_airplain_operator o ON o.code = IF(flight REGEXP '^[A-Z]{{3}}[0-9]', LEFT(flight,3), NULL) \
         LEFT JOIN lora_airplain_register r ON r.address = CONVERT(f.address USING ascii) AND r.hidden = 0 WHERE archive = 0 AND last_at > NOW() - INTERVAL {minutes} MINUTE AND min_km <= {km} ORDER BY min_at DESC")).map(Value::from)
}

/// FLARM flights within 11 km from public data; missing: we received no packet from them.
fn flarm(cnf: &str, minutes: u32) -> Result<Value, String> {
    let mut v = objects(cnf, &["address", "registration", "model", "kind", "first_unix", "last_unix", "min_unix", "min_km", "min_alt_m", "min_dir_deg", "missing", "minutes", "minutes_heard"], &format!(
        "SELECT address, name, model, kind, UNIX_TIMESTAMP(first_at), UNIX_TIMESTAMP(last_at), UNIX_TIMESTAMP(min_at), min_km, min_alt_m, min_dir_deg, missing, minutes, minutes_heard \
         FROM lora_airplain_flarm WHERE last_at > NOW() - INTERVAL {minutes} MINUTE ORDER BY min_at DESC"))?;
    for f in &mut v { f["missing"] = json!(f["missing"] == 1); }
    Ok(v.into())
}

fn track(cnf: &str, address: &str, minutes: u32) -> Result<Value, String> {
    objects(cnf, &["unix", "lat", "lon", "alt_m", "rssi_dbm"], &format!(
        "SELECT ROUND(UNIX_TIMESTAMP(ts)), COALESCE(lat,net_lat), COALESCE(lon,net_lon), COALESCE(alt_m,net_alt_m), rssi_dbm FROM lora_airplain \
         WHERE address='{}' AND ts > NOW() - INTERVAL {minutes} MINUTE AND {SHOWN} AND COALESCE(lat,net_lat) IS NOT NULL ORDER BY ts", address.to_uppercase())).map(Value::from)
}

fn packets(cnf: &str, n: u32) -> Result<Value, String> {
    objects(cnf, &["time", "system", "address", "mhz", "rssi_dbm", "kind", "lat", "lon", "alt_m", "source"], &format!(
        "SELECT DATE_FORMAT(ts,'%Y-%m-%dT%H:%i:%s'), system, address, mhz, rssi_dbm, kind, COALESCE(lat,net_lat), COALESCE(lon,net_lon), COALESCE(alt_m,net_alt_m), \
         IF(lat IS NULL, net_source, 'packet') FROM lora_airplain WHERE {SHOWN} ORDER BY ts DESC LIMIT {n}")).map(Value::from)
}

fn coverage(cnf: &str) -> Result<Value, String> {
    objects(cnf, &["from_deg", "from_km", "high", "in_the_air", "heard", "rssi_max_dbm"],
        "SELECT 10*dir, 10*ring, high, SUM(minutes), SUM(heard), MAX(rssi_max) FROM lora_airplain_reception GROUP BY 1,2,3 HAVING SUM(minutes) > 0 ORDER BY 1,2,3").map(Value::from)
}

/// Everything in the air within 100 km, now.
fn sky(cnf: &str, home: Home) -> Result<Value, String> {
    ASKED.store(net::now() as u64, Ordering::Relaxed);
    let heard: HashMap<u32, (String, String)> = sql(cnf, "SELECT address, COUNT(*), MAX(rssi_dbm) FROM lora_airplain WHERE ts > NOW() - INTERVAL 5 MINUTE GROUP BY address")?
        .into_iter().filter_map(|r| Some((u32::from_str_radix(&r[0], 16).ok()?, (r[1].clone(), r[2].clone())))).collect();
    let now = net::now();
    Ok(net::everything(now).into_iter().filter_map(|(a, f)| {
        let (d, w) = between(home, (f.lat, f.lon));
        let us = heard.get(&a);
        (d < 100.0).then(|| json!({ "address": format!("{a:06X}"), "source": f.source, "registration": f.name, "flight": f.flight, "model": f.model, "kind": f.kind,
            "lat": (f.lat * 1e5).round() / 1e5, "lon": (f.lon * 1e5).round() / 1e5, "alt_m": f.alt_m.round(), "speed_kmh": f.kmh.round(), "track_deg": f.track.round(),
            "age_s": (now - f.t).max(0.0).round(), "dist_km": (d * 10.0).round() / 10.0, "bearing_deg": w.round(),
            "heard": us.is_some(), "rssi_dbm": us.and_then(|u| u.1.parse::<i32>().ok()) }))
    }).collect())
}
