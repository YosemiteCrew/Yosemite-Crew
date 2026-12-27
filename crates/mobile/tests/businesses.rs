use serde_json::{Value as V, json};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use yc_mobile::visits::{businesses::*, state::Access, *};

struct Fixture {
    calls: RefCell<Vec<V>>,
    replies: RefCell<VecDeque<Result<V, Error>>>,
    access: Cell<Access>,
    position: Cell<Option<(f64, f64)>>,
    cancelled: Cell<bool>,
    clock: V,
    urls: V,
}
impl Fixture {
    fn new() -> Self {
        Self {
            calls: RefCell::default(),
            replies: RefCell::default(),
            access: Cell::new(Access::Active),
            position: Cell::new(None),
            cancelled: Cell::new(false),
            clock: json!({"10:00":["10:00 AM","2026-03-01T10:00:00.000Z"],"11:00Z":["11:00 AM","2026-03-01T11:00:00.000Z"]}),
            urls: json!({"https://cdn.example.com/x":["cdn.example.com","/x"],"https://placeholder.com":["placeholder.com","/"],"https://placeholder.invalid/file":["placeholder.invalid","/file"],"https://x.invalid/p#Placeholder":["x.invalid","/p#Placeholder"]}),
        }
    }
    fn state(&self) -> Businesses<'_, Self> {
        Businesses::new(Visits {
            host: self,
            origin: Origin::Configured,
            session: Session::Present,
            platform: Platform::Other,
        })
    }
    fn push(&self, v: V) {
        self.replies.borrow_mut().push_back(Ok(v));
    }
    fn respond(&self, event: V) -> Result<V, Error> {
        self.calls.borrow_mut().push(event);
        self.replies
            .borrow_mut()
            .pop_front()
            .unwrap_or(Err(Error::Network))
    }
}
impl Calendar for Fixture {
    fn in_device_time(&self, _: &str) -> Option<LocalTime> {
        unreachable!()
    }
    fn now_iso(&self) -> String {
        unreachable!()
    }
    fn utc_slot(&self, _: &str, t: &str) -> Option<String> {
        self.clock[t][0].as_str().map(str::to_owned)
    }
}
impl Host for Fixture {
    fn read(&self, r: Request<'_>) -> Result<V, Error> {
        assert!(r.origin == Origin::Configured);
        self.respond(json!([r.path, r.body(), r.session == Session::Present]))
    }
    fn convert(&self, _: FhirAppointment<'_>) -> Result<Converted, ConversionError> {
        unreachable!()
    }
    fn media(&self, m: Media<'_>) -> Option<String> {
        match m {
            Media::Candidate(s) => Some(s.into()),
            _ => None,
        }
    }
}
impl BusinessHost for Fixture {
    fn fresh_access(&self) -> Access {
        self.calls.borrow_mut().push(json!("access"));
        self.access.get()
    }
    fn cancelled(&self) -> bool {
        self.cancelled.get()
    }
    fn position(&self) -> Option<(f64, f64)> {
        self.calls.borrow_mut().push(json!("location"));
        self.position.get()
    }
    fn display_error(&self, e: Error) -> Option<String> {
        (e == Error::Http(503)).then(|| "offline".into())
    }
    fn slot_iso(&self, _: &str, t: &str) -> Option<String> {
        self.clock[t][1].as_str().map(str::to_owned)
    }
    fn url_parts(&self, v: &str) -> Option<(String, String)> {
        Some((
            self.urls[v][0].as_str()?.into(),
            self.urls[v][1].as_str()?.into(),
        ))
    }
    fn details(&self, id: &str) -> Result<Details, Error> {
        let v = self.respond(json!(["details", id]))?;
        let get = |k: &str| v[k].as_str().map(str::to_owned);
        Ok(Details {
            place_id: get("placeId").unwrap_or_default(),
            photo: get("photoUrl"),
            website: get("website"),
            phone: get("phoneNumber"),
        })
    }
    fn image(&self, id: &str) -> Result<Option<String>, Error> {
        Ok(self.respond(json!(["image", id]))?["photoUrl"]
            .as_str()
            .map(str::to_owned))
    }
}
fn query() -> Search {
    Search {
        nearby: Nearby {
            lat: Some(0.0),
            lng: None,
            page: Some(3.0),
            limit: Some(5.0),
        },
        ..Search::default()
    }
}

