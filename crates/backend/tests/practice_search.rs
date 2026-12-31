use serde_json::{Value, json};
use yc_backend::practice_search::*;

const NOW: &str = "2026-02-01T04:05:06.789Z";
const ROOT: &str = "/v1/search/organisations/site/";
const GRANTS: [&str; 4] = [
    "inventory:view:any",
    "specialities:view:any",
    "tasks:view:any",
    "document:view:any",
];

struct Memory {
    member: Option<Membership>,
    rows: Value,
    calls: Vec<Value>,
    fault: String,
    clock: String,
    ticks: usize,
}
impl Memory {
    fn new(rows: Value) -> Self {
        Self {
            member: Some(Membership {
                organisation_id: "site".into(),
                user_id: "caller".into(),
                active: true,
                revision: 1,
                permissions: GRANTS.map(String::from).to_vec(),
            }),
            rows,
            calls: vec![],
            fault: String::new(),
            clock: NOW.into(),
            ticks: 0,
        }
    }
    fn request(&mut self, route: &str, query: Value) -> Response {
        get(self, &format!("{ROOT}{route}"), &query)
    }
}
impl Store for Memory {
    fn membership(&self) -> Option<Membership> {
        self.member.clone()
    }
    fn read(&mut self, plan: &Plan<'_>) -> Result<Rows, Failure> {
        assert!(self.member.as_ref() == Some(plan.member));
        let op = match plan.route {
            Route::Medications | Route::InventoryItems => "inventory.listItems",
            Route::Templates => "template.findMany",
            Route::Tasks => "task.findMany",
            Route::Documents => "document.findMany",
            Route::Services | Route::Packages => "catalog.searchItems",
        };
        let args = plan.arguments();
        let undefined = match &plan.filter {
            Filter::Inventory(f) => [
                ("search", f.search),
                ("category", f.category),
                ("subCategory", f.sub_category),
            ]
            .into_iter()
            .filter_map(|(k, v)| v.is_none().then_some(k))
            .collect::<Vec<_>>(),
            Filter::Text(None) if matches!(plan.route, Route::Services | Route::Packages) => {
                vec!["q"]
            }
            _ => vec![],
        };
        self.calls
            .push(json!({"op":op,"args":args,"undefined":undefined}));
        match self.fault.as_str() {
            "revoke" => self.member.as_mut().unwrap().revision += 1,
            "drop" => self.member = None,
            "change" => self.member.as_mut().unwrap().user_id = "other".into(),
            "deny" => return Err(Failure::Forbidden),
            "internal" => return Err(Failure::Internal),
            "service" => {
                return Err(Failure::Service {
                    status: 503,
                    message: "Search unavailable".into(),
                });
            }
            "badStatus" => {
                return Err(Failure::Service {
                    status: 200,
                    message: "Invalid upstream response".into(),
                });
            }
            _ => {}
        }
        serde_json::from_value(self.rows.clone()).map_err(|_| Failure::Internal)
    }
    fn now(&mut self) -> String {
        self.ticks += 1;
        if self.fault == "clockChange" {
            self.member.as_mut().unwrap().active = false
        }
        self.clock.clone()
    }
}

const ROUTES: [(&str, &str, usize); 7] = [
    ("medications", "Inventory", 0),
    ("inventory-items", "Inventory", 0),
    ("templates", "Templates", 1),
    ("tasks", "Tasks", 2),
    ("documents", "Documents", 3),
    ("services", "Catalog", 1),
    ("packages", "Catalog", 1),
];
fn empty(group: &str) -> Memory {
    Memory::new(json!({(group):[]}))
}
fn success(r: Response) -> Value {
    assert_eq!(r.status, 200, "{}", r.body);
    r.body
}
fn error(r: Response, status: u16, msg: &str) {
    assert_eq!(r.status, status);
    assert_eq!(r.body.to_string(), json!({"message":msg}).to_string());
}
fn forbidden(r: Response) {
    error(r, 403, "Forbidden – insufficient permissions")
}
fn internal(r: Response) {
    error(r, 500, "Internal Server Error")
}
fn stock(n: usize) -> Value {
    json!({"id":format!("s{n}"),"organisationId":"site","name":format!("Sample {n}"),"itemType":"OTHER"})
}
fn named(n: usize) -> Value {
    json!({"id":format!("n{n}"),"name":format!("Label {n}"),"organisationId":"site","updatedAt":NOW})
}
fn template(id: usize, owner: Option<&str>) -> Value {
    let mut row = named(id);
    row["ownership"] = if let Some(user) = owner {
        row["ownerUserId"] = json!(user);
        json!("USER_TEMPLATE")
    } else {
        json!("ORG_TEMPLATE")
    };
    row
}
fn document() -> Value {
    json!({"id":"d","title":"Sample","pmsVisible":true,"updatedAt":NOW,"category":"Forms",
        "subcategory":null,"visitType":"Form","appointmentId":null,"patientId":"link-key",
        "link":{"patientId":"link-key","organisationId":"site","status":"ACTIVE"}})
}
fn catalog(n: usize, kind: &str) -> Value {
    json!({"id":format!("c{n}"),"name":format!("Entry {n}"),"kind":kind,"visibleTo":"site"})
}

