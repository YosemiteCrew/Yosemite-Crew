use serde_json::{Value as V, json};
use std::cell::{Cell, RefCell};
use yc_mobile::visits::{collection::*, state::Access, *};

struct Screen {
    access: Cell<Access>,
    cancelled: Cell<bool>,
    calls: RefCell<Vec<String>>,
    response: RefCell<Result<V, Error>>,
}
impl Screen {
    fn new() -> Self {
        Self {
            access: Cell::new(Access::Active),
            cancelled: Cell::new(false),
            calls: RefCell::default(),
            response: RefCell::new(Err(Error::Network)),
        }
    }
    fn state(&self) -> Collection<'_, Self> {
        Collection::new(Visits {
            host: self,
            origin: Origin::Configured,
            session: Session::Present,
            platform: Platform::Other,
        })
    }
    fn respond(&self, value: V) {
        *self.response.borrow_mut() = Ok(json!({"data":value}));
    }
}
impl Calendar for Screen {
    fn in_device_time(&self, _: &str) -> Option<LocalTime> {
        None
    }
    fn utc_slot(&self, _: &str, _: &str) -> Option<String> {
        unreachable!()
    }
    fn now_iso(&self) -> String {
        "2026-03-01T00:00:00.000Z".into()
    }
}
impl Host for Screen {
    fn read(&self, r: Request<'_>) -> Result<V, Error> {
        assert!(
            r.origin == Origin::Configured
                && r.session == Session::Present
                && matches!(r.method, Method::Get)
        );
        self.calls.borrow_mut().push(r.path);
        self.response.replace(Err(Error::Network))
    }
    fn convert(&self, _: FhirAppointment<'_>) -> Result<Converted, ConversionError> {
        Err(ConversionError::Unavailable)
    }
    fn media(&self, _: Media<'_>) -> Option<String> {
        None
    }
}
impl CollectionHost for Screen {
    fn fresh_access(&self) -> Access {
        self.access.get()
    }
    fn cancelled(&self) -> bool {
        self.cancelled.get()
    }
    fn now_ms(&self) -> i64 {
        1772323200000
    }
    fn message(&self, e: Error) -> Option<String> {
        match e {
            Error::Http(503) => Some("offline".into()),
            Error::Malformed => Some(String::new()),
            _ => None,
        }
    }
}
fn row(id: &str, owner: &str, status: &str) -> V {
    json!({"id":id,"status":status,"participant":[{"actor":{"reference":format!("Patient/{owner}")}}]})
}
fn load(s: &mut Collection<Screen>, h: &Screen, owner: &str, rows: Vec<V>) {
    h.respond(json!(rows));
    let ticket = s.list(owner).unwrap();
    s.finish(ticket.read());
}
fn draft(label: &str) -> Draft {
    Draft {
        observations: label.into(),
        questions: "question".into(),
        include_observations: true,
        include_questions: false,
    }
}

#[test]
fn lists() {
    let h = Screen::new();
    let mut s = h.state();
    let pending = s.list("a b").unwrap();
    assert!(s.loading && s.error.is_none());
    assert_eq!(s.load("a b").unwrap().active, Some(1));
    h.respond(json!([
        row("1", "a b", "confirmed"),
        row("2", "a b", "completed")
    ]));
    let reply = pending.read();
    assert!(s.loading && s.items().is_empty());
    assert_eq!(
        h.calls.borrow()[0],
        "/fhir/v1/appointment/mobile/companion/a%20b"
    );
    s.finish(reply);
    let history = s.load("a b").unwrap();
    assert!(!s.loading && history.hydrated && history.active.is_none());
    assert_eq!(history.last_loaded_at, Some(1772323200000));
    load(&mut s, &h, "q", vec![row("3", "q", "canceled")]);
    assert_eq!(s.by_companion(None).count(), 0);
    assert_eq!(s.by_companion(Some("")).count(), 0);
    assert_eq!(s.by_companion(Some("a b")).count(), 2);
    assert_eq!(s.upcoming(Some("a b")).next().unwrap()["id"], "1");
    assert_eq!(s.past(Some("a b")).next().unwrap()["id"], "2");
    assert_eq!(s.past(Some("q")).count(), 1);
    for status in [
        "declined",
        "REJECTED",
        " no   show ",
        "cancelled",
        "completed",
    ] {
        assert!(terminal(status));
    }
    assert!(!terminal("canceled"));
    load(&mut s, &h, "__proto__", vec![]);
    assert!(s.load("__proto__").is_none());
}

