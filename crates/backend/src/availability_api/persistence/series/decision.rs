//! Decisions and cancellations for an individual visit.
mod check_in;
use super::{
    AppointmentClock, Change, Outcome, Practitioner, Response, Store, Value, Visit, WebAuth,
    Window, field, message, plan, release, reply,
};
use uuid::Uuid;
use yc_shared::ecma_whitespace;

fn text(value: &Value) -> Option<&str> {
    value
        .as_str()
        .map(|s| s.trim_matches(ecma_whitespace))
        .filter(|s| !s.is_empty())
}

fn check_patient(store: &Store<'_>, org: &str, old: &Value, patient: &Value) -> Outcome<()> {
    let id = text(&patient["id"]);
    let owner = text(&patient["parent"]["id"]);
    let previous = text(&old["parent"]["id"]);
    if id == text(&old["id"]) && owner == previous {
        return Ok(());
    }
    let links = store.query(
        r#"SELECT 1 FROM "PatientOrganisation"
           WHERE "patientId"=$1 AND "organisationId"=$2 AND status='ACTIVE'
             AND (($3::text IS NULL AND $4::text IS NULL) OR EXISTS (
                 SELECT 1 FROM "ParentPatient" WHERE "patientId"=$1
                   AND "parentId"=$3 AND status='ACTIVE'
             )) LIMIT 1"#,
        &[&id, &org, &owner, &previous],
    )?;
    if links.is_empty() {
        return Err(message(404, "Companion not found"));
    }
    Ok(())
}

fn resolve_case(
    store: &Store<'_>,
    org: &str,
    id: Option<&str>,
    input: &Value,
) -> Outcome<Option<String>> {
    let patient = &input["patient"];
    let patient_id = text(&patient["id"]).unwrap_or_default();
    if let Some(id) = id {
        let rows = store.query(
            r#"SELECT "organisationId","patientId" FROM "Case" WHERE id=$1"#,
            &[&id],
        )?;
        let row = rows
            .first()
            .ok_or_else(|| message(404, "Case not found."))?;
        if field::<String>(row, "organisationId")? != org {
            return Err(message(409, "Appointment case organisation mismatch."));
        }
        if field::<String>(row, "patientId")? != patient_id {
            return Err(message(409, "Appointment case companion mismatch."));
        }
        return Ok(Some(id.into()));
    }
    if input["appointmentKind"] != "INPATIENT" {
        return Ok(None);
    }
    let id = Uuid::new_v4().to_string();
    store.write(
        r#"INSERT INTO "Case"
           (id,"organisationId","patientId","parentId",status,"appointmentKind",title,description,"updatedAt")
           VALUES ($1,$2,$3,$4,'active','INPATIENT','Inpatient case',$5,now() AT TIME ZONE 'UTC')"#,
        &[&id,&org,&patient_id,&text(&patient["parent"]["id"]),&text(&input["concern"])],
        Some(1),
    )?;
    Ok(Some(id))
}

fn check_encounter(
    store: &Store<'_>,
    org: &str,
    id: &str,
    case: Option<&str>,
    patient: &Value,
) -> Outcome<()> {
    let rows = store.query(
        r#"SELECT "caseId","organisationId","patientId" FROM "Encounter" WHERE id=$1"#,
        &[&id],
    )?;
    let row = rows
        .first()
        .ok_or_else(|| message(404, "Encounter not found."))?;
    if Some(field::<String>(row, "caseId")?.as_str()) != case {
        return Err(message(
            409,
            "Appointment encounter must belong to the selected case.",
        ));
    }
    if field::<String>(row, "organisationId")? != org {
        return Err(message(409, "Appointment encounter organisation mismatch."));
    }
    if field::<String>(row, "patientId")? != text(&patient["id"]).unwrap_or_default() {
        return Err(message(409, "Appointment encounter companion mismatch."));
    }
    Ok(())
}

