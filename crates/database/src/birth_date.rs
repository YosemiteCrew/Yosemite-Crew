//! Read the original birth date before the profile converters fill missing fields.
use jiff::{civil::DateTime, tz::TimeZone};
use yc_shared::companion::{Date, LocalTimeResolver, Patient};
use yc_shared::parent::RelatedPerson;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BirthDateError {
    Missing,
    Incomplete,
    Invalid,
}

// Keep the original calendar fields while normalizing fractional seconds and 24:00.
fn system_wall_time(raw: &str) -> Option<Date> {
    let normalized = raw.parse::<Date>().ok()?;
    let civil: DateTime = normalized.as_iso().strip_suffix('Z')?.parse().ok()?;
    let instant = TimeZone::try_system().ok()?.to_timestamp(civil).ok()?;
    instant.to_string().parse().ok()
}

pub fn companion_birth_date(patient: &Patient) -> Result<Date, BirthDateError> {
    companion_birth_date_with(patient, &system_wall_time)
}

pub fn parent_birth_date(parent: &RelatedPerson) -> Result<Option<Date>, BirthDateError> {
    parent_birth_date_with(parent, &system_wall_time)
}

/// The companion record requires a date of birth.
pub fn companion_birth_date_with(
    patient: &Patient,
    resolve: &LocalTimeResolver<'_>,
) -> Result<Date, BirthDateError> {
    birth_date(patient.birth_date.as_deref(), resolve)?.ok_or(BirthDateError::Missing)
}

/// An absent parent birth date is distinct from an approximate or invalid date.
pub fn parent_birth_date_with(
    parent: &RelatedPerson,
    resolve: &LocalTimeResolver<'_>,
) -> Result<Option<Date>, BirthDateError> {
    birth_date(parent.birth_date.as_deref(), resolve)
}

fn birth_date(
    input: Option<&str>,
    resolve: &LocalTimeResolver<'_>,
) -> Result<Option<Date>, BirthDateError> {
    let Some(raw) = input.filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let calendar = raw.split(['T', 't', ' ']).next().unwrap();
    // Check the calendar day before timezone conversion. The compatibility
    // parser otherwise rolls dates like February 30 into the next month.
    let day = calendar
        .parse::<Date>()
        .map_err(|_| BirthDateError::Invalid)?;
    if calendar.len() < 10 {
        return Err(BirthDateError::Incomplete);
    }
    if calendar.starts_with("0000") || day.as_iso().get(..10) != Some(calendar) {
        return Err(BirthDateError::Invalid);
    }
    if raw == calendar {
        return Ok(Some(day));
    }
    Date::parse_with_local(raw, resolve)
        .map(Some)
        .ok_or(BirthDateError::Invalid)
}
