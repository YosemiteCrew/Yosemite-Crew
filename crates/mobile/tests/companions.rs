use serde_json::{Value as V, json};
use std::cell::{Cell, RefCell};
use yc_mobile::companions::*;
use yc_shared::companion::Date;

fn owner() -> Owner {
    Owner {
        parent: "a /é!".into(),
        generation: 1,
    }
}
fn patient() -> V {
    json!({"resourceType":"Patient","animal":{"breed":{"text":"Mix"}},"name":[{"text":"Pip"}],"birthDate":"2024-02-29"})
}
struct App {
    access: Cell<Access>,
    change: &'static str,
    data: Result<V, &'static str>,
    calls: RefCell<Vec<V>>,
    cache: Option<String>,
    fail_write: bool,
}
impl App {
    fn new(data: V) -> Self {
        Self {
            access: Cell::new(Access::Online),
            change: "",
            data: Ok(data),
            calls: RefCell::default(),
            cache: None,
            fail_write: false,
        }
    }
    fn event(&self, name: &str, key: &str, data: V) {
        self.calls.borrow_mut().push(json!([name, key, data]));
        if self.change == name {
            self.access.set(Access::Replaced)
        }
    }
}
impl Host for App {
    fn access(&self, o: &Owner) -> Access {
        if *o == owner() {
            self.access.get()
        } else {
            Access::Replaced
        }
    }
    fn get(&self, _: &Owner, p: &str) -> Result<V, &'static str> {
        self.event("GET", p, V::Null);
        self.data.clone()
    }
    fn read(&self, _: &Owner, key: &str) -> Result<Option<String>, &'static str> {
        self.event("read", key, V::Null);
        Ok(self.cache.clone())
    }
    fn write(&self, _: &Owner, key: &str, s: &str) -> Result<(), &'static str> {
        self.event("write", key, serde_json::from_str(s).unwrap());
        if self.fail_write { Err("full") } else { Ok(()) }
    }
    fn resolve_local(&self, s: &str) -> Option<Date> {
        format!("{s}+05:30").parse().ok()
    }
    fn now(&self) -> Date {
        Date::from_unix_ms(0).unwrap()
    }
    fn image(&self, s: &str) -> String {
        s.to_owned()
    }
}
fn refresh(c: &mut Companions, a: &App) -> Result<(), &'static str> {
    let t = c.begin(a)?;
    c.fetch_companions(a, t)
}

#[test]
fn profile() {
    let mut p = patient();
    p["animal"]["species"] = json!({"text":"cat"});
    p["animal"]["genderStatus"] = json!({"text":"neutered"});
    p["birthDate"] = json!("2024-03-01T01:00:00");
    p["extension"] = json!([
 {"url":"http://example.org/fhir/StructureDefinition/companion-insurance","extension":[{"url":"isInsured","valueBoolean":true},{"url":"companyName","valueString":"Example"}]},
 {"url":"http://example.org/fhir/StructureDefinition/companion-source","valueString":"friends_family"}]);
    let a = App::new(p);
    let old = json!({"id":"p/1","userId":owner().parent,"gender":"female","speciesCode":"f","createdAt":"then","insurancePolicyNumber":"abc","profileImage":"file:///x/Companion/x.JpG?q"});
    let v = get_by_id(&a, &owner(), "p/1", Some(&old)).unwrap();
    assert_eq!(a.calls.borrow()[0][1], "/fhir/v1/companion/p/1");
    assert_eq!(v["category"], "cat");
    assert_eq!(v["breed"]["speciesCode"], "f");
    assert_eq!(v["origin"], "friends-family");
    assert_eq!(v["insuredStatus"], "insured");
    assert_eq!(v["neuteredStatus"], "neutered");
    assert_eq!(v["insuranceCompany"], "Example");
    assert_eq!(v["insurancePolicyNumber"], "abc");
    assert_eq!(v["dateOfBirth"], "2024-02-29T19:30:00.000Z");
    assert_eq!(
        v["profileImage"],
        "https://d2kyjiikho62xx.cloudfront.net/Companion/x.JpG"
    );
    assert_eq!(v["createdAt"], "then");
    assert_eq!(v["gender"], "female");
    for id in ["", "a/..", "%2E", "a?b"] {
        assert!(get_by_id(&a, &owner(), id, None).is_err())
    }
}
#[test]
fn profile_photo_matches_the_list_across_text_boundaries() {
    let upload = "https://d2kyjiikho62xx.cloudfront.net/companion/a.jpg";
    let remote = "\u{feff}https://example.invalid/companion/a.jpg#i";
    let mut cases = vec![
        (remote.to_owned(), remote.to_owned()),
        (
            "\u{85}https://example.invalid/companion/a.jpg#i".to_owned(),
            upload.to_owned(),
        ),
    ];
    for boundary in ['\n', '\r', '\u{2028}', '\u{2029}'] {
        let split = format!("file:///tmp/companion/test{boundary}extra.png");
        cases.push((split.clone(), split));
        cases.push((
            format!("companion/old{boundary}companion/a.jpg"),
            upload.to_owned(),
        ));
    }
    for (source, expected) in cases {
        let mut p = patient();
        p["id"] = json!("a");
        p["photo"] = json!([{"url":source}]);
        let detail = get_by_id(&App::new(p.clone()), &owner(), "a", None).unwrap();
        let list = list_by_parent(&App::new(json!([p])), &owner()).unwrap();
        assert_eq!(detail["profileImage"], expected);
        assert_eq!(list, [detail]);
    }
}

