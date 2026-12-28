#[path = "support/postgres.rs"]
mod fixture;
#[path = "support/practice.rs"]
mod practice;
#[path = "support/projection.rs"]
mod projection;

use fixture::Cluster;
use serde_json::{Value, json};

fn setup(extra: &str) -> Cluster {
    projection::start(&[include_str!("practice_search/records.sql"), extra]).0
}

fn get(db: &Cluster, actor: &'static str, route: &str, status: u16) -> Value {
    let path = format!("/v1/search/organisations/practice/{route}");
    let (_, bytes) = practice::exchange(db, actor, "GET", &path, None, status);
    serde_json::from_slice(&bytes).unwrap()
}

fn ids(page: &Value) -> Vec<&str> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap())
        .collect()
}

#[test]
fn template_pages_only_include_the_practice_and_the_callers_own_drafts() {
    let db = setup("");
    let all = get(&db, "member", "templates", 200);
    assert_eq!(ids(&all), ["draft", "mine", "office"]);
    let second = get(&db, "member", "templates?q=+AnNuAL+&pageSize=1&page=2", 200);
    assert_eq!(
        second,
        json!({"query":"AnNuAL","page":2,"pageSize":1,"total":2,
        "items":[{"id":"office","scope":"TEMPLATE","label":"Annual Form","description":null,
        "kind":"FORM","updatedAt":"2025-01-01T09:14:33.041Z",
        "metadata":{"ownership":"ORG_TEMPLATE","status":"DRAFT","scope":"ORGANISATION","latestVersion":3}}]})
    );
    let personal = get(&db, "member", "templates?q=detail", 200);
    assert_eq!(ids(&personal), ["mine"]);
    assert_eq!(
        personal["items"][0]["metadata"]["ownership"],
        "USER_TEMPLATE"
    );
}

#[test]
fn tasks_match_all_search_fields_and_use_notes_only_for_absent_descriptions() {
    let db = setup("");
    let tasks = get(&db, "member", "tasks?q=annual", 200);
    assert_eq!(ids(&tasks), ["notes", "check", "due", "ask", "call"]);
    let items = &tasks["items"];
    assert_eq!(items[0]["description"], "Description wins");
    assert_eq!(items[1]["description"], Value::Null);
    assert_eq!(items[3]["description"], "");
    assert_eq!(items[4]["description"], "Notes only");
    assert_eq!(
        items[4]["metadata"],
        json!({"status":"PENDING","audience":"EMPLOYEE_TASK","source":"CUSTOM"})
    );
    assert_eq!(ids(&get(&db, "member", "tasks?q=hidden", 200)), ["ask"]);
}

#[test]
fn documents_need_both_visibility_and_an_active_patient_link_to_this_practice() {
    let db = setup("");
    let all = get(&db, "member", "documents", 200);
    assert_eq!(ids(&all), ["copy", "form", "report", "visit"]);
    let docs = get(&db, "member", "documents?q=annual", 200);
    assert_eq!(docs["items"], all["items"]);
    assert_eq!(
        docs["items"][0]["metadata"],
        json!({"appointmentId":null,"patientId":"p"})
    );
    assert_eq!(docs["items"][2]["kind"], "Review");
    assert_eq!(docs["items"][3]["kind"], "Annual");
    assert_eq!(docs["items"][3]["metadata"]["appointmentId"], "apt");
    assert_eq!(
        ids(&get(&db, "member", "documents?q=follow", 200)),
        ["report", "visit"]
    );
    assert_eq!(
        ids(&get(&db, "member", "documents?q=Follow_Up", 200)),
        ["report", "visit"]
    );
    assert_eq!(
        ids(&get(&db, "member", "documents?q=reports", 200)),
        ["report"]
    );
}