#[test]
fn routes_use_exact_grants_and_ignore_caller_scope() {
    for (route, group, position) in ROUTES {
        for granted in GRANTS
            .into_iter()
            .chain(["prescription:view:any", "tasks:view:own"])
        {
            let mut store = empty(group);
            store.member.as_mut().unwrap().permissions = vec![granted.into()];
            let r=store.request(route,json!({"organisationId":"outside","orgId":"other","userId":"owner","permissions":GRANTS}));
            if granted == GRANTS[position] {
                assert_eq!(success(r)["total"], 0);
                assert_eq!(store.calls.len(), 1);
                let args = store.calls[0]["args"].to_string();
                assert!(
                    args.contains("site")
                        && !args.contains("outside")
                        && !args.contains("other")
                        && !args.contains("owner\"")
                );
            } else {
                forbidden(r);
                assert!(store.calls.is_empty());
            }
        }
    }
    let mut store = empty("Tasks");
    for path in [
        "/search",
        "/v1/search/organisations//tasks",
        "/v1/search/organisations/site/other",
        "/v1/search/organisations/site/tasks/1",
    ] {
        error(get(&mut store, path, &json!({})), 404, "Not found");
    }
    assert!(store.calls.is_empty());
    assert_eq!(
        success(store.request("tasks/", json!({})))["items"],
        json!([])
    );
}

#[test]
fn inactive_missing_or_wrong_practice_stops_before_query_parsing() {
    let mut m = empty("Templates");
    let wrong = "You are not associated with this organisation";
    error(
        get(
            &mut m,
            "/v1/search/organisations/away/templates",
            &json!({"page":0}),
        ),
        403,
        wrong,
    );
    m.member.as_mut().unwrap().active = false;
    error(m.request("templates", json!({})), 403, wrong);
    let grant = m.member.as_mut().unwrap();
    grant.active = true;
    grant.user_id.clear();
    error(
        m.request("templates", json!({"userId":"caller"})),
        401,
        "User not authenticated.",
    );
    m.member = None;
    error(
        m.request("tasks", json!({})),
        401,
        "User not authenticated.",
    );
    assert!(m.calls.is_empty());
}

#[test]
fn access_changes_during_reads_and_projection_discard_the_page() {
    for fault in ["revoke", "drop", "change", "clockChange", "deny"] {
        let mut m = Memory::new(json!({"Catalog":[catalog(1,"LAB")]}));
        m.fault = fault.into();
        forbidden(m.request("services", json!({})));
        assert_eq!(m.calls.len(), 1);
    }
}

