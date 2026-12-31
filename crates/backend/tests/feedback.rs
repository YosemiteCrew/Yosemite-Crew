use serde_json::{Value, json};
use yc_backend::feedback::*;

const LOOK: &str = "/practitioner-feedback";
const BATCH: &str = "/practitioner-feedback/batch";
const PUT: &str = "/appointment/a/practitioner-feedback";
const RATE: &str = "/org";
const STATUS: &str = "/org/is-rated";
fn visit(id: &str) -> Value {
    json!({"id":id,"organisationId":"org","patientId":"patient","parentId":"p","revision":"v1","status":"COMPLETED","lead":{"id":" lead ","name":"  Dr α  "}})
}
fn prior(id: &str) -> Value {
    json!({"id":"saved","appointmentId":id,"organizationId":null,"userId":"p","practitionerId":"former","practitionerName":"Previous","rating":3,"review":"Earlier","revision":"r1"})
}
fn msg(text: &str) -> Value {
    json!({"message":text})
}
struct Memory {
    data: Value,
    calls: Vec<Value>,
    fail: &'static str,
    wire: String,
}
impl Memory {
    fn new() -> Self {
        Self {
            data: json!({"user":"  u  ","parent":"p","appointments":[visit("a")],"feedback":[],"practice":null,"average":4.26,"count":5}),
            calls: vec![],
            fail: "",
            wire: String::new(),
        }
    }
    fn event(&mut self, step: &str, args: Value) -> Outcome<()> {
        self.calls.push(json!([step, args]));
        if self.fail == step {
            Err(Unavailable)
        } else {
            Ok(())
        }
    }
    fn run(&mut self, method: &str, path: &str, body: Value, status: u16) -> Value {
        self.calls.clear();
        let url = format!("/v1/organisation-rating{path}");
        let response = handle(self, method, &url, &body);
        self.wire = serde_json::to_string(&response.body).unwrap();
        assert_eq!(response.status, status, "{}", self.wire);
        serde_json::from_str(&self.wire).unwrap()
    }
    fn steps(&self) -> Vec<&str> {
        self.calls.iter().map(|v| v[0].as_str().unwrap()).collect()
    }
    fn read(&mut self, id: &str, status: u16) -> Value {
        self.run("POST", LOOK, json!({"appointmentId":id}), status)
    }
    fn put(&mut self, body: Value, status: u16) -> Value {
        self.run("PUT", PUT, body, status)
    }
    fn parent_scope(&self, p: &Parent) {
        assert_eq!(p.provider_user_id, "u");
        assert_eq!(p.id, self.data["parent"]);
        assert_eq!(p.revision, "p1");
    }
    fn key(&self, t: &Target<'_>) -> Value {
        self.parent_scope(t.parent);
        assert_eq!(t.appointment.parent_id, t.parent.id);
        json!({"appointmentId":t.appointment.id,"userId":t.parent.id})
    }
    fn practice_key(&self, k: Practice<'_>) -> Value {
        self.parent_scope(k.parent);
        json!({"organizationId":k.organisation_id,"userId":k.parent.id})
    }
    fn row(&self, t: &Target<'_>) -> Option<Value> {
        self.data["feedback"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["appointmentId"] == t.appointment.id)
            .cloned()
    }
}
impl Host for Memory {
    fn verified_user(&mut self) -> Outcome<Option<String>> {
        self.event("verify", Value::Null)?;
        Ok(self.data["user"].as_str().map(String::from))
    }
    fn parent(&mut self, id: &str) -> Outcome<Option<Parent>> {
        self.event("parent", json!(id))?;
        Ok(self.data["parent"].as_str().map(|p| Parent {
            provider_user_id: if self.fail == "misbound" { "other" } else { id }.into(),
            id: p.into(),
            revision: "p1".into(),
        }))
    }
    fn appointment(&mut self, p: &Parent, id: &str) -> Outcome<Option<Appointment>> {
        self.parent_scope(p);
        self.event("appointment", json!([id,{"parentId":p.id}]))?;
        Ok(self.data["appointments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == id)
            .map(|v| serde_json::from_value(v.clone()).unwrap()))
    }
    fn appointments(&mut self, p: &Parent) -> Outcome<Vec<Appointment>> {
        self.parent_scope(p);
        self.event("appointments", json!(p.id))?;
        Ok(serde_json::from_value(self.data["appointments"].clone()).unwrap())
    }
    fn feedback(&mut self, t: &Target<'_>) -> Outcome<Option<Saved>> {
        self.event("feedback", self.key(t))?;
        Ok(self.row(t).map(|v| serde_json::from_value(v).unwrap()))
    }
    fn feedback_batch(&mut self, p: &Parent, items: &[&Appointment]) -> Outcome<Vec<Saved>> {
        self.parent_scope(p);
        let ids: Vec<_> = items.iter().map(|a| &a.id).collect();
        self.event("many", json!({"userId":p.id,"appointmentId":{"in":ids}}))?;
        Ok(serde_json::from_value(self.data["feedback"].clone()).unwrap())
    }
    fn existing(&mut self, t: &Target<'_>) -> Outcome<Option<Existing>> {
        self.event("existing", self.key(t))?;
        Ok(self.row(t).map(|v| Existing {
            appointment_id: t.appointment.id.clone(),
            user_id: v["userId"].as_str().unwrap().into(),
            id: v["id"].as_str().unwrap().into(),
            revision: v["revision"].as_str().unwrap().into(),
        }))
    }
    fn save(&mut self, t: &Target<'_>, data: FeedbackWrite<'_>) -> Outcome<Option<String>> {
        let key = self.key(t);
        let mut patch = json!({"rating":data.rating,"review":data.review});
        let current = self.row(t);
        let mut next = match data.operation {
            Write::Create {
                practitioner_id,
                practitioner_name,
            } => {
                assert!(current.is_none());
                patch["organizationId"] = Value::Null;
                patch["appointmentId"] = key["appointmentId"].clone();
                patch["userId"] = key["userId"].clone();
                patch["practitionerId"] = json!(practitioner_id);
                patch["practitionerName"] = json!(practitioner_name);
                json!({"id":"saved"})
            }
            Write::Update(old) => {
                let row = current.unwrap();
                assert_eq!(row["revision"], old.revision);
                assert_eq!(old.id, row["id"]);
                row
            }
        };
        self.event("save", json!([key, patch]))?;
        if self.fail == "visit_race" {
            self.data["appointments"][0]["revision"] = json!("v2");
        }
        if self.fail == "feedback_race" {
            self.data["feedback"][0]["revision"] = json!("r2");
        }
        let a = &self.data["appointments"][0];
        if a["id"] != t.appointment.id
            || a["parentId"] != t.parent.id
            || a["status"] != "COMPLETED"
            || a["revision"] != t.appointment.revision
            || self
                .row(t)
                .is_some_and(|v| v["revision"] != next["revision"])
        {
            return Ok(None);
        }
        next.as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        next["revision"] = json!("next");
        self.data["feedback"] = json!([next]);
        Ok(Some(
            if self.fail == "wrong_id" {
                "wrong"
            } else {
                "saved"
            }
            .into(),
        ))
    }
    fn audit_safely(&mut self, a: Audit<'_>) -> Outcome<()> {
        self.event("audit", json!(a))
    }
    fn rate(
        &mut self,
        k: Practice<'_>,
        rating: &serde_json::Number,
        review: Option<&str>,
    ) -> Outcome<()> {
        let key = self.practice_key(k);
        let mut patch = json!({"rating":rating});
        if let Some(s) = review {
            patch["review"] = json!(s);
        }
        self.event("rate", json!([key, patch]))?;
        let mut row = key;
        row["rating"] = json!(rating);
        row["review"] = review.map_or_else(|| self.data["practice"]["review"].clone(), Value::from);
        self.data["practice"] = row;
        Ok(())
    }
    fn practice_rating(&mut self, k: Practice<'_>) -> Outcome<Option<PracticeRating>> {
        self.event("status", self.practice_key(k))?;
        Ok(serde_json::from_value(self.data["practice"].clone()).unwrap())
    }
    fn aggregate(&mut self, k: Practice<'_>) -> Outcome<Aggregate> {
        self.event("aggregate", json!(k.organisation_id))?;
        Ok(Aggregate {
            organisation_id: if self.fail == "foreign_aggregate" {
                "other"
            } else {
                k.organisation_id
            }
            .into(),
            average: self.data["average"].as_f64(),
            count: self.data["count"].as_u64(),
            revision: "stats".into(),
        })
    }
    fn publish_statistics(
        &mut self,
        k: Practice<'_>,
        version: &str,
        data: Statistics,
    ) -> Outcome<()> {
        assert_eq!(version, "stats");
        self.event(
            "publish",
            json!([{"OR":[{"id":k.organisation_id},{"fhirId":k.organisation_id}]},data]),
        )
    }
}

#[test]
fn route_and_session_precedence() {
    let mut m = Memory::new();
    for (method, path) in [
        ("GET", LOOK),
        ("POST", PUT),
        ("PUT", RATE),
        ("GET", "/org/is-rated/no"),
    ] {
        m.run(method, path, json!({}), 404);
        assert!(m.calls.is_empty());
    }
    for (method, path) in [
        ("POST", LOOK),
        ("POST", BATCH),
        ("PUT", PUT),
        ("GET", STATUS),
        ("POST", RATE),
    ] {
        m.data["user"] = json!("  ");
        assert_eq!(
            m.run(method, path, json!({"userId":"spoof"}), 401),
            msg("Authentication required.")
        );
        assert_eq!(m.steps(), ["verify"]);
        m.data["user"] = json!(" u ");
        m.data["parent"] = Value::Null;
        let response = m.run(method, path, json!({}), 400);
        assert_eq!(
            response,
            msg(if path == RATE {
                "Rating is required."
            } else {
                "Parent not found for user."
            })
        );
        assert_eq!(
            m.calls,
            json!([["verify", null], ["parent", "u"]])
                .as_array()
                .unwrap()
                .clone()
        );
    }
    let mut m = Memory::new();
    m.fail = "misbound";
    m.read("a", 400);
    assert_eq!(m.steps(), ["verify", "parent"]);
    m.fail = "";
    m.data["parent"] = json!(" ");
    assert_eq!(m.run("POST", BATCH, json!({}), 400), msg("Invalid parent"));
    assert_eq!(m.read("a", 400), msg("Invalid appointment"));
    m.run("GET", STATUS, json!({}), 500);
}

#[test]
fn strict_requests_and_service_limits() {
    let mut m = Memory::new();
    for b in [
        json!({}),
        json!({"rating":0}),
        json!({"rating":6}),
        json!({"rating":1.5}),
        json!({"rating":"4"}),
        json!({"rating":4,"review":null}),
        json!({"rating":5,"practitionerId":"spoof"}),
        json!({"rating":3,"review":"a".repeat(1001)}),
    ] {
        assert_eq!(m.put(b, 400), msg("Invalid feedback."));
        assert_eq!(m.steps(), ["verify", "parent"]);
    }
    for (route, b) in [
        (BATCH, json!({"appointmentId":"a"})),
        (BATCH, json!([])),
        (LOOK, json!({"appointmentId":""})),
        (LOOK, json!({"appointmentId":"a","parentId":"spoof"})),
        (LOOK, Value::Null),
    ] {
        assert_eq!(
            m.run("POST", route, b, 400),
            msg("Invalid feedback request.")
        );
        assert_eq!(m.steps(), ["verify", "parent"]);
    }
    assert_eq!(m.read(" ", 400), msg("Invalid appointment"));
    assert_eq!(
        m.put(json!({"rating":1,"review":"🐈".repeat(501)}), 400),
        msg("Review must be 1000 characters or fewer.")
    );
    assert_eq!(m.steps(), ["verify", "parent"]);
    m.put(json!({"rating":1.0,"review":"🐈".repeat(500)}), 200);
    assert_eq!(m.data["feedback"][0]["review"], "🐈".repeat(500));
}

#[test]
fn owned_completed_lead() {
    let mut m = Memory::new();
    assert_eq!(m.read("absent", 404), msg("Appointment not found"));
    m.data["appointments"][0]["status"] = json!("UPCOMING");
    m.data["appointments"][0]["lead"] = Value::Null;
    assert_eq!(
        m.put(json!({"rating":5}), 409),
        msg("Feedback is available after a completed appointment.")
    );
    m.data["appointments"][0]["status"] = json!("COMPLETED");
    for lead in [
        Value::Null,
        json!({"id":" ","name":"Dr"}),
        json!({"id":"lead","name":" "}),
    ] {
        m.data["appointments"][0]["lead"] = lead;
        assert_eq!(
            m.read("a", 409),
            msg("This appointment has no veterinarian to review.")
        );
        assert_eq!(m.steps(), ["verify", "parent", "appointment"]);
    }
    m.data["appointments"][0] = visit("a");
    m.data["appointments"][0]["parentId"] = json!("foreign");
    m.put(json!({"rating":3}), 404);
    assert_eq!(m.steps(), ["verify", "parent", "appointment"]);
    assert_eq!(
        m.run("POST", BATCH, json!({}), 200),
        json!({"feedbackByAppointment":{}})
    );
    assert_eq!(m.steps(), ["verify", "parent", "appointments"]);
}

#[test]
fn attribution_and_private_audit() {
    let mut m = Memory::new();
    assert_eq!(
        m.read("a", 200),
        json!({"feedback":{"isRated":false,"rating":null,"review":null,"practitionerName":"Dr α"}})
    );
    assert_eq!(
        m.put(json!({"rating":5,"review":"  text ﻿"}), 200),
        msg("Feedback saved.")
    );
    assert_eq!(
        m.steps(),
        [
            "verify",
            "parent",
            "appointment",
            "existing",
            "save",
            "audit"
        ]
    );
    assert_eq!(
        m.calls[4][1][1],
        json!({"organizationId":null,"appointmentId":"a","userId":"p","practitionerId":"lead","practitionerName":"Dr α","rating":5,"review":"text"})
    );
    let mut audit = json!({"organisationId":"org","patientId":"patient","eventType":"PRACTITIONER_FEEDBACK_SUBMITTED","actorType":"PARENT","actorId":"p","entityType":"APPOINTMENT","entityId":"a","metadata":{"feedbackId":"saved"}});
    assert_eq!(m.calls[5][1], audit);
    m.data["appointments"][0]["lead"] = json!({"name":"New","id":"other"});
    m.put(json!({"rating":2}), 200);
    assert_eq!(m.calls[4][1][1], json!({"rating":2,"review":null}));
    audit["eventType"] = json!("PRACTITIONER_FEEDBACK_UPDATED");
    assert_eq!(m.calls[5][1], audit);
    assert_eq!(
        m.read("a", 200),
        json!({"feedback":{"isRated":true,"rating":2,"review":null,"practitionerName":"Dr α"}})
    );
    m.put(json!({"rating":3,"review":"  "}), 200);
    assert_eq!(m.data["feedback"][0]["review"], Value::Null);
}

#[test]
fn batch_order_and_snapshot() {
    let mut m = Memory::new();
    m.data["appointments"] = json!([]);
    assert_eq!(
        m.run("POST", BATCH, json!({}), 200),
        json!({"feedbackByAppointment":{}})
    );
    assert_eq!(m.steps(), ["verify", "parent", "appointments"]);
    let mut future = visit("skip");
    future["status"] = json!("PENDING");
    let mut missing = visit("bad");
    missing["lead"] = Value::Null;
    let mut last = visit("z");
    last["lead"]["name"] = json!("Last");
    m.data["appointments"] = json!([
        visit("z"),
        future,
        visit("a"),
        visit("12"),
        visit("2"),
        visit(""),
        missing,
        last
    ]);
    let mut saved = prior("a");
    saved["rating"] = json!(4);
    let mut fallback = prior("z");
    fallback["practitionerName"] = Value::Null;
    m.data["feedback"] = json!([prior("a"), saved, fallback, prior("skip")]);
    let b = m.run("POST", BATCH, json!({}), 200);
    assert_eq!(m.steps(), ["verify", "parent", "appointments", "many"]);
    assert_eq!(
        m.calls[3][1],
        json!({"userId":"p","appointmentId":{"in":["z","a","12","2","z"]}})
    );
    let entries = &b["feedbackByAppointment"];
    assert_eq!(entries["z"]["practitionerName"], "Last");
    assert_eq!(entries["a"]["rating"], 4);
    assert_eq!(entries["a"]["practitionerName"], "Previous");
    assert_eq!(entries["12"]["isRated"], false);
    assert_eq!(entries.as_object().unwrap().len(), 4);
    let positions = ["\"2\":", "\"12\":", "\"z\":", "\"a\":"].map(|s| m.wire.find(s).unwrap());
    assert!(positions.windows(2).all(|p| p[0] < p[1]));
}

#[test]
fn practice_upsert_and_status() {
    let mut m = Memory::new();
    assert_eq!(
        m.run("GET", STATUS, json!({}), 200),
        json!({"hasRated":{"isRated":false,"rating":null,"review":null}})
    );
    assert_eq!(
        m.run(
            "POST",
            RATE,
            json!({"rating":5,"review":"  exact  ","parentId":"spoof"}),
            200
        ),
        msg("Rating submitted successfully.")
    );
    assert_eq!(
        m.steps(),
        ["verify", "parent", "rate", "aggregate", "publish"]
    );
    assert_eq!(
        m.calls[2][1],
        json!([{"organizationId":"org","userId":"p"},{"rating":5,"review":"  exact  "}])
    );
    assert_eq!(
        m.calls[4][1],
        json!([{"OR":[{"id":"org"},{"fhirId":"org"}]},{"averageRating":4.3,"ratingCount":5}])
    );
    for b in [json!({"rating":3}), json!({"rating":3,"review":null})] {
        m.run("POST", RATE, b, 200);
        assert_eq!(m.calls[2][1][1], json!({"rating":3}));
        assert_eq!(
            m.run("GET", STATUS, json!({}), 200),
            json!({"hasRated":{"isRated":true,"rating":3,"review":"  exact  "}})
        );
    }
    m.run("POST", RATE, json!({"rating":7,"review":""}), 200);
    assert_eq!(m.data["practice"]["review"], "");
    for v in [Value::Null, json!(0), json!(""), json!(false)] {
        assert_eq!(
            m.run("POST", RATE, json!({"rating":v}), 400),
            msg("Rating is required.")
        );
    }
    for b in [
        Value::Null,
        json!({"rating":"bad"}),
        json!({"rating":2,"review":[]}),
    ] {
        assert_eq!(m.run("POST", RATE, b, 500), msg("Unable to rate."));
    }
    m.run("GET", "/ /is-rated", json!({}), 500);
}

#[test]
fn aggregate_precision() {
    let mut m = Memory::new();
    for (avg, count, n) in [
        (json!(4.25), json!(2), 4.3),
        (json!(2.55), json!(2), 2.5),
        (json!(-1.25), json!(1), -1.3),
        (Value::Null, Value::Null, 0.0),
        (json!(3), json!(0), 0.0),
    ] {
        m.data["average"] = avg;
        m.data["count"] = count;
        m.run("POST", RATE, json!({"rating":1}), 200);
        assert_eq!(m.calls[4][1][1]["averageRating"], n);
    }
}

#[test]
fn scope_races_and_failures() {
    for (method, path, steps, error) in [
        (
            "POST",
            LOOK,
            &["parent", "appointment", "feedback"][..],
            "Unable to load feedback.",
        ),
        (
            "POST",
            BATCH,
            &["appointments", "many"][..],
            "Unable to load feedback.",
        ),
        (
            "PUT",
            PUT,
            &["verify", "existing", "save", "audit"][..],
            "Unable to save feedback.",
        ),
        (
            "POST",
            RATE,
            &["rate", "aggregate", "publish"][..],
            "Unable to rate.",
        ),
        (
            "GET",
            STATUS,
            &["status"][..],
            "Unable to check rating status.",
        ),
    ] {
        for step in steps {
            let mut m = Memory::new();
            m.fail = step;
            let b = match path {
                LOOK => json!({"appointmentId":"a"}),
                PUT | RATE => json!({"rating":4,"review":"private"}),
                _ => json!({}),
            };
            assert_eq!(m.run(method, path, b, 500), msg(error));
            assert_eq!(m.steps().last(), Some(step));
        }
    }
    let mut m = Memory::new();
    m.fail = "foreign_aggregate";
    m.run("POST", RATE, json!({"rating":4}), 500);
    assert_eq!(m.steps().last(), Some(&"aggregate"));
    m.fail = "no_version";
    m.data["appointments"][0]["revision"] = json!("");
    m.put(json!({"rating":3}), 500);
    assert_eq!(m.steps().last(), Some(&"appointment"));
    m.data["appointments"][0] = visit("a");
    m.data["feedback"] = json!([prior("a")]);
    m.data["feedback"][0]["revision"] = json!("");
    m.put(json!({"rating":3}), 500);
    assert_eq!(m.steps().last(), Some(&"existing"));
    for mode in ["visit_race", "feedback_race", "wrong_id"] {
        let mut m = Memory::new();
        m.fail = mode;
        m.data["feedback"] = json!([prior("a")]);
        m.put(
            json!({"rating":2}),
            if mode == "wrong_id" { 500 } else { 409 },
        );
        assert!(!m.steps().contains(&"audit"));
        if mode != "wrong_id" {
            assert_eq!(m.data["feedback"][0]["rating"], 3);
        }
    }
    let mut m = Memory::new();
    m.data["feedback"] = json!([prior("a")]);
    m.data["feedback"][0]["userId"] = json!("other");
    m.read("a", 500);
    m.put(json!({"rating":5}), 500);
    assert!(!m.steps().contains(&"save"));
    assert_eq!(
        m.run("POST", BATCH, json!({}), 200)["feedbackByAppointment"]["a"]["isRated"],
        false
    );
    m.data["practice"] =
        json!({"organizationId":"org","userId":"other","rating":4,"review":"hidden"});
    m.run("GET", STATUS, json!({}), 500);
}