#[test]
fn membership_and_route_permissions_precede_validation_and_storage() {
    let db = setup(r#"REVOKE SELECT ON "Template", "Task", "Document" FROM test_app;"#);
    for route in ["templates", "tasks", "documents"] {
        let invalid = format!("{route}?page=0");
        get(&db, "anonymous", &invalid, 401);
        assert_eq!(
            get(&db, "inactive", &invalid, 403),
            json!({"message":"You are not associated with this organisation"})
        );
        assert_eq!(
            get(&db, "reader", &invalid, 403),
            json!({"message":"Forbidden – insufficient permissions"})
        );
        get(&db, "member", &invalid, 400);
        assert_eq!(
            get(&db, "member", route, 500),
            json!({"message":"Internal Server Error"})
        );
    }
}

#[test]
fn a_missing_member_id_is_distinct_from_a_signed_out_request() {
    let db = setup("");
    for path in ["templates", "documents", "tasks"] {
        assert_eq!(
            get(&db, "", path, 400),
            json!({"message":"Missing userId or organisationId"})
        );
        assert_eq!(
            get(&db, "anonymous", path, 401),
            json!({"message":"Authentication required"})
        );
    }
}

#[test]
fn repeated_filters_report_the_query_type_instead_of_using_the_first_value() {
    let db = setup("");
    let body = get(&db, "member", "templates?q=a&q=b&q=c&page=1&page=2", 400);
    assert_eq!(
        body,
        json!({"message":"Invalid search query.","issues":[
           {"path":"q","message":"Invalid input: expected string, received array"},
           {"path":"page","message":"Invalid input: expected number, received NaN"}
        ]})
    );
}

#[test]
fn practice_search_headers_describe_the_full_filtered_page() {
    let db = setup("");
    let path = "/v1/search/organisations/practice/documents?q=Caf%C3%A9";
    let (size, body) = practice::exchange(&db, "member", "GET", path, None, 200);
    assert_eq!(ids(&serde_json::from_slice(&body).unwrap()), ["form"]);
    let (length, empty) = practice::exchange(&db, "member", "HEAD", path, None, 200);
    assert!(empty.is_empty());
    assert_eq!(size, length);
}

const STOCK: &str = include_str!("practice_search/inventory.sql");

fn stock(db: &Cluster, route: &str, status: u16) -> Value {
    let path = format!("/v1/search/organisations/practice/{route}");
    // Only the ASCII labels in this fixture use this comparator.
    let (_, bytes) = practice::exchange_ordered(
        db,
        "member",
        "GET",
        &path,
        None,
        status,
        Some(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase())),
    );
    serde_json::from_slice(&bytes).unwrap()
}

fn stock_ids(page: &Value) -> Vec<&str> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["itemId"].as_str().unwrap())
        .collect()
}

#[test]
fn inventory_orders_by_name_preserving_newest_first_among_ties() {
    let db = setup(STOCK);
    let all = stock(&db, "inventory-items", 200);
    assert_eq!(stock_ids(&all), ["fresh", "pill", "supply", "care"]);
    assert_eq!(all["items"][0]["stockUnitType"], "set");
    assert_eq!(all["items"][2]["nearestExpiryDate"], Value::Null);
    assert_eq!(all["items"][2]["batches"][0]["expiryDate"], Value::Null);
    let page = stock(&db, "inventory-items?page=2&pageSize=1", 200);
    assert_eq!(page["total"], 4);
    assert_eq!(page["items"], json!([all["items"][1]]));
    assert_eq!(
        get(&db, "member", "inventory-items", 503),
        json!({"message":"Unable to retrieve inventory."})
    );
}

#[test]
fn medications_filter_before_pagination_and_keep_the_requested_status() {
    let db = setup(STOCK);
    let page = stock(&db, "medications?pageSize=1&page=3", 200);
    assert_eq!(page["total"], 3);
    assert_eq!(stock_ids(&page), ["care"]);
    assert_eq!(
        stock_ids(&stock(&db, "medications?status=HIDDEN", 200)),
        Vec::<&str>::new()
    );
    assert_eq!(
        stock_ids(&stock(&db, "medications?status=DELETED", 200)),
        ["gone"]
    );
    assert_eq!(
        stock_ids(&stock(&db, "inventory-items?status=HIDDEN", 200)),
        ["old"]
    );
}

#[test]
fn stock_filters_match_escaped_punctuation_and_reject_empty_categories() {
    let db = setup(STOCK);
    for (query, expected) in [
        ("search=kiT%2B1", "fresh"),
        ("search=A.2", "pill"),
        ("search=%28Roll%29", "supply"),
        ("category=Pharmacy&subCategory=Pill", "pill"),
        ("subCategory=Box", "care"),
    ] {
        assert_eq!(
            stock_ids(&stock(&db, &format!("inventory-items?{query}"), 200)),
            [expected]
        );
    }
    assert_eq!(
        stock(&db, "inventory-items?category=Other&subCategory=Pill", 200)["total"],
        0
    );
    for field in ["category", "subCategory"] {
        let reply = stock(&db, &format!("inventory-items?{field}=++"), 400);
        assert_eq!(reply, json!({"message":format!("Invalid {field}")}));
    }
}

