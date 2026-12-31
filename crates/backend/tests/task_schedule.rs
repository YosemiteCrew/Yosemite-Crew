use serde_json::{Value, json};
use yc_backend::task_schedule::*;
use yc_shared::{companion::Date, task_schedule::Schedule};

fn now() -> Date {
    "2026".parse().unwrap()
}
fn row() -> Schedule {
    serde_json::from_value(json!({"id":"s","templateInstanceId":"i","templateId":"t","templateVersion":2,"templateKind":"TASK_TEMPLATE","organisationId":"o","createdBy":"u","status":"COMPLETED","scheduleInput":null,"materializedSeeds":[],"generatedTaskIds":["a",null," ","b"],"metadata":null})).unwrap()
}
#[derive(Default)]
struct Fixture {
    case: String,
    input: Option<Value>,
    stored: Value,
    effects: Vec<String>,
    calls: Vec<String>,
    committed: bool,
    rolled_back: bool,
}
impl Transaction for Fixture {
    fn run(&mut self, op: impl FnOnce(&mut dyn Store) -> Result<Value>) -> Result<Value> {
        let before = (self.stored.clone(), self.effects.clone());
        let result = op(self);
        if result.is_err() {
            (self.stored, self.effects) = before;
        }
        self.rolled_back = result.is_err();
        self.committed = result.is_ok();
        result
    }
}
impl Store for Fixture {
    fn list(&mut self, org: &str, e: &str, owner: Option<&str>) -> Result<Vec<Listed>> {
        assert_eq!((org, e), ("o", "e"));
        self.calls.push(format!("list:{}", owner.unwrap_or("*")));
        let mut rows = vec![];
        for (id, org, encounter, user, year) in [
            ("s", "o", "e", "u", "2025"),
            ("new", "o", "e", "x", "2026"),
            ("other", "o", "e", "x", "2024"),
            ("wrong", "p", "e", "u", "2027"),
            ("else", "o", "f", "u", "2027"),
        ] {
            let mut s = row();
            s.id = id.into();
            s.organisation_id = org.into();
            s.created_by = user.into();
            if id == "new" {
                s.activated_by = Some("u".into())
            }
            rows.push(Listed {
                schedule: s,
                encounter: encounter.into(),
                updated: now(),
                created: year.parse().unwrap(),
            });
            if self.case == "listEncounterSchedules" {
                break;
            }
        }
        Ok(rows)
    }
    fn load(&mut self, id: &str) -> Result<Option<Instance>> {
        assert_eq!(id, "i");
        self.calls.push("load".into());
        let c = self.case.as_str();
        if c == "missing" {
            return Ok(None);
        }
        let mut s = row();
        if c == "resume" {
            s.status = "PAUSED".into()
        }
        if c == "cross" {
            s.organisation_id = "p".into()
        }
        if c == "creator" {
            s.created_by = "x".into()
        }
        if c == "activator" {
            s.activated_by = Some("x".into())
        }
        Ok(Some(Instance {
            id: "i".into(),
            org: if c == "foreign" { "p" } else { "o" }.into(),
            author: Some("u".into()),
            signer: Some("signer".into()),
            template: "t".into(),
            version: 2,
            kind: match c {
                "unsupported" => "other",
                "ward" | "admit" | "day" | "blocks" => "CARE_PATHWAY",
                _ => "TASK_TEMPLATE",
            }
            .into(),
            ownership: if c == "ward" {
                "YC_LIBRARY"
            } else {
                "USER_TEMPLATE"
            }
            .into(),
            input:self.input.clone().unwrap_or_else(||match c{
 "ward"|"admit"=>json!({"taskBlocks":[{"timeOfDay":"00:00","audience":"PARENT"},{"timeOfDay":"01:00"}]}),
 _=>json!({"category":"ADMIN","defaultRole":"EMPLOYEE"})}),
            appointment: matches!(c, "ward" | "day" | "wrong" | "blocks" | "one" | "fresh").then(|| "a".into()),
            encounter: (c == "admit").then(|| "e".into()),
            case_id: None,
            signed: None,
            created: now(),
            schedule: (!matches!(c, "apply" | "absent" | "fresh")).then_some(s),
        }))
    }
    fn appointment(&mut self, org: &str, id: &str) -> Result<Option<Appointment>> {
        assert_eq!((org, id), ("o", "a"));
        Ok(Some(Appointment {
            id: id.into(),
            org: if self.case == "wrong" { "p" } else { "o" }.into(),
            encounter: None,
            inpatient: matches!(self.case.as_str(), "ward" | "blocks"),
            start: Some("2024-02-28T23:30:00.123Z".parse().unwrap()),
            patient: json!({"id":" p ","parent":{"id":" par "}}),
            lead: Value::Null,
            support: json!([{"id":" "},{"id":" team "}]),
        }))
    }
    fn admission(&mut self, o: &str, e: &str) -> Result<Option<Date>> {
        assert_eq!((o, e), ("o", "e"));
        Ok(Some(now()))
    }
    fn cancel(&mut self, o: &str, s: &str, t: &str, u: &str) -> Result<()> {
        assert_eq!((o, s, u), ("o", "s", "u"));
        self.effects.push(format!("cancel:{t}"));
        self.calls.push(format!("cancel:{t}"));
        if self.case == "fail" && t == "a" {
            return Err(Error(409, "blocked".into()));
        }
        Ok(())
    }
    fn persist(&mut self, _: &Instance, _: Option<&str>, s: &Schedule) -> Result<String> {
        self.stored = s.materialized_seeds.clone();
        if self.case == "ward" {
            assert_eq!(self.stored[0]["patientId"], "p");
            assert_eq!(self.stored[0]["assignedTo"], "par");
            assert_eq!(self.stored[1]["assignedTo"], "team");
            assert_eq!(self.stored[0]["source"], "YC_LIBRARY")
        } else if self.input.is_none() {
            assert_eq!(self.stored[0]["assignedTo"], "u");
            assert_eq!(self.stored[0]["source"], "ORG_TEMPLATE")
        }
        self.calls
            .push(if s.id.is_empty() { "persist" } else { "update" }.into());
        Ok(if self.case == "bad" { "wrong" } else { "s" }.into())
    }
    fn create(&mut self, _: &Schedule, seed: &Seed, n: Option<bool>) -> Result<Option<String>> {
        assert_eq!(
            self.stored[self.calls.iter().filter(|v| *v == "create").count()],
            seed.data
        );
        self.calls.push("create".into());
        self.effects.push("create".into());
        if self.case == "skip" {
            assert_eq!(n, Some(false));
            return Ok(None);
        }
        Ok(Some("new".into()))
    }
    fn update(&mut self, s: &Schedule) -> Result<()> {
        self.calls.push("update".into());
        if self.case == "skip" {
            assert_eq!(s.metadata["skippedSeeds"], 1)
        }
        if self.case == "late" {
            return Err(Error(503, "unavailable".into()));
        }
        Ok(())
    }
}
fn call(
    case: &str,
    a: &str,
    user: &str,
    permissions: &[&str],
    body: Value,
) -> (Fixture, u16, Value) {
    let mut f = Fixture {
        case: case.into(),
        ..Default::default()
    };
    let (method, path) = if a == "list" {
        ("GET", "encounter/e".into())
    } else {
        ("POST", format!("template-instance/ i /${a}"))
    };
    let (code, v) = handle(
        &mut f,
        Some(&Session {
            user,
            active_org: Some("o"),
            permissions,
        }),
        method,
        &format!("/fhir/v1/task-schedule/organisation/o/{path}"),
        &body,
        &now(),
    );
    (f, code, v)
}
#[test]
fn controller_traces() {
    let mut traces = vec![];
    for (name, a, code, status, calls) in [
        ("listEncounterSchedules", "list", 200, "", "list:u"),
        (
            "apply",
            "apply",
            200,
            "completed",
            "load persist create update",
        ),
        ("pause", "pause", 200, "on-hold", "load update"),
        ("resume", "resume", 200, "accepted", "load update"),
        (
            "cancel",
            "cancel",
            200,
            "cancelled",
            "load cancel:a cancel:b update",
        ),
        (
            "regenerate",
            "regenerate",
            200,
            "completed",
            "load cancel:a cancel:b update create update",
        ),
        ("repeat", "apply", 200, "completed", "load"),
        ("invalid", "resume", 400, "", "load"),
        ("denied", "pause", 403, "", "load"),
    ] {
        let (f, s, b) = call(
            name,
            a,
            match name {
                "denied" => "x",
                _ => "u",
            },
            &["tasks:view:own", "tasks:edit:own"],
            Value::Null,
        );
        assert_eq!(s, code, "{name}");
        assert_eq!(f.calls.join(" "), calls);
        assert_eq!(f.committed, s == 200);
        if !status.is_empty() {
            assert_eq!(b["status"], status)
        }
        traces.push(json!({"name":name,"status":s,"body":b,"calls":f.calls}))
    }
    println!("TRACE {}", json!(traces));
}
#[test]
fn permissions_and_scope() {
    let mut f = Fixture::default();
    let s = Session {
        user: "u",
        active_org: Some("o"),
        permissions: &["tasks:view:any"],
    };
    for (path, session, status) in [
        ("o/encounter/e", None, 401),
        ("p/encounter/e", Some(&s), 403),
        (" /encounter/e", Some(&s), 400),
        ("o/encounter/ ", Some(&s), 400),
        ("o/other/e", Some(&s), 404),
        ("o/encounter/", Some(&s), 404),
    ] {
        assert_eq!(
            handle(
                &mut f,
                session,
                "GET",
                &format!("/fhir/v1/task-schedule/organisation/{path}"),
                &Value::Null,
                &now()
            )
            .0,
            status
        )
    }
    assert!(f.calls.is_empty());
    let edit = Session {
        permissions: &["tasks:edit:any"],
        ..s
    };
    assert_eq!(
        handle(
            &mut f,
            Some(&edit),
            "POST",
            "/fhir/v1/task-schedule/organisation/o/template-instance/ /$apply",
            &Value::Null,
            &now()
        )
        .0,
        404
    );
    assert!(f.calls.is_empty());
    for (case, u, p, code) in [
        ("", " ", "tasks:edit:any", 400),
        ("", "u", "tasks:view:any", 403),
        ("missing", "u", "tasks:edit:any", 404),
        ("foreign", "u", "tasks:edit:any", 403),
        ("cross", "u", "tasks:edit:any", 403),
        ("absent", "u", "tasks:edit:any", 404),
        ("activator", "x", "tasks:edit:own", 403),
        ("creator", "x", "tasks:edit:own", 200),
        ("", "signer", "tasks:edit:own", 200),
        ("", "x", "tasks:edit:any", 200),
    ] {
        let (f, s, _) = call(case, "pause", u, &[p], Value::Null);
        assert_eq!(s, code);
        if code != 200 {
            assert!(f.calls.len() <= 1)
        }
    }
    for (p, count) in [("tasks:view:own", 2), ("tasks:view:any", 3)] {
        let (_, _, v) = call("scope", "list", "u", &[p], Value::Null);
        assert_eq!(v["total"], count);
        assert_eq!(v["entry"][0]["resource"]["id"], "new")
    }
}
#[test]
fn regeneration_uses_service_time_for_local_clock_readings() {
    const CHILD: &str = "YC_SCHEDULE_CLOCK_TEST";
    if std::env::var_os(CHILD).is_none() {
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .env(CHILD, "1")
            .env("TZ", "Europe/Warsaw")
            .args([
                "--exact",
                "regeneration_uses_service_time_for_local_clock_readings",
            ])
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stdout)
        );
        assert!(String::from_utf8_lossy(&run.stdout).contains("1 passed"));
        return;
    }
    for (input, expected) in [
        ("2027-03-28T02:30:00", "2027-03-28T01:30:00.000Z"),
        ("2027-10-31T02:30:00", "2027-10-31T00:30:00.000Z"),
        ("2027-03-28T02:30:00Z", "2027-03-28T02:30:00.000Z"),
        ("2027-03-28", "2027-03-28T00:00:00.000Z"),
    ] {
        let (f, status, response) = call(
            "regenerate",
            "regenerate",
            "u",
            &["tasks:edit:own"],
            json!({"resourceType":"Parameters","parameter":[
                {"name":"notify","valueBoolean":false},
                {"name":"deferUntil","valueDateTime":input},
                null
            ]}),
        );
        assert_eq!(status, 200);
        assert_eq!(response["status"], "draft");
        assert_eq!(response["authoredOn"], "2026-01-01T00:00:00.000Z");
        assert_eq!(response["extension"][7]["valueString"], expected);
        assert_eq!(f.calls, ["load", "cancel:a", "cancel:b", "update"]);
    }
}

