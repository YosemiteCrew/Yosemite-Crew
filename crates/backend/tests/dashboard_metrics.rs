use Metric::*;
use serde_json::{Value, json};
use yc_backend::dashboard_metrics::*;

struct Timeline {
    base: i64,
    changes: Vec<(i64, i64)>,
}

impl Zone for Timeline {
    fn local_ms(&self, utc: i64) -> Option<i64> {
        let mut offset = self.base;
        for &(instant, next) in &self.changes {
            if utc < instant {
                break;
            }
            offset = next;
        }
        utc.checked_add(offset)
    }

    fn utc_ms(&self, local: i64) -> Option<i64> {
        let mut offset = self.base;
        for &(instant, next) in &self.changes {
            if local < instant + next.max(offset) {
                break;
            }
            offset = next;
        }
        local.checked_sub(offset)
    }
}

struct Memory {
    grant: Option<Staff>,
    visits: Vec<Appointment>,
    items: Vec<Item>,
    moves: Vec<Movement>,
    calls: Vec<Value>,
    fail: String,
    revoke: String,
}

fn fixture() -> Memory {
    Memory {
        grant: Some(Staff {
            organisation_id: "p".into(),
            actor: "staff".into(),
            active: true,
            analytics_view_any: true,
            revision: 1,
        }),
        visits: vec![],
        items: vec![],
        moves: vec![],
        calls: vec![],
        fail: String::new(),
        revoke: String::new(),
    }
}

impl Memory {
    fn record(&mut self, staff: &Staff, op: &str, args: Value) -> Read<()> {
        assert!(self.grant.as_ref() == Some(staff));
        self.calls.push(json!({"op":op,"args":args}));
        if self.revoke == op {
            self.grant.as_mut().unwrap().revision += 1;
        }
        if self.fail == op {
            return Err(Unavailable);
        }
        Ok(())
    }
}

fn bounds(period: Window) -> Value {
    json!({"gte":period.from_ms,"lte":period.to_ms})
}

impl Store for Memory {
    fn staff(&self) -> Option<&Staff> {
        self.grant.as_ref()
    }

    fn appointments(
        &mut self,
        staff: &Staff,
        period: Window,
        query: AppointmentQuery,
    ) -> Read<Vec<Appointment>> {
        let mut filter = json!({"organisationId":staff.organisation_id,"startTime":bounds(period)});
        let select = match query {
            AppointmentQuery::Trend => json!({"startTime":true,"status":true}),
            AppointmentQuery::CompletedLeads => {
                filter["status"] = json!("COMPLETED");
                json!({"lead":true})
            }
        };
        self.record(
            staff,
            "appointment",
            json!({"where":filter,"select":select}),
        )?;
        Ok(self.visits.clone())
    }

    fn items(&mut self, staff: &Staff, query: StockQuery) -> Read<Vec<Item>> {
        let select = match query {
            StockQuery::Inventory => json!({"id":true,"onHand":true,"name":true}),
            StockQuery::Products => json!({"id":true,"name":true,"onHand":true}),
        };
        self.record(
            staff,
            "inventoryItem",
            json!({"where":{"organisationId":staff.organisation_id},"select":select}),
        )?;
        Ok(self.items.clone())
    }

    fn negative_movements(
        &mut self,
        staff: &Staff,
        period: Window,
        ids: &[&str],
        query: StockQuery,
    ) -> Read<Vec<Movement>> {
        let mut select = json!({"itemId":true,"change":true});
        if query == StockQuery::Inventory {
            select["createdAt"] = json!(true);
        }
        self.record(staff,"inventoryStockMovement",json!({"where":{"itemId":{"in":ids},"createdAt":bounds(period),"change":{"lt":0}},"select":select}))?;
        Ok(self.moves.clone())
    }
}

const DAY: i64 = 86_400_000;
const HOUR: i64 = 3_600_000;
const MAR31: i64 = 19813 * DAY;
static UTC: Timeline = Timeline {
    base: 0,
    changes: vec![],
};
const ALL: [Metric; 4] = [
    AppointmentsTrend,
    AppointmentLeaders,
    InventoryTurnover,
    ProductTurnover,
];

fn visit(ms: i64, status: &str, id: &str) -> Appointment {
    Appointment {
        organisation_id: "p".into(),
        start_ms: ms,
        status: status.into(),
        lead: json!({"id":id}),
    }
}

