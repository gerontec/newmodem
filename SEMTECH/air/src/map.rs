//! The reception as a map around the antenna: 36 directions, rings of 10 km.
use crate::serve::sql;
use std::{fmt::Write as _, fs};

/// Direction 0 to 35, ring 0 to 9, value from 0 to 1, text for the pointer.
struct Cell { dir: usize, ring: usize, value: f64, text: String }

const KM: f64 = 100.0;
const R: f64 = 200.0;
const SHARE: [&str; 5] = ["#efefef", "#9dc8f7", "#519ced", "#2370cd", "#0f4a96"];
const LEVEL: [&str; 5] = ["#e76624", "#f6b48c", "#efefef", "#84b9f3", "#2370cd"];

fn xy(km: f64, deg: f64) -> (f64, f64) {
    let (s, c) = deg.to_radians().sin_cos();
    (km / KM * R * s, -km / KM * R * c)
}

fn draw(cells: &[Cell], colours: &[&str; 5], outline: &[f64; 36], places: &[(String, f64, f64)]) -> String {
    let mut o = String::from("<svg viewBox='-225 -225 450 450' role=img>");
    for c in cells {
        let (a, b) = (c.dir as f64 * 10.0, c.dir as f64 * 10.0 + 10.0);
        let (i, k) = (c.ring as f64 * 10.0, c.ring as f64 * 10.0 + 10.0);
        let p = [xy(i, a), xy(k, a), xy(k, b), xy(i, b)];
        let (r, q) = (k / KM * R, i / KM * R);
        let _ = write!(o, "<path d='M{:.1} {:.1}L{:.1} {:.1}A{r} {r} 0 0 1 {:.1} {:.1}L{:.1} {:.1}A{q} {q} 0 0 0 {:.1} {:.1}Z' fill='{}' stroke='#fff'><title>{}</title></path>",
            p[0].0, p[0].1, p[1].0, p[1].1, p[2].0, p[2].1, p[3].0, p[3].1, p[0].0, p[0].1, colours[((c.value * 5.0) as usize).min(4)], c.text);
    }
    for km in [25, 50, 75, 100] {
        let r = km as f64 / KM * R;
        let _ = write!(o, "<circle r={r} fill=none stroke='#c2c2c2' stroke-width=.7 /><text x=3 y={:.0} class=k>{km} km</text>", -r + 10.0);
    }
    for (t, d) in [("N", 0.0), ("E", 90.0), ("S", 180.0), ("W", 270.0)] {
        let (x, y) = xy(107.0, d);
        let _ = write!(o, "<text x={x:.0} y={:.0} text-anchor=middle>{t}</text>", y + 4.0);
    }
    if outline.iter().any(|k| *k > 0.0) {
        let mut d = String::new();
        for (i, km) in outline.iter().enumerate() {
            let (a, b) = (i as f64 * 10.0, i as f64 * 10.0 + 10.0);
            let (p, q, r) = (xy(km.min(KM), a), xy(km.min(KM), b), km.min(KM) / KM * R);
            let _ = write!(d, "{}{:.1} {:.1}A{r:.1} {r:.1} 0 0 1 {:.1} {:.1}", if i == 0 { "M" } else { "L" }, p.0, p.1, q.0, q.1);
        }
        let _ = write!(o, "<path d='{d}Z' fill=none stroke='#191919' stroke-width=1.6 stroke-linejoin=round />");
    }
    for (n, km, deg) in places {
        let (x, y) = xy(*km, *deg);
        let _ = write!(o, "<circle cx={x:.1} cy={y:.1} r=2 fill='#191919' /><text x={:.1} y={:.1} class=p>{n}</text>", x + 4.0, y + 3.0);
    }
    o + "<circle r=3.5 fill='#191919' stroke='#fff' /></svg>"
}

fn legend(colours: &[&str; 5], names: [&str; 5]) -> String {
    colours.iter().zip(names).map(|(c, n)| format!("<span><i style='background:{c}'></i>{n}</span>")).collect()
}

/// Towns for orientation: PLACES names a file with lines "name,distance in km,direction".
fn places() -> Vec<(String, f64, f64)> {
    let text = std::env::var("PLACES").ok().and_then(|f| fs::read_to_string(f).ok()).unwrap_or_default();
    text.lines().filter_map(|l| {
        let f: Vec<&str> = l.split(',').collect();
        Some((f.first()?.replace(['<', '&'], ""), f.get(1)?.trim().parse().ok()?, f.get(2)?.trim().parse().ok()?))
    }).collect()
}

