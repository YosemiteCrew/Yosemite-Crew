use serde_json::{Value as V, json};
use std::cell::{Cell, RefCell};
use yc_mobile::forms::*;
use yc_shared::{companion::Date, questionnaire::Clock};
struct App {
    data: V,
    calls: RefCell<Vec<V>>,
    mode: Cell<&'static str>,
}
impl App {
    fn new(data: V) -> Self {
        Self {
            data,
            calls: RefCell::default(),
            mode: Cell::new(""),
        }
    }
}
impl Clock for App {
    fn now(&self) -> Date {
        Date::from_unix_ms(0).unwrap()
    }
    fn resolve_local(&self, s: &str) -> Option<Date> {
        format!("{s}+05:30").parse().ok()
    }
}
impl Host for App {
    fn access(&self, a: &Account) -> Access {
        if a.id != "account" || a.epoch != 1 {
            return Access::Replaced;
        }
        match self.mode.get() {
            "missing" => Access::Missing,
            "expired" => Access::Expired,
            "revoked" => Access::Revoked,
            "unavailable" => Access::Unavailable,
            _ => Access::Active,
        }
    }
    fn read(&self, r: Read<'_>) -> Result<V, &'static str> {
        self.calls.borrow_mut().push(match r {
            Read::Appointment { path, body, .. } => json!(["POST", path, body, true]),
            Read::Public { account, path } => json!(["GET", path, null, account.is_some()]),
        });
        if self.mode.get() == "replace" {
            self.mode.set("revoked")
        }
        if self.mode.get() == "fail" {
            Err("failed")
        } else {
            Ok(self.data.clone())
        }
    }
}
fn account() -> Account {
    Account {
        id: "account".into(),
        epoch: 1,
    }
}
fn query() -> Query {
    Query {
        appointment_id: "visit".into(),
        service_id: None,
        species: None,
    }
}
fn q(id: &str) -> V {
    json!({"resourceType":"Questionnaire","id":id})
}
fn fetch(f: &mut Forms, h: &App) -> Result<Vec<V>, &'static str> {
    let t = f.begin(h, query())?;
    f.fetch_appointment_forms(h, t)
}
#[test]
fn endpoints() {
    let h = App::new(q("f"));
    for a in [None, Some(&account())] {
        assert_eq!(fetch_form_by_id(&h, a, "a/b").unwrap()["_id"], "f")
    }
    for id in ["", "a?b", "../x", "%2e"] {
        assert!(fetch_form_by_id(&h, None, id).is_err())
    }
    let mut x = query();
    x.service_id = Some("s".into());
    x.species = Some("cat".into());
    fetch_forms_for_appointment(&h, &account(), &x).unwrap();
    assert_eq!(*h.calls.borrow(),json!([["GET","/fhir/v1/form/public/a/b",null,false],["GET","/fhir/v1/form/public/a/b",null,true],["POST","/fhir/v1/form/mobile/appointments/visit/forms",{"isPMS":false,"serviceId":"s","species":"cat"},true]]).as_array().unwrap().clone());
}
#[test]
fn assignment_rules() {
    let mut form = q("f");
    form["item"] = json!([{"type":"group","item":[{"type":"attachment"}]}]);
    let h = App::new(
        json!({"items":[{"questionnaire":form,"assignmentStatus":"SuBmItTeD","canSign":"true"},{"questionnaire":q("b"),"assignmentStatus":"SIGNED"},{"questionnaire":q("c")},{"questionnaire":form,"signingRequired":false,"canSign":true}]}),
    );
    let rows = fetch(&mut Forms::new(account()), &h).unwrap();
    assert_eq!(rows[0]["status"], "submitted");
    assert_eq!(rows[0]["signingRequired"], true);
    assert_eq!(rows[0]["canSign"], false);
    assert_eq!(rows[1]["status"], "signed");
    assert_eq!(rows[2]["status"], "not_started");
    assert_eq!(rows[3]["signingRequired"], false);
    assert_eq!(rows[3]["canSign"], true);
    assert!(
        map_appointment_form_item(&json!({"questionnaire":form,"assignmentStatus":3}), &h).is_err()
    );
}
#[test]
fn normalized_answers() {
    let mut r = json!({"resourceType":"QuestionnaireResponse","item":[{"linkId":"files","answer":[{"valueAttachment":{"url":"asset"}},{"valueAttachment":{}},{"valueAttachment":{"title":"X"}}]}]});
    let mut items = vec![json!({"questionnaire":q("a"),"questionnaireResponse":r})];
    r["extension"] = json!([{"url":"https://yosemitecrew.com/fhir/StructureDefinition/form-response-signing","extension":[{"url":"https://yosemitecrew.com/fhir/StructureDefinition/form-response-signing-status","valueString":"IN_PROGRESS"}]}]);
    for status in ["pending", "completed"] {
        items.push(json!({"questionnaire":q("b"),"questionnaireResponse":r,"status":status}))
    }
    r["extension"][0]["extension"] = json!([]);
    items.push(json!({"questionnaire":q("b"),"questionnaireResponse":r}));
    let h = App::new(json!({"items":items}));
    let rows = fetch(&mut Forms::new(account()), &h).unwrap();
    assert_eq!(
        rows[0]["submission"]["answers"]["files"],
        json!(["asset", "", "{\"title\":\"X\"}"])
    );
    assert_eq!(rows[0]["status"], "completed");
    assert_eq!(rows[1]["status"], "signing");
    assert_eq!(rows[2]["submission"]["signing"]["status"], "SIGNED");
    assert_eq!(rows[2]["status"], "signed");
    assert_eq!(rows[3]["status"], "submitted");
}
#[test]
fn cache_and_failure() {
    let mut h = App::new(
        json!({"items":[{"questionnaire":q("a")},{"questionnaire":q("b"),"questionnaireResponse":{}}]}),
    );
    let mut f = Forms::new(account());
    assert!(fetch(&mut f, &h).unwrap().is_empty());
    assert_eq!(f.state(&h).unwrap().cache.len(), 1);
    h.data = json!({"items":[{"questionnaire":q("b")}]});
    let t = f.begin(&h, query()).unwrap();
    assert!(f.state(&h).unwrap().loading("visit"));
    f.fetch_appointment_forms(&h, t).unwrap();
    h.mode.set("fail");
    assert!(fetch(&mut f, &h).unwrap().is_empty());
    let s = f.state(&h).unwrap();
    assert_eq!(s.cache.len(), 2);
    assert!(!s.form_submitting("a") && !s.signing_status("a"));
    assert!(!s.loading("visit"));
    assert_eq!(s.forms_for_appointment("visit").len(), 1);
    assert!(s.forms_for_appointment("other").is_empty());
    f.reset();
    assert!(f.state(&h).unwrap().cache.is_empty());
}
#[test]
fn priority() {
    let pending = json!({"form":{"_id":"a"},"source":"appointment","submission":null,"signingUrl":"old","status":"not_started"});
    let mut other = pending.clone();
    other["source"] = json!("service");
    let mut rows = vec![pending.clone(), other];
    let mut fresh = pending.clone();
    fresh["status"] = json!("submitted");
    fresh["signingUrl"] = V::Null;
    merge_entries(&mut rows, vec![fresh]);
    assert_eq!(rows[0]["status"], "submitted");
    assert_eq!(rows[0]["signingUrl"], "old");
    let mut answered = pending.clone();
    answered["submission"] = json!({"_id":"one"});
    merge_entries(&mut rows, vec![answered.clone(), pending]);
    assert_eq!(rows, [answered.clone()]);
    answered["form"]["_id"] = json!("b");
    merge_entries(&mut rows, vec![answered.clone()]);
    assert_eq!(rows, [answered]);
}
#[test]
fn boundaries() {
    let mut h = App::new(V::Null);
    let mut f = Forms::new(account());
    let first = f.begin(&h, query()).unwrap();
    let next = f.begin(&h, query()).unwrap();
    assert!(f.fetch_appointment_forms(&h, first).is_err());
    f.reset();
    assert!(f.fetch_appointment_forms(&h, next).is_err());
    for mode in ["missing", "expired", "revoked", "unavailable"] {
        h.mode.set(mode);
        assert!(fetch(&mut f, &h).is_err())
    }
    assert!(h.calls.borrow().is_empty());
    h.mode.set("replace");
    assert!(fetch(&mut f, &h).is_err());
    assert!(f.state(&h).is_err());
    h.mode.set("");
    h.data = json!({"appointmentId":"other"});
    assert!(fetch(&mut f, &h).is_err());
    h.data = json!({"items":[{"questionnaire":q("a"),"questionnaireResponse":{"resourceType":"QuestionnaireResponse","extension":[{"url":"https://yosemitecrew.com/fhir/StructureDefinition/form-response-appointment","valueString":"other"}]}}]});
    assert!(fetch(&mut f, &h).is_err());
    assert!(f.state(&h).unwrap().cache.is_empty());
}

