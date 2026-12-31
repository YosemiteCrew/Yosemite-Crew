use super::{Cluster, setup};
use bytes::Bytes;
use http::Request;
use http_body_util::{BodyExt, Full};
use postgres::Client;
use serde_json::{Value as V, json};
use std::{num::NonZeroU16, sync::Arc};
use yc_auth::{Context, Primary, Profile, Provider, Session};
use yc_backend::availability_api::{
    Timestamp,
    persistence::identity::Principal,
    transport::{VerifiedSession, serve_postgres, session::StaffRequests},
};
use yc_shared::rooms::{
    Kind::{Group, Room, Unit},
    to_location,
};

struct Staff;
impl Primary for Staff {
    fn get(&self, _: &mut Context<'_>) -> yc_auth::Result<Option<Session>> {
        Ok(Some(Session {
            provider: Provider::Cognito,
            provider_user_id: "old-staff".into(),
            app_user_id: "reader".into(),
            auth_profile: Some(Profile::Web),
            login_method: "unknown".into(),
            roles: vec!["OWNER".into()],
            permissions: vec!["room:edit:any".into()],
            claims: Default::default(),
            email: None,
            email_verified: None,
            first_name: None,
            last_name: None,
            mfa: None,
        }))
    }
}

struct Practice {
    cluster: Arc<Cluster>,
    runtime: tokio::runtime::Runtime,
    service: StaffRequests,
    db: Client,
}

impl Practice {
    fn start() -> Self {
        Self::from_store(setup())
    }

    fn directory() -> Self {
        let mut practice = Self::from_store(super::projection::start(&[
            include_str!("../speciality/storage.sql"),
            include_str!("../speciality/products.sql"),
        ]));
        practice.service = practice
            .service
            .with_name_order(|left, right| left.to_lowercase().cmp(&right.to_lowercase()));
        practice
    }

    fn from_store((cluster, mut db): (Cluster, Client)) -> Self {
        db.batch_execute(
            r#"INSERT INTO "UserOrganization"
            ("practitionerReference","organizationReference",active,id,"roleCode","updatedAt")
            VALUES ('reader','Organization/a',true,'profile','VETERINARIAN',now())"#,
        )
        .unwrap();
        Self {
            cluster: Arc::new(cluster),
            runtime: tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap(),
            service: StaffRequests::new(Staff, None, NonZeroU16::MIN),
            db,
        }
    }

    fn send(&self, method: &str, path: &str, header: &[&str], data: V, expected: u16) -> V {
        let mut builder = Request::builder()
            .method(method)
            .uri(format!("/fhir/v1/{path}"))
            .header("content-type", "application/json");
        for org in header {
            builder = builder.header("x-org-id", org.as_bytes());
        }
        let bytes = if data.is_null() {
            Bytes::new()
        } else {
            Bytes::from(data.to_string())
        };
        let request = builder.body(Full::new(bytes)).unwrap();
        let db = Arc::clone(&self.cluster);
        let checkout = move || {
            let mut connection = db.session(false);
            connection
                .batch_execute("SET lock_timeout='500ms'")
                .unwrap();
            Ok(Box::new(connection))
        };
        let at = Timestamp::from_millis(100).unwrap();
        let response = self.runtime.block_on(async {
            if method == "HEAD" && path.starts_with("room-unit") {
                serve_postgres(
                    request,
                    at,
                    |_| {
                        Ok(Some(VerifiedSession {
                            principal: Principal::Mapped("reader".into()),
                            auth_profile: Some("pims_web".into()),
                        }))
                    },
                    checkout,
                )
                .await
            } else {
                self.service
                    .serve(request, at, checkout)
                    .await
                    .ok()
                    .unwrap()
            }
        });
        let (parts, body) = response.into_parts();
        let bytes = self.runtime.block_on(body.collect()).unwrap().to_bytes();
        assert_eq!(
            parts.status.as_u16(),
            expected,
            "{method} {path}: {bytes:?}"
        );
        assert_eq!(parts.headers["cache-control"], "no-store");
        let length = parts.headers["content-length"]
            .to_str()
            .unwrap()
            .parse::<usize>()
            .unwrap();
        if method == "HEAD" {
            assert!(bytes.is_empty());
            return json!(length);
        }
        assert_eq!(length, bytes.len());
        serde_json::from_slice(&bytes).unwrap()
    }
}