#[test]
fn malformed_options_do_not_force_launch() {
    for option in [
        json!({"name":"deferUntil","valueDateTime":2034567890123_i64}),
        json!({"name":"deferUntil","valueDateTime":"bad"}),
        json!({"name":"notify","valueBoolean":"false"}),
    ] {
        let (f, status, _) = call(
            "regenerate",
            "regenerate",
            "u",
            &["tasks:edit:own"],
            json!({"resourceType":"Parameters","parameter":[option]}),
        );
        assert_eq!(status, 500);
        assert!(f.calls.is_empty());
    }
}

#[test]
fn forced_generation_and_failures() {
    for (c, status) in [
        ("unsupported", 400),
        ("day", 400),
        ("wrong", 403),
        ("fail", 409),
        ("late", 503),
        ("bad", 500),
        ("ward", 200),
        ("admit", 200),
        ("skip", 200),
        ("future", 200),
    ] {
        let defer = if c == "future" { "2027" } else { "2026" };
        let (f, s, v) = call(
            c,
            "apply",
            " u ",
            &["tasks:edit:own"],
            json!({"resourceType":"Parameters","parameter":[{"name":"force","valueBoolean":true},{"name":"notify","valueBoolean":false},{"name":"deferUntil","valueDateTime":defer}]}),
        );
        assert_eq!(s, status, "{c}");
        assert_eq!(f.rolled_back, status != 200);
        match c {
            "fail" => assert_eq!(f.calls, ["load", "cancel:a"]),
            "future" => {
                assert_eq!(v["status"], "draft");
                assert!(!f.calls.contains(&"create".into()))
            }
            "ward" | "admit" => assert_eq!(v["status"], "accepted"),
            "skip" => assert_eq!(v["output"], json!([])),
            _ => assert!(v["message"].is_string()),
        }
    }
    assert_eq!(
        call(
            "",
            "apply",
            "u",
            &["tasks:edit:any"],
            json!({"resourceType":"Parameters","parameter":false})
        )
        .1,
        500
    )
}

