use serde_json::{Value as V, json};
use std::cell::RefCell;
use yc_mobile::visits::*;

#[derive(Default)]
struct Fixture {
    body: V,
    error: Option<Error>,
    calls: RefCell<Vec<V>>,
}

impl Calendar for Fixture {
    fn now_iso(&self) -> String {
        "2026-03-01T00:00:00Z".into()
    }
    fn in_device_time(&self, value: &str) -> Option<LocalTime> {
        let hhmm = match value {
            "2026-03-01T23:45Z" => "05:15",
            "2026-03-02T00:15Z" => "05:45",
            _ => return None,
        };
        Some(LocalTime {
            date: "2026-03-02".into(),
            hhmm: hhmm.into(),
        })
    }
    fn utc_slot(&self, date: &str, time: &str) -> Option<String> {
        match (date, time) {
            ("2026-03-01", "09:00") => Some("2:30 PM".into()),
            ("2026-03-01", "09:30") => Some("3:00 PM".into()),
            ("2026-03-01", "   ") => Some("5:30 AM".into()),
            _ => None,
        }
    }
}

impl Host for Fixture {
    fn read(&self, r: Request<'_>) -> Result<V, Error> {
        let method = match r.method {
            Method::Get => "GET",
            Method::PostSlots { .. } => "POST",
        };
        self.calls.borrow_mut().push(json!([
            method,
            r.path,
            r.body(),
            r.session == Session::Present,
            r.origin == Origin::Emulator
        ]));
        match self.error {
            Some(Error::Cancelled) => Err(Error::Cancelled),
            Some(Error::Network) => Err(Error::Network),
            Some(Error::Http(code)) => Err(Error::Http(code)),
            _ => Ok(self.body.clone()),
        }
    }
    fn convert(&self, r: FhirAppointment<'_>) -> Result<Converted, ConversionError> {
        match r.0["id"].as_str() {
            Some("stop") => Err(ConversionError::Cancelled),
            Some("shared") => Ok(Converted {
                companion_id: Some("pet".into()),
                species: Some("cat".into()),
                breed: Some("mix".into()),
                encounter_id: Some("e".into()),
                service_id: Some("s".into()),
                service_name: Some("Exam".into()),
                speciality_id: Some("sp".into()),
                lead_id: Some("p".into()),
                lead_name: Some("Example".into()),
                profile_url: Some("https://media.invalid/image".into()),
                concern: Some("test".into()),
                emergency: Some(false),
                attachments: vec![Attachment {
                    key: Some("a".into()),
                    ..Default::default()
                }],
            }),
            _ => Err(ConversionError::Unavailable),
        }
    }
    fn media(&self, m: Media<'_>) -> Option<String> {
        match m {
            Media::Candidate(u)
                if u.starts_with("https://media.invalid/")
                    || u.starts_with("https://ui-avatars.com/api/?name=") =>
            {
                Some(u.into())
            }
            Media::Key("a") => Some("https://media.invalid/a".into()),
            _ => None,
        }
    }
}

fn client(host: &Fixture) -> Visits<'_, Fixture> {
    Visits {
        host,
        platform: Platform::Android,
        origin: Origin::Localhost,
        session: Session::Present,
    }
}
fn fixture(body: V) -> Fixture {
    Fixture {
        body,
        ..Default::default()
    }
}

#[test]
fn routes() {
    let h = fixture(json!({"data":[{"_id":"a"},{"id":"b"}]}));
    let mut api = client(&h);
    let list = api.list_appointments("🐾 /?%+#~'!").unwrap();
    assert_eq!([&list[0]["id"], &list[1]["id"]], [&json!("a"), &json!("b")]);
    assert_eq!(
        h.calls.borrow()[0],
        json!([
            "GET",
            "/fhir/v1/appointment/mobile/companion/%F0%9F%90%BE%20%2F%3F%25%2B%23~'!",
            null,
            true,
            true
        ])
    );
    for origin in [Origin::AnyLocal, Origin::Loopback] {
        api.origin = origin;
        api.get_appointment("a/b").unwrap();
        assert_eq!(
            h.calls.borrow().last().unwrap(),
            &json!(["GET", "/fhir/v1/appointment/mobile/a%2Fb", null, true, true])
        );
    }
    api.platform = Platform::Other;
    api.get_appointment("").unwrap();
    assert_eq!(
        h.calls.borrow()[3],
        json!(["GET", "/fhir/v1/appointment/mobile/", null, true, false])
    );
    assert_eq!(api.get_appointment(".."), Err(Error::InvalidId));
    api.session = Session::Absent;
    assert_eq!(api.list_appointments("a"), Err(Error::SessionRequired));
    assert_eq!(api.get_appointment("a"), Err(Error::SessionRequired));
    assert_eq!(h.calls.borrow().len(), 4);
}

