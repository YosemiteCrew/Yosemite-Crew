//! Handle each practice request in a single transaction.
mod activity;
mod dashboard;
pub(super) mod developer;
mod finance;
pub mod identity;
mod inventory;
mod locations;
mod membership;
mod patient_flags;
mod search;
mod series;
use super::{
    Base, Db, Occupancy, OccupancyRow, OccupancyWindow, Range, Request, Response, Schedule, Scope,
    Storage, StorageError, Timestamp, WebAuth, Weekly, handle, message,
};
use jiff::civil::DateTime;
use postgres::{
    Client, Error, IsolationLevel, Row, Transaction,
    error::SqlState,
    types::{FromSqlOwned, ToSql},
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use uuid::Uuid;

const FAILURE: &str = "Unable to load or save availability";
const INVALID: StorageError = StorageError("Invalid availability record");

fn retryable(error: &Error) -> bool {
    matches!(
        error.code(),
        Some(&SqlState::T_R_SERIALIZATION_FAILURE | &SqlState::T_R_DEADLOCK_DETECTED)
    )
}

/// Run on the server's blocking connection worker with the verified web session.
/// Re-read the entire week after a concurrent edit. Never replay a lost reply.
pub fn dispatch(client: &mut Client, request: Request<'_>, auth: &impl WebAuth) -> Response {
    transaction(client, |mut store| {
        handle(Request { ..request }, auth, &mut store)
    })
}

pub(super) type NameOrder = dyn Fn(&str, &str) -> std::cmp::Ordering + Send + Sync;

pub(super) fn web(
    client: &mut Client,
    request: Request<'_>,
    principal: &identity::Principal,
    organisations: &[http::HeaderValue],
    order: Option<&NameOrder>,
) -> Response {
    transaction(client, |mut store| {
        let user = match principal.practitioner(store) {
            Ok(id) => id,
            Err(error) => return error.into(),
        };
        let auth = membership::Practitioner { user: &user, store };
        if let Some(response) = dashboard::handle(&auth, &request) {
            return response;
        }
        if crate::activity_history::matches(request.method, request.path) {
            return activity::handle(&auth, &request, organisations).unwrap_or_else(|error| error);
        }
        if let Some(response) = patient_flags::handle(&auth, &request) {
            return response;
        }
        if let Some(response) = search::handle(&auth, &request, order) {
            return response;
        }
        if let Some(response) = inventory::handle(&auth, &request) {
            return response;
        }
        if let Some(result) = locations::handle(&auth, &request, organisations, order) {
            return result.unwrap_or_else(|error| error);
        }
        if let Some(path) = request.path.strip_prefix("/v1/finance/organisation/") {
            return finance::handle(&auth, &request, path).unwrap_or_else(|error| error);
        }
        if let Some(path) = request.path.strip_prefix("/fhir/v1/appointment/pms/") {
            return series::handle(store, &auth, &request, path);
        }
        handle(Request { ..request }, &auth, &mut store)
    })
}

fn transaction(client: &mut Client, call: impl Fn(&Store<'_>) -> Response) -> Response {
    transaction_with(client, call, || message(500, FAILURE))
}

fn transaction_with(
    client: &mut Client,
    call: impl Fn(&Store<'_>) -> Response,
    failure: impl Fn() -> Response,
) -> Response {
    // Let a competing booking finish committing before we read the slot again.
    for delay_ms in [0, 20, 100] {
        if delay_ms != 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
        }
        let (response, arrival) = {
            let Ok(tx) = client
                .build_transaction()
                .isolation_level(IsolationLevel::Serializable)
                .start()
            else {
                return failure();
            };
            let store = Store {
                tx: RefCell::new(tx),
                retry: Cell::new(false),
                arrival: Cell::new(None),
            };
            let response = call(&store);
            let tx = store.tx.into_inner();
            if !(200..300).contains(&response.status) {
                if tx.rollback().is_err() {
                    return failure();
                }
                if store.retry.get() {
                    continue;
                }
                return response;
            }
            match tx.commit() {
                Ok(()) => (response, store.arrival.into_inner()),
                Err(error) if retryable(&error) => continue,
                Err(_) => return failure(),
            }
        };
        if let Some(arrival) = arrival {
            // A delay on the front desk list must not undo the visit.
            let _ = arrival.record(client);
        }
        return response;
    }
    failure()
}

struct Store<'a> {
    tx: RefCell<Transaction<'a>>,
    retry: Cell<bool>,
    arrival: Cell<Option<Arrival>>,
}

struct Arrival {
    practice: String,
    appointment: String,
    encounter: String,
}

fn field<T: FromSqlOwned>(row: &Row, name: &str) -> Db<T> {
    row.try_get(name).map_err(|_| INVALID)
}

fn instant(row: &Row, name: &str) -> Db<Timestamp> {
    field::<DateTime>(row, name).map(Timestamp)
}

fn read_json<T: DeserializeOwned>(row: &Row, name: &str) -> Db<T> {
    serde_json::from_value(field(row, name)?).map_err(|_| INVALID)
}

fn bounds(range: Range) -> (DateTime, DateTime, bool) {
    let (from, to, inclusive) = match range {
        Range::Open { from, to } => (from, to, false),
        Range::Inclusive { from, to } => (from, to, true),
    };
    (from.0, to.0, inclusive)
}

impl Store<'_> {
    fn failed(&self, err: Error) -> StorageError {
        self.retry.set(retryable(&err));
        StorageError(FAILURE)
    }

    fn query(&self, sql: &str, params: &[&(dyn ToSql + Sync)]) -> Db<Vec<Row>> {
        self.tx
            .borrow_mut()
            .query(sql, params)
            .map_err(|e| self.failed(e))
    }

    fn write(&self, sql: &str, params: &[&(dyn ToSql + Sync)], count: Option<u64>) -> Db<()> {
        let changed = self
            .tx
            .borrow_mut()
            .execute(sql, params)
            .map_err(|e| self.failed(e))?;
        if count.is_some_and(|expected| changed != expected) {
            return Err(StorageError(FAILURE));
        }
        Ok(())
    }

    fn schedules(&self, org: &str, user: Option<&str>) -> Db<Vec<Base>> {
        self.query(
            r#"SELECT id, "organisationId", "userId", "createdAt", "updatedAt",
                      jsonb_build_object('dayOfWeek', "dayOfWeek", 'slots', slots) AS schedule
               FROM "BaseAvailability"
               WHERE "organisationId" = $1 AND ($2::text IS NULL OR "userId" = $2)
               ORDER BY "userId", "dayOfWeek""#,
            &[&org, &user],
        )?
        .iter()
        .map(|row| {
            Ok(Base {
                id: field(row, "id")?,
                organisation_id: field(row, "organisationId")?,
                user_id: field(row, "userId")?,
                schedule: read_json(row, "schedule")?,
                created_at: instant(row, "createdAt")?,
                updated_at: instant(row, "updatedAt")?,
            })
        })
        .collect()
    }
}

