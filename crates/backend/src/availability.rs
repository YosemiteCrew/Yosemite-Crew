//! Availability over caller-resolved UTC dates and Unix millisecond timestamps.
use serde::{Serialize, Serializer};

const MINUTE: i64 = 60_000;
const DAY: i64 = 1440 * MINUTE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvailabilityError {
    InvalidTime,
    InvalidRange,
    InvalidStride,
    InvalidMidnight,
}

fn parse_time(time: &str) -> Result<i64, AvailabilityError> {
    if let [
        a @ b'0'..=b'2',
        b @ b'0'..=b'9',
        b':',
        c @ b'0'..=b'5',
        d @ b'0'..=b'9',
    ] = *time.as_bytes()
    {
        let hour = (a - b'0') * 10 + (b - b'0');
        if hour < 24 {
            return Ok(i64::from(hour) * 60 + i64::from((c - b'0') * 10 + (d - b'0')));
        }
    }
    Err(AvailabilityError::InvalidTime)
}

fn clock<S: Serializer>(minute: &i64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(&format_args!("{:02}:{:02}", minute / 60, minute % 60))
}

/// A same-day provider interval. Times serialize as HH:mm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Slot {
    #[serde(serialize_with = "clock")]
    start_time: i64,
    #[serde(serialize_with = "clock")]
    end_time: i64,
    pub is_available: bool,
}

impl Slot {
    pub fn new(start: &str, end: &str, is_available: bool) -> Result<Self, AvailabilityError> {
        let start_time = parse_time(start)?;
        let end_time = parse_time(end)?;
        if start_time >= end_time {
            return Err(AvailabilityError::InvalidRange);
        }
        Ok(Self {
            start_time,
            end_time,
            is_available,
        })
    }

    pub fn minutes(&self) -> (i64, i64) {
        (self.start_time, self.end_time)
    }

    fn available(start_time: i64, end_time: i64) -> Self {
        Self {
            start_time,
            end_time,
            is_available: true,
        }
    }
}

/// Tile each slot independently. Only the gap between visits consumes a buffer.
pub fn generate_bookable_windows(
    slots: &[Slot],
    window_minutes: i64,
    buffer_minutes: i64,
) -> Result<Vec<Slot>, AvailabilityError> {
    let stride = window_minutes
        .checked_add(buffer_minutes.max(0))
        .filter(|s| window_minutes > 0 && s.checked_mul(MINUTE).is_some())
        .ok_or(AvailabilityError::InvalidStride)?;
    let mut visits = Vec::new();
    for slot in slots {
        let mut cursor = slot.start_time;
        while window_minutes <= slot.end_time - cursor {
            visits.push(Slot::available(cursor, cursor + window_minutes));
            cursor += stride;
        }
    }
    Ok(visits)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OccupancyWindow {
    pub start_ms: i64,
    pub end_ms: i64,
}

/// UTC midnight with room for all milliseconds of the day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Midnight(i64);

impl Midnight {
    pub fn new(ms: i64) -> Result<Self, AvailabilityError> {
        if ms % DAY != 0 || ms.checked_add(DAY).is_none() {
            return Err(AvailabilityError::InvalidMidnight);
        }
        Ok(Self(ms))
    }
}

/// Only whole minutes outside the occupied interval may be offered for booking.
pub fn split_slot_around_occupancy(slot: Slot, occ: OccupancyWindow, day: Midnight) -> Vec<Slot> {
    let start = day.0 + slot.start_time * MINUTE;
    let end = day.0 + slot.end_time * MINUTE;
    let occupied_start = start.max(occ.start_ms);
    let occupied_end = end.min(occ.end_ms);
    if occupied_start >= occupied_end {
        return vec![slot];
    }
    let before = (occupied_start - day.0) / MINUTE;
    let after = (occupied_end - day.0 + MINUTE - 1) / MINUTE;
    let mut parts = Vec::new();
    if before > slot.start_time {
        parts.push(Slot::available(slot.start_time, before));
    }
    if after < slot.end_time {
        parts.push(Slot::available(after, slot.end_time));
    }
    parts
}

/// Clip to [Monday, next Monday) and preserve input order across windows.
pub fn split_windows_by_day(
    windows: &[OccupancyWindow],
    week_start: Midnight,
) -> Result<Vec<OccupancyWindow>, AvailabilityError> {
    let week_end = week_start
        .0
        .checked_add(7 * DAY)
        .ok_or(AvailabilityError::InvalidMidnight)?;
    let mut segments = Vec::new();
    for window in windows {
        let mut cursor = window.start_ms.max(week_start.0);
        let end = window.end_ms.min(week_end);
        while cursor < end {
            let midnight = cursor - cursor.rem_euclid(DAY) + DAY;
            let end_ms = end.min(midnight);
            segments.push(OccupancyWindow {
                start_ms: cursor,
                end_ms,
            });
            cursor = end_ms;
        }
    }
    Ok(segments)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum DayOfWeek {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

use DayOfWeek::*;
const DAYS: [DayOfWeek; 7] = [
    Monday, Tuesday, Wednesday, Thursday, Friday, Saturday, Sunday,
];

pub struct WeekSlotSource {
    pub day_of_week: DayOfWeek,
    pub slots: Vec<Slot>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayAvailability<'a> {
    pub date: &'a str,
    pub day_of_week: DayOfWeek,
    pub slots: Vec<Slot>,
}

/// Supply seven UTC date labels starting at the given Monday.
/// Later rows replace the entire weekday, including an explicit empty override.
pub fn compute_week_availability<'a>(
    week_start: Midnight,
    dates: [&'a str; 7],
    base: &[WeekSlotSource],
    overrides: Option<&[WeekSlotSource]>,
    occupancies: &[OccupancyWindow],
) -> Result<[DayAvailability<'a>; 7], AvailabilityError> {
    let mut week = std::array::from_fn(|i| DayAvailability {
        date: dates[i],
        day_of_week: DAYS[i],
        slots: Vec::new(),
    });
    for row in base.iter().chain(overrides.unwrap_or_default()) {
        week[row.day_of_week as usize].slots.clone_from(&row.slots);
    }
    for occ in split_windows_by_day(occupancies, week_start)? {
        let offset = (occ.start_ms - week_start.0) / DAY;
        let day = Midnight(week_start.0 + offset * DAY);
        let slots = &mut week[offset as usize].slots;
        *slots = slots
            .iter()
            .flat_map(|&slot| split_slot_around_occupancy(slot, occ, day))
            .collect();
    }
    Ok(week)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum AvailabilityStatus {
    Consulting,
    Available,
    #[serde(rename = "Off-Duty")]
    OffDuty,
    Unavailable,
}

pub fn resolve_status_from_slots(
    now_ms: i64,
    day: Midnight,
    slots: &[Slot],
    is_occupied_now: bool,
) -> AvailabilityStatus {
    use AvailabilityStatus::*;
    if is_occupied_now {
        return Consulting;
    }
    if slots.iter().any(|slot| {
        day.0 + slot.start_time * MINUTE <= now_ms && now_ms < day.0 + slot.end_time * MINUTE
    }) {
        Available
    } else if slots.is_empty() {
        OffDuty
    } else {
        Unavailable
    }
}