fn item(id: &str, on_hand: i32) -> Item {
    Item {
        organisation_id: "p".into(),
        id: id.to_owned(),
        name: Some(format!("Item {id}")),
        on_hand: Some(on_hand),
    }
}

fn movement(id: &str, change: i32, ms: i64) -> Movement {
    Movement {
        item_id: Some(id.into()),
        change: Some(change),
        created_ms: ms,
    }
}

fn stock() -> Memory {
    let mut store = fixture();
    store.items.push(item("a", 10));
    store.moves.push(movement("a", -20, MAR31));
    store
}

fn clock() -> Clock<'static> {
    Clock {
        now_ms: MAR31 + 12 * HOUR,
        zone: &UTC,
    }
}

fn expect(response: Response, status: u16) -> Value {
    assert_eq!(response.status, status, "{}", response.body);
    serde_json::from_str(&response.body).unwrap()
}

fn run(store: &mut Memory, metric: Metric, query: Value) -> Value {
    expect(handle(store, &clock(), "p", metric, &query), 200)
}

#[test]
fn permissions_precede_every_read() {
    for metric in ALL {
        let mut db = stock();
        db.grant.as_mut().unwrap().analytics_view_any = false;
        let denied = handle(
            &mut db,
            &clock(),
            "p",
            metric,
            &json!({"analytics:view:any":true,"organisationId":"p"}),
        );
        assert_eq!(
            expect(denied, 403),
            json!({"message":"Forbidden – insufficient permissions"})
        );
        db.grant = None;
        assert_eq!(
            expect(handle(&mut db, &clock(), "p", metric, &json!({})), 403)["message"],
            "You are not associated with this organisation"
        );
        assert!(db.calls.is_empty());
    }
}

#[test]
fn trusted_staff_and_path_must_match() {
    let mut db = fixture();
    let request =
        |db: &mut Memory, org: &str| handle(db, &clock(), org, AppointmentsTrend, &json!({}));
    assert_eq!(
        expect(request(&mut db, ""), 400)["message"],
        "organisationId is required"
    );
    expect(request(&mut db, "other"), 403);
    db.grant.as_mut().unwrap().active = false;
    expect(request(&mut db, "p"), 403);
    db.grant.as_mut().unwrap().actor.clear();
    assert_eq!(
        expect(request(&mut db, "p"), 400)["message"],
        "Missing userId or organisationId"
    );
    assert!(db.calls.is_empty());
}

#[test]
fn lost_access_stops_dependent_reads_and_projection() {
    for (metric, op, n) in [
        (InventoryTurnover, "inventoryItem", 1),
        (ProductTurnover, "inventoryStockMovement", 2),
        (AppointmentLeaders, "appointment", 1),
    ] {
        let mut db = stock();
        db.visits.push(visit(MAR31, "COMPLETED", "a"));
        db.revoke = op.into();
        let reply = handle(&mut db, &clock(), "p", metric, &json!({}));
        assert_eq!(
            expect(reply, 403),
            json!({"message":"You are not associated with this organisation"})
        );
        assert_eq!(db.calls.len(), n);
    }
}

#[test]
fn store_failures_return_only_the_generic_error() {
    for (metric, op) in [
        (AppointmentsTrend, "appointment"),
        (AppointmentLeaders, "appointment"),
        (InventoryTurnover, "inventoryItem"),
        (InventoryTurnover, "inventoryStockMovement"),
        (ProductTurnover, "inventoryStockMovement"),
    ] {
        let mut db = stock();
        db.fail = op.into();
        let response = handle(&mut db, &clock(), "p", metric, &json!({}));
        assert_eq!(
            expect(response, 500),
            json!({"message":"Internal Server Error"})
        );
        assert_eq!(db.calls.last().unwrap()["op"], op);
    }
}

#[test]
fn all_ten_ranges_have_inclusive_local_endpoints() {
    for (key, first, last) in [
        ("today", 19813, 19813),
        ("yesterday", 19812, 19812),
        ("last_7_days", 19806, 19813),
        ("last_week", 19806, 19813),
        ("last_30_days", 19783, 19813),
        ("last_month", 19782, 19813),
        ("last_6_months", 19630, 19813),
        ("last_1_year", 19447, 19813),
        ("this_week", 19813, 19813),
        ("this_month", 19783, 19813),
    ] {
        let mut db = stock();
        let window = json!({"gte":first*DAY,"lte":(last+1)*DAY-1});
        let query = json!({"range":key,"bucket":"day"});
        let series = run(&mut db, AppointmentsTrend, query.clone());
        assert_eq!(series.as_array().unwrap().len() as i64, last - first + 1);
        assert_eq!(
            db.calls[0]["args"],
            json!({"where":{"organisationId":"p","startTime":window},"select":{"startTime":true,"status":true}})
        );
        run(&mut db, ProductTurnover, query);
        assert_eq!(db.calls[2]["args"]["where"]["createdAt"], window);
    }
}

