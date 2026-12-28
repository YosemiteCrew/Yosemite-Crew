use serde_json::{Value as Json, from_value, json};
use yc_backend::templates::{Ownership::*, *};

const FORMS: Caller = Caller {
    user: "u",
    practice: "p",
    forms: true,
    tasks: false,
};
const TASKS: Caller = Caller {
    user: "u",
    practice: "p",
    forms: false,
    tasks: true,
};
const Q: &str = "questionnaire";
const P: &str = "plan-definition";
const STAMP: &str = "2026-03-01T00:00:00.000Z";
const ORG: &str = "organisation/p";
const ME: &str = "organisation/p/users/me";
const ID: &str = "organisation/p/a";

fn row(kind: &str, owner: Ownership) -> Json {
    json!({
    "id":"a","kind":kind,"ownership":owner,"organisationId":(owner!=Library).then_some("p"),
    "ownerUserId":(owner==Personal).then_some("u"),"name":"Example","description":null,
    "status":"PUBLISHED","scope":"SERVICE","rules":null,"createdBy":"u","updatedBy":"u",
    "createdAt":STAMP,"updatedAt":STAMP,"publishedVersion":1,"latestVersion":4,
    "versions":[],"catalogLinks":[]
    })
}
fn version(n: i32, schema: Json) -> Json {
    json!({
    "id":format!("v{n}"),"templateId":"a","version":n,"createdBy":"u",
    "createdAt":STAMP,"updatedAt":STAMP,"publishedAt":null,"schemaSnapshot":schema,
    "renderConfigSnapshot":null,"validationSnapshot":null
    })
}
#[derive(Default)]
struct Store {
    rows: Vec<Json>,
    calls: Vec<String>,
    overflow: bool,
}
impl Reader for Store {
    fn list(&mut self, f: &Filter<'_>, limit: usize) -> Read<Vec<Template>> {
        assert_eq!(f.practice, (f.ownership != Library).then_some("p"));
        assert_eq!(f.owner, (f.ownership == Personal).then_some("u"));
        assert_eq!(limit, LIMIT);
        assert!(f.search.is_none());
        self.calls.push(format!("{:?}", f.ownership));
        if self.overflow {
            return Ok((0..=limit)
                .map(|_| from_value(self.rows[0].clone()).unwrap())
                .collect());
        }
        Ok(self
            .rows
            .iter()
            .cloned()
            .map(|t| from_value(t).unwrap())
            .collect())
    }
    fn by_id(&mut self, _: &Caller, id: &str) -> Read<Option<Template>> {
        self.calls.push(format!("id:{id}"));
        Ok(self.rows.first().cloned().map(|v| from_value(v).unwrap()))
    }
    fn version(&mut self, _: &Caller, _: &str, _: i32) -> Read<Option<Version>> {
        panic!("unexpected version read")
    }
    fn appointment(
        &mut self,
        _: &str,
        _: Option<&str>,
        _: Option<&str>,
    ) -> Read<Option<Appointment>> {
        panic!("unexpected context read")
    }
    fn encounter(&mut self, _: &str, _: &str) -> Read<Option<Encounter>> {
        panic!("unexpected context read")
    }
    fn admission(&mut self, _: &str, _: &str) -> Read<Option<Encounter>> {
        panic!("unexpected context read")
    }
}
impl Store {
    fn new(rows: Vec<Json>) -> Self {
        Self {
            rows,
            ..Self::default()
        }
    }
    fn run(&mut self, c: Option<&Caller>, path: &str, q: Json) -> Response {
        self.calls.clear();
        fhir::get(self, c, &format!("/fhir/v1/template/{path}"), &q)
    }
    fn request(&mut self, kind: &str, tail: &str, q: Json) -> Response {
        self.run(
            Some(if kind == Q { &FORMS } else { &TASKS }),
            &format!("{kind}/{tail}"),
            q,
        )
    }
}

#[test]
fn permissions_and_routing() {
    let mut s = Store::default();
    for (family, wrong) in [(Q, &TASKS), (P, &FORMS)] {
        for suffix in ["library", ORG, ME, ID] {
            assert_eq!(
                s.run(Some(wrong), &format!("{family}/{suffix}"), json!({}))
                    .0,
                403
            );
            assert!(s.calls.is_empty());
        }
        for key in ["userId", "ownerUserId", "organisationId"] {
            assert_eq!(s.request(family, ME, json!({(key):"x"})).0, 403);
        }
        assert_eq!(s.request(family, "organisation/other", json!({})).0, 403);
        assert_eq!(s.request(family, "organisation/p/x/y", json!({})).0, 404);
    }
    for caller in [
        None,
        Some(&Caller { user: " ", ..FORMS }),
        Some(&Caller {
            practice: "",
            ..FORMS
        }),
    ] {
        assert_eq!(s.run(caller, "questionnaire/library", json!({})).0, 401);
    }
    for bad in ["x", "wrong/library", "questionnaire/other"] {
        assert_eq!(s.run(Some(&FORMS), bad, json!({})).0, 404)
    }
    assert_eq!(fhir::get(&mut s, Some(&FORMS), "/x", &json!({})).0, 404);
    assert!(s.calls.is_empty());
}