fn expand(kind: &str, input: Value, defer: bool, status: u16) -> Value {
    let mut f = Fixture {
        case: kind.into(),
        input: Some(input.clone()),
        ..Default::default()
    };
    let body = if defer {
        json!({"resourceType":"Parameters","parameter":[{"name":"deferUntil","valueDateTime":"2027-01-01T00:00:00.000Z"}]})
    } else {
        Value::Null
    };
    let fresh = kind == "fresh";
    let action = if fresh { "apply" } else { "regenerate" };
    let (code, response) = handle(
        &mut f,
        Some(&Session {
            user: "u",
            active_org: Some("o"),
            permissions: &["tasks:edit:own"],
        }),
        "POST",
        &format!("/fhir/v1/task-schedule/organisation/o/template-instance/i/${action}"),
        &body,
        &now(),
    );
    println!(
        "CASE {}",
        json!({"action":action,"kind":kind,"input":input,"body":body,"code":code,"stored":f.stored,"calls":f.calls,"response":response})
    );
    assert_eq!(code, status);
    assert_eq!(f.rolled_back, status != 200);
    if fresh {
        assert_eq!(
            response["extension"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["url"].as_str().unwrap().ends_with("materialized-seeds"))
                .unwrap()["valueString"],
            r#"[{"source":"ORG_TEMPLATE","templateId":"t","organisationId":"o","appointmentId":"a","patientId":"p","createdBy":"u","assignedBy":"u","assignedTo":"team","audience":"EMPLOYEE_TASK","category":"ADMIN","name":"Task","dueAt":"2024-02-29T00:00:00.123Z","recurrence":{"type":"ONCE","isMaster":true,"endDate":"2024-02-29T00:00:00.123Z"}}]"#
        );
    }
    let mut calls = if fresh {
        vec!["load"]
    } else {
        vec!["load", "cancel:a", "cancel:b"]
    };
    if status == 200 {
        calls.push(if fresh { "persist" } else { "update" });
        if !defer {
            calls.extend(std::iter::repeat_n(
                "create",
                f.stored.as_array().unwrap().len(),
            ));
            calls.push("update")
        } else {
            assert_eq!(response["status"], "draft")
        }
    } else {
        assert!(f.effects.is_empty());
        assert_eq!(response, json!({"message":"Internal Server Error"}))
    }
    assert_eq!(f.calls, calls);
    f.stored
}