#[test]
fn speciality_reads_route_through_the_selected_practice() {
    let app = Practice::directory();
    let responses: V = serde_json::from_str(include_str!("../speciality/responses.json")).unwrap();
    let path = "speciality?organization=Organization%2Fa";
    let list = app.send("GET", path, &["a"], V::Null, 200);
    assert_eq!(list, responses["active"]);
    assert_eq!(list["total"], 2);
    assert_eq!(list["entry"][0]["fullUrl"], "/fhir/v1/speciality/a");
    assert_eq!(list["entry"][1]["resource"]["id"], "z");
    assert_eq!(
        app.send("HEAD", path, &["a"], V::Null, 200),
        list.to_string().len()
    );
    let older = app.send(
        "GET",
        "speciality/organization/a/?active=false&name=Snow",
        &["b"],
        V::Null,
        200,
    );
    assert_eq!(older["total"], 1);
    assert_eq!(older, responses["archived"]);
    assert_eq!(older["entry"][0]["resource"]["id"], "b");
    let detail = app.send("GET", "speciality/z?organisationId=a", &[], V::Null, 200);
    assert_eq!(detail, responses["detail"]);
    assert_eq!(detail["resourceType"], "Organization");
    assert_eq!(detail["partOf"]["reference"], "Organization/a");
    assert_eq!(detail["id"], "z");
    let missing = app.send("GET", "speciality/x", &["a"], V::Null, 404);
    assert_eq!(missing["error"]["code"], "NOT_FOUND");
    assert_eq!(missing, responses["missing"]);
}

