use serde_json::{Value as V, json};
use yc_backend::speciality::*;
const NOW: &str = "2023-09-22T14:05:00.324Z";
const ACTOR: Actor = Actor {
    user: "user",
    organisation: "Organization/a",
    active: true,
    permissions: &["specialities:edit:any", "specialities:view:any"],
};
#[derive(Default)]
struct Memory {
    rows: Vec<Row>,
    trace: Vec<V>,
    fail: &'static str,
    archived: bool,
}
fn prune(mut v: V) -> V {
    v.as_object_mut().unwrap().retain(|_, x| !x.is_null());
    v
}
fn summary() -> Summary {
    Summary {
        id: "db".into(),
        organisation: "a".into(),
        fields: Fields {
            name: "Desk".into(),
            head_user_id: Some("h".into()),
            head_name: None,
            head_profile_pic_url: None,
            team_member_ids: Some(vec!["x".into()]),
        },
        active: false,
        active_services: 0,
        active_packages: 2,
        archived_services: 3,
        archived_packages: 4,
        created: NOW.into(),
        updated: NOW.into(),
    }
}
impl Directory for Memory {
    fn summary(&mut self, org: &str, id: &str) -> Result<Summary> {
        self.trace.push(json!(["summary", id, org]));
        if self.fail == "fetch" {
            return Err(Error::Unexpected);
        }
        match id {
            "error" => Err(Error::Catalog {
                status: 409,
                message: "Used".into(),
                code: None,
                details: Some(Box::new([("count".into(), json!(1))].into_iter().collect())),
            }),
            "empty-record" => Err(Error::Catalog {
                status: 409,
                message: "Used".into(),
                code: None,
                details: Some(Box::default()),
            }),
            "simple" => Err(Error::Catalog {
                status: 404,
                message: "Gone".into(),
                code: None,
                details: None,
            }),
            "code" => Err(Error::Catalog {
                status: 400,
                message: "Bad".into(),
                code: Some("INVALID".into()),
                details: None,
            }),
            _ => Ok(summary()),
        }
    }
    fn list(&mut self, org: &str, f: Filter) -> Result<Vec<Summary>> {
        let mut args = prune(json!({"status":f.status,"search":f.search}));
        for (key, n) in [("page", f.page), ("pageSize", f.page_size)] {
            if let Some(n) = n {
                args[key] = if n.is_nan() { V::Null } else { json!(n as i64) }
            }
        }
        self.trace.push(json!(["list", org, args]));
        if self.fail == "list" {
            return Err(Error::Unexpected);
        }
        let mut item = summary();
        if self.fail == "foreign" {
            item.organisation = "b".into()
        }
        Ok(vec![item])
    }
}
impl Catalog for Memory {
    fn save(&mut self, org: &str, id: Option<&str>, fields: Fields, active: bool) -> Result<Saved> {
        assert_eq!(org, "a");
        let mut data = prune(json!(fields));
        data["organisationId"] = json!(org);
        data["isActive"] = json!(active);
        self.trace.push(json!(["save", id, data]));
        if self.fail == "save" {
            return Err(Error::Unexpected);
        }
        Ok(Saved {
            id: "db".into(),
            organisation: if self.fail == "foreign" { "b" } else { org }.into(),
        })
    }
    fn delete(&mut self, org: &str, id: &str) -> Result<()> {
        self.trace.push(json!(["delete", id, org]));
        if self.fail == "delete" {
            return Err(Error::Unexpected);
        }
        Ok(())
    }
}
impl Store for Memory {
    fn find(&mut self, org: &str, lookup: Lookup) -> Result<Option<Row>> {
        let key = match lookup {
            Lookup::Fhir(k) | Lookup::Either(k) => k,
        };
        self.trace.push(json!(["find", key]));
        if self.fail == "find" {
            return Err(Error::Unexpected);
        }
        let mut row = self
            .rows
            .iter()
            .find(|r| {
                r.organisation == org
                    && (r.data.fhir_id.as_deref() == Some(key)
                        || matches!(lookup, Lookup::Either(_)) && r.id == key)
            })
            .cloned();
        if let Some(r) = &mut row {
            if self.fail == "foreign" {
                r.organisation = "b".into()
            }
            if self.fail == "wrong" {
                r.data.fhir_id = Some("wrong".into())
            }
        }
        Ok(row)
    }
    fn write(&mut self, org: &str, old: Option<&Row>, mut data: Data) -> Result<Change> {
        assert_eq!(org, "a");
        let mut v = json!(data.fields);
        v.as_object_mut().unwrap().remove("teamMemberIds");
        v["memberUserIds"] = json!(data.fields.team_member_ids);
        v["organisationId"] = json!(org);
        v["fhirId"] = json!(data.fhir_id);
        v["departmentMasterId"] = json!(data.department);
        v["services"] = json!(data.services);
        v["createdAt"] = json!(data.created);
        v["updatedAt"] = json!(data.updated);
        let id = if let Some(r) = old {
            self.trace.push(json!(["replace", r.id, prune(v)]));
            data.created = data.created.or(r.data.created.clone());
            data.fhir_id = data.fhir_id.or(r.data.fhir_id.clone());
            data.fields.head_user_id =
                data.fields
                    .head_user_id
                    .or(r.data.fields.head_user_id.clone());
            data.fields.team_member_ids =
                data.fields
                    .team_member_ids
                    .or(r.data.fields.team_member_ids.clone());
            data.services = data.services.or(r.data.services.clone());
            r.id.clone()
        } else {
            self.trace.push(json!(["insert", prune(v)]));
            format!("db{}", self.rows.len())
        };
        if self.fail == "write" {
            return Err(Error::Unexpected);
        }
        data.created.get_or_insert(NOW.into());
        data.updated.get_or_insert(NOW.into());
        let row = Row {
            id,
            organisation: org.into(),
            data,
        };
        if let Some(r) = self.rows.iter_mut().find(|r| r.id == row.id) {
            *r = row.clone()
        } else {
            self.rows.push(row.clone())
        }
        let mut change = Change {
            row,
            created: old.is_none(),
            previous_head: old.and_then(|r| r.data.fields.head_user_id.clone()),
        };
        if self.fail == "stale" {
            change.row.id = "wrong".into()
        }
        if self.fail == "misrouted" {
            change.row.organisation = "b".into()
        }
        Ok(change)
    }
    fn rows(&mut self, _: &str) -> Result<Vec<Row>> {
        self.trace.push(json!(["rows"]));
        Ok(self.rows.clone())
    }
    fn archive(&mut self, _: &str) -> Result<()> {
        self.archived = true;
        self.trace.push(json!(["archive"]));
        Ok(())
    }
    fn remove(&mut self, org: &str, row: &Row) -> Result<()> {
        self.trace.push(json!(["remove", row.id]));
        if self.fail == "remove" {
            return Err(Error::Unexpected);
        }
        self.rows
            .retain(|r| r.id != row.id || r.organisation != org);
        Ok(())
    }
    fn unlink_rooms(&mut self, _: &str, id: &str) -> Result<()> {
        self.trace.push(json!(["unlink", id]));
        Ok(())
    }
}
impl Services for Memory {
    fn active_services(&mut self, org: &str, key: &str) -> Result<Vec<Related>> {
        self.trace.push(json!(["active", key]));
        if self.fail == "service" {
            return Err(Error::Unexpected);
        }
        Ok(vec![Related {
            organisation: if self.fail == "foreign" { "b" } else { org }.into(),
            speciality: key.into(),
            active: self.fail != "inactive",
            resource: json!({"resourceType":"HealthcareService","id":"svc"}),
        }])
    }
    fn archive_services(&mut self, _: &str, key: &str) -> Result<()> {
        self.trace.push(json!(["archiveServices", key]));
        if self.fail == "archive" {
            return Err(Error::Unexpected);
        }
        Ok(())
    }
}
impl Notifications for Memory {
    fn head_assigned(&mut self, a: HeadAssigned) -> Result<()> {
        assert_eq!(a.organisation, "a");
        self.trace.push(json!(["assigned", a.user, a.speciality]));
        if self.fail == "notify" {
            return Err(Error::Unexpected);
        }
        Ok(())
    }
}
fn cases() -> V {
    serde_json::from_str(include_str!("speciality.json")).unwrap()
}
fn call(
    h: &mut Memory,
    a: Option<&Actor>,
    route: usize,
    id: &str,
    org: &str,
    q: &V,
    v: &V,
) -> Response {
    handle(
        h,
        a,
        route,
        Request {
            id,
            organisation: org,
            query: q,
            body: v,
            base_url: BASE,
        },
    )
}
#[test]
fn original_handlers() {
    let mut h = Memory::default();
    let tests = cases();
    for x in tests[0].as_array().unwrap() {
        let route = x[0].as_u64().unwrap() as usize;
        let (status, body) = call(
            &mut h,
            Some(&ACTOR),
            route,
            x[1].as_str().unwrap(),
            x[2].as_str().unwrap(),
            &x[3],
            &x[4],
        );
        assert_eq!(json!(status), x[5], "{route} {body}");
        assert_eq!(body, x[6], "{route}");
        assert_eq!(json!(h.trace), x[7], "{route}");
        h.trace.clear();
    }
    for x in tests[1].as_array().unwrap() {
        let v = match x[0].as_str().unwrap() {
            "getById" => get(&mut h, &ACTOR, "db0").unwrap().unwrap(),
            "update" => update(&mut h, &ACTOR, "db0", &x[1][1]).unwrap().unwrap(),
            "getAllByOrganizationId" => json!(with_services(&mut h, &ACTOR).unwrap()),
            "deleteAllByOrganizationId" => {
                archive_all(&mut h, &ACTOR).unwrap();
                assert!(h.archived);
                V::Null
            }
            "deleteSpeciality" => {
                delete_speciality(&mut h, &ACTOR, "f").unwrap();
                V::Null
            }
            _ => unreachable!(),
        };
        assert_eq!(v, x[2]);
        assert_eq!(json!(h.trace), x[3]);
        h.trace.clear();
    }
}

