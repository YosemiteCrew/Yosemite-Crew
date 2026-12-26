//! Slot labels use a local calendar constructor, independently of the booking
//! timestamps. Explicit offsets and UTC designators already identify an instant.
use super::{AppointmentClock, Date};

pub(super) fn instant(raw: &str, clock: &AppointmentClock<'_>) -> Option<Date> {
    if raw.ends_with(['Z', 'z'])
        || raw.starts_with(['+', '-'])
        || raw
            .split_once(['T', 't', ' '])
            .is_some_and(|(_, time)| time.contains(['+', '-']))
    {
        return raw.parse().ok();
    }
    let wall = local_time(raw)?;
    (clock.resolve_wall_time)(&wall)
}

// Each component has at most two digits. This also bounds the carry loops.
fn component(input: &mut &str, default: i32) -> i32 {
    let n = input.bytes().take(2).take_while(u8::is_ascii_digit).count();
    let (digits, rest) = input.split_at(n);
    *input = rest;
    digits.parse().unwrap_or(default)
}

fn year_text(year: i32) -> String {
    if year > 9999 {
        format!("+{year:06}")
    } else {
        format!("{year:04}")
    }
}

// The shared date parser rolls a short month's 31st into the next month.
// Its day number gives the overflow without a second leap-year calculation.
fn month_length(months: i32) -> Option<i32> {
    let year = year_text(months / 12);
    let month = months % 12 + 1;
    let date = format!("{year}-{month:02}-31").parse::<Date>().ok()?;
    let day = date
        .as_iso()
        .split_once('T')?
        .0
        .rsplit('-')
        .next()?
        .parse::<i32>()
        .ok()?;
    Some(if day == 31 { 31 } else { 31 - day })
}

fn local_time(input: &str) -> Option<String> {
    let (year, mut rest) = input.split_at_checked(4)?;
    if !year.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut year = year.parse::<i32>().ok()?;
    // The local calendar constructor maps years 00..99 to 1900..1999.
    if year < 100 {
        year += 1900;
    }
    rest = rest.strip_prefix(['-', '/']).unwrap_or(rest);
    let month = component(&mut rest, 1);
    rest = rest.strip_prefix(['-', '/']).unwrap_or(rest);
    let mut day = component(&mut rest, 1);
    rest = rest.trim_start_matches(|c| matches!(c, 'T' | 't') || crate::ecma_whitespace(c));
    let hour = component(&mut rest, 0);
    rest = rest.strip_prefix(':').unwrap_or(rest);
    let minute = component(&mut rest, 0);
    rest = rest.strip_prefix(':').unwrap_or(rest);
    let second = component(&mut rest, 0);
    let fraction = rest.strip_prefix(['.', ':']).unwrap_or(rest);
    if !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // Fraction digits are an integer millisecond argument, not a decimal fraction.
    let ms = fraction
        .bytes()
        .take(3)
        .fold(0u32, |n, b| n * 10 + u32::from(b - b'0'));
    let seconds = hour * 3600 + minute * 60 + second;
    day += seconds / 86400;
    let mut months = year * 12 + month - 1;
    if day == 0 {
        months -= 1;
        day = month_length(months)?;
    }
    while day > 28 {
        let length = month_length(months)?;
        if day <= length {
            break;
        }
        day -= length;
        months += 1;
    }
    let year = year_text(months / 12);
    let month = months % 12 + 1;
    Some(format!(
        "{year}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{ms:03}",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    ))
}
