#[path = "support/postgres.rs"]
mod fixture;
#[path = "support/projection.rs"]
mod projection;

use postgres::GenericClient;
use serde_json::{Value, json, to_value};
use yc_backend::parent_read::{Actor, Request, read_postgres};
use yc_shared::parent::PARENT_ALERTS_EXTENSION_URL;

fn check(
    db: &mut impl GenericClient,
    actor: Actor<'_>,
    request: Request<'_>,
    expected: u16,
) -> Value {
    let reply = read_postgres(db, Some(actor), request);
    assert_eq!(reply.status, expected);
    to_value(reply.body).unwrap()
}

fn practice(id: &str) -> Actor<'_> {
    Actor::Practice {
        user_id: "staff",
        organisation_id: id,
    }
}

fn mobile(user_id: &str) -> Actor<'_> {
    Actor::Mobile { user_id }
}

fn get(id: &str) -> Request<'_> {
    Request::Practice { id: Some(id) }
}

fn own(id: &str) -> Request<'_> {
    Request::Mobile { id: Some(id) }
}

fn matches(db: &mut impl GenericClient, text: &str) -> Vec<String> {
    let data = check(
        db,
        practice("north"),
        Request::Search {
            name: Some(&json!(text)),
        },
        200,
    );
    let mut ids = data
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    ids.sort();
    ids
}

const RECORDS: &str = include_str!("parent_read/records.sql");

#[test]
fn mobile_reads_only_an_unambiguous_link_including_repeated_same_parent() {
    let (_cluster, mut db) = projection::start(&[RECORDS]);
    assert!(
        db.query_one(
            r#"SELECT NOT has_table_privilege('"Parent"', 'UPDATE')"#,
            &[]
        )
        .unwrap()
        .get::<_, bool>(0)
    );
    for user in ["multiple", "mixed", "empty", "missing"] {
        assert_eq!(
            check(&mut db, mobile(user), own("one"), 404),
            json!({"message":"Parent not found."})
        );
    }
    check(&mut db, mobile("owner"), own("two"), 404);
    let expected = check(&mut db, mobile("owner"), own("one"), 200);
    assert_eq!(check(&mut db, mobile("alias"), own("one"), 200), expected);
    assert_eq!(expected["id"], "one");
    assert_eq!(
        check(&mut db, mobile("earlier"), own("ancient"), 200)["birthDate"],
        "+010000-01-02"
    );
}

#[test]
fn practice_needs_both_current_links_on_the_same_companion() {
    let (_cluster, mut db) = projection::start(&[RECORDS]);
    for id in ["three", "four", "five", "unknown"] {
        check(&mut db, practice("north"), get(id), 404);
    }
    check(&mut db, practice("south"), get("one"), 404);
    assert_eq!(
        check(&mut db, practice("south"), get("five"), 200)["id"],
        "five"
    );
    assert_eq!(matches(&mut db, "ari"), ["one", "two"]);
}

#[test]
fn name_search_treats_wildcards_and_escape_characters_literally() {
    let (_cluster, mut db) = projection::start(&[RECORDS]);
    assert_eq!(matches(&mut db, " ARI_ "), ["one"]);
    assert_eq!(matches(&mut db, "%"), ["two"]);
    assert_eq!(matches(&mut db, r"PLUS\LITERAL"), ["two"]);
    assert!(matches(&mut db, "Ar%").is_empty());
    assert_eq!(matches(&mut db, "lEe"), ["two"]);
    assert_eq!(matches(&mut db, "EXAMPLE.INVALID"), ["one", "two"]);
}

#[test]
fn profile_retains_coordinates_and_utc_day_across_session_timezones() {
    let (_cluster, mut db) = projection::start(&[RECORDS]);
    let mut tx = db.transaction().unwrap();
    tx.batch_execute("SET LOCAL TIME ZONE 'Pacific/Auckland'")
        .unwrap();
    let mut profile = check(&mut tx, practice("north"), get("one"), 200);
    assert_eq!(profile["birthDate"], "1969-12-31");
    assert_eq!(
        profile["address"][0]["extension"][0]["extension"][0]["valueDecimal"],
        0
    );
    assert_eq!(
        profile["address"][0]["extension"][0]["extension"][1]["valueDecimal"],
        -73.625
    );
    assert_eq!(profile["address"][0]["city"], "Å");
    assert!(profile["address"][0].get("country").is_none());
    assert_eq!(profile["telecom"][1]["value"], "ari@example.invalid");
    assert_eq!(profile["photo"][0]["url"], "urn:fixture:image");
    assert_eq!(profile["extension"][0]["valueBoolean"], true);
    assert_eq!(profile["extension"][1]["valueString"], "Pacific/Auckland");
    let alert = profile["extension"].as_array_mut().unwrap().pop().unwrap();
    assert_eq!(alert["url"], PARENT_ALERTS_EXTENSION_URL);
    let data = check(
        &mut tx,
        practice("north"),
        Request::Search {
            name: Some(&json!("Lane")),
        },
        200,
    );
    assert_eq!(data[0]["extension"][2], alert);
    tx.commit().unwrap();
    assert_eq!(check(&mut db, mobile("owner"), own("one"), 200), profile);
    let second = check(&mut db, practice("north"), get("two"), 200);
    assert!(second.get("address").is_none() && second.get("birthDate").is_none());
}

#[test]
fn invalid_notes_and_storage_failures_do_not_return_partial_profiles() {
    let (_cluster, mut db) = projection::start(&[RECORDS]);
    assert_eq!(
        check(&mut db, mobile("bad-owner"), own("bad"), 200)["id"],
        "bad"
    );
    let staff = practice("other");
    assert_eq!(
        check(&mut db, staff, get("bad"), 500),
        json!({"message":"Unable to fetch parent."})
    );
    let name = json!("invalid");
    let search = Request::Search { name: Some(&name) };
    assert_eq!(
        check(&mut db, staff, search, 500),
        json!({"message":"Unable to search companions."})
    );
    let mut tx = db.transaction().unwrap();
    tx.batch_execute("SET LOCAL search_path TO pg_catalog")
        .unwrap();
    assert_eq!(
        check(&mut tx, practice("north"), get("one"), 500),
        json!({"message":"Unable to fetch parent."})
    );
    tx.rollback().unwrap();
    assert_eq!(
        check(&mut db, practice("north"), get("one"), 200)["id"],
        "one"
    );
}
