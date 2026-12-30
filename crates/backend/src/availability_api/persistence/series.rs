//! Handle appointment requests and changes to recurring visits.
mod decision;
mod plan;
mod reply;

use super::{
    Request, Response, Store, Timestamp, Value, WebAuth, field, instant, json,
    membership::Practitioner, message,
};
use crate::availability_api::{Occupancy, Scope, Source, Storage};
use plan::Plan;
use yc_shared::appointment::AppointmentClock;

type Outcome<T> = Result<T, Response>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Accept,
    Reject,
    CheckIn,
    Preview,
    Move,
    Cancel,
}

impl Change {
    fn individual(self, body: &Value) -> Outcome<bool> {
        match self {
            Self::Accept | Self::Reject | Self::CheckIn => Ok(true),
            Self::Preview | Self::Move => Ok(false),
            Self::Cancel => {
                let invalid = || message(400, "The cancellation scope is invalid.");
                if (!body.is_null() && !body.is_object())
                    || body.get("reason").is_some_and(|s| !s.is_string())
                {
                    return Err(invalid());
                }
                match body.get("scope") {
                    None => Ok(true),
                    Some(scope) if scope == "this" => Ok(true),
                    Some(scope) if scope == "following" => Ok(false),
                    Some(_) => Err(invalid()),
                }
            }
        }
    }
}

pub(super) fn handle(
    store: &Store<'_>,
    auth: &Practitioner<'_, '_>,
    request: &Request<'_>,
    path: &str,
) -> Response {
    let parts: Vec<_> = path.trim_end_matches('/').split('/').collect();
    let (id, change) = match (request.method, parts.as_slice()) {
        ("PATCH", [_, id, "accept"]) => (*id, Change::Accept),
        ("PATCH", [_, id, "reject"]) => (*id, Change::Reject),
        ("PATCH", [_, id, "checkin"]) => (*id, Change::CheckIn),
        ("POST", [_, id, "series", "reschedule-preview"]) => (*id, Change::Preview),
        ("PATCH", [_, id]) if request.query["scope"] == "following" => (*id, Change::Move),
        ("PATCH", [_, id, "cancel"]) => (*id, Change::Cancel),
        _ => return message(404, "Not found"),
    };
    perform(store, auth, request, id, change).unwrap_or_else(|error| error)
}

struct Visit {
    id: String,
    index: i32,
    start: Timestamp,
    end: Timestamp,
    lead: Option<String>,
    room: Option<String>,
    upcoming: bool,
}

fn active_visits(store: &Store<'_>, org: &str, series: &str, index: i32) -> Outcome<Vec<Visit>> {
    let rows = store.query(
        r#"SELECT id, "recurrenceSeriesIndex", "startTime", "endTime",
                  (isfinite("startTime") AND "startTime" >= TIMESTAMP '10000-01-01')
                  OR (isfinite("endTime") AND "endTime" >= TIMESTAMP '10000-01-01') AS outside_calendar,
                  status='UPCOMING' AS upcoming,
                  CASE WHEN jsonb_typeof(lead->'id')='string' THEN lead->>'id' END AS vet,
                  CASE WHEN jsonb_typeof(room->'id')='string' THEN room->>'id' END AS room
           FROM "Appointment" WHERE "organisationId"=$1 AND "recurrenceSeriesId"=$2
             AND "recurrenceSeriesIndex" >= $3 AND status IN ('REQUESTED', 'UPCOMING')
           ORDER BY "recurrenceSeriesIndex", id FOR UPDATE"#,
        &[&org, &series, &index],
    )?;
    rows.iter()
        .map(|row| {
            if field(row, "outside_calendar")? {
                return Err(plan::invalid_date());
            }
            let target = |key| {
                field::<Option<String>>(row, key).map(|s| s.filter(|id| !id.trim().is_empty()))
            };
            Ok(Visit {
                id: field(row, "id")?,
                index: field(row, "recurrenceSeriesIndex")?,
                start: instant(row, "startTime")?,
                end: instant(row, "endTime")?,
                upcoming: field(row, "upcoming")?,
                lead: target("vet")?,
                room: target("room")?,
            })
        })
        .collect()
}