pub fn page(cnf: &str) -> Result<String, String> {
    // Free space, 25 mW ERP, antenna without gain: 16 dBm - 91.2 dB - 20 log(km)
    const EXPECTED: &str = "(-75 - 20*LOG10(SQRT(POW(GREATEST(dist_km,0.5),2) + POW(alt_m/1000,2))))";
    let rows = sql(cnf, &format!("SELECT alt_m >= 2000, FLOOR(bearing_deg/10) MOD 36, FLOOR(dist_km/10), COUNT(*), SUM(heard), AVG(rssi_dbm - {EXPECTED}) \
        FROM lora_airplain_sky WHERE dist_km < 100 GROUP BY 1,2,3"))?;
    let far = sql(cnf, "SELECT COALESCE(alt_m, net_alt_m) >= 2000, FLOOR(bearing_deg/10) MOD 36, MAX(dist_km), COUNT(*) FROM lora_airplain \
        WHERE dist_km IS NOT NULL AND COALESCE(alt_m, net_alt_m) IS NOT NULL GROUP BY 1,2")?;
    let since = sql(cnf, "SELECT COALESCE(MIN(ts),'–'), COUNT(*), COALESCE(SUM(heard),0) FROM lora_airplain_sky")?;
    let places = places();
    let mut maps = [String::new(), String::new()];
    for high in ["0", "1"] {
        let (mut share, mut level, mut outline) = (vec![], vec![], [0.0; 36]);
        for r in rows.iter().filter(|r| r[0] == high) {
            let n = |i: usize| r[i].parse::<f64>().unwrap_or(0.0);
            let (dir, ring) = (n(1) as usize % 36, (n(2) as usize).min(9));
            let place = format!("{}–{}°, {}–{} km", dir * 10, dir * 10 + 10, ring * 10, ring * 10 + 10);
            // One sighting proves nothing: at least three minutes
            if n(3) >= 3.0 { share.push(Cell { dir, ring, value: n(4) / n(3), text: format!("{place}: heard in {:.0} of {:.0} aircraft minutes", n(4), n(3)) }); }
            if n(4) > 0.0 { level.push(Cell { dir, ring, value: (n(5) + 25.0) / 50.0, text: format!("{place}: {:+.0} dB against free space", n(5)) }); }
        }
        for r in far.iter().filter(|r| r[0] == high) {
            if let (Ok(d), Ok(km)) = (r[1].parse::<usize>(), r[2].parse()) { outline[d % 36] = km; }
        }
        let name = if high == "0" { "Aircraft below 2000 m" } else { "Aircraft above 2000 m" };
        let _ = write!(maps[0], "<figure><figcaption>{name}</figcaption>{}</figure>", draw(&share, &SHARE, &outline, &places));
        let _ = write!(maps[1], "<figure><figcaption>{name}</figcaption>{}</figure>", draw(&level, &LEVEL, &outline, &places));
    }
    Ok(format!("<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content='width=device-width'><title>Reception of the roof antenna</title>\
<style>body{{font:16px/1.5 system-ui,sans-serif;max-width:68rem;margin:2rem auto;padding:0 1rem;color:#191919;background:#fff}}h1{{font-size:1.5rem}}h2{{font-size:1.1rem;margin-top:2rem}}.m{{display:grid;grid-template-columns:repeat(auto-fit,minmax(18rem,1fr));gap:1rem}}figure{{margin:0}}figcaption{{color:#666}}svg text{{font-size:10px;fill:#666}}svg .p{{fill:#191919;font-size:9px;paint-order:stroke;stroke:#fff;stroke-width:2px}}.l span{{margin-right:1.2rem;white-space:nowrap}}i{{display:inline-block;width:1rem;height:1rem;margin-right:.35rem;vertical-align:-.15rem;border:1px solid #c2c2c2}}</style>\
<p><a href='/'>Aircraft</a></p><h1>Reception of the roof antenna on 868 MHz</h1>\
<p>Since {}: {} aircraft minutes within 100 km, {} of them heard. White: no aircraft, or too few. Black line: farthest packet in each direction.</p>\
<h2>How often we heard an aircraft that was there</h2><p class=l>{}</p><div class=m>{}</div>\
<h2>Level compared with free space</h2><p class=l>{}</p><div class=m>{}</div>\
<p>Calculated for a transmitter of 25 mW and an antenna without gain. The level is not calibrated, so compare directions with each other. “There” means: heard on 868 MHz by a receiver of the Open Glider Network.</p></html>",
        since[0][0], since[0][1], since[0][2],
        legend(&SHARE, ["below 20 %", "20 to 40 %", "40 to 60 %", "60 to 80 %", "above 80 %"]), maps[0],
        legend(&LEVEL, ["more than 15 dB weaker", "5 to 15 dB weaker", "as expected", "5 to 15 dB stronger", "more than 15 dB stronger"]), maps[1]))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Writes a map with invented values, to look at: target/map-test.html
    #[test]
    fn invented_map() {
        let reach = |d: usize| 30.0 + 50.0 * ((d as f64 * 10.0).to_radians().cos() + 1.0) / 2.0;
        let cells: Vec<Cell> = (0..36).flat_map(|dir| (0..10).map(move |ring| (dir, ring)))
            .map(|(dir, ring)| Cell { dir, ring, value: (1.0 - ring as f64 * 10.0 / reach(dir)).max(0.0), text: String::new() }).collect();
        let s = draw(&cells, &SHARE, &std::array::from_fn(reach), &[("Town".into(), 50.0, 5.0)]);
        assert_eq!(s.matches("<title>").count(), 360);
        fs::write("target/map-test.html", s).unwrap();
    }
}