#[test]
fn speciality_reads_check_current_permissions_and_ordering() {
    let mut app = Practice::directory();
    let path = "speciality/organization/a";
    for (url, org, status) in [
        ("speciality?organization=a", &[][..], 400),
        ("speciality?organisationId=a", &[], 400),
        ("speciality?organization=b", &["a"], 403),
        ("speciality/z?organization=Organization/b", &["a"], 403),
        ("speciality/organization/b", &["a"], 403),
        ("speciality/z", &["a", "b"], 400),
        ("speciality/organization/a/more", &["a"], 404),
    ] {
        app.send("GET", url, org, V::Null, status);
    }
    app.send("POST", path, &["a"], V::Null, 404);
    app.service = StaffRequests::new(Staff, None, NonZeroU16::MIN);
    app.send("GET", path, &[], V::Null, 503);
    app.service = app
        .service
        .with_name_order(|a, b| b.to_lowercase().cmp(&a.to_lowercase()));
    assert_eq!(
        app.send(
            "GET",
            "speciality/organization/a?pageSize=1",
            &[],
            V::Null,
            200
        )["entry"][0]["resource"]["id"],
        "z"
    );
    app.db.batch_execute(r#"UPDATE "UserOrganization" SET "revokedPermissions" = ARRAY['specialities:view:any'] WHERE id='profile'"#).unwrap();
    app.send("GET", path, &[], V::Null, 403);
    app.db
        .batch_execute(r#"UPDATE "UserOrganization" SET active=false WHERE id='profile'"#)
        .unwrap();
    assert_eq!(
        app.send("GET", path, &[], V::Null, 403)["message"],
        "You are not associated with this organisation"
    );
}

#[test]
fn lists_and_detail_follow_original_route_order() {
    let app = Practice::start();
    let rooms = "organisation-room/organization/a";
    let all = app.send("GET", rooms, &["other"], V::Null, 200);
    assert_eq!(all.as_array().unwrap().len(), 3);
    assert!(
        all.as_array()
            .unwrap()
            .iter()
            .all(|v| v["managingOrganization"]["reference"] == "Organization/a")
    );
    assert_eq!(
        app.send("GET", &format!("{rooms}/r/"), &[], V::Null, 200)["name"],
        "Ward"
    );
    assert_eq!(
        app.send("GET", &format!("{rooms}/summary"), &[], V::Null, 403)["message"],
        "Forbidden"
    );
    let list = app.send(
        "GET",
        "room-unit?roomId=r&organisationId=other",
        &["a"],
        V::Null,
        200,
    );
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert_eq!(
        app.send("HEAD", "room-unit?roomId=r", &["a"], V::Null, 200),
        json!(list.to_string().len())
    );
    for key in ["organizationId", "organisationId"] {
        let groups = app.send(
            "GET",
            &format!("room-unit-group/?{key}=a&roomId=r"),
            &[],
            V::Null,
            200,
        );
        assert_eq!(groups.as_array().unwrap().len(), 1);
        assert_eq!(groups[0]["id"], "g");
    }
    for path in [
        "room-unit//",
        "room-unit/w",
        "organisation-room/organization/",
        "organisation-room/organization/a/r/x",
        "room-unit-group/a/b",
    ] {
        app.send("GET", path, &["a"], V::Null, 404);
    }
}

#[test]
fn assignments_and_deletions_follow_the_stored_practice() {
    let app = Practice::start();
    for (kind, path, attrs, foreign) in [
        (
            Group,
            "room-unit-group",
            json!({"organisationId":"a","roomId":"r","name":"Rows","unitCount":4}),
            "f",
        ),
        (
            Unit,
            "room-unit",
            json!({"organisationId":"a","roomId":"r","displayName":"Chair","code":"CHAIR"}),
            "w",
        ),
    ] {
        let mut resource = to_location(kind, &attrs);
        let created = app.send("POST", path, &["a"], resource.clone(), 201);
        let item = format!("{path}/{}", created["id"].as_str().unwrap());
        resource["name"] = json!("Revised");
        assert_eq!(
            app.send("PUT", &item, &["other"], resource.clone(), 200)["name"],
            "Revised"
        );
        app.send("PUT", &format!("{path}/{foreign}"), &["a"], resource, 403);
        app.send("DELETE", &format!("{path}/{foreign}"), &["a"], V::Null, 403);
        assert_eq!(
            app.send("DELETE", &item, &[], V::Null, 200)["id"],
            created["id"]
        );
        let missing = app.send("DELETE", &item, &[], V::Null, 404);
        assert_eq!(
            missing["message"],
            if kind == Unit {
                "Room unit not found"
            } else {
                "Room unit group not found"
            }
        );
    }
}

#[test]
fn practice_edits_require_live_grants_and_commit_once() {
    let mut app = Practice::start();
    let mut location = to_location(
        Room,
        &json!({"type":"ICU","name":"North","organisationId":"a"}),
    );
    location["organisationId"] = json!(" a ");
    let created = app.send("POST", "organisation-room", &[], location.clone(), 201);
    let id = created["id"].as_str().unwrap();
    let edit = format!("organisation-room/{id}");
    let detail = format!("organisation-room/organization/a/{id}");
    location["name"] = json!("South");
    assert_eq!(
        app.send("PUT", &edit, &["a"], location.clone(), 200)["name"],
        "South"
    );
    let toggle = format!("{detail}/availability");
    app.send("PATCH", &toggle, &[], V::Null, 200);
    let available = |db: &mut Client| {
        db.query_one(
            r#"SELECT "availableNow" FROM "OrganisationRoom" WHERE id=$1"#,
            &[&id],
        )
        .unwrap()
        .get::<_, bool>(0)
    };
    assert!(!available(&mut app.db));
    app.db.batch_execute(r#"UPDATE "UserOrganization" SET "revokedPermissions"=ARRAY['room:edit:any'] WHERE id='profile'"#).unwrap();
    assert_eq!(
        app.send("PATCH", &toggle, &[], V::Null, 403)["message"],
        "Forbidden – insufficient permissions"
    );
    assert!(!available(&mut app.db));
    app.send("DELETE", &edit, &["a"], V::Null, 403);
    assert_eq!(app.send("GET", &detail, &[], V::Null, 200)["name"], "South");
    app.db
        .batch_execute(r#"UPDATE "UserOrganization" SET active=false WHERE id='profile'"#)
        .unwrap();
    assert_eq!(
        app.send("GET", &detail, &[], V::Null, 403)["message"],
        "You are not associated with this organisation"
    );
    app.db.batch_execute(r#"UPDATE "UserOrganization" SET active=true,"revokedPermissions"=NULL WHERE id='profile'"#).unwrap();
    assert_eq!(app.send("DELETE", &edit, &["a"], V::Null, 200)["id"], id);
    app.send("GET", &detail, &[], V::Null, 403);
}

#[test]
fn malformed_or_ambiguous_scope_never_selects_another_practice() {
    let app = Practice::start();
    let path = "room-unit";
    for body in [
        json!({}),
        json!([]),
        json!([{"organisationId":"a"},{"organisationId":"other"}]),
    ] {
        assert_eq!(
            app.send("GET", path, &[], body, 400)["message"],
            "Missing userId or organisationId"
        );
    }
    let same = json!([{"organisationId":" a "},null,{"organisationId":"a"}]);
    app.send("GET", path, &[], same, 200);
    app.send(
        "GET",
        "room-unit?organisationId=a",
        &["a", "other"],
        V::Null,
        400,
    );
    app.send(
        "GET",
        "room-unit?organisationId=a&organisationId=other",
        &[],
        V::Null,
        400,
    );
    app.send("GET", path, &["other"], V::Null, 403);
    app.send("GET", path, &["ø"], V::Null, 400);
    app.send("GET", "room-unit?roomId=b", &["a"], V::Null, 403);
    app.send("GET", "room-unit?roomId=r", &["a"], V::Null, 200);
}

#[test]
fn unavailable_ownership_and_membership_do_not_modify_the_room() {
    let mut app = Practice::start();
    app.db
        .batch_execute(
            r#"BEGIN;
        SELECT FROM "RoomUnit" WHERE id='u' FOR UPDATE;
        SELECT FROM "UserOrganization" WHERE id='profile' FOR UPDATE"#,
        )
        .unwrap();
    let path = "organisation-room/organization/a/r";
    assert_eq!(
        app.send("DELETE", "room-unit/u", &["a"], V::Null, 400)["message"],
        "Invalid id"
    );
    assert_eq!(
        app.send("DELETE", "organisation-room/r", &["a"], V::Null, 500)["message"],
        "Failed to resolve permissions"
    );
    app.db.batch_execute("ROLLBACK").unwrap();
    assert_eq!(app.send("GET", path, &[], V::Null, 200)["id"], "r");
    let units = app.send("GET", "room-unit?roomId=r", &["a"], V::Null, 200);
    assert!(
        units
            .as_array()
            .unwrap()
            .iter()
            .any(|unit| unit["id"] == "u")
    );
}
