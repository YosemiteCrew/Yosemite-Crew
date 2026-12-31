use serde_json::{Value, json};
use yc_mobile::visits::{
    Calendar, ConversionError, Error, FhirAppointment, Host, LocalTime, Media, Origin, Platform,
    Request, Session, Visits, fhir,
};
use yc_shared::appointment::AppointmentClock;

const NOW: &str = "2026-03-29T01:00:00.000Z";
fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/booking.json")).unwrap()
}

struct App(Value);
impl Calendar for App {
    fn in_device_time(&self, _: &str) -> Option<LocalTime> {
        None
    }
    fn utc_slot(&self, _: &str, _: &str) -> Option<String> {
        None
    }
    fn now_iso(&self) -> String {
        NOW.into()
    }
}
impl Host for App {
    fn read(&self, _: Request<'_>) -> Result<Value, Error> {
        Ok(self.0.clone())
    }
    fn media(&self, _: Media<'_>) -> Option<String> {
        None
    }
}

#[test]
fn booking_matches_the_appointment_resource() {
    let clock = AppointmentClock::utc(&|| NOW.parse().unwrap());
    let original = fixture();
    let model = original["data"].clone();
    assert_eq!(
        fhir::booking(model.clone(), &clock).unwrap(),
        original["resource"]
    );
    for key in ["startTime", "endTime"] {
        let mut bad = model.clone();
        bad.as_object_mut().unwrap().remove(key);
        assert_eq!(fhir::booking(bad.clone(), &clock), Err(Error::Malformed));
        bad[key] = json!("invalid");
        assert_eq!(fhir::booking(bad, &clock), Err(Error::Malformed));
    }
    assert_eq!(fhir::booking(json!(false), &clock), Err(Error::Malformed));
}

#[test]
fn the_mobile_mapper_uses_shared_clinician_and_service_details() {
    let mut resource = fixture()["resource"].clone();
    resource["id"] = json!("visit");
    let app = App(resource);
    let data = app.convert(FhirAppointment(&app.0)).ok().unwrap();
    assert_eq!(data.companion_id, None);
    assert_eq!(data.lead_id.as_deref(), Some("doctor"));
    assert_eq!(data.lead_name.as_deref(), Some("Vet"));
    assert_eq!(data.emergency, Some(false));
    assert_eq!(data.service_id.as_deref(), Some("consult"));
    assert_eq!(data.speciality_id.as_deref(), Some("general-care"));
    assert_eq!(data.attachments[0].key.as_deref(), Some("form"));
    assert_eq!(
        data.attachments[0].content_type.as_deref(),
        Some("application/pdf")
    );
    let api = Visits {
        host: &app,
        session: Session::Present,
        platform: Platform::Other,
        origin: Origin::Configured,
    };
    let visit = api.get_appointment("visit").unwrap();
    assert_eq!(visit["companionId"], "pet");
    assert_eq!(visit["specialityId"], "general-care");
    assert_eq!(visit["employeeName"], "Vet");
    assert_eq!(visit["species"], "Dog");
}

#[test]
fn partial_appointments_keep_missing_fields_distinct() {
    let app = App(Value::Null);
    let mut resource = json!({"participant":[]});
    let data = app.convert(FhirAppointment(&resource)).ok().unwrap();
    assert_eq!(data.companion_id, None);
    assert_eq!(data.service_id.as_deref(), Some("general"));
    assert_eq!(data.service_name.as_deref(), Some("General Appointment"));
    assert_eq!(data.emergency, None);
    assert!(data.attachments.is_empty());
    assert_eq!(data.lead_id, None);
    resource["speciality"] = fixture()["resource"]["specialty"].take();
    let data = app.convert(FhirAppointment(&resource)).ok().unwrap();
    assert_eq!(data.speciality_id.as_deref(), Some("general-care"));
    for malformed in [json!({"participant":false}), json!({})] {
        assert!(matches!(
            app.convert(FhirAppointment(&malformed)),
            Err(ConversionError::Unavailable)
        ));
    }
}

use yc_mobile::visits::{
    AppointmentPatch, ChangeHost,
    collection::{
        Collection, CollectionHost,
        booking::{BookingHost, BookingPost, Change, Directory, DisplayMetadata},
    },
    state::Access,
};

