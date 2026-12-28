use super::{ACTOR, Client, Cluster, projection};
use serde_json::{Value as V, json};
use yc_backend::speciality::{
    Actor, BASE, Directory, Error, Filter, Request, read, storage::Specialities,
};

fn catalogue() -> (Cluster, Client) {
    projection::start(&[include_str!("storage.sql"), include_str!("products.sql")])
}

fn order(left: &str, right: &str) -> std::cmp::Ordering {
    left.to_lowercase().cmp(&right.to_lowercase())
}

fn directory(db: &mut Client) -> impl Directory + '_ {
    Specialities {
        client: db,
        practice: "a",
        compare: order,
    }
}

fn request<'a>(id: &'a str, query: &'a V) -> Request<'a> {
    Request {
        id,
        organisation: "a",
        query,
        body: &V::Null,
        base_url: BASE,
    }
}

#[test]
fn product_and_team_counts_follow_the_requested_view() {
    let (_c, mut db) = catalogue();
    let mut repo = directory(&mut db);
    for (id, members, totals) in [
        ("z", vec!["x", "h"], [1, 1, 1, 0]),
        ("b", vec![], [1, 0, 0, 1]),
    ] {
        let row = repo.summary("a", id).unwrap();
        assert_eq!(row.fields.team_member_ids.unwrap(), members);
        assert_eq!(row.active, id == "z");
        assert_eq!(row.created, "1970-01-01T00:00:00.000Z");
        assert_eq!(row.updated, "1970-01-01T00:00:00.123Z");
        assert_eq!(
            [
                row.active_services,
                row.active_packages,
                row.archived_services,
                row.archived_packages
            ],
            totals
        );
    }
    let current = repo
        .list(
            "a",
            Filter {
                search: None,
                status: None,
                page: None,
                page_size: None,
            },
        )
        .unwrap();
    assert_eq!(current[1].id, "z");
    assert_eq!(current[1].archived_services, 0);
    let (status, detail) = read(&mut repo, Some(&ACTOR), 3, request("z", &V::Null));
    assert_eq!(status, 200);
    assert_eq!(detail["resourceType"], "Organization");
    assert_eq!(detail["partOf"]["reference"], "Organization/a");
    assert_eq!(detail["id"], "z");
    assert_eq!(detail["meta"]["lastUpdated"], "1970-01-01T00:00:00.123Z");
}

#[test]
fn search_orders_before_paging_and_preserves_product_boundaries() {
    let (_c, mut db) = catalogue();
    let mut tx = db.transaction().unwrap();
    let mut repo = Specialities {
        client: &mut tx,
        practice: "a",
        compare: order,
    };
    for (filter, expected) in [
        (json!({}), "az"),
        (json!({"active":"true"}), "az"),
        (json!({"active":"false"}), "b"),
        (json!({"page":"2","pageSize":"1"}), "z"),
        (json!({"page":"1","pageSize":"1"}), "a"),
        (json!({"page":"4","pageSize":"1"}), ""),
        (json!({"page":"0","pageSize":"not a number"}), "az"),
        (json!({"name":"  Tím "}), "z"),
        (json!({"name":"wrap d6"}), "z"),
        (json!({"name":"Exam  Urgent"}), "z"),
        (json!({"name":"retired"}), ""),
        (json!({"name":"Foreign"}), ""),
        (json!({"name":"snow","active":"false"}), "b"),
        (json!({"name":"lost"}), ""),
        (json!({"name":"shelf"}), "a"),
    ] {
        let (status, body) = read(&mut repo, Some(&ACTOR), 6, request("", &filter));
        assert_eq!(status, 200, "{filter} {body}");
        let ids: String = body["entry"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["resource"]["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, expected, "{filter}");
        assert_eq!(body["total"], expected.len());
    }
    tx.rollback().unwrap();
}

#[test]
fn directory_rejects_foreign_and_unavailable_records() {
    let (_c, mut db) = catalogue();
    {
        let mut repo = directory(&mut db);
        for id in ["x", "missing"] {
            let response = read(&mut repo, Some(&ACTOR), 3, request(id, &V::Null));
            assert_eq!(
                response,
                (
                    404,
                    json!({"error":{"code":"NOT_FOUND","message":"Speciality not found."}})
                )
            );
        }
        for (org, id, msg) in [
            ("a", "", "specialityId is required."),
            ("a", "$bad", "Invalid specialityId."),
            ("  ", "z", "organisationId is required."),
        ] {
            assert!(matches!(repo.summary(org,id),Err(Error::Message(400,s)) if s==msg));
        }
        assert!(matches!(
            repo.summary("b", "x"),
            Err(Error::Message(403, _))
        ));
        let actor = Actor {
            permissions: &["specialities:edit:any"],
            ..ACTOR
        };
        assert_eq!(
            read(&mut repo, Some(&actor), 2, request("", &V::Null)).0,
            403
        );
        assert_eq!(read(&mut repo, None, 3, request("z", &V::Null)).0, 401);
        assert_eq!(
            read(&mut repo, Some(&ACTOR), 0, request("", &V::Null)).0,
            404
        );
        assert_eq!(
            read(
                &mut repo,
                Some(&ACTOR),
                2,
                request("", &json!({"organization":"Organization/b"}))
            )
            .0,
            403
        );
    }
    db.batch_execute(r#"UPDATE "Speciality" SET "memberUserIds"=ARRAY[NULL]::text[] WHERE id='z'"#)
        .unwrap();
    assert_eq!(
        read(
            &mut directory(&mut db),
            Some(&ACTOR),
            3,
            request("z", &V::Null)
        )
        .0,
        500
    );
    let (_c, mut no_products) = super::setup();
    assert_eq!(
        read(
            &mut directory(&mut no_products),
            Some(&ACTOR),
            2,
            request("", &V::Null)
        ),
        (500, json!({"message":"Unable to retrieve specialities."}))
    );
}
