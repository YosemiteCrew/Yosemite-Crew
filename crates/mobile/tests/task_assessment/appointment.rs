use super::{App, Response, Value, json, ready};
use std::cell::{Cell, RefCell};
use yc_mobile::{
    task_record::collection::{
        self as tasks,
        preview::assessment::{Booking, appointment::*},
    },
    visits::{
        self,
        collection::{booking::*, *},
        state::Access,
        *,
    },
};

pub(super) struct Fixture {
    page: visits::businesses::Page,
    slots: Vec<Value>,
    people: Value,
    wire: RefCell<Vec<Value>>,
    reply: RefCell<Option<Value>>,
    change: Cell<bool>,
    stale: Cell<bool>,
    removed: Cell<bool>,
    details: bool,
    direct: bool,
    post_failure: Option<u16>,
}

impl Default for Fixture {
    fn default() -> Self {
        Self {
            page: visits::businesses::Page::default(),
            slots: vec![
                json!({"startTimeUtc":"2026-03-10T07:15:00Z","endTimeUtc":"2026-03-10T07:45:00Z","startTimeLocal":"08:15","endTimeLocal":"08:45","vetIds":["","vet"]}),
            ],
            people: json!({"user":{"id":"parent","firstName":"Chris"},"companions":[{"id":"pet","name":"Rain","category":"cat"}],"employees":[{"id":"vet","name":"Doctor"},{"id":"other","name":"Team"}],"files":[{"key":"pet/file.png","name":"rn_image_picker_lib_temp2","type":"image/png"},{"key":"pet/f","name":"notes.pdf"}]}),
            wire: RefCell::default(),
            reply: RefCell::new(Some(
                json!({"id":"appt","serviceType":[{"coding":[{"code":"visit"}]}],"participant":[{"actor":{"reference":"Patient/pet"}},{"actor":{"reference":"Organization/one"}}]}),
            )),
            change: Cell::default(),
            stale: Cell::default(),
            removed: Cell::default(),
            details: true,
            direct: false,
            post_failure: None,
        }
    }
}

