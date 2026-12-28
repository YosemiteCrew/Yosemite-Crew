use super::*;
const BASE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Wire<'a> {
    occurred_at: &'a str,
    id: &'a str,
}

pub(super) struct Cursor {
    pub time: String,
    pub id: String,
}

pub(super) fn encode(e: &Entry) -> String {
    let bytes = serde_json::to_vec(&Wire {
        occurred_at: &e.occurred_at,
        id: &e.id,
    })
    .expect("string pair");
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i > c.len() {
                '='
            } else {
                BASE[((n >> (18 - 6 * i)) & 63) as usize] as char
            });
        }
    }
    out
}

pub(super) fn decode(raw: &str) -> Result<Cursor, Error> {
    let invalid = (400, "Invalid cursor");
    let mut bytes = Vec::new();
    let (mut n, mut bits) = (0u32, 0);
    // Buffer accepts both alphabets and skips non-alphabet characters.
    for b in raw.encode_utf16().map(|u| u as u8) {
        let value = match b {
            b'=' => break,
            b'-' => 62,
            b'_' => 63,
            _ => match BASE.iter().position(|&x| x == b) {
                Some(index) => index,
                None => continue,
            },
        };
        n = (n << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((n >> bits) as u8);
        }
    }
    let v: Value = serde_json::from_str(&String::from_utf8_lossy(&bytes)).map_err(|_| invalid)?;
    let when = v["occurredAt"].as_str().ok_or(invalid)?;
    let time = when
        .parse::<Date>()
        .map_err(|_| invalid)?
        .as_iso()
        .to_owned();
    Ok(Cursor {
        time,
        id: v["id"].as_str().ok_or(invalid)?.into(),
    })
}