impl CollectionHost for App {
    fn fresh_access(&self) -> Access {
        Access::Active
    }
    fn cancelled(&self) -> bool {
        false
    }
    fn now_ms(&self) -> i64 {
        1_774_746_000_000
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
        true
    }
    fn directory(&self) -> Directory<'_> {
        Directory {
            companions: self.0["companions"].as_array().unwrap(),
            employees: &[],
            user: &self.0["user"],
        }
    }
    fn post_once(&self, request: BookingPost) -> Result<Value, Error> {
        assert_eq!(request.body(), &self.0["expected"]);
        let mut response = request.body().clone();
        response["id"] = json!("visit");
        Ok(json!({"data":{"appointment":response}}))
    }
    fn invoice_display(&self, _: &Value) -> Result<DisplayMetadata, Error> {
        Ok(DisplayMetadata::default())
    }
}

#[test]
fn create_posts_shared_resource_and_maps_the_response() {
    let original = fixture();
    for parent in [true, false] {
        let mut expected = original["resource"].clone();
        if !parent {
            expected["participant"].as_array_mut().unwrap().remove(1);
            expected["start"] = original["data"]["startTime"].clone();
            expected["end"] = original["data"]["endTime"].clone();
        }
        let mut input = booking_input();
        input["startTimeUtc"] = expected["start"].clone();
        input["endTimeUtc"] = expected["end"].clone();
        create(parent, expected, input);
    }
}

fn booking_input() -> Value {
    json!({
        "businessId":"practice","companionId":"pet","employeeId":"  doctor ","employeeName":"Vet",
        "serviceId":"consult","serviceName":"Checkup","specialityId":"general-care",
        "specialityName":"General care","date":"2026-03-29","startTime":"03:45","endTime":"04:00",
        "concern":"Routine visit","appointmentKinds":["OUTPATIENT"],
        "attachments":[{"key":"form","name":"Intake","contentType":"application/pdf"}]
    })
}

fn create(parent: bool, expected: Value, input: Value) {
    let app = App(json!({
        "companions":[{"id":"pet","name":"Milo","category":"dog","breed":{"breedName":"Mixed"}}],
        "user":parent.then(|| json!({"id":"owner","firstName":"Parent"})),
        "expected":expected,
    }));
    let mut state = Collection::new(Visits {
        host: &app,
        session: Session::Present,
        platform: Platform::Other,
        origin: Origin::Configured,
    });
    let ticket = state.begin_change(Change::Create(&input));
    let done = state.send_change(ticket);
    let result = state.finish_change(done).unwrap();
    assert_eq!(result.appointment["id"], "visit");
    assert_eq!(state.items()[0]["specialityId"], "general-care");
    assert!(state.load("pet").unwrap().hydrated);
}

#[test]
fn booking_calendar_handles_rollovers_and_rounds_elapsed_time() {
    for (fields, start, end, minutes) in [
        (
            json!({"date":"2024-02-29","startTime":"23:55","endTime":null}),
            "2024-02-29T23:55:00.000Z",
            "2024-03-01T00:10:00.000Z",
            15_i64,
        ),
        (
            json!({"startTimeUtc":"2026-03-29T01:55:00+01:00","endTimeUtc":"2026-03-29T03:00:30+02:00"}),
            "2026-03-29T01:55:00+01:00",
            "2026-03-29T03:00:30+02:00",
            6,
        ),
        (
            json!({"startTimeUtc":"-271821-04-20T00:00Z","endTimeUtc":"+275760-09-12T23:59:29.999Z"}),
            "-271821-04-20T00:00Z",
            "+275760-09-12T23:59:29.999Z",
            288_000_000_000,
        ),
    ] {
        let mut input = booking_input();
        input
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let mut expected = fixture()["resource"].take();
        expected["start"] = json!(start);
        expected["end"] = json!(end);
        expected["minutesDuration"] = json!(minutes);
        create(true, expected, input);
    }
}

#[test]
fn unresolved_or_invalid_times_stop_before_post() {
    let app = App(json!({"companions":[]}));
    for input in [
        json!({}),
        json!({"date":"2024-13-01","startTime":"10:00"}),
        json!({"startTimeUtc":"2026-03-29T02:30:00"}),
        json!({"startTimeUtc":"2026-03-29T01:00Z","endTimeUtc":"invalid"}),
        json!({"startTimeUtc":"+275760-09-13T00:00Z"}),
        json!({"startTimeUtc":"-271821-04-19T23:59:59.999Z"}),
    ] {
        let mut state = Collection::new(Visits {
            host: &app,
            session: Session::Present,
            platform: Platform::Other,
            origin: Origin::Configured,
        });
        let ticket = state.begin_change(Change::Create(&input));
        let done = state.send_change(ticket);
        assert_eq!(
            state.finish_change(done).err().as_deref(),
            Some("Invalid time value")
        );
        assert!(!state.loading && state.items().is_empty());
    }
}
