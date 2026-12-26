//! Apply a change in the practice's calendar before measuring elapsed time.
use super::{Outcome, Response, Timestamp, Value, message};
use jiff::{
    Timestamp as Instant,
    civil::DateTime,
    tz::{AmbiguousOffset, TimeZone},
};
use yc_shared::appointment::{
    AppointmentClock, AppointmentRequestDto, Field, from_appointment_request_dto,
};

pub(super) struct Plan {
    zone: TimeZone,
    selected: Timestamp,
    delta: jiff::Span,
    wall: DateTime,
    pub minutes: i32,
    pub lead: Option<Value>,
}

fn invalid_date() -> Response {
    message(400, "Valid startTime and endTime are required.")
}

fn instant(value: Timestamp) -> Outcome<Instant> {
    Instant::from_millisecond(value.millis()).map_err(|_| invalid_date())
}

pub(super) fn stamp(value: Field<String>) -> Outcome<Timestamp> {
    let Field::Present(Some(text)) = value else {
        return Err(invalid_date());
    };
    text.parse::<chrono::DateTime<chrono::Utc>>()
        .map(Timestamp)
        .map_err(|_| invalid_date())
}

fn minutes(start: Timestamp, end: Timestamp) -> Outcome<i32> {
    let ms = end.millis() - start.millis();
    if ms <= 0 {
        return Err(message(400, "endTime must be after startTime."));
    }
    let invalid = || message(400, "Choose a valid appointment duration.");
    if ms % 60_000 != 0 {
        return Err(invalid());
    }
    i32::try_from(ms / 60_000).map_err(|_| invalid())
}

fn check_practice(body: &Value, org: &str) -> Outcome<()> {
    for participant in body["participant"].as_array().into_iter().flatten() {
        let reference = participant["actor"]["reference"]
            .as_str()
            .unwrap_or_default();
        if let Some(id) = reference.strip_prefix("Organization/")
            && !id.trim().is_empty()
            && id.trim() != org
        {
            return Err(message(
                403,
                "The appointment names a different organisation from this request.",
            ));
        }
    }
    Ok(())
}

pub(super) fn details(
    body: &Value,
    org: &str,
    clock: &AppointmentClock<'_>,
) -> Outcome<yc_shared::appointment::Appointment> {
    let malformed = || message(400, "The appointment details are invalid.");
    let dto: AppointmentRequestDto =
        serde_json::from_value(body.clone()).map_err(|_| malformed())?;
    check_practice(body, org)?;
    from_appointment_request_dto(Some(&dto), clock).map_err(|_| malformed())
}

impl Plan {
    pub fn from_request(
        body: &Value,
        org: &str,
        zone: &str,
        previous: Timestamp,
        clock: &AppointmentClock<'_>,
    ) -> Outcome<Self> {
        let input = details(body, org, clock)?;
        let zone = TimeZone::get(zone)
            .map_err(|_| message(409, "The appointment series time zone is invalid."))?;
        let selected = stamp(input.start_time)?;
        let minutes = minutes(selected, stamp(input.end_time)?)?;
        let wall = zone.to_datetime(instant(selected)?);
        let old = zone.to_datetime(instant(previous)?);
        let delta = wall.date() - old.date();
        let lead = match input.lead {
            Field::Present(Some(value)) => Some(serde_json::json!(value)),
            _ => None,
        };
        Ok(Self {
            zone,
            selected,
            delta,
            wall,
            minutes,
            lead,
        })
    }

    fn resolve(&self, wall: DateTime, previous: Instant) -> Outcome<Instant> {
        let time = self.zone.to_ambiguous_timestamp(wall);
        // Keep the occurrence's offset in a repeated hour. Advance through a skipped hour.
        let result = match time.offset() {
            AmbiguousOffset::Fold { after, .. } if self.zone.to_offset(previous) == after => {
                time.later()
            }
            _ => time.compatible(),
        };
        result.map_err(|_| invalid_date())
    }

    fn following(&self, previous: Timestamp) -> Outcome<Timestamp> {
        let old = instant(previous)?;
        let shifted = self
            .zone
            .to_datetime(old)
            .checked_add(self.delta)
            .map_err(|_| invalid_date())?;
        let same_hour = self.resolve(shifted, old)?;
        let date = self.zone.to_datetime(same_hour).date();
        let start = self.resolve(date.to_datetime(self.wall.time()), same_hour)?;
        Timestamp::from_millis(start.as_millisecond()).ok_or_else(invalid_date)
    }

    pub fn window(
        &self,
        previous: Timestamp,
        selected: bool,
    ) -> Outcome<(Timestamp, Timestamp, String)> {
        let start = if selected {
            self.selected
        } else {
            self.following(previous)?
        };
        let end = Timestamp::from_millis(start.millis() + i64::from(self.minutes) * 60_000)
            .ok_or_else(invalid_date)?;
        let wall = self.zone.to_datetime(instant(start)?);
        Ok((
            start,
            end,
            format!("{:02}:{:02}", wall.hour(), wall.minute()),
        ))
    }
}
