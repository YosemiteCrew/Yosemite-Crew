use serde_json::{Value as Json, json};
use yc_backend::assignments::*;

const ORG: &str = "/v1/forms/organisations/p/assignments";
const APP: &str = "/v1/forms/organisations/p/appointments/a/assignments";
const PET: &str = "/v1/forms/organisations/p/companions/c/assignments";
const STAFF: Principal = Principal {
    user: "u",
    practice: "p",
};

struct Clock;
impl Time for Clock {
    fn now_ms(&self) -> i64 {
        7
    }
    fn iso(&self, ms: i64) -> Read<String> {
        if !(0..1000).contains(&ms) {
            return Err(Unavailable);
        }
        Ok(format!("1970-01-01T00:00:00.{ms:03}Z"))
    }
}
fn row(id: &str) -> Json {
    json!({
    "id":id,"organisationId":"p","templateId":"t","templateVersion":2,
    "appointmentId":"a","encounterId":null,"companionId":"c",
    "signerUserId":null,"signerName":null,"signerEmail":null,"signerRole":null,
    "sentAt":0,"viewedAt":null,"submittedAt":null,"signedAt":null,"expiredAt":null,"cancelledAt":null,
    "status":"SENT","signingRequired":true,"mobileVisible":false,"createdAt":1,"updatedAt":2,
    "createdBy":"u","updatedBy":null,
    "template":{"id":"t","practice":"p","name":"Example"},
    "companion":{"id":"c","practice":"p","name":"Display"},
    "appointment":{"id":"a","practice":"p","patient":{"id":" c ","name":" Label ","parent":{"id":"r","name":" Parent "}}}
    })
}
fn sub(id: &str, n: i64) -> Json {
    json!({"practice":"p","formId":"t","formVersion":2,"appointmentId":"a","patientId":"c",
 "parentId":"r","submittedAt":n,"signing":{"status":"SIGNED","documentId":id}})
}
fn string(v: &Json) -> Option<String> {
    v.as_str().map(String::from)
}
fn text(v: &Json) -> String {
    string(v).unwrap()
}
fn related(v: &Json) -> Related {
    Related {
        practice: text(&v["practice"]),
        id: text(&v["id"]),
        name: string(&v["name"]),
    }
}
fn assignment(v: &Json) -> Assignment {
    let a = &v["appointment"];
    let p = &a["patient"];
    let t = &v["template"];
    let c = &v["companion"];
    Assignment {
        id: text(&v["id"]),
        practice: text(&v["organisationId"]),
        version: v["templateVersion"].as_i64().unwrap() as i32,
        template_id: text(&v["templateId"]),
        appointment_id: string(&v["appointmentId"]),
        companion_id: string(&v["companionId"]),
        encounter_id: string(&v["encounterId"]),
        signer: Signer {
            user_id: string(&v["signerUserId"]),
            name: string(&v["signerName"]),
            email: string(&v["signerEmail"]),
            role: string(&v["signerRole"]),
        },
        mobile_visible: v["mobileVisible"] == true,
        signing_required: v["signingRequired"] == true,
        status: text(&v["status"]),
        events: Events {
            sent: v["sentAt"].as_i64(),
            viewed: v["viewedAt"].as_i64(),
            submitted: v["submittedAt"].as_i64(),
            signed: v["signedAt"].as_i64(),
            expired: v["expiredAt"].as_i64(),
            cancelled: v["cancelledAt"].as_i64(),
        },
        created_by: string(&v["createdBy"]),
        updated_by: string(&v["updatedBy"]),
        created_at: v["createdAt"].as_i64().unwrap(),
        updated_at: v["updatedAt"].as_i64().unwrap(),
        template: t.is_object().then(|| {
            if t["practice"].is_null() {
                TemplateName::Library {
                    id: text(&t["id"]),
                    name: text(&t["name"]),
                }
            } else {
                TemplateName::Practice(related(t))
            }
        }),
        companion: c.is_object().then(|| related(c)),
        appointment: a.is_object().then(|| Appointment {
            practice: text(&a["practice"]),
            id: text(&a["id"]),
            patient: p.is_object().then(|| Patient {
                id: string(&p["id"]),
                name: string(&p["name"]),
                parent_id: string(&p["parent"]["id"]),
                parent_name: string(&p["parent"]["name"]),
            }),
        }),
    }
}
fn submission(v: &Json) -> Submission {
    let m = &v["signing"];
    Submission {
        practice: text(&v["practice"]),
        form_id: text(&v["formId"]),
        version: v["formVersion"].as_i64().unwrap() as i32,
        appointment_id: text(&v["appointmentId"]),
        patient_id: string(&v["patientId"]),
        parent_id: string(&v["parentId"]),
        submitted_at: v["submittedAt"].as_i64().unwrap(),
        signing: m.is_object().then(|| SigningMetadata {
            status: text(&m["status"]),
            document_id: string(&m["documentId"]),
        }),
    }
}
#[derive(Default)]
struct Store {
    rows: Vec<Json>,
    subs: Vec<Json>,
    fault: &'static str,
    calls: Vec<Json>,
}
impl Reader for Store {
    fn membership(&mut self, c: &Principal, at: i64) -> Read<Option<Membership>> {
        assert_eq!((c.practice, c.user, at), ("p", "u", 7));
        self.calls.push(json!("membership"));
        if self.fault == "authError" {
            return Err(Unavailable);
        }
        Ok((self.fault != "missing").then(|| Membership {
            user: if self.fault == "identity" { "x" } else { "u" }.into(),
            practice: if self.fault == "tenant" { "x" } else { "p" }.into(),
            active: self.fault != "inactive",
            forms_view_any: self.fault != "grant",
        }))
    }
    fn assignments(&mut self, s: &Scope, f: &Filter) -> Read<Vec<Assignment>> {
        assert_eq!((s.practice, s.user), ("p", "u"));
        self.calls.push(json!([
            "assignments",
            s.practice,
            f.appointment,
            f.companion,
            f.parent,
            f.statuses,
            if f.organisation_list {
                Some(f.take)
            } else {
                None
            }
        ]));
        if self.fault == "rows" {
            return Err(Unavailable);
        }
        // Deliberately ignore filters so the implementation must recheck them.
        Ok(self.rows.iter().map(assignment).collect())
    }
    fn submissions(
        &mut self,
        s: &Scope,
        forms: &[&str],
        apps: &[&str],
        limit: usize,
    ) -> Read<Vec<Submission>> {
        assert_eq!((s.practice, s.user, limit), ("p", "u", 1024));
        self.calls.push(json!(["submissions", forms, apps]));
        if self.fault == "subs" {
            return Err(Unavailable);
        }
        Ok(self.subs.iter().map(submission).collect())
    }
}
impl Store {
    fn new() -> Self {
        Self {
            rows: vec![row("one")],
            ..Self::default()
        }
    }
    fn run(&mut self, caller: Option<&Principal>, path: &str, q: Json) -> Response {
        self.calls.clear();
        get(self, &Clock, caller, path, &q)
    }
    fn request(&mut self, path: &str, q: Json) -> Response {
        self.run(Some(&STAFF), path, q)
    }
}

