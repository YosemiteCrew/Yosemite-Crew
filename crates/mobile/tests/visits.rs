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
fn visit_coordinates_use_the_practice_before_the_booking_location() {
    let visit = json!({"id":"visit","invoiceId":"reference",
        "location":{"address":{"latitude":1,"longitude":2,"line":["Visit"]}}});
    let host = fixture(json!({"data":[
        {"appointment":visit, "organisation":{"address":[{"latitude":0,"location":{"coordinates":[20,10]}}, {"latitude":4}],"placeId":"fallback"}},
        {"appointment":visit, "organization":{"address":[],"googlePlacesId":"preferred","placeId":"other"}},
        {"appointment":visit, "organisation":{"address":{"longitude":0}}},
        {"id":"bare"}
    ]}));
    let rows = client(&host).list_appointments("pet").unwrap();
    for (i, (lat, lng)) in [(json!(0), 20), (json!(1), 2), (V::Null, 0)]
        .into_iter()
        .enumerate()
    {
        let row = &rows[i];
        assert_eq!(row["businessLat"], lat);
        assert_eq!(row["businessLng"], lng);
        assert_eq!(row["organisationAddress"], "Visit");
        assert_eq!(row["invoiceId"], "reference");
    }
    assert_eq!(rows[0]["businessGooglePlacesId"], "fallback");
    assert_eq!(rows[1]["businessGooglePlacesId"], "preferred");
    for key in [
        "businessLat",
        "businessLng",
        "businessGooglePlacesId",
        "invoiceId",
    ] {
        assert_eq!(rows[3].get(key), Some(&V::Null));
    }
}

#[test]
fn practices_and_visits_resolve_the_same_arrival_settings() {
    const BUFFER: &str = "appointmentCheckInBufferMinutes";
    const RADIUS: &str = "appointmentCheckInRadiusMeters";
    let base = "https://yosemitecrew.com/fhir/StructureDefinition/appointment";
    let extensions = json!([
        {"url":format!("{base}-checkin-buffer-minutes"),"valueInteger":1},
        {"url":format!("{base}-checkin-buffer-minutes"),"valueString":" 2.0 "},
        {"url":format!("{base}-check-in-buffer-minutes"),"valueInteger":90},
        {"url":format!("{base}-checkin-radius-meters"),"valueInteger":-1,"valueString":"17"},
        {"url":format!("{base}-check-in-radius-meters"),"valueDecimal":50},
        null
    ]);
    for (value, expected) in [
        (json!(0), Some(0)),
        (json!("\u{feff}+5"), Some(5)),
        (json!("6e1"), Some(60)),
        (json!("0b101"), Some(5)),
        (json!("0Xaa"), Some(170)),
        (json!("0O30"), Some(24)),
        (json!("0x"), None),
        (json!("0b2"), None),
        (json!(false), None),
        (json!(-1), None),
        (json!(2.5), None),
        (json!("Infinity"), None),
        (json!("  "), None),
        (V::Null, None),
    ] {
        for with_extensions in [false, true] {
            let mut org = json!({"id":"practice",(BUFFER):value,(RADIUS):value});
            if with_extensions {
                org["extension"] = extensions.clone();
            }
            let directory = fixture(json!({"data":[{"org":org}]}));
            let appointments =
                fixture(json!({"data":[{"organisation":org,"appointment":{"id":"visit"}}]}));
            let clinics = client(&directory)
                .fetch_nearby_businesses(Nearby::default())
                .unwrap();
            let visits = client(&appointments).list_appointments("pet").unwrap();
            for (key, fallback) in [(BUFFER, 2), (RADIUS, 50)] {
                let value = expected
                    .or(with_extensions.then_some(fallback))
                    .map(V::from);
                assert_eq!(clinics["businesses"][0].get(key), value.as_ref());
                assert_eq!(visits[0].get(key), value.as_ref());
            }
        }
    }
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

impl ChangeHost for Fixture {
    fn pms_origin(&self) -> Option<Origin> {
        Some(Origin::Loopback)
    }

    fn patch_once(&self, r: AppointmentPatch<'_>) -> Result<V, Error> {
        let body = r.body();
        self.calls.borrow_mut().push(json!([
            "PATCH",
            r.path(),
            body,
            true,
            r.origin == Origin::Emulator,
            body.is_some()
        ]));
        match self.error {
            Some(Error::Cancelled) => Err(Error::Cancelled),
            Some(Error::Network) => Err(Error::Network),
            Some(Error::Http(code)) => Err(Error::Http(code)),
            _ => Ok(self.body.clone()),
        }
    }
}

fn change() -> Reschedule<'static> {
    Reschedule {
        start_time: "2026-03-01T23:45Z",
        end_time: "2026-03-02T00:15Z",
        is_emergency: false,
        concern: "",
    }
}

