use super::*;

fn concept(
    system: &str,
    code: Field<String>,
    display: Field<String>,
    label: Field<String>,
) -> Concept {
    Concept {
        coding: set(vec![Coding {
            code,
            display,
            system: text(system),
        }]),
        text: label,
    }
}

fn reference_id(id: &Field<String>) -> &str {
    match id {
        Field::Omitted => "undefined",
        Field::Present(None) => "null",
        Field::Present(Some(v)) => v,
    }
}

fn participant(
    resource: &str,
    id: &str,
    display: Field<String>,
    role: Option<(&str, &str)>,
) -> Participant {
    let actor = Reference {
        reference: set(format!("{resource}/{id}")),
        display,
    };
    let mut p = Participant {
        actor: set(actor),
        status: text("accepted"),
        ..Participant::default()
    };
    if let Some((code, label)) = role {
        p.r#type = set(vec![concept(
            "http://terminology.hl7.org/CodeSystem/v3-ParticipationType",
            text(code),
            text(label),
            Field::Omitted,
        )]);
    }
    p
}

fn ext(url: &str, value: Field<String>) -> Extension {
    Extension {
        url: text(url),
        value_string: value,
        ..Extension::default()
    }
}
fn integer(url: &str, n: Number) -> Extension {
    Extension {
        value_integer: set(n),
        ..ext(url, Field::Omitted)
    }
}
fn group(url: &str, children: Vec<Extension>) -> Extension {
    Extension {
        extension: set(children),
        ..ext(url, Field::Omitted)
    }
}
fn add(list: &mut Vec<Extension>, url: &str, s: &str) {
    if !s.is_empty() {
        list.push(ext(url, text(s)));
    }
}

fn location(room: &Room) -> Participant {
    let mut p = participant(
        "Location",
        reference_id(&room.id),
        room.name.copy_field(),
        Some(("LOC", "location")),
    );
    let unit = room.unit.get();
    let id = room.unit_id.get().or_else(|| unit?.id.get());
    if let Some(id) = id.filter(|s| !s.is_empty()) {
        let name = room
            .unit_name
            .get()
            .or_else(|| unit?.display_name.get())
            .or_else(|| unit?.name.get());
        p.extension = set(vec![
            ext(UNIT_ID, text(id)),
            ext(UNIT_NAME, set(name.cloned().unwrap_or_default())),
        ]);
    }
    p
}

fn participants(
    a: &Appointment,
    patient: Option<&Patient>,
) -> Result<Vec<Participant>, &'static str> {
    let owner = match patient.map(|p| &p.parent) {
        Some(Field::Omitted) => return Err("Cannot read properties of undefined (reading 'id')"),
        Some(Field::Present(None)) => return Err("Cannot read properties of null (reading 'id')"),
        _ => patient.and_then(|p| p.parent.get()),
    };
    let mut list = vec![
        participant(
            "Patient",
            patient.map_or("", |p| string(&p.id)),
            patient.map(|p| p.name.copy_field()).unwrap_or_default(),
            None,
        ),
        participant(
            "RelatedPerson",
            owner.map_or("", |p| string(&p.id)),
            owner.map(|p| p.name.copy_field()).unwrap_or_default(),
            None,
        ),
        participant(
            "Organization",
            reference_id(&a.organisation_id),
            Field::Omitted,
            None,
        ),
    ];
    if let Some(lead) = a.lead.get() {
        let id = trim(string(&lead.id));
        if !matches!(id, "" | "null" | "undefined") {
            let mut p = participant(
                "Practitioner",
                id,
                lead.name.copy_field(),
                Some(("PPRF", "appointment lead")),
            );
            if !string(&lead.profile_url).is_empty() {
                p.extension = set(vec![ext(PROFILE, lead.profile_url.copy_field())]);
            }
            list.push(p);
        }
    }
    for staff in items(&a.support_staff) {
        list.push(participant(
            "Practitioner",
            reference_id(&staff.id),
            staff.name.copy_field(),
            Some(("SPRF", "support performer")),
        ));
    }
    if let Some(room) = a.room.get() {
        list.push(location(room));
    }
    Ok(list)
}