#[test]
fn inventory_validation_collects_issues_in_schema_order() {
    let mut m = empty("Inventory");
    let r=m.request("medications",json!({"page":0,"pageSize":"1.5","status":"active","subCategory":true,"category":{},"search":[]}));
    assert_eq!(r.status, 400);
    let body: Value = r.body;
    assert_eq!(
        body,
        json!({"message":"Invalid search query.","issues":[
            {"path":"search","message":"Invalid input: expected string, received array"},
            {"path":"category","message":"Invalid input: expected string, received object"},
            {"path":"subCategory","message":"Invalid input: expected string, received boolean"},
            {"path":"status","message":"Invalid option: expected one of \"ACTIVE\"|\"HIDDEN\"|\"DELETED\""},
            {"path":"page","message":"Too small: expected number to be >0"},
            {"path":"pageSize","message":"Invalid input: expected int, received number"}
        ]})
    );
    for (q, kind) in [
        (Value::Null, "null"),
        (json!("query"), "string"),
        (json!(42), "number"),
    ] {
        let r = m.request("tasks", q);
        assert_eq!(r.status, 400);
        let b: Value = r.body;
        assert_eq!(
            b["issues"],
            json!([{"path":"","message":format!("Invalid input: expected object, received {kind}")}])
        );
    }
    let r = m.request("services", json!({"q":null,"page":"wrong"}));
    assert_eq!(r.status, 400);
    assert_eq!(
        r.body["issues"],
        json!([
            {"path":"q","message":"Invalid input: expected string, received null"},
            {"path":"page","message":"Invalid input: expected number, received NaN"}
        ])
    );
    assert!(m.calls.is_empty());
}

#[test]
fn positive_page_coercion_and_overflow_are_bounded_by_available_rows() {
    let mut m = Memory::new(json!({"Tasks":[named(1),named(2)]}));
    for (raw, expected) in [
        (json!("0x2"), 2),
        (json!("0B10"), 2),
        (json!("0o2"), 2),
        (json!(" \u{feff}+2e0\t"), 2),
        (json!([["2.0"]]), 2),
        (json!(true), 1),
    ] {
        let b = success(m.request("tasks", json!({"page":raw,"pageSize":"1"})));
        assert_eq!(b["page"], expected);
        assert_eq!(b["items"][0]["id"], format!("n{expected}"));
    }
    let max = 9007199254740991_u64;
    let b = success(m.request("tasks", json!({"page":max,"pageSize":max})));
    assert_eq!(
        b,
        json!({"query":null,"page":max,"pageSize":max,"total":2,"items":[]})
    );
    m.calls.clear();
    for invalid in [
        json!("0x"),
        json!("0b9"),
        json!("Infinity"),
        json!("  "),
        json!(null),
        json!([]),
        json!(false),
        json!(-1),
        json!([1, 2]),
        json!([true]),
        json!({}),
        json!("-9007199254740992"),
        json!(max + 1),
    ] {
        assert_eq!(m.request("tasks", json!({"pageSize":invalid})).status, 400);
    }
    assert!(m.calls.is_empty());
}

#[test]
fn list_validation_keeps_the_sign_of_out_of_range_page_numbers() {
    let mut store = empty("Tasks");
    for (page, size) in [("-Infinity", "+Infinity"), ("-1e500", "2e309")] {
        let reply = store.request("tasks", json!({"page":page,"pageSize":size}));
        assert_eq!(reply.status, 400);
        assert_eq!(
            reply.body,
            json!({"message":"Invalid search query.","issues":[
                {"path":"page","message":"Invalid input: expected number, received -Infinity"},
                {"path":"pageSize","message":"Invalid input: expected number, received Infinity"}
            ]})
        );
    }
    assert!(store.calls.is_empty());
}

#[test]
fn inventory_passes_trimmed_filters_and_paginates_locally() {
    for status in ["ACTIVE", "HIDDEN", "DELETED"] {
        let mut m =
            Memory::new(json!({"Inventory":{"items":[stock(3),stock(1),stock(2)],"total":800}}));
        let reply=m.request("inventory-items",json!({"status":status,"search":"  sample ","category":" %_ ","subCategory":"  ","page":2,"pageSize":1,"q":"ignored"}));
        let b = success(reply);
        assert_eq!(b["items"][0]["itemId"], "s1");
        assert_eq!(b["items"].as_array().unwrap().len(), 1);
        assert_eq!(b["total"], 3);
        assert!(b.get("query").is_none());
        assert_eq!(
            m.calls[0]["args"],
            json!({"organisationId":"site","status":status,"search":"sample","category":"%_","subCategory":"","sortBy":"name"})
        );
    }
    let mut m = empty("Inventory");
    assert_eq!(
        success(m.request("inventory-items", json!({}))),
        json!({"items":[],"page":1,"pageSize":25,"total":0})
    );
    assert_eq!(
        m.calls[0]["args"],
        json!({"organisationId":"site","status":"ACTIVE","sortBy":"name"})
    );
    assert_eq!(
        m.calls[0]["undefined"],
        json!(["search", "category", "subCategory"])
    );
}