#[test]
fn live_grant_and_route_precedence() {
    let mut s = Store::default();
    assert_eq!(GET_PATHS[1], GET_PATHS[3]);
    for c in [
        None,
        Some(&Principal { user: " ", ..STAFF }),
        Some(&Principal {
            practice: "",
            ..STAFF
        }),
    ] {
        assert_eq!(s.run(c, ORG, json!({})).0, 401);
    }
    for path in [
        "/v1/forms/organisations/x/assignments",
        "/v1/forms/organisations/p/assignments/x",
        "/v1/forms/organisations//assignments",
        "/v1/forms",
    ] {
        assert!(matches!(s.request(path, json!({})).0, 403 | 404));
        assert!(s.calls.is_empty());
    }
    for f in [
        "missing",
        "identity",
        "tenant",
        "inactive",
        "grant",
        "authError",
    ] {
        s.fault = f;
        assert_eq!(
            s.request(ORG, json!({"userId":"u","forms_view_any":true}))
                .0,
            if f == "authError" { 500 } else { 403 }
        );
        assert_eq!(s.calls, [json!("membership")]);
    }
    s.fault = "";
    assert_eq!(s.request(&format!("{ORG}/"), json!({})), (200, json!([])));
    assert_eq!(s.calls.len(), 2);
}

