use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json, value::RawValue};
use yc_backend::activity_history::*;
use yc_shared::companion::Date;

const FEED: &str = "/v1/audit-trail/organisation";
const PATIENT: &str = "/v1/audit-trail/companion";
const VISIT: &str = "/v1/audit-trail/appointment";
const NOW: &str = "2024-01-01T00:00:00.000Z";
const EPOCH: &str = "1970-01-01T00:00:00.000Z";
const ID: &str = "00000000-0000-4000-8000-000000000002";
const TOKEN: &str = "MTcwNDA2NzIwMDAwMHwwMDAwMDAwMC0wMDAwLTQwMDAtODAwMC0wMDAwMDAwMDAwMDI";
const ZERO: &str = "MHwwMDAwMDAwMC0wMDAwLTQwMDAtODAwMC0wMDAwMDAwMDAwMDI";
const PAST: &str = "LTF8MDAwMDAwMDAtMDAwMC00MDAwLTgwMDAtMDAwMDAwMDAwMDAy";

struct Memory {
    grant: Option<Membership>,
    rows: Vec<Value>,
    calls: Vec<Value>,
    failure: Option<ReadError>,
    changed: bool,
    fixed_time: Option<Date>,
}
impl Memory {
    fn new(rows: Vec<Value>) -> Self {
        Self {
            grant: Some(Membership {
                organisation_id: "site".into(),
                active: true,
                permissions: vec!["audit:view:any".into()],
                revision: 1,
            }),
            rows,
            calls: vec![],
            failure: None,
            changed: false,
            fixed_time: None,
        }
    }
    fn call(&mut self, member: &Membership, query: Value) -> Result<(), ReadError> {
        assert!(self.grant.as_ref() == Some(member));
        self.calls.push(query);
        if self.changed {
            self.grant.as_mut().unwrap().revision += 1;
        }
        if let Some(error) = self.failure.take() {
            return Err(error);
        }
        Ok(())
    }
    fn post(&mut self, path: &str, body: Value) -> Response {
        handle(self, "POST", path, Some(&body))
    }
}
impl Store for Memory {
    fn membership(&self) -> Option<Membership> {
        self.grant.clone()
    }
    fn local_time(&self, s: &str) -> Option<Date> {
        self.fixed_time.clone().or_else(|| s.parse().ok())
    }
    fn feed(
        &mut self,
        member: &Membership,
        query: &FeedQuery,
    ) -> Result<Vec<ScopedSummary>, ReadError> {
        let plan = query.plan();
        self.call(member, plan.clone())?;
        self.rows
            .iter()
            .map(|row| {
                let mut selected = json!({});
                for (field, flag) in plan["select"].as_object().unwrap() {
                    assert_eq!(*flag, true);
                    selected[field] = row[field].clone();
                }
                Ok(ScopedSummary {
                    organisation_id: row["organisationId"].as_str().unwrap().into(),
                    entry: serde_json::from_value(selected).map_err(|_| ReadError::Unavailable)?,
                })
            })
            .collect()
    }
    fn history(
        &mut self,
        member: &Membership,
        query: &HistoryQuery,
    ) -> Result<Vec<Detail>, ReadError> {
        self.call(member, query.plan())?;
        self.rows
            .iter()
            .map(|r| Detail::from_json(RawValue::from_string(r.to_string()).unwrap()))
            .collect()
    }
}
fn row(n: u8, time: &str) -> Value {
    json!({"id":format!("00000000-0000-4000-8000-{n:012}"),"organisationId":"site","patientId":"subject",
        "eventType":"APPOINTMENT_CREATED","actorType":"SYSTEM","actorName":null,"actorId":"hidden",
        "entityType":"APPOINTMENT","entityId":"visit","metadata":{"private":"hidden"},"occurredAt":time})
}
fn msg(r: Response, status: u16, text: &str) {
    assert_eq!(r.status, status);
    assert_eq!(r.body.to_string(), json!({"message":text}).to_string());
}
fn ok(r: Response) -> Value {
    assert_eq!(r.status, 200, "{}", r.body);
    serde_json::from_str(&r.body.to_string()).unwrap()
}
fn paths() -> [(&'static str, Value); 3] {
    [
        (FEED, json!({})),
        (PATIENT, json!({"patientId":"subject"})),
        (VISIT, json!({"appointmentId":"visit"})),
    ]
}

#[test]
fn routes_reject_both_legacy_gets_without_reading() {
    let mut m = Memory::new(vec![]);
    for (path, id) in [(PATIENT, "patientId"), (VISIT, "appointmentId")] {
        msg(
            handle(&mut m, "GET", &format!("{path}/ref/"), None),
            405,
            &format!("Use POST with {id} in request body."),
        );
    }
    for (verb, path) in [
        ("GET", FEED),
        ("POST", "/companion"),
        ("GET", "/v1/audit-trail/companion//"),
        ("GET", "/v1/audit-trail/organisation/ref"),
        ("GET", "/v1/audit-trail/appointment/a/b"),
        ("PUT", VISIT),
    ] {
        assert_eq!(handle(&mut m, verb, path, None).status, 404);
    }
    assert!(m.calls.is_empty());
}

#[test]
fn only_active_members_with_audit_permission_can_read() {
    for (path, body) in paths() {
        let mut allowed = Memory::new(vec![]);
        ok(allowed.post(path, body.clone()));
        assert_eq!(allowed.calls.len(), 1);

        let mut m = Memory::new(vec![]);
        m.grant.as_mut().unwrap().permissions = vec!["companions:view:any".into()];
        msg(
            m.post(path, body.clone()),
            403,
            "Forbidden – insufficient permissions",
        );
        m.grant.as_mut().unwrap().permissions = vec!["audit:view:any".into()];
        m.grant.as_mut().unwrap().active = false;
        msg(
            m.post(path, body.clone()),
            403,
            "You are not associated with this organisation",
        );
        m.grant = None;
        assert_eq!(m.post(path, body).status, 401);
        assert!(m.calls.is_empty());
    }
    let mut m = Memory::new(vec![]);
    m.grant.as_mut().unwrap().permissions.clear();
    assert_eq!(
        handle(&mut m, "GET", "/v1/audit-trail/companion/ref", None).status,
        403
    );
}

#[test]
fn changed_access_discards_completed_reads() {
    for (path, body) in paths() {
        let mut m = Memory::new(vec![row(2, NOW)]);
        m.changed = true;
        msg(
            m.post(path, body),
            403,
            "Forbidden – insufficient permissions",
        );
        assert_eq!(m.calls.len(), 1);
    }
}

#[test]
fn identifiers_are_trimmed_and_cannot_override_the_practice() {
    let mut m = Memory::new(vec![]);
    for (path, key) in [(VISIT, "appointmentId"), (PATIENT, "patientId")] {
        for v in [Value::Null, json!(" \u{feff}"), json!(1), json!([])] {
            msg(
                m.post(path, json!({key:v})),
                400,
                &format!("{key} is required"),
            );
        }
        for v in ["a.b", "$x"] {
            msg(m.post(path, json!({key:v})), 400, &format!("Invalid {key}"));
        }
        ok(m.post(
            path,
            json!({key:" \u{feff}item\t","organisationId":"other"}),
        ));
        let f = &m.calls.last().unwrap()["where"];
        assert_eq!(f["organisationId"], "site");
        assert_eq!(
            if path == PATIENT {
                &f[key]
            } else {
                &f["OR"][0]["entityId"]
            },
            "item"
        );
    }
    for org in ["", "   ", "org.a", "$org"] {
        m.grant.as_mut().unwrap().organisation_id = org.into();
        msg(
            m.post(FEED, json!({})),
            400,
            if org.trim().is_empty() {
                "organisationId is required"
            } else {
                "Invalid organisationId"
            },
        );
    }
    assert_eq!(m.calls.len(), 2);
}

#[test]
fn summary_exposes_exactly_seven_ordered_fields() {
    let mut m = Memory::new(vec![row(2, NOW)]);
    let r = handle(&mut m, "POST", FEED, None);
    assert_eq!(r.status, 200);
    assert_eq!(
        r.body.to_string(),
        r#"{"entries":[{"id":"00000000-0000-4000-8000-000000000002","patientId":"subject","eventType":"APPOINTMENT_CREATED","actorType":"SYSTEM","actorName":null,"entityType":"APPOINTMENT","occurredAt":"2024-01-01T00:00:00.000Z"}],"nextCursor":null}"#
    );
    assert_eq!(
        m.calls,
        [
            json!({"where":{"organisationId":"site"},"select":{"id":true,"patientId":true,"eventType":true,"actorType":true,"actorName":true,"entityType":true,"occurredAt":true},"orderBy":[{"occurredAt":"desc"},{"id":"desc"}],"take":51})
        ]
    );
}

#[test]
fn feed_schema_coerces_whole_page_sizes_and_rejects_extras() {
    let mut m = Memory::new(vec![]);
    for v in [
        json!({"organisationId":"site"}),
        json!({"limit":false}),
        json!({"limit":null}),
        json!({"limit":0}),
        json!({"limit":101}),
        json!({"limit":"1rows"}),
        json!({"limit":"12.8"}),
        json!({"limit":[1,2]}),
        json!({"limit":[true]}),
        json!({"limit":"0x+1"}),
        json!({"cursor":"a".repeat(201)}),
        json!({"cursor":2}),
        json!({"cursor":null}),
        json!([]),
        Value::Null,
    ] {
        msg(m.post(FEED, v), 400, "Invalid audit request.");
    }
    assert!(m.calls.is_empty());
    for (v, take) in [
        (json!(100), 101),
        (json!(" \u{feff}12 "), 13),
        (json!("+2e1"), 21),
        (json!(true), 2),
        (json!("0x10"), 17),
        (json!("0b11"), 4),
        (json!("0O7"), 8),
        (json!([["5"]]), 6),
    ] {
        assert_eq!(
            ok(m.post(FEED, json!({"limit":v,"cursor":""}))),
            json!({"entries":[],"nextCursor":null})
        );
        assert_eq!(m.calls.last().unwrap()["take"], take);
    }
    msg(
        m.post(FEED, json!({"cursor":"a".repeat(200)})),
        400,
        "Invalid cursor",
    );
}

#[test]
fn feed_lookahead_and_disappearing_row_keep_same_time_ties() {
    let mut m = Memory::new(vec![row(3, NOW), row(2, NOW), row(1, NOW)]);
    let p = ok(m.post(FEED, json!({"limit":2})));
    assert_eq!(p["entries"].as_array().unwrap().len(), 2);
    assert_eq!(p["entries"][1]["id"], ID);
    assert_eq!(p["nextCursor"], TOKEN);
    m.rows = vec![row(1, NOW), row(5, EPOCH)];
    let next = ok(m.post(FEED, json!({"limit":2,"cursor":p["nextCursor"]})));
    assert_eq!(next["entries"][0]["id"], row(1, NOW)["id"]);
    assert_eq!(next["nextCursor"], Value::Null);
    assert_eq!(m.calls[1]["take"], 3);
    assert_eq!(
        m.calls[1]["where"],
        json!({"organisationId":"site","OR":[{"occurredAt":{"lt":1704067200000_i64}},{"occurredAt":1704067200000_i64,"id":{"lt":ID}}]})
    );
}

#[test]
fn cursor_copies_preserve_case_and_signed_milliseconds() {
    let mut m = Memory::new(vec![]);
    for (token, time) in [
        (format!(" \n{ZERO}==x"), 0),
        (PAST.to_owned(), -1),
        (format!("{}!?", ZERO), 0),
    ] {
        ok(m.post(FEED, json!({"cursor":token})));
        assert_eq!(
            m.calls.last().unwrap()["where"]["OR"][0]["occurredAt"]["lt"],
            time
        );
    }
    ok(m.post(
        FEED,
        json!({"cursor":"MHxBQkNERUYwMS1BQkNELUVGMDEtMjM0NS02Nzg5MDFBQkNERUY"}),
    ));
    assert_eq!(
        m.calls.last().unwrap()["where"]["OR"][1]["id"]["lt"],
        "ABCDEF01-ABCD-EF01-2345-678901ABCDEF"
    );
    for n in [-999999999999999_i64, 0, 999999999999999] {
        ok(handle(
            &mut m,
            "POST",
            FEED,
            Some(&json!({"cursor":URL_SAFE_NO_PAD.encode(format!("{n}|{ID}"))})),
        ));
        assert_eq!(m.calls.last().unwrap()["where"]["OR"][1]["occurredAt"], n);
    }
    for (date, token) in [(EPOCH, ZERO), ("1969-12-31T23:59:59.999Z", PAST)] {
        m.rows = vec![row(2, date), row(1, date)];
        assert_eq!(ok(m.post(FEED, json!({"limit":1})))["nextCursor"], token);
    }
}

#[test]
fn malformed_utf8_time_separator_and_uuid_never_query() {
    let mut m = Memory::new(vec![]);
    for data in [
        vec![0xff],
        b"0".to_vec(),
        format!("+1|{ID}").into_bytes(),
        format!("|{ID}").into_bytes(),
        format!("1|x|{ID}").into_bytes(),
        format!("1234567890123456|{ID}").into_bytes(),
        format!("1|{}", ID.replace('-', "a")).into_bytes(),
        format!("1|{}", ID.replace('4', "g")).into_bytes(),
    ] {
        msg(
            handle(
                &mut m,
                "POST",
                FEED,
                Some(&json!({"cursor":URL_SAFE_NO_PAD.encode(data)})),
            ),
            400,
            "Invalid cursor",
        );
    }
    msg(m.post(FEED, json!({"cursor":"+/="})), 400, "Invalid cursor");
    assert!(m.calls.is_empty());
}

#[test]
fn feed_checks_order_scope_and_even_the_extra_row() {
    let mut foreign = row(1, NOW);
    foreign["organisationId"] = json!("other");
    for rows in [
        vec![row(2, NOW), foreign],
        vec![row(2, NOW), row(3, NOW)],
        vec![row(2, NOW), row(2, NOW)],
        vec![row(2, EPOCH), row(1, NOW)],
        vec![row(3, NOW), row(2, NOW), row(1, NOW)],
    ] {
        msg(
            Memory::new(rows).post(FEED, json!({"limit":1})),
            500,
            "Unable to fetch audit trail.",
        );
    }
    msg(
        Memory::new(vec![row(2, NOW)]).post(FEED, json!({"cursor":TOKEN})),
        500,
        "Unable to fetch audit trail.",
    );
}

#[test]
fn companion_filters_keep_whitespace_duplicates_and_aliases() {
    let mut m = Memory::new(vec![row(2, NOW)]);
    let body = json!({"patientId":"subject","eventTypes":"COMPANION_ORG_LINK_CREATED, APPOINTMENT_CREATED,,APPOINTMENT_CREATED,APPOINTMENT_CREATED","entityTypes":["APPOINTMENT","PATIENT_ORGANISATION"],"before":"2024-01-02","limit":3});
    assert_eq!(
        ok(m.post(PATIENT, body)),
        json!({"entries":m.rows,"nextCursor":NOW})
    );
    assert_eq!(
        m.calls[0],
        json!({
            "where":{"organisationId":"site","patientId":"subject",
            "eventType":{"in":["PATIENT_ORG_LINK_CREATED"," APPOINTMENT_CREATED","","APPOINTMENT_CREATED","APPOINTMENT_CREATED"]},
            "entityType":{"in":["APPOINTMENT","PATIENT_ORGANISATION"]},
            "occurredAt":{"lt":"2024-01-02T00:00:00.000Z"}},
            "orderBy":{"occurredAt":"desc"},"take":3
        })
    );
    ok(m.post(
        PATIENT,
        json!({"patientId":"subject","eventTypes":[],"entityTypes":" \t"}),
    ));
    assert_eq!(
        m.calls[1]["where"],
        json!({"patientId":"subject","organisationId":"site"})
    );
    msg(
        m.post(PATIENT, json!({"patientId":"subject","eventTypes":[1]})),
        500,
        "Unable to fetch audit trail.",
    );
}

#[test]
fn appointment_includes_direct_and_metadata_links_only() {
    let mut via_metadata = row(1, EPOCH);
    via_metadata["entityType"] = json!("TASK");
    via_metadata["entityId"] = json!("task");
    via_metadata["metadata"] = json!({"appointmentId":"visit"});
    let mut m = Memory::new(vec![row(2, NOW), via_metadata]);
    let body = json!({"appointmentId":"visit","eventTypes":["IGNORED"],"entityTypes":[false],"patientId":"ignored","before":"2024-01-02","limit":5});
    assert_eq!(
        ok(m.post(VISIT, body)),
        json!({"entries":m.rows,"nextCursor":EPOCH})
    );
    assert_eq!(
        m.calls[0],
        json!({"where":{"organisationId":"site","OR":[
        {"entityType":"APPOINTMENT","entityId":"visit"},
        {"metadata":{"path":["appointmentId"],"equals":"visit"}}
    ],"occurredAt":{"lt":"2024-01-02T00:00:00.000Z"}},"orderBy":{"occurredAt":"desc"},"take":5})
    );
    m.rows[1]["metadata"] = json!({"nested":{"appointmentId":"visit"}});
    assert_eq!(m.post(VISIT, json!({"appointmentId":"visit"})).status, 500);
}

#[test]
fn detail_limits_use_decimal_prefix_floor_and_bounds() {
    let mut m = Memory::new(vec![]);
    for (value, take) in [
        (json!("\u{feff} +7more"), 7),
        (json!("20.3"), 20),
        (json!("1e2"), 1),
        (json!("0x10"), 1),
        (json!("-999"), 1),
        (json!(2.9), 2),
        (json!(-1.5), 1),
        (json!(true), 50),
        (json!(["3"]), 50),
        (json!(205), 200),
        (json!("9".repeat(400)), 200),
    ] {
        assert_eq!(
            ok(m.post(VISIT, json!({"appointmentId":"visit","limit":value}))),
            json!({"entries":[],"nextCursor":null})
        );
        assert_eq!(m.calls.last().unwrap()["take"], take);
    }
    msg(
        m.post(PATIENT, json!({"patientId":"p","limit":"no-digits"})),
        500,
        "Unable to fetch audit trail.",
    );
}

#[test]
fn before_normalizes_offsets_rollovers_and_local_time() {
    let mut m = Memory::new(vec![]);
    for (v, want) in [
        ("2023-12-31T23:30-0030", NOW),
        ("2024-01-01T01:00:00+01:00", NOW),
        ("2024-03-01T00:00:00.0099+01:00", "2024-02-29T23:00:00.009Z"),
        ("2024-02-29T24:00Z", "2024-03-01T00:00:00.000Z"),
        ("2023-02-29", "2023-03-01T00:00:00.000Z"),
        ("2024-04-31", "2024-05-01T00:00:00.000Z"),
        ("2024", NOW),
        ("2024-01", NOW),
        ("2024-01-01T00:00:00.0z", NOW),
        ("+010000-01-01T00:00:00.000Z", "+010000-01-01T00:00:00.000Z"),
        ("-000001-01-01T00:00:00.000Z", "-000001-01-01T00:00:00.000Z"),
    ] {
        ok(m.post(PATIENT, json!({"patientId":"p","before":v})));
        assert_eq!(m.calls.last().unwrap()["where"]["occurredAt"]["lt"], want);
    }
    m.fixed_time = Some(NOW.parse().unwrap());
    ok(m.post(
        VISIT,
        json!({"appointmentId":"v","before":"2023-12-31T19:00:00"}),
    ));
    assert_eq!(m.calls.last().unwrap()["where"]["occurredAt"]["lt"], NOW);
}

#[test]
fn invalid_before_values_are_omitted() {
    let mut m = Memory::new(vec![]);
    for v in [
        "-000000",
        "",
        "  ",
        "bad",
        "2024-99-01",
        "2024-01-00",
        "2024-01-01-x",
        "2024-02-03T24:01Z",
        "2024-02-03T12:60Z",
        "2024-02-03T12:00:60Z",
        "2024-02-03T12:00:00.Z",
        "2024-02-03T12:00:00.1xz",
        "2024-02-03T12:00:00:00Z",
        "2024-02-03T12:00:00+24:00",
        "-000000-01-01T00:00Z",
        "-271821-04-19",
        "+275760-09-14",
    ] {
        ok(m.post(PATIENT, json!({"patientId":"p","before":v})));
        assert_eq!(
            m.calls.last().unwrap()["where"],
            json!({"organisationId":"site","patientId":"p"})
        );
    }
}

#[test]
fn equal_times_keep_detail_order_and_last_timestamp_without_lookahead() {
    let mut m = Memory::new(vec![row(1, NOW), row(3, NOW)]);
    let r = m.post(PATIENT, json!({"patientId":"subject","limit":2}));
    assert_eq!(
        r.body.to_string(),
        format!(r#"{{"entries":{},"nextCursor":"{NOW}"}}"#, json!(m.rows))
    );
    assert_eq!(m.calls[0]["take"], 2);
    m.rows.clear();
    assert_eq!(
        ok(m.post(PATIENT, json!({"patientId":"subject","before":NOW}))),
        json!({"entries":[],"nextCursor":null})
    );
}

#[test]
fn foreign_out_of_order_or_unmatched_details_fail_closed() {
    let mut outside = row(2, NOW);
    outside["organisationId"] = json!("elsewhere");
    for (rows, params) in [
        (vec![outside], json!({"patientId":"subject"})),
        (vec![row(1, NOW)], json!({"patientId":"other"})),
        (
            vec![row(1, NOW)],
            json!({"patientId":"subject","eventTypes":"OTHER"}),
        ),
        (
            vec![row(1, NOW)],
            json!({"patientId":"subject","entityTypes":["TASK"]}),
        ),
        (
            vec![row(1, NOW)],
            json!({"patientId":"subject","before":NOW}),
        ),
        (
            vec![row(1, EPOCH), row(2, NOW)],
            json!({"patientId":"subject"}),
        ),
        (
            vec![row(1, NOW), row(2, NOW)],
            json!({"patientId":"subject","limit":1}),
        ),
        (vec![row(1, "2024")], json!({"patientId":"subject"})),
        (vec![row(1, "invalid")], json!({"patientId":"subject"})),
        (vec![json!({})], json!({"patientId":"subject"})),
    ] {
        msg(
            Memory::new(rows).post(PATIENT, params),
            500,
            "Unable to fetch audit trail.",
        );
    }
}

#[test]
fn read_errors_never_return_partial_entries() {
    for (path, body) in paths() {
        let mut m = Memory::new(vec![row(2, NOW)]);
        m.failure = Some(ReadError::Unavailable);
        msg(
            m.post(path, body.clone()),
            500,
            "Unable to fetch audit trail.",
        );
        m.failure = Some(ReadError::Denied);
        msg(
            m.post(path, body),
            403,
            "Forbidden – insufficient permissions",
        );
    }
}

#[test]
fn older_history_links_retain_the_date_boundary() {
    let mut m = Memory::new(vec![]);
    for (input, want) in [
        ("0", "2000-01-01"),
        ("\u{feff}5\n", "2001-05-01"),
        (" 2 ", "2001-02-01"),
        ("+1", "2001-01-01"),
        ("-2", "2001-02-01"),
        ("1.2", "2001-01-02"),
        ("1//24", "2001-01-24"),
        ("01///31", "2001-01-31"),
        ("1/2////2024", "2024-01-02"),
        ("1,,24", "2001-01-24"),
        (".5", "2001-05-01"),
        ("-0", "2000-01-01"),
        ("32", "2032-01-01"),
        ("50", "1950-01-01"),
        ("99", "1999-01-01"),
        ("2024-4-1", "2024-04-01"),
        ("10/20/2024", "2024-10-20"),
        ("2/29/24", "2024-02-29"),
        ("2025/2/29", "2025-03-01"),
        ("12345", "+012345-01-01"),
        ("-000001-1-2", "-000001-01-02"),
        ("-000000-03-12", "2001-03-12"),
    ] {
        ok(m.post(PATIENT, json!({"patientId":"p","before":input})));
        assert_eq!(
            m.calls.last().unwrap()["where"]["occurredAt"]["lt"],
            format!("{want}T00:00:00.000Z"),
            "{input}"
        );
    }
    for raw in [
        "13",
        "31",
        "1.2.3.4",
        "2024-04-0",
        "1//32",
        "1--24",
        "//",
        "1e1",
        "12.32",
        "4294967296",
    ] {
        ok(m.post(VISIT, json!({"appointmentId":"a","before":raw})));
        assert!(
            m.calls.last().unwrap()["where"].get("occurredAt").is_none(),
            "{raw}"
        );
    }
    m.fixed_time = Some("2024-10-19T22:00:00Z".parse().unwrap());
    ok(m.post(VISIT, json!({"appointmentId":"a","before":"10/20/2024"})));
    assert_eq!(
        m.calls.last().unwrap()["where"]["occurredAt"]["lt"],
        "2024-10-19T22:00:00.000Z"
    );
}

#[test]
fn mail_dates_keep_their_explicit_offset() {
    let mut m = Memory::new(vec![]);
    for (input, want) in [
        ("Wed, 01 Jan 2025 00:00:00 GMT", "2025-01-01T00:00:00.000Z"),
        (
            "Tue, 31 Dec 2024 21:00:00 -0300",
            "2025-01-01T00:00:00.000Z",
        ),
    ] {
        ok(m.post(VISIT, json!({"appointmentId":"v","before":input})));
        assert_eq!(m.calls.last().unwrap()["where"]["occurredAt"]["lt"], want);
    }
}