#[test]
fn local_response_crosses_month_boundary() {
    let item = json!({
        "questionnaire":q("f"),
        "questionnaireResponse":{
            "resourceType":"QuestionnaireResponse","id":"s","questionnaire":"Questionnaire/f|2",
            "authored":"2026-02-01T01:15:00"
        }
    });
    let h = App::new(json!({"items":[item]}));
    let mapped = map_appointment_form_item(&item, &h).unwrap();
    let mut forms = Forms::new(account());
    let rows = fetch(&mut forms, &h).unwrap();
    let stored = &forms.state(&h).unwrap().forms_for_appointment("visit")[0];
    let times = [&mapped, &rows[0], stored].map(|row| row["submission"]["submittedAt"].as_str());
    assert_eq!(times, [Some("2026-01-31T19:45:00.000Z"); 3]);
}

#[test]
fn overflow_is_distinct_from_absent_version() {
    let h = App::new(json!({"items":[
        {"questionnaire":q("f"),"questionnaireResponse":{
            "resourceType":"QuestionnaireResponse","id":"s","questionnaire":"Questionnaire/f|1e309"
        }},
        {"questionnaire":q("g")}
    ]}));
    let mut forms = Forms::new(account());
    fetch(&mut forms, &h).unwrap();
    let rows = forms.state(&h).unwrap().forms_for_appointment("visit");
    assert_eq!(rows[0].get("formVersion"), Some(&V::Null));
    assert_eq!(rows[0]["submission"].get("formVersion"), Some(&V::Null));
    assert_eq!(rows[1]["formVersion"], 1);
    let mut repeated = vec![json!({"form":{"_id":"a"},"source":"appointment","formVersion":2})];
    merge_entries(
        &mut repeated,
        vec![json!({"form":{"_id":"a"},"source":"appointment","formVersion":null})],
    );
    assert_eq!(repeated[0].get("formVersion"), Some(&V::Null));
}

#[path = "forms/screen.rs"]
mod screen;

#[path = "forms/submission.rs"]
mod submission;

#[path = "forms/handoff.rs"]
mod handoff;