#[test]
fn detail_order_identity_and_dates() {
    let mut s = Store::new();
    s.rows[0]["signerRole"] = json!("role");
    s.rows[0]["viewedAt"] = json!(11);
    s.rows.push(row("newer"));
    s.rows[1]["createdAt"] = json!(2);
    s.rows[1]["status"] = json!("unknown");
    s.rows.push(row("latest"));
    s.rows[2]["updatedAt"] = json!(3);
    s.rows[2]["status"] = json!("sIgNeD");
    for path in [APP, PET] {
        let (code, b) = s.request(path, json!({"status":"invalid"}));
        assert_eq!(code, 200);
        assert_eq!(s.calls.len(), 2);
        assert_eq!(b[0]["assignmentId"], "latest");
        assert_eq!(b[0]["status"], "signed");
        assert_eq!(b[1]["status"], "draft");
        assert!(b[1]["signerIdentity"].is_null());
        assert_eq!(b[2]["signerIdentity"]["role"], "role");
        assert_eq!(b[2]["viewedAt"], "1970-01-01T00:00:00.011Z");
        assert_eq!(b[2]["sentAt"], "1970-01-01T00:00:00.000Z");
    }
    s.rows[0]["companionId"] = json!("other");
    s.rows[0]["companion"] = Json::Null;
    s.rows[1]["appointmentId"] = json!("other");
    s.rows[1]["appointment"] = Json::Null;
    assert_eq!(s.request(PET, json!({})).1.as_array().unwrap().len(), 2);
    assert_eq!(s.request(APP, json!({})).1.as_array().unwrap().len(), 2);
}

#[test]
fn query_validation_and_pushdown() {
    let mut s = Store::new();
    for v in [Json::Null, json!(false), json!([]), json!(5), json!({})] {
        let (code, b) = s.request(ORG, json!({"status":" ","parentId":"","companionId":v}));
        assert_eq!(code, 400);
        assert_eq!(b["issues"].as_array().unwrap().len(), 3);
        assert_eq!(b["message"], "Invalid form assignment request.");
        assert_eq!(s.calls.len(), 1);
    }
    assert_eq!(
        s.request(ORG, json!({"status":"sent,bad"})),
        (400, json!({"message":"Invalid assignment status"}))
    );
    let (_, b) = s.request(
        ORG,
        json!({"status":" sent,Viewed, SENT , ,","parentId":"r","companionId":"c"}),
    );
    assert_eq!(b[0]["status"], "SENT");
    assert_eq!(
        s.calls[1],
        json!(["assignments", "p", null, "c", "r", ["SENT", "VIEWED"], 500])
    );
    for q in [
        json!({"parentId":" r "}),
        json!({"companionId":"x"}),
        json!({"status":"draft,expired,cancelled,signed,submitted"}),
    ] {
        assert_eq!(s.request(ORG, q), (200, json!([])));
        assert_eq!(s.calls.len(), 2);
    }
    assert_eq!(
        s.request(ORG, json!({"status":", ,"})).1[0]["parentName"],
        "Parent"
    );
}