#[test]
fn ordered_lists() {
    let mut p = patient();
    p["animal"]["species"] = json!({"text":"horse"});
    p["gender"] = json!("female");
    p["photo"] = json!([{"url":"https://example.invalid/x"}]);
    let mut q = patient();
    q["gender"] = json!("male");
    q["photo"] = json!([{"url":"local.png"}]);
    let a = App::new(json!({"data":{"companions":[p,q]},"results":[]}));
    let rows = list_by_parent(&a, &owner()).unwrap();
    assert_eq!(
        a.calls.borrow()[0][1],
        "/fhir/v1/parent/a%20%2F%C3%A9!/companions"
    );
    assert_eq!(rows[0]["breed"]["speciesName"], "Horse");
    assert_eq!(rows[1]["category"], "dog");
    assert_eq!(rows[1]["id"], "Pip");
    assert!(rows[1]["breed"].get("speciesCode").is_none());
    assert_eq!(rows[1]["profileImage"], "local.png");
    assert_eq!(
        list_by_parent(&App::new(json!([{}])), &owner()).unwrap_err(),
        "Invalid payload. Expected FHIR Patient resource."
    );
}
#[test]
fn refresh_and_reset() {
    let mut c = Companions::new(owner());
    let mut a = App::new(json!([patient()]));
    c.select(&a, Some("Pip".into())).unwrap();
    refresh(&mut c, &a).unwrap();
    assert_eq!(
        a.calls.borrow()[1],
        json!(["write", "companions_a /é!", c.state(&a).unwrap().companions])
    );
    a.data = Err("offline");
    a.cache = Some("broken".into());
    assert_eq!(refresh(&mut c, &a), Err("offline"));
    c.clear_error();
    let s = c.state(&a).unwrap();
    assert!(s.has_loaded && s.error.is_none() && s.companions.len() == 1);
    assert_eq!(s.load_error, Some("offline"));
    let t = c.begin(&a).unwrap();
    let s = c.state(&a).unwrap();
    assert!(s.loading && s.load_error.is_none());
    a.data = Ok(V::Null);
    c.fetch_companions(&a, t).unwrap();
    let s = c.state(&a).unwrap();
    assert!(s.companions.is_empty() && s.has_loaded && !s.loading);
    assert_eq!(s.selected_companion_id.as_deref(), Some("Pip"));
    c.reset();
    assert!(!c.state(&a).unwrap().has_loaded);
}
#[test]
fn offline_owner() {
    let mut a = App::new(json!([]));
    a.access.set(Access::Offline);
    a.cache = Some(
        json!([{"_id":"a"},{"companionId":"b"},{"identifier":[{"value":"c"}]},{"name":"d"},{}])
            .to_string(),
    );
    let mut c = Companions::new(owner());
    refresh(&mut c, &a).unwrap();
    assert_eq!(a.calls.borrow().len(), 1);
    let ids: Vec<_> = c
        .state(&a)
        .unwrap()
        .companions
        .iter()
        .map(|v| v["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["a", "b", "c", "d", ""]);
    a.access.set(Access::Online);
    a.fail_write = true;
    refresh(&mut c, &a).unwrap();
    assert_eq!(a.calls.borrow()[3][0], "read");
    for raw in [json!([]), json!([{"userId":"other"}]), json!([null])] {
        a.cache = Some(raw.to_string());
        assert_eq!(refresh(&mut c, &a), Err("full"))
    }
}
#[test]
fn stale_requests() {
    let mut c = Companions::new(owner());
    let mut a = App::new(json!([patient()]));
    let first = c.begin(&a).unwrap();
    let next = c.begin(&a).unwrap();
    assert_eq!(c.fetch_companions(&a, first), Err("Stale request"));
    c.reset();
    assert!(c.fetch_companions(&a, next).is_err());
    for status in [
        Access::Missing,
        Access::Expired,
        Access::Revoked,
        Access::Replaced,
    ] {
        a.access.set(status);
        assert!(refresh(&mut c, &a).is_err())
    }
    assert!(a.calls.borrow().is_empty());
    for (effect, n) in [("GET", 1), ("write", 2), ("read", 1)] {
        a.calls.borrow_mut().clear();
        a.access.set(if effect == "read" {
            Access::Offline
        } else {
            Access::Online
        });
        a.cache = Some("[{}]".into());
        a.change = effect;
        assert!(refresh(&mut c, &a).is_err());
        assert!(c.state(&a).is_err());
        assert_eq!(a.calls.borrow().len(), n);
    }
}
