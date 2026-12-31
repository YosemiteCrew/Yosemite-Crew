use serde_json::{Value, json};
use yc_backend::patient_flags::*;
use yc_shared::companion::Date;

const BASE: &str = "/v1/pms/organisation/org/patient-flags";
const TIME: &str = "2026-01-02T03:04:05.000Z";
const INITIAL: &str = "2025-01-01T00:00:00.000Z";
fn row() -> Value {
    json!({"id":"f","organisationId":"org","patientId":"p","flagType":"OTHER","severity":"MEDIUM",
 "title":"Sample","description":"Example","createdBy":null,"isActive":true,"resolvedAt":null,"resolvedBy":null,
 "createdAt":INITIAL,"updatedAt":INITIAL})
}
fn input() -> Value {
    json!({"patientId":"p","flagType":"OTHER","title":"Sample"})
}

struct Memory {
    rows: Vec<Value>,
    calls: Vec<Value>,
    grants: &'static str,
    mode: &'static str,
    revision: u32,
}
impl Memory {
    fn new() -> Self {
        Self {
            rows: vec![row()],
            calls: vec![],
            grants: "both",
            mode: "",
            revision: 1,
        }
    }
    fn call(&mut self, key: &str, data: Value) -> ResultOf<()> {
        self.calls.push(json!([key, data]));
        if self.mode == key {
            Err(Unavailable)
        } else {
            Ok(())
        }
    }
    fn run(&mut self, method: &str, suffix: &str, q: Value, b: Value, status: u16) -> Value {
        self.calls.clear();
        let path = format!("{BASE}{suffix}");
        let r = handle(self, method, &path, &q, &b);
        assert_eq!(r.status, status, "{:?}", r.body);
        r.body
    }
    fn send(&mut self, m: &str, s: &str, b: Value, status: u16) -> Value {
        self.run(m, s, json!({}), b, status)
    }
    fn keys(&self) -> Vec<&str> {
        self.calls.iter().map(|x| x[0].as_str().unwrap()).collect()
    }
}
impl Store for Memory {
    fn practice(&mut self, org: &str) -> ResultOf<Access> {
        self.call("practice", json!(org))?;
        let permission = match self.grants {
            "anonymous" => return Ok(Access::Anonymous),
            "inactive" => return Ok(Access::Inactive),
            "edit" => vec!["companions:edit:any"],
            "view" => vec!["companions:view:any"],
            _ => vec!["companions:view:any", "companions:edit:any"],
        };
        Ok(Access::Active {
            organisation_id: if self.grants == "foreign" {
                "other"
            } else {
                org
            }
            .into(),
            user_id: "user".into(),
            permissions: permission.into_iter().map(String::from).collect(),
        })
    }
    fn active_patient(&mut self, org: &str, p: &str) -> ResultOf<bool> {
        self.call(
            "membership",
            json!({"organisationId":org,"patientId":p,"status":"ACTIVE"}),
        )?;
        Ok(org == "org" && p == "p" && self.mode != "pending")
    }
    fn insert(&mut self, data: &NewFlag) -> ResultOf<Option<Flag>> {
        self.call("insert", json!(data))?;
        if data.organisation_id != "org" || data.patient_id != "p" || self.mode == "unlink" {
            return Ok(None);
        }
        let mut v = json!(data);
        v.as_object_mut().unwrap().extend(json!({"id":"new","resolvedAt":null,"resolvedBy":null,"createdAt":TIME,"updatedAt":TIME}).as_object().unwrap().clone());
        self.rows.push(v.clone());
        if self.mode == "wrong_insert" {
            v["patientId"] = json!("foreign");
        }
        Ok(Some(serde_json::from_value(v).unwrap()))
    }
    fn find(&mut self, org: &str, id: &str) -> ResultOf<Option<Snapshot>> {
        self.call("find", json!({"organisationId":org,"id":id}))?;
        Ok(self
            .rows
            .iter()
            .find(|r| r["id"] == id && (self.mode == "leak" || r["organisationId"] == org))
            .map(|v| Snapshot {
                flag: serde_json::from_value(v.clone()).unwrap(),
                revision: self.revision.to_string(),
            }))
    }
    fn list(&mut self, f: &Filter) -> ResultOf<Vec<Flag>> {
        self.call("list", json!(f))?;
        // Include unrelated flags and vary the order of the matches.
        Ok(serde_json::from_value(json!(self.rows)).unwrap())
    }
    fn compare_and_write(&mut self, old: &Snapshot, c: &Change) -> ResultOf<Write> {
        self.call("write", json!(c))?;
        let f = &old.flag;
        if self.mode == "race" {
            self.revision += 1;
        }
        if self.mode == "moved" {
            self.rows[0]["organisationId"] = json!("away");
        }
        let Some(v) = self.rows.iter_mut().find(|r| {
            r["id"] == f.id
                && r["organisationId"] == f.organisation_id
                && r["patientId"] == f.patient_id
        }) else {
            return Ok(Write::Missing);
        };
        if old.revision != self.revision.to_string() || v["isActive"] != true {
            return Ok(Write::Stale);
        }
        let data = json!(c);
        if !data.as_object().unwrap().is_empty() {
            v["updatedAt"] = json!(TIME);
        }
        v.as_object_mut()
            .unwrap()
            .extend(data.as_object().unwrap().clone());
        self.revision += 1;
        let mut result: Flag = serde_json::from_value(v.clone()).unwrap();
        if self.mode == "wrong_write" {
            result.patient_id = "other".into();
        }
        Ok(Write::Applied(Box::new(result)))
    }
    fn now(&self) -> Date {
        TIME.parse().unwrap()
    }
    fn record_safely(&mut self, a: Audit<'_>) -> ResultOf<()> {
        self.call("audit", json!(a))
    }
}