#[test]
fn month_end_and_leap_year_clamp_without_losing_buckets() {
    let mut db = fixture();
    let now = Clock {
        now_ms: 19782 * DAY,
        zone: &UTC,
    };
    let rows = expect(
        handle(
            &mut db,
            &now,
            "p",
            AppointmentsTrend,
            &json!({"range":"last_1_year"}),
        ),
        200,
    );
    assert_eq!(
        db.calls[0]["args"]["where"]["startTime"]["gte"],
        19416 * DAY
    );
    assert_eq!(rows.as_array().unwrap().len(), 13);
    assert_eq!(
        rows[0],
        json!({"year":2023,"month":2,"day":null,"label":"Feb","completed":0,"cancelled":0})
    );
    assert_eq!(rows[12]["label"], "Feb");
    assert_eq!(rows[12]["year"], 2024);
    let leap = run(&mut db, AppointmentsTrend, json!({"bucket":"day"}));
    assert_eq!(leap[0]["label"], "Feb 29");
    assert_eq!(leap[1]["label"], "Mar 1");
    assert_eq!(leap[31]["day"], 31);
}

#[test]
fn daylight_saving_uses_local_midnights_and_first_and_last_milliseconds() {
    let zone = Timeline {
        base: -5 * HOUR,
        changes: vec![
            (19792 * DAY + 7 * HOUR, -4 * HOUR),
            (20030 * DAY + 6 * HOUR, -5 * HOUR),
        ],
    };
    for (d, start, end, label) in [(19792, 5, 4, "Mar 10"), (20030, 4, 5, "Nov 3")] {
        let now = Clock {
            now_ms: d * DAY + 12 * HOUR,
            zone: &zone,
        };
        let lo = d * DAY + start * HOUR;
        let hi = (d + 1) * DAY + end * HOUR - 1;
        let mut db = fixture();
        db.visits = vec![
            visit(lo - 1, "COMPLETED", "outside"),
            visit(lo, "COMPLETED", "a"),
            visit(hi, "CANCELLED", "a"),
            visit(hi + 1, "CANCELLED", "outside"),
        ];
        let rows = expect(
            handle(
                &mut db,
                &now,
                "p",
                AppointmentsTrend,
                &json!({"range":"today","bucket":"day"}),
            ),
            200,
        );
        assert_eq!(rows.as_array().unwrap().len(), 1);
        assert_eq!(rows[0]["label"], label);
        assert_eq!(rows[0]["completed"], 1);
        assert_eq!(rows[0]["cancelled"], 1);
        assert_eq!(
            db.calls[0]["args"]["where"]["startTime"],
            json!({"gte":lo,"lte":hi})
        );
    }
}

#[test]
fn default_months_keep_wire_order_and_exclude_foreign_rows() {
    let mut db = fixture();
    db.visits = vec![
        visit(19782 * DAY - 1, "COMPLETED", "old"),
        visit(MAR31, "COMPLETED", "a"),
        visit(MAR31, "CANCELLED", "b"),
        visit(MAR31, "REQUESTED", "c"),
        visit(MAR31, "COMPLETED", "other"),
    ];
    db.visits[4].organisation_id = "q".into();
    for q in [
        json!({}),
        json!({"range":"TODAY","bucket":"weekly"}),
        json!({"range":["today"],"bucket":["day"]}),
    ] {
        let response = handle(&mut db, &clock(), "p", AppointmentsTrend, &q);
        assert_eq!(response.status, 200);
        assert_eq!(
            response.body,
            r#"[{"label":"Feb","year":2024,"month":2,"day":null,"completed":0,"cancelled":0},{"label":"Mar","year":2024,"month":3,"day":null,"completed":1,"cancelled":1}]"#
        );
    }
}

