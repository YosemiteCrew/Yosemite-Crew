//! Practice ratings and visit reviews for the companion app.
use super::*;
use postgres::{Client, IsolationLevel, Transaction};
use uuid::Uuid;

/// A new login starts a different generation.
#[derive(PartialEq, Eq)]
pub struct Subject {
    pub provider: String,
    pub user: String,
    pub generation: u64,
}

pub trait Session {
    fn current(&self) -> Outcome<Option<Subject>>;
}

impl From<postgres::Error> for Unavailable {
    fn from(_: postgres::Error) -> Self {
        Self
    }
}

struct Store<'a> {
    tx: Transaction<'a>,
    user: Subject,
}

/// Process one request on a blocking connection. There is no automatic replay.
pub fn serve(
    db: &mut Client,
    session: &impl Session,
    method: &str,
    path: &str,
    body: &Value,
) -> Response {
    routed(method, path, |route| {
        let Some(user) = session.current()? else {
            return Ok(message(401, "Authentication required."));
        };
        let tx = db
            .build_transaction()
            .isolation_level(IsolationLevel::Serializable)
            .start()?;
        let mut store = Store { tx, user };
        let result = dispatch(&mut store, route, body);
        if matches!(&result, Ok(r) if (200..300).contains(&r.status)) {
            if session.current()?.as_ref() != Some(&store.user) {
                store.tx.rollback()?;
                return Ok(message(401, "Authentication required."));
            }
            store.tx.commit()?;
        } else {
            store.tx.rollback()?;
        }
        result
    })
}

fn one(rows: u64) -> Outcome<()> {
    (rows == 1).then_some(()).ok_or(Unavailable)
}

impl Store<'_> {
    // Keep the relationship and appointment stable until the read or edit finishes.
    fn visits(&mut self, parent: &Parent, id: Option<&str>) -> Outcome<Vec<Appointment>> {
        let rows = self.tx.query(
            r#"SELECT a.id, a."organisationId", link."patientId", a.status::text AS status,
                   a.lead->'id' AS clinician, a.lead->'name' AS display, a.xmin::text AS revision,
                   COALESCE(jsonb_typeof(a.patient->'parent'), 'null') = 'null' AS missing_parent
               FROM "Appointment" a
               JOIN "ParentPatient" link ON link."patientId" = a.patient->>'id'
               WHERE link."parentId" = $1 AND link.status = 'ACTIVE'
                 AND (link.role = 'PRIMARY' OR
                     (link.role = 'CO_PARENT' AND link.permissions->'appointments' = 'true'::jsonb))
                 AND jsonb_typeof(a.patient->'id') = 'string'
                 AND (($2::text IS NULL AND a.patient#>'{parent,id}' = to_jsonb($1::text))
                     OR a.id = $2)
               ORDER BY a."startTime" DESC FOR SHARE OF a, link"#,
            &[&parent.id, &id],
        )?;
        rows.into_iter()
            .map(|row| {
                let (
                    Ok(id_key),
                    Ok(organisation_id),
                    Ok(patient_id),
                    Ok(status),
                    Ok(clinician),
                    Ok(display),
                    Ok(revision),
                    Ok(false),
                ) = (
                    row.try_get("id"),
                    row.try_get("organisationId"),
                    row.try_get("patientId"),
                    row.try_get::<_, String>("status"),
                    row.try_get("clinician"),
                    row.try_get("display"),
                    row.try_get("revision"),
                    row.try_get("missing_parent"),
                )
                else {
                    return Err(Unavailable);
                };
                let lead = practitioner(clinician, display, id.is_none() || status == "COMPLETED")?;
                Ok(Appointment {
                    id: id_key,
                    parent_id: parent.id.clone(),
                    organisation_id,
                    patient_id,
                    status,
                    lead,
                    revision,
                })
            })
            .collect()
    }

    fn saved(&mut self, p: &Parent, ids: &[&str]) -> Outcome<Vec<Saved>> {
        self.tx
            .query(
                r#"SELECT "appointmentId", rating, review, "practitionerName"
               FROM "OrganisationRating"
               WHERE "userId" = $1 AND "appointmentId" = ANY($2) AND "organizationId" IS NULL"#,
                &[&p.id, &ids],
            )?
            .into_iter()
            .map(|row| {
                let (Ok(appointment_id), Ok(rating), Ok(review), Ok(practitioner_name)) = (
                    row.try_get("appointmentId"),
                    row.try_get::<_, i32>("rating"),
                    row.try_get("review"),
                    row.try_get("practitionerName"),
                ) else {
                    return Err(Unavailable);
                };
                Ok(Saved {
                    appointment_id,
                    user_id: p.id.clone(),
                    rating: Some(rating.try_into().map_err(|_| Unavailable)?),
                    review,
                    practitioner_name,
                })
            })
            .collect()
    }
}