#[test]
fn create_and_audit() {
    let mut m = Memory::new();
    let f = m.send("POST", "", input(), 201);
    assert_eq!(m.keys(), ["practice", "membership", "insert", "audit"]);
    assert_eq!(
        m.calls[1][1],
        json!({"organisationId":"org","patientId":"p","status":"ACTIVE"})
    );
    assert_eq!(
        f,
        json!({"id":"new","organisationId":"org","patientId":"p","flagType":"OTHER","severity":"MEDIUM","title":"Sample","description":null,"createdBy":null,"isActive":true,"resolvedAt":null,"resolvedBy":null,"createdAt":TIME,"updatedAt":TIME})
    );
    assert_eq!(
        m.calls[3][1],
        json!({"organisationId":"org","patientId":"p","entityId":"p","entityType":"COMPANION","actorType":"PMS_USER","actorId":null,"eventType":"PATIENT_FLAG_CREATED","metadata":{"flagId":"new","flagType":"OTHER","severity":"MEDIUM"}})
    );
    let f=m.send("POST","",json!({"organisationId":"other","patientId":"p","flagType":"VIP","severity":"HIGH","title":" ","description":"","createdBy":"user","isActive":false}),201);
    assert_eq!(f["organisationId"], "org");
    assert_eq!(f["description"], "");
    assert_eq!(f["isActive"], true);
    assert_eq!(m.calls[3][1]["actorId"], "user");
    assert_eq!(f["severity"], "HIGH");
    for kind in [
        "AGGRESSION",
        "ESCAPE_RISK",
        "ALLERGY_WARNING",
        "ANXIETY",
        "SPECIAL_HANDLING",
        "BILLING_NOTE",
        "QUARANTINE",
    ] {
        let mut b = input();
        b["flagType"] = json!(kind);
        assert_eq!(m.send("POST", "", b, 201)["flagType"], kind);
    }
}

