pub use crate::catalog::{AppointmentKind, Field};
use serde::{Deserialize, Serialize, Serializer};

fn omitted<T>(field: &Field<T>) -> bool {
    matches!(field, Field::Omitted)
}

// Every property can be absent or explicitly null in a partial wire payload.
macro_rules! record {
    ($name:ident { $($key:ident: $ty:ty),* $(,)? }) => {
        #[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
        #[serde(rename_all = "camelCase")]
        pub struct $name {
            $(
                #[serde(default, skip_serializing_if = "omitted")]
                pub $key: Field<$ty>,
            )*
        }
    };
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AppointmentStatus {
    Requested,
    Upcoming,
    CheckedIn,
    InProgress,
    Completed,
    Cancelled,
    NoShow,
    #[serde(untagged)]
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Kind {
    Known(AppointmentKind),
    Other(String),
}

impl Kind {
    pub(super) fn wire(&self) -> &str {
        match self {
            Self::Known(AppointmentKind::Outpatient) => "OUTPATIENT",
            Self::Known(AppointmentKind::Inpatient) => "INPATIENT",
            Self::Other(other) => other,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum PaymentStatus {
    Paid,
    Unpaid,
    #[serde(untagged)]
    Other(String),
}
impl PaymentStatus {
    pub(super) fn wire(&self) -> &str {
        match self {
            Self::Paid => "PAID",
            Self::Unpaid => "UNPAID",
            Self::Other(other) => other,
        }
    }
}

/// A JSON number with the same decimal and exponent notation as the clients.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Number(pub f64);

impl Serialize for Number {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if !self.0.is_finite() {
            return serializer.serialize_none();
        }
        let mut buffer = ryu_js::Buffer::new();
        let raw: &serde_json::value::RawValue = serde_json::from_str(buffer.format_finite(self.0))
            .map_err(serde::ser::Error::custom)?;
        raw.serialize(serializer)
    }
}

record!(Appointment {
    id: String, case_id: String, encounter_id: String,
    patient: Patient, companion: Patient, lead: Lead, support_staff: Vec<Named>,
    room: Room, appointment_type: AppointmentType, appointment_kind: Kind,
    organisation_id: String, appointment_date: String, start_time: String, time_slot: String,
    duration_minutes: Number, end_time: String, status: AppointmentStatus,
    checked_in_at: String, series_index: Number, series_total: Number,
    series_completed_count: Number, series_note: String,
    recurrence_series_id: String, recurrence_series_index: Number,
    recurrence_series_total: Number, recurrence_time_zone: String,
    payment_status: PaymentStatus, booking_payment_status: PaymentStatus,
    is_emergency: bool, concern: String, created_at: String, updated_at: String,
    attachments: Vec<Attachment>, form_ids: Vec<Option<String>>,
    template_defaults: Vec<AppointmentTemplateDefault>,
});
record!(Named {
    id: String,
    name: String
});
record!(Patient {
    id: String,
    name: String,
    species: String,
    breed: String,
    parent: Named,
});
record!(Lead {
    id: String,
    name: String,
    profile_url: String
});
record!(Room {
    id: String,
    name: String,
    unit_id: String,
    unit_name: String,
    unit: Unit,
});
record!(Unit {
    id: String,
    name: String,
    display_name: String,
    code: String
});
record!(AppointmentType {
    id: String,
    name: String,
    speciality: Named
});
record!(Attachment {
    key: String,
    name: String,
    content_type: String
});
record!(AppointmentTemplateDefault {
    template_kind: String,
    template_id: String,
    template_version: Number,
    source: String,
});

record!(FhirAppointment {
    resource_type: String, id: String, status: AppointmentStatus,
    participant: Vec<Participant>, service_type: Vec<Concept>,
    specialty: Vec<Concept>, speciality: Vec<Concept>,
    start: String, end: String, minutes_duration: Number, description: String,
    extension: Vec<Extension>, created: String,
});
record!(Participant {
    actor: Reference, status: String, r#type: Vec<Concept>, extension: Vec<Extension>,
});
record!(Reference {
    reference: String,
    display: String
});
record!(Concept { coding: Vec<Coding>, text: String });
record!(Coding {
    code: String,
    system: String,
    display: String
});
record!(Extension {
    id: String, url: String, value_string: String, value_boolean: bool,
    value_integer: Number, extension: Vec<Extension>,
});

pub type AppointmentRequestDto = FhirAppointment;
pub type AppointmentResponseDto = FhirAppointment;
pub type AppointmentPaymentStatus = PaymentStatus;
pub type AppointmentBookingPaymentStatus = PaymentStatus;
