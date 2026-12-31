use serde_json::{Value, json, value::RawValue};
use yc_backend::notification_inbox::*;

const START: i64 = 1_709_208_000_123;
const LATER: i64 = START + 7200;
const A: &str = "a";
const P: &str = "p";

fn time(n: i64) -> Timestamp {
    Timestamp::from_millis(n).unwrap()
}
fn row(id: &str, user: &str, created: i64) -> Notification {
    Notification {
        id: id.into(),
        user_id: user.into(),
        title: "α".into(),
        body: "a\n\"🙂".into(),
        kind: Kind::ChatMessage,
        enabled: true,
        is_seen: false,
        archived_at: None,
        created_at: time(created),
        updated_at: time(created),
        data: None,
    }
}
fn seen(id: &str) -> Request<'_> {
    Request::Seen {
        notification_id: Some(id),
    }
}
fn archive(id: &str) -> Request<'_> {
    Request::Archive {
        notification_id: Some(id),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    Lookup,
    WrongBinding,
    List,
    Foreign,
    Duplicate,
    Unsorted,
    Update,
    Excess,
    WrongTarget,
    Probe,
    WrongId,
    WrongOwner,
    Commit,
    Rebind,
}

struct Memory {
    owner: Option<Owner>,
    rows: Vec<Notification>,
    calls: Vec<Value>,
    fault: Fault,
    overlap: Option<Request<'static>>,
    nested: Option<Response>,
    now: i64,
}

fn memory() -> Memory {
    Memory {
        owner: Some(Owner {
            provider_user_id: P.into(),
            parent_id: A.into(),
        }),
        rows: vec![row("n", A, 0), row("x", "b", 1)],
        calls: vec![],
        fault: Fault::None,
        overlap: None,
        nested: None,
        now: START,
    }
}

impl Memory {
    fn state(&self) -> String {
        serde_json::to_string(&self.rows).unwrap()
    }
    fn perform(&mut self, provider: Option<&str>, request: Request<'_>, at: i64) -> Response {
        let previous = std::mem::replace(&mut self.now, at);
        let identity = provider.map(|provider_user_id| VerifiedMobile { provider_user_id });
        let result = handle(self, identity, request, || time(at));
        self.now = previous;
        result
    }
    fn run(&mut self, request: Request<'_>) -> Response {
        self.perform(Some(P), request, START)
    }
}

impl InboxStore for Memory {
    type Inbox = Self;
    fn get_by_provider_user_id(&mut self, id: &str) -> Result<Option<Owner>, StoreError> {
        self.calls.push(json!(["owner", id]));
        if self.fault == Fault::Lookup {
            return Err(StoreError);
        }
        let mut result = self.owner.clone().filter(|o| o.provider_user_id == id);
        if self.fault == Fault::WrongBinding {
            result.as_mut().unwrap().provider_user_id = "q".into();
        }
        Ok(result)
    }

    fn transaction<T>(
        &mut self,
        owner: &Owner,
        operation: impl FnOnce(&mut Self) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        if let Some(other) = self.overlap.take() {
            let nested = self.perform(Some(P), other, LATER);
            self.nested = Some(nested);
        }
        if self.owner.as_ref() != Some(owner) {
            return Err(StoreError);
        }
        let snapshot = self.rows.clone();
        let result = operation(self);
        if self.fault == Fault::Rebind {
            self.owner = None;
        }
        if result.is_err() || self.fault == Fault::Commit || self.owner.as_ref() != Some(owner) {
            self.rows = snapshot;
            return Err(StoreError);
        }
        result
    }
}