#[test]
fn lists_and_filters() {
    for (tail, owner) in [("library", Library), (ORG, Organisation), (ME, Personal)] {
        let mut s = Store::new(
            [
                "CONSENT",
                "FORM",
                "INVOICE",
                "CARE_PATHWAY",
                "TASK_TEMPLATE",
            ]
            .map(|k| row(k, owner))
            .to_vec(),
        );
        s.rows[1]["updatedAt"] = json!("2026-04-01T00:00:00.000Z");
        s.rows[1]["id"] = json!("b");
        for family in [Q, P] {
            let (code, b) = s.request(family, tail, json!({"search":["ignored"]}));
            assert_eq!(code, 200);
            assert_eq!(b["type"], "searchset");
            assert_eq!(b["total"], 2);
            assert_eq!(s.calls, [format!("{owner:?}")]);
            if family == Q {
                assert_eq!(b["entry"][0]["resource"]["id"], "b")
            }
            let kind = if family == Q {
                "CONSENT"
            } else {
                "INPATIENT_SCHEDULE"
            };
            assert_eq!(
                s.request(
                    family,
                    tail,
                    json!({"kind":kind,"scope":"SERVICE","status":"PUBLISHED"})
                )
                .1["total"],
                1
            );
            for q in [
                json!({"kind":"INVOICE"}),
                json!({"scope":"SPECIALITY"}),
                json!({"status":"ARCHIVED"}),
            ] {
                assert_eq!(s.request(family, tail, q).1["entry"], json!([]));
            }
        }
    }
}

#[test]
fn errors_and_returned_scope() {
    let mut s = Store::default();
    for family in [Q, P] {
        let (code, b) = s.request(
            family,
            ME,
            json!({"kind":["FORM"],"scope":"bad","status":"bad"}),
        );
        assert_eq!(code, 400);
        assert_eq!(b["message"], "Invalid FHIR payload.");
        assert_eq!(b["issues"].as_array().unwrap().len(), 3);
        assert!(s.calls.is_empty());
        assert_eq!(
            s.request(family, ID, json!({})),
            (404, json!({"message":"Template not found"}))
        );
        assert_eq!(s.request(family, "organisation/p/ ", json!({})).0, 400);
    }
    s.rows.push(row("FORM", Personal));
    s.rows[0]["ownerUserId"] = json!("foreign");
    assert_eq!(s.request(Q, ID, json!({})).0, 403);
    s.rows[0] = row("FORM", Organisation);
    s.rows[0]["organisationId"] = json!("x");
    assert_eq!(s.request(Q, ORG, json!({})).0, 403);
    assert_eq!(
        s.request(Q, ID, json!({})),
        (
            403,
            json!({"message":"Template does not belong to organisation"})
        )
    );
    s.rows[0] = row("FORM", Organisation);
    assert_eq!(s.request(Q, ME, json!({})).0, 403);
    assert_eq!(s.request(Q, "organisation/p/b", json!({})).0, 403);
    s.overflow = true;
    assert_eq!(s.request(Q, ORG, json!({})).0, 500);
}

#[test]
fn plans_latest_schema_and_extensions() {
    let mut t = row("TASK_TEMPLATE", Personal);
    t["description"] = json!("Example");
    t["versions"] = json!([
        version(1, Json::Null),
        version(
            3,
            json!({"sections":[{"id":"s","title":"Title","description":"Text"}]})
        ),
        version(2, Json::Null)
    ]);
    t["versions"][1]["renderConfigSnapshot"] = json!({"x":1});
    let mut s = Store::new(vec![t]);
    assert_eq!(
        s.request(Q, ID, json!({})),
        (404, json!({"message":"Questionnaire not found"}))
    );
    let (code, b) = s.request(P, ID, json!({"kind":"bad"}));
    assert_eq!(code, 200);
    assert_eq!(b["type"]["text"], "TASK_ASSIGNMENT");
    assert_eq!(b["action"][0]["title"], "Title");
    let ex = &b["extension"];
    assert_eq!(ex[3]["valueInteger"], 4);
    assert_eq!(ex[6]["valueInteger"], 1);
    assert_eq!(ex[7]["valueInteger"], 3);
    assert_eq!(ex[8], ex[11]);
    assert_eq!(ex[10]["valueString"], "{}");
    assert_eq!(s.calls, ["id:a"]);
    s.rows[0] = row("CARE_PATHWAY", Library);
    s.rows[0]["status"] = json!("ARCHIVED");
    s.rows[0]["publishedVersion"] = Json::Null;
    let (_, b) = s.request(P, ID, json!({}));
    assert_eq!(b["status"], "retired");
    assert_eq!(b["action"], json!([]));
    assert_eq!(b["extension"].as_array().unwrap().len(), 5);
}

