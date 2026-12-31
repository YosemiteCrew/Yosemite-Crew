//! Attach a visit to its case before marking the patient present.
use super::{
    AppointmentClock, Outcome, Response, Store, Uuid, Value, check_encounter, message, reply,
    resolve_case, text,
};
use crate::availability_api::persistence::Arrival;
use postgres::{Client, Error};

fn encounter(store: &Store<'_>, org: &str, id: &str, current: &Value) -> Outcome<(String, String)> {
    let patient = &current["patient"];
    let case = text(&current["caseId"]);
    if let Some(existing) = text(&current["encounterId"]) {
        check_encounter(store, org, existing, case, patient)?;
    }
    let case = match resolve_case(store, org, case, current)? {
        Some(case) => case,
        None => {
            let case = Uuid::new_v4().to_string();
            store.write(
                r#"INSERT INTO "Case"
                    (id,"organisationId","patientId","parentId",status,"appointmentKind",title,description,"updatedAt")
                   VALUES ($1,$2,$3,$4,'active','OUTPATIENT','Outpatient case',$5,now() AT TIME ZONE 'UTC')"#,
                &[&case,&org,&text(&patient["id"]).unwrap_or_default(),&text(&patient["parent"]["id"]),&current["concern"].as_str()],
                Some(1),
            )?;
            case
        }
    };
    if let Some(existing) = text(&current["encounterId"]) {
        return Ok((case, existing.to_owned()));
    }
    let encounter = Uuid::new_v4().to_string();
    store.write(
        r#"INSERT INTO "Encounter"
           (id,"caseId","organisationId","patientId","parentId",status,"encounterClass",
             "appointmentKind",title,reason,"periodStart","periodEnd","updatedAt")
           SELECT $1,$2,"organisationId",$3,$4,'arrived',
                  CASE WHEN "appointmentKind"='INPATIENT' THEN 'IMP' ELSE 'AMB' END,
                  "appointmentKind","appointmentType"->>'name',concern,"startTime","endTime",now() AT TIME ZONE 'UTC'
           FROM "Appointment" WHERE "organisationId"=$5 AND id=$6"#,
        &[&encounter,&case,&text(&patient["id"]).unwrap_or_default(),&text(&patient["parent"]["id"]),&org,&id],
        Some(1),
    )?;
    Ok((case, encounter))
}

pub(super) fn apply(
    store: &Store<'_>,
    org: &str,
    id: &str,
    current: &Value,
    clock: &AppointmentClock<'_>,
) -> Outcome<Response> {
    let status = current["status"].as_str().unwrap_or_default();
    if !matches!(status, "UPCOMING" | "CHECKED_IN") {
        return Err(message(
            409,
            &format!(
                "Appointment cannot transition from {status} to CHECKED_IN in checkInAppointment."
            ),
        ));
    }
    let (case, encounter) = encounter(store, org, id, current)?;
    store.write(
        r#"UPDATE "Appointment" SET status='CHECKED_IN', "caseId"=$3, "encounterId"=$4,
             "updatedAt"=now() AT TIME ZONE 'UTC'
           WHERE "organisationId"=$1 AND id=$2 AND status IN ('UPCOMING','CHECKED_IN')"#,
        &[&org, &id, &case, &encounter],
        Some(1),
    )?;
    store.arrival.set(Some(Arrival {
        practice: org.into(),
        appointment: id.into(),
        encounter,
    }));
    reply::one(store, org, id.into(), clock, "Appointment checked in")
}

impl Arrival {
    pub(in crate::availability_api::persistence) fn record(
        self,
        client: &mut Client,
    ) -> Result<(), Error> {
        let mut tx = client.transaction()?;
        tx.batch_execute("SET LOCAL statement_timeout = '2s'")?;
        // Serialize repeated arrivals before consulting the front desk list.
        let row = tx.query_opt(
            r#"SELECT patient FROM "Appointment"
               WHERE "organisationId"=$1 AND id=$2 AND "encounterId"=$3 AND status='CHECKED_IN'
               FOR UPDATE"#,
            &[&self.practice, &self.appointment, &self.encounter],
        )?;
        let Some(row) = row else { return Ok(()) };
        let patient: Value = row.try_get("patient")?;
        if let (Some(patient), Some(client)) =
            (text(&patient["id"]), text(&patient["parent"]["id"]))
        {
            tx.execute(
                r#"INSERT INTO "PatientCheckIn"
                   (id,"organisationId","patientId","clientId","appointmentId","arrivedAt","waitStartedAt","updatedAt")
                   SELECT $1,$2,$3,$4,$5,t,t,t FROM (SELECT now() AT TIME ZONE 'UTC' AS t) stamp
                   WHERE NOT EXISTS (SELECT FROM "PatientCheckIn" WHERE "appointmentId"=$5 AND "organisationId"=$2)"#,
                &[&Uuid::new_v4().to_string(),&self.practice,&patient,&client,&self.appointment]
            )?;
        }
        tx.commit()
    }
}
