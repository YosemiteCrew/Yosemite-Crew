use serde::{Deserialize, Serialize};
use std::str::FromStr;

/// A UTC instant with millisecond precision. Partial FHIR dates start at
/// midnight on the first day of the specified month or year.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct Date(String);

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
        &self.0
    }

    pub(super) fn day(&self) -> String {
        self.0.split('T').next().unwrap().to_owned()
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
        parse(value).map(Self).ok_or("Invalid time value")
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

// Missing offsets use UTC. Truncate sub-millisecond digits as Date does.
fn clock(s: &str) -> Option<(i32, i32, i32)> {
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
    let (second, ms) = if let Some((sec, fraction)) = seconds.split_once('.') {
        if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        (digits(sec, 2)?, digits(&format!("{fraction:0<3}")[..3], 3)?)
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

fn parse(s: &str) -> Option<String> {
    let (date, (minutes, second, ms)) = match s.split_once(['T', 't', ' ']) {
        Some((d, t)) => (d, clock(t)?),
        None => (s.strip_suffix(['Z', 'z']).unwrap_or(s), (0, 0, 0)),
    };
    let (sign, year_len, date) = match date.as_bytes().first()? {
        b'+' => (1, 6, &date[1..]),
        b'-' => (-1, 6, &date[1..]),
        _ => (1, 4, date),
    };
    let mut parts = date.split('-');
    let mut year = sign * digits(parts.next()?, year_len)?;
    let mut month = digits(parts.next().unwrap_or("01"), 2)?;
    let mut day = digits(parts.next().unwrap_or("01"), 2)?;
    if parts.next().is_some()
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || (year == 0 && sign < 0)
    {
        return None;
    }
    // ECMAScript normalizes day 29..31 even in shorter months.
    day += minutes.div_euclid(1440);
    if day < 1 {
        month -= 1;
        if month == 0 {
            month = 12;
            year -= 1;
        }
        day += days(year, month);
    } else if day > days(year, month) {
        day -= days(year, month);
        month += 1;
        if month == 13 {
            month = 1;
            year += 1;
        }
    }
    let time = minutes.rem_euclid(1440);
    if (year, month, day) < (-271821, 4, 20)
        || (year, month, day, time, second, ms) > (275760, 9, 13, 0, 0, 0)
    {
        return None;
    }
    let y = if (0..=9999).contains(&year) {
        format!("{year:04}")
    } else {
        format!("{year:+07}")
    };
    Some(format!(
        "{y}-{month:02}-{day:02}T{:02}:{:02}:{second:02}.{ms:03}Z",
        time / 60,
        time % 60
    ))
}