#[test]
fn envelopes_and_errors() {
    for body in [json!([{"id":"a"}]), json!({"data":{"items":[]}}), V::Null] {
        assert!(
            client(&fixture(body))
                .list_appointments("a")
                .unwrap()
                .is_empty()
        );
    }
    let h = fixture(
        json!({"data":{"appointment":{"data":{"appointment":{"id":"a","status":"canceled"}}}}}),
    );
    let v = client(&h).get_appointment("a").unwrap();
    assert_eq!(v["status"], "CANCELLED");
    let empty = client(&fixture(json!({"data":2})))
        .get_appointment("a")
        .unwrap();
    for field in ["id", "companionId", "businessId", "time", "date"] {
        assert_eq!(empty[field], "");
    }
    assert_eq!(empty["status"], "REQUESTED");
    assert_eq!(empty["createdAt"], "2026-03-01T00:00:00Z");
    assert_eq!(
        client(&fixture(json!({"status":23}))).get_appointment("a"),
        Err(Error::Malformed)
    );
    assert_eq!(
        client(&fixture(json!({"id":"stop"}))).get_appointment("a"),
        Err(Error::Cancelled)
    );
    let mut h = Fixture {
        error: Some(Error::Network),
        ..Default::default()
    };
    assert_eq!(client(&h).list_appointments("a"), Err(Error::Network));
    h.error = Some(Error::Http(409));
    assert_eq!(client(&h).get_appointment("a"), Err(Error::Http(409)));
    h.error = Some(Error::Cancelled);
    assert_eq!(
        client(&h).fetch_bookable_slots("", "", ""),
        Err(Error::Cancelled)
    );
}

#[test]
fn resource_fallbacks() {
    let ext = "https://yosemitecrew.com/fhir/StructureDefinition/";
    let r = json!({"id":"a","status":"arrived","start":"2026-03-01T23:45Z","end":"2026-03-02T00:15Z",
        "participant":[{"actor":{"reference":"Patient/ p /tail"}},
            {"actor":{"reference":"Practitioner/other"}},
            {"actor":{"reference":"Practitioner/lead","display":" A B "},"type":[{"coding":[{"code":"pprf","display":"Lead"}]}],
             "extension":[{"url":format!("{ext}lead-profile-url"),"valueString":"https://ui-avatars.com/api/?name="}]},
            {"actor":{"reference":"Organization/o","display":" Clinic "}}],
        "serviceType":[{"text":"Visit","coding":[{"display":"Care","code":"X"}]}],
        "speciality":[{"coding":[{"code":"Y","display":"General care"}]}],
        "location":{"address":{"line":["Example"],"city":"Town"}},
        "extension":[{"id":"species","valueString":"dog"},{"url":"https://hl7.org/fhir/animal-breed","valueString":"mix"},
           {"url":format!("{ext}appointment-is-emergency"),"valueBoolean":true},
           {"url":format!("{ext}appointment-payment-status"),"valueString":"unpaid"},
           {"url":format!("{ext}appointment-booking-payment-status"),"valueString":"paid"},
           {"url":format!("{ext}appointment-attachments"),"extension":[
             {"url":"key","valueString":"a"},{"url":"name","valueString":"One"},{"url":"name","valueString":"Two"},
             {"url":"url","valueUrl":"https://untrusted.invalid/a"},{"url":"url","valueUrl":"https://media.invalid/b"},
             {"url":"contentType","value":"image/png"}]}]});
    let h = fixture(
        json!({"data":[{"appointment":r,"encounterId":"e","organisation":{"logoUrl":"https://media.invalid/logo"}}]}),
    );
    let v = &client(&h).list_appointments("p").unwrap()[0];
    for (field, expected) in [
        ("companionId", "p"),
        ("businessId", "o"),
        ("organisationName", "Clinic"),
        ("encounterId", "e"),
        ("employeeName", "A B"),
        ("employeeId", "lead"),
        ("employeeTitle", "Lead"),
        ("employeeAvatar", "https://ui-avatars.com/api/?name=A%20B"),
        ("serviceId", "X"),
        ("serviceName", "Care"),
        ("specialityId", "Y"),
        ("type", "General care"),
        ("organisationAddress", "Example, Town"),
        ("businessPhoto", "https://media.invalid/logo"),
        ("time", "05:15"),
        ("date", "2026-03-02"),
        ("endTime", "05:45"),
        ("species", "dog"),
        ("breed", "mix"),
        ("status", "CHECKED_IN"),
        ("paymentStatus", "UNPAID"),
        ("bookingPaymentStatus", "PAID"),
    ] {
        assert_eq!(v[field], expected, "{field}")
    }
    assert_eq!(v["emergency"], true);
    assert_eq!(
        v["uploadedFiles"],
        json!([
        {"id":"a","key":"a","name":"One","type":"image/png","url":"https://media.invalid/a"},
        {"id":"attachment-1","name":"Two","type":null,"url":"https://media.invalid/b"}])
    );
}