#[test]
fn medication_lots_keep_actual_expiry_stock_and_practice_boundaries() {
    let db = setup(&format!(
        "{STOCK} INSERT INTO \"InventoryBatch\" (id,\"itemId\",\"organisationId\",\"expiryDate\") VALUES ('other','pill','other','2018-01-01');"
    ));
    let page = stock(&db, "medications?search=A.2", 200);
    assert_eq!(
        page["items"],
        json!([{
            "itemId":"pill","organisationId":"practice","name":"alpha","code":"A.2",
            "genericName":"Example","strength":"Small","dosageForm":"Pill",
            "routeOfAdministration":"Oral","drugClass":"Group","prescriptionRequired":false,
            "controlledItem":true,"expiryTrackingRequired":true,"unitOfMeasure":"unit",
            "stockUnitType":"pack","packageQuantity":12,"onHand":21,"allocated":2,
            "nearestExpiryDate":"2026-02-01T00:00:00.000Z",
            "batches":[
                {"id":"one","batchNumber":"B1","lotNumber":null,"quantity":12,"allocated":2,"expiryDate":"2026-03-02T12:31:45.123Z"},
                {"id":"two","batchNumber":null,"lotNumber":"L1","quantity":9,"allocated":0,"expiryDate":"2026-02-01T00:00:00.000Z"}
            ]
        }])
    );
}

const CATALOG: &str = include_str!("practice_search/catalog.sql");

#[test]
fn service_results_include_both_lab_kinds_and_use_the_default_price() {
    let db = setup(CATALOG);
    let services = get(&db, "member", "services", 200);
    assert_eq!(ids(&services), ["lab", "visit", "procedure", "imaging"]);
    let items = services["items"].as_array().unwrap();
    assert_eq!(items[0]["kind"], "LAB_TEST");
    assert_eq!(items[3]["kind"], "DIAGNOSTIC");
    assert_eq!(items[0]["metadata"]["totalAmount"], 12);
    assert_eq!(
        items[1]["metadata"],
        json!({"source":"CATALOG","status":"ACTIVE","totalAmount":22.5,"currency":"GBP"})
    );
    assert_eq!(items[2]["metadata"]["totalAmount"], 9.7375);
    assert_eq!(
        items[3]["metadata"],
        json!({"source":"CATALOG","status":"ACTIVE","totalAmount":0,"currency":null})
    );
    for item in items {
        assert_eq!(item["scope"], "SERVICE");
        let timestamp = item["updatedAt"].as_str().unwrap();
        assert_eq!(timestamp.len(), 24);
        assert!(timestamp.ends_with('Z'));
        timestamp.parse::<jiff::Timestamp>().unwrap();
    }
    assert_eq!(ids(&get(&db, "member", "services?q=+p1+", 200)), ["lab"]);
    assert_eq!(
        ids(&get(&db, "member", "services?q=routine", 200)),
        ["lab", "procedure"]
    );
}

#[test]
fn package_search_totals_respect_included_items_and_ordered_currency_fallback() {
    let db = setup(CATALOG);
    let all = get(&db, "member", "packages", 200);
    assert_eq!(ids(&all), ["bundle", "plus", "empty"]);
    assert_eq!(
        all["items"][0]["metadata"],
        json!({"source":"CATALOG","status":"ACTIVE","totalAmount":54,"currency":"CAD"})
    );
    assert_eq!(
        all["items"][1]["metadata"],
        json!({"source":"CATALOG","status":"ACTIVE","totalAmount":13.5,"currency":"USD"})
    );
    assert_eq!(
        all["items"][2]["metadata"],
        json!({"source":"CATALOG","status":"ACTIVE","totalAmount":0,"currency":null})
    );
    let second = get(&db, "member", "packages?q=Plan&pageSize=1&page=2", 200);
    assert_eq!(ids(&second), ["plus"]);
    assert_eq!(second["total"], 2);
    assert_eq!(second["query"], "Plan");
}

#[test]
fn catalog_caps_the_matching_set_before_paging() {
    let db = setup(&format!(
        r#"{CATALOG}
        INSERT INTO "ProductItem" (id,"organisationId",name)
        SELECT 'row-' || n,'practice','Group ' || lpad(n::text,3,'0') FROM generate_series(1,205) n;"#
    ));
    let end = get(&db, "member", "services?q=group&page=8&pageSize=25", 200);
    assert_eq!(end["total"], 200);
    assert_eq!(ids(&end).last(), Some(&"row-200"));
    assert!(
        ids(&get(
            &db,
            "member",
            "services?q=group&page=9&pageSize=25",
            200
        ))
        .is_empty()
    );
}

#[test]
fn a_package_cannot_expose_another_practices_price() {
    let db = setup(&format!(
        r#"{CATALOG}
        UPDATE "ProductPackageItem" SET "childProductItemId"='other' WHERE id='one';"#
    ));
    assert_eq!(
        get(&db, "member", "packages?q=B1", 500),
        json!({"message":"Internal Server Error"})
    );
    assert_eq!(ids(&get(&db, "member", "packages?q=B2", 200)), ["plus"]);
}