#[test]
fn medication_classification_precedes_count_and_paging() {
    let mut rows = (1..=5).map(stock).collect::<Vec<_>>();
    rows[1]["itemType"] = json!("MEDICAL");
    rows[2]["category"] = json!("Extra MEDICATION goods");
    rows[4]["prescriptionRequired"] = json!(true);
    let mut m = Memory::new(json!({"Inventory":rows}));
    let b = success(m.request("medications", json!({"pageSize":2})));
    assert_eq!(b["total"], 3);
    assert_eq!(b["items"][0]["itemId"], "s2");
    assert_eq!(b["items"][1]["itemId"], "s3");
    let b = success(m.request("medications", json!({"page":2,"pageSize":2})));
    assert_eq!(b["items"].as_array().unwrap().len(), 1);
    assert_eq!(b["items"][0]["itemId"], "s5");
    assert_eq!(success(m.request("inventory-items", json!({})))["total"], 5);
}

#[test]
fn batch_projection_keeps_zeroes_and_uses_the_stock_unit_fallback() {
    let mut row = stock(1);
    row["sku"] = json!("S1");
    row["unitOfMeasure"] = json!("piece");
    row["controlledItem"] = json!(true);
    row["packageQuantity"] = json!(0);
    row["onHand"] = json!(2.5);
    row["nearestExpiryDate"] = json!({"utc":NOW});
    row["batches"] = json!([{"id":"b1","itemId":"s1","organisationId":"site","expiryDate":{"utc":NOW},"quantity":3,"lotNumber":"L","extra":42},{"id":"b2","allocated":null}]);
    let mut second = stock(2);
    second["unitOfMeasure"] = json!("piece");
    second["stockUnitType"] = json!("unit");
    let mut m = Memory::new(json!({"Inventory":[row,second]}));
    let b = success(m.request("inventory-items", json!({})));
    assert_eq!(
        b["items"][0],
        json!({
            "itemId":"s1","organisationId":"site","name":"Sample 1","code":"S1","genericName":null,"strength":null,
            "dosageForm":null,"routeOfAdministration":null,"drugClass":null,"prescriptionRequired":false,
            "controlledItem":true,"expiryTrackingRequired":false,"unitOfMeasure":"piece","stockUnitType":"piece",
            "packageQuantity":0,"onHand":2.5,"allocated":0,"nearestExpiryDate":NOW,
            "batches":[{"id":"b1","batchNumber":null,"lotNumber":"L","expiryDate":NOW,"quantity":3,"allocated":0},
                       {"id":"b2","batchNumber":null,"lotNumber":null,"expiryDate":null,"quantity":0,"allocated":0}]
        })
    );
    assert_eq!(b["items"][1]["stockUnitType"], "unit");
    assert_eq!(b["items"][1]["batches"], json!([]));
}

#[test]
fn inventory_rejects_misbound_batches_and_unexpected_status() {
    let mut m = Memory::new(json!({"Inventory":[stock(1),stock(2)]}));
    m.rows["Inventory"][1]["organisationId"] = json!("foreign");
    forbidden(m.request("medications", json!({"pageSize":1})));
    for key in ["itemId", "organisationId"] {
        let mut row = stock(1);
        row["batches"] = json!([{"id":"batch",(key):"wrong"}]);
        m.rows = json!({"Inventory":[row]});
        forbidden(m.request("inventory-items", json!({})));
    }
    for (key, value) in [
        ("status", json!("HIDDEN")),
        ("batches", json!([{"id":"b"},{"id":"b"}])),
        (
            "batches",
            json!([{"id":"b","expiryDate":{"utc":"invalid"}}]),
        ),
        (
            "nearestExpiryDate",
            json!({"utc":"2025-02-29T04:05:06.789Z"}),
        ),
    ] {
        let mut row = stock(1);
        row[key] = value;
        m.rows = json!({"Inventory":[row]});
        internal(m.request("inventory-items", json!({})));
    }
}

