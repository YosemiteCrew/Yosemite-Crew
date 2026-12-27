use serde_json::{Value as V, json};
use std::cell::{Cell, RefCell};
use yc_mobile::visits::{state::*, *};

struct Screen {
    access: Cell<Access>,
    cancelled: Cell<bool>,
    checks: Cell<usize>,
    calls: RefCell<Vec<V>>,
    response: RefCell<Result<V, Error>>,
}
impl Screen {
    fn new(response: V) -> Self {
        Self {
            access: Cell::new(Access::Active),
            cancelled: Cell::new(false),
            checks: Cell::new(0),
            calls: RefCell::default(),
            response: RefCell::new(Ok(response)),
        }
    }
    fn state(&self) -> FeedbackState<'_, Self> {
        FeedbackState::new(Visits {
            host: self,
            origin: Origin::Configured,
            session: Session::Present,
            platform: Platform::Other,
        })
    }
}
impl Calendar for Screen {
    fn in_device_time(&self, _: &str) -> Option<LocalTime> {
        unreachable!()
    }
    fn utc_slot(&self, _: &str, _: &str) -> Option<String> {
        unreachable!()
    }
    fn now_iso(&self) -> String {
        unreachable!()
    }
}
impl Host for Screen {
    fn read(&self, _: Request<'_>) -> Result<V, Error> {
        unreachable!()
    }
    fn convert(&self, _: FhirAppointment<'_>) -> Result<Converted, ConversionError> {
        unreachable!()
    }
    fn media(&self, _: Media<'_>) -> Option<String> {
        unreachable!()
    }
}
impl FeedbackSession for Screen {
    fn fresh_access(&self) -> Access {
        self.checks.set(self.checks.get() + 1);
        self.access.get()
    }
    fn cancelled(&self) -> bool {
        self.cancelled.get()
    }
}
impl FeedbackHost for Screen {
    fn authenticated_feedback_once(
        &self,
        origin: Origin,
        path: &str,
        method: FeedbackMethod,
    ) -> Result<Option<V>, Error> {
        assert!(origin == Origin::Configured);
        let call = match method {
            FeedbackMethod::Get => json!(["GET", path]),
            FeedbackMethod::Post(body) => json!(["POST", path, body]),
            FeedbackMethod::Put(_) => unreachable!(),
        };
        self.calls.borrow_mut().push(call);
        self.response.replace(Err(Error::Network)).map(Some)
    }
}

#[test]
fn organisation() {
    let host = Screen::new(json!({"data":{"hasRated":{"isRated":false,"rating":4,"review":"ok"}}}));
    let mut s = host.state();
    assert!(s.organisation(None).is_none());
    assert!(s.organisation(Some("")).is_none());
    let id = Some("a/b");
    let pending = s.organisation(id).unwrap();
    assert_eq!(s.organisations()["a/b"], json!({"loading":true}));
    assert!(s.organisation(id).is_none());
    assert_eq!(host.checks.get(), 0);
    let response = pending.read();
    assert_eq!(s.organisations()["a/b"], json!({"loading":true}));
    assert_eq!(
        *host.calls.borrow(),
        [json!(["GET", "/v1/organisation-rating/a%2Fb/is-rated"])]
    );
    s.finish(response);
    assert_eq!(
        s.organisations()["a/b"],
        json!({"loading":false,"isRated":true,"rating":4,"review":"ok"})
    );
    assert!(s.organisation(id).is_none());
    let fail = s.organisation(Some("other")).unwrap();
    s.finish(fail.read());
    assert_eq!(
        s.organisations()["other"],
        json!({"loading":false,"isRated":false})
    );
    assert!(s.organisation(Some("other")).is_none());
}

