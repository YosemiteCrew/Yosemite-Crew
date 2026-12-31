use Ownership::*;
use serde_json::{Value as Json, from_value, json};
use yc_backend::templates::*;

const ROOT: &str = "/v1/templates/pms/";
const LIB: &str = "templates/library";
const ORG: &str = "templates/organisation/p";
const ME: &str = "templates/organisation/p/users/me";
const ONE: &str = "templates/organisation/p/a";
const USER: Caller = Caller {
    practice: "p",
    user: "u",
    forms: true,
    tasks: false,
};
const TASK: Caller = Caller {
    practice: "p",
    user: "u",
    forms: false,
    tasks: true,
};

fn version(id: &str, n: i32) -> Json {
    json!({
        "templateId":id, "id":format!("{id}-{n}"), "version":n, "createdBy":"u",
        "createdAt":STAMP, "updatedAt":STAMP, "publishedAt":null,
        "schemaSnapshot":null, "renderConfigSnapshot":null, "validationSnapshot":null
    })
}
const STAMP: &str = "2026-01-01T00:00:00.000Z";

fn row(id: &str, owner: Ownership, rules: Json) -> Json {
    json!({
        "id":id, "ownership":owner,
        "organisationId":(owner!=Library).then_some("p"),
        "ownerUserId":(owner==Personal).then_some("u"),
        "scope":"SERVICE", "status":"PUBLISHED", "kind":"FORM",
        "name":id, "description":"demo", "catalogLinks":[], "rules":rules,
        "createdBy":"u", "updatedBy":"u", "createdAt":STAMP, "updatedAt":STAMP,
        "latestVersion":2, "publishedVersion":1, "versions":[version(id,1),version(id,2)]
    })
}

#[derive(Default)]
struct Store {
    rows: Vec<Json>,
    calls: Vec<String>,
    fault: &'static str,
}
impl Reader for Store {
    fn list(&mut self, f: &Filter<'_>, limit: usize) -> Read<Vec<Template>> {
        assert_eq!(limit, LIMIT);
        assert_eq!(f.practice, (f.ownership != Library).then_some("p"));
        assert_eq!(f.owner, (f.ownership == Personal).then_some("u"));
        self.calls.push(format!("{:?}", f.ownership));
        if self.fault == "overflow" {
            return Ok((0..=limit)
                .map(|_| from_value(self.rows[0].clone()).unwrap())
                .collect());
        }
        if self.fault == "offline" {
            return Err(Unavailable);
        }
        // Deliberately return unfiltered rows to exercise the second boundary.
        Ok(self
            .rows
            .iter()
            .filter(|v| self.fault == "bucket" || v["ownership"] == json!(f.ownership))
            .map(|v| from_value(v.clone()).unwrap())
            .collect())
    }
    fn by_id(&mut self, _: &Caller, id: &str) -> Read<Option<Template>> {
        self.calls.push(format!("id:{id}"));
        Ok(self.rows.first().cloned().map(|v| from_value(v).unwrap()))
    }
    fn version(&mut self, _: &Caller, id: &str, n: i32) -> Read<Option<Version>> {
        self.calls.push(format!("version:{id}:{n}"));
        let mut v = version(id, n);
        match self.fault {
            "missing" => return Ok(None),
            "wrong" => v["templateId"] = json!("foreign"),
            "number" => v["version"] = json!(9),
            "snapshot" => v["schemaSnapshot"] = json!({"sections":[1]}),
            _ => (),
        }
        Ok(Some(from_value(v).unwrap()))
    }
    fn appointment(
        &mut self,
        p: &str,
        id: Option<&str>,
        e: Option<&str>,
    ) -> Read<Option<Appointment>> {
        assert_eq!(p, "p");
        self.calls.push("appointment".into());
        Ok(id.map(|a| Appointment {
            practice: if a == "other" { "x" } else { p }.into(),
            id: if a == "wrong" { "x" } else { a }.into(),
            encounter: e.map(String::from),
            inpatient: a == "in",
        }))
    }
    fn encounter(&mut self, p: &str, e: &str) -> Read<Option<Encounter>> {
        assert_eq!(p, "p");
        self.calls.push("encounter".into());
        Ok((e != "none").then(|| Encounter {
            practice: if e == "other" { "x" } else { p }.into(),
            id: if e == "wrong" { "x" } else { e }.into(),
        }))
    }
    fn admission(&mut self, p: &str, e: &str) -> Read<Option<Encounter>> {
        assert_eq!(p, "p");
        self.calls.push("admission".into());
        Ok(match e {
            "admit" | "bad-practice" | "bad-id" => Some(Encounter {
                practice: if e == "bad-practice" { "x" } else { p }.into(),
                id: if e == "bad-id" { "x" } else { e }.into(),
            }),
            _ => None,
        })
    }
}
impl Store {
    fn new(rows: Vec<Json>) -> Self {
        Self {
            rows,
            ..Self::default()
        }
    }
    fn run(&mut self, c: Option<&Caller>, path: &str, q: Json) -> Response {
        self.calls.clear();
        get(self, c, &format!("{ROOT}{path}"), &q)
    }
    fn request(&mut self, path: &str, q: Json) -> Response {
        self.run(Some(&USER), path, q)
    }
    fn resolve(&mut self, mut q: Json) -> Response {
        q["organisationId"] = json!("p");
        if q.get("kind").is_none() {
            q["kind"] = json!("FORM")
        }
        self.request("resolve", q)
    }
}