#[test]
fn conversion_precedence() {
    let h = fixture(json!({"data":[
        {"id":"shared","description":"","status":"in  progress","participant":[{"actor":{"reference":"Patient/other"}}]},
        {"id":"raw","status":" paid ","participant":[{"actor":{"reference":"Practitioner/null","display":" "}},
        {"actor":{"reference":"Practitioner/x","display":" Helper "},"type":[{"text":"Team"}]}],
        "lead":{"profileUrl":"undefined","photo":"https://media.invalid/raw"},
        "organization":{"address":{"addressLine":"A","postalCode":"B"}}},
        {"lead":{"name":" Name "},"start":"invalid","end":"bad","meta":{"lastUpdated":"stamp"}}
    ]}));
    let v = client(&h).list_appointments("p").unwrap();
    for (k, s) in [
        ("companionId", "pet"),
        ("employeeId", "p"),
        ("employeeName", "Example"),
        ("employeeAvatar", "https://media.invalid/image"),
        ("species", "cat"),
        ("breed", "mix"),
        ("encounterId", "e"),
        ("serviceName", "Exam"),
        ("serviceId", "s"),
        ("specialityId", "sp"),
        ("concern", ""),
        ("status", "IN_PROGRESS"),
    ] {
        assert_eq!(v[0][k], s)
    }
    assert_eq!(
        v[0]["uploadedFiles"][0],
        json!({"id":"a","key":"a","name":"Attachment 1","type":null,"url":"https://media.invalid/a"})
    );
    assert_eq!(v[1]["employeeId"], "x");
    assert_eq!(v[1]["employeeAvatar"], "https://media.invalid/raw");
    assert_eq!(v[1]["employeeTitle"], "Team");
    assert_eq!(v[1]["status"], "REQUESTED");
    assert_eq!(v[1]["organisationAddress"], "A, B");
    assert_eq!(v[2]["employeeName"], "Name");
    assert_eq!(v[2]["updatedAt"], "stamp");
    assert!(v[2]["endTime"].is_null());
}

