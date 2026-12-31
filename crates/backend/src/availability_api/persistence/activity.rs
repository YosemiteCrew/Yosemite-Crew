//! Practice activity and individual timelines share the staff request transaction.
use super::{
    Request, Response, Store, field,
    membership::{Practitioner, grants, requested},
};
use crate::{
    activity_history::{
        self, Detail, FeedQuery, HistoryQuery, Membership, ReadError, ScopedSummary, Subject,
    },
    utc,
};
use http::HeaderValue;
use jiff::{civil::DateTime, tz::TimeZone};
use postgres::types::Json;
use serde_json::value::RawValue;
use yc_shared::companion::Date;

struct Activity<'a, 'db> {
    db: &'a Store<'db>,
    member: Membership,
}

pub(super) fn handle(
    auth: &Practitioner<'_, '_>,
    request: &Request<'_>,
    headers: &[HeaderValue],
) -> Result<Response, Response> {
    let org = requested(request, headers)?;
    // The membership row stays locked for this request. A later request always
    // obtains a new snapshot, including when it resumes a saved page.
    let mut store = Activity {
        db: auth.store,
        member: Membership {
            organisation_id: org.to_owned(),
            active: true,
            permissions: grants(auth, org)?,
            revision: 0,
        },
    };
    let body = (!request.body.is_null()).then_some(request.body);
    Ok(activity_history::handle(
        &mut store,
        request.method,
        request.path,
        body,
    ))
}

impl From<super::StorageError> for ReadError {
    fn from(_: super::StorageError) -> Self {
        Self::Unavailable
    }
}

fn wall_time(ms: i64) -> Result<DateTime, ReadError> {
    // History filters accept a date before checking its four-digit UTC year.
    utc::from_millis(ms)
        .filter(|at| at.year() >= 0)
        .ok_or(ReadError::Unavailable)
}

impl activity_history::Store for Activity<'_, '_> {
    fn membership(&self) -> Option<Membership> {
        Some(self.member.clone())
    }

    fn local_time(&self, input: &str) -> Option<Date> {
        // Resolve wall time before testing the UTC year. A January midnight
        // can still be in December. Outside the clock's range, shift whole
        // Gregorian cycles to preserve weekdays and recurring transitions.
        const YEAR_ZERO: i64 = -62_167_219_200_000;
        const CYCLE: i64 = 146_097 * 86_400_000;
        let local = input.parse::<Date>().ok()?.unix_ms();
        let cycle = (local - YEAR_ZERO).div_euclid(CYCLE);
        // The last full 400-year block before the clock limit ends in 9599.
        let shift = (cycle - cycle.clamp(0, 23)) * CYCLE;
        let civil = utc::from_millis(local - shift)?;
        let stamp = TimeZone::system().to_timestamp(civil).ok()?;
        Date::from_unix_ms(stamp.as_millisecond() + shift)
    }

    fn feed(
        &mut self,
        member: &Membership,
        query: &FeedQuery,
    ) -> Result<Vec<ScopedSummary>, ReadError> {
        let after = query.after.as_ref();
        let time = after.map(|p| wall_time(p.millis)).transpose()?;
        let id = after.map(|p| p.id.as_str());
        self.db
            .query(
                r#"SELECT row_to_json(entry) AS summary FROM (
                     SELECT id, "patientId", "eventType", "actorType", "actorName", "entityType",
                            to_char("occurredAt",'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS "occurredAt"
                     FROM "AuditTrail" AS activity
                     WHERE "organisationId" = $1 AND ($2::timestamp IS NULL
                           OR (activity."occurredAt", id) < ($2, $3))
                     ORDER BY activity."occurredAt" DESC, id DESC
                     LIMIT $4
                   ) AS entry"#,
                &[&member.organisation_id, &time, &id, &(query.take as i64)],
            )?
            .into_iter()
            .map(|row| {
                let Json(entry) = field(&row, "summary")?;
                Ok(ScopedSummary {
                    organisation_id: member.organisation_id.clone(),
                    entry,
                })
            })
            .collect()
    }

    fn history(
        &mut self,
        member: &Membership,
        query: &HistoryQuery,
    ) -> Result<Vec<Detail>, ReadError> {
        let before = query
            .before
            .as_ref()
            .map(|d| wall_time(d.unix_ms()))
            .transpose()?;
        let (patient, appointment, events, entities) = match &query.subject {
            Subject::Companion {
                patient_id,
                events,
                entities,
            } => (
                Some(patient_id),
                None,
                (!events.is_empty()).then_some(events),
                (!entities.is_empty()).then_some(entities),
            ),
            Subject::Appointment(id) => (None, Some(id), None, None),
        };
        let rows = self.db.query(
            r#"SELECT row_to_json(entry) AS document FROM (
                 SELECT id, "organisationId", "patientId", "eventType", "actorType",
                        "actorId", "actorName", "entityType", "entityId", metadata,
                        to_char("occurredAt",'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS "occurredAt",
                        to_char("createdAt",'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS "createdAt",
                        to_char("updatedAt",'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS "updatedAt"
                 FROM "AuditTrail" AS activity
                 WHERE "organisationId" = $1
                   AND ($2::timestamp IS NULL OR activity."occurredAt" < $2)
                   AND (("patientId" = $3
                         AND ($5::text[] IS NULL OR "eventType" = ANY($5::text[]::"AuditEventType"[]))
                         AND ($6::text[] IS NULL OR "entityType" = ANY($6::text[]::"AuditEntityType"[])))
                        OR ($4::text IS NOT NULL AND (
                            ("entityType" = 'APPOINTMENT' AND "entityId" = $4)
                            OR metadata->'appointmentId' = to_jsonb($4::text))))
                 ORDER BY activity."occurredAt" DESC
                 LIMIT $7
               ) AS entry"#,
            &[&member.organisation_id, &before, &patient, &appointment, &events, &entities, &(query.take as i64)],
        )?;
        rows.iter()
            .map(|row| {
                let Json(raw): Json<Box<RawValue>> = field(row, "document")?;
                Detail::from_json(raw)
            })
            .collect()
    }
}