#[test]
fn leaders_require_completed_scoped_rows_and_valid_leads() {
    let mut db = fixture();
    db.visits = vec![
        visit(MAR31, "COMPLETED", "z"),
        visit(MAR31, "CANCELLED", "a"),
        visit(MAR31, "COMPLETED", ""),
        visit(MAR31, "COMPLETED", "x"),
        visit(19782 * DAY - 1, "COMPLETED", "old"),
    ];
    db.visits[3].organisation_id = "other".into();
    for lead in [Value::Null, json!("raw"), json!({}), json!({"id":42})] {
        db.visits.push(Appointment {
            lead,
            ..visit(MAR31, "COMPLETED", "")
        });
    }
    let reply = handle(&mut db, &clock(), "p", AppointmentLeaders, &json!({}));
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, r#"[{"staffId":"z","completedAppointments":1}]"#);
    assert_eq!(
        db.calls[0]["args"],
        json!({"where":{"organisationId":"p","startTime":{"gte":19782*DAY,"lte":19814*DAY-1},"status":"COMPLETED"},"select":{"lead":true}})
    );
}

#[test]
fn leaders_keep_first_seen_ties_and_default_five() {
    let mut db = fixture();
    for id in ["z", "b", "a", "b", "c", "x", "d", "a", "y"] {
        db.visits.push(visit(MAR31, "COMPLETED", id));
    }
    assert_eq!(
        run(&mut db, AppointmentLeaders, json!({})),
        json!([
        {"staffId":"b","completedAppointments":2},{"staffId":"a","completedAppointments":2},{"staffId":"z","completedAppointments":1},
        {"staffId":"c","completedAppointments":1},{"staffId":"x","completedAppointments":1}])
    );
}

#[test]
fn limits_follow_number_coercion_and_slice_end() {
    let mut db = fixture();
    for i in 0..7 {
        db.visits.push(visit(MAR31, "COMPLETED", &i.to_string()));
    }
    for (limit, size) in [
        (json!(""), 5),
        (json!(0), 5),
        (json!("0"), 0),
        (json!("  "), 0),
        (json!("0x2"), 2),
        (json!("0b11"), 3),
        (json!("0o4"), 4),
        (json!("2.9"), 2),
        (json!("-2.9"), 5),
        (json!("-0.8"), 0),
        (json!(-1), 6),
        (json!("-20"), 0),
        (json!("2e1"), 7),
        (json!("Infinity"), 7),
        (json!("+Infinity"), 7),
        (json!("-Infinity"), 0),
        (json!("inf"), 0),
        (json!("bad"), 0),
        (json!(true), 1),
        (json!(false), 5),
        (json!(null), 5),
        (json!([]), 0),
        (json!([null]), 0),
        (json!(["2"]), 2),
        (json!(["2", "3"]), 0),
        (json!({}), 0),
        (json!("0xg"), 0),
        (json!("\u{feff}2"), 2),
    ] {
        let rows = run(&mut db, AppointmentLeaders, json!({"limit":limit}));
        assert_eq!(rows.as_array().unwrap().len(), size, "{limit}");
    }
}

#[test]
fn empty_stock_omits_movement_reads_and_preserves_null_cycle() {
    let mut db = fixture();
    let reply = handle(&mut db, &clock(), "p", InventoryTurnover, &json!({}));
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body,
        r#"{"year":2024,"turnsPerYear":0,"restockCycleDays":null,"targetTurnsPerYear":8,"trend":[]}"#
    );
    db.items.push(Item {
        organisation_id: "q".into(),
        ..item("other", 1)
    });
    assert_eq!(run(&mut db, ProductTurnover, json!({})), json!([]));
    assert_eq!(db.calls.len(), 2);
    assert!(db.calls.iter().all(|v| v["op"] == "inventoryItem"));
}

#[test]
fn annual_filters_and_round_half_up_use_current_stock() {
    let mut db = stock();
    db.moves.extend([
        movement("a", -99, 19723 * DAY - 1),
        movement("a", -99, 20089 * DAY),
    ]);
    let reply = handle(&mut db, &clock(), "p", InventoryTurnover, &json!({}));
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body,
        r#"{"year":2024,"turnsPerYear":2,"restockCycleDays":183,"targetTurnsPerYear":8,"trend":[{"month":"Mar","year":2024,"turnover":2}]}"#
    );
    assert_eq!(db.calls,json!([
        {"op":"inventoryItem","args":{"where":{"organisationId":"p"},"select":{"id":true,"onHand":true,"name":true}}},
        {"op":"inventoryStockMovement","args":{"where":{"itemId":{"in":["a"]},"createdAt":{"gte":19723*DAY,"lte":20089*DAY-1},"change":{"lt":0}},"select":{"itemId":true,"change":true,"createdAt":true}}}
    ]).as_array().unwrap().clone());
}