#[test]
fn batch() {
    let host = Screen::new(
        json!({"feedbackByAppointment":{"a":{"rating":0,"isRated":1,"review":"","practitionerName":"É"},"extra":null}}),
    );
    let mut s = host.state();
    assert!(s.appointments(&[None, Some("")], true).is_none());
    let pending = s
        .appointments(&[Some("a"), Some("a"), None, Some("b")], false)
        .unwrap();
    assert_eq!(s.practitioners().len(), 2);
    assert!(s.appointments(&[Some("a")], true).is_none());
    let response = pending.read();
    assert_eq!(
        s.practitioners()["b"],
        json!({"isRated":false,"loading":true})
    );
    assert_eq!(
        *host.calls.borrow(),
        [json!([
            "POST",
            "/v1/organisation-rating/practitioner-feedback/batch",
            {}
        ])]
    );
    s.finish(response);
    assert_eq!(
        s.practitioners()["a"],
        json!({"isRated":true,"loading":false,"loadError":false,"rating":0,"review":"","practitionerName":"É"})
    );
    assert_eq!(
        s.practitioners()["b"],
        json!({"isRated":false,"loading":false,"loadError":true})
    );
    assert_eq!(
        s.practitioners()["extra"],
        json!({"isRated":false,"rating":null,"review":null,"practitionerName":null,"loading":false,"loadError":false})
    );
    assert!(s.appointments(&[Some("extra"), Some("b")], false).is_none());
}

#[test]
fn retry() {
    let host = Screen::new(V::Null);
    let mut s = host.state();
    let ids = [Some("x")];
    let request = s.appointments(&ids, false).unwrap();
    s.finish(request.read());
    assert_eq!(s.practitioners()["x"]["loadError"], true);
    assert!(s.appointments(&ids, false).is_none());
    let retry = s.appointments(&ids, true).unwrap();
    assert_eq!(
        s.practitioners()["x"],
        json!({"isRated":false,"loading":true})
    );
    *host.response.borrow_mut() =
        Ok(json!({"feedbackByAppointment":{"x":{"isRated":true,"rating":5}}}));
    s.finish(retry.read());
    assert_eq!(s.practitioners()["x"]["loadError"], false);
    assert_eq!(s.practitioners()["x"]["rating"], 5);
    let refresh = s.appointments(&ids, true).unwrap();
    assert_eq!(
        s.practitioners()["x"],
        json!({"isRated":false,"loading":true})
    );
    s.finish(refresh.read());
    assert_eq!(s.practitioners()["x"]["loadError"], true);
}

#[test]
fn denied() {
    for access in [Access::Missing, Access::Expired, Access::Unavailable] {
        let host = Screen::new(json!({}));
        host.access.set(access);
        let mut s = host.state();
        let org = s.organisation(Some("o")).unwrap();
        let batch = s.appointments(&[Some("a")], false).unwrap();
        s.finish(org.read());
        s.finish(batch.read());
        assert_eq!(host.checks.get(), 2);
        assert!(host.calls.borrow().is_empty());
        assert_eq!(
            s.organisations()["o"],
            json!({"loading":false,"isRated":false})
        );
        assert_eq!(
            s.practitioners()["a"],
            json!({"loading":false,"isRated":false,"loadError":true})
        );
    }
}

#[test]
fn concurrent() {
    let host = Screen::new(json!({"feedbackByAppointment":{"a":{"rating":2}}}));
    let mut s = host.state();
    let first = s.appointments(&[Some("a")], false).unwrap().read();
    let second = s.appointments(&[Some("a"), Some("b")], true).unwrap();
    *host.response.borrow_mut() =
        Ok(json!({"feedbackByAppointment":{"a":{"rating":5},"b":{"rating":4}}}));
    s.finish(second.read());
    assert_eq!(s.practitioners()["a"]["rating"], 5);
    s.finish(first);
    assert_eq!(s.practitioners()["a"]["rating"], 2);
    assert_eq!(s.practitioners()["b"]["rating"], 4);
}

#[test]
fn disposal() {
    let old = Screen::new(json!({"isRated":true,"review":"previous"}));
    let mut s = old.state();
    let response = s.organisation(Some("o")).unwrap().read();
    let pending = s.appointments(&[Some("a")], false).unwrap();
    drop(s);
    let current = Screen::new(json!({}));
    let mut s = current.state();
    s.finish(response);
    s.finish(pending.read());
    assert_eq!(old.checks.get(), 1);
    assert!(s.organisations().is_empty() && s.practitioners().is_empty());
}

#[test]
fn cancellation() {
    let host = Screen::new(json!({"isRated":true,"rating":4}));
    let mut s = host.state();
    let ready = s.organisation(Some("o")).unwrap().read();
    host.cancelled.set(true);
    s.finish(ready);
    assert_eq!(
        s.organisations()["o"],
        json!({"isRated":false,"loading":false})
    );
    let pending = s.appointments(&[Some("a")], false).unwrap();
    s.finish(pending.read());
    assert_eq!(host.checks.get(), 1);
    assert_eq!(s.practitioners()["a"]["loadError"], true);
}
