use serde_json::{Value, json};
use yc_backend::{availability::OccupancyWindow, availability_api::*};

#[path = "availability_api/wire.rs"]
mod wire;

fn instant(s: &str) -> Timestamp {
    serde_json::from_value(json!(s)).unwrap()
}
const MON: &str = "2026-01-05";
const NOW: &str = "2026-01-05T10:00:00.123Z";
fn monday() -> Value {
    json!({"dayOfWeek":"MONDAY","slots":[{"startTime":"09:00","endTime":"12:00","isAvailable":true}]})
}

struct Session(&'static str);
impl WebAuth for Session {
    fn verified_user(&self) -> Result<String, Response> {
        if self.0 == "blank" {
            return Ok(" ".into());
        }
        if self.0 == "anonymous" {
            return Err(Response {
                status: 401,
                body: json!({"message":"Unauthorized"}),
            });
        }
        Ok(" actor ".into())
    }
    fn permissions(&self, actor: &str, org: &str) -> Result<Option<Vec<String>>, StorageError> {
        assert_eq!(actor, "actor");
        if self.0 == "error" {
            return Err(StorageError("private"));
        }
        if org != "clinic" || matches!(self.0, "inactive" | "missing") {
            return Ok(None);
        }
        Ok(Some(match self.0 {
            "read" => vec!["appointments:view:any".into()],
            "write" => vec!["appointments:edit:any".into()],
            _ => vec![
                "appointments:view:any".into(),
                "appointments:edit:any".into(),
            ],
        }))
    }
    fn active_target(&self, user: &str, org: &str) -> Result<bool, StorageError> {
        if self.0 == "target_error" {
            return Err(StorageError("Membership unavailable"));
        }
        Ok(user == "staff" && org == "clinic")
    }
}

#[derive(Default)]
struct Store {
    base: Vec<Base>,
    weekly: Option<Weekly>,
    rows: Vec<OccupancyRow>,
    blocks: Vec<OccupancyWindow>,
    failed: bool,
    fault: &'static str,
    writes: usize,
}

fn check(scope: Scope<'_>) {
    assert_eq!(scope.org, "clinic");
    assert!(matches!(scope.user, "actor" | "staff"));
}

impl Storage for Store {
    fn base(&self, scope: Scope<'_>) -> Result<Vec<Base>, StorageError> {
        check(scope);
        if self.failed {
            return Err(StorageError("Database unavailable"));
        }
        Ok(self.base.clone())
    }
    fn base_all(&self, org: &str) -> Result<Vec<Base>, StorageError> {
        if self.fault == "base_all" {
            return Err(StorageError("Storage unavailable"));
        }
        assert_eq!(org, "clinic");
        Ok(self.base.clone())
    }
    fn replace_base(&mut self, scope: Scope<'_>, rows: Vec<Schedule>) -> Result<(), StorageError> {
        if self.fault == "replace_base" {
            return Err(StorageError("Storage unavailable"));
        }
        check(scope);
        self.writes += 1;
        self.base = rows
            .into_iter()
            .map(|schedule| Base {
                id: "base-id".into(),
                organisation_id: scope.org.into(),
                user_id: scope.user.into(),
                schedule,
                created_at: instant(NOW),
                updated_at: instant(NOW),
            })
            .collect();
        Ok(())
    }
    fn weekly(&self, scope: Scope<'_>, monday: Timestamp) -> Result<Option<Weekly>, StorageError> {
        if self.fault == "weekly" {
            return Err(StorageError("Storage unavailable"));
        }
        check(scope);
        assert_eq!(monday, instant(MON));
        Ok(self.weekly.clone())
    }
    fn upsert_week(
        &mut self,
        scope: Scope<'_>,
        monday: Timestamp,
        rows: Vec<Schedule>,
    ) -> Result<(), StorageError> {
        if self.fault == "upsert_week" {
            return Err(StorageError("Storage unavailable"));
        }
        check(scope);
        self.writes += 1;
        self.weekly = Some(Weekly {
            id: "week-id".into(),
            organisation_id: scope.org.into(),
            user_id: scope.user.into(),
            week_start_date: monday,
            overrides: rows,
            created_at: instant(NOW),
        });
        Ok(())
    }
    fn delete_week(&mut self, scope: Scope<'_>, monday: Timestamp) -> Result<(), StorageError> {
        if self.fault == "delete_week" {
            return Err(StorageError("Storage unavailable"));
        }
        check(scope);
        assert_eq!(monday, instant(MON));
        self.writes += 1;
        self.weekly = None;
        Ok(())
    }
    fn occupancies(
        &self,
        scope: Scope<'_>,
        range: Range,
    ) -> Result<Vec<OccupancyRow>, StorageError> {
        if self.fault == "occupancies" {
            return Err(StorageError("Storage unavailable"));
        }
        check(scope);
        if let Range::Inclusive { from, to } = range {
            if from == to {
                assert_eq!(from, instant(NOW));
                if self.fault == "now" {
                    return Err(StorageError("Storage unavailable"));
                }
            } else {
                assert_eq!(
                    (from, to),
                    (instant(MON), instant("2026-01-11T23:59:59.999Z"))
                );
            }
        }
        Ok(self.rows.clone())
    }
    fn staff_blocks(
        &self,
        scope: Scope<'_>,
        range: Range,
    ) -> Result<Vec<OccupancyWindow>, StorageError> {
        if self.fault == "staff_blocks" {
            return Err(StorageError("Storage unavailable"));
        }
        check(scope);
        assert!(matches!(range, Range::Inclusive { .. }));
        Ok(self.blocks.clone())
    }
    fn insert(
        &mut self,
        scope: Scope<'_>,
        rows: Vec<Occupancy>,
        bulk: bool,
    ) -> Result<(), StorageError> {
        if self.fault == "insert" {
            return Err(StorageError("Storage unavailable"));
        }
        check(scope);
        self.writes += 1;
        assert_eq!(bulk, scope.user == "staff");
        self.rows
            .extend(rows.into_iter().map(|occupancy| OccupancyRow {
                id: "occ-id".into(),
                organisation_id: scope.org.into(),
                user_id: scope.user.into(),
                occupancy,
                created_at: instant(NOW),
                updated_at: instant(NOW),
            }));
        Ok(())
    }
}

impl Store {
    fn call(&mut self, role: &'static str, method: &str, path: &str, input: Value) -> Response {
        let path = format!("/fhir/v1/availability/{path}");
        handle(
            Request {
                method,
                path: &path,
                query: if method == "POST" {
                    &Value::Null
                } else {
                    &input
                },
                body: if method == "POST" {
                    &input
                } else {
                    &Value::Null
                },
                now: instant(NOW),
            },
            &Session(role),
            self,
        )
    }
    fn send(&mut self, method: &str, path: &str, input: Value, expected: u16) -> Value {
        let r = self.call("both", method, &format!("clinic/{path}"), input);
        assert_eq!(r.status, expected, "{path}: {}", r.body);
        r.body
    }
    fn get(&mut self, path: &str) -> Value {
        self.send("GET", path, json!({}), 200)
    }
    fn save(&mut self) {
        let result = self.send(
            "POST",
            "base",
            json!({"availabilities":[monday()],"userId":"other"}),
            201,
        );
        assert_eq!(
            result,
            json!({"message":"Base availability saved","data":[monday()]})
        );
    }
}

#[test]
fn base_round_trip_and_scoped_target() {
    let mut db = Store::default();
    db.save();
    let rows = db.get("base");
    assert_eq!(rows, db.get("base/all"));
    assert_eq!(rows["data"][0]["_id"], "base-id");
    assert_eq!(rows["data"][0]["userId"], "actor");
    assert_eq!(rows["data"][0]["updatedAt"], NOW);
    db.send("DELETE", "base", json!({}), 200);
    assert_eq!(db.get("base"), json!({"data":[]}));
    db.send(
        "POST",
        "staff/base",
        json!({"availabilities":[monday()]}),
        201,
    );
    assert_eq!(db.get("base/all")["data"][0]["userId"], "staff");
    db.send("GET", "base", json!({}), 500);
    db.base[0].organisation_id = "other".into();
    db.send("GET", "base/all", json!({}), 500);
}

#[test]
fn weekly_merge_replace_and_delete() {
    let mut db = Store::default();
    let query = json!({"weekStartDate":"2026-01-04T23:30:00Z"});
    assert_eq!(
        db.send("GET", "weekly", query.clone(), 404),
        json!({"message":"No override found"})
    );
    let closed = json!({"dayOfWeek":"MONDAY","slots":[]});
    let other = json!({"dayOfWeek":"SUNDAY","slots":[]});
    for day in [monday(), other.clone(), closed.clone()] {
        db.send(
            "POST",
            "weekly",
            json!({"weekStartDate":MON,"overrides":day}),
            201,
        );
    }
    let result = db.send("GET", "weekly", query.clone(), 200);
    assert_eq!(result["data"]["overrides"], json!([closed, other]));
    assert_eq!(result["data"]["weekStartDate"], "2026-01-05T00:00:00.000Z");
    db.save();
    assert_eq!(db.get("status")["status"], "Off-Duty");
    db.weekly.as_mut().unwrap().week_start_date = instant(NOW);
    db.send("GET", "weekly", query.clone(), 500);
    db.send("DELETE", "weekly", query, 200);
    assert_eq!(db.get("status")["status"], "Available");
}

fn event() -> Value {
    json!({"startTime":"2026-01-05T10:30:00.001+01:00","endTime":NOW,"sourceType":"APPOINTMENT","referenceId":"visit"})
}

#[test]
fn exact_status_and_final_use_distinct_overlap_rules() {
    let mut db = Store::default();
    db.save();
    db.blocks.push(OccupancyWindow {
        start_ms: instant("2026-01-05T11:00:00Z").millis(),
        end_ms: instant("2026-01-06").millis(),
    });
    db.send("POST", "occupancy", event(), 201);
    assert_eq!(db.get("status"), json!({"status":"Consulting"}));
    let result = db.send(
        "GET",
        "final",
        json!({"referenceDate":"2026-01-06T00:30:00+01:00"}),
        200,
    );
    assert_eq!(
        result,
        json!({"data":{"date":MON,"dayOfWeek":"MONDAY","slots":[
        {"startTime":"09:00","endTime":"09:30","isAvailable":true},
        {"startTime":"10:01","endTime":"11:00","isAvailable":true}]}})
    );
    let range = |start: &str| json!({"startDate":start,"endDate":"2026-01-06"});
    assert_eq!(
        db.send("GET", "occupancy", range(NOW), 200),
        json!({"data":[]})
    );
    let rows = db.send("GET", "occupancy", range("2026-01-05T10:00:00.122Z"), 200);
    assert_eq!(rows["data"][0]["startTime"], "2026-01-05T09:30:00.001Z");
    assert_eq!(rows["data"][0]["endTime"], NOW);
    assert_eq!(rows["data"][0]["id"], "occ-id");
    db.rows.clear();
    db.blocks[0].start_ms = instant(NOW).millis();
    assert_eq!(db.get("status")["status"], "Unavailable");
}

#[test]
fn bulk_requires_same_tenant_active_target_and_validates_every_item() {
    let mut db = Store::default();
    let bulk = |org: &str, user: &str, items: Value| json!({"organisationId":org,"userId":user,"occupancies":items});
    for (org, user) in [("other", "actor"), ("clinic", "outsider")] {
        db.send(
            "POST",
            "occupancy/bulk",
            bulk(org, user, json!([event()])),
            403,
        );
    }
    db.send(
        "POST",
        "occupancy/bulk",
        bulk("clinic", "staff", json!([event(), {}])),
        400,
    );
    assert_eq!(db.writes, 0);
    db.send(
        "POST",
        "occupancy/bulk",
        bulk("clinic", "staff", json!([event(), event()])),
        201,
    );
    assert_eq!(db.rows.len(), 2);
    assert_eq!(db.rows[0].user_id, "staff");
    db.send("GET", "status", json!({}), 500);
}

#[test]
fn auth_and_storage_failures() {
    let mut db = Store {
        failed: true,
        ..Store::default()
    };
    for (role, verb, path, status) in [
        ("anonymous", "GET", "clinic/base", 401),
        ("inactive", "GET", "clinic/base", 403),
        ("error", "GET", "clinic/base", 500),
        ("write", "GET", "clinic/base", 403),
        ("read", "DELETE", "clinic/weekly", 403),
        ("read", "POST", "clinic/base", 403),
        ("both", "GET", "other/base", 403),
        ("both", "GET", " /base", 400),
        ("both", "POST", "clinic/outsider/base", 403),
        ("both", "POST", "clinic/a/b/base", 404),
        ("both", "PATCH", "clinic/base", 404),
        ("both", "GET", "clinic/unknown", 404),
    ] {
        assert_eq!(db.call(role, verb, path, json!({})).status, status);
    }
    assert_eq!(
        db.send("GET", "status", json!({}), 500),
        json!({"message":"Database unavailable"})
    );
    assert_eq!(db.writes, 0);
}

#[test]
fn malformed_dtos_do_not_write() {
    let mut db = Store::default();
    for (verb, path, input) in [
        (
            "POST",
            "base",
            json!({"availabilities":[{"dayOfWeek":"BAD","slots":[]}]}),
        ),
        (
            "POST",
            "base",
            json!({"availabilities":[{"dayOfWeek":"MONDAY","slots":[{"startTime":"bad","endTime":"12:00","isAvailable":true}]}]}),
        ),
        ("GET", "weekly", json!({})),
        ("POST", "weekly", json!({"overrides":monday()})),
        (
            "POST",
            "weekly",
            json!({"overrides":monday(),"weekStartDate":"invalid"}),
        ),
        ("POST", "occupancy", json!({"startTime":false})),
        ("POST", "occupancy/bulk", json!({})),
        (
            "POST",
            "occupancy/bulk",
            json!({"organisationId":"clinic","userId":" ","occupancies":[]}),
        ),
        ("GET", "occupancy", json!({"startDate":0})),
        ("GET", "final", json!({"referenceDate":"2026-02-30"})),
        ("GET", "final", json!({"referenceDate":1.5})),
    ] {
        assert!(db.send(verb, path, input, 400)["message"].is_string());
    }
    assert_eq!(db.writes, 0);
}

#[test]
fn every_weekday_round_trips_and_final_labels_sunday_with_requested_date() {
    let mut db = Store::default();
    let days = [
        "MONDAY",
        "TUESDAY",
        "WEDNESDAY",
        "THURSDAY",
        "FRIDAY",
        "SATURDAY",
        "SUNDAY",
    ];
    let schedules = days.map(|name| json!({"dayOfWeek":name,"slots":monday()["slots"]}));
    let result = db.send("POST", "base", json!({"availabilities":schedules}), 201);
    assert_eq!(result["data"], json!(schedules));
    for (date, name) in [("2026-01-04", "SUNDAY"), ("2026-01-10", "SATURDAY")] {
        let result = db.send("GET", "final", json!({"referenceDate":date}), 200);
        assert_eq!(
            result["data"],
            json!({"date":date,"dayOfWeek":name,"slots":monday()["slots"]})
        );
    }
}

#[test]
fn current_occupancy_uses_both_inclusive_edges_but_list_excludes_touching_rows() {
    let mut db = Store::default();
    let ms = instant(NOW).millis();
    for source in ["BLOCKED", "SURGERY"] {
        let body = json!({"sourceType":source,"startTime":ms,"endTime":ms+10});
        db.send("POST", "occupancy", body, 201);
    }
    assert_eq!(db.get("status")["status"], "Consulting");
    let list = db.send(
        "GET",
        "occupancy",
        json!({"startDate":MON,"endDate":NOW}),
        200,
    );
    assert_eq!(list, json!({"data":[]}));
    for row in &mut db.rows {
        row.occupancy.start_time = Timestamp::from_millis(ms + 1).unwrap();
    }
    assert_eq!(db.get("status")["status"], "Off-Duty");
    let list = db.send(
        "GET",
        "occupancy",
        json!({"startDate":MON,"endDate":ms+2}),
        200,
    );
    assert_eq!(list["data"][1]["referenceId"], Value::Null);
    assert_eq!(list["data"][1]["sourceType"], "SURGERY");
}

#[test]
fn invalid_week_bounds_and_incomplete_paths_fail_before_storage() {
    let mut db = Store {
        failed: true,
        ..Store::default()
    };
    for day in [chrono::NaiveDate::MIN, chrono::NaiveDate::MAX] {
        let reference = day
            .and_time(chrono::NaiveTime::MIN)
            .and_utc()
            .timestamp_millis();
        let result = db.call(
            "both",
            "GET",
            "clinic/final",
            json!({"referenceDate":reference}),
        );
        assert_eq!(result.status, 400);
    }
    assert_eq!(db.call("both", "GET", "clinic", Value::Null).status, 404);
    assert_eq!(
        db.call("both", "POST", "clinic//base", Value::Null).status,
        404
    );
    assert_eq!(
        db.call("both", "POST", "clinic/ /base", Value::Null).status,
        403
    );
    assert_eq!(db.writes, 0);
}

#[test]
fn failed_storage_never_acknowledges_writes_or_returns_partial_data() {
    let week = json!({"weekStartDate":MON,"overrides":monday()});
    for (fault, method, path, input) in [
        ("base_all", "GET", "base/all", json!({})),
        ("replace_base", "DELETE", "base", json!({})),
        (
            "replace_base",
            "POST",
            "base",
            json!({"availabilities":[monday()]}),
        ),
        ("weekly", "GET", "weekly", week.clone()),
        ("weekly", "POST", "weekly", week.clone()),
        ("upsert_week", "POST", "weekly", week.clone()),
        ("delete_week", "DELETE", "weekly", week),
        ("insert", "POST", "occupancy", event()),
        (
            "insert",
            "POST",
            "occupancy/bulk",
            json!({"organisationId":"clinic","userId":"staff","occupancies":[event()]}),
        ),
        (
            "occupancies",
            "GET",
            "occupancy",
            json!({"startDate":MON,"endDate":NOW}),
        ),
        ("staff_blocks", "GET", "final", json!({"referenceDate":NOW})),
        ("now", "GET", "status", json!({})),
    ] {
        let mut db = Store {
            fault,
            ..Store::default()
        };
        assert_eq!(
            db.send(method, path, input, 500),
            json!({"message":"Storage unavailable"})
        );
        assert_eq!(db.writes, 0);
    }
    let mut db = Store {
        failed: true,
        ..Store::default()
    };
    assert_eq!(
        db.send("POST", "base", json!({"availabilities":[]}), 500),
        json!({"message":"Database unavailable"})
    );
    assert_eq!(db.writes, 1); // Replace succeeded, subsequent read failed.
}

#[test]
fn denied_mutations_never_reach_storage() {
    let mut db = Store::default();
    let denied = "You are not associated with this organisation";
    for (role, path, status, reason) in [
        ("anonymous", "clinic/base", 401, "Unauthorized"),
        (
            "blank",
            "clinic/base",
            400,
            "Missing userId or organisationId",
        ),
        ("missing", "clinic/base", 403, denied),
        ("inactive", "clinic/base", 403, denied),
        ("both", "other/staff/base", 403, denied),
        ("both", "clinic/outsider/base", 403, denied),
        ("error", "clinic/base", 500, "Failed to resolve permissions"),
        (
            "target_error",
            "clinic/staff/base",
            500,
            "Membership unavailable",
        ),
        (
            "read",
            "clinic/base",
            403,
            "Forbidden – insufficient permissions",
        ),
    ] {
        let result = db.call(
            role,
            "POST",
            path,
            json!({"availabilities":[monday()],"userId":"actor","organisationId":"clinic"}),
        );
        assert_eq!(
            result,
            Response {
                status,
                body: json!({"message":reason})
            }
        );
    }
    assert_eq!(db.writes, 0);
}

#[test]
fn malformed_nested_fields_and_filters_have_route_specific_errors() {
    let mut db = Store::default();
    for (method, path, input, reason) in [
        (
            "POST",
            "base",
            json!({"availabilities":[{"dayOfWeek":2,"slots":[]}]}),
            "Missing or invalid payload",
        ),
        (
            "POST",
            "weekly",
            json!({"overrides":{"dayOfWeek":"MONDAY","slots":null},"weekStartDate":MON}),
            "Missing fields",
        ),
        ("DELETE", "weekly", json!({}), "Missing or invalid params"),
        ("GET", "occupancy", json!({}), "Missing filters"),
        (
            "GET",
            "final",
            json!({"referenceDate":null}),
            "Missing parameters",
        ),
        (
            "POST",
            "occupancy/bulk",
            json!({"organisationId":"clinic"}),
            "Missing fields",
        ),
        (
            "POST",
            "occupancy/bulk",
            json!({"organisationId":"clinic","userId":"staff","occupancies":{}}),
            "Missing fields",
        ),
        (
            "POST",
            "occupancy",
            json!({"sourceType":"UNKNOWN","startTime":MON,"endTime":NOW}),
            "Invalid payload",
        ),
    ] {
        assert_eq!(db.send(method, path, input, 400), json!({"message":reason}));
    }
    assert_eq!(db.writes, 0);
}

/// A fixed week with one visit and one staff block, captured at 5d3d1c44.
#[tokio::test]
async fn matches_legacy_controller_sequence_except_for_the_occupied_minute() {
    #[derive(serde::Deserialize)]
    struct Case {
        method: String,
        path: String,
        input: Value,
        status: u16,
        body: Value,
    }
    let mut db = Store::default();
    db.blocks.push(OccupancyWindow {
        start_ms: instant("2026-01-05T11:00:00Z").millis(),
        end_ms: instant("2026-01-06").millis(),
    });
    let mut over_http = Store {
        blocks: db.blocks.clone(),
        ..Store::default()
    };
    let fixtures = include_str!("fixtures/availability_api.jsonl");
    assert_eq!(fixtures.lines().count(), 17);
    let mut differences = 0;
    for line in fixtures.lines() {
        let case: Case = serde_json::from_str(line).unwrap();
        let response = wire::replay(
            &mut over_http,
            &case.method,
            &case.path,
            &case.input,
            case.status,
        )
        .await;
        let body = db.send(&case.method, &case.path, case.input, case.status);
        let mut expected = case.body;
        if case.path == "final" && case.status == 200 {
            // The visit ends at 10:00:00.123. Only complete minutes may be booked.
            let start = &mut expected["data"]["slots"][1]["startTime"];
            assert_eq!(start.as_str(), Some("10:00"));
            *start = json!("10:01");
            differences += 1;
        }
        assert_eq!(body, expected, "{} {}", case.method, case.path);
        assert_eq!(response, expected, "HTTP {} {}", case.method, case.path);
    }
    assert_eq!(differences, 1);
}
