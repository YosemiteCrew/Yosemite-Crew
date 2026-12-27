//! Shared FHIR conversion for companion appointment reads and booking requests.
use super::{Attachment, ConversionError, Converted, Error, FhirAppointment, V};
use yc_shared::appointment::{
    Appointment, AppointmentClock, Field, from_fhir_appointment, to_fhir_appointment,
};
use yc_shared::companion::Date;

fn optional<T>(field: Field<T>) -> Option<T> {
    match field {
        Field::Omitted => None,
        Field::Present(value) => value,
    }
}

/// The app reads the optional companion alias. When absent, the caller resolves
/// patient and species from the original participants and extensions.
fn project(appointment: Appointment) -> Converted {
    let companion = optional(appointment.companion).unwrap_or_default();
    let service = optional(appointment.appointment_type).unwrap_or_default();
    let lead = optional(appointment.lead).unwrap_or_default();
    Converted {
        companion_id: optional(companion.id),
        species: optional(companion.species),
        breed: optional(companion.breed),
        encounter_id: optional(appointment.encounter_id),
        service_id: optional(service.id),
        service_name: optional(service.name),
        speciality_id: optional(service.speciality).and_then(|s| optional(s.id)),
        lead_id: optional(lead.id),
        lead_name: optional(lead.name),
        profile_url: optional(lead.profile_url),
        concern: optional(appointment.concern),
        emergency: optional(appointment.is_emergency),
        attachments: optional(appointment.attachments)
            .unwrap_or_default()
            .into_iter()
            .map(|file| Attachment {
                key: optional(file.key),
                name: optional(file.name),
                content_type: optional(file.content_type),
            })
            .collect(),
    }
}

pub(super) fn read(resource: FhirAppointment<'_>, now: &str) -> Result<Converted, ConversionError> {
    let current: Date = now.parse().map_err(|_| ConversionError::Unavailable)?;
    let wire =
        serde_json::from_value(resource.0.clone()).map_err(|_| ConversionError::Unavailable)?;
    // Local appointment labels are rendered from the original instants by the device calendar.
    from_fhir_appointment(&wire, &AppointmentClock::utc(&|| current.clone()))
        .map(project)
        .map_err(|_| ConversionError::Unavailable)
}

/// Convert a complete booking model before the app applies explicit UTC overrides.
pub fn booking(model: V, clock: &AppointmentClock<'_>) -> Result<V, Error> {
    let appointment: Appointment = serde_json::from_value(model).map_err(|_| Error::Malformed)?;
    if !matches!(appointment.start_time, Field::Present(Some(_)))
        || !matches!(appointment.end_time, Field::Present(Some(_)))
    {
        return Err(Error::Malformed);
    }
    let wire = to_fhir_appointment(&appointment, clock).map_err(|_| Error::Malformed)?;
    serde_json::to_value(wire).map_err(|_| Error::Malformed)
}
