//! Practice timestamps are UTC wall times, independent of the connection time zone.
use jiff::{SignedDuration, civil::DateTime};

const EPOCH: DateTime = DateTime::constant(1970, 1, 1, 0, 0, 0, 0);

pub(crate) fn from_millis(ms: i64) -> Option<DateTime> {
    EPOCH.checked_add(SignedDuration::from_millis(ms)).ok()
}

pub(crate) fn millis(at: DateTime) -> i64 {
    // Drop digits from the wall clock even within the last millisecond before 1970.
    at.duration_since(EPOCH).as_nanos().div_euclid(1_000_000) as i64
}

pub(crate) fn iso(at: DateTime) -> String {
    format!("{at:.3}Z")
}

fn zone(suffix: &str) -> Option<i64> {
    if matches!(suffix, "Z" | "z") {
        return Some(0);
    }
    let [
        sign @ (b'+' | b'-'),
        a @ b'0'..=b'9',
        b @ b'0'..=b'9',
        b':',
        c @ b'0'..=b'5',
        d @ b'0'..=b'9',
    ] = suffix.as_bytes()
    else {
        return None;
    };
    let hours = (a - b'0') * 10 + (b - b'0');
    let minutes = (c - b'0') * 10 + (d - b'0');
    let seconds = i64::from(hours) * 3600 + i64::from(minutes) * 60;
    (hours < 24).then_some(if *sign == b'-' { -seconds } else { seconds })
}

/// A complete clock reading with an explicit UTC offset.
pub(crate) fn rfc3339(text: &str) -> Option<DateTime> {
    if text.starts_with('-') {
        let at = text.strip_suffix('Z')?.parse::<DateTime>().ok()?;
        return (iso(at) == text).then_some(at);
    }
    let (clock, suffix) = text.split_at_checked(19)?;
    let bytes = clock.as_bytes();
    if !clock.is_ascii()
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't' | b' ')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let mut wall = clock.parse::<DateTime>().ok()?;
    let suffix = if let Some(fraction) = suffix.strip_prefix('.') {
        let n = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 {
            return None;
        }
        let digits = n.min(9);
        let nanos = fraction[..digits].parse::<i64>().ok()? * 10_i64.pow(9 - digits as u32);
        wall = wall.checked_add(SignedDuration::from_nanos(nanos)).ok()?;
        &fraction[n..]
    } else {
        suffix
    };
    // A leap second is represented as :59 by the civil parser.
    let leap = i64::from(clock.ends_with(":60"));
    wall.checked_add(SignedDuration::from_secs(leap - zone(suffix)?))
        .ok()
}

// Space-separated short years use the same month/day/year convention as the existing forms.
fn short_date(text: &str) -> Option<String> {
    let (date, time) = text.split_at_checked(10)?;
    let (a, rest) = date.split_once('-')?;
    let (b, c) = rest.split_once('-')?;
    if [a.len(), b.len(), c.len()] != [4, 2, 2]
        || ![a, b, c]
            .iter()
            .all(|s| s.bytes().all(|v| v.is_ascii_digit()))
    {
        return None;
    }
    let y = a.parse::<u16>().ok()?;
    let m = b.parse::<u16>().ok()?;
    let d = c.parse::<u16>().ok()?;
    let (year, month, day) = match y {
        0 | 32..=49 => (2000 + y, m, d),
        50..=99 => (1900 + y, m, d),
        1..=12 if (1..=12).contains(&m) && (1..=31).contains(&d) => (2000 + d, y, m),
        _ => return None,
    };
    Some(format!("{year:04}-{month:02}-{day:02}{time}"))
}

/// Read a complete clock value supplied by an appointment or schedule request.
pub(crate) fn request_time(text: &str) -> Option<DateTime> {
    let normalized;
    let text = if text.starts_with("00") && text.as_bytes().get(10) == Some(&b' ') {
        normalized = short_date(text)?;
        &normalized
    } else {
        text
    };
    if text.get(17..19) == Some("60") {
        return None;
    }
    let at = rfc3339(text)?;
    let Some(tail) = text.get(19..).and_then(|v| v.strip_prefix('.')) else {
        return Some(at);
    };
    // The form parser reads at most nine significant digits and caps the scale at nine.
    if !tail.starts_with('0') || tail.bytes().take_while(u8::is_ascii_digit).take(10).count() < 10 {
        return Some(at);
    }
    let nanos = tail
        .trim_start_matches('0')
        .bytes()
        .take_while(u8::is_ascii_digit)
        .take(9)
        .fold(0_i32, |n, d| 10 * n + i32::from(d - b'0'));
    at.with().subsec_nanosecond(nanos).build().ok()
}