#[test]
fn location() {
    let h = Fixture::new();
    let mut s = h.state();
    for access in [Access::Missing, Access::Expired, Access::Unavailable] {
        h.access.set(access);
        h.push(json!([]));
        let p = s.discover(query());
        assert!(s.page.loading);
        s.finish(p.read()).unwrap();
        assert_eq!(
            h.calls.take(),
            [
                json!("access"),
                json!("location"),
                json!([
                    "/fhir/v1/organization/mobile/getNearby?page=1&lat=0&limit=10",
                    null,
                    false
                ])
            ]
        );
    }
    h.position.set(Some((2.0, -3.0)));
    h.access.set(Access::Active);
    h.push(json!([]));
    let p = s.discover(query());
    s.finish(p.read()).unwrap();
    assert_eq!(
        h.calls.take()[2],
        json!([
            "/fhir/v1/organization/mobile/getNearby?page=3&lat=2&lng=-3&limit=5",
            null,
            true
        ])
    );
    for skip in [true, false] {
        let mut q = query();
        q.skip_location_lookup = skip;
        if !skip {
            q.nearby.lng = Some(0.0);
        }
        h.push(json!([]));
        let p = s.discover(q);
        s.finish(p.read()).unwrap();
        assert_eq!(h.calls.take().len(), 2);
    }
}

#[test]
fn discovery() {
    let h = Fixture::new();
    let mut s = h.state();
    let q = Search {
        service_name: Some("A & B".into()),
        ..Search::default()
    };
    h.push(json!({"data":[{"id":"a","name":"old","phone":"keep","specialties":[{"services":[{"id":"s","name":"old"},{"kind":"package","id":"p"}]}]},{"id":"b"}],"meta":{"page":1}}));
    h.push(json!([{"id":"a","name":"new","specialties":[{"services":[{"id":"s","name":"updated"},{"kind":"package","id":"p","name":"pair"}]}]}]));
    let p = s.discover(q);
    let result = s.finish(p.read()).unwrap();
    assert_eq!(result["meta"]["page"], 1);
    assert_eq!(result["businesses"].as_array().unwrap().len(), 3);
    assert_eq!(
        h.calls.borrow()[3][0],
        "/fhir/v1/service/organisation/search?serviceName=A+%26+B"
    );
    assert_eq!(s.page.businesses.len(), 2);
    assert_eq!(s.page.businesses[0]["name"], "new");
    assert_eq!(s.page.businesses[0]["phone"], "keep");
    assert_eq!(s.page.service("s").unwrap()["name"], "updated");
    assert_eq!(s.page.packages.len(), 1);
    assert_eq!(s.page.packages[0]["name"], "pair");
    h.push(json!([]));
    let p = s.discover(Search::default());
    s.finish(p.read()).unwrap();
    assert!(
        s.page.businesses.is_empty() && s.page.services.is_empty() && s.page.packages.is_empty()
    );
}

#[test]
fn data_maps() {
    let mut p = Page::default();
    p.upsert(json!({"id":"a","name":"one","category":"groomer"}));
    p.upsert(json!({"id":"a","name":"two"}));
    p.upsert(json!({"id":"b"}));
    p.employees = vec![
        json!({"id":"e","businessId":"a"}),
        json!({"id":"f"}),
        json!({"id":"e","businessId":"b"}),
    ];
    p.services = vec![json!({"id":"s","businessId":"a"})];
    assert_eq!(p.category("").count(), 2);
    assert_eq!(p.category("groomer").next().unwrap()["name"], "two");
    let maps = p.maps();
    assert_eq!(maps.businesses.get("a").unwrap()["category"], "groomer");
    assert_eq!(maps.employees.values().len(), 2);
    assert_eq!(maps.employees.values()[0]["businessId"], "b");
    assert_eq!(maps.services.get("s"), p.service("s"));
    assert!(p.service("").is_none());
    assert_eq!(for_business(&p.employees, "a").count(), 1);
}