#[test]
fn stock_filters_reject_unowned_incoming_and_unlinked_movements() {
    let mut db = stock();
    db.items.push(Item {
        organisation_id: "q".into(),
        ..item("secret", 100)
    });
    db.moves.extend([
        movement("secret", -10, MAR31),
        movement("other", -30, MAR31),
        movement("a", 50, MAR31),
        movement("a", 0, MAR31),
        movement("a", -60, MAR31 - 1),
        Movement {
            item_id: None,
            ..movement("a", -10, MAR31)
        },
        Movement {
            change: None,
            ..movement("a", -10, MAR31)
        },
    ]);
    let query = json!({"range":"today","organisationId":"q","itemId":"secret"});
    let inventory = run(&mut db, InventoryTurnover, query.clone());
    assert_eq!(inventory["turnsPerYear"], 2);
    assert_eq!(
        run(&mut db, ProductTurnover, query),
        json!([{"itemId":"a","name":"Item a","turnover":2}])
    );
    assert_eq!(
        db.calls[3]["args"],
        json!({"where":{"itemId":{"in":["a"]},"createdAt":{"gte":MAR31,"lte":MAR31+DAY-1},"change":{"lt":0}},"select":{"itemId":true,"change":true}})
    );
}

#[test]
fn stock_range_overrides_calendar_but_retains_requested_year() {
    let mut db = stock();
    db.items.push(item("b", 10));
    db.moves.extend([
        movement("b", -10, 19447 * DAY),
        movement("a", -5, 19723 * DAY),
        movement("b", -5, 19723 * DAY),
    ]);
    let row = run(
        &mut db,
        InventoryTurnover,
        json!({"year":"2020","range":"last_1_year","targetTurns":"12.5"}),
    );
    assert_eq!(
        row,
        json!({"year":2020,"turnsPerYear":2,"restockCycleDays":183,"targetTurnsPerYear":12.5,
        "trend":[{"month":"Mar","year":2023,"turnover":0.5},{"month":"Jan","year":2024,"turnover":0.5},{"month":"Mar","year":2024,"turnover":1}]})
    );
    for raw in [json!("unknown"), json!(["today"])] {
        let row = run(&mut db, InventoryTurnover, json!({"range":raw}));
        assert_eq!(row["turnsPerYear"], 1);
        assert_eq!(
            db.calls.last().unwrap()["args"]["where"]["createdAt"]["gte"],
            19806 * DAY
        );
    }
}

#[test]
fn local_year_and_month_follow_the_practice_clock() {
    let zone = Timeline {
        base: 5 * HOUR + 45 * 60_000,
        changes: vec![],
    };
    let now = Clock {
        zone: &zone,
        now_ms: 19723 * DAY - 2 * HOUR,
    };
    let mut db = stock();
    let first = 19723 * DAY - zone.base;
    db.moves = vec![
        movement("a", -10, first - 1),
        movement("a", -5, first),
        movement("a", -10, 19754 * DAY - zone.base),
    ];
    let row = expect(
        handle(&mut db, &now, "p", InventoryTurnover, &json!({})),
        200,
    );
    assert_eq!(row["year"], 2024);
    assert_eq!(
        row["trend"],
        json!([{"month":"Jan","year":2024,"turnover":0.5},{"month":"Feb","year":2024,"turnover":1}])
    );
    assert_eq!(
        db.calls[1]["args"]["where"]["createdAt"],
        json!({"gte":first,"lte":20089*DAY-zone.base-1})
    );
}

#[test]
fn zero_and_negative_denominators_have_distinct_monthly_rules() {
    let mut db = stock();
    db.items[0].on_hand = Some(0);
    assert_eq!(
        run(&mut db, InventoryTurnover, json!({}))["turnsPerYear"],
        20
    );
    db.items[0].on_hand = Some(-5);
    let row = run(&mut db, InventoryTurnover, json!({}));
    assert_eq!(row["turnsPerYear"], -4);
    assert!(row["restockCycleDays"].is_null());
    assert_eq!(row["trend"][0]["turnover"], 0);
    db.items.push(item("b", 5));
    assert_eq!(
        run(&mut db, InventoryTurnover, json!({}))["turnsPerYear"],
        20
    );
    db.moves.clear();
    assert!(run(&mut db, InventoryTurnover, json!({}))["restockCycleDays"].is_null());
}