#[test]
fn payment_display() {
    for (raw, label) in [
        ("upcoming", "Upcoming"),
        ("checked in", "Checked in"),
        ("IN_PROGRESS", "In progress"),
        ("REQUESTED", "Requested"),
        ("PAID", "Paid"),
        (" CONFIRMED ", "Scheduled"),
        ("scheduled", "Scheduled"),
        ("rescheduled", "Rescheduled"),
        ("completed", "Completed"),
        ("cancelled", "Cancelled"),
        ("no show", "No show"),
        ("other", "Unknown"),
        ("declined", "Unknown"),
    ] {
        assert_eq!(display_status(raw, "", "").label, label);
    }
    for s in ["cancelled", "declined", "rejected", "no show"] {
        let d = display_status(s, "failed", "");
        assert!(d.terminal && !d.failed && !display_status(s, "unpaid", "").pending);
        assert_eq!(d.text_color, "dangerText");
    }
    for p in ["unpaid", "payment pending", " awaiting  payment "] {
        let d = display_status("confirmed", p, "PAID");
        assert_eq!(
            (d.label, d.background_color),
            ("Payment pending", "warningSurface")
        );
        assert!(d.actionable && d.pending);
    }
    for p in ["failure", "failed", "payment_failed", "declined"] {
        assert_eq!(
            display_status("no_payment", p, "paid").label,
            "Payment failed"
        );
    }
    assert!(display_status("payment failed", "", "").failed);
    assert!(display_status("awaiting payment", "", "").pending);
    assert_eq!(
        display_status("completed", "paid", " paid ").label,
        "Booking paid"
    );
    assert_eq!(normalize_appointment_status_for_ui(" \t "), "REQUESTED");
    assert_eq!(normalize_appointment_status_for_ui("No  show"), "NO_SHOW");
}

#[test]
fn slot_reads() {
    let data = json!({"date":"2026-03-01","windows":[{"startTime":"09:00","vetIds":["a"]},{"isAvailable":false}]});
    for body in [data.clone(), json!({"data":data})] {
        let h = fixture(body);
        let mut api = client(&h);
        api.origin = Origin::Configured;
        for session in [Session::Present, Session::Absent] {
            api.session = session;
            assert_eq!(api.fetch_bookable_slots("a/b", "o", "day").unwrap(), data);
            assert_eq!(
                h.calls.borrow().last().unwrap(),
                &json!(["POST","/fhir/v1/service/bookable-slots",{"serviceId":"a/b","organisationId":"o","date":"day"},session==Session::Present,false])
            );
        }
    }
    for v in [V::Null, json!({"data":{"windows":{}}})] {
        assert_eq!(
            client(&fixture(v))
                .fetch_bookable_slots("", "", "d")
                .unwrap(),
            json!({"date":"d","windows":[]})
        );
    }
}

#[test]
fn calendar_labels() {
    let h = Fixture::default();
    let slots = [
        json!({"startTime":"09:00","endTime":"09:30","isAvailable":false}),
        json!({"startTimeUtc":"09:00","endTimeUtc":"09:30"}),
        json!({"startTimeLocal":" 00:01 am ","startTime":"09:00","endTimeLocal":"13:15"}),
        json!({"startTime":"2026-03-02T00:15Z"}),
        json!({"startTime":"9:12:34","endTime":"12:30pm"}),
        json!({"startTime":" odd ","endTime":"   "}),
        json!({"startTimeLocal":" odd ","endTimeLocal":"   "}),
        json!({}),
        json!({"startTimeLocal":"7:00 PM","endTimeLocal":""}),
    ];
    let date = "2026-03-01";
    let days: Schedule = &[
        ("2026-03-05", &slots),
        ("2026-03-02", &slots[..1]),
        (date, &slots),
    ];
    assert_eq!(
        slots_for_date(&h, days, date, date),
        [
            "2:30 PM - 3:00 PM",
            "12:01 AM - 1:15 PM",
            "5:45 AM - 5:45 AM",
            "9:12 AM - 12:30 PM",
            "odd - 5:30 AM",
            "odd",
            "7:00 PM - 7:00 PM"
        ]
    );
    assert!(slots_for_date(&h, days, date, "2026-03-02").is_empty());
    assert!(slots_for_date(&h, &[], date, date).is_empty());
    assert_eq!(
        future_availability_markers(days, date),
        ["2026-03-05", date]
    );
    assert_eq!(first_available_date(days, date, None), date);
    assert_eq!(first_available_date(&[], date, Some("later")), "later");
    assert_eq!(first_available_date(&[], date, None), date);
    assert_eq!(
        parse_slot_label(" 7:00 - 8:00 - extra"),
        (Some("7:00"), Some("8:00"))
    );
    assert_eq!(parse_slot_label(""), (None, None));
    assert_eq!(
        find_slot_by_label(&h, days, date, "2:30pm-3:00 pm"),
        Some(&slots[0])
    );
    assert_eq!(find_slot_by_label(&h, days, date, ""), None);
    assert_eq!(find_slot_by_label(&h, days, date, "other"), None);
}