#[test]
fn nearby() {
    let h = fixture(json!({"data":[
        {"org":{"id":"a","name":"Example","type":[{"coding":[{"code":"groomer"}]}],
            "address":[{"city":"Example","line":["Demo"],"latitude":0,"location":{"coordinates":[2,1]}}],
            "telecom":[{"system":"url","value":"https://site.invalid"},{"system":"phone","value":"demo"}],
            "email":"demo.invalid","openHours":"test","placeId":"abc","description":"Example",
            "extension":[{"url":"https://example.org/fhir/StructureDefinition/organisation-image","valueUrl":"https://media.invalid/image"}]},
            "distanceInMeters":1609.344,"rating":4},
        {"type":"boarding","_id":"b","distance":0,"rating":0,"address":{"longitude":3,"location":{"coordinates":[2,1]}}},
        {"organisationType":"breeder","distance":"12","phoneNo":"demo"},{}
    ],"meta":{"page":0}}));
    let api = client(&h);
    let r = api
        .fetch_nearby_businesses(Nearby {
            page: Some(0.0),
            lat: Some(-0.0),
            lng: Some(-1.25),
            limit: Some(10.0),
        })
        .unwrap();
    assert_eq!(
        h.calls.borrow()[0],
        json!([
            "GET",
            "/fhir/v1/organization/mobile/getNearby?page=0&lat=0&lng=-1.25&limit=10",
            null,
            true,
            true
        ])
    );
    assert_eq!(r["meta"], json!({"page":0}));
    let b = &r["businesses"];
    assert_eq!(
        b[0],
        json!({
            "id":"a","name":"Example","category":"groomer","address":"Demo, Example","distanceMi":1.0,
            "distanceMeters":1609.344,"rating":4,"lat":0,"lng":2,"googlePlacesId":"abc","specialties":[],
            "website":"https://site.invalid","phone":"demo","email":"demo.invalid","openHours":"test",
            "photo":"https://media.invalid/image","description":"Example"
        })
    );
    assert_eq!(b[1]["category"], "boarder");
    assert_eq!(b[1]["lat"], 1);
    assert_eq!(b[1]["lng"], 3);
    assert!(b[1].get("distanceMi").is_none());
    assert_eq!(b[2]["category"], "breeder");
    assert!(b[2].get("rating").is_none());
    assert_eq!(
        b[3],
        json!({"id":"","name":"Business","category":"hospital","address":"","distanceMeters":0,"rating":0,"specialties":[],"googlePlacesId":null})
    );
    api.fetch_nearby_businesses(Nearby::default()).unwrap();
    assert_eq!(
        h.calls.borrow()[1][1],
        "/fhir/v1/organization/mobile/getNearby"
    );
}