#[test]
fn template_owner_and_text_predicates_are_conjoined() {
    let mut mine = template(1, Some("caller"));
    mine["scope"] = json!("PERSONAL");
    mine["latestVersion"] = json!(2);
    mine["status"] = json!("DRAFT");
    mine["kind"] = json!("FORM");
    let mut m = Memory::new(json!({"Templates":[mine,template(2,None)]}));
    let b = success(m.request(
        "templates",
        json!({"q":" Label ","ownerUserId":"other","ownership":"ORG_TEMPLATE"}),
    ));
    assert_eq!(b["total"], 2);
    assert_eq!(
        b["items"][0],
        json!({"id":"n1","label":"Label 1","scope":"TEMPLATE","description":null,"kind":"FORM","updatedAt":NOW,
        "metadata":{"ownership":"USER_TEMPLATE","status":"DRAFT","scope":"PERSONAL","latestVersion":2}})
    );
    assert_eq!(
        b["items"][1]["metadata"],
        json!({"ownership":"ORG_TEMPLATE"})
    );
    let owners = json!({"OR":[{"ownership":"ORG_TEMPLATE"},{"ownership":"USER_TEMPLATE","ownerUserId":"caller"}]});
    assert_eq!(
        m.calls[0]["args"],
        json!({"where":{"organisationId":"site","AND":[owners,{"OR":[
        {"name":{"contains":"Label","mode":"insensitive"}},{"description":{"contains":"Label","mode":"insensitive"}}]}]},
        "orderBy":[{"updatedAt":"desc"}]})
    );
    success(m.request("templates", json!({})));
    assert_eq!(
        m.calls[1]["args"]["where"],
        json!({"organisationId":"site","AND":[owners]})
    );
}

#[test]
fn private_templates_require_the_verified_owner_even_off_page() {
    let mut m = Memory::new(json!({"Templates":[template(1,None),template(2,Some("other"))]}));
    forbidden(m.request(
        "templates",
        json!({"pageSize":1,"userId":"other","q":"Label"}),
    ));
    m.rows["Templates"][1]["ownerUserId"] = Value::Null;
    forbidden(m.request("templates", json!({})));
    m.rows["Templates"][1]["ownership"] = json!("UNKNOWN");
    forbidden(m.request("templates", json!({})));
    m.rows["Templates"][1] = template(2, None);
    m.rows["Templates"][1]["organisationId"] = json!("other");
    forbidden(m.request("templates", json!({})));
}

#[test]
fn task_notes_fill_only_null_descriptions_and_query_all_five_fields() {
    let mut a = named(2);
    a["description"] = Value::Null;
    a["additionalNotes"] = json!("Note");
    a["category"] = json!("Desk");
    a["status"] = json!("OPEN");
    a["audience"] = Value::Null;
    let mut b = named(1);
    b["description"] = json!("");
    b["additionalNotes"] = json!("Never replace");
    let mut m = Memory::new(json!({"Tasks":[a,b]}));
    let page = success(m.request("tasks", json!({"q":" \t%_ ","search":"ignored"})));
    assert_eq!(page["query"], "%_");
    assert_eq!(
        page["items"][0],
        json!({"id":"n2","label":"Label 2","scope":"TASK","description":"Note","kind":"Desk","updatedAt":NOW,"metadata":{"status":"OPEN","audience":null}})
    );
    assert_eq!(page["items"][1]["description"], "");
    assert_eq!(page["items"][1]["metadata"], json!({}));
    let expected = [
        "name",
        "description",
        "additionalNotes",
        "category",
        "subcategory",
    ]
    .map(|field| json!({(field):{"contains":"%_","mode":"insensitive"}}));
    assert_eq!(
        m.calls[0]["args"],
        json!({"where":{"organisationId":"site","OR":expected},"orderBy":[{"updatedAt":"desc"}]})
    );
    let b = success(m.request("tasks", json!({"q":" \u{feff} ","page":3})));
    assert_eq!(
        b,
        json!({"query":"","items":[],"page":3,"pageSize":25,"total":2})
    );
    assert_eq!(
        m.calls[1]["args"]["where"],
        json!({"organisationId":"site"})
    );
    m.rows["Tasks"][0]["organisationId"] = json!("other");
    forbidden(m.request("tasks", json!({})));
}