impl ScopedInbox for Memory {
    fn list_newest_first(&mut self, user: &str) -> Result<Vec<Notification>, StoreError> {
        self.calls
            .push(json!(["findMany",{"where":{"userId":user},"orderBy":{"createdAt":"desc"}}]));
        if self.fault == Fault::List {
            return Err(StoreError);
        }
        let mut found: Vec<_> = self
            .rows
            .iter()
            .filter(|r| r.user_id == user || self.fault == Fault::Foreign)
            .cloned()
            .collect();
        found.sort_by_key(|r| std::cmp::Reverse(r.created_at));
        if self.fault == Fault::Duplicate {
            found.push(found[0].clone());
        }
        if self.fault == Fault::Unsorted {
            found.reverse();
        }
        Ok(found)
    }

    fn update_many(&mut self, target: &Target, update: Update) -> Result<UpdateResult, StoreError> {
        let mut filter = json!(target);
        let data = match update {
            Update::MarkSeen => json!({"isSeen":true}),
            Update::ArchiveIfNull(at) => {
                filter["archivedAt"] = Value::Null;
                json!({"archivedAt":at})
            }
        };
        self.calls
            .push(json!(["updateMany",{"where":filter,"data":data}]));
        if self.fault == Fault::Update {
            return Err(StoreError);
        }
        let mut count = 0;
        for r in &mut self.rows {
            if r.id != target.id || r.user_id != target.user_id {
                continue;
            }
            match update {
                Update::MarkSeen => r.is_seen = true,
                Update::ArchiveIfNull(_) if r.archived_at.is_some() => continue,
                Update::ArchiveIfNull(at) => r.archived_at = Some(at),
            }
            r.updated_at = time(self.now);
            count += 1;
        }
        let mut target = target.clone();
        if self.fault == Fault::Excess {
            count = 2;
        }
        if self.fault == Fault::WrongTarget {
            target.user_id = "b".into();
        }
        Ok(UpdateResult { target, count })
    }

    fn find_first_id(&mut self, target: &Target) -> Result<Option<Target>, StoreError> {
        self.calls
            .push(json!(["findFirst",{"where":target,"select":{"id":true}}]));
        if self.fault == Fault::Probe {
            return Err(StoreError);
        }
        if self.fault == Fault::WrongId {
            return Ok(Some(Target {
                id: "x".into(),
                ..target.clone()
            }));
        }
        if self.fault == Fault::WrongOwner {
            return Ok(Some(Target {
                user_id: "b".into(),
                ..target.clone()
            }));
        }
        Ok(self
            .rows
            .iter()
            .any(|r| r.id == target.id && r.user_id == target.user_id)
            .then(|| target.clone()))
    }
}

fn expect(r: Response, status: u16, msg: &str) {
    assert_eq!(r.status, status);
    assert_eq!(r.body, json!({"message":msg}).to_string());
}
fn ok(r: Response) -> Value {
    assert_eq!(r.status, 200);
    serde_json::from_str(&r.body).unwrap()
}
const UNAUTH: &str = "Not authenticated: userId is missing.";
const UNKNOWN: &str = "User not found.";
const MISSING: &str = "Notification not found.";
const LIST_ERROR: &str = "Failed to list notifications.";
const SEEN_ERROR: &str = "Failed to mark notification as seen.";
const ARCHIVE_ERROR: &str = "Failed to archive notification.";
const SEEN: &str = "Notification marked as seen.";
const ARCHIVED: &str = "Notification archived.";

fn routes() -> [(Request<'static>, &'static str); 3] {
    [
        (Request::List, LIST_ERROR),
        (seen("n"), SEEN_ERROR),
        (archive("n"), ARCHIVE_ERROR),
    ]
}

#[test]
fn missing_notification_id_precedes_owner_lookup() {
    let mut m = memory();
    for req in [
        Request::Seen {
            notification_id: None,
        },
        Request::Archive {
            notification_id: None,
        },
        seen(""),
        archive(""),
    ] {
        expect(
            m.perform(None, req, START),
            400,
            "notificationId is required.",
        );
    }
    assert!(m.calls.is_empty());
}