#[test]
fn edit_projection_and_empty_patch() {
    let mut m = Memory::new();
    m.rows[0]["hidden"] = json!(true);
    assert_eq!(m.send("GET", "/f", json!({}), 200), row());
    assert_eq!(m.calls[1][1], json!({"organisationId":"org","id":"f"}));
    let empty = json!({"organisationId":"bad","createdBy":null,"patientId":"bad","isActive":false,"id":"moved"});
    assert_eq!(m.send("PATCH", "/f", empty, 200), row());
    assert_eq!(m.calls[2][1], json!({}));
    let fields = json!({"flagType":"VIP","title":"new","description":"","severity":"CRITICAL"});
    let f = m.send("PATCH", "/f", fields.clone(), 200);
    assert_eq!(m.keys(), ["practice", "find", "write"]);
    assert_eq!(m.calls[2][1], fields);
    assert_eq!(f["description"], "");
    assert_eq!(f["updatedAt"], TIME);
    let f = m.send("PATCH", "/f", json!({"title":"next"}), 200);
    assert_eq!(m.calls[2][1], json!({"title":"next"}));
    assert_eq!(f["flagType"], "VIP");
}

#[test]
fn resolve_and_conflicts() {
    let mut m = Memory::new();
    let f = m.send(
        "POST",
        "/f/resolve",
        json!({"resolvedBy":"user","isActive":true,"resolvedAt":"ignored"}),
        200,
    );
    assert_eq!(m.keys(), ["practice", "find", "write", "audit"]);
    assert_eq!(
        m.calls[2][1],
        json!({"isActive":false,"resolvedAt":TIME,"resolvedBy":"user"})
    );
    assert_eq!(
        m.calls[3][1],
        json!({"organisationId":"org","patientId":"p","entityId":"p","entityType":"COMPANION","actorType":"PMS_USER","actorId":"user","eventType":"PATIENT_FLAG_RESOLVED","metadata":{"flagId":"f","flagType":"OTHER"}})
    );
    assert_eq!(f["isActive"], false);
    assert_eq!(f["resolvedAt"], TIME);
    assert_eq!(
        m.send("POST", "/f/resolve", json!({"resolvedBy":[]}), 409),
        json!({"error":"Flag is already resolved."})
    );
    assert_eq!(m.keys(), ["practice", "find"]);
    assert_eq!(
        m.send("PATCH", "/f", json!({}), 409),
        json!({"error":"Cannot update a resolved flag."})
    );
    assert_eq!(m.keys(), ["practice", "find"]);
    for body in [json!({}), json!({"resolvedBy":null})] {
        let mut m = Memory::new();
        assert_eq!(
            m.send("POST", "/f/resolve", body, 200)["resolvedBy"],
            Value::Null
        );
        assert_eq!(m.calls[3][1]["actorId"], Value::Null);
    }
}