#[test]
fn template_sections() {
    let first = expand(
        "fresh",
        json!({"taskKind":"ADMIN","defaultRole":"EMPLOYEE","dueOffsetMinutes":30,"recurrence":{"type":"ONCE","endAfterDays":0}}),
        false,
        200,
    );
    assert_eq!(first[0]["dueAt"], "2024-02-29T00:00:00.123Z");

    let s = expand(
        "one",
        json!({"name":" Note ","sections":[
        {"id":"definition","data":{"category":"ADMIN","name":"unused"},"values":{"description":"A","defaultMedication":null}},
        {"id":"assignment","fields":[{"key":"defaultRole","answer":"PARENT"},{"key":"defaultAssigneeRole","defaultValue":"EMPLOYEE_TASK"},{"key":"syncWithCalendar","value":false}]},
        {"id":"timing","dueOffsetMinutes":30,"defaultReminderOffsetMinutes":0,"recurrence":{"type":"CUSTOM","customCron":"0 1 * * *","defaultEndOffsetDays":0,"endAfterDays":2}}
        ]}),
        true,
        200,
    );
    assert_eq!(
        s,
        json!([{"organisationId":"o","templateId":"t","source":"ORG_TEMPLATE","createdBy":"u","assignedBy":"u","patientId":"p","appointmentId":"a","assignedTo":"team","audience":"PARENT_TASK","name":"Note","category":"ADMIN","description":"A","medication":null,"syncWithCalendar":false,"dueAt":"2024-02-29T00:00:00.123Z","reminder":{"enabled":true,"offsetMinutes":0},"recurrence":{"type":"CUSTOM","cronExpression":"0 1 * * *","isMaster":true,"endDate":"2024-02-29T00:00:00.123Z"}}])
    );
    let s = expand(
        "one",
        json!({"taskKind":"CUSTOM","defaultRole":"PARENT_TASK","recurrence":"DAILY","dueOffsetMinutes":-1440}),
        false,
        200,
    );
    assert_eq!(s[0]["name"], "Task");
    assert_eq!(s[0]["assignedTo"], "par");
    assert_eq!(s[0]["category"], "CUSTOM");
    assert_eq!(s[0]["dueAt"], "2024-02-27T23:30:00.123Z");
}