fn with_fields(fields: Json) -> Store {
    let mut t = row("FORM", Organisation);
    t["versions"] = json!([version(
        1,
        json!({"sections":[{"id":"g","title":"Group","fields":fields}]})
    )]);
    Store::new(vec![t])
}

#[test]
fn questionnaire_choices_and_types() {
    let mut fields = vec![
        json!({"key":"x","type":"multiSelect","required":false,"label":"X","section":"s","order":0,
 "source":"USER","rules":{},"visibilityConditions":[],"defaultValue":"A","options":[{"value":"A","label":"Example"}]}),
    ];
    for key in [
        "select",
        "number",
        "boolean",
        "date",
        "signature",
        "richText",
        "instructionBlock",
        "textarea",
        "other",
        "repeater",
    ] {
        fields.push(json!({"type":key,"key":key}))
    }
    let mut s = with_fields(json!(fields));
    s.rows[0]["status"] = json!("DRAFT");
    s.rows[0]["createdBy"] = json!("");
    assert_eq!(
        s.request(P, ID, json!({})).1["message"],
        "PlanDefinition not found"
    );
    let (_, b) = s.request(Q, ID, json!({}));
    assert_eq!(b["status"], "draft");
    assert_eq!(b["meta"]["lastUpdated"], STAMP);
    let items = &b["item"][0]["item"];
    assert_eq!(items[0]["answerOption"][0]["valueCoding"]["code"], "A");
    assert_eq!(items[0]["repeats"], true);
    assert_eq!(items[1]["repeats"], false);
    assert_eq!(items[0]["extension"][1]["valueInteger"], 0);
    assert_eq!(items[0]["required"], false);
    for (i, ty) in [
        "choice",
        "choice",
        "decimal",
        "boolean",
        "date",
        "attachment",
        "text",
        "text",
        "text",
        "string",
        "string",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(items[i]["type"], *ty)
    }
}

#[test]
fn nested_row_projections() {
    let mut s = with_fields(json!([
    {"key":"taskBlocks","type":"repeater","defaultValue":[null,{"name":"Example"},{}]},
    {"key":"m","type":"medicationLine","defaultValue":[{"inventoryItemId":"i","medicineName":"Example","brand":"B"},{"medicineId":"j"},{}]}
    ]));
    let (_, b) = s.request(Q, ID, json!({}));
    let items = &b["item"][0]["item"];
    assert_eq!(
        items[0]["item"][0]["item"][3]["linkId"],
        "task_1_reminderOffsetMinutes"
    );
    assert_eq!(items[0]["item"][1]["text"], "Task 2");
    let groups = &items[1]["item"];
    assert_eq!(groups[0]["item"].as_array().unwrap().len(), 21);
    assert_eq!(groups[0]["item"][1]["extension"][1]["valueString"], "B");
    assert_eq!(groups[0]["item"][17]["text"], "Price (cents)");
    assert_eq!(groups[1]["linkId"], "j_group");
    assert_eq!(groups[2]["linkId"], "med_3_group");
}

#[test]
fn malformed_schema_fails_closed() {
    for fields in [
        json!(false),
        json!([null]),
        json!([{"type":"select","options":[null]}]),
    ] {
        let mut s = with_fields(fields);
        assert_eq!(
            s.request(Q, ID, json!({})),
            (500, json!({"message":"Internal Server Error"}))
        );
    }
    for family in [Q, P] {
        let mut s = Store::new(vec![row(
            if family == Q { "FORM" } else { "TASK_TEMPLATE" },
            Organisation,
        )]);
        for schema in [json!({}), json!({"sections":[null]})] {
            s.rows[0]["versions"] = json!([version(1, schema)]);
            assert_eq!(s.request(family, ID, json!({})).0, 500);
        }
        s.rows[0]["versions"] = json!([version(1, Json::Null)]);
        assert_eq!(s.request(family, ID, json!({})).0, 200);
    }
}
