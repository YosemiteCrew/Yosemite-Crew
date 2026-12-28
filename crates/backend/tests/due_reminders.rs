use serde_json::{Value, json};
use yc_backend::due_reminders::*;

const ID: &str = "11111111-2222-4333-8444-555555555555";
const NEXT: &str = "11111111-2222-4333-8444-555555555556";
const CURSOR: &str = "MHwxMTExMTExMS0yMjIyLTQzMzMtODQ0NC01NTU1NTU1NTU1NTU";

fn row(id: &str, patient: &str, ms: i64) -> Row {
    Row {
        id: id.into(),
        patient_id: patient.into(),
        organisation_id: "o".into(),
        reminder_type: "CUSTOM".into(),
        custom_message: None,
        due_ms: ms,
        status: Status::Pending,
        sent_ms: None,
    }
}

struct Store {
    user: Option<&'static str>,
    parent: Option<&'static str>,
    ids: Vec<String>,
    rows: Vec<Row>,
    names: Vec<(String, String)>,
    fail: &'static str,
    calls: Vec<&'static str>,
    requested: Vec<String>,
    after: Option<(i64, String)>,
    take: usize,
}

impl Store {
    fn new(rows: Vec<Row>) -> Self {
        Self {
            user: Some("u"),
            parent: Some("owner"),
            ids: vec!["a".into(), "b".into()],
            rows,
            names: vec![("a".into(), "A".into())],
            fail: "",
            calls: vec![],
            requested: vec![],
            after: None,
            take: 0,
        }
    }
    fn call(&mut self, step: &'static str) -> Result<(), Unavailable> {
        self.calls.push(step);
        if self.fail == step {
            Err(Unavailable)
        } else {
            Ok(())
        }
    }
    fn get(&mut self, q: Value) -> Response {
        get_due(self, &q, || 0)
    }
    fn page(&mut self, q: Value) -> Value {
        let r = self.get(q);
        assert_eq!(r.status, 200);
        serde_json::from_str(&r.body).unwrap()
    }
}

fn check_owner(owner: &Owner) {
    assert_eq!(owner.verified_id, "u");
    assert_eq!(owner.parent_id, "owner");
}

impl OwnerRead for Store {
    fn verified_user(&mut self) -> Result<Option<String>, Unavailable> {
        self.call("session")?;
        Ok(self.user.map(String::from))
    }
    fn parent_for(&mut self, id: &str) -> Result<Option<String>, Unavailable> {
        self.call("parent")?;
        assert_eq!(id, "u");
        Ok(self.parent.map(String::from))
    }
    fn active_permitted_ids(&mut self, owner: &Owner) -> Result<Vec<String>, Unavailable> {
        self.call("grants")?;
        check_owner(owner);
        Ok(self.ids.clone())
    }
    fn open_reminders(&mut self, owner: &Owner, q: PageQuery<'_>) -> Result<Vec<Row>, Unavailable> {
        self.call("rows")?;
        check_owner(owner);
        assert_eq!(q.patient_ids, self.ids);
        assert_eq!(
            serde_json::to_value(q.statuses).unwrap(),
            json!(["PENDING", "SENT"])
        );
        self.take = q.take;
        self.after = q.after.map(|p| (p.due_ms, p.id.clone()));
        Ok(std::mem::take(&mut self.rows))
    }
    fn companion_names(
        &mut self,
        owner: &Owner,
        q: NamesQuery<'_>,
    ) -> Result<Vec<(String, String)>, Unavailable> {
        self.call("names")?;
        check_owner(owner);
        self.requested = q.ids.iter().map(|s| s.to_string()).collect();
        Ok(std::mem::take(&mut self.names))
    }
}

