use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

#[cfg(test)]
mod tests;

pub(crate) fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

pub(crate) fn encode(millis: i64, id: &str) -> String {
    URL_SAFE_NO_PAD.encode(format!("{millis}|{id}"))
}

pub(crate) fn decode(raw: &str) -> Option<(i64, String)> {
    // Existing page links may use either alphabet and omit padding.
    // A valid payload is at most 53 bytes (71 encoded characters).
    let mut encoded: Vec<_> = raw
        .encode_utf16()
        .map(|u| u as u8)
        .take_while(|&c| c != b'=')
        .filter_map(|c| match c {
            b'+' => Some(b'-'),
            b'/' => Some(b'_'),
            b'-' | b'_' => Some(c),
            _ => c.is_ascii_alphanumeric().then_some(c),
        })
        .take(72)
        .collect();
    if encoded.len() % 4 == 1 {
        encoded.pop();
    }
    let decoder = base64::engine::GeneralPurpose::new(
        &base64::alphabet::URL_SAFE,
        base64::engine::general_purpose::NO_PAD.with_decode_allow_trailing_bits(true),
    );
    let bytes = decoder.decode(encoded).ok()?;
    let (ms, id) = std::str::from_utf8(&bytes).ok()?.split_once('|')?;
    let digits = ms.strip_prefix('-').unwrap_or(ms);
    if !uuid(id) || digits.len() > 15 || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let ms = ms.parse::<i64>().ok()?;
    Some((ms, id.to_owned()))
}
