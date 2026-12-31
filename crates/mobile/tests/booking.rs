use serde_json::{Value as V, json};
use std::cell::{Cell, RefCell};
use yc_mobile::visits::{
    collection::{booking::*, *},
    state::Access,
    *,
};

struct Screen {
    access: Cell<Access>,
    cancelled: Cell<bool>,
    calls: RefCell<Vec<V>>,
    context: V,
    model: RefCell<V>,
    phase: Cell<u8>,
    active: Cell<bool>,
    response: RefCell<Result<V, Error>>,
}
impl Screen {
    fn new() -> Self {
        Self {
            access: Cell::new(Access::Active),
            cancelled: Cell::new(false),
            calls: RefCell::default(),
            context: V::Null,
            model: RefCell::default(),
            phase: Cell::new(0),
            active: Cell::new(true),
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
    fn read(&self, _: Request<'_>) -> Result<V, Error> {
        unreachable!()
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
impl ChangeHost for Screen {
    fn pms_origin(&self) -> Option<Origin> {
        Some(Origin::Localhost)
    }
    fn patch_once(&self, r: AppointmentPatch<'_>) -> Result<V, Error> {
        assert!(r.origin == Origin::Localhost);
        self.calls
            .borrow_mut()
            .push(json!(["PATCH", r.path(), r.body()]));
        self.response.replace(Err(Error::Network))
    }
}
const TIMES: [&str; 5] = [
    "2026-03-01T23:50:00.000Z",
    "2026-03-02T00:05:00.000Z",
    "2026-03-01T23:55:30.000Z",
    "2026-03-01T23:55:00.000Z",
    "2026-03-01T23:55:29.999Z",
];
const MS: [i64; 5] = [0, 900000, 330000, 300000, 329999];
impl BookingHost for Screen {
    fn current(&self) -> bool {
        self.active.get()
    }
    fn directory(&self) -> Directory<'_> {
        Directory {
            companions: self.context["companions"]
                .as_array()
                .map_or(&[], Vec::as_slice),
            employees: self.context["employees"]
                .as_array()
                .map_or(&[], Vec::as_slice),
            user: &self.context["user"],
        }
    }
    fn parse_ms(&self, s: &str) -> Option<i64> {
        TIMES
            .iter()
            .position(|t| *t == s || t.replace(".000", "") == s)
            .map(|i| MS[i])
    }
    fn iso(&self, ms: i64) -> Option<String> {
        MS.iter().position(|v| *v == ms).map(|i| TIMES[i].into())
    }
    fn to_fhir(&self, m: AppointmentModel) -> Result<Fhir, Error> {
        self.model.replace(m.0);
        match self.phase.get() {
            1 => self.active.set(false),
            2 => return Ok(Fhir(V::Null)),
            3 => return Err(Error::Http(503)),
            _ => {}
        }
        Ok(Fhir(
            json!({"participant":[{"actor":{"reference":"RelatedPerson/r"}},{"actor":{"reference":"Patient/p"}},{}]}),
        ))
    }
    fn post_once(&self, r: BookingPost) -> Result<V, Error> {
        assert!(r.origin == Origin::Localhost);
        self.calls
            .borrow_mut()
            .push(json!(["POST", BookingPost::PATH, r.body()]));
        if self.phase.get() == 4 {
            self.active.set(false);
        }
        self.response.replace(Err(Error::Network))
    }
    fn invoice_display(&self, v: &V) -> Result<DisplayMetadata, Error> {
        Ok(DisplayMetadata {
            invoice: v.clone(),
            intent: v["mapped"].clone(),
        })
    }
}
fn input() -> V {
    json!({"date":"2026-03-01","startTime":"23:50",
        "businessId":"b","companionId":"p","serviceId":"s","serviceName":"Visit"})
}
fn send(c: &mut Collection<Screen>, change: Change<'_>) -> ChangeResult {
    let t = c.begin_change(change);
    c.send_change(t)
}
fn run(c: &mut Collection<Screen>, change: Change<'_>) -> Result<Changed, String> {
    let d = send(c, change);
    c.finish_change(d)
}
fn shift() -> Change<'static> {
    Change::Reschedule(
        "a/b",
        Reschedule {
            start_time: TIMES[0],
            end_time: TIMES[1],
            is_emergency: true,
            concern: "new",
        },
    )
}

#[test]
fn default_visit_crosses_midnight() {
    let h = Screen::new();
    let mut c = h.state();
    c.error = Some("old".into());
    let p = input();
    let pending = c.begin_change(Change::Create(&p));
    assert!(c.loading && c.error.is_none());
    h.respond(row("a", "p", "confirmed"));
    let done = c.send_change(pending);
    assert!(c.items().is_empty());
    let m = h.model.borrow();
    assert_eq!(m["durationMinutes"], 15);
    assert_eq!(m["endTime"], TIMES[1]);
    assert_eq!(m["appointmentDate"], TIMES[0]);
    assert_eq!(m["appointmentType"]["id"], "s");
    assert_eq!(m["patient"]["parent"], json!({"id":"","name":""}));
    assert!(m.get("lead").is_none() && m.get("attachments").is_none());
    assert_eq!(
        h.calls.borrow()[0],
        json!(["POST","/fhir/v1/appointment/mobile",{"participant":[{"actor":{"reference":"Patient/p"}},{}]}])
    );
    let result = c.finish_change(done).unwrap();
    assert_eq!(result.appointment["status"], "CONFIRMED");
    assert!(!c.loading && c.load("p").unwrap().hydrated);
    assert_eq!(c.load("p").unwrap().last_loaded_at, None);
}
#[test]
fn directory_and_overrides() {
    let mut h = Screen::new();
    h.context = json!({"user":{"parentId":"r","id":"u","firstName":" A","lastName":"B "},
        "companions":[{"id":"p","category":"cat","name":"C","breed":{"breedName":"D"}}],
        "employees":[{"id":"e","name":" E "}]});
    let mut c = h.state();
    let mut p = input();
    p.as_object_mut().unwrap().extend(
        json!({"startTimeUtc":"2026-03-01T23:50:00Z","endTimeUtc":TIMES[2],
        "employeeId":" e ","employeeName":" ",
        "productItemId":"prod","specialityName":"dept",
        "appointmentKinds":["x","y"],"emergency":true,"concern":"a",
        "attachments":[{},{"key":"k","name":null},{"key":"v","contentType":"t","name":""}]})
        .as_object()
        .unwrap()
        .clone(),
    );
    h.respond(row("a", "p", "requested"));
    run(&mut c, Change::Create(&p)).unwrap();
    let m = h.model.borrow();
    assert_eq!(
        m["patient"],
        json!({"id":"p","name":"C","species":"Cat","breed":"D","parent":{"id":"r","name":"A B"}})
    );
    assert_eq!(m["patient"], m["companion"]);
    assert_eq!(m["lead"], json!({"id":"e","name":"E"}));
    assert_eq!(m["appointmentType"]["id"], "prod");
    assert_eq!(m["appointmentKind"], "x");
    assert_eq!(m["durationMinutes"], 6);
    assert_eq!(
        m["attachments"],
        json!([{"key":"k","name":"k"},{"key":"v","name":"","contentType":"t"}])
    );
    let calls = h.calls.borrow();
    let body = &calls[0][2];
    assert_eq!(body["participant"].as_array().unwrap().len(), 3);
    assert_eq!(body["start"], p["startTimeUtc"]);
    assert_eq!(body["end"], TIMES[2]);
}
#[test]
fn duration_bounds_and_invalid_dates() {
    let mut h = Screen::new();
    h.context = json!({"user":{"id":"u","email":"alias"}});
    let mut c = h.state();
    let mut p = input();
    p["endTime"] = json!("23:55");
    for (end, minutes) in [(V::Null, 5), (json!(TIMES[4]), 5), (json!(TIMES[0]), 1)] {
        p["endTimeUtc"] = end;
        h.respond(row("a", "p", "requested"));
        run(&mut c, Change::Create(&p)).unwrap();
        assert_eq!(h.model.borrow()["durationMinutes"], minutes);
        assert_eq!(h.model.borrow()["patient"]["parent"]["name"], "alias");
    }
    p["startTimeUtc"] = json!("");
    assert_eq!(
        run(&mut c, Change::Create(&p)).err().unwrap(),
        "Invalid time value"
    );
    assert_eq!(h.calls.borrow().len(), 3);
}
#[test]
fn failed_changes_are_single_attempt() {
    let h = Screen::new();
    let mut c = h.state();
    for (phase, msg) in [
        (2, "Unable to create appointment"),
        (3, "offline"),
        (0, "Unable to create appointment"),
    ] {
        h.phase.set(phase);
        assert_eq!(run(&mut c, Change::Create(&input())).err().unwrap(), msg);
        assert!(!c.loading && c.error.as_deref() == Some(msg));
    }
    assert_eq!(h.calls.borrow().len(), 1);
    assert_eq!(
        run(&mut c, shift()).err().unwrap(),
        "Unable to reschedule appointment"
    );
    assert_eq!(
        run(&mut c, Change::Cancel("a")).err().unwrap(),
        "Unable to cancel appointment"
    );
    assert_eq!(h.calls.borrow().len(), 3);
    assert!(c.items().is_empty() && c.load("p").is_none());
}
#[test]
fn fresh_access_before_conversion() {
    let h = Screen::new();
    let mut c = h.state();
    for (access, msg) in [
        (
            Access::Missing,
            "Missing access token. Please sign in again.",
        ),
        (
            Access::Expired,
            "Your session expired. Please sign in again.",
        ),
        (Access::Unavailable, "Unable to create appointment"),
    ] {
        h.access.set(access);
        assert_eq!(run(&mut c, Change::Create(&input())).err().unwrap(), msg);
    }
    h.access.set(Access::Active);
    let mut absent = Collection::new(Visits {
        host: &h,
        session: Session::Absent,
        platform: Platform::Other,
        origin: Origin::Configured,
    });
    assert!(run(&mut absent, shift()).is_err());
    assert!(h.model.borrow().is_null() && h.calls.borrow().is_empty());
}
#[test]
fn revoked_while_converting_or_sending() {
    for phase in [1, 4] {
        let h = Screen::new();
        let mut c = h.state();
        h.phase.set(phase);
        h.respond(row("a", "p", "confirmed"));
        assert_eq!(
            run(&mut c, Change::Create(&input())).err().unwrap(),
            "Aborted"
        );
        assert_eq!(h.calls.borrow().len(), usize::from(phase == 4));
        assert!(c.items().is_empty());
    }
}
#[test]
fn changes_merge_in_completion_order() {
    let h = Screen::new();
    let mut c = h.state();
    h.respond(json!({"appointment":row("a","p","confirmed")}));
    let earlier = send(&mut c, shift());
    h.respond(row("a", "p", "cancelled"));
    run(&mut c, Change::Cancel("a/b")).unwrap();
    assert_eq!(c.items()[0]["status"], "CANCELLED");
    c.finish_change(earlier).unwrap();
    assert_eq!(c.items().len(), 1);
    assert_eq!(c.items()[0]["status"], "CONFIRMED");
    assert!(!c.loading && c.load("p").is_none());
    assert_eq!(
        json!(*h.calls.borrow()),
        json!([
            ["PATCH","/fhir/v1/appointment/mobile/a%2Fb/reschedule",
                {"startTime":TIMES[0],"endTime":TIMES[1],"isEmergency":true,"concern":"new"}],
            ["PATCH","/fhir/v1/appointment/mobile/a%2Fb/cancel",null]
        ])
    );
}
#[test]
fn reset_and_removal_invalidate_changes() {
    let h = Screen::new();
    let mut c = h.state();
    h.respond(row("a", "p", "requested"));
    let delayed = send(&mut c, Change::Create(&input()));
    c.reset();
    let _pending = c.list("p");
    assert!(c.finish_change(delayed).is_err() && c.loading);
    h.respond(row("a", "p", "requested"));
    run(&mut c, Change::Create(&input())).unwrap();
    h.respond(row("b", "p", "confirmed"));
    let result = send(&mut c, shift());
    c.companion_removed("p");
    assert!(c.finish_change(result).is_err());
    assert!(run(&mut c, Change::Cancel("a")).is_err());
    assert!(run(&mut c, Change::Create(&input())).is_err());
    assert!(c.items().is_empty() && !c.load("p").unwrap().hydrated);
    assert_eq!(h.calls.borrow().len(), 3);
}
#[test]
fn late_completion_after_account_change() {
    let h = Screen::new();
    let mut c = h.state();
    h.respond(row("a", "p", "requested"));
    let done = send(&mut c, Change::Create(&input()));
    h.active.set(false);
    assert!(c.finish_change(done).is_err());
    assert!(c.items().is_empty() && c.load("p").is_none());
}
#[test]
fn inert_display_replaces_pending_metadata() {
    let h = Screen::new();
    let mut c = h.state();
    for (data, id) in [
        (json!({}), "pending-a"),
        (json!({"id":"i","amount":42}), "i"),
        (json!({"paymentIntentId":"i","id":"alias"}), "i"),
    ] {
        h.respond(json!({"appointment":row("a","p","requested"),"paymentIntent":data}));
        run(&mut c, Change::Create(&input())).unwrap();
        assert_eq!(c.display_rows().last().unwrap()["id"], id);
    }
    h.respond(json!({"appointment":row("a","p","confirmed"),
        "invoice":{"id":"v","appointmentId":"a","mapped":{"paymentIntentId":"i"}}}));
    run(&mut c, Change::Create(&input())).unwrap();
    assert_eq!(c.display_rows().len(), 2);
    assert_eq!(c.display_rows()[1]["invoiceNumber"], "v");
    c.companion_removed("p");
    assert!(c.display_rows().is_empty());
}

#[test]
fn older_create_completes_after_rejection() {
    let h = Screen::new();
    let mut c = h.state();
    h.respond(json!({"id":"a"}));
    let first = send(&mut c, Change::Create(&input()));
    assert!(run(&mut c, Change::Create(&input())).is_err());
    c.finish_change(first).unwrap();
    assert_eq!(c.error.as_deref(), Some("Unable to create appointment"));
    assert!(c.load("").unwrap().hydrated);
    assert_eq!(c.items()[0]["id"], "a");
}

#[test]
fn cancelled_before_dispatch() {
    let h = Screen::new();
    let mut c = h.state();
    let t = c.begin_change(shift());
    h.cancelled.set(true);
    let result = c.send_change(t);
    assert!(c.finish_change(result).is_err());
    assert!(h.calls.borrow().is_empty());
}