fn perform(
    store: &Store<'_>,
    auth: &Practitioner<'_, '_>,
    request: &Request<'_>,
    id: &str,
    change: Change,
) -> Outcome<Response> {
    let rows = store.query(
        r#"SELECT "organisationId", "recurrenceSeriesId", "recurrenceSeriesIndex",
                  "recurrenceTimeZone", "startTime" FROM "Appointment" WHERE id=$1"#,
        &[&id],
    )?;
    let selected = rows
        .first()
        .ok_or_else(|| message(404, "Appointment not found"))?;
    let org: String = field(selected, "organisationId")?;
    let permissions = auth
        .permissions(auth.user, &org)?
        .ok_or_else(|| message(403, "You are not associated with this organisation"))?;
    if !permissions.iter().any(|p| p == "appointments:edit:any") {
        return Err(message(403, "Forbidden – insufficient permissions"));
    }

    let at = yc_shared::companion::Date::from_unix_ms(request.now.millis())
        .ok_or_else(|| message(500, "Invalid appointment date"))?;
    let now = || at.clone();
    let clock = AppointmentClock::utc(&now);
    if change.individual(request.body)? {
        return decision::apply(auth, &org, id, change, request.body, &clock);
    }

    let series = field::<Option<String>>(selected, "recurrenceSeriesId")?.unwrap_or_default();
    let index = field::<Option<i32>>(selected, "recurrenceSeriesIndex")?.unwrap_or_default();
    let zone = field::<Option<String>>(selected, "recurrenceTimeZone")?.unwrap_or_default();
    let cancel = change == Change::Cancel;
    if series.is_empty() || index < 1 || (!cancel && zone.is_empty()) {
        return Err(message(
            400,
            if cancel {
                "This appointment does not have a cancellable series."
            } else {
                "This appointment does not have a reschedulable series."
            },
        ));
    }
    let visits = active_visits(store, &org, &series, index)?;
    if !visits.iter().any(|v| v.id == id) {
        return Err(message(
            409,
            if cancel {
                "Only requested or upcoming appointments can be cancelled."
            } else {
                "Only requested or upcoming appointments can be rescheduled."
            },
        ));
    }
    let ids: Vec<_> = visits.iter().map(|v| v.id.clone()).collect();
    if cancel {
        release(store, &org, &ids)?;
        store.write(
            r#"UPDATE "Appointment" SET status='CANCELLED', "updatedAt"=now() AT TIME ZONE 'UTC'
               WHERE "organisationId"=$1 AND id=ANY($2) AND status IN ('UPCOMING','REQUESTED')"#,
            &[&org, &ids],
            Some(ids.len() as u64),
        )?;
        return reply::finish(store, &org, &ids, &clock, "Appointment cancelled");
    }

    let plan = Plan::from_request(
        request.body,
        &org,
        &zone,
        instant(selected, "startTime")?,
        &clock,
    )?;
    let new_lead = plan.lead.as_ref().and_then(|v| v["id"].as_str());
    if let Some(lead) = new_lead
        && !auth.active_target(lead, &org)?
    {
        return Err(message(
            403,
            "You are not associated with this organisation",
        ));
    }
    let preview = change == Change::Preview;
    if !preview {
        let leads: Vec<_> = visits
            .iter()
            .filter(|v| v.upcoming)
            .filter_map(|v| new_lead.or(v.lead.as_deref()))
            .collect();
        hold_practitioners(store, &org, &leads)?;
        release(store, &org, &ids)?;
    }
    let mut list = Vec::new();
    for visit in visits {
        let (start, end, slot) = plan.window(visit.start, visit.id == id)?;
        let next = Window {
            org: &org,
            lead: new_lead.or(visit.lead.as_deref()),
            start,
            end,
        };
        if preview {
            let conflict = next.conflict(store, &visit, Some(&ids))?.is_some();
            list.push(json!({
                "appointmentId": visit.id,
                "recurrenceSeriesIndex": visit.index,
                "startTime": start,
                "endTime": end,
                "hasConflict": conflict
            }));
        } else {
            next.save(store, &visit, &plan, &slot)?;
        }
    }
    if preview {
        return Ok(Response {
            status: 200,
            body: json!({"message":"Series reschedule preview ready","data":list}),
        });
    }
    reply::finish(store, &org, &ids, &clock, "Appointment updated")
}