#[test]
fn missing_identity_never_reaches_storage() {
    let mut m = memory();
    let before = m.state();
    for (req, _) in routes() {
        for user in [None, Some(""), Some(" \n\u{feff}\u{2003}")] {
            expect(m.perform(user, req, START), 401, UNAUTH);
        }
    }
    assert!(m.calls.is_empty());
    assert_eq!(m.state(), before);
}

#[test]
fn only_trimmed_verified_identity_selects_the_owner() {
    let mut m = memory();
    expect(m.perform(Some("a"), seen("n"), START), 404, UNKNOWN);
    expect(m.perform(Some("\u{85}p"), seen("n"), START), 404, UNKNOWN);
    expect(m.perform(Some("\u{feff}p\t"), seen("n"), START), 200, SEEN);
    assert_eq!(m.calls[2], json!(["owner", "p"]));
    assert_eq!(m.calls[3][1]["where"], json!({"id":"n","userId":"a"}));
}

#[test]
fn absent_parent_and_misdirected_lookup_stop_all_routes() {
    for (req, _) in routes() {
        for mode in 0..3 {
            let mut m = memory();
            match mode {
                0 => m.owner = None,
                1 => m.owner.as_mut().unwrap().parent_id.clear(),
                _ => m.fault = Fault::WrongBinding,
            }
            let before = m.state();
            expect(m.run(req), 404, UNKNOWN);
            assert_eq!(m.state(), before);
            assert_eq!(m.calls, vec![json!(["owner", "p"])]);
        }
    }
}

#[test]
fn whitespace_only_identifiers_fail_at_the_service_boundary() {
    let mut m = memory();
    expect(m.run(seen(" ")), 500, SEEN_ERROR);
    expect(m.run(archive("\u{feff}")), 500, ARCHIVE_ERROR);
    m.owner.as_mut().unwrap().parent_id = "\t".into();
    for (req, msg) in routes() {
        expect(m.run(req), 500, msg);
    }
    assert_eq!(m.calls, vec![json!(["owner", "p"]); 5]);
}

#[test]
fn nonempty_targets_are_not_trimmed_into_another_record() {
    let mut m = memory();
    let before = m.state();
    expect(m.run(seen(" n ")), 404, MISSING);
    expect(m.run(archive("n ")), 404, MISSING);
    assert_eq!(m.state(), before);
    assert_eq!(m.calls[1][1]["where"]["id"], " n ");
    assert_eq!(m.calls[4][1]["where"]["id"], "n ");
}

