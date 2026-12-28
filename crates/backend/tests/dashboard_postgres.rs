#[path = "support/postgres.rs"]
mod fixture;
#[path = "support/practice.rs"]
mod practice;
#[path = "support/projection.rs"]
mod projection;

use fixture::Cluster;
use jiff::tz::TimeZone;
use serde_json::{Value, json};
use yc_backend::dashboard_metrics::Zone;

const STOCK: &str = "/v1/dashboard/inventory/practice/turnover";
const PRODUCTS: &str = "/v1/dashboard/inventory/practice/products";
const TREND: &str = "/v1/dashboard/appointments/practice/trend";
const LEADERS: &str = "/v1/dashboard/appointment-leaders/practice";

fn setup(extra: &str) -> Cluster {
    projection::start(&[
        include_str!("practice_search/records.sql"),
        include_str!("dashboard/seed.sql"),
        extra,
    ])
    .0
}

fn read(db: &Cluster, path: &str) -> Value {
    let (_, bytes) = practice::exchange(db, "member", "GET", path, None, 200);
    serde_json::from_slice(&bytes).unwrap()
}

fn ms(value: &str) -> i64 {
    value.parse::<jiff::Timestamp>().unwrap().as_millisecond()
}

#[test]
fn report_calendar_uses_the_first_repeated_time_and_advances_missing_times() {
    let zone = TimeZone::get("America/New_York").unwrap();
    let repeated = ms("2024-11-03T01:30:00Z");
    assert_eq!(zone.utc_ms(repeated), Some(ms("2024-11-03T05:30:00Z")));
    assert_eq!(zone.local_ms(ms("2024-11-03T06:30:00Z")), Some(repeated));
    assert_eq!(
        zone.utc_ms(ms("2024-03-10T02:30:00Z")),
        Some(ms("2024-03-10T07:30:00Z"))
    );
    let last = 253_402_300_799_999;
    assert_eq!(TimeZone::UTC.utc_ms(last), Some(last));
    assert_eq!(
        TimeZone::get("Europe/Warsaw").unwrap().utc_ms(last),
        Some(last - 3_600_000)
    );
    assert_eq!(zone.utc_ms(last), None);
    assert_eq!(zone.utc_ms(i64::MAX), None);
    assert_eq!(zone.local_ms(i64::MIN), None);
}

#[test]
fn dashboard_reads_require_a_current_staff_identity_and_the_practice_grant() {
    let db = setup("");
    for route in [TREND, LEADERS, STOCK, PRODUCTS] {
        for (actor, status) in [
            ("anonymous", 401),
            ("", 400),
            ("inactive", 403),
            ("reader", 403),
        ] {
            practice::exchange(&db, actor, "GET", route, None, status);
        }
        practice::exchange(
            &db,
            "member",
            "GET",
            &route.replace("practice", "other"),
            None,
            403,
        );
    }
}

#[test]
fn trend_and_leaders_distinguish_completed_visits_and_repeated_filters() {
    let db = setup(
        r#"INSERT INTO "Appointment" VALUES
        ('a','practice','1970-01-01','{"id":"l"}','COMPLETED'),
        ('b','practice','1970-01-01','{"id":"l"}','CANCELLED'),
        ('c','practice','1970-01-01','{"id":"l"}','COMPLETED'),
        ('d','practice','1970-01-01','{"id":"m"}','COMPLETED'),
        ('e','other','1970-01-01','{"id":"elsewhere"}','COMPLETED'),
        ('f','practice','1970-01-01',NULL,'NO_SHOW')"#,
    );
    let series = read(&db, &format!("{TREND}?range=today&bucket=day"));
    assert_eq!(series.as_array().unwrap().len(), 1);
    assert_eq!(series[0]["completed"], 3);
    assert_eq!(series[0]["cancelled"], 1);
    assert!(series[0]["day"].is_number());
    let top = read(&db, &format!("{LEADERS}?limit=1"));
    assert_eq!(top, json!([{"staffId":"l","completedAppointments":2}]));
    assert_eq!(read(&db, &format!("{LEADERS}?limit=1&limit=2")), json!([]));
}

#[test]
fn annual_turnover_counts_consumption_only_and_head_uses_the_same_length() {
    let db = setup("");
    let path = format!("{STOCK}?year=2024&targetTurns=6.5");
    let (length, bytes) = practice::exchange(&db, "member", "GET", &path, None, 200);
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["year"], 2024);
    assert_eq!(value["turnsPerYear"], 3.4);
    assert_eq!(value["restockCycleDays"], 107);
    assert_eq!(value["targetTurnsPerYear"], 6.5);
    assert_eq!(
        value["trend"].as_array().unwrap().last().unwrap()["month"],
        "Nov"
    );
    let (head, empty) = practice::exchange(&db, "member", "HEAD", &path, None, 200);
    assert_eq!(head, length);
    assert!(empty.is_empty());
    let quiet = read(&db, &format!("{STOCK}?year=2023"));
    assert_eq!(quiet["turnsPerYear"], 0);
    assert_eq!(quiet["restockCycleDays"], Value::Null);
    assert_eq!(quiet["trend"], json!([]));
}

#[test]
fn product_turnover_uses_each_items_stock_and_keeps_zero_stock_visible() {
    let db = setup("");
    let page = read(&db, &format!("{PRODUCTS}?year=2024&limit=2"));
    let rows = page.as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.contains(&json!({"itemId":"zero","name":"Box","turnover":7})));
    assert!(rows.contains(&json!({"itemId":"tray","name":"Tray","turnover":3.5})));
    let all = read(&db, &format!("{PRODUCTS}?year=2024"));
    assert_eq!(all[2], json!({"itemId":"pack","name":"Pack","turnover":1}));
}

#[test]
fn dashboard_falls_through_for_unrelated_paths_and_write_methods() {
    let db = setup("");
    for (method, path) in [
        ("POST", STOCK),
        ("DELETE", TREND),
        ("GET", "/v1/dashboard/inventory/practice/unknown"),
    ] {
        let (_, bytes) = practice::exchange(&db, "member", method, path, None, 404);
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap(),
            json!({"message":"Not found"})
        );
    }
}

#[test]
fn unavailable_visits_or_items_never_look_like_empty_reports() {
    let db = setup(
        r#"ALTER TABLE "Appointment" RENAME TO "ArchivedAppointment";
           ALTER TABLE "InventoryItem" RENAME TO "ArchivedItem""#,
    );
    for path in [TREND, LEADERS, STOCK, PRODUCTS] {
        let (_, bytes) = practice::exchange(&db, "member", "GET", path, None, 500);
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap(),
            json!({"message":"Internal Server Error"})
        );
    }
}

#[test]
fn unavailable_stock_records_return_a_generic_failure() {
    let db = setup(r#"ALTER TABLE "InventoryStockMovement" RENAME TO "ArchivedMovement""#);
    let (_, bytes) = practice::exchange(&db, "member", "GET", STOCK, None, 500);
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        json!({"message":"Internal Server Error"})
    );
}