#[test]
fn races() {
    let h = Fixture::new();
    let mut s = h.state();
    h.push(json!([{"id":"old"}]));
    let old = s.discover(query()).read();
    h.push(json!([]));
    let new = s
        .discover(Search {
            service_name: Some("test".into()),
            ..query()
        })
        .read();
    assert_eq!(s.finish(new).unwrap_err(), "Failed to fetch businesses");
    s.finish(old).unwrap();
    assert_eq!(s.page.businesses[0]["id"], "old");
    assert_eq!(s.page.error.as_deref(), Some("Failed to fetch businesses"));
    h.replies.borrow_mut().push_back(Err(Error::Http(503)));
    let p = s.discover(query());
    assert!(s.page.error.is_none());
    assert_eq!(s.finish(p.read()).unwrap_err(), "offline");
    assert_eq!(s.page.businesses.len(), 1);
    let pending = s.discover(query());
    let before = h.calls.borrow().len();
    s.reset();
    assert_eq!(s.finish(pending.read()).unwrap_err(), "Aborted");
    assert_eq!(h.calls.borrow().len(), before);
    assert!(s.page.error.is_none() && !s.page.loading);
    h.cancelled.set(true);
    let job = s.discover(query());
    assert_eq!(s.finish(job.read()).unwrap_err(), "Aborted");
}

#[test]
fn slots() {
    let h = Fixture::new();
    let mut s = h.state();
    h.push(json!({"data":{"date":"2026-03-01","windows":[{"startTime":"10:00","end":"11:00Z","id":"x"},{"startTime":"10:00"},{"start":"bad","end":"bad","startTimeUtc":"old"},{"startTime":"bad"},{},{"start":"10:00"}]}}));
    let p = s.slots("a", "s", "requested");
    assert!(!s.page.loading);
    let raw = s.finish(p.read()).unwrap();
    assert_eq!(raw["windows"][0]["startTime"], "10:00");
    assert_eq!(
        h.calls.borrow()[1][1],
        json!({"organisationId":"a","serviceId":"s","date":"requested"})
    );
    let windows = &s.page.availability[0]["slotsByDate"]["2026-03-01"];
    assert_eq!(windows[0]["id"], "x");
    assert_eq!(windows[0]["startTime"], "10:00 AM");
    assert_eq!(windows[0]["endTimeUtc"], "2026-03-01T11:00:00.000Z");
    assert_eq!(windows[1]["endTimeLocal"], "10:00 AM");
    assert_eq!(windows[2]["startTime"], "");
    assert!(windows[2].get("startTimeUtc").is_none());
    assert_eq!(windows[3]["endTime"], "bad");
    assert_eq!(windows[4]["endTime"], "");
    assert_eq!(windows[5]["endTime"], "");
    for date in ["next", "2026-03-01"] {
        h.push(json!({}));
        s.finish(s.slots("a", "s", date).read()).unwrap();
    }
    assert_eq!(s.page.availability.len(), 1);
    assert_eq!(
        s.page.availability[0]["slotsByDate"],
        json!({"next":[],"2026-03-01":[]})
    );
    s.page
        .availability
        .push(json!({"businessId":"a","employeeId":"e"}));
    assert_eq!(
        s.page.availability_for("a", "s", "e").unwrap()["serviceId"],
        "s"
    );
    assert_eq!(
        s.page.availability_for("a", "other", "e").unwrap()["employeeId"],
        "e"
    );
    assert_eq!(
        s.page.availability_for("a", "", "").unwrap()["serviceId"],
        "s"
    );
    assert_eq!(
        s.finish(s.slots("a", "s", "next").read()).unwrap_err(),
        "Failed to fetch availability"
    );
    assert!(s.page.error.is_none());
}

#[test]
fn placeholders() {
    let h = Fixture::new();
    for src in [
        "cdn.example.com/x",
        "https://placeholder.com",
        "https://x.invalid/p#Placeholder",
        " /assets/Placeholder.png ",
    ] {
        assert!(dummy_photo(&h, src));
    }
    for src in ["", "  ", "https://placeholder.invalid/file", "not a url"] {
        assert!(!dummy_photo(&h, src));
    }
    assert!(needs_photo(&h, "", "", "p"));
    assert!(!needs_photo(&h, " ", "", "p"));
    assert!(!needs_photo(&h, "", "existing", "p"));
    assert!(!needs_photo(&h, "", "", ""));
}