#[test]
fn document_scope_and_projection_keep_link_evidence_private() {
    let mut m = Memory::new(json!({"Documents":[document()]}));
    let page = success(m.request(
        "documents",
        json!({"q":" Form ","pmsVisible":false,"patientId":"other","status":"PENDING"}),
    ));
    let fields = ["title", "category", "subcategory", "visitType"]
        .map(|f| json!({(f):{"contains":"Form","mode":"insensitive"}}));
    assert_eq!(
        m.calls[0]["args"],
        json!({"where":{"pmsVisible":true,"patient":{"organisations":{"some":{"organisationId":"site","status":"ACTIVE"}}},"OR":fields},"orderBy":[{"updatedAt":"desc"}]})
    );
    assert_eq!(
        page["items"][0],
        json!({"id":"d","scope":"DOCUMENT","label":"Sample","description":"Forms","kind":"Form","updatedAt":NOW,
        "metadata":{"appointmentId":null,"patientId":"link-key"}})
    );
    let row = &mut m.rows["Documents"][0];
    row["subcategory"] = json!("General");
    row.as_object_mut().unwrap().remove("appointmentId");
    let entry = success(m.request("documents", json!({})))["items"][0].clone();
    assert_eq!(entry["kind"], "General");
    assert_eq!(entry["metadata"], json!({"patientId":"link-key"}));
    assert!(m.calls[1]["args"]["where"].get("OR").is_none());
}

#[test]
fn documents_require_visibility_and_an_active_matching_link() {
    for (field, val) in [
        ("status", "PENDING"),
        ("patientId", "unrelated"),
        ("organisationId", "foreign"),
    ] {
        let mut row = document();
        row["link"][field] = json!(val);
        let mut m = Memory::new(json!({"Documents":[row]}));
        forbidden(m.request("documents", json!({})));
    }
    let mut row = document();
    row["pmsVisible"] = json!(false);
    let mut m = Memory::new(json!({"Documents":[row]}));
    forbidden(m.request("documents", json!({"pmsVisible":true})));
    m.rows["Documents"][0]["link"] = Value::Null;
    internal(m.request("documents", json!({})));
}

#[test]
fn services_skip_packages_before_paging_and_timestamp_each_hit() {
    let mut lab = catalog(3, "LAB");
    lab["source"] = json!("CATALOG");
    lab["status"] = json!("ACTIVE");
    lab["currency"] = json!("USD");
    lab["totalAmount"] = json!(0);
    let mut m = Memory::new(
        json!({"Catalog":[catalog(1,"PACKAGE"),catalog(2,"CONSULTATION"),lab,catalog(4,"PROCEDURE")]}),
    );
    let r = m.request(
        "services",
        json!({"q":" Entry ","page":2,"pageSize":1,"includeArchived":true,"kinds":["PACKAGE"]}),
    );
    assert_eq!(
        success(r),
        json!({"query":"Entry","page":2,"pageSize":1,"total":3,"items":[
        {"id":"c3","label":"Entry 3","scope":"SERVICE","description":null,"kind":"LAB","updatedAt":NOW,
        "metadata":{"source":"CATALOG","status":"ACTIVE","totalAmount":0,"currency":"USD"}}]})
    );
    assert_eq!(m.ticks, 3);
    assert_eq!(
        m.calls[0]["args"],
        json!({"organisationId":"site","kinds":["CONSULTATION","PROCEDURE","LAB"],
        "q":"Entry","includeArchived":false,"page":1,"pageSize":200})
    );
}

#[test]
fn package_pages_respect_the_upstream_cap_and_absent_query() {
    let items = (1..=200).map(|i| catalog(i, "PACKAGE")).collect::<Vec<_>>();
    let mut m = Memory::new(json!({"Catalog":items}));
    let b = success(m.request("packages", json!({"page":8,"pageSize":25})));
    assert_eq!(
        m.calls[0]["args"],
        json!({"organisationId":"site","kinds":["PACKAGE"],"includeArchived":false,"page":1,"pageSize":200})
    );
    assert_eq!(m.calls[0]["undefined"], json!(["q"]));
    assert_eq!(b["total"], 200);
    assert_eq!(b["items"][0]["id"], "c176");
    assert_eq!(b["items"][24]["scope"], "PACKAGE");
    assert_eq!(b["items"][24]["metadata"], json!({}));
    let b = success(m.request("packages", json!({"q":" ","page":9})));
    assert_eq!(b["items"], json!([]));
    assert_eq!(m.calls[1]["args"]["q"], "");
    m.rows["Catalog"]
        .as_array_mut()
        .unwrap()
        .push(catalog(201, "PACKAGE"));
    internal(m.request("packages", json!({})));
}