#[test]
fn service_search() {
    let h = fixture(json!({"meta":true,"data":[{"_id":"biz","specialties":[
        {"coding":[{"code":"gp","display":"General"}],"services":[
            {"id":"s","_id":"x","name":"Exam","productItemId":"p","cost":240,"finalAmount":228,
            "currency":"USD","description":"Demo","appointmentKinds":["NEW"]},
            {"display":"Other","cost":0,"price":90}]},
        {"services":[{"price":10},{}]}]}]}));
    let mut api = client(&h);
    api.session = Session::Absent;
    api.platform = Platform::Other;
    let r = api
        .search_businesses_by_service("A+B %20&/é~!*", Some(1e-7), Some(1e21))
        .unwrap();
    assert_eq!(
        h.calls.borrow()[0],
        json!([
            "GET",
            "/fhir/v1/service/organisation/search?serviceName=A%2BB+%2520%26%2F%C3%A9%7E%21*&lat=1e-7&lng=1e%2B21",
            null,
            false,
            false
        ])
    );
    assert!(r.get("meta").is_none());
    assert_eq!(r["businesses"][0]["specialties"], json!(["General"]));
    let services = &r["services"];
    assert_eq!(
        services[0],
        json!({"id":"x","name":"Exam","specialty":"General","specialityId":"gp","businessId":"biz",
        "productItemId":"p","basePrice":228,"currency":"USD","description":"Demo","appointmentKinds":["NEW"]})
    );
    assert_eq!(services[1]["basePrice"], 0);
    assert_eq!(services[1]["id"], "biz-gp-service");
    assert_eq!(services[2]["basePrice"], 10);
    assert_eq!(services[3]["id"], "biz-undefined-service");
    assert!(services[3].get("basePrice").is_none());
    api.session = Session::Present;
    api.search_businesses_by_service("", Some(f64::INFINITY), Some(f64::NEG_INFINITY))
        .unwrap();
    assert_eq!(
        h.calls.borrow()[1],
        json!([
            "GET",
            "/fhir/v1/service/organisation/search?serviceName=&lat=Infinity&lng=-Infinity",
            null,
            true,
            false
        ])
    );
}

#[test]
fn package_breakdown() {
    let h = fixture(
        json!([{"org":{"id":"b","specialities":[{"name":"ignored"}]},
        "specialitiesWithServices":[{"_id":"s","text":"Care","services":[
            {"id":"p","kind":"package","currency":"USD","appointmentKinds":["A"],"packageItems":[
                {"id":"a","name":"Item A","childProductName":"Child","finalAmount":0,"grossAmount":40},
                {"childProductItemId":"b","grossAmount":30,"overridePrice":25,"currency":"EUR"},
                {"sortOrder":2,"overridePrice":10},{}]},
            {"kind":"PACKAGE","cost":12,"packageItems":[{"finalAmount":1}]},
            {"id":null,"kind":"PACKAGE","packageItems":[{}]}]}]},
        {"specialty":[{"services":[{"kind":"PACKAGE"}]}]}]),
    );
    let r = client(&h)
        .fetch_nearby_businesses(Nearby::default())
        .unwrap();
    assert_eq!(r["services"], json!([]));
    let p = &r["packages"];
    assert_eq!(
        p[0],
        json!({"id":"p","businessId":"b","name":"Package","specialty":"Care","specialityId":"s",
        "currency":"USD","appointmentKinds":["A"],"totalPrice":40.0,"items":[
        {"id":"a","name":"Child","price":0,"currency":"USD"},
        {"id":"b","name":"Item","price":30,"currency":"EUR"},
        {"id":"p-item-2","name":"Item","price":10,"currency":"USD"},
        {"id":"p-item-0","name":"Item","price":0,"currency":"USD"}]})
    );
    assert_eq!(p[1]["id"], "b-s-pkg");
    assert_eq!(p[1]["totalPrice"], 12);
    assert_eq!(p[1]["items"][0]["id"], "undefined-item-0");
    assert_eq!(p[2]["items"][0]["id"], "null-item-0");
    assert!(p[3].get("specialityId").is_none());
    assert_eq!(p[3]["items"], json!([]));
}

#[test]
fn discovery_errors() {
    let h = fixture(json!({"data":{"items":[]}, "meta":null}));
    assert_eq!(
        client(&h)
            .fetch_nearby_businesses(Nearby::default())
            .unwrap(),
        json!({"businesses":[],"services":[],"packages":[],"meta":null})
    );
    for bad in [
        json!({"specialties":{}}),
        json!({"specialities":[{"services":[{"kind":"package","packageItems":[{"finalAmount":{}}]}]}]}),
    ] {
        assert_eq!(
            client(&fixture(json!([bad]))).search_businesses_by_service("x", None, None),
            Err(Error::Malformed)
        );
    }
    let h = Fixture {
        error: Some(Error::Http(302)),
        ..Default::default()
    };
    assert_eq!(
        client(&h).search_businesses_by_service("a", None, None),
        Err(Error::Http(302))
    );
    assert_eq!(h.calls.borrow().len(), 1);
}