impl Calendar for App {
    fn in_device_time(&self, _: &str) -> Option<LocalTime> {
        None
    }
    fn utc_slot(&self, _: &str, _: &str) -> Option<String> {
        None
    }
    fn now_iso(&self) -> String {
        "2026-03-08T12:15:00.000Z".into()
    }
}
impl visits::Host for App {
    fn read(&self, _: Request<'_>) -> Result<Value, Error> {
        unreachable!()
    }
    fn media(&self, _: Media<'_>) -> Option<String> {
        None
    }
}
impl CollectionHost for App {
    fn fresh_access(&self) -> Access {
        Access::Active
    }
    fn cancelled(&self) -> bool {
        false
    }
    fn now_ms(&self) -> i64 {
        1772972100000
    }
    fn message(&self, _: Error) -> Option<String> {
        None
    }
}
impl ChangeHost for App {
    fn pms_origin(&self) -> Option<Origin> {
        None
    }
    fn patch_once(&self, _: AppointmentPatch<'_>) -> Result<Value, Error> {
        unreachable!()
    }
}
impl BookingHost for App {
    fn current(&self) -> bool {
        !self.visits.stale.get()
    }
    fn directory(&self) -> Directory<'_> {
        let p = &self.visits.people;
        Directory {
            companions: p["companions"].as_array().unwrap(),
            employees: p["employees"].as_array().unwrap(),
            user: &p["user"],
        }
    }
    fn post_once(&self, r: BookingPost) -> Result<Value, Error> {
        self.visits.wire.borrow_mut().push(r.body().clone());
        if self.visits.change.get() {
            self.tasks.borrow_mut().reset();
            self.seed(super::TOOL, "me");
        }
        if let Some(code) = self.visits.post_failure {
            return Err(Error::Http(code));
        }
        let row = self.visits.reply.take().ok_or(Error::Network)?;
        if self.visits.direct {
            return Ok(json!({"message":"Appointment created","data":row}));
        }
        Ok(json!({"data":{"appointment":row,"invoice":{"id":"display"}}}))
    }
    fn invoice_display(&self, invoice: &Value) -> Result<DisplayMetadata, Error> {
        Ok(DisplayMetadata {
            invoice: invoice.clone(),
            intent: Value::Null,
        })
    }
}
impl AppointmentHost for App {
    fn tasks(&self) -> &RefCell<tasks::Collection> {
        &self.tasks
    }
    fn offer(&self, _: &str, _: &str, date: &str) -> Option<Offer<'_>> {
        if self.visits.removed.get() {
            self.tasks.borrow_mut().reset()
        }
        (date == "2026-03-10").then(|| Offer {
            service: self.visits.details.then(|| {
                self.visits
                    .page
                    .services
                    .first()
                    .unwrap_or(&self.services[0])
            }),
            windows: &self.visits.slots,
        })
    }
    fn upload(&self, pet: &str, key: &str) -> Option<&Value> {
        assert_eq!(pet, "pet");
        self.visits.people["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["key"] == key)
    }
}
impl App {
    fn visits(&self) -> Collection<'_, Self> {
        Collection::new(Visits {
            host: self,
            origin: Origin::Configured,
            session: Session::Present,
            platform: Platform::Other,
        })
    }
    fn booking(&self) -> Booking<'_> {
        let b = ready(self.answered().submit(self)).unwrap();
        self.response.set(Response::Body(
            json!({"id":"saved","taskId":"item","evaluationAppointmentId":"appt"}),
        ));
        b
    }
    fn selection(&self) -> Selection<'_> {
        Selection {
            companion: "pet",
            date: "2026-03-10",
            window: &self.visits.slots[0],
            business_terms: true,
            app_terms: true,
            emergency: false,
            concern: "Follow up",
            uploads: &[],
        }
    }
}
#[test]
fn booking_saves_the_visit_then_links_the_confirmed_submission() {
    let app = App::new();
    let mut list = app.visits();
    let mut form = app.booking();
    let receipt = ready(form.schedule(&mut list, &app.selection())).unwrap();
    let wire = app.visits.wire.borrow();
    assert_eq!(wire.len(), 1);
    assert_eq!(wire[0]["resourceType"], "Appointment");
    assert_eq!(wire[0]["start"], "2026-03-10T07:15:00Z");
    assert_eq!(wire[0]["end"], "2026-03-10T07:45:00Z");
    assert!(
        wire[0]["participant"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["actor"]["reference"] == "Practitioner/vet"),
        "{}",
        wire[0]
    );
    assert!(receipt.linked);
    assert_eq!(list.items()[0]["id"], "appt");
    assert_eq!(list.display_rows()[0]["id"], "display");
    assert_eq!(
        receipt.invoice_params(),
        json!({"appointmentId":"appt","companionId":"pet","invoice":{"id":"display"},"paymentIntent":null})
    );
    assert_eq!(
        app.writes.borrow()[1],
        (
            "/v1/observation-tools/mobile/submissions/saved/link-appointment".into(),
            json!({"appointmentId":"appt"})
        )
    );
}

#[test]
fn same_visit_remains_available_when_the_link_cannot_be_confirmed() {
    for condition in [
        Response::Interrupted,
        Response::Rejected,
        Response::Body(json!({"id":"else","taskId":"item","evaluationAppointmentId":"appt"})),
        Response::Body(json!({"id":"saved","taskId":"else","evaluationAppointmentId":"appt"})),
        Response::Body(json!({"id":"saved","taskId":"item","evaluationAppointmentId":"else"})),
    ] {
        let app = App::new();
        let mut list = app.visits();
        let mut form = app.booking();
        app.response.set(condition);
        let receipt = ready(form.schedule(&mut list, &app.selection())).unwrap();
        assert!(!receipt.linked);
        assert_eq!(receipt.invoice_params()["invoice"]["id"], "display");
        assert_eq!(list.items()[0]["id"], "appt");
        assert_eq!(
            ready(form.schedule(&mut list, &app.selection())).err(),
            Some(Failure::Unavailable)
        );
        assert_eq!(app.visits.wire.borrow().len(), 1);
        assert_eq!(app.writes.borrow().len(), 2);
    }
}

#[test]
fn both_agreements_are_needed_but_can_be_confirmed_later() {
    let app = App::new();
    let mut list = app.visits();
    let mut form = app.booking();
    for (app_terms, business_terms) in [(true, false), (false, true), (false, false)] {
        let choice = Selection {
            business_terms,
            app_terms,
            ..app.selection()
        };
        assert_eq!(
            ready(form.schedule(&mut list, &choice)).err(),
            Some(Failure::Agreements)
        );
    }
    assert!(app.visits.wire.borrow().is_empty());
    assert!(
        ready(form.schedule(&mut list, &app.selection()))
            .unwrap()
            .linked
    );
}