fn accept(
    auth: &Practitioner<'_, '_>,
    org: &str,
    id: &str,
    current: &Value,
    body: &Value,
    clock: &AppointmentClock<'_>,
) -> Outcome<()> {
    let appointment = plan::details(body, org, clock)?;
    let Ok(input) = serde_json::to_value(&appointment) else {
        return Err(message(400, "The appointment details are invalid."));
    };
    let lead = text(&input["lead"]["id"])
        .ok_or_else(|| message(400, "Lead vet is required to approve an appointment."))?;
    if !auth.active_target(lead, org)? {
        return Err(message(
            403,
            "You are not associated with this organisation",
        ));
    }
    let start = plan::stamp(appointment.start_time)?;
    let end = plan::stamp(appointment.end_time)?;
    if end.millis() <= start.millis() {
        return Err(message(400, "endTime must be after startTime."));
    }
    let store = auth.store;
    let patient = &input["patient"];
    check_patient(store, org, &current["patient"], patient)?;
    let retained = |key: &str| input.get(key).unwrap_or(&current[key]);
    let case = resolve_case(store, org, text(retained("caseId")), &input)?;
    let encounter = text(retained("encounterId"));
    if let Some(encounter) = encounter {
        check_encounter(store, org, encounter, case.as_deref(), patient)?;
    }
    let visit = Visit {
        id: id.into(),
        index: 0,
        start,
        end,
        lead: None,
        room: text(&retained("room")["id"]).map(str::to_owned),
        upcoming: false,
    };
    super::hold_practitioners(store, org, &[lead])?;
    release(store, org, std::slice::from_ref(&visit.id))?;
    Window {
        org,
        lead: Some(lead),
        start,
        end,
    }
    .reserve(store, &visit)?;
    store.write(
        r#"UPDATE "Appointment" SET status='UPCOMING', patient=$3::jsonb->'patient',
             lead=$3->'lead', "supportStaff"=$3->'supportStaff',
             room=COALESCE($3->'room',room), "appointmentType"=$3->'appointmentType',
             "appointmentKind"=CASE WHEN $3->>'appointmentKind'='INPATIENT'
               THEN 'INPATIENT'::"AppointmentKind" ELSE 'OUTPATIENT'::"AppointmentKind" END,
             "appointmentDate"=$4, "startTime"=$4, "endTime"=$5,
             "timeSlot"=COALESCE(NULLIF($3->>'timeSlot',''),"timeSlot"),
             "durationMinutes"=COALESCE(NULLIF(($3->>'durationMinutes')::integer,0),"durationMinutes"),
             "isEmergency"=COALESCE(($3->>'isEmergency')::boolean,"isEmergency"),
             concern=COALESCE($3->>'concern',concern), attachments=$3->'attachments',
             "formIds"=ARRAY(SELECT jsonb_array_elements_text($3->'formIds')),
             "caseId"=$6, "encounterId"=$7, "updatedAt"=now() AT TIME ZONE 'UTC'
           WHERE "organisationId"=$1 AND id=$2 AND status IN ('REQUESTED','UPCOMING')"#,
        &[&org,&id,&input,&start.0,&end.0,&case,&encounter],
        Some(1),
    )?;
    Ok(())
}

pub(super) fn apply(
    auth: &Practitioner<'_, '_>,
    org: &str,
    id: &str,
    change: Change,
    body: &Value,
    clock: &AppointmentClock<'_>,
) -> Outcome<Response> {
    let store = auth.store;
    let rows = store.query(
        r#"SELECT to_jsonb(a) AS visit FROM "Appointment" a
           WHERE "organisationId"=$1 AND id=$2 FOR UPDATE"#,
        &[&org, &id],
    )?;
    let Some(row) = rows.first() else {
        return Err(message(404, "Appointment not found"));
    };
    let current: Value = field(row, "visit")?;
    if change == Change::CheckIn {
        return check_in::apply(store, org, id, &current, clock);
    }
    let status = current["status"].as_str().unwrap_or_default();
    let approving = change == Change::Accept;
    let cancelling = change == Change::Cancel;
    let (next, action) = if approving {
        ("UPCOMING", "approveRequestedFromPms")
    } else if cancelling {
        ("CANCELLED", "cancelAppointment")
    } else {
        ("CANCELLED", "rejectRequestedAppointment")
    };
    if !matches!(status, "REQUESTED" | "UPCOMING")
        && status != next
        && (approving || !matches!(status, "CHECKED_IN" | "IN_PROGRESS"))
    {
        return Err(message(
            409,
            &format!("Appointment cannot transition from {status} to {next} in {action}."),
        ));
    }
    let label = if approving {
        accept(auth, org, id, &current, body, clock)?;
        "Appointment accepted"
    } else {
        if cancelling {
            release(store, org, &[id.to_owned()])?;
        }
        store.write(
            r#"UPDATE "Appointment" SET status='CANCELLED', "updatedAt"=now() AT TIME ZONE 'UTC'
               WHERE "organisationId"=$1 AND id=$2"#,
            &[&org, &id],
            Some(1),
        )?;
        if cancelling {
            "Appointment cancelled"
        } else {
            "Appointment rejected"
        }
    };
    reply::one(store, org, id.into(), clock, label)
}