#[test]
fn patch_operations() {
    let h = fixture(
        json!({"data":{"appointment":{"data":{"id":"shared","status":"rescheduled","start":"2026-03-01T23:45Z"}}}}),
    );
    let mut api = client(&h);
    api.origin = Origin::Configured;
    let result = api.reschedule_appointment("a/b ?#", change()).unwrap();
    assert_eq!(result["status"], "RESCHEDULED");
    assert_eq!(result["companionId"], "pet");
    assert_eq!(result["time"], "05:15");
    assert_eq!(
        h.calls.borrow()[0],
        json!(["PATCH","/fhir/v1/appointment/mobile/a%2Fb%20%3F%23/reschedule",
        {"startTime":"2026-03-01T23:45Z","endTime":"2026-03-02T00:15Z","isEmergency":false,"concern":""},true,true,true])
    );
    let h = fixture(json!({"appointment":{"_id":"x","status":"canceled"}}));
    let result = client(&h).cancel_appointment("a%2Fb").unwrap();
    assert_eq!(result["status"], "CANCELLED");
    assert_eq!(result["id"], "x");
    assert_eq!(
        *h.calls.borrow(),
        [json!([
            "PATCH",
            "/fhir/v1/appointment/mobile/a%252Fb/cancel",
            null,
            true,
            true,
            false
        ])]
    );
}

#[test]
fn patch_boundaries() {
    let mut h = Fixture::default();
    let mut api = client(&h);
    api.session = Session::Absent;
    assert_eq!(
        api.reschedule_appointment("x", change()),
        Err(Error::SessionRequired)
    );
    assert_eq!(api.cancel_appointment("x"), Err(Error::SessionRequired));
    api.session = Session::Present;
    assert_eq!(api.cancel_appointment(".."), Err(Error::InvalidId));
    assert!(h.calls.borrow().is_empty());
    h.error = Some(Error::Cancelled);
    assert_eq!(
        client(&h).reschedule_appointment("x", change()),
        Err(Error::Cancelled)
    );
    assert_eq!(h.calls.borrow().len(), 1);
    h.error = Some(Error::Http(307));
    assert_eq!(client(&h).cancel_appointment("x"), Err(Error::Http(307)));
    assert_eq!(h.calls.borrow().len(), 2);
    h.error = Some(Error::Network);
    assert_eq!(client(&h).cancel_appointment("x"), Err(Error::Network));
    assert_eq!(h.calls.borrow().len(), 3);
    let stop = fixture(json!({"id":"stop"}));
    assert_eq!(client(&stop).cancel_appointment("x"), Err(Error::Cancelled));
    assert_eq!(stop.calls.borrow().len(), 1);
}

impl FeedbackHost for Fixture {
    fn authenticated_feedback_once(
        &self,
        origin: Origin,
        path: &str,
        method: FeedbackMethod,
    ) -> Result<Option<V>, Error> {
        let (verb, body) = match method {
            FeedbackMethod::Get => ("GET", V::Null),
            FeedbackMethod::Post(body) => ("POST", body),
            FeedbackMethod::Put(body) => ("PUT", body),
        };
        self.calls
            .borrow_mut()
            .push(json!([verb, path, body, origin == Origin::Emulator]));
        match self.error {
            Some(Error::Cancelled) => Err(Error::Cancelled),
            Some(Error::Http(code)) => Err(Error::Http(code)),
            _ => Ok(Some(self.body.clone())),
        }
    }
}