#[test]
fn booking_never_moves_to_another_pet_or_account() {
    let app = App::new();
    let other = App::new();
    let mut list = app.visits();
    let mut form = app.booking();
    let choice = Selection {
        companion: "second",
        ..app.selection()
    };
    assert_eq!(
        ready(form.schedule(&mut list, &choice)).err(),
        Some(Failure::Unavailable)
    );
    assert_eq!(
        ready(form.schedule(&mut other.visits(), &app.selection())).err(),
        Some(Failure::Unavailable)
    );
    app.seed(super::TOOL, "new");
    assert_eq!(
        ready(form.schedule(&mut list, &app.selection())).err(),
        Some(Failure::Unavailable)
    );
    app.seed(super::TOOL, "me");
    app.visits.stale.set(true);
    assert_eq!(
        ready(form.schedule(&mut list, &app.selection())).err(),
        Some(Failure::Unavailable)
    );
    assert!(other.visits.wire.borrow().is_empty());
    assert!(app.visits.wire.borrow().is_empty());
}

#[test]
fn withdrawn_service_or_a_reset_during_selection_never_reaches_transport() {
    let app = App::new();
    let mut list = app.visits();
    let mut form = app.booking();
    let unavailable = Selection {
        date: "2026-03-11",
        ..app.selection()
    };
    assert_eq!(
        ready(form.schedule(&mut list, &unavailable)).err(),
        Some(Failure::Unavailable)
    );
    app.offered.set(false);
    assert_eq!(
        ready(form.schedule(&mut list, &app.selection())).err(),
        Some(Failure::Unavailable)
    );
    app.offered.set(true);
    app.visits.removed.set(true);
    assert_eq!(
        ready(form.schedule(&mut list, &app.selection())).err(),
        Some(Failure::Unavailable)
    );
    assert!(app.visits.wire.borrow().is_empty());
}

#[test]
fn changed_withdrawn_or_ambiguous_time_windows_need_a_new_selection() {
    let mut app = App::new();
    let previous = app.visits.slots[0].clone();
    app.visits.slots[0]["vetIds"] = json!(["other"]);
    let mut form = app.booking();
    let old = Selection {
        window: &previous,
        ..app.selection()
    };
    assert_eq!(
        ready(form.schedule(&mut app.visits(), &old)).err(),
        Some(Failure::Slot)
    );
    assert!(app.visits.wire.borrow().is_empty());
    for kind in [
        "withdrawn",
        "duplicate",
        "missing",
        "invalid",
        "reversed",
        "zero",
    ] {
        let mut app = App::new();
        let key = "endTimeUtc";
        match kind {
            "withdrawn" => app.visits.slots[0]["isAvailable"] = json!(false),
            "duplicate" => app.visits.slots.push(previous.clone()),
            "missing" => app.visits.slots[0][key] = Value::Null,
            "invalid" => app.visits.slots[0]["startTimeUtc"] = json!("tomorrow"),
            "reversed" => app.visits.slots[0][key] = json!("2026-03-10T07:00:00Z"),
            _ => app.visits.slots[0][key] = previous["startTimeUtc"].clone(),
        }
        let mut form = app.booking();
        assert_eq!(
            ready(form.schedule(&mut app.visits(), &app.selection())).err(),
            Some(Failure::Slot)
        );
        assert!(app.visits.wire.borrow().is_empty());
    }
}

#[test]
fn a_service_default_and_confirmed_upload_names_reach_the_visit() {
    let mut app = App::new();
    app.visits.slots[0]["vetIds"] = json!([]);
    app.services[0]["defaultEmployeeId"] = json!("other");
    app.services[0]["productItemId"] = json!("sku");
    app.services[0]["appointmentKinds"] = json!(["day"]);
    app.visits.reply.get_mut().as_mut().unwrap()["serviceType"][0]["coding"][0]["code"] =
        json!("sku");
    let mut list = app.visits();
    let mut form = app.booking();
    let bad = Selection {
        uploads: &["elsewhere"],
        ..app.selection()
    };
    assert_eq!(
        ready(form.schedule(&mut list, &bad)).err(),
        Some(Failure::Attachment)
    );
    assert!(app.visits.wire.borrow().is_empty());
    let yes = Selection {
        uploads: &["pet/file.png", "pet/f"],
        ..app.selection()
    };
    let receipt = ready(form.schedule(&mut list, &yes)).unwrap();
    assert!(receipt.linked);
    let out = app.visits.wire.borrow()[0].to_string();
    for text in [
        "Practitioner/other",
        "file.png",
        "notes.pdf",
        "image/png",
        "sku",
    ] {
        assert!(out.contains(text), "{text} missing in {out}");
    }
    assert!(!out.contains("rn_image_picker_lib_temp"));
}

