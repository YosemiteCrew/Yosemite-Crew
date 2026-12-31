use super::*;

struct Extensions<'a>(&'a [Extension]);
impl<'a> Extensions<'a> {
    fn find(&self, url: &str) -> Option<&'a Extension> {
        self.0.iter().find(|e| string(&e.url) == url)
    }
    fn value(&self, url: &str) -> Field<String> {
        self.find(url)
            .map(|e| e.value_string.copy_field())
            .unwrap_or_default()
    }
    fn string(&self, url: &str) -> &'a str {
        self.find(url).map_or("", |e| string(&e.value_string))
    }
    fn integer(&self, url: &str) -> Field<Number> {
        self.find(url)
            .map(|e| e.value_integer.copy_field())
            .unwrap_or_default()
    }
    fn animal(&self, key: &str) -> Field<String> {
        text(
            self.0
                .iter()
                .find(|e| string(&e.id).contains(key))
                .map_or("", |e| string(&e.value_string)),
        )
    }
    fn payment(&self, url: &str) -> Field<PaymentStatus> {
        match self.value(url) {
            Field::Omitted => Field::Omitted,
            Field::Present(v) => Field::Present(v.map(|s| match s.as_str() {
                "PAID" => PaymentStatus::Paid,
                "UNPAID" => PaymentStatus::Unpaid,
                _ => PaymentStatus::Other(s),
            })),
        }
    }
    fn kind(&self) -> Kind {
        match self
            .find(KIND)
            .and_then(|e| e.value_string.get())
            .map(String::as_str)
        {
            None | Some("OUTPATIENT") => Kind::Known(AppointmentKind::Outpatient),
            Some("INPATIENT") => Kind::Known(AppointmentKind::Inpatient),
            Some(s) => Kind::Other(s.into()),
        }
    }
}

impl Participant {
    fn reference(&self) -> &str {
        self.actor.get().map_or("", |a| string(&a.reference))
    }
    fn id(&self) -> Option<&str> {
        self.reference().split('/').nth(1)
    }
    fn name(&self) -> Field<String> {
        text(self.actor.get().map_or("", |a| string(&a.display)))
    }
    fn role(&self, code: &str) -> bool {
        items(&self.r#type)
            .iter()
            .any(|t| items(&t.coding).iter().any(|c| string(&c.code) == code))
    }
    fn named(&self) -> Named {
        Named {
            id: text(self.id().unwrap_or_default()),
            name: self.name(),
        }
    }
    fn room(&self) -> Room {
        let fields = Extensions(items(&self.extension));
        let id = trim(fields.string(UNIT_ID));
        let name = trim(fields.string(UNIT_NAME));
        let mut room = Room {
            id: text(self.id().unwrap_or_default()),
            name: self.name(),
            ..Room::default()
        };
        if !id.is_empty() {
            room.unit_id = text(id);
            room.unit_name = nonempty(name);
            room.unit = set(Unit {
                id: text(id),
                name: text(name),
                display_name: text(name),
                code: Field::Omitted,
            });
        }
        room
    }
    fn lead(&self) -> Option<Lead> {
        if !self.role("PPRF") || !self.reference().starts_with("Practitioner/") {
            return None;
        }
        let id = self.id()?;
        if matches!(
            trim(id).to_ascii_lowercase().as_str(),
            "" | "null" | "undefined"
        ) {
            return None;
        }
        Some(Lead {
            id: text(id),
            name: self.name(),
            profile_url: Extensions(items(&self.extension)).value(PROFILE),
        })
    }
}

fn first_coding(v: &Field<Vec<Concept>>) -> Option<&Coding> {
    items(&items(v).first()?.coding).first()
}

fn service(r: &FhirAppointment) -> AppointmentType {
    let t = first_coding(&r.service_type);
    let s = first_coding(&r.specialty).or_else(|| first_coding(&r.speciality));
    AppointmentType {
        id: text(
            t.and_then(|c| c.code.get())
                .map_or("general", String::as_str),
        ),
        name: text(
            t.and_then(|c| c.display.get())
                .map_or("General Appointment", String::as_str),
        ),
        speciality: set(Named {
            id: text(s.map_or("", |c| string(&c.code))),
            name: text(s.map_or("", |c| string(&c.display))),
        }),
    }
}

fn template(fields: &Extensions<'_>) -> Option<AppointmentTemplateDefault> {
    let kind = fields.string("templateKind");
    let source = fields.string("source");
    if kind.is_empty() || source.is_empty() {
        return None;
    }
    let normalized = match kind {
        "TASK_TEMPLATE" => "TASK_ASSIGNMENT",
        "CARE_PATHWAY" => "INPATIENT_SCHEDULE",
        other => other,
    };
    Some(AppointmentTemplateDefault {
        template_kind: text(normalized),
        template_id: fields.value("templateId"),
        template_version: fields.integer("templateVersion"),
        source: text(source),
    })
}

fn date(field: &Field<String>, clock: &AppointmentClock<'_>) -> Field<String> {
    let s = string(field);
    if s.is_empty() {
        return text((clock.now)().as_iso());
    }
    Field::Present(clock.parse(s).map(|d| d.as_iso().into()))
}

fn slot(field: &Field<String>, clock: &AppointmentClock<'_>) -> Field<String> {
    let instant = match field {
        Field::Omitted => Some((clock.now)()),
        Field::Present(s) => s.as_deref().and_then(|s| slot::instant(s, clock)),
    };
    match instant {
        Some(d) => set((clock.slot)(field.get().map(String::as_str), &d)),
        None => text("Invalid Date"),
    }
}

pub fn from_fhir_appointment(
    r: &FhirAppointment,
    clock: &AppointmentClock<'_>,
) -> Result<Appointment, &'static str> {
    let participants = match &r.participant {
        Field::Omitted => return Err("Cannot read properties of undefined (reading 'find')"),
        Field::Present(None) => return Err("Cannot read properties of null (reading 'find')"),
        Field::Present(Some(p)) => p,
    };
    let find = |prefix: &str| {
        participants
            .iter()
            .find(|p| p.reference().starts_with(prefix))
    };
    let patient = find("Patient/");
    let owner = find("RelatedPerson/");
    let org = find("Organization/");
    let lead = participants.iter().find_map(Participant::lead);
    let staff = participants
        .iter()
        .filter(|p| p.role("SPRF"))
        .map(Participant::named)
        .collect();
    let room = participants
        .iter()
        .find(|p| p.role("LOC"))
        .map(Participant::room);

