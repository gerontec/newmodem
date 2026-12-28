//! The settings of the link, from a file: for the phone as orders (`set`), for
//! the cell as a text in its image, whose checksum and SHA-256 are made anew.
use crate::Res;
use sha2::{Digest, Sha256};

/// Name, smallest and largest value. The boards check the same limits again.
const KEYS: [(&str, i64, i64); 8] = [
    ("mhz", 2403, 2480), ("tac", 1, 65533), ("step", 0, 6), ("gain", 28, 78),
    ("rms", 1, 130), ("peak", 1, 406), ("seconds", 8, 300), ("wait", 10, 3600),
];
const MARK: &[u8] = b"LINKCONF:";
const ROOM: usize = 512;

/// The last value of `key` in a text with lines like `key = value`.
pub fn value(conf: &str, key: &str) -> Option<String> {
    let all = conf.lines().filter_map(|l| l.split('#').next()?.split_once('='));
    all.filter(|(k, _)| k.trim() == key).last().map(|(_, v)| v.trim().to_string())
}

/// What the file says. The rest stays as it is built in.
pub fn settings(conf: &str) -> Res<Vec<(String, String)>> {
    let mut all = Vec::new();
    for (key, low, high) in KEYS {
        if let Some(v) = value(conf, key) {
            if !v.parse::<i64>().is_ok_and(|n| (low..=high).contains(&n)) {
                return Err(format!("{key} = {v}: only {low} to {high} is allowed").into());
            }
            all.push((key.into(), v));
        }
    }
    let Some(v) = value(conf, "sim") else { return Ok(all) };
    let p: Vec<&str> = v.split(' ').collect();
    let hex = |s: &str| s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit());
    if p.len() != 3 || p[0].len() != 15 || !p[0].bytes().all(|c| c.is_ascii_digit()) || !hex(p[1]) || !hex(p[2]) {
        return Err("sim = IMSI KEY OPC (15 digits, twice 32 hex digits)".into());
    }
    all.push(("sim".into(), v));
    Ok(all)
}

pub fn seconds(set: &[(String, String)]) -> u32 {
    set.iter().find(|s| s.0 == "seconds").and_then(|s| s.1.parse().ok()).unwrap_or(300)
}

/// Writes the settings into an image made by esptool.
pub fn patch(image: &mut [u8], set: &[(String, String)]) -> Res<()> {
    let places: Vec<usize> = image.windows(MARK.len()).enumerate().filter(|w| w.1 == MARK).map(|w| w.0).collect();
    let [at] = places[..] else { return Err("not an image of the cell: no room for settings found".into()) };
    let mut text = MARK.to_vec();
    for (k, v) in set {
        text.extend(format!("{k}={v};").bytes());
    }
    if text.len() > ROOM {
        return Err("settings too long".into());
    }
    text.resize(ROOM, b' ');
    let end = checksum_at(image)?;
    if at + ROOM > end {
        return Err("broken image".into());
    }
    // The checksum is the XOR of all data.
    let xor = |d: &[u8]| d.iter().fold(0, |a, b| a ^ b);
    image[end] ^= xor(&image[at..at + ROOM]) ^ xor(&text);
    image[at..at + ROOM].copy_from_slice(&text);
    if image[23] == 1 {
        let hash = Sha256::digest(&image[..=end]);
        image.get_mut(end + 1..end + 33).ok_or("image too short")?.copy_from_slice(&hash);
    }
    Ok(())
}

/// Behind the segments, at the end of a block of 16 bytes.
fn checksum_at(image: &[u8]) -> Res<usize> {
    let mut p = 24;
    for _ in 0..*image.get(1).ok_or("image too short")? {
        let l = image.get(p + 4..p + 8).ok_or("image too short")?;
        p += 8 + u32::from_le_bytes([l[0], l[1], l[2], l[3]]) as usize;
    }
    let end = p | 15;
    if end >= image.len() { Err("image too short".into()) } else { Ok(end) }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SIM: &str = "sim = 001010000000001 00112233445566778899aabbccddeeff 00112233445566778899aabbccddeeff\n";

    #[test]
    fn only_allowed_values() {
        assert_eq!(settings(&format!("mhz = 2475 # x\n{SIM}")).unwrap()[0], ("mhz".into(), "2475".into()));
        assert!(settings(&format!("mhz = 2650\n{SIM}")).is_err());
        assert!(settings("").unwrap().is_empty());
        assert!(settings("sim = 1 2 3\n").is_err());
    }

    #[test]
    fn image_stays_valid() {
        let mut d = b"LINKCONF:mhz=2475;".to_vec();
        d.resize(ROOM + 4, b' ');
        let mut image = vec![0; 24];
        (image[0], image[1], image[23]) = (0xe9, 1, 1);
        image.extend([0; 4]);
        image.extend((d.len() as u32).to_le_bytes());
        image.extend(&d);
        let end = image.len() | 15;
        image.resize(end + 33, 0);
        image[end] = d.iter().fold(0xef, |a, b| a ^ b);
        patch(&mut image, &[("mhz".into(), "2470".into())]).unwrap();
        assert!(image[32..].starts_with(b"LINKCONF:mhz=2470; "));
        assert_eq!(image[end], image[32..32 + d.len()].iter().fold(0xef, |a, b| a ^ b));
        assert_eq!(image[end + 1..], Sha256::digest(&image[..=end])[..]);
    }
}