fn extensions(a: &Appointment, patient: Option<&Patient>) -> Vec<Extension> {
    let mut list = vec![
        Extension {
            id: text("species"),
            ..ext(
                SPECIES,
                patient.map(|p| p.species.copy_field()).unwrap_or_default(),
            )
        },
        Extension {
            id: text("breed"),
            ..ext(
                BREED,
                patient.map(|p| p.breed.copy_field()).unwrap_or_default(),
            )
        },
    ];
    if let Some(flag) = a.is_emergency.get() {
        list.push(Extension {
            value_boolean: set(*flag),
            ..ext(EMERGENCY, Field::Omitted)
        });
    }
    for file in items(&a.attachments) {
        list.push(group(
            ATTACHMENT,
            vec![
                ext("key", file.key.copy_field()),
                ext("name", file.name.copy_field()),
                ext("contentType", file.content_type.copy_field()),
            ],
        ));
    }
    for id in items(&a.form_ids).iter().flatten() {
        add(&mut list, FORM, id);
    }
    for (url, status) in [
        (PAYMENT, &a.payment_status),
        (BOOKING, &a.booking_payment_status),
    ] {
        if let Some(s) = status.get() {
            add(&mut list, url, s.wire());
        }
    }
    if let Some(kind) = a.appointment_kind.get() {
        add(&mut list, KIND, kind.wire());
    }
    add(&mut list, CASE, string(&a.case_id));
    add(&mut list, ENCOUNTER, string(&a.encounter_id));
    if !string(&a.recurrence_series_id).is_empty() {
        list.push(ext(SERIES, a.recurrence_series_id.copy_field()));
        for (url, field) in [
            (INDEX, &a.recurrence_series_index),
            (TOTAL, &a.recurrence_series_total),
        ] {
            if let Some(n) = field.get().filter(|n| n.0 != 0.0 && !n.0.is_nan()) {
                list.push(integer(url, *n));
            }
        }
        add(&mut list, ZONE, string(&a.recurrence_time_zone));
    }
    for default in items(&a.template_defaults) {
        let mut children = vec![ext("templateKind", default.template_kind.copy_field())];
        add(&mut children, "templateId", string(&default.template_id));
        if let Some(version) = default.template_version.get() {
            children.push(integer("templateVersion", *version));
        }
        children.push(ext("source", default.source.copy_field()));
        list.push(group(TEMPLATE, children));
    }
    list
}

fn iso(value: &Field<String>, clock: &AppointmentClock<'_>) -> Result<Field<String>, &'static str> {
    let date = match value {
        Field::Omitted => (clock.now)(),
        Field::Present(v) => v
            .as_deref()
            .and_then(|s| clock.parse(s))
            .ok_or("Invalid time value")?,
    };
    Ok(text(date.as_iso()))
}

pub fn to_fhir_appointment(
    a: &Appointment,
    clock: &AppointmentClock<'_>,
) -> Result<FhirAppointment, &'static str> {
    let patient = a.patient.get().or_else(|| a.companion.get());
    let mut service = Vec::new();
    let mut specialty = Vec::new();
    if let Some(t) = a.appointment_type.get() {
        service.push(concept(
            "http://example.org/appointment-types",
            t.id.copy_field(),
            t.name.copy_field(),
            t.name.copy_field(),
        ));
        if let Some(s) = t.speciality.get() {
            specialty.push(concept(
                "http://yosemitecrew.com/fhir/specialty",
                s.id.copy_field(),
                s.name.copy_field(),
                Field::Omitted,
            ));
        }
    }
    Ok(FhirAppointment {
        resource_type: text("Appointment"),
        id: a.id.copy_field(),
        status: a.status.copy_field(),
        participant: set(participants(a, patient)?),
        service_type: set(service),
        specialty: set(specialty),
        start: iso(&a.start_time, clock)?,
        end: iso(&a.end_time, clock)?,
        minutes_duration: a.duration_minutes.copy_field(),
        description: a.concern.copy_field(),
        extension: set(extensions(a, patient)),
        ..FhirAppointment::default()
    })
}
