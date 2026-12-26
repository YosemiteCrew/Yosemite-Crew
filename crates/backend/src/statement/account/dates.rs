//! The original service parses reversal metadata with new Date in UTC.
//! PostgreSQL timestamps elsewhere are typed and never pass through here.
use chrono::{DateTime, NaiveDate, NaiveDateTime};
use jiff::Timestamp;

fn pair(s: &str) -> Option<i64> {
    if s.len() != 2 || !s.as_bytes().iter().all(u8::is_ascii_digit) {
        return None;
    }
    s.parse().ok()
}
fn offset(s: &str) -> Option<i64> {
    let (hours, minutes) = match s.len() {
        4 => s.split_at(2),
        5 if s.as_bytes()[2] == b':' => (&s[..2], &s[3..]),
        _ => return None,
    };
    let h = pair(hours)?;
    let m = pair(minutes)?;
    (h < 24 && m < 60).then_some((60 * h + m) * 60_000)
}

fn clock(s: &str) -> Option<i64> {
    if matches!(s, "" | "z" | "Z") {
        return Some(0);
    }
    let mut time = s.strip_prefix(['T', 't', ' '])?;
    let mut adjustment = 0;
    if let Some(rest) = time.strip_suffix(['Z', 'z']) {
        time = rest
    } else if let Some(pos) = time.find(['+', '-']) {
        let (body, zone) = time.split_at(pos);
        let minutes = offset(&zone[1..])?;
        adjustment = if zone.starts_with('-') {
            minutes
        } else {
            -minutes
        };
        time = body;
    }
    let (body, fraction) = match time.split_once('.') {
        Some((body, f))
            if body.len() == 8 && !f.is_empty() && f.as_bytes().iter().all(u8::is_ascii_digit) =>
        {
            (body, f)
        }
        Some(_) => return None,
        None => (time, ""),
    };
    let mut parts = body.split(':');
    let hour = pair(parts.next()?)?;
    let minute = pair(parts.next()?)?;
    let second = match parts.next() {
        Some(v) => pair(v)?,
        None => 0,
    };
    if parts.next().is_some()
        || hour > 24
        || minute >= 60
        || second >= 60
        || (hour == 24 && (minute != 0 || second != 0 || fraction.bytes().any(|b| b != b'0')))
    {
        return None;
    }
    // JS Date drops sub-millisecond digits without rounding.
    let millis = fraction
        .bytes()
        .zip([100, 10, 1])
        .map(|(digit, place)| i64::from(digit - b'0') * place)
        .sum::<i64>();
    Some(((hour * 60 + minute) * 60 + second) * 1000 + millis + adjustment)
}

fn iso(s: &str) -> Option<i64> {
    let year = s[..4].parse().ok()?;
    let month = pair(&s[5..7])?;
    let day = pair(&s[8..10])?;
    if !(1..=31).contains(&day) {
        return None;
    }
    // JS normalizes e.g. February 31 into March, but rejects days > 31.
    let start = NaiveDate::from_ymd_opt(year, month as u32, 1)?.and_time(chrono::NaiveTime::MIN);
    Some(start.and_utc().timestamp_millis() + (day - 1) * 86_400_000 + clock(&s[10..])?)
}

fn legacy(s: &str) -> Option<i64> {
    if let Ok(t) = DateTime::parse_from_rfc2822(s) {
        return Some(t.timestamp_millis());
    }
    for format in ["%m/%d/%Y", "%Y/%m/%d", "%B %d, %Y", "%b %d, %Y"] {
        if let Ok(d) = NaiveDate::parse_from_str(s, format) {
            return Some(
                d.and_time(chrono::NaiveTime::MIN)
                    .and_utc()
                    .timestamp_millis(),
            );
        }
        if let Ok(t) = NaiveDateTime::parse_from_str(s, &format!("{format} %H:%M:%S")) {
            return Some(t.and_utc().timestamp_millis());
        }
    }
    None
}
pub(super) fn parse(s: &str) -> Option<Timestamp> {
    if !s.is_ascii() {
        return None;
    }
    let ms = if s.len() >= 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' {
        iso(s)
    } else {
        legacy(s)
    }?;
    Timestamp::from_millisecond(ms).ok()
}