    let ext = Extensions(items(&r.extension));
    let mut attachments = Vec::new();
    let mut forms = Vec::new();
    let mut defaults = Vec::new();
    for e in ext.0 {
        let fields = Extensions(items(&e.extension));
        match string(&e.url) {
            ATTACHMENT => attachments.push(Attachment {
                key: text(fields.string("key")),
                name: fields.value("name"),
                content_type: fields.value("contentType"),
            }),
            FORM if !string(&e.value_string).is_empty() => {
                forms.push(e.value_string.get().cloned())
            }
            TEMPLATE => defaults.extend(template(&fields)),
            _ => {}
        }
    }
    let status = match &r.status {
        Field::Present(Some(AppointmentStatus::Other(s))) if s == "NO_PAYMENT" => {
            set(AppointmentStatus::Requested)
        }
        value => value.copy_field(),
    };

    Ok(Appointment {
        id: text(string(&r.id)),
        case_id: nonempty(ext.string(CASE)),
        encounter_id: nonempty(ext.string(ENCOUNTER)),
        recurrence_series_id: ext.value(SERIES),
        recurrence_series_index: ext.integer(INDEX),
        recurrence_series_total: ext.integer(TOTAL),
        recurrence_time_zone: ext.value(ZONE),
        organisation_id: text(org.and_then(Participant::id).unwrap_or("unknown-org")),
        patient: set(Patient {
            id: text(patient.and_then(Participant::id).unwrap_or("unknown-pet")),
            name: patient.map_or_else(|| text(""), Participant::name),
            species: ext.animal("species"),
            breed: ext.animal("breed"),
            parent: set(Named {
                id: text(owner.and_then(Participant::id).unwrap_or("unknown-owner")),
                name: owner.map_or_else(|| text(""), Participant::name),
            }),
        }),
        lead: lead.map(set).unwrap_or_default(),
        support_staff: set(staff),
        room: room.map(set).unwrap_or_default(),
        appointment_date: date(&r.start, clock),
        time_slot: slot(&r.start, clock),
        duration_minutes: set(r.minutes_duration.get().copied().unwrap_or(Number(0.0))),
        start_time: date(&r.start, clock),
        end_time: date(&r.end, clock),
        status,
        payment_status: ext.payment(PAYMENT),
        booking_payment_status: ext.payment(BOOKING),
        concern: text(string(&r.description)),
        created_at: date(&r.created, clock),
        updated_at: text((clock.now)().as_iso()),
        appointment_type: set(service(r)),
        appointment_kind: set(ext.kind()),
        is_emergency: ext
            .find(EMERGENCY)
            .map(|e| e.value_boolean.copy_field())
            .unwrap_or_default(),
        attachments: set(attachments),
        form_ids: set(forms),
        template_defaults: set(defaults),
        ..Appointment::default()
    })
}
