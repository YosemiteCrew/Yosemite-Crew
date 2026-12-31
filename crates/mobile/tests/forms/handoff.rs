use super::*;
use yc_mobile::forms::handoff::{
    self,
    Action::{Focus, Mount, Refresh, Reopen},
    Effect::*,
    ReviewHost, Scope,
    Start::*,
};
use yc_mobile::forms::submission::Next;
struct Mock {
    app: App,
    reply: V,
    mode: Cell<&'static str>,
    posts: Cell<usize>,
    scope_checks: Cell<usize>,
    opens: Cell<usize>,
}
impl Clock for Mock {
    fn now(&self) -> Date {
        self.app.now()
    }
    fn resolve_local(&self, s: &str) -> Option<Date> {
        self.app.resolve_local(s)
    }
}
impl Host for Mock {
    fn access(&self, a: &Account) -> Access {
        self.app.access(a)
    }
    fn read(&self, r: Read<'_>) -> Result<V, &'static str> {
        let mut data = self.app.read(r)?;
        if self.mode.get() == "read_switch" {
            self.app.mode.set("revoked")
        }
        let row = &mut data["items"][0];
        match self.mode.get() {
            "done" => row["assignmentStatus"] = json!("signed"),
            "changed" => row["questionnaire"]["id"] = json!("other"),
            "gone" => row["questionnaireResponse"]["id"] = json!("new"),
            "denied" => row["canSign"] = json!(false),
            _ => (),
        }
        Ok(data)
    }
}
impl ReviewHost for Mock {
    fn current(&self, s: Scope<'_>) -> bool {
        self.scope_checks.set(self.scope_checks.get() + 1);
        if self.mode.get() == "during" {
            self.app.mode.set("expired")
        }
        s.account.epoch == 1
            && s.appointment == "visit"
            && s.submission == "s"
            && self.mode.get() != "switch"
    }
    fn post(&self, s: Scope<'_>, path: &str, body: V) -> Result<V, &'static str> {
        assert!(s.pending && self.current(s));
        assert!(path == "/fhir/v1/form/mobile/form-submissions/s/sign" && body == json!({}));
        self.posts.set(self.posts.get() + 1);
        match self.mode.get() {
            "fail" => return Err("Synthetic failure"),
            "late" => self.mode.set("switch"),
            "expire" => self.app.mode.set("expired"),
            _ => (),
        }
        Ok(self.reply.clone())
    }
    fn trusted(&self, _: Scope<'_>, d: &str) -> bool {
        d == "opaque" && self.mode.get() != "block"
    }
    fn launch_intent(&self, s: Scope<'_>, d: &str) -> bool {
        assert!(self.current(s) && d == "opaque");
        self.opens.set(self.opens.get() + 1);
        if self.mode.get() == "logout" {
            self.app.mode.set("revoked")
        }
        self.mode.get() != "blocked"
    }
}
fn setup(reply: V) -> (Mock, Forms) {
    let data = json!({"items":[{"questionnaire":q("a"),"questionnaireResponse":{"resourceType":"QuestionnaireResponse","id":"s","questionnaire":"Questionnaire/a|1"},"canSign":true,"signingRequired":true},{"questionnaire":q("b")}]});
    let h = Mock {
        app: App::new(data),
        reply,
        mode: Cell::new(""),
        posts: Cell::new(0),
        scope_checks: Cell::new(0),
        opens: Cell::new(0),
    };
    let mut f = Forms::new(account());
    fetch(&mut f, &h.app).unwrap();
    (h, f)
}
fn selected() -> handoff::Start<'static> {
    Selected {
        submission: "s",
        allow_sign: true,
    }
}
fn after() -> handoff::Start<'static> {
    After(Next::RequestSigning {
        submission_id: "s".into(),
    })
}
#[test]
fn responses() {
    let tie = 1e15 + 0.25;
    for (doc, expected) in [
        (json!(0), "0"),
        (json!("token"), "token"),
        (json!(1e21), "1e+21"),
        (json!(1e-8), "1e-8"),
        (json!(12), "12"),
        (json!(tie), "1000000000000000.2"),
        (json!(-tie), "-1000000000000000.2"),
    ] {
        let (h, mut f) = setup(json!({"documentId":doc,"signingUrl":"opaque"}));
        assert!(matches!(
            f.start_review(&h, query(), after()),
            Ok((Review, Some(_)))
        ));
        let state = f.state(&h).unwrap();
        assert!(!state.signing_status("s") && state.error.is_none());
        let rows = state.forms_for_appointment("visit");
        assert!(rows[1]["form"]["_id"] == "b" && rows[0]["status"] == "signing");
        assert!(
            rows[0]["submission"]["signing"]
                == json!({"documentId":expected,"status":"IN_PROGRESS","required":true,"provider":"DOCUMENSO"})
        );
    }
}
#[test]
fn callers() {
    for auto in [true, false] {
        for fail in [true, false] {
            let (h, mut f) = setup(json!({}));
            if fail {
                h.mode.set("fail")
            }
            let start = if auto { after() } else { selected() };
            let (
                Alert {
                    title,
                    message,
                    back,
                },
                None,
            ) = f.start_review(&h, query(), start).unwrap()
            else {
                panic!()
            };
            assert_eq!(back, auto);
            assert_eq!(
                title,
                if auto {
                    "alerts.forms.signingNotStarted"
                } else if fail {
                    "alerts.forms.signingFailed"
                } else {
                    "alerts.forms.signingStarted"
                }
            );
            assert_eq!(
                message,
                if fail {
                    "Synthetic failure"
                } else if auto {
                    "alerts.forms.signingNotStartedBody"
                } else {
                    "alerts.forms.signingStartedBody"
                }
            );
            assert_eq!(h.posts.get(), 1);
            assert_eq!(
                f.state(&h).unwrap().error,
                fail.then_some("Synthetic failure")
            );
        }
    }
}
#[test]
fn lifecycle() {
    let (h, mut f) = setup(json!({"signingUrl":"opaque"}));
    let mut r = f.start_review(&h, query(), selected()).unwrap().1.unwrap();
    assert!(r.view().unwrap()["spinner"] == true);
    h.mode.set("blocked");
    r.act(Mount).unwrap();
    r.act(Mount).unwrap();
    assert_eq!(h.opens.get(), 1);
    assert!(r.view().unwrap()["buttons"] == json!(["Open signing link"]));
    h.mode.set("");
    r.act(Reopen).unwrap();
    assert!(r.view().unwrap()["buttons"] == json!(["Refresh status", "Open signing link again"]));
    r.act(Focus).unwrap();
    assert_eq!(h.app.calls.borrow().len(), 3);
    r.act(Reopen).unwrap();
    assert_eq!(h.opens.get(), 3);
    h.app.mode.set("fail");
    assert!(matches!(r.act(Refresh), Ok(Stay)));
    h.app.mode.set("");
    assert!(matches!(r.act(Refresh), Ok(Stay)));
    h.mode.set("done");
    assert!(matches!(r.act(Refresh), Ok(Back)));
    assert!(r.act(Reopen).is_err());
    assert_eq!(h.posts.get(), 1);
    assert!(handoff::review_content(true, false, true, true)["refreshDisabled"] == true);
    assert!(handoff::review_content(false, false, false, false)["buttons"] == json!([]));
}
#[test]
fn boundaries() {
    for id in ["s", "bad/id"] {
        let (mut h, mut f) = setup(json!({}));
        f.reset();
        h.app.data["items"][0]["questionnaireResponse"]["id"] = json!(id);
        h.app.data["items"][0]["canSign"] = json!(id != "s");
        fetch(&mut f, &h.app).unwrap();
        assert!(
            f.start_review(
                &h,
                query(),
                Selected {
                    submission: id,
                    allow_sign: true
                }
            )
            .is_err()
        );
        assert_eq!(h.posts.get(), 0);
        assert_eq!(h.scope_checks.get(), 0);
    }
    for reply in [
        V::Null,
        json!({"documentId":true}),
        json!({"signingUrl":1}),
        json!({"signingUrl":"untrusted"}),
    ] {
        let (h, mut f) = setup(reply);
        assert!(matches!(
            f.start_review(&h, query(), selected()),
            Ok((
                Alert {
                    message: "Unable to start signing",
                    ..
                },
                None
            ))
        ));
        assert!(f.state(&h).unwrap().forms_for_appointment("visit")[0]["status"] == "submitted");
    }
    let (h, mut f) = setup(json!({}));
    assert!(matches!(
        f.start_review(&h, query(), After(Next::Back)),
        Ok((Back, None))
    ));
    assert!(
        f.start_review(
            &h,
            query(),
            Selected {
                submission: "s",
                allow_sign: false
            }
        )
        .is_err()
    );
    assert!(
        f.start_review(
            &h,
            query(),
            Selected {
                submission: "other",
                allow_sign: true
            }
        )
        .is_err()
    );
    for m in ["switch", "late", "expire"] {
        h.mode.set(m);
        assert!(f.start_review(&h, query(), selected()).is_err());
    }
    assert_eq!(h.posts.get(), 2);
}
#[test]
fn invalidation() {
    for mode in [
        "during",
        "read_switch",
        "logout",
        "block",
        "gone",
        "changed",
        "denied",
        "back",
        "expired",
    ] {
        let (h, mut f) = setup(json!({"signingUrl":"opaque"}));
        let mut r = f.start_review(&h, query(), after()).unwrap().1.unwrap();
        h.mode.set(mode);
        match mode {
            "logout" | "block" => assert!(r.act(Mount).is_err()),
            "back" => assert!(matches!(r.act(handoff::Action::Back), Ok(Back))),
            "expired" => {
                h.app.mode.set("expired");
                assert!(r.view().is_err())
            }
            _ => assert!(r.act(Focus).is_err()),
        }
        h.app.mode.set("");
        assert!(r.view().is_err());
        assert_eq!(h.opens.get(), usize::from(mode == "logout"));
    }
}
use yc_mobile::forms::{
    screen::{Action, Details, DisplayHost, Preview},
    submission::{Identity, Post, PostFailure, Session, Stored, SubmissionHost},
};
impl DisplayHost for Mock {
    fn details(&self, _: &Account, _: &str) -> Option<Details> {
        Some(Details::default())
    }
    fn display_date(&self, _: &str) -> String {
        String::new()
    }
    fn message(&self, key: &str) -> String {
        key.into()
    }
}
impl Session for Mock {
    type Handle = ();
    fn stored(&self, _: &Account, pending: bool) -> Option<Stored<()>> {
        assert!(pending);
        Some(Stored {
            handle: (),
            expires_at_ms: Some(3600000),
        })
    }
    fn renew(&self, _: &Account) -> Option<Stored<()>> {
        panic!("session still current")
    }
    fn replace(&self, _: &Account, _: &(), _: &Stored<()>) -> bool {
        panic!("unexpected change")
    }
}
impl SubmissionHost for Mock {
    fn authorize(&self, _: &yc_mobile::forms::submission::Scope<'_>) -> Option<Identity> {
        Some(Identity {
            verified_user: Some("actor".into()),
            profile_id: None,
            parent_id: None,
        })
    }
    fn post_once(&self, _: Post<'_>, _: &()) -> Result<V, PostFailure> {
        Ok(json!({"id":"s"}))
    }
}
#[test]
fn from_editor() {
    let (mut h, mut f) = setup(json!({"signingUrl":"opaque"}));
    f.reset();
    h.app.data["items"][0]["questionnaireResponse"] = V::Null;
    fetch(&mut f, &h.app).unwrap();
    let key = f.open_screen(&h, "visit", "a", true).unwrap();
    f.screen(&h, &key, Action::Render).unwrap();
    let mut draft = Preview::default();
    f.screen(&h, &key, Action::Submit(&mut draft)).unwrap();
    let next = f.submit_appointment_form(&h, draft).unwrap();
    let mut r = f.start_review(&h, query(), After(next)).unwrap().1.unwrap();
    assert!(r.view().unwrap()["header"] == "Review & sign");
    r.act(Mount).unwrap();
    assert_eq!(h.opens.get(), 1);
}
