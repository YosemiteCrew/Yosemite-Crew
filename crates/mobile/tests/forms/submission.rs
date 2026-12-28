use super::*;
use yc_mobile::forms::{
    screen::{Action::*, Details, DisplayHost, Preview, Selection},
    submission::*,
};

struct Fake {
    app: App,
    data: V,
    posts: RefCell<Vec<V>>,
    mode: Cell<&'static str>,
    companion: Cell<bool>,
    events: RefCell<Vec<&'static str>>,
}
impl Clock for Fake {
    fn now(&self) -> Date {
        let mode = self.mode.get();
        if matches!(
            mode,
            "lost_on_load" | "lost_before_renew" | "lost_before_save"
        ) {
            let mut events = self.events.borrow_mut();
            if mode == "lost_before_renew"
                || (mode == "lost_before_save" && events.last() == Some(&"renew"))
            {
                self.app.mode.set("revoked");
            }
            events.push("clock");
        }
        if self.mode.get() == "clock" {
            self.mode.set("wrong")
        }
        if self.mode.get() == "rollover" {
            let mut events = self.events.borrow_mut();
            let instant = i64::from(events.contains(&"checked"));
            events.push("checked");
            return Date::from_unix_ms(instant).unwrap();
        }
        self.app.now()
    }
    fn resolve_local(&self, s: &str) -> Option<Date> {
        if self.mode.get() == "local" {
            self.mode.set("wrong")
        }
        self.app.resolve_local(s)
    }
}
impl Host for Fake {
    fn access(&self, a: &Account) -> Access {
        self.app.access(a)
    }
    fn read(&self, r: Read<'_>) -> Result<V, &'static str> {
        self.app.read(r)
    }
}
impl DisplayHost for Fake {
    fn details(&self, _: &Account, id: &str) -> Option<Details> {
        assert_ne!(self.app.mode.get(), "expired", "read after expiry");
        (id == "visit").then(|| Details {
            companion_id: self.companion.get().then(|| "c".into()),
            ..Details::default()
        })
    }
    fn display_date(&self, _: &str) -> String {
        String::new()
    }
    fn message(&self, key: &str) -> String {
        key.into()
    }
}
impl Session for Fake {
    type Handle = u8;
    fn stored(&self, a: &Account, pending: bool) -> Option<Stored<u8>> {
        assert!(pending && a.epoch == 1 && a.id == "account");
        self.events.borrow_mut().push("load");
        let expires_at_ms = match self.mode.get() {
            "missing_record" | "blank" => return None,
            "unknown_deadline" => None,
            "zero_deadline" => Some(0),
            "renewed"
            | "unchanged"
            | "denied"
            | "offline"
            | "failed_storage"
            | "stale_result"
            | "lost_during_refresh" => Some(-1),
            "lost_on_load" => {
                self.app.mode.set("revoked");
                Some(-1)
            }
            "lost_before_renew" | "lost_before_save" => Some(-1),
            "boundary" => Some(120_000),
            _ => Some(120_001),
        };
        Some(Stored {
            handle: 1,
            expires_at_ms,
        })
    }
    fn renew(&self, a: &Account) -> Option<Stored<u8>> {
        assert_eq!(a.id, "account");
        self.events.borrow_mut().push("renew");
        match self.mode.get() {
            "denied" | "offline" => None,
            "unknown_deadline" | "zero_deadline" | "unchanged" => Some(Stored {
                handle: 1,
                expires_at_ms: None,
            }),
            mode => {
                if mode == "lost_during_refresh" {
                    self.app.mode.set("revoked");
                }
                Some(Stored {
                    handle: 2,
                    expires_at_ms: Some(if mode == "stale_result" {
                        120_000
                    } else {
                        3_600_000
                    }),
                })
            }
        }
    }
    fn replace(&self, a: &Account, old: &u8, new: &Stored<u8>) -> bool {
        assert_eq!((a.epoch, *old, new.handle), (1, 1, 2));
        self.events.borrow_mut().push("save");
        self.mode.get() != "failed_storage"
    }
}
impl SubmissionHost for Fake {
    fn authorize(&self, s: &Scope<'_>) -> Option<Identity> {
        let mode = self.mode.get();
        if mode == "expire_during_authorization" {
            self.app.mode.set("expired");
        }
        if mode == "wrong"
            || s.appointment != "visit"
            || s.account.epoch != 1
            || s.form["_id"] != "a"
            || s.version != 1
            || s.companion != self.companion.get().then_some("c")
        {
            return None;
        }
        let mut identity = Identity {
            verified_user: (!matches!(mode, "profile" | "none")).then(|| "u".into()),
            profile_id: (!matches!(mode, "token" | "none")).then(|| "profile".into()),
            parent_id: (!matches!(mode, "profile" | "token")).then(|| "parent".into()),
        };
        match mode {
            "blank_author" => identity.verified_user = Some("  ".into()),
            "blank_parent" => identity.parent_id = Some("  ".into()),
            _ => {}
        }
        Some(identity)
    }
    fn post_once(&self, r: Post<'_>, handle: &u8) -> Result<V, PostFailure> {
        assert!(r.pending());
        assert_eq!(
            *handle,
            if matches!(self.mode.get(), "renewed" | "boundary") {
                2
            } else {
                1
            }
        );
        if self.mode.get() == "unsent" {
            return Err(PostFailure::NotDispatched("Not sent"));
        }
        self.posts
            .borrow_mut()
            .push(json!([r.path, r.submission, r.schema, r.payload]));
        match self.mode.get() {
            "fail" => return Err(PostFailure::Unconfirmed("Unable to submit form")),
            "revoke" => self.app.mode.set("revoked"),
            "swap" => self.mode.set("token"),
            "detach" => self.companion.set(false),
            _ => {}
        }
        Ok(self.data.clone())
    }
}
fn fixture(signer: &str, can: bool, required: bool) -> V {
    json!({"questionnaire":{"resourceType":"Questionnaire","id":"a","title":"Sample","item":[{"linkId":"group","type":"group","item":[{"linkId":"x","type":"string","required":true}]}],
    "extension":[{"url":"https://yosemitecrew.com/fhir/StructureDefinition/form-required-signer","valueString":signer}]},
    "assignmentStatus":"pending","signingRequired":required,"canSign":can})
}
fn prepare(item: V, data: V, companion: bool) -> (Fake, Forms, Selection, Preview) {
    let h = Fake {
        app: App::new(json!({"items":[item]})),
        data,
        posts: RefCell::default(),
        mode: Cell::new(""),
        companion: Cell::new(companion),
        events: RefCell::default(),
    };
    let mut f = Forms::new(account());
    fetch(&mut f, &h.app).unwrap();
    let k = f.open_screen(&h, "visit", "a", true).unwrap();
    f.screen(&h, &k, Render).unwrap();
    f.screen(&h, &k, Text("x", "sample")).unwrap();
    let mut p = Preview::default();
    f.screen(&h, &k, Submit(&mut p)).unwrap();
    (h, f, k, p)
}
fn raw() -> V {
    json!({"_id":{"id":"s"},"id":"unused","formId":{"_id":"a"},"submittedAt":"1970-01-02T00:15:00","answers":{"x":{"url":"sample"}},"signing":{"signedAt":"invalid"}})
}
#[test]
fn saved() {
    let (h, mut f, k, p) = prepare(fixture("CLIENT", true, true), raw(), true);
    let stale = f.begin(&h, query()).unwrap();
    let next = f.submit_appointment_form(&h, p).unwrap();
    assert_eq!(
        next,
        Next::RequestSigning {
            submission_id: "s".into()
        }
    );
    assert!(f.fetch_appointment_forms(&h, stale).is_err());
    let posts = h.posts.borrow();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0][0], "/fhir/v1/form/mobile/forms/a/submit");
    let state = f.state(&h).unwrap();
    let e = &state.forms_for_appointment("visit")[0];
    assert!(
        posts[0][1]
            == json!({"_id":"","formId":"a","formVersion":1,"appointmentId":"visit","companionId":"c","parentId":"parent","submittedBy":"u","answers":{"x":"sample"},"submittedAt":"1970-01-01T00:00:00.000Z"})
    );
    assert_eq!(posts[0][2], state.cache["a"]["schema"]);
    for field in [&posts[0][2][0], &posts[0][2][0]["fields"][0]] {
        assert_eq!(field.as_object().unwrap().keys().next().unwrap(), "id");
    }
    assert_eq!(e["assignmentStatus"], "pending");
    assert_eq!(e["status"], "signed");
    assert_eq!(e["submission"]["submittedAt"], "1970-01-01T18:45:00.000Z");
    assert_eq!(
        e["submission"]["signing"]["signedAt"],
        "1970-01-01T00:00:00.000Z"
    );
    assert!(e["submission"]["answers"]["x"] == "sample");
    let v = f.screen(&h, &k, Render).unwrap();
    assert_eq!(v["dirty"], false);
    assert_eq!(v["readOnly"], true);
}
#[test]
fn identities() {
    for (mode, parent, user) in [
        ("profile", "profile", "profile"),
        ("token", "u", "u"),
        ("", "parent", "u"),
    ] {
        let (h, mut f, _, p) = prepare(
            fixture("VET", false, false),
            json!({"id":"s","submittedAt":1234}),
            false,
        );
        h.mode.set(mode);
        assert_eq!(f.submit_appointment_form(&h, p), Ok(Next::Back));
        let e = &f.state(&h).unwrap().forms_for_appointment("visit")[0];
        assert_eq!(e["canSign"], false);
        assert_eq!(e["status"], "completed");
        let s = &e["submission"];
        assert_eq!(s["parentId"], parent);
        assert_eq!(s["submittedBy"], user);
        assert_eq!(s["submittedAt"], "1970-01-01T00:00:01.234Z");
        assert!(s.get("companionId").is_none());
        assert!(s["answers"] == json!({}));
    }
}
#[test]
fn mobile_response_records_the_parent_on_the_same_visit() {
    let original = json!({
        "_id":"s","formId":"a","formVersion":1,"appointmentId":"visit",
        "patientId":"c","companionId":"c","parentId":"parent","submittedBy":"parent",
        "answers":{"x":"sample"},"submittedAt":"1970-01-01T00:00:00.000Z"
    });
    for companion in [true, false] {
        let mut reply = original.clone();
        if !companion {
            reply.as_object_mut().unwrap().remove("patientId");
            reply.as_object_mut().unwrap().remove("companionId");
        }
        let (h, mut f, _, p) = prepare(fixture("VET", false, false), reply, companion);
        assert_eq!(f.submit_appointment_form(&h, p), Ok(Next::Back));
        let wire: V = serde_json::from_str(h.posts.borrow()[0][3].as_str().unwrap()).unwrap();
        assert_eq!(wire["resourceType"], "QuestionnaireResponse");
        assert_eq!(wire["questionnaire"], "Questionnaire/a");
        assert_eq!(wire["authored"], original["submittedAt"]);
        let ext = wire["extension"].as_array().unwrap();
        assert_eq!(ext.len(), if companion { 6 } else { 5 });
        assert_eq!(ext[ext.len() - 3]["valueString"], "parent");
        assert_eq!(ext[ext.len() - 2]["valueString"], "u");
        assert_eq!(
            wire["item"],
            json!([{"linkId":"group","text":"group","item":[
                {"linkId":"x","text":"x","answer":[{"valueString":"sample"}]}
            ]}])
        );
        let row = &f.state(&h).unwrap().forms_for_appointment("visit")[0];
        assert_eq!(row["submission"]["submittedBy"], "parent");
        assert_eq!(row["submission"]["answers"], original["answers"]);
    }
    for key in [
        "formId",
        "formVersion",
        "appointmentId",
        "companionId",
        "parentId",
        "patientId",
    ] {
        let mut reply = original.clone();
        if key == "patientId" {
            reply[key] = json!("another");
        } else {
            reply.as_object_mut().unwrap().remove(key);
        }
        let (h, mut f, _, p) = prepare(fixture("VET", false, false), reply, true);
        assert_eq!(
            f.submit_appointment_form(&h, p),
            Err("Invalid submission response")
        );
        assert!(f.state(&h).unwrap().forms_for_appointment("visit")[0]["submission"].is_null());
    }
}
#[test]
fn submission_sends_the_original_decimal_text() {
    for (editor, expected) in [
        ("0x10", "16"),
        ("0.000001", "0.000001"),
        ("-0", "0"),
        ("1e21", "1e+21"),
    ] {
        let mut item = fixture("VET", false, false);
        item["questionnaire"]["item"][0]["item"][0]["type"] = json!("decimal");
        let (host, mut forms, selection, _) = prepare(item, raw(), true);
        forms.screen(&host, &selection, Text("x", editor)).unwrap();
        let mut preview = Preview::default();
        forms
            .screen(&host, &selection, Submit(&mut preview))
            .unwrap();
        assert_eq!(
            forms.submit_appointment_form(&host, preview),
            Ok(Next::Back)
        );
        let posts = host.posts.borrow();
        assert_eq!(posts.len(), 1);
        let bytes = posts[0][3].as_str().unwrap();
        assert!(bytes.contains(&format!(r#""answer":[{{"valueDecimal":{expected}}}]"#)));
    }
}
#[test]
fn encoded() {
    let (h, mut f, _, p) = prepare(
        fixture("CLIENT", false, true),
        json!({"resourceType":"QuestionnaireResponse","id":"saved","authored":"1970-01-02","questionnaire":"Questionnaire/a|1","item":[{"linkId":"x","answer":[{"valueString":"ok"}]}]}),
        true,
    );
    assert_eq!(f.submit_appointment_form(&h, p), Ok(Next::Back));
    let e = &f.state(&h).unwrap().forms_for_appointment("visit")[0];
    assert_eq!(e["canSign"], true);
    assert_eq!(e["status"], "submitted");
    assert_eq!(e["submission"]["_id"], "saved");
    assert!(e["submission"]["answers"]["x"] == "ok");
}
#[test]
fn rejected() {
    let (h, mut f, k, p) = prepare(fixture("CLIENT", true, true), raw(), true);
    h.mode.set("fail");
    assert_eq!(
        f.submit_appointment_form(&h, p),
        Err("Unable to submit form")
    );
    let state = f.state(&h).unwrap();
    assert!(!state.form_submitting("a"));
    assert_eq!(state.error, Some("Unable to submit form"));
    let v = f.screen(&h, &k, Render).unwrap();
    assert_eq!(v["dirty"], true);
    assert!(v["controls"][1]["value"] == "sample");
    let mut fresh = Preview::default();
    f.screen(&h, &k, Submit(&mut fresh)).unwrap();
    h.mode.set("");
    assert!(f.submit_appointment_form(&h, fresh).is_err());
    assert_eq!(h.posts.borrow().len(), 1);
}
#[test]
fn session_refresh_precedes_a_single_submission() {
    for mode in [
        "fresh",
        "boundary",
        "renewed",
        "unknown_deadline",
        "zero_deadline",
    ] {
        for signer in ["VET", "CLIENT"] {
            let (h, mut f, k, preview) = prepare(fixture(signer, false, false), raw(), true);
            h.mode.set(mode);
            assert_eq!(f.submit_appointment_form(&h, preview), Ok(Next::Back));
            let events = h.events.borrow();
            let expected: &[&str] = match mode {
                "fresh" => &["load"],
                "boundary" | "renewed" => &["load", "renew", "save"],
                _ => &["load", "renew"],
            };
            assert_eq!(events.as_slice(), expected);
            assert_eq!(h.posts.borrow().len(), 1);
            assert!(!f.state(&h).unwrap().form_submitting("a"));
            assert_eq!(f.screen(&h, &k, Render).unwrap()["dirty"], false);
        }
    }
}

#[test]
fn unsent_draft_stays_with_the_current_editor() {
    for mode in [
        "missing_record",
        "blank",
        "denied",
        "offline",
        "unchanged",
        "failed_storage",
        "stale_result",
        "rollover",
    ] {
        for signer in ["VET", "CLIENT"] {
            let (h, mut f, k, preview) = prepare(fixture(signer, false, false), raw(), true);
            h.mode.set(mode);
            let message = if mode == "rollover" {
                "Your session expired. Please sign in again."
            } else {
                "Missing access token. Please sign in again."
            };
            assert_eq!(
                f.submit_appointment_form(&h, preview),
                Err(message),
                "{mode}"
            );
            let state = f.state(&h).unwrap();
            assert_eq!(state.error, Some(message));
            assert!(!state.form_submitting("a"));
            assert!(state.forms_for_appointment("visit")[0]["submission"].is_null());
            let view = f.screen(&h, &k, Render).unwrap();
            assert_eq!(view["controls"][1]["value"], "sample");
            assert_eq!(view["dirty"], true);
            assert!(h.posts.borrow().is_empty());
            assert_eq!(
                h.events.borrow().iter().filter(|e| **e == "save").count(),
                usize::from(mode == "failed_storage")
            );
            h.mode.set("");
            let mut new_preview = Preview::default();
            f.screen(&h, &k, Submit(&mut new_preview)).unwrap();
            assert!(h.posts.borrow().is_empty());
            assert_eq!(f.submit_appointment_form(&h, new_preview), Ok(Next::Back));
            assert_eq!(h.posts.borrow().len(), 1);
        }
    }
}

#[test]
fn losing_the_account_during_refresh_discards_the_editor() {
    let (h, mut f, k, preview) = prepare(fixture("VET", false, false), raw(), true);
    h.mode.set("lost_during_refresh");
    assert!(f.submit_appointment_form(&h, preview).is_err());
    assert_eq!(h.events.borrow().as_slice(), ["load", "renew"]);
    assert!(h.posts.borrow().is_empty());
    h.app.mode.set("");
    assert!(
        f.state(&h.app)
            .unwrap()
            .forms_for_appointment("visit")
            .is_empty()
    );
    assert!(f.screen(&h, &k, Render).is_err());
}

#[test]
fn new_action_after_local_failure() {
    for signer in ["VET", "CLIENT"] {
        for value in ["sample", "edited"] {
            let (h, mut f, k, p) = prepare(fixture(signer, false, false), raw(), true);
            h.mode.set("unsent");
            assert_eq!(f.submit_appointment_form(&h, p), Err("Not sent"));
            assert!(h.posts.borrow().is_empty());
            assert!(!f.state(&h).unwrap().form_submitting("a"));
            let view = f.screen(&h, &k, Render).unwrap();
            assert_eq!(view["controls"][1]["value"], "sample");
            assert_eq!(view["dirty"], true);
            if value != "sample" {
                f.screen(&h, &k, Text("x", value)).unwrap();
            }
            h.mode.set("");
            let mut fresh = Preview::default();
            f.screen(&h, &k, Submit(&mut fresh)).unwrap();
            assert_eq!(f.submit_appointment_form(&h, fresh), Ok(Next::Back));
            let posts = h.posts.borrow();
            assert_eq!(posts.len(), 1);
            assert_eq!(posts[0][1]["answers"]["x"], value);
            assert_eq!(f.state(&h).unwrap().error, None);
        }
    }
}
#[test]
fn invalidation() {
    for mode in [
        "wrong",
        "clock",
        "none",
        "selection",
        "reset",
        "edit",
        "expired",
        "swap",
        "detach",
        "revoke",
        "local",
    ] {
        let (h, mut f, k, p) = prepare(fixture("CLIENT", false, false), raw(), true);
        h.mode.set(mode);
        match mode {
            "selection" => {
                f.open_screen(&h, "visit", "a", true).unwrap();
            }
            "reset" => f.reset(),
            "edit" => {
                f.screen(&h, &k, Text("x", "changed")).unwrap();
            }
            "expired" => h.app.mode.set("expired"),
            _ => {}
        }
        assert!(f.submit_appointment_form(&h, p).is_err(), "{mode}");
        assert_eq!(
            h.posts.borrow().len(),
            usize::from(matches!(mode, "swap" | "detach" | "revoke" | "local")),
            "{mode}"
        );
        h.app.mode.set("");
        assert!(
            f.state(&h)
                .unwrap()
                .forms_for_appointment("visit")
                .iter()
                .all(|e| e["submission"].is_null())
        );
    }
}
#[test]
fn unrelated() {
    for response in [
        json!(null),
        json!({}),
        json!({"id":"s","signing":true}),
        json!({"id":"s","formId":"b"}),
        json!({"id":"s","formVersion":2}),
        json!({"id":"s","appointmentId":"other"}),
        json!({"id":"s","companionId":"other"}),
        json!({"id":"s","submittedBy":"other"}),
        json!({"id":"s","parentId":"other"}),
    ] {
        let (h, mut f, _, p) = prepare(fixture("CLIENT", false, false), response, true);
        assert_eq!(
            f.submit_appointment_form(&h, p),
            Err("Invalid submission response")
        );
        assert!(f.state(&h).unwrap().forms_for_appointment("visit")[0]["submission"].is_null());
    }
}

#[test]
fn expiry_during_authorization_stops_before_reading_details() {
    let (h, mut f, k, p) = prepare(fixture("VET", false, false), raw(), true);
    h.mode.set("expire_during_authorization");
    assert_eq!(
        f.submit_appointment_form(&h, p),
        Err("Your session expired. Please sign in again.")
    );
    assert!(h.posts.borrow().is_empty());
    h.app.mode.set("");
    assert!(
        f.state(&h)
            .unwrap()
            .forms_for_appointment("visit")
            .is_empty()
    );
    assert!(f.screen(&h, &k, Render).is_err());
}

#[test]
fn user_fallback_does_not_authorize_a_different_author() {
    let (h, mut f, k, p) = prepare(
        fixture("VET", false, false),
        json!({"id":"s","submittedBy":"parent"}),
        true,
    );
    h.mode.set("token");
    assert_eq!(
        f.submit_appointment_form(&h, p),
        Err("Invalid submission response")
    );
    assert_eq!(h.posts.borrow()[0][1]["parentId"], "u");
    let view = f.screen(&h, &k, Render).unwrap();
    assert_eq!(view["dirty"], true);
    assert_eq!(view["controls"][1]["value"], "sample");
    let mut again = Preview::default();
    f.screen(&h, &k, Submit(&mut again)).unwrap();
    assert!(f.submit_appointment_form(&h, again).is_err());
    assert_eq!(h.posts.borrow().len(), 1);
}

#[test]
fn reused_submission_id_cannot_cross_visits() {
    let (h, mut f, _, p) = prepare(fixture("VET", false, false), json!({"id":"s"}), true);
    let other = App::new(json!({"items":[{
        "questionnaire":q("b"),
        "questionnaireResponse":{"resourceType":"QuestionnaireResponse","id":"s","questionnaire":"Questionnaire/b|1"}
    }]}));
    let pending = f
        .begin(
            &other,
            Query {
                appointment_id: "other".into(),
                ..query()
            },
        )
        .unwrap();
    let saved = f.fetch_appointment_forms(&other, pending).unwrap();
    assert_eq!(saved[0]["submission"]["_id"], "s");
    assert_eq!(
        f.submit_appointment_form(&h, p),
        Err("Invalid submission response")
    );
    assert_eq!(h.posts.borrow().len(), 1);
    let state = f.state(&h).unwrap();
    assert!(state.forms_for_appointment("visit")[0]["submission"].is_null());
    assert!(state.forms_for_appointment("other") == saved);
}

fn assert_revocation_stops_submission(mode: &'static str, expected: &[&str]) {
    let (h, mut f, k, preview) = prepare(fixture("VET", false, false), raw(), true);
    h.mode.set(mode);
    assert_eq!(
        f.submit_appointment_form(&h, preview),
        Err("Missing access token. Please sign in again.")
    );
    assert_eq!(h.app.mode.get(), "revoked");
    h.app.mode.set("");
    h.mode.set("");
    let state = f.state(&h).unwrap();
    assert!(!state.form_submitting("a"));
    assert!(state.forms_for_appointment("visit").is_empty());
    assert!(f.screen(&h, &k, Render).is_err());
    assert_eq!(h.events.borrow().as_slice(), expected);
    assert!(h.posts.borrow().is_empty());
}

#[test]
fn revocation_during_load_stops_before_reading_the_clock() {
    assert_revocation_stops_submission("lost_on_load", &["load"]);
}

#[test]
fn revocation_while_checking_expiry_prevents_renewal() {
    assert_revocation_stops_submission("lost_before_renew", &["load", "clock"]);
}

#[test]
fn revocation_while_checking_renewed_expiry_prevents_storage() {
    assert_revocation_stops_submission("lost_before_save", &["load", "clock", "renew", "clock"]);
}

#[test]
fn blank_mapped_identity_keeps_the_draft_unsent() {
    for mode in ["blank_author", "blank_parent"] {
        let (h, mut f, k, preview) = prepare(fixture("VET", false, false), raw(), true);
        h.mode.set(mode);
        let message = "Form is no longer current";
        assert_eq!(
            f.submit_appointment_form(&h, preview),
            Err(message),
            "{mode}"
        );
        let state = f.state(&h).unwrap();
        assert_eq!(state.error, Some(message));
        assert!(!state.form_submitting("a"));
        assert!(state.forms_for_appointment("visit")[0]["submission"].is_null());
        h.mode.set("");
        let view = f.screen(&h, &k, Render).unwrap();
        assert_eq!(view["dirty"], true);
        assert_eq!(view["controls"][1]["value"], "sample");
        assert_eq!(h.events.borrow().as_slice(), ["load"]);
        assert!(h.posts.borrow().is_empty());
        let mut retry = Preview::default();
        f.screen(&h, &k, Submit(&mut retry)).unwrap();
        assert!(h.posts.borrow().is_empty());
        assert_eq!(f.submit_appointment_form(&h, retry), Ok(Next::Back));
        assert_eq!(h.posts.borrow().len(), 1);
    }
}