// Match the reference and display fields emitted by the appointment converter.
// In particular, a numeric identifier must never turn into a different clinician's text ID.
fn practitioner(id: Option<Value>, name: Option<Value>, read_name: bool) -> Outcome<Option<Lead>> {
    let id = match id {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(id)) => id,
        _ => return Err(Unavailable),
    };
    let key = trim(id.split('/').next().unwrap_or_default());
    if matches!(key.to_ascii_lowercase().as_str(), "" | "null" | "undefined") {
        return Ok(None);
    }
    let name = match name {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(name)) => name,
        _ if !read_name => return Ok(None),
        _ => return Err(Unavailable),
    };
    Ok(Some(Lead {
        id: key.into(),
        name,
    }))
}

impl Host for Store<'_> {
    fn verified_user(&mut self) -> Outcome<Option<String>> {
        Ok(Some(self.user.user.clone()))
    }
    fn parent(&mut self, id: &str) -> Outcome<Option<Parent>> {
        let row = self.tx.query_opt(
            r#"SELECT a."parentId", a.xmin::text AS revision FROM "AuthUser" a
               WHERE a."providerUserId"=$1 AND a."authProvider"::text=$2 FOR SHARE"#,
            &[&id, &self.user.provider],
        )?;
        let Some(row) = row else { return Ok(None) };
        let (Ok(parent), Ok(revision)) = (
            row.try_get::<_, Option<String>>("parentId"),
            row.try_get("revision"),
        ) else {
            return Err(Unavailable);
        };
        Ok(parent.map(|key| Parent {
            id: key,
            provider_user_id: id.into(),
            revision,
        }))
    }
    fn appointment(&mut self, p: &Parent, id: &str) -> Outcome<Option<Appointment>> {
        Ok(self.visits(p, Some(id))?.pop())
    }
    fn appointments(&mut self, p: &Parent) -> Outcome<Vec<Appointment>> {
        self.visits(p, None)
    }
    fn feedback(&mut self, target: &Target<'_>) -> Outcome<Option<Saved>> {
        Ok(self.saved(target.parent, &[&target.appointment.id])?.pop())
    }
    fn feedback_batch(&mut self, p: &Parent, items: &[&Appointment]) -> Outcome<Vec<Saved>> {
        let ids: Vec<_> = items.iter().map(|a| a.id.as_str()).collect();
        self.saved(p, &ids)
    }
    fn existing(&mut self, t: &Target<'_>) -> Outcome<Option<Existing>> {
        self.tx
            .query_opt(
                r#"SELECT id, xmin::text AS revision FROM "OrganisationRating"
               WHERE "appointmentId"=$1 AND "userId"=$2 AND "organizationId" IS NULL FOR UPDATE"#,
                &[&t.appointment.id, &t.parent.id],
            )?
            .map(|row| {
                let (Ok(id), Ok(revision)) = (row.try_get("id"), row.try_get("revision")) else {
                    return Err(Unavailable);
                };
                Ok(Existing {
                    appointment_id: t.appointment.id.clone(),
                    user_id: t.parent.id.clone(),
                    id,
                    revision,
                })
            })
            .transpose()
    }
    fn save(&mut self, t: &Target<'_>, data: FeedbackWrite<'_>) -> Outcome<Option<String>> {
        let rating = i32::from(data.rating);
        let id = &t.appointment.id;
        let user = &t.parent.id;
        let row = match data.operation {
            Write::Create { practitioner_id, practitioner_name } => self.tx.query_opt(
                r#"INSERT INTO "OrganisationRating"
                      (id,"userId","appointmentId","practitionerId","practitionerName",rating,review,"updatedAt")
                   VALUES ($1,$2,$3,$4,$5,$6,$7,CURRENT_TIMESTAMP)
                   ON CONFLICT ("appointmentId","userId") DO NOTHING RETURNING id"#,
                &[&Uuid::new_v4().to_string(),user,id,&practitioner_id,&practitioner_name,&rating,&data.review],
            )?,
            Write::Update(prior) => self.tx.query_opt(
                r#"UPDATE "OrganisationRating" SET rating=$1, review=$2, "updatedAt"=CURRENT_TIMESTAMP
                   WHERE id=$3 AND "appointmentId"=$4 AND "userId"=$5 AND xmin::text=$6
                     AND "organizationId" IS NULL RETURNING id"#,
                &[&rating,&data.review,&prior.id,id,user,&prior.revision],
            )?,
        };
        row.map(|r| r.try_get(0)).transpose().map_err(Into::into)
    }
    fn audit_safely(&mut self, a: Audit<'_>) -> Outcome<()> {
        let org = trim(a.organisation_id);
        let patient = trim(a.patient_id);
        if [org, patient]
            .iter()
            .any(|id| id.is_empty() || id.contains(['.', '$']))
        {
            return Err(Unavailable);
        }
        let rows = self.tx.execute(
            r#"INSERT INTO "AuditTrail"
                (id,"organisationId","patientId","eventType","actorType","actorId","actorName",
                 "entityType","entityId",metadata,"updatedAt")
               VALUES ($1,$2,$3,$4::text::"AuditEventType",'PARENT',$5,
                 (SELECT NULLIF(concat_ws(' ', NULLIF("firstName",''), NULLIF("lastName",'')),'')
                  FROM "Parent" WHERE id=$5),
                 'APPOINTMENT',$6,$7,CURRENT_TIMESTAMP)"#,
            &[
                &Uuid::new_v4().to_string(),
                &org,
                &patient,
                &a.event_type,
                &a.actor_id,
                &a.entity_id,
                &json!(a.metadata),
            ],
        )?;
        one(rows)
    }
    fn rate(
        &mut self,
        key: Practice<'_>,
        rating: &serde_json::Number,
        review: Option<&str>,
    ) -> Outcome<()> {
        let rating = rating
            .as_f64()
            .filter(|n| n.fract() == 0. && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(n))
            .ok_or(Unavailable)? as i32;
        // The displayed average and its source scores share this transaction.
        self.tx.query_one(
            r#"SELECT id FROM "Organization" WHERE id=$1 OR "fhirId"=$1 FOR UPDATE"#,
            &[&key.organisation_id],
        )?;
        one(self.tx.execute(
            r#"INSERT INTO "OrganisationRating"
                 (id,"organizationId","userId",rating,review,"updatedAt")
               VALUES ($1,$2,$3,$4,COALESCE($5::text,''),CURRENT_TIMESTAMP)
               ON CONFLICT ("organizationId","userId") DO UPDATE SET
                 rating=EXCLUDED.rating,review=COALESCE($5,"OrganisationRating".review),
                 "updatedAt"=CURRENT_TIMESTAMP
                 WHERE "OrganisationRating"."appointmentId" IS NULL"#,
            &[
                &Uuid::new_v4().to_string(),
                &key.organisation_id,
                &key.parent.id,
                &rating,
                &review,
            ],
        )?)
    }
    fn practice_rating(&mut self, k: Practice<'_>) -> Outcome<Option<PracticeRating>> {
        self.tx
            .query_opt(
                r#"SELECT rating, review FROM "OrganisationRating"
                 WHERE "organizationId"=$1 AND "userId"=$2 AND "appointmentId" IS NULL"#,
                &[&k.organisation_id, &k.parent.id],
            )?
            .map(|row| {
                let (Ok(rating), Ok(review)) =
                    (row.try_get::<_, i32>("rating"), row.try_get("review"))
                else {
                    return Err(Unavailable);
                };
                Ok(PracticeRating {
                    organization_id: k.organisation_id.into(),
                    user_id: k.parent.id.clone(),
                    rating: rating.into(),
                    review,
                })
            })
            .transpose()
    }
    fn aggregate(&mut self, k: Practice<'_>) -> Outcome<Aggregate> {
        let row = self.tx.query_one(
            r#"SELECT AVG(rating)::float8 AS average, COUNT(rating) AS votes,
                  (SELECT xmin::text FROM "Organization" WHERE id=$1 OR "fhirId"=$1) AS revision
               FROM "OrganisationRating" WHERE "organizationId"=$1 AND "appointmentId" IS NULL"#,
            &[&k.organisation_id],
        )?;
        let (Ok(average), Ok(count), Ok(revision)) = (
            row.try_get("average"),
            row.try_get::<_, i64>("votes"),
            row.try_get("revision"),
        ) else {
            return Err(Unavailable);
        };
        Ok(Aggregate {
            organisation_id: k.organisation_id.into(),
            average,
            count: Some(count.try_into().map_err(|_| Unavailable)?),
            revision,
        })
    }
    fn publish_statistics(
        &mut self,
        k: Practice<'_>,
        revision: &str,
        data: Statistics,
    ) -> Outcome<()> {
        let count = i32::try_from(data.rating_count).map_err(|_| Unavailable)?;
        one(self.tx.execute(
            r#"UPDATE "Organization" SET "averageRating"=$1, "ratingCount"=$2, "updatedAt"=CURRENT_TIMESTAMP
               WHERE (id=$3 OR "fhirId"=$3) AND xmin::text=$4"#,
            &[&data.average_rating, &count, &k.organisation_id, &revision],
        )?)
    }
}