#[test]
fn catalog_needs_a_scoped_visible_entry_of_the_right_kind() {
    for field in ["visibleTo", "organisationId"] {
        let mut item = catalog(1, "PACKAGE");
        item[field] = json!("elsewhere");
        let mut m = Memory::new(json!({"Catalog":[item]}));
        forbidden(m.request("packages", json!({})));
    }
    let mut m = Memory::new(json!({"Catalog":[catalog(1,"LAB")]}));
    internal(m.request("packages", json!({})));
    m.rows["Catalog"][0]["status"] = json!("ARCHIVED");
    internal(m.request("services", json!({})));
    m.rows["Catalog"][0] = catalog(1, "LAB");
    m.rows["Catalog"][0]["organisationId"] = json!("site");
    m.rows["Catalog"][0]["totalAmount"] = Value::Null;
    assert_eq!(
        success(m.request("services", json!({})))["items"][0]["metadata"],
        json!({"totalAmount":null})
    );
}

#[test]
fn timestamps_and_descending_order_are_checked_before_slicing() {
    let mut m = Memory::new(json!({"Tasks":[named(1),named(2)]}));
    for date in [
        "2000-02-29T23:59:59.999Z",
        "2024-02-29T00:00:00.001Z",
        "2025-04-30T00:00:00.000Z",
    ] {
        m.rows["Tasks"][1]["updatedAt"] = json!(date);
        assert_eq!(success(m.request("tasks", json!({})))["total"], 2);
    }
    for date in [
        "1900-02-29T00:00:00.000Z",
        "2025-00-01T00:00:00.000Z",
        "2025-04-31T00:00:00.000Z",
        "2025-01-00T00:00:00.000Z",
        "2025-01-01T24:00:00.000Z",
        "2025-01-01T23:60:00.000Z",
        "2025-01-01T00:00:60.000Z",
        "2025-01-01T00:00:00.000z",
        "2027-01-01T00:00:00.000Z",
    ] {
        m.rows["Tasks"][1]["updatedAt"] = json!(date);
        internal(m.request("tasks", json!({"pageSize":1})));
    }
}

#[test]
fn malformed_duplicate_and_unexpected_results_are_rejected() {
    let mut m = Memory::new(json!({"Tasks":[named(1),named(1)]}));
    internal(m.request("tasks", json!({})));
    for (key, value) in [
        ("name", json!(" ")),
        ("id", json!("")),
        ("id", json!({})),
        ("updatedAt", Value::Null),
    ] {
        let mut row = named(2);
        row[key] = value;
        m.rows = json!({"Tasks":[row]});
        internal(m.request("tasks", json!({})));
    }
    m.rows = json!({"Templates":[]});
    internal(m.request("tasks", json!({})));
    internal(m.request("inventory-items", json!({})));
}

#[test]
fn error_mapping_hides_internal_failures_and_preserves_service_status() {
    for (route, group, _) in ROUTES {
        let mut m = empty(group);
        m.fault = "internal".into();
        internal(m.request(route, json!({})));
        if matches!(group, "Catalog" | "Inventory") {
            m.fault = "service".into();
            error(m.request(route, json!({})), 503, "Search unavailable");
            m.fault = "badStatus".into();
            internal(m.request(route, json!({})));
        }
    }
}

#[test]
fn expiry_text_does_not_become_a_calendar_date() {
    let mut row = stock(1);
    row["nearestExpiryDate"] = json!(NOW);
    row["batches"] = json!([{"id":"a","expiryDate":NOW},{"id":"b","expiryDate":{"utc":NOW}}]);
    let mut m = Memory::new(json!({"Inventory":[row]}));
    let b = success(m.request("inventory-items", json!({})));
    let item = &b["items"][0];
    assert_eq!(item.get("nearestExpiryDate"), Some(&Value::Null));
    assert_eq!(item["batches"][0].get("expiryDate"), Some(&Value::Null));
    assert_eq!(item["batches"][1]["expiryDate"], NOW);
}