impl Storage for &Store<'_> {
    fn base(&self, scope: Scope<'_>) -> Db<Vec<Base>> {
        self.schedules(scope.org, Some(scope.user))
    }

    fn base_all(&self, org: &str) -> Db<Vec<Base>> {
        self.schedules(org, None)
    }

    fn replace_base(&mut self, scope: Scope<'_>, rows: Vec<Schedule>) -> Db<()> {
        self.write(
            r#"DELETE FROM "BaseAvailability" WHERE "organisationId" = $1 AND "userId" = $2"#,
            &[&scope.org, &scope.user],
            None,
        )?;
        let entries = rows.iter().map(|day| {
            json!({"id": Uuid::new_v4().to_string(), "dayOfWeek":day.day_of_week, "slots":day.slots})
        }).collect();
        self.write(
            r#"INSERT INTO "BaseAvailability"
                   (id, "organisationId", "userId", "dayOfWeek", slots, "createdAt", "updatedAt")
               SELECT id, $1, $2, "dayOfWeek"::"DayOfWeek", slots,
                      now() AT TIME ZONE 'UTC', now() AT TIME ZONE 'UTC'
               FROM jsonb_to_recordset($3) AS x(id text, "dayOfWeek" text, slots jsonb)"#,
            &[&scope.org, &scope.user, &Value::Array(entries)],
            Some(rows.len() as u64),
        )
    }

    fn weekly(&self, scope: Scope<'_>, monday: Timestamp) -> Db<Option<Weekly>> {
        self.query(
            r#"SELECT id, "organisationId", "userId", "weekStartDate", overrides, "createdAt"
               FROM "WeeklyAvailabilityOverride"
               WHERE "organisationId" = $1 AND "userId" = $2 AND "weekStartDate" = $3"#,
            &[&scope.org, &scope.user, &monday.0],
        )?
        .first()
        .map(|row| {
            Ok(Weekly {
                id: field(row, "id")?,
                organisation_id: field(row, "organisationId")?,
                user_id: field(row, "userId")?,
                week_start_date: instant(row, "weekStartDate")?,
                overrides: read_json(row, "overrides")?,
                created_at: instant(row, "createdAt")?,
            })
        })
        .transpose()
    }

    fn upsert_week(&mut self, scope: Scope<'_>, monday: Timestamp, rows: Vec<Schedule>) -> Db<()> {
        self.write(
            r#"INSERT INTO "WeeklyAvailabilityOverride"
                   (id, "organisationId", "userId", "weekStartDate", overrides, "createdAt", "updatedAt")
               VALUES ($1, $2, $3, $4, $5, now() AT TIME ZONE 'UTC', now() AT TIME ZONE 'UTC')
               ON CONFLICT ("userId", "organisationId", "weekStartDate")
               DO UPDATE SET overrides = excluded.overrides, "updatedAt" = excluded."updatedAt""#,
            &[&Uuid::new_v4().to_string(), &scope.org, &scope.user, &monday.0, &json!(rows)],
            Some(1),
        )
    }

    fn delete_week(&mut self, scope: Scope<'_>, monday: Timestamp) -> Db<()> {
        self.write(
            r#"DELETE FROM "WeeklyAvailabilityOverride"
               WHERE "organisationId" = $1 AND "userId" = $2 AND "weekStartDate" = $3"#,
            &[&scope.org, &scope.user, &monday.0],
            None,
        )
    }

    fn occupancies(&self, scope: Scope<'_>, range: Range) -> Db<Vec<OccupancyRow>> {
        let (from, to, inclusive) = bounds(range);
        self.query(
            r#"SELECT id, "organisationId", "userId", "startTime", "endTime",
                      to_jsonb("sourceType") AS source, "referenceId", "createdAt", "updatedAt"
               FROM "Occupancy"
               WHERE "organisationId" = $1 AND "userId" = $2
                 AND CASE WHEN $5 THEN "startTime" <= $4 AND "endTime" >= $3
                          ELSE "startTime" < $4 AND "endTime" > $3 END"#,
            &[&scope.org, &scope.user, &from, &to, &inclusive],
        )?
        .iter()
        .map(|row| {
            Ok(OccupancyRow {
                id: field(row, "id")?,
                organisation_id: field(row, "organisationId")?,
                user_id: field(row, "userId")?,
                occupancy: Occupancy {
                    start_time: instant(row, "startTime")?,
                    end_time: instant(row, "endTime")?,
                    source_type: read_json(row, "source")?,
                    reference_id: field(row, "referenceId")?,
                },
                created_at: instant(row, "createdAt")?,
                updated_at: instant(row, "updatedAt")?,
            })
        })
        .collect()
    }

    fn staff_blocks(&self, scope: Scope<'_>, range: Range) -> Db<Vec<OccupancyWindow>> {
        let (from, to, inclusive) = bounds(range);
        self.query(
            r#"SELECT "startAt", "endAt" FROM "CalendarBlock"
               WHERE "organisationId" = $1 AND "targetType" = 'STAFF' AND "targetId" = $2
                 AND CASE WHEN $5 THEN "startAt" <= $4 AND "endAt" >= $3
                          ELSE "startAt" < $4 AND "endAt" > $3 END"#,
            &[&scope.org, &scope.user, &from, &to, &inclusive],
        )?
        .iter()
        .map(|row| {
            Ok(OccupancyWindow {
                start_ms: instant(row, "startAt")?.millis(),
                end_ms: instant(row, "endAt")?.millis(),
            })
        })
        .collect()
    }

    fn insert(&mut self, scope: Scope<'_>, rows: Vec<Occupancy>, _bulk: bool) -> Db<()> {
        let entries = rows
            .iter()
            .map(|item| json!({"id":Uuid::new_v4().to_string(), "occupancy": item}))
            .collect();
        self.write(
            r#"INSERT INTO "Occupancy"
                   (id, "organisationId", "userId", "startTime", "endTime", "sourceType",
                    "referenceId", "createdAt", "updatedAt")
               SELECT id, $1, $2, (occupancy->>'startTime')::timestamptz AT TIME ZONE 'UTC',
                      (occupancy->>'endTime')::timestamptz AT TIME ZONE 'UTC',
                      (occupancy->>'sourceType')::"OccupancySourceType",
                      occupancy->>'referenceId', now() AT TIME ZONE 'UTC', now() AT TIME ZONE 'UTC'
               FROM jsonb_to_recordset($3) AS x(id text, occupancy jsonb)"#,
            &[&scope.org, &scope.user, &Value::Array(entries)],
            Some(rows.len() as u64),
        )
    }
}
