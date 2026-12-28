//! Practice dashboard reads share the staff request's transaction.
use super::{
    Request, Response, StorageError, Store, field, instant,
    membership::{Practitioner, grants},
    message,
};
use crate::{
    dashboard_metrics::{
        self as metrics, Appointment, AppointmentQuery, Clock, Item, Metric, Movement, Read, Staff,
        StockQuery, Unavailable, Window, Zone,
    },
    utc,
};
use jiff::{
    Timestamp,
    tz::{AmbiguousOffset, TimeZone},
};
use postgres::Row;
use serde_json::Value;

#[cfg(test)]
mod tests;

impl Zone for TimeZone {
    fn local_ms(&self, ms: i64) -> Option<i64> {
        let instant = Timestamp::from_millisecond(ms).ok()?;
        Some(utc::millis(self.to_datetime(instant)))
    }

    fn utc_ms(&self, ms: i64) -> Option<i64> {
        // Keep the entire last civil day when its UTC endpoint still fits.
        // The pre-transition offset chooses the first repeated time and skips gaps.
        let offset = match self.to_ambiguous_timestamp(utc::from_millis(ms)?).offset() {
            AmbiguousOffset::Unambiguous { offset } => offset,
            AmbiguousOffset::Gap { before, .. } | AmbiguousOffset::Fold { before, .. } => before,
        };
        let instant = ms.checked_sub(i64::from(offset.seconds()) * 1_000)?;
        utc::from_millis(instant).map(utc::millis)
    }
}

struct Overview<'a, 'db> {
    db: &'a Store<'db>,
    member: Staff,
}

pub(super) fn handle(auth: &Practitioner<'_, '_>, request: &Request<'_>) -> Option<Response> {
    if request.method != "GET" {
        return None;
    }
    let (org, metric) = Metric::route(request.path)?;
    let permissions = match grants(auth, org) {
        Ok(granted) => granted,
        Err(reply) => return Some(reply),
    };
    let mut store = Overview {
        db: auth.store,
        member: Staff {
            actor: auth.user.to_owned(),
            organisation_id: org.to_owned(),
            active: true,
            analytics_view_any: permissions.iter().any(|p| p == "analytics:view:any"),
            revision: 0,
        },
    };
    // These reports use the server's local calendar, including daylight saving.
    let Ok(zone) = TimeZone::try_system() else {
        return Some(message(500, "Internal Server Error"));
    };
    let clock = Clock {
        now_ms: request.now.millis(),
        zone: &zone,
    };
    let reply = metrics::handle(&mut store, &clock, org, metric, request.query);
    Some(match serde_json::from_str(&reply.body) {
        Ok(body) => Response {
            status: reply.status,
            body,
        },
        Err(_) => message(500, "Internal Server Error"),
    })
}

impl From<StorageError> for Unavailable {
    fn from(_: StorageError) -> Self {
        Self
    }
}

fn appointment(row: &Row) -> Read<Appointment> {
    Ok(Appointment {
        organisation_id: field(row, "organisationId")?,
        start_ms: instant(row, "startTime")?.millis(),
        status: field(row, "status")?,
        lead: field::<Option<Value>>(row, "lead")?.unwrap_or(Value::Null),
    })
}

fn item(row: &Row) -> Read<Item> {
    Ok(Item {
        organisation_id: field(row, "organisationId")?,
        id: field(row, "id")?,
        name: field(row, "name")?,
        on_hand: field(row, "onHand")?,
    })
}

fn movement(row: &Row) -> Read<Movement> {
    Ok(Movement {
        item_id: field(row, "itemId")?,
        change: field(row, "change")?,
        created_ms: instant(row, "createdAt")?.millis(),
    })
}

impl metrics::Store for Overview<'_, '_> {
    fn staff(&self) -> Option<&Staff> {
        Some(&self.member)
    }

    fn appointments(
        &mut self,
        staff: &Staff,
        period: Window,
        query: AppointmentQuery,
    ) -> Read<Vec<Appointment>> {
        let leaders = query == AppointmentQuery::CompletedLeads;
        self.db
            .query(
                r#"SELECT "organisationId", "startTime", status::text,
                      CASE WHEN $4 THEN lead END AS lead
               FROM "Appointment"
               WHERE "organisationId" = $1 AND "startTime" BETWEEN $2 AND $3
                 AND (NOT $4 OR status = 'COMPLETED')"#,
                &[
                    &staff.organisation_id,
                    &utc::from_millis(period.from_ms),
                    &utc::from_millis(period.to_ms),
                    &leaders,
                ],
            )?
            .iter()
            .map(appointment)
            .collect()
    }

    fn items(&mut self, staff: &Staff, _: StockQuery) -> Read<Vec<Item>> {
        self.db.query(
            r#"SELECT id, "organisationId", name, "onHand" FROM "InventoryItem" WHERE "organisationId"=$1"#,
            &[&staff.organisation_id],
        )?.iter().map(item).collect()
    }

    fn negative_movements(
        &mut self,
        staff: &Staff,
        period: Window,
        ids: &[&str],
        _: StockQuery,
    ) -> Read<Vec<Movement>> {
        self.db
            .query(
                r#"SELECT m."itemId", m.change, m."createdAt"
               FROM "InventoryStockMovement" m
               JOIN "InventoryItem" i ON i.id = m."itemId"
               WHERE i."organisationId" = $1 AND m."itemId" = ANY($2) AND m.change < 0
                 AND m."createdAt" BETWEEN $3 AND $4"#,
                &[
                    &staff.organisation_id,
                    &ids,
                    &utc::from_millis(period.from_ms),
                    &utc::from_millis(period.to_ms),
                ],
            )?
            .iter()
            .map(movement)
            .collect()
    }
}