#[test]
fn drafts() {
    let h = Screen::new();
    let mut s = h.state();
    load(
        &mut s,
        &h,
        "p",
        vec![row("a", "p", "confirmed"), row("b", "p", "completed")],
    );
    load(&mut s, &h, "q", vec![row("c", "q", "confirmed")]);
    for id in ["a", "b", "c"] {
        s.save_draft(id, draft(id));
    }
    s.save_draft("b", draft("revised"));
    load(&mut s, &h, "p", vec![row("b", "p", "completed")]);
    assert!(!s.drafts().contains_key("a"));
    assert!(s.drafts()["b"] == draft("revised") && s.drafts()["c"] == draft("c"));
    assert_eq!(s.items()[0]["id"], "c");
    assert_eq!(s.items().len(), 2);
}

#[test]
fn stale() {
    for newer_first in [true, false] {
        let h = Screen::new();
        let mut s = h.state();
        let a = row("a", "p", "confirmed");
        load(&mut s, &h, "p", vec![a.clone()]);
        s.save_draft("a", draft("keep"));
        h.respond(json!([]));
        let old = s.list("p").unwrap().read();
        h.respond(json!([a]));
        let new = s.list("p").unwrap().read();
        if newer_first {
            s.finish(new);
            s.finish(old);
            assert!(s.items().is_empty());
        } else {
            s.finish(old);
            assert_eq!(s.load("p").unwrap().active, Some(3));
            s.finish(new);
            assert_eq!(s.items().len(), 1);
        }
        assert!(s.drafts().contains_key("a"));
    }
}

#[test]
fn failures() {
    let h = Screen::new();
    let mut s = h.state();
    let old = s.list("p").unwrap().read();
    load(&mut s, &h, "p", vec![]);
    s.finish(old);
    assert_eq!(s.error.as_deref(), Some("Unable to fetch appointments"));
    assert!(s.load("p").unwrap().failure.is_none());
    let first = s.list("p").unwrap();
    let second = s.list("p").unwrap();
    h.respond(json!([]));
    s.finish(first.read());
    *h.response.borrow_mut() = Err(Error::Http(503));
    s.finish(second.read());
    let history = s.load("p").unwrap();
    assert!(history.hydrated);
    assert_eq!(history.failure.as_deref(), Some("offline"));
    assert_eq!(history.active, Some(4));
    let retry = s.list("p").unwrap();
    assert!(s.load("p").unwrap().failure.is_none() && s.error.is_none());
    h.respond(json!([]));
    s.finish(retry.read());
    assert!(s.load("p").unwrap().active.is_none());
}

#[test]
fn details() {
    let h = Screen::new();
    let mut s = h.state();
    let read = s.detail("a/b").unwrap();
    assert!(!s.loading);
    h.respond(json!({"appointment":row("a/b","p","confirmed")}));
    s.finish(read.read());
    assert_eq!(h.calls.borrow()[0], "/fhir/v1/appointment/mobile/a%2Fb");
    assert_eq!(s.items().len(), 1);
    assert!(s.load("p").is_none());
    load(
        &mut s,
        &h,
        "p",
        vec![row("a/b", "p", "confirmed"), row("a/b", "p", "confirmed")],
    );
    s.save_draft("a/b", draft("a"));
    h.respond(row("a/b", "p", "completed"));
    s.finish(s.detail("a/b").unwrap().read());
    assert_eq!(s.items()[0]["status"], "COMPLETED");
    assert_eq!(s.items()[1]["status"], "CONFIRMED");
    *h.response.borrow_mut() = Err(Error::Malformed);
    s.finish(s.detail("a/b").unwrap().read());
    assert!(s.items().is_empty());
    assert_eq!(s.error.as_deref(), Some("Unable to load appointment"));
    assert!(s.drafts().contains_key("a/b"));
}

