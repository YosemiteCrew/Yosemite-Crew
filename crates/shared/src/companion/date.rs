use serde::{Deserialize, Serialize};
use std::str::FromStr;

/// A UTC instant with millisecond precision. Partial FHIR dates start at
/// midnight on the first day of the specified month or year.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct Date {
    iso: String,
    millis: i64,
}

impl Serialize for Date {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_iso())
    }
}

const DAY_MS: i64 = 86_400_000;
const LIMIT: i64 = 100_000_000 * DAY_MS;

// Gregorian leap days through the preceding year, relative to 1970-01-01.
// Euclidean division counts leap years consistently across year zero.
fn january_first(year: i32) -> i64 {
    let y = i64::from(year) - 1;
    365 * y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) - 719_162
}

impl Date {
    /// Delegate only offset-free clock readings to the caller. The callback
    /// receives the original input so the platform can handle timezone transitions.
    pub fn parse_with_local(value: &str, local: &super::LocalTimeResolver<'_>) -> Option<Self> {
        if let Some((_, time)) = value.split_once(['T', 't', ' '])
            && !time.contains(['+', '-', 'Z', 'z'])
        {
            return local(value);
        }
        value.parse().ok()
    }

    pub fn as_iso(&self) -> &str {
        &self.iso
    }

    pub(crate) fn day(&self) -> String {
        self.iso.split('T').next().unwrap().to_owned()
    }
}

impl TryFrom<String> for Date {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl FromStr for Date {
    type Err = &'static str;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        parse(value).ok_or("Invalid time value")
    }
}

fn digits(s: &str, width: usize) -> Option<i32> {
    if s.len() != width || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn offset(s: &str) -> Option<i32> {
    let hours = digits(s.get(..2)?, 2)?;
    let rest = s.get(2..)?;
    let minutes = digits(rest.strip_prefix(':').unwrap_or(rest), 2)?;
    (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
}

// Missing offsets use UTC.
fn clock(s: &str, iso_time: bool) -> Option<(i32, i32, i32)> {
    let (time, zone) = if let Some((t, z)) = s.split_once('+') {
        (t, offset(z)?)
    } else if let Some((t, z)) = s.split_once('-') {
        (t, -offset(z)?)
    } else {
        (s.strip_suffix(['Z', 'z']).unwrap_or(s), 0)
    };
    let mut parts = time.split(':');
    let hour = digits(parts.next()?, 2)?;
    let minute = digits(parts.next()?, 2)?;
    let seconds = parts.next().unwrap_or("00");
    let (second, ms) = if let Some((sec, mut fraction)) = seconds.split_once('.') {
        if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        // With T or t, Node checks 24:00 before truncation. A space uses milliseconds.
        if iso_time && hour == 24 && fraction.bytes().any(|b| b != b'0') {
            return None;
        }
        // Node drops leading zeros only while more than nine digits remain.
        while fraction.len() > 9 && fraction.starts_with('0') {
            fraction = &fraction[1..];
        }
        let prefix = &fraction[..fraction.len().min(3)];
        (digits(sec, 2)?, digits(&format!("{prefix:0<3}"), 3)?)
    } else {
        (digits(seconds, 2)?, 0)
    };
    if parts.next().is_some()
        || hour > 24
        || minute > 59
        || second > 59
        || (hour == 24 && minute + second + ms != 0)
    {
        return None;
    }
    Some((hour * 60 + minute - zone, second, ms))
}

fn days(year: i32, month: i32) -> i32 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn parse(s: &str) -> Option<Date> {
    let (date, (minutes, second, ms)) = match s.split_once(['T', 't', ' ']) {
        Some((d, t)) => (d, clock(t, s.as_bytes()[d.len()] != b' ')?),
        None => (s.strip_suffix(['Z', 'z']).unwrap_or(s), (0, 0, 0)),
    };
    let (sign, year_len, date) = match date.as_bytes().first()? {
        b'+' => (1, 6, &date[1..]),
        b'-' => (-1, 6, &date[1..]),
        _ => (1, 4, date),
    };
    let mut parts = date.split('-');
    let year = sign * digits(parts.next()?, year_len)?;
    let month = digits(parts.next().unwrap_or("01"), 2)?;
    let day = digits(parts.next().unwrap_or("01"), 2)?;
    if parts.next().is_some()
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || (year == 0 && sign < 0)
    {
        return None;
    }
    // Adding the day and offset to the month start also handles rollover.
    let mut epoch_day = january_first(year) + i64::from(day - 1);
    for m in 1..month {
        epoch_day += i64::from(days(year, m));
    }
    let time = (i64::from(minutes) * 60 + i64::from(second)) * 1000 + i64::from(ms);
    Date::from_unix_ms(epoch_day * DAY_MS + time)
}

impl Date {
    /// Signed milliseconds from 1970-01-01T00:00:00Z.
    pub fn unix_ms(&self) -> i64 {
        self.millis
    }

    /// Construct a UTC instant within the inclusive JavaScript Date range.
    pub fn from_unix_ms(millis: i64) -> Option<Self> {
        if !(-LIMIT..=LIMIT).contains(&millis) {
            return None;
        }
        let epoch_day = millis.div_euclid(DAY_MS);
        let mut year = -271821;
        let mut upper = 275761;
        while year + 1 < upper {
            let mid = year + (upper - year) / 2;
            if january_first(mid) <= epoch_day {
                year = mid;
            } else {
                upper = mid;
            }
        }
        let mut day = (epoch_day - january_first(year)) as i32 + 1;
        let mut month = 1;
        while day > days(year, month) {
            day -= days(year, month);
            month += 1;
        }
        let y = if (0..=9999).contains(&year) {
            format!("{year:04}")
        } else {
            format!("{year:+07}")
        };
        let time = millis.rem_euclid(DAY_MS);
        let iso = format!(
            "{y}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
            time / 3_600_000,
            time / 60_000 % 60,
            time / 1000 % 60,
            time % 1000
        );
        Some(Self { iso, millis })
    }
}

#[cfg(test)]
mod tests;