#[test]
fn grants_and_tenant_boundaries() {
    let mut s = Store::default();
    assert_eq!(s.run(None, LIB, json!({})).0, 401);
    let denied = Caller {
        forms: false,
        ..USER
    };
    for c in [
        &denied,
        &Caller { user: "", ..USER },
        &Caller {
            practice: "",
            ..USER
        },
    ] {
        assert!(matches!(s.run(Some(c), LIB, json!({})).0, 401 | 403));
    }
    for (route, key) in [
        (LIB, "organisationId"),
        (ONE, "ownerUserId"),
        ("resolve", "userId"),
    ] {
        assert_eq!(s.request(route, json!({(key):"foreign"})).0, 403);
    }
    assert_eq!(s.run(Some(&TASK), ORG, json!({})).0, 403);
    assert_eq!(s.request("templates/organisation/x", json!({})).0, 403);
    assert_eq!(
        s.request("resolve", json!({"organisationId":"other","kind":"FORM"}))
            .0,
        403
    );
    assert_eq!(s.resolve(json!({"ownerUserId":"foreign"})).0, 403);
    assert!(s.calls.is_empty());
    assert_eq!(get(&mut s, Some(&USER), "/wrong", &json!({})).0, 404);
    for path in ["other", "templates/organisation/p/x/y"] {
        assert_eq!(s.request(path, json!({})).0, 404)
    }
}

#[test]
fn payload_issues() {
    let mut s = Store::default();
    for bad in [json!([]), json!(false), json!(42), Json::Null, json!({})] {
        let (code, b) = s.request(
            LIB,
            json!({"search":bad,"kind":"bad","status":"bad","scope":"bad"}),
        );
        assert_eq!(code, 400);
        assert_eq!(b["issues"].as_array().unwrap().len(), 4);
    }
    let (code, b) = s.request("resolve", json!({"mode":"bad","serviceId":" "}));
    assert_eq!(code, 400);
    assert_eq!(b["issues"][0]["path"], "organisationId");
    assert_eq!(b["message"], "Invalid template payload.");
    assert_eq!(s.request("templates/organisation/p/ ", json!({})).0, 400);
    assert!(s.calls.is_empty());
}

#[test]
fn library_intersection_and_aliases() {
    let mut rows = vec![];
    for kind in [
        "TASK_TEMPLATE",
        "CARE_PATHWAY",
        "FORM",
        "CONSENT",
        "INVOICE",
    ] {
        let mut v = row(kind, Library, json!({}));
        v["kind"] = json!(kind);
        rows.push(v);
    }
    let mut s = Store::new(rows);
    assert_eq!(s.request(LIB, json!({})).1.as_array().unwrap().len(), 2);
    assert_eq!(
        s.request(LIB, json!({"kind":"INVOICE"})).1[0]["id"],
        "INVOICE"
    );
    assert_eq!(s.request(LIB, json!({"kind":"TASK_TEMPLATE"})).1, json!([]));
    assert_eq!(s.run(Some(&TASK), LIB, json!({"kind":"FORM"})).1, json!([]));
    for k in ["TASK_ASSIGNMENT", "INPATIENT_SCHEDULE"] {
        assert_eq!(s.run(Some(&TASK), LIB, json!({"kind":k})).1[0]["kind"], k);
    }
    let both = Caller {
        tasks: true,
        ..USER
    };
    assert_eq!(
        s.run(Some(&both), LIB, json!({}))
            .1
            .as_array()
            .unwrap()
            .len(),
        4
    );
}