#[test]
fn mismatched_confirmation_is_not_saved_in_the_visit_list() {
    for (path, value) in [
        ("/id", "missing/path"),
        ("/serviceType/0/coding/0/code", "wrong"),
        ("/participant/0/actor/reference", "Patient/other"),
        ("/participant/1/actor/reference", "Organization/other"),
    ] {
        let mut app = App::new();
        *app.visits
            .reply
            .get_mut()
            .as_mut()
            .unwrap()
            .pointer_mut(path)
            .unwrap() = json!(value);
        let mut list = app.visits();
        let mut form = app.booking();
        assert_eq!(
            ready(form.schedule(&mut list, &app.selection())).err(),
            Some(Failure::Unconfirmed("Unable to confirm appointment".into()))
        );
        assert!(list.items().is_empty() && list.display_rows().is_empty());
        assert_eq!(app.writes.borrow().len(), 1);
    }
}

#[test]
fn lost_creation_response_does_not_send_a_second_request() {
    let app = App::new();
    app.visits.reply.take();
    let mut list = app.visits();
    let mut form = app.booking();
    assert!(matches!(
        ready(form.schedule(&mut list, &app.selection())),
        Err(Failure::Unconfirmed(_))
    ));
    assert_eq!(
        ready(form.schedule(&mut list, &app.selection())).err(),
        Some(Failure::Unavailable)
    );
    assert_eq!(app.visits.wire.borrow().len(), 1);
    assert_eq!(app.writes.borrow().len(), 1);
}

#[test]
fn account_replacement_during_creation_or_linking_never_opens_an_invoice() {
    for before_link in [false, true] {
        let app = App::new();
        let mut list = app.visits();
        let mut form = app.booking();
        app.visits.change.set(before_link);
        app.response.set(Response::Switched);
        let error = ready(form.schedule(&mut list, &app.selection())).err();
        if before_link {
            assert!(matches!(error, Some(Failure::Unconfirmed(_))));
            assert!(list.items().is_empty());
            assert_eq!(app.writes.borrow().len(), 1);
        } else {
            assert_eq!(error, Some(Failure::Unavailable));
            assert_eq!(app.writes.borrow().len(), 2);
        }
    }
}

#[test]
fn cancelling_the_link_request_keeps_the_visit_without_rebooking() {
    use std::task::{Context, Poll, Waker};
    let app = App::new();
    let mut list = app.visits();
    let mut form = app.booking();
    app.response.set(Response::Waiting);
    let choice = app.selection();
    {
        let pending = std::pin::pin!(form.schedule(&mut list, &choice));
        assert!(matches!(
            pending.poll(&mut Context::from_waker(Waker::noop())),
            Poll::Pending
        ));
    }
    assert_eq!(list.items()[0]["id"], "appt");
    assert_eq!(
        ready(form.schedule(&mut list, &choice)).err(),
        Some(Failure::Unavailable)
    );
    assert_eq!(app.visits.wire.borrow().len(), 1);
    assert_eq!(app.writes.borrow().len(), 2);
}

#[test]
fn fallback_uses_only_the_confirmed_service_without_cached_price_details() {
    let mut app = App::new();
    app.visits.details = false;
    app.services[0]["productItemId"] = json!("unavailable");
    let mut form = app.booking();
    let mut list = app.visits();
    app.offered.set(false);
    assert_eq!(
        ready(form.schedule(&mut list, &app.selection())).err(),
        Some(Failure::Unavailable)
    );
    assert!(app.visits.wire.borrow().is_empty());
    app.offered.set(true);
    let next = ready(form.schedule(&mut list, &app.selection())).unwrap();
    assert!(next.linked);
    let wire = app.visits.wire.borrow();
    assert_eq!(wire[0]["serviceType"][0]["coding"][0]["code"], "visit");
    assert!(!wire[0].to_string().contains("unavailable"));
}

#[path = "appointment/form.rs"]
mod form;