#[test]
fn newest_signed_metadata_and_relation_fallback() {
    let mut s = Store::new();
    s.rows[0]["companionId"] = Json::Null;
    s.rows[0]["companion"] = Json::Null;
    s.rows[0]["template"]["practice"] = Json::Null;
    s.subs = vec![
        sub("old", 1),
        sub("chosen", 4),
        sub("later", 7),
        sub("empty", 8),
        sub("none", 9),
    ];
    s.subs[2]["signing"]["status"] = json!("PENDING");
    s.subs[3]["signing"]["documentId"] = Json::Null;
    s.subs[4]["signing"] = Json::Null;
    for key in ["formVersion", "parentId", "patientId"] {
        let mut m = sub("mismatch", 10);
        m[key] = if key == "formVersion" {
            json!(3)
        } else {
            json!("x")
        };
        s.subs.push(m);
    }
    let (code, b) = s.request(ORG, json!({}));
    assert_eq!(code, 200);
    assert_eq!(
        b[0]["signedDocument"],
        json!({"documentId":"chosen","pdfUrl":null})
    );
    assert_eq!(b[0]["companionName"], "Label");
    assert_eq!(b[0]["companionId"], "c");
    assert_eq!(b[0]["templateTitle"], "Example");
    assert_eq!(s.calls[2], json!(["submissions", ["t"], ["a"]]));
    s.rows[0]["appointment"] = Json::Null;
    s.rows[0]["appointmentId"] = Json::Null;
    s.rows[0]["template"] = Json::Null;
    s.rows[0]["status"] = json!("other");
    let (_, b) = s.request(ORG, json!({}));
    assert_eq!(s.calls.len(), 2);
    assert_eq!(b[0]["status"], "DRAFT");
    assert_eq!(b[0]["templateName"], "");
    assert!(b[0]["signedDocument"].is_null());
}

#[test]
fn organisation_cap_after_filtering() {
    let rows = (0..502)
        .map(|i| {
            let mut v = row(&i.to_string());
            v["updatedAt"] = json!(i);
            v
        })
        .collect();
    let mut s = Store {
        rows,
        ..Store::default()
    };
    s.rows[501]["status"] = json!("CANCELLED");
    let (_, b) = s.request(ORG, json!({"status":"sent","page":2,"limit":1}));
    assert_eq!(b.as_array().unwrap().len(), 500);
    assert_eq!(b[0]["id"], "500");
    assert_eq!(b[499]["id"], "1");
    assert_eq!(s.calls.len(), 3);
    assert_eq!(s.calls[2], json!(["submissions", ["t"], ["a"]]));
}

#[test]
fn reject_foreign_results() {
    for key in ["template", "appointment", "companion"] {
        for field in ["id", "practice"] {
            let mut s = Store::new();
            s.rows[0][key][field] = json!("x");
            assert_eq!(s.request(ORG, json!({})).0, 403);
            assert_eq!(s.calls.len(), 2);
        }
    }
    let mut s = Store::new();
    s.rows[0]["organisationId"] = json!("x");
    assert_eq!(s.request(APP, json!({})).0, 403);
    for key in ["practice", "formId", "appointmentId"] {
        let mut s = Store::new();
        s.subs.push(sub("opaque", 3));
        s.subs[0][key] = json!("x");
        assert_eq!(s.request(ORG, json!({})).0, 403);
    }
}

#[test]
fn storage_failures_are_atomic() {
    let expected = (500, json!({"message":"Internal Server Error"}));
    let mut s = Store::new();
    for fault in ["rows", "subs"] {
        s.fault = fault;
        assert_eq!(s.request(ORG, json!({})), expected);
    }
    s.fault = "";
    s.rows[0]["sentAt"] = json!(-1);
    assert_eq!(s.request(APP, json!({})), expected);
    s.rows = vec![row("a"); 1025];
    assert_eq!(s.request(PET, json!({})), expected);
    s.rows.truncate(1);
    s.subs = vec![sub("opaque", 1); 1025];
    assert_eq!(s.request(ORG, json!({})), expected);
}