#[test]
fn list_filters_dates_and_metadata() {
    let mut a = row(
        "a",
        Organisation,
        json!({"appliesTo":{"serviceIds":[" A ","a",0," "],"defaultForKind":false,"specialityIds":["Z"]}}),
    );
    a["catalogLinks"] = json!([{"catalogItemId":"C"}]);
    let mut b = row("b", Organisation, json!({}));
    b["updatedAt"] = json!("2026-02-01T00:00:00.000Z");
    let mut s = Store::new(vec![a, b, row("u", Personal, Json::Null)]);
    let (_, v) = s.request(
        ORG,
        json!({"scope":"SERVICE","kind":"FORM","status":"PUBLISHED","search":" DeMo "}),
    );
    assert_eq!(v[0]["id"], "b");
    assert_eq!(v[1]["versions"][0]["version"], 2);
    assert_eq!(v[1]["catalogItemIds"], json!(["C"]));
    assert_eq!(
        v[1]["appliesTo"],
        json!({"serviceIds":["a"],"specialityIds":["z"],"defaultForKind":false})
    );
    for q in [
        json!({"scope":"INPATIENT"}),
        json!({"search":"absent"}),
        json!({"status":"ARCHIVED"}),
    ] {
        assert_eq!(s.request(ORG, q).1, json!([]))
    }
    s.rows[2].as_object_mut().unwrap().remove("catalogLinks");
    assert_eq!(
        s.request(ME, json!({"search":"U"})).1[0]["catalogItemIds"],
        json!([])
    );
    assert_eq!(s.request(ONE, json!({})).1["id"], "a");
}

#[test]
fn distrust_rows_and_fail_closed() {
    let mut s = Store::default();
    assert_eq!(s.request(ONE, json!({})).0, 404);
    s.rows.push(row("b", Personal, Json::Null));
    assert_eq!(s.request(ONE, json!({})).0, 403);
    s.rows[0]["ownerUserId"] = json!("other");
    assert_eq!(s.request(ME, json!({})).0, 403);
    s.rows[0] = row("a", Organisation, Json::Null);
    s.rows[0]["organisationId"] = json!("other");
    assert_eq!(s.request(ONE, json!({})).0, 403);
    s.rows[0] = row("a", Organisation, Json::Null);
    for fault in ["bucket", "overflow", "offline"] {
        s.fault = fault;
        assert_eq!(
            s.request(LIB, json!({})).0,
            if fault == "bucket" { 403 } else { 500 }
        );
    }
    s.fault = "";
    s.rows[0]["versions"][0]["templateId"] = json!("other");
    assert_eq!(s.request(ONE, json!({})).0, 500);
    s.rows[0]["versions"] = Json::Array(vec![version("a", 1); LIMIT + 1]);
    assert_eq!(s.request(ONE, json!({})).0, 500);
    s.rows[0]["versions"] = json!([]);
    s.rows[0]["catalogLinks"] = Json::Array(vec![json!({"catalogItemId":"x"}); LIMIT + 1]);
    assert_eq!(s.request(ONE, json!({})).0, 500);
}
#[test]
fn ranking_and_versions() {
    let broad = row(
        "broad",
        Personal,
        json!({"defaultForKind":true,"species":["dog"]}),
    );
    let mut specific = row(
        "specific",
        Personal,
        json!({"species":["dog"],"packageIds":["pkg"]}),
    );
    specific["catalogLinks"] = json!([{"catalogItemId":" S "}]);
    let mut tie = specific.clone();
    tie["id"] = json!("tie");
    tie["versions"] = json!([]);
    let mut s = Store::new(vec![broad, specific, tie]);
    let q = json!({"kind":"CONSENT","species":" DoG ","serviceId":"s","packageId":"PKG"});
    let (code, b) = s.resolve(q.clone());
    assert_eq!(code, 200);
    assert_eq!(b["templateId"], "specific");
    assert_eq!(b["schemaSnapshot"], json!({"sections":[]}));
    assert_eq!(b["kind"], "CONSENT");
    assert_eq!(s.calls, ["Personal", "version:specific:1"]);
    s.rows[2]["updatedAt"] = json!("2026-03-01T00:00:00.000Z");
    assert_eq!(s.resolve(q.clone()).1["templateId"], "tie");
    s.rows[2]["updatedAt"] = json!("2026-01-01T00:00:00.000Z");
    s.rows[2]["rules"]["defaultForKind"] = json!(true);
    s.rows[2]["publishedVersion"] = Json::Null;
    s.fault = "snapshot";
    let (_, v) = s.resolve(q.clone());
    assert_eq!(v["templateVersionId"], "tie-2");
    assert_eq!(v["schemaSnapshot"]["sections"][0], 1);
    for fault in ["missing", "wrong", "number"] {
        s.fault = fault;
        assert_eq!(
            s.resolve(q.clone()).0,
            if fault == "missing" { 404 } else { 500 }
        );
        assert_eq!(s.calls.len(), 2);
    }
}