#[test]
fn list_filters_and_order() {
    let mut m = Memory::new();
    for (id, level, at) in [
        ("low", "LOW", TIME),
        ("high", "HIGH", INITIAL),
        ("first", "CRITICAL", INITIAL),
        ("tie", "HIGH", INITIAL),
        ("newer", "HIGH", TIME),
    ] {
        let mut r = row();
        r["id"] = json!(id);
        r["severity"] = json!(level);
        r["createdAt"] = json!(at);
        r["isActive"] = json!(id != "high");
        m.rows.push(r);
    }
    for malformed in [
        json!("TRUE"),
        json!(false),
        json!(["true"]),
        json!(" false "),
    ] {
        let rows = m.run(
            "GET",
            "",
            json!({"isActive":malformed,"severity":"","patientId":"","flagType":""}),
            json!({}),
            200,
        );
        assert_eq!(m.calls[1][1], json!({"organisationId":"org"}));
        assert_eq!(
            rows.as_array()
                .unwrap()
                .iter()
                .map(|v| v["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["first", "newer", "high", "tie", "f", "low"]
        );
    }
    let q = json!({"isActive":"false","patientId":"p","flagType":"OTHER","severity":"HIGH"});
    let rows = m.run("GET", "", q, json!({}), 200);
    assert_eq!(rows, json!([m.rows[2]]));
    assert_eq!(
        m.calls[1][1],
        json!({"organisationId":"org","isActive":false,"patientId":"p","flagType":"OTHER","severity":"HIGH"})
    );
    assert_eq!(
        m.run("GET", "", json!({"isActive":"true"}), json!({}), 200)
            .as_array()
            .unwrap()
            .len(),
        5
    );
    for q in [json!({"patientId":"other"}), json!({"flagType":"VIP"})] {
        assert_eq!(m.run("GET", "", q, json!({}), 200), json!([]));
    }
    for q in [
        json!({"severity":"high"}),
        json!({"flagType":"bad"}),
        json!({"patientId":["p"]}),
    ] {
        assert_eq!(
            m.run("GET", "", q, json!({}), 500),
            json!({"error":"Internal server error."})
        );
    }
    m.run(
        "GET",
        "",
        json!({"patientId":0,"severity":false}),
        json!({}),
        200,
    );
    assert_eq!(m.calls[1][1], json!({"organisationId":"org"}));
}

#[test]
fn validation_before_reads() {
    let mut m = Memory::new();
    let bad=m.send("POST","",json!({"patientId":"","title":"","flagType":"bad","severity":"low","createdBy":false,"description":null}),400);
    assert_eq!(bad["error"]["fieldErrors"].as_object().unwrap().len(), 6);
    assert_eq!(
        bad["error"]["fieldErrors"]["severity"][0],
        "Invalid option: expected one of \"LOW\"|\"MEDIUM\"|\"HIGH\"|\"CRITICAL\""
    );
    assert_eq!(bad["error"]["formErrors"], json!([]));
    assert_eq!(m.keys(), ["practice"]);
    let missing = m.send("POST", "", json!({}), 400);
    assert_eq!(
        missing["error"]["fieldErrors"]["patientId"][0],
        "Invalid input: expected string, received undefined"
    );
    for v in [
        Value::Null,
        json!([]),
        json!(true),
        json!(7),
        json!(""),
        json!({"title":{}}),
        json!({"title":""}),
        json!({"description":null}),
    ] {
        let b = m.send("PATCH", "/absent", v, 400);
        assert!(b["error"]["formErrors"].is_array());
        assert_eq!(m.keys(), ["practice"]);
    }
    let title = "🐾".repeat(100);
    assert_eq!(
        m.send("PATCH", "/f", json!({"title":title}), 200)["title"],
        title
    );
    let mixed = format!("{title}a");
    assert_eq!(
        m.send("PATCH", "/f", json!({"title":mixed}), 200)["title"],
        mixed
    );
    let overlong = format!("{}a", title.repeat(2));
    let b = m.send("PATCH", "/f", json!({"title":overlong}), 400);
    assert_eq!(
        b["error"]["fieldErrors"]["title"][0],
        "Too big: expected string to have <=200 characters"
    );
}

#[test]
fn trusted_scope_and_permissions() {
    let mut m = Memory::new();
    for (grants, method, suffix, status) in [
        ("inactive", "POST", "", 403),
        ("foreign", "GET", "", 403),
        ("anonymous", "GET", "/f", 401),
        ("edit", "GET", "", 403),
        ("edit", "GET", "/f", 403),
        ("view", "POST", "", 403),
        ("view", "PATCH", "/f", 403),
        ("view", "POST", "/f/resolve", 403),
    ] {
        m.grants = grants;
        let b = m.send(
            method,
            suffix,
            json!({"userPermissions":["companions:edit:any"]}),
            status,
        );
        assert!(b["message"].is_string());
        assert_eq!(m.keys(), ["practice"]);
    }
    m.grants = "edit";
    let mut b = input();
    b["createdBy"] = json!("spoof");
    assert_eq!(m.send("POST", "", b, 201)["createdBy"], "user");
    assert_eq!(m.calls[3][1]["actorId"], "user");
    assert_eq!(
        m.send("POST", "/f/resolve", json!({"resolvedBy":"spoof"}), 200)["resolvedBy"],
        "user"
    );
    assert_eq!(m.calls[3][1]["actorId"], "user");
    for (method, path, status) in [
        ("GET", "/", 404),
        ("DELETE", BASE, 404),
        ("POST", &format!("{BASE}//resolve"), 404),
        ("GET", &BASE.replace("/org/", "/ org/"), 400),
    ] {
        assert_eq!(
            handle(&mut m, method, path, &Value::Null, &Value::Null).status,
            status
        );
    }
}

#[test]
fn membership_and_foreign_records() {
    let mut m = Memory::new();
    for mode in ["pending", "unlink"] {
        m.mode = mode;
        assert_eq!(
            m.send("POST", "", input(), 404),
            json!({"error":"Companion not found."})
        );
        assert_eq!(m.calls.len(), if mode == "pending" { 2 } else { 3 });
    }
    m.rows[0]["organisationId"] = json!("away");
    for mode in ["", "leak"] {
        m.mode = mode;
        for (method, path) in [("GET", "/f"), ("PATCH", "/f"), ("POST", "/f/resolve")] {
            assert_eq!(
                m.send(method, path, json!({}), 404),
                json!({"error":"Patient flag not found."})
            );
            assert_eq!(m.keys(), ["practice", "find"]);
        }
        assert_eq!(m.send("GET", "", json!({}), 200), json!([]));
    }
}

#[test]
fn atomic_guards_and_safe_failures() {
    for (mode, method, path, status) in [
        ("practice", "GET", "", 500),
        ("membership", "POST", "", 500),
        ("insert", "POST", "", 500),
        ("audit", "POST", "", 500),
        ("find", "GET", "/f", 500),
        ("list", "GET", "", 500),
        ("write", "PATCH", "/f", 500),
        ("wrong_insert", "POST", "", 500),
        ("wrong_write", "POST", "/f/resolve", 500),
        ("race", "PATCH", "/f", 409),
        ("race", "POST", "/f/resolve", 409),
        ("moved", "PATCH", "/f", 404),
    ] {
        let mut m = Memory::new();
        m.mode = mode;
        let b = m.send(method, path, input(), status);
        if mode == "practice" {
            assert_eq!(b, json!({"message":"Failed to resolve permissions"}));
        } else if status == 500 {
            assert_eq!(b, json!({"error":"Internal server error."}));
        }
        if mode != "audit" {
            assert!(!m.keys().contains(&"audit"));
        }
        if mode == "race" {
            assert_eq!(m.rows, vec![row()]);
            assert_eq!(b["error"], "Patient flag changed.");
        }
    }
    let mut m = Memory::new();
    m.send("POST", "/absent/resolve", json!({"resolvedBy":42}), 404);
    m.send("POST", "/f/resolve", json!({"resolvedBy":42}), 500);
    m.send("POST", "/f/resolve", Value::Null, 500);
    assert_eq!(m.rows, vec![row()]);
}

#[test]
fn empty_arrays_report_type_and_required_length_before_reads() {
    let mut m = Memory::new();
    let wrong_type = "Invalid input: expected string, received array";
    let required = "Too small: expected array to have >=1 items";
    for (method, path) in [("POST", ""), ("PATCH", "/f")] {
        let body = json!({"patientId":[], "title":[], "flagType":"OTHER", "description":[]});
        let mut fields = json!({"title":[wrong_type, required], "description":[wrong_type]});
        if method == "POST" {
            fields["patientId"] = json!([wrong_type, required]);
        }
        assert_eq!(
            m.send(method, path, body, 400),
            json!({"error":{"formErrors":[], "fieldErrors":fields}})
        );
        assert_eq!(m.keys(), ["practice"]);
    }
}

fn check_title_boundary(method: &str, path: &str, status: u16) {
    for title in [
        "a".repeat(200),
        "🐈".repeat(200),
        "a🐾".repeat(100),
        "e\u{301}".repeat(100),
    ] {
        let mut m = Memory::new();
        let mut body = input();
        body["title"] = json!(title);
        assert_eq!(m.send(method, path, body.clone(), status)["title"], title);

        body["title"] = json!(format!("{title}x"));
        assert_eq!(
            m.send(method, path, body, 400),
            json!({"error": {
                "formErrors": [],
                "fieldErrors": {"title": ["Too big: expected string to have <=200 characters"]}
            }})
        );
        assert_eq!(m.keys(), ["practice"]);
    }
}

#[test]
fn create_title_counts_unicode_code_points() {
    check_title_boundary("POST", "", 201);
}

#[test]
fn update_title_counts_unicode_code_points() {
    check_title_boundary("PATCH", "/f", 200);
}