// Take every affected practitioner's turn in the same order across series.
// A waiter with an older snapshot can retry once the earlier visit has committed.
fn hold_practitioners(store: &Store<'_>, org: &str, leads: &[&str]) -> Outcome<()> {
    store.query(
        r#"SELECT pg_advisory_xact_lock(slot) FROM (
               SELECT DISTINCT hashtextextended(ARRAY[$1::text, lead]::text, 39143) AS slot
               FROM unnest($2::text[]) AS leads(lead) ORDER BY slot
           ) AS slots"#,
        &[&org, &leads],
    )?;
    Ok(())
}

fn release(store: &Store<'_>, org: &str, ids: &[String]) -> Outcome<()> {
    store.write(
        r#"DELETE FROM "Occupancy" WHERE "organisationId"=$1
           AND "sourceType"='APPOINTMENT' AND "referenceId"=ANY($2)"#,
        &[&org, &ids],
        None,
    )?;
    Ok(())
}

struct Window<'a> {
    org: &'a str,
    lead: Option<&'a str>,
    start: Timestamp,
    end: Timestamp,
}

impl Window<'_> {
    fn conflict(
        &self,
        store: &Store<'_>,
        visit: &Visit,
        preview_ids: Option<&[String]>,
    ) -> Outcome<Option<&'static str>> {
        let held = visit.upcoming && visit.start == self.start && visit.end == self.end;
        let staff = self
            .lead
            .filter(|v| !held || Some(*v) != visit.lead.as_deref());
        let room = visit
            .room
            .as_deref()
            .filter(|_| preview_ids.is_none() && !held);
        let from = self.start.0;
        let to = self.end.0;
        let blocked = store.query(
            r#"SELECT "targetType"='ROOM' AS room FROM "CalendarBlock"
               WHERE "organisationId"=$1 AND "startAt"<$3 AND "endAt">$2
                 AND (("targetType"='STAFF' AND "targetId"=$4)
                   OR ("targetType"='ROOM' AND "targetId"=$5)) LIMIT 1"#,
            &[&self.org, &from, &to, &staff, &room],
        )?;
        if let Some(block) = blocked.first() {
            return Ok(Some(if field(block, "room")? {
                "The selected room is blocked for this time."
            } else {
                "The selected vet is blocked for this time."
            }));
        }
        let busy = store.query(
            r#"SELECT id FROM "Occupancy"
               WHERE "organisationId"=$1 AND "userId"=$2 AND "startTime"<$4 AND "endTime">$3
                 AND ("sourceType"<>'APPOINTMENT' OR "referenceId" IS NULL
                      OR "referenceId"<>ALL($5)) LIMIT 1"#,
            &[
                &self.org,
                &self.lead,
                &from,
                &to,
                &preview_ids.unwrap_or_default(),
            ],
        )?;
        Ok((!busy.is_empty()).then_some("Selected vet is not available for this slot."))
    }

    fn reserve(&self, mut store: &Store<'_>, visit: &Visit) -> Outcome<()> {
        if let Some(reason) = self.conflict(store, visit, None)? {
            return Err(message(409, reason));
        }
        if let Some(user) = self.lead {
            store.insert(
                Scope {
                    org: self.org,
                    user,
                },
                vec![Occupancy {
                    start_time: self.start,
                    end_time: self.end,
                    source_type: Source::Appointment,
                    reference_id: Some(visit.id.clone()),
                }],
                false,
            )?;
        }
        Ok(())
    }

    fn save(&self, store: &Store<'_>, visit: &Visit, plan: &Plan, slot: &str) -> Outcome<()> {
        if visit.upcoming {
            self.reserve(store, visit)?;
        }
        store.write(
            r#"UPDATE "Appointment" SET "startTime"=$3, "appointmentDate"=$3, "endTime"=$4,
                  "timeSlot"=$5, "durationMinutes"=$6, lead=COALESCE($7,lead),
                  "updatedAt"=now() AT TIME ZONE 'UTC'
               WHERE "organisationId"=$1 AND id=$2 AND status IN ('UPCOMING','REQUESTED')"#,
            &[
                &self.org,
                &visit.id,
                &self.start.0,
                &self.end.0,
                &slot,
                &plan.minutes,
                &plan.lead,
            ],
            Some(1),
        )?;
        Ok(())
    }
}