#[test]
fn photos() {
    let h = Fixture::new();
    let mut s = h.state();
    s.page.businesses = vec![
        json!({"id":"a","googlePlacesId":"p","photo":"cdn.example.com/x","phone":"keep"}),
        json!({"id":"b","photo":"valid"}),
        json!({"id":"c"}),
        json!({"id":"d"}),
    ];
    let jobs = s.photo_reads(&[
        json!({"businessId":"a","businessGooglePlacesId":"other","businessPhoto":"valid"}),
        json!({"businessId":"b","businessGooglePlacesId":"skip"}),
        json!({"businessId":"c","businessGooglePlacesId":"q"}),
        json!({"businessId":"d","businessGooglePlacesId":"p"}),
    ]);
    assert_eq!(jobs.len(), 2);
    h.push(json!({"placeId":"p","photoUrl":"first","phoneNumber":"new","website":"site"}));
    h.push(json!({}));
    h.push(json!({"photoUrl":"second"}));
    for job in jobs {
        if let Some(next) = s.finish_photo(job.read()) {
            assert!(s.finish_photo(next.read()).is_none());
        }
    }
    assert_eq!(
        h.calls.take(),
        [
            json!(["details", "p"]),
            json!(["details", "q"]),
            json!(["image", "q"])
        ]
    );
    assert_eq!(s.page.businesses[0]["phone"], "keep");
    assert_eq!(s.page.businesses[0]["website"], "site");
    assert_eq!(s.page.businesses[0]["photo"], "first");
    assert_eq!(s.page.businesses[1]["photo"], "valid");
    assert_eq!(s.page.businesses[3]["photo"], "second");
    assert_eq!(s.fallbacks()["a"], "first");
    assert_eq!(s.fallbacks()["c"], "second");
    assert!(!s.fallbacks().contains_key("d"));
    assert!(s.request_photo("p", "d").is_none());
    assert!(s.request_photo("", "d").is_none());
}

#[test]
fn disposal() {
    let h = Fixture::new();
    let mut s = h.state();
    s.set_fallbacks([("a".into(), "manual".into())].into());
    let job = s.request_photo("p", "a").unwrap();
    let retry = s.finish_photo(job.read()).unwrap();
    assert!(s.finish_photo(retry.read()).is_none());
    assert_eq!(s.fallbacks()["a"], "manual");
    assert!(s.request_photo("p", "a").is_none());
    s.dispose_photos();
    let delayed = s.request_photo("p", "a").unwrap();
    h.push(json!({"photoUrl":"late"}));
    let reply = delayed.read();
    let pending = s.request_photo("q", "b").unwrap();
    s.dispose_photos();
    assert!(s.finish_photo(reply).is_none());
    assert!(s.finish_photo(pending.read()).is_none());
    assert!(s.fallbacks().is_empty());
    assert_eq!(h.calls.borrow().len(), 3);
    let cancelled = s.request_photo("r", "a").unwrap();
    h.cancelled.set(true);
    assert!(s.finish_photo(cancelled.read()).is_none());
}

#[test]
fn property_presence() {
    let h = Fixture::new();
    let mut s = h.state();
    let row = json!({"id":"a","googlePlacesId":"p","phone":null});
    s.page.upsert(row.clone());
    let keys = |page: &Page| ObjectRef::Business(page, &page.businesses[0]).undefined_keys();
    assert!(keys(&s.page).is_empty());
    h.push(json!({"placeId":"p","photoUrl":"image"}));
    let job = s.request_photo("p", "a").unwrap();
    assert!(s.finish_photo(job.read()).is_none());
    assert_eq!(keys(&s.page), ["website"]);
    assert_eq!(s.page.businesses[0].get("phone"), Some(&V::Null));
    h.push(json!([row]));
    let request = s.discover(Search::default());
    let result = s.finish(request.read()).unwrap();
    assert_eq!(ObjectRef::Discovery(&result).undefined_keys(), ["meta"]);
    assert!(
        ObjectRef::Discovery(&json!({"meta":null}))
            .undefined_keys()
            .is_empty()
    );
    assert!(keys(&s.page).is_empty());
    h.push(json!({"windows":[{"startTime":"bad"}]}));
    s.finish(s.slots("a", "s", "d").read()).unwrap();
    let window = &s.page.availability[0]["slotsByDate"]["d"][0];
    assert_eq!(
        ObjectRef::Window(window).undefined_keys(),
        ["startTimeUtc", "endTimeUtc"]
    );
}