fn unavailable(r: Response) {
    assert_eq!(r.status, 500);
    assert_eq!(r.body, r#"{"message":"Failed to list care reminders."}"#);
}

#[test]
fn session_and_parent_precede_cursor_validation() {
    assert_eq!(ENDPOINT, "/v1/care-reminders/mobile/due");
    let q = json!({"cursor":"!","userId":"u","parentId":"owner"});
    for absent in [None, Some("")] {
        let mut s = Store::new(vec![]);
        s.user = absent;
        let r = s.get(q.clone());
        assert_eq!(r.status, 401);
        assert_eq!(
            r.body,
            r#"{"message":"Not authenticated: userId is missing."}"#
        );
        assert_eq!(s.calls, ["session"]);
        let mut s = Store::new(vec![]);
        s.parent = absent;
        let r = s.get(q.clone());
        assert_eq!(r.status, 404);
        assert_eq!(r.body, r#"{"message":"User not found."}"#);
        assert_eq!(s.calls, ["session", "parent"]);
    }
}

#[test]
fn permissions_are_rebuilt_and_empty_scope_stops_reads() {
    let mut s = Store::new(vec![row(ID, "a", 0), row(NEXT, "b", 0)]);
    let first = s.page(json!({"limit":"1"}));
    s.ids.clear();
    s.calls.clear();
    let r = get_due(
        &mut s,
        &json!({"cursor":first["nextCursor"],"patientId":"a","limit":"900"}),
        || panic!(),
    );
    assert_eq!(
        r.body,
        r#"{"reminders":[],"nextCursor":null,"hasMore":false,"limit":100}"#
    );
    assert_eq!(s.calls, ["session", "parent", "grants"]);
    s.ids.push(String::new());
    unavailable(s.get(json!({})));
}

#[test]
fn malformed_positions_never_reach_the_query_or_echo_input() {
    for raw in [
        "bad\r\nline",
        "-_+/",
        "AA",
        "MHwxMTExMTExMS0yMjIyLTQzMzMtODQ0NC01NTU1NTU1NTU1NWc",
        "KzF8MTExMTExMTEtMjIyMi00MzMzLTg0NDQtNTU1NTU1NTU1NTU1",
        "MHwxMTExMTExMV8yMjIyXzQzMzNfODQ0NF81NTU1NTU1NTU1NTU",
        "MHwxMTExMTExMS0yMjIyLTQzMzMtODQ0NC01NTU1NTU1NTU1NTV8",
        "MTAwMDAwMDAwMDAwMDAwMHwxMTExMTExMS0yMjIyLTQzMzMtODQ0NC01NTU1NTU1NTU1NTU",
        &"Q".repeat(900),
    ] {
        let mut s = Store::new(vec![]);
        let r = s.get(json!({"cursor":raw}));
        assert_eq!(r.status, 400);
        assert_eq!(
            r.body,
            r#"{"message":"Unknown or malformed cursor. Use nextCursor from the previous response."}"#
        );
        assert_eq!(s.calls, ["session", "parent"]);
    }
}

#[test]
fn positions_allow_signed_millis_padding_and_preserve_uuid_case() {
    for (raw, ms, id) in [
        (
            "LTk5OTk5OTk5OTk5OTk5OXwxMTExMTExMS0yMjIyLTQzMzMtODQ0NC01NTU1NTU1NTU1NTU",
            -999_999_999_999_999i64,
            ID,
        ),
        (
            "OTk5OTk5OTk5OTk5OTk5fDExMTExMTExLTIyMjItNDMzMy04NDQ0LTU1NTU1NTU1NTU1NQ",
            999_999_999_999_999,
            ID,
        ),
        (
            "MHxBQkNERUYwMS0xMjM0LTAwMDAtQkVFRi01NTU1NTU1NTU1NUY",
            0,
            "ABCDEF01-1234-0000-BEEF-55555555555F",
        ),
        (CURSOR, 0, ID),
    ] {
        let mut s = Store::new(vec![]);
        s.page(json!({"cursor":format!("!{raw}=ignored")}));
        assert_eq!(s.after, Some((ms, id.into())));
    }
    for raw in [json!(""), json!([]), json!(false), Value::Null] {
        let mut s = Store::new(vec![]);
        s.page(json!({"cursor":raw}));
        assert!(s.after.is_none());
    }
}

#[test]
fn page_size_uses_decimal_string_prefix_and_one_extra_row() {
    for (raw, size) in [
        (json!(7), 20),
        (json!(["1"]), 20),
        (json!("0x10"), 20),
        (json!("1e2"), 1),
        (json!("\u{feff} +002.7"), 2),
        (json!("\u{85}7"), 20),
        (json!("-3"), 20),
        (json!("9".repeat(400)), 20),
        (json!("99units"), 99),
        (json!("100"), 100),
        (json!("101"), 100),
    ] {
        let mut s = Store::new(vec![]);
        let page = s.page(json!({"limit":raw}));
        assert_eq!(page["limit"], size);
        assert_eq!(s.take, size + 1);
        assert_eq!(s.calls, ["session", "parent", "grants", "rows"]);
    }
}

#[test]
fn disappearing_cursor_row_does_not_skip_the_next_tie() {
    let mut s = Store::new(vec![row(ID, "a", 0), row(NEXT, "b", 0)]);
    s.names.clear();
    let p = s.page(json!({"limit":"1"}));
    assert_eq!(
        p,
        json!({"reminders":[],"nextCursor":CURSOR,"hasMore":true,"limit":1})
    );
    assert_eq!(s.requested, ["a"]);
    s.ids = vec!["b".into()];
    s.rows = vec![row(NEXT, "b", 0)];
    s.names = vec![("b".into(), "B".into())];
    let p = s.page(json!({"cursor":CURSOR,"limit":"1"}));
    assert_eq!(s.after, Some((0, ID.into())));
    assert_eq!(p["reminders"][0]["id"], NEXT);
    assert_eq!(p["hasMore"], false);
    assert!(p["nextCursor"].is_null());
}

#[test]
fn projection_is_ordered_and_keeps_empty_custom_messages() {
    assert_eq!(
        PageQuery::SELECT,
        [
            "id",
            "patientId",
            "organisationId",
            "reminderType",
            "customMessage",
            "dueDate",
            "status",
            "sentAt"
        ]
    );
    assert_eq!(PageQuery::ORDER_BY, [("dueDate", "asc"), ("id", "asc")]);
    assert_eq!(NamesQuery::SELECT, ["id", "name"]);
    let mut r = row("r", "a", -1);
    r.custom_message = Some(String::new());
    let mut s = Store::new(vec![r]);
    let response = s.get(json!({}));
    assert_eq!(
        response.body,
        r#"{"reminders":[{"id":"r","patientId":"a","patientName":"A","organisationId":"o","reminderType":"CUSTOM","message":"","dueDate":"1969-12-31T23:59:59.999Z","overdue":true,"status":"PENDING"}],"nextCursor":null,"hasMore":false,"limit":20}"#
    );
}

#[test]
fn due_is_strict_and_sent_time_is_independent() {
    let mut r = row("a", "a", -1);
    r.status = Status::Sent;
    r.sent_ms = Some(951_782_400_123);
    let mut s = Store::new(vec![r, row("b", "a", 0), row("c", "a", 1)]);
    let p = s.page(json!({}));
    let list = p["reminders"].as_array().unwrap();
    assert_eq!(list[0]["sentAt"], "2000-02-29T00:00:00.123Z");
    assert_eq!(list[0]["status"], "SENT");
    assert_eq!(
        list.iter()
            .map(|r| r["overdue"].as_bool().unwrap())
            .collect::<Vec<_>>(),
        [true, false, false]
    );
    assert!(list[1].get("sentAt").is_none());
}

#[test]
fn extended_years_and_invalid_dates_are_bounded() {
    for (ms, iso, cursor) in [
        (
            253_402_300_800_000,
            "+010000-01-01T00:00:00.000Z",
            "MjUzNDAyMzAwODAwMDAwfDExMTExMTExLTIyMjItNDMzMy04NDQ0LTU1NTU1NTU1NTU1NQ",
        ),
        (
            -62_167_219_200_001,
            "-000001-12-31T23:59:59.999Z",
            "LTYyMTY3MjE5MjAwMDAxfDExMTExMTExLTIyMjItNDMzMy04NDQ0LTU1NTU1NTU1NTU1NQ",
        ),
        (
            -62_167_219_200_000,
            "0000-01-01T00:00:00.000Z",
            "LTYyMTY3MjE5MjAwMDAwfDExMTExMTExLTIyMjItNDMzMy04NDQ0LTU1NTU1NTU1NTU1NQ",
        ),
        (
            -62_135_596_800_001,
            "0000-12-31T23:59:59.999Z",
            "LTYyMTM1NTk2ODAwMDAxfDExMTExMTExLTIyMjItNDMzMy04NDQ0LTU1NTU1NTU1NTU1NQ",
        ),
        (
            -62_135_596_800_000,
            "0001-01-01T00:00:00.000Z",
            "LTYyMTM1NTk2ODAwMDAwfDExMTExMTExLTIyMjItNDMzMy04NDQ0LTU1NTU1NTU1NTU1NQ",
        ),
        (
            253_402_300_799_999,
            "9999-12-31T23:59:59.999Z",
            "MjUzNDAyMzAwNzk5OTk5fDExMTExMTExLTIyMjItNDMzMy04NDQ0LTU1NTU1NTU1NTU1NQ",
        ),
    ] {
        let mut first = Store::new(vec![row(ID, "a", ms), row(NEXT, "a", ms)]);
        let page = first.page(json!({"limit":"1"}));
        assert_eq!(page["reminders"][0]["dueDate"], iso);
        assert_eq!(page["reminders"][0]["overdue"], ms < 0);
        assert_eq!(page["nextCursor"], cursor);
        let mut second = Store::new(vec![row(NEXT, "a", ms)]);
        let tail = second.page(json!({"cursor":cursor,"limit":"1"}));
        assert_eq!(second.after, Some((ms, ID.into())));
        assert_eq!(tail["reminders"][0]["id"], NEXT);
        assert_eq!(tail["reminders"][0]["dueDate"], iso);
        assert_eq!(tail["hasMore"], false);
        assert!(tail["nextCursor"].is_null());
    }

    let bound = 8_640_000_000_000_000;
    let mut s = Store::new(vec![row("a", "a", -bound), row("b", "a", bound)]);
    let p = s.page(json!({}));
    assert_eq!(p["reminders"][0]["dueDate"], "-271821-04-20T00:00:00.000Z");
    assert_eq!(p["reminders"][1]["dueDate"], "+275760-09-13T00:00:00.000Z");
    for ms in [bound + 1, i64::MIN] {
        unavailable(Store::new(vec![row("r", "a", ms)]).get(json!({})));
    }
}

#[test]
fn missing_names_are_dropped_after_deduplication_in_first_seen_order() {
    let mut r = row("c", "b", 2);
    r.custom_message = Some(" \nα ".into());
    let mut s = Store::new(vec![row("a", "b", 0), row("b", "a", 1), r]);
    s.names = vec![("b".into(), String::new())];
    let p = s.page(json!({}));
    assert_eq!(s.requested, ["b", "a"]);
    let items = p["reminders"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["patientName"], "");
    assert_eq!(items[1]["message"], " \nα ");
}

#[test]
fn fallback_labels_apply_only_to_null_messages() {
    for (kind, label) in [
        ("VACCINATION_BOOSTER", "a vaccination booster"),
        ("ANNUAL_CHECKUP", "an annual health check"),
        ("PARASITE_TREATMENT", "parasite treatment"),
        ("DENTAL_CLEANING", "a dental cleaning"),
        ("FOLLOW_UP", "a follow-up appointment"),
        ("CUSTOM", "a scheduled care appointment"),
        ("OTHER", "care"),
    ] {
        let mut r = row("r", "a", 0);
        r.reminder_type = kind.into();
        let p = Store::new(vec![r]).page(json!({}));
        assert_eq!(
            p["reminders"][0]["message"],
            format!(
                "A is due for {label}. Please book an appointment at your earliest convenience."
            )
        );
    }
}

#[test]
fn unexpected_rows_including_lookahead_fail_before_name_lookup() {
    for status in [Status::Cancelled, Status::Expired, Status::Responded] {
        let mut r = row("b", "a", 1);
        r.status = status;
        unavailable(Store::new(vec![row("a", "a", 0), r]).get(json!({"limit":"1"})));
    }
    for rows in [
        vec![row("a", "a", 1), row("b", "outside", 2)],
        vec![row("b", "a", 1), row("a", "a", 1)],
        vec![row("a", "a", 2), row("b", "a", 1)],
        vec![row("a", "a", 1), row("a", "b", 2)],
        vec![row("", "a", 1)],
        vec![row(ID, "a", 0)],
        vec![row(NEXT, "a", -1)],
        vec![row("a", "a", 1), row("b", "a", 2), row("c", "a", 3)],
    ] {
        let mut s = Store::new(rows);
        unavailable(s.get(json!({"cursor":CURSOR,"limit":"1","patientId":"outside"})));
        assert_eq!(s.calls.last(), Some(&"rows"));
    }
}

#[test]
fn ambiguous_and_foreign_names_are_rejected() {
    for id in ["a", "b", "outside"] {
        let mut s = Store::new(vec![row("r", "a", 0)]);
        s.names.push((id.into(), "other".into()));
        unavailable(s.get(json!({})));
    }
}

#[test]
fn storage_failures_return_one_generic_error_and_stop() {
    let order = ["session", "parent", "grants", "rows", "names"];
    for (i, &step) in order.iter().enumerate() {
        let mut s = Store::new(vec![row("r", "a", 0)]);
        s.fail = step;
        unavailable(get_due(&mut s, &json!({"cursor":CURSOR}), || panic!()));
        assert_eq!(s.calls, order[..=i]);
    }
}