#[test]
fn access() {
    let h = Screen::new();
    let mut s = h.state();
    for (access, message) in [
        (
            Access::Missing,
            "Missing access token. Please sign in again.",
        ),
        (
            Access::Expired,
            "Your session expired. Please sign in again.",
        ),
        (Access::Unavailable, "Unable to fetch appointments"),
    ] {
        h.access.set(access);
        let pending = s.list("p").unwrap();
        s.finish(pending.read());
        assert_eq!(s.error.as_deref(), Some(message));
    }
    h.access.set(Access::Active);
    h.cancelled.set(true);
    let result = s.detail("x").unwrap().read();
    h.cancelled.set(false);
    s.finish(result);
    assert_eq!(s.error.as_deref(), Some("Aborted"));
    assert!(h.calls.borrow().is_empty());
    *h.response.borrow_mut() = Err(Error::Cancelled);
    s.finish(s.detail("x").unwrap().read());
    assert_eq!(s.error.as_deref(), Some("Aborted"));
    h.respond(json!([row("x", "p", "confirmed")]));
    let result = s.list("p").unwrap().read();
    h.cancelled.set(true);
    s.finish(result);
    assert!(s.items().is_empty());
    h.cancelled.set(false);
    let mut absent = Collection::new(Visits {
        host: &h,
        origin: Origin::Configured,
        session: Session::Absent,
        platform: Platform::Other,
    });
    absent.finish(absent.detail("x").unwrap().read());
    assert_eq!(
        absent.error.as_deref(),
        Some("Missing access token. Please sign in again.")
    );
}

#[test]
fn removal() {
    let h = Screen::new();
    let mut s = h.state();
    let a = row("a", "p", "confirmed");
    load(&mut s, &h, "p", vec![a.clone()]);
    load(&mut s, &h, "q", vec![row("b", "q", "confirmed")]);
    s.save_draft("a", draft("a"));
    s.save_draft("b", draft("b"));
    h.respond(json!([a]));
    let late = s.list("p").unwrap().read();
    h.respond(a);
    let detail = s.detail("a").unwrap().read();
    h.respond(row("unknown", "p", "confirmed"));
    let unknown = s.detail("unknown").unwrap().read();
    s.companion_removed("p");
    s.finish(late);
    s.finish(detail);
    s.finish(unknown);
    assert_eq!(s.items().len(), 1);
    assert_eq!(s.items()[0]["id"], "b");
    assert!(!s.load("p").unwrap().hydrated);
    assert!(s.load("q").unwrap().hydrated);
    assert!(s.list("p").is_none() && s.detail("a").is_none());
    s.save_draft("a", draft("late"));
    assert!(!s.drafts().contains_key("a") && s.drafts().contains_key("b"));
}

#[test]
fn ownership() {
    let h = Screen::new();
    let mut s = h.state();
    h.respond(json!([row("a", "p", "confirmed")]));
    let late = s.list("p").unwrap().read();
    s.save_draft("a", draft("private"));
    let pending = s.detail("a").unwrap();
    s.reset();
    s.finish(late);
    s.finish(pending.read());
    assert!(s.items().is_empty() && s.drafts().is_empty() && s.load("p").is_none());
    assert!(!s.loading && s.error.is_none());
    assert_eq!(h.calls.borrow().len(), 1);
    let another = Screen::new();
    let mut other = another.state();
    h.respond(row("x", "p", "confirmed"));
    other.finish(s.detail("x").unwrap().read());
    assert!(other.items().is_empty());
}