#[test]
fn dependency_windows() {
    let ties = expand(
        "blocks",
        json!({"taskBlocks":[
        {"id":"a","name":"first","timeOfDay":"23:59","dayOffset":307},
        {"id":"b","name":"second","timeOfDay":"23:59","dayOffset":307},
        {"id":"c","name":"third","timeOfDay":"24:00","dayOffset":307}
        ]}),
        false,
        200,
    );
    assert_eq!(ties[0]["name"], "first");
    assert_eq!(ties[1]["name"], "second");
    assert_eq!(ties[2]["dueAt"], "2025-01-01T00:00:00.000Z");
    let s = expand(
        "blocks",
        json!({"admissionOffsetMinutes":60,"sections":[{"id":"schedule","values":{"taskBlocks":[null,
 {"id":"b","dependsOn":["a"," "],"name":" B ","timeOfDay":"18:00","recurrence":{"type":"WEEKLY","endAfterDays":"1.5"},"assignedRole":"PARENT","reminderOffsetMinutes":5},
 {"id":"a","timeOfDay":"10:00","name":"A","category":" ADMIN ","additionalNotes":"X"},
 {"id":"c","timeOfDay":"11:00","name":"C","dependsOn":["a"]},
 {"timeOfDay":"12:00","dayOffset":"1","name":"D"},
 {"timeOfDay":"24:00","dayOffset":1},
 {"timeOfDay":"01:00","dayOffset":3},
 {"timeOfDay":"01:00","dayOffset":4}
 ],"shiftWindows":[{},{"start":"14:00","end":"17:00","days":[4]},{"start":"08:00","end":"10:00","days":[4]}],
 "exceptions":[{"date":"2024-03-01","mode":"SHIFT","start":"19:30"},{"date":"2024-03-02","mode":"SKIP"},{"date":"2024-03-03","mode":"SHIFT"}]}}],
 "followUpTaskName":"End","dischargeOffsetMinutes":90}),
        false,
        200,
    );
    assert_eq!(s.as_array().unwrap().len(), 7);
    for (i, (name, date)) in [
        ("A", "02-29T10:00"),
        ("B", "02-29T08:00"),
        ("C", "02-29T14:00"),
        ("D", "03-01T19:30"),
        ("", "03-03T01:00"),
        ("", "03-04T01:00"),
        ("End", "02-29T01:00"),
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(s[i]["name"], *name);
        assert_eq!(
            s[i]["dueAt"],
            format!("2024-{date}:00.{}Z", if i == 6 { "123" } else { "000" })
        )
    }
    assert_eq!(s[1]["assignedTo"], "par");
    assert_eq!(s[1]["recurrence"]["endDate"], "2024-03-01T20:00:00.000Z");
    assert!(
        s[6].to_string()
            .contains(r#""category":"Discharge","name":"End""#)
    );
    assert_eq!(s[6]["reminder"]["offsetMinutes"], 0);
    assert_eq!(expand("blocks", json!({}), false, 200), json!([]));
    let s = expand(
        "blocks",
        json!({"taskBlocks":[{"timeOfDay":"09:00","dependsOn":["ignored"]}],"followUpTaskName":"End","signOffRequired":false}),
        true,
        200,
    );
    assert!(s[1].get("reminder").is_none());
}

#[test]
fn invalid_snapshots() {
    for v in [
        Value::Null,
        json!({"category":"ADMIN"}),
        json!({"category":"OTHER","defaultRole":"EMPLOYEE"}),
    ] {
        expand("one", v, false, 500);
    }
    for r in [
        json!("CUSTOM"),
        json!("other"),
        json!({}),
        json!(false),
        json!({"type":"ONCE","endAfterDays":-1}),
        json!({"type":"DAILY","endAfterDays":"bad"}),
        json!({"type":"DAILY","endAfterDays":1e25}),
        json!({"type":"DAILY","endAfterDays":{}}),
    ] {
        expand(
            "one",
            json!({"category":"ADMIN","defaultRole":"EMPLOYEE","recurrence":r}),
            false,
            500,
        );
    }
    for v in [
        json!({"taskBlocks":[{"id":"x","dependsOn":["y"],"timeOfDay":"08:00"}]}),
        json!({"taskBlocks":[{"id":"x","dependsOn":["x"],"timeOfDay":"08:00"}]}),
        json!({"taskBlocks":[{}]}),
        json!({"taskBlocks":[{"timeOfDay":"01:xx"}]}),
        json!({"shiftWindows":[null]}),
        json!({"taskBlocks":[{"timeOfDay":"09:00","dayOffset":"bad"}]}),
    ] {
        expand("blocks", v, false, 500);
    }
}