#[test]
fn product_order_is_by_consumption_before_slicing() {
    let mut db = fixture();
    db.items = vec![item("a", 1), item("b", 0), item("c", 100), item("z", 3)];
    db.moves = vec![
        movement("c", -2, MAR31),
        movement("b", -8, MAR31),
        movement("a", -10, MAR31),
        movement("c", -8, MAR31),
    ];
    let reply = handle(
        &mut db,
        &clock(),
        "p",
        ProductTurnover,
        &json!({"limit":"-1"}),
    );
    assert_eq!(
        reply.body,
        r#"[{"itemId":"c","name":"Item c","turnover":0.1},{"itemId":"a","name":"Item a","turnover":10}]"#
    );
    let rows = run(&mut db, ProductTurnover, json!({}));
    assert_eq!(rows.as_array().unwrap().len(), 3);
    assert_eq!(rows[2], json!({"itemId":"b","name":"Item b","turnover":8}));
    assert_eq!(
        db.calls[1]["args"]["where"]["itemId"]["in"],
        json!(["a", "b", "c", "z"])
    );
}

#[test]
fn product_default_ten_and_full_integer_consumption() {
    let mut db = fixture();
    for i in 0..12 {
        db.items.push(item(&i.to_string(), 1));
        db.moves.push(movement(&i.to_string(), -1, MAR31));
    }
    db.items[11].on_hand = None;
    db.items[11].name = None;
    db.moves[11].change = Some(i32::MIN);
    let rows = run(&mut db, ProductTurnover, json!({}));
    assert_eq!(rows.as_array().unwrap().len(), 10);
    assert_eq!(
        rows[0],
        json!({"itemId":"11","name":"Unknown","turnover":2147483648u64})
    );
    assert_eq!(rows[9]["itemId"], "8");
}

#[test]
fn year_and_target_coercion_preserve_wire_numbers() {
    let mut db = stock();
    let row = run(
        &mut db,
        InventoryTurnover,
        json!({"year":"0","targetTurns":"0"}),
    );
    assert_eq!(row["year"], 0);
    assert_eq!(row["targetTurnsPerYear"], 0);
    assert_eq!(
        db.calls[1]["args"]["where"]["createdAt"],
        json!({"gte":-25567*DAY,"lte":-25202*DAY-1})
    );
    for (target, text) in [
        ("1e-7", "1e-7"),
        ("1e-6", "0.000001"),
        ("1e21", "1e+21"),
        ("bad", "null"),
        ("Infinity", "null"),
    ] {
        let reply = handle(
            &mut db,
            &clock(),
            "p",
            InventoryTurnover,
            &json!({"range":"today","year":"bad","targetTurns":target}),
        );
        assert_eq!(reply.status, 200);
        assert!(
            reply
                .body
                .starts_with(r#"{"year":null,"turnsPerYear":2,"restockCycleDays":183,"#)
        );
        assert!(
            reply
                .body
                .contains(&format!(r#""targetTurnsPerYear":{text},"trend":"#))
        );
    }
}

#[test]
fn invalid_calendar_and_ambiguous_items_fail_closed() {
    let mut db = stock();
    for year in ["bad", "10000", "-1"] {
        expect(
            handle(
                &mut db,
                &clock(),
                "p",
                InventoryTurnover,
                &json!({"year":year}),
            ),
            500,
        );
    }
    db.items.push(item("a", 2));
    expect(
        handle(&mut db, &clock(), "p", ProductTurnover, &json!({})),
        500,
    );
    assert!(db.calls.iter().all(|v| v["op"] == "inventoryItem"));
    for ms in [i64::MAX, -719162 * DAY] {
        let now = Clock {
            now_ms: ms,
            zone: &UTC,
        };
        expect(
            handle(&mut db, &now, "p", AppointmentsTrend, &json!({})),
            500,
        );
    }
    assert_eq!(db.calls.len(), 4);
}

#[test]
fn restock_domain_distinguishes_absence_from_a_rounded_zero() {
    for turns in [0.0, -0.0, -1.0, -f64::MAX] {
        assert_eq!(restock_cycle_days(turns).unwrap(), None);
    }
    for (turns, days) in [(2.0, 183.0), (730.0, 1.0), (731.0, 0.0), (f64::MAX, 0.0)] {
        assert_eq!(restock_cycle_days(turns).unwrap(), Some(days));
    }
}

#[test]
fn nonfinite_turnover_and_interval_overflow_are_errors() {
    for turns in [
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        f64::MIN_POSITIVE,
    ] {
        assert!(restock_cycle_days(turns).is_err());
    }
}