#[test]
fn list_exact_json_includes_nullable_fields_and_filters_by_parent() {
    let mut m = memory();
    let r = m.run(Request::List);
    assert_eq!(r.status, 200);
    assert_eq!(
        r.body,
        r#"{"notifications":[{"id":"n","userId":"a","title":"α","body":"a\n\"🙂","type":"CHAT_MESSAGE","enabled":true,"isSeen":false,"archivedAt":null,"createdAt":"1970-01-01T00:00:00.000Z","updatedAt":"1970-01-01T00:00:00.000Z"}]}"#
    );
    assert_eq!(
        m.calls,
        vec![
            json!(["owner", "p"]),
            json!(["findMany",{"where":{"userId":"a"},"orderBy":{"createdAt":"desc"}}])
        ]
    );
    m.rows.remove(0);
    assert_eq!(m.run(Request::List).body, r#"{"notifications":[]}"#);
}

#[test]
fn archived_disabled_and_tied_rows_remain_in_store_order() {
    let mut m = memory();
    for (id, kind, created) in [
        ("z", Kind::Reminders, 1),
        ("k", Kind::Promotions, 1),
        ("m", Kind::Appointments, 2),
        ("v", Kind::Payments, -1),
    ] {
        let mut r = row(id, A, created);
        r.kind = kind;
        m.rows.push(r);
    }
    m.rows[2].enabled = false;
    m.rows[2].archived_at = Some(time(START));
    let body = ok(m.run(Request::List));
    let rows = body["notifications"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["m", "z", "k", "n", "v"]
    );
    assert_eq!(rows[1]["enabled"], false);
    assert_eq!(rows[1]["archivedAt"], "2024-02-29T12:00:00.123Z");
    assert_eq!(rows[1]["type"], "REMINDERS");
}

#[test]
fn data_keeps_distinct_missing_null_and_ordered_values() {
    let mut m = memory();
    for text in [r#"{"z":2,"a":[false,null,"β"]}"#, "null"] {
        m.rows[0].data = Some(RawValue::from_string(text.into()).unwrap());
        let r = m.run(Request::List);
        assert_eq!(r.status, 200);
        assert!(r.body.ends_with(&format!(",\"data\":{text}}}]}}")));
    }
    m.rows[0].data = None;
    assert!(!m.run(Request::List).body.contains("\"data\""));
}

#[test]
fn timestamps_preserve_milliseconds_across_calendar_boundaries() {
    for (ms, iso) in [
        (-1, "1969-12-31T23:59:59.999Z"),
        (START, "2024-02-29T12:00:00.123Z"),
        (4_107_542_400_000, "2100-03-01T00:00:00.000Z"),
        (-8_640_000_000_000_000, "-271821-04-20T00:00:00.000Z"),
        (8_640_000_000_000_000, "+275760-09-13T00:00:00.000Z"),
    ] {
        assert_eq!(json!(time(ms)), iso);
    }
    assert!(Timestamp::from_millis(8_640_000_000_000_001).is_none());
    assert!(Timestamp::from_millis(i64::MIN).is_none());
}

#[test]
fn invalid_lists_fail_without_returning_any_row() {
    for fault in [Fault::Foreign, Fault::Duplicate, Fault::Unsorted] {
        let mut m = memory();
        m.rows.push(row("y", A, 3));
        m.fault = fault;
        let before = m.state();
        expect(m.run(Request::List), 500, LIST_ERROR);
        assert_eq!(m.state(), before);
    }
}

#[test]
fn seen_uses_only_owner_and_id_even_when_archived_or_already_seen() {
    let mut m = memory();
    m.rows[0].archived_at = Some(time(10));
    for _ in 0..2 {
        expect(m.run(seen("n")), 200, SEEN);
        assert!(m.rows[0].is_seen && m.rows[0].archived_at == Some(time(10)));
        assert!(!m.rows[1].is_seen);
    }
    let update = json!(["updateMany",{"where":{"id":"n","userId":"a"},"data":{"isSeen":true}}]);
    assert_eq!(
        m.calls,
        vec![
            json!(["owner", "p"]),
            update.clone(),
            json!(["owner", "p"]),
            update
        ]
    );
}

#[test]
fn seen_misses_do_not_probe_or_change_foreign_rows() {
    let mut m = memory();
    let before = m.state();
    for id in ["x", "missing"] {
        expect(m.run(seen(id)), 404, MISSING);
        assert_eq!(m.state(), before);
    }
    assert_eq!(m.calls.len(), 4);
    assert!(m.calls.iter().all(|c| c[0] != "findFirst"));
}

#[test]
fn first_archive_stamps_once_without_changing_seen() {
    let mut m = memory();
    expect(m.run(archive("n")), 200, ARCHIVED);
    assert_eq!(
        m.calls,
        vec![
            json!(["owner", "p"]),
            json!(["updateMany",{"where":{"id":"n","userId":"a","archivedAt":null},"data":{"archivedAt":"2024-02-29T12:00:00.123Z"}}])
        ]
    );
    assert!(m.rows[0].archived_at == Some(time(START)) && !m.rows[0].is_seen);
    assert!(m.rows[1].archived_at.is_none());
}

#[test]
fn archive_retry_probes_same_owner_and_keeps_first_timestamp() {
    let mut m = memory();
    expect(m.run(archive("n")), 200, ARCHIVED);
    let before = m.state();
    expect(m.perform(Some(P), archive("n"), LATER), 200, ARCHIVED);
    assert_eq!(m.state(), before);
    assert_eq!(m.calls.len(), 5);
    assert_eq!(m.calls[3][1]["data"], json!({"archivedAt":time(LATER)}));
    assert_eq!(
        m.calls[4],
        json!(["findFirst",{"where":{"id":"n","userId":"a"},"select":{"id":true}}])
    );
}

#[test]
fn archive_miss_and_foreign_archive_are_indistinguishable() {
    let mut m = memory();
    m.rows[1].archived_at = Some(time(1));
    let before = m.state();
    for id in ["x", "missing"] {
        expect(m.run(archive(id)), 404, MISSING);
        assert_eq!(m.state(), before);
        assert_eq!(
            m.calls.last().unwrap()[1]["where"],
            json!({"userId":"a","id":id})
        );
    }
}

#[test]
fn archive_probe_must_match_both_identifiers() {
    for fault in [Fault::WrongId, Fault::WrongOwner] {
        let mut m = memory();
        m.fault = fault;
        let before = m.state();
        expect(m.run(archive("absent")), 500, ARCHIVE_ERROR);
        assert_eq!(m.state(), before);
    }
}

#[test]
fn overbroad_or_misdirected_updates_roll_back() {
    for fault in [Fault::Excess, Fault::WrongTarget] {
        for (request, msg) in [(seen("n"), SEEN_ERROR), (archive("n"), ARCHIVE_ERROR)] {
            let mut m = memory();
            m.fault = fault;
            let before = m.state();
            expect(m.run(request), 500, msg);
            assert_eq!(m.state(), before);
            assert_eq!(m.calls.len(), 2);
        }
    }
}

#[test]
fn lookup_and_storage_errors_have_route_specific_messages() {
    for (request, msg) in routes() {
        let mut m = memory();
        let before = m.state();
        m.fault = Fault::Lookup;
        expect(m.run(request), 500, msg);
        assert_eq!(m.calls.len(), 1);
        m.fault = if matches!(request, Request::List) {
            Fault::List
        } else {
            Fault::Update
        };
        expect(m.run(request), 500, msg);
        assert_eq!(m.state(), before);
        assert_eq!(m.calls.len(), 3);
    }
    let mut m = memory();
    m.fault = Fault::Probe;
    expect(m.run(archive("x")), 500, ARCHIVE_ERROR);
    assert_eq!(m.calls.len(), 3);
}

#[test]
fn failed_commit_or_lost_binding_discards_results_and_changes() {
    for fault in [Fault::Commit, Fault::Rebind] {
        for (req, msg) in routes() {
            let mut m = memory();
            let before = m.state();
            m.fault = fault;
            expect(m.run(req), 500, msg);
            assert_eq!(m.state(), before);
        }
    }
}

#[test]
fn overlapping_archives_keep_the_first_committed_timestamp() {
    let mut m = memory();
    m.overlap = Some(archive("n"));
    expect(m.run(archive("n")), 200, ARCHIVED);
    expect(m.nested.take().unwrap(), 200, ARCHIVED);
    assert!(m.rows[0].archived_at == Some(time(LATER)));
    assert_eq!(m.calls.len(), 5);
    assert_eq!(m.calls[2][1]["data"]["archivedAt"], json!(time(LATER)));
    assert_eq!(m.calls[3][1]["data"]["archivedAt"], json!(time(START)));
    assert_eq!(m.calls[4][0], "findFirst");
}

#[test]
fn overlapping_seen_and_archive_retain_both_effects() {
    for (first, second, outer, inner) in [
        (archive("n"), seen("n"), ARCHIVED, SEEN),
        (seen("n"), archive("n"), SEEN, ARCHIVED),
    ] {
        let mut m = memory();
        m.overlap = Some(second);
        expect(m.run(first), 200, outer);
        expect(m.nested.take().unwrap(), 200, inner);
        assert!(m.rows[0].is_seen && m.rows[0].archived_at.is_some());
        assert_eq!(m.calls.len(), 4);
    }
}
