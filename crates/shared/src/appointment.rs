//! Appointment bookings and their FHIR request and response representations.
mod model;
mod read;
mod slot;
mod write;

use crate::companion::{Date, LocalTimeResolver};
use crate::ecma_whitespace;
pub use model::*;
pub use read::from_fhir_appointment;
pub use write::to_fhir_appointment;

const SPECIES: &str = "http://hl7.org/fhir/animal-species";
const BREED: &str = "http://hl7.org/fhir/animal-breed";

macro_rules! urls {
    ($($name:ident => $suffix:literal),* $(,)?) => {
        $(const $name: &str = concat!("https://yosemitecrew.com/fhir/StructureDefinition/", $suffix);)*
    };
}
urls! {
    EMERGENCY => "appointment-is-emergency",
    ATTACHMENT => "appointment-attachments",
    PROFILE => "lead-profile-url",
    UNIT_ID => "room-unit-id",
    UNIT_NAME => "room-unit-name",
    FORM => "appointment-form-id",
    PAYMENT => "appointment-payment-status",
    BOOKING => "appointment-booking-payment-status",
    KIND => "appointment-kind",
    CASE => "appointment-case-id",
    ENCOUNTER => "appointment-encounter-id",
    TEMPLATE => "appointment-template-defaults",
    SERIES => "appointment-recurrence-series-id",
    INDEX => "appointment-recurrence-series-index",
    TOTAL => "appointment-recurrence-series-total",
    ZONE => "appointment-recurrence-time-zone",
}

/// The clock is sampled separately for each missing date and for the update time.
/// The slot formatter receives the original start, if present, and its UTC instant.
/// It may use the caller's timezone and locale to render the local HH:mm label.
pub struct AppointmentClock<'a> {
    pub now: &'a dyn Fn() -> Date,
    /// Resolve local ISO wall times, including normalized slot dates at local midnight.
    /// Use the device's timezone rules for nonexistent or ambiguous times.
    pub resolve_wall_time: &'a LocalTimeResolver<'a>,
    pub slot: &'a dyn Fn(Option<&str>, &Date) -> String,
}

impl<'a> AppointmentClock<'a> {
    pub fn utc(now: &'a dyn Fn() -> Date) -> Self {
        Self {
            now,
            resolve_wall_time: &|s| s.parse().ok(),
            slot: &|_, date| date.as_iso().split_once('T').unwrap().1[..5].into(),
        }
    }
    fn parse(&self, s: &str) -> Option<Date> {
        Date::parse_with_local(s, self.resolve_wall_time)
    }
}

fn set<T>(v: T) -> Field<T> {
    Field::Present(Some(v))
}
fn text(s: &str) -> Field<String> {
    set(s.to_owned())
}
fn nonempty(s: &str) -> Field<String> {
    if s.is_empty() {
        Field::Omitted
    } else {
        text(s)
    }
}
fn trim(s: &str) -> &str {
    s.trim_matches(ecma_whitespace)
}

trait Property<T> {
    fn get(&self) -> Option<&T>;
    fn copy_field(&self) -> Field<T>
    where
        T: Clone;
}
impl<T> Property<T> for Field<T> {
    fn get(&self) -> Option<&T> {
        match self {
            Field::Present(v) => v.as_ref(),
            Field::Omitted => None,
        }
    }
    fn copy_field(&self) -> Field<T>
    where
        T: Clone,
    {
        match self {
            Field::Present(v) => Field::Present(v.clone()),
            Field::Omitted => Field::Omitted,
        }
    }
}
fn string(s: &Field<String>) -> &str {
    s.get().map_or("", String::as_str)
}
fn items<T>(v: &Field<Vec<T>>) -> &[T] {
    v.get().map_or(&[], Vec::as_slice)
}

pub fn from_appointment_request_dto(
    dto: Option<&AppointmentRequestDto>,
    clock: &AppointmentClock<'_>,
) -> Result<Appointment, &'static str> {
    let dto = dto
        .filter(|d| string(&d.resource_type) == "Appointment")
        .ok_or("Invalid payload. Expected FHIR Appointment resource.")?;
    from_fhir_appointment(dto, clock)
}
pub fn to_appointment_response_dto(
    a: &Appointment,
    clock: &AppointmentClock<'_>,
) -> Result<AppointmentResponseDto, &'static str> {
    to_fhir_appointment(a, clock)
}