#[test]
fn bucket_order_and_inactive() {
    let d = json!({"defaultForKind":true});
    let mut s = Store::new(vec![
        row("u", Personal, d.clone()),
        row("o", Organisation, json!({"serviceIds":["S"]})),
        row("l", Library, d.clone()),
    ]);
    let q = json!({"packageId":"s"});
    assert_eq!(s.resolve(q.clone()).1["templateId"], "o");
    assert_eq!(s.calls, ["Personal", "Organisation", "version:o:1"]);
    s.rows[1]["rules"] = d;
    assert_eq!(s.resolve(q.clone()).1["templateId"], "u");
    assert_eq!(
        s.calls,
        ["Personal", "Organisation", "Personal", "version:u:1"]
    );
    s.rows[0]["status"] = json!("ARCHIVED");
    assert_eq!(s.resolve(q.clone()).1["templateId"], "o");
    s.rows[1]["kind"] = json!("SOAP_NOTE");
    assert_eq!(s.resolve(q.clone()).1["templateId"], "l");
    assert_eq!(
        s.calls,
        [
            "Personal",
            "Organisation",
            "Personal",
            "Library",
            "version:l:1"
        ]
    );
    s.rows[2]["rules"]["packageIds"] = json!(["s"]);
    assert_eq!(
        s.resolve(q.clone()).1["reason"],
        "Matched YC library default template for kind (linked)."
    );
    s.rows[2]["status"] = json!("DRAFT");
    assert_eq!(s.resolve(q), (404, json!({"message":"Template not found"})));
}

#[test]
fn context_is_scoped() {
    let mut s = Store::new(vec![
        row("in", Organisation, json!({"encounterModes":["INPATIENT"]})),
        row(
            "out",
            Organisation,
            json!({"encounterModes":["OUTPATIENT"]}),
        ),
    ]);
    for (q, id) in [
        (json!({"appointmentId":"in"}), "in"),
        (json!({"encounterId":"admit"}), "in"),
        (json!({"appointmentId":"a","encounterId":"out"}), "out"),
        (json!({"appointmentId":"in","mode":"OUTPATIENT"}), "out"),
    ] {
        assert_eq!(s.resolve(q).1["templateId"], id);
    }
    assert_eq!(s.calls[0], "Personal");
    for e in ["bad-practice", "bad-id"] {
        assert_eq!(s.resolve(json!({"encounterId":e})).0, 403);
    }
    for q in [
        json!({"appointmentId":"other"}),
        json!({"appointmentId":"wrong"}),
        json!({"encounterId":"other"}),
        json!({"encounterId":"wrong"}),
    ] {
        assert_eq!(s.resolve(q).0, 403);
        assert!(!s.calls.contains(&"admission".into()));
    }
    for q in [json!({"encounterId":"none"}), json!({"appointmentId":"a"})] {
        assert_eq!(s.resolve(q).0, 404)
    }
}
#[test]
fn explicit_catalog_links_control_cross_axis_fallback() {
    let mut t = row("linked", Personal, json!({"serviceIds":["S"]}));
    t["kind"] = json!("TASK_TEMPLATE");
    t["catalogLinks"] = json!([{"catalogItemId":" X "}]);
    let mut s = Store::new(vec![t]);
    let by_package = json!({"kind":"TASK_ASSIGNMENT","packageId":"x"});
    let (_, response) = s.resolve(by_package);
    assert_eq!(response["templateId"], "linked");
    assert_eq!(response["kind"], "TASK_ASSIGNMENT");
    assert_eq!(response["appliesTo"], json!({"serviceIds":["s"]}));
    let legacy = json!({"kind":"TASK_ASSIGNMENT","packageId":"s"});
    assert_eq!(s.resolve(legacy.clone()).0, 404);
    s.rows[0].as_object_mut().unwrap().remove("catalogLinks");
    assert_eq!(s.resolve(legacy).1["templateId"], "linked");
    s.rows[0]["rules"] = Json::Null;
    s.rows[0]["catalogLinks"] = json!([{"catalogItemId":"X"}]);
    let (code, b) = s.resolve(json!({"kind":"TASK_ASSIGNMENT","serviceId":"X"}));
    assert_eq!(code, 200);
    assert_eq!(b["appliesTo"], json!({"serviceIds":["X"]}));
    assert!(s.request(ME, json!({})).1[0]["appliesTo"].is_null());
}