#[test]
fn authorized_practice() {
    let mut h = Memory::default();
    let body = &cases()[0][0][4];
    let empty = &V::Null;
    assert_eq!(call(&mut h, None, 0, "", "", empty, body).0, 401);
    let mut actor = Actor { user: "", ..ACTOR };
    assert_eq!(call(&mut h, Some(&actor), 0, "", "", empty, body).0, 400);
    actor.user = "a";
    actor.active = false;
    assert_eq!(call(&mut h, Some(&actor), 0, "", "", empty, body).0, 403);
    actor.active = true;
    actor.permissions = &["specialities:view:any"];
    for route in [0, 1, 4, 5] {
        assert_eq!(
            call(&mut h, Some(&actor), route, "db", "a", empty, body).0,
            403
        )
    }
    assert!(archive_all(&mut h, &actor).is_err());
    assert!(update(&mut h, &actor, "db", body).is_err());
    assert!(create_one(&mut h, &actor, body).is_err());
    assert!(delete_speciality(&mut h, &actor, "db").is_err());
    actor.permissions = &["specialities:edit:any"];
    assert!(get(&mut h, &actor, "db").is_err());
    assert!(with_services(&mut h, &actor).is_err());
    let mut other = body.clone();
    other["partOf"]["reference"] = json!("Organization/b");
    assert_eq!(
        call(
            &mut h,
            Some(&ACTOR),
            1,
            "",
            "",
            empty,
            &json!([body, other])
        )
        .0,
        403
    );
    assert_eq!(call(&mut h, Some(&ACTOR), 0, "", "", empty, &other).0, 403);
    other = body.clone();
    other["identifier"][1]["value"] = json!("b");
    assert_eq!(
        call(&mut h, Some(&ACTOR), 4, "db", "", empty, &other).0,
        403
    );
    assert_eq!(
        call(
            &mut h,
            Some(&ACTOR),
            2,
            "",
            "",
            &json!({"organization":"Organization/b"}),
            empty
        )
        .0,
        403
    );
    assert_eq!(
        call(&mut h, Some(&ACTOR), 5, "db", "b", empty, empty).0,
        403
    );
    assert!(h.trace.is_empty());
}
#[test]
fn retry_and_stale_head() {
    let mut h = Memory {
        fail: "notify",
        ..Default::default()
    };
    let body = &cases()[0][0][4];
    let (original, created) = create_one(&mut h, &ACTOR, body).unwrap();
    assert_eq!(h.trace.iter().filter(|x| x[0] == "assigned").count(), 1);
    assert!(created);
    let (again, created) = create_one(&mut h, &ACTOR, body).unwrap();
    assert!(!created);
    assert_eq!(again, original);
    assert_eq!(h.trace.iter().filter(|x| x[0] == "assigned").count(), 1);
    assert_eq!(h.rows.len(), 1);
    let mut change = body.clone();
    change["extension"][0]["extension"][0]["valueString"] = json!("other");
    for mode in ["find", "foreign", "wrong", "write", "stale", "misrouted"] {
        h.fail = mode;
        h.trace.clear();
        assert!(create_one(&mut h, &ACTOR, &change).is_err());
        assert!(h.trace.iter().all(|x| x[0] != "assigned"));
        if matches!(mode, "find" | "wrong" | "foreign") {
            assert_eq!(h.trace.len(), 1)
        }
    }
}
#[test]
fn rejected_fields() {
    let mut h = Memory::default();
    let body = &cases()[0][0][4];
    for pointer in [
        "/id",
        "/identifier/2/value",
        "/extension/0/extension/0/valueString",
        "/extension/0/extension/1/valueString",
        "/extension/0/extension/2/valueUrl",
        "/extension/1/extension/0/valueString",
        "/extension/6/extension/0/valueString",
    ] {
        let mut v = body.clone();
        *v.pointer_mut(pointer).unwrap() = json!("$");
        assert!(
            matches!(create_one(&mut h,&ACTOR,&v),Err(Error::Message(400,s)) if s.starts_with("Invalid character in")),
            "{pointer}"
        );
    }
    assert!(update(&mut h, &ACTOR, "x", &V::Null).is_err());
    assert!(get(&mut h, &ACTOR, " ").is_err());
    assert!(delete_speciality(&mut h, &ACTOR, "$").is_err());
    assert!(update(&mut h, &ACTOR, " ", body).is_err());
    assert!(h.trace.is_empty());
    assert!(update(&mut h, &ACTOR, "x", body).unwrap().is_none());
    assert!(get(&mut h, &ACTOR, "x").unwrap().is_none());
    assert!(matches!(
        delete_speciality(&mut h, &ACTOR, "x"),
        Err(Error::Message(404, _))
    ));
}
#[test]
fn related_failures() {
    let mut h = Memory::default();
    let body = &cases()[0][0][4];
    create_one(&mut h, &ACTOR, body).unwrap();
    for fail in ["service", "inactive", "foreign"] {
        h.fail = fail;
        assert!(with_services(&mut h, &ACTOR).is_err());
    }
    for fail in ["archive", "remove"] {
        h.trace.clear();
        h.fail = fail;
        assert!(delete_speciality(&mut h, &ACTOR, "f").is_err());
        assert_eq!(h.trace.len(), if fail == "archive" { 2 } else { 3 });
        assert_eq!(h.rows.len(), 1);
    }
    h.fail = "find";
    assert!(delete_speciality(&mut h, &ACTOR, "f").is_err());
    assert!(get(&mut h, &ACTOR, "f").is_err());
    assert!(update(&mut h, &ACTOR, "f", body).is_err());
    h.fail = "write";
    assert!(update(&mut h, &ACTOR, "f", body).is_err());
    h.fail = "";
    h.rows[0].organisation = "other".into();
    assert!(with_services(&mut h, &ACTOR).is_err());
}
#[test]
fn empty_conflict_details_remain_an_object() {
    let response = call(
        &mut Memory::default(),
        Some(&ACTOR),
        3,
        "empty-record",
        "a",
        &V::Null,
        &V::Null,
    );
    assert_eq!(
        response,
        (
            409,
            json!({"error":{"code":"CONFLICT","message":"Used","details":{}}})
        )
    );
}

#[test]
fn catalog_failures() {
    let body = &cases()[0][0][4];
    for (mode, route, id, status) in [
        ("foreign", 0, "", 403),
        ("foreign", 6, "", 403),
        ("save", 0, "", 500),
        ("fetch", 4, "db", 500),
        ("list", 2, "", 500),
        ("delete", 5, "db", 500),
        ("fetch", 3, "db", 500),
        ("", 3, "wrong", 500),
        ("", 4, "wrong", 500),
        ("", 99, "", 404),
    ] {
        let mut h = Memory {
            fail: mode,
            ..Default::default()
        };
        assert_eq!(
            call(&mut h, Some(&ACTOR), route, id, "a", &V::Null, body).0,
            status
        );
        if mode == "foreign" || mode == "save" {
            assert_eq!(h.trace.len(), 1)
        }
    }
}