#[test]
fn organisation_status() {
    let h = fixture(
        json!({"data":{"hasRated":{"rating":4,"review":"nested"},"rating":0,"review":null}}),
    );
    let api = client(&h);
    assert_eq!(
        api.get_organisation_rating_status("a/?").unwrap(),
        json!({"isRated":true,"rating":0,"review":"nested"})
    );
    assert_eq!(
        h.calls.borrow()[0],
        json!([
            "GET",
            "/v1/organisation-rating/a%2F%3F/is-rated",
            null,
            true
        ])
    );
    for (body, rated) in [
        (json!({"hasRated":false,"isRated":true}), false),
        (json!({"isRated":1}), true),
        (V::Null, false),
    ] {
        assert_eq!(
            client(&fixture(body))
                .get_organisation_rating_status("")
                .unwrap(),
            json!({"isRated":rated,"rating":null,"review":null})
        );
    }
}

#[test]
fn practitioner_detail() {
    let h =
        fixture(json!({"feedback":{"isRated":[],"rating":0,"review":"","practitionerName":"É"}}));
    assert_eq!(
        client(&h).get_practitioner_feedback("a/%").unwrap(),
        json!({"isRated":true,"rating":0,"review":"","practitionerName":"É"})
    );
    assert_eq!(
        h.calls.borrow()[0],
        json!(["POST","/v1/organisation-rating/practitioner-feedback",{"appointmentId":"a/%"},true])
    );
    assert_eq!(
        client(&fixture(json!({})))
            .get_practitioner_feedback("")
            .unwrap(),
        json!({"isRated":false,"rating":null,"review":null,"practitionerName":null})
    );
    assert_eq!(
        client(&fixture(V::Null)).get_practitioner_feedback("a"),
        Err(Error::Malformed)
    );
}

#[test]
fn parent_feedback() {
    let batch = |value| {
        let h = fixture(json!({"feedbackByAppointment":value}));
        let result = client(&h).get_practitioner_feedback_for_parent().unwrap();
        assert_eq!(
            *h.calls.borrow(),
            [json!([
                "POST",
                "/v1/organisation-rating/practitioner-feedback/batch",
                {},
                true
            ])]
        );
        result
    };
    let items = batch(json!({"one":{"rating":4},"two":null}));
    assert_eq!(items["one"]["rating"], 4);
    assert_eq!(items["two"]["isRated"], false);
    assert_eq!(batch(V::Null), json!({}));
    assert_eq!(batch(json!([{"review":"fine"}]))["0"]["review"], "fine");
    assert_eq!(batch(json!("🐾")).as_object().unwrap().len(), 2);
}

#[test]
fn feedback_writes() {
    let h = fixture(json!("ok"));
    let mut api = client(&h);
    api.platform = Platform::Other;
    assert_eq!(
        api.rate_organisation("É#", 4.5, "").unwrap(),
        Some(json!("ok"))
    );
    assert_eq!(
        api.save_practitioner_feedback("a/%2F", 0.0, "🐾").unwrap(),
        Some(json!("ok"))
    );
    assert_eq!(
        *h.calls.borrow(),
        [
            json!(["POST","/v1/organisation-rating/%C3%89%23",{"rating":4.5,"review":""},false]),
            json!(["PUT","/v1/organisation-rating/appointment/a%2F%252F/practitioner-feedback",{"rating":0.0,"review":"🐾"},false])
        ]
    );
}

#[test]
fn feedback_access() {
    let mut h = fixture(V::Null);
    let mut api = client(&h);
    assert_eq!(api.rate_organisation("..", 1.0, ""), Err(Error::InvalidId));
    api.session = Session::Absent;
    assert_eq!(
        api.get_practitioner_feedback_for_parent(),
        Err(Error::SessionRequired)
    );
    assert_eq!(
        api.save_practitioner_feedback("x", 1.0, ""),
        Err(Error::SessionRequired)
    );
    assert!(h.calls.borrow().is_empty());
    h.error = Some(Error::Http(307));
    assert_eq!(
        client(&h).rate_organisation("x", 1.0, ""),
        Err(Error::Http(307))
    );
    h.error = Some(Error::Cancelled);
    assert_eq!(
        client(&h).get_practitioner_feedback("x"),
        Err(Error::Cancelled)
    );
    assert_eq!(h.calls.borrow().len(), 2);
}
