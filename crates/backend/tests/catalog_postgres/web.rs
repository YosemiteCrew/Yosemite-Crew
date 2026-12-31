use super::{id, migrated, serial, service, store};
use postgres::Transaction;
use serde_json::{Value as V, json};
use std::cell::RefCell;
use yc_backend::catalog::web::{Reply, Request, handle};

const JSON: &str = "/v1/catalog/products";
const FHIR: &str = "/fhir/v1/healthcare-service";
const EXT: &str = "https://yosemitecrew.com/fhir/StructureDefinition/catalog-";
fn request<'a>(method: &'a str, path: &'a str, body: &'a V) -> Request<'a> {
    Request {
        method,
        path,
        body,
        query: &V::Null,
        organisation: Some(" Organization/a "),
        if_match: None,
    }
}
fn call(tx: &RefCell<Transaction<'_>>, r: Request<'_>) -> Reply {
    let permission = if r.method == "GET" {
        "specialities:view:any"
    } else {
        "specialities:edit:any"
    };
    handle(r, tx, |org, p| {
        assert_eq!((org, p), ("a", permission));
        assert!(
            tx.borrow_mut()
                .query_one("SELECT current_user='test_app'", &[])
                .unwrap()
                .get::<_, bool>(0)
        );
        Ok(())
    })
}
fn exam() -> V {
    json!({
        "resourceType": "HealthcareService",
        "name": "Exam",
        "providedBy": {
            "reference": "Organization/a"
        },
        "comment": "notes",
        "active": false,
        "extension": [
            {
                "url": format!("{EXT}unit-price"),
                "valueDecimal": 25
            },
            {
                "url": format!("{EXT}duration-minutes"),
                "valueInteger": 20
            }
        ]
    })
}
fn check(r: Reply, status: u16, body: V) {
    assert_eq!(r.status, status, "{:?}", r.body);
    assert_eq!(r.body, body);
    assert!(!r.retryable)
}
#[test]
fn round_trip() {
    let db = migrated();
    let mut c = db.session(false);
    let tx = RefCell::new(serial(&mut c));
    let created = call(&tx, request("POST", FHIR, &exam()));
    assert_eq!(created.status, 201);
    let product = created.body;
    assert_eq!(product["meta"]["versionId"], "1");
    assert_eq!(product["providedBy"]["reference"], "Organization/a");
    assert_eq!(product["extension"][2]["valueDecimal"], 25);
    let path = format!("{JSON}/{}", id(&product));
    check(
        call(&tx, request("GET", &path, &V::Null)),
        200,
        product.clone(),
    );
    let patch =
        json!({"resourceType":"HealthcareService","name":"Changed","meta":{"versionId":"72"}});
    let update = |tag| {
        call(
            &tx,
            Request {
                if_match: tag,
                ..request("PATCH", &path, &patch)
            },
        )
    };
    for tag in ["bad", "W/\"1\", W/\"3\"", "1oops", "+1", "9007199254740992"] {
        check(
            update(Some(tag)),
            400,
            json!({"message":"Invalid If-Match header."}),
        )
    }
    let changed = update(Some("W/\"1\""));
    assert_eq!(changed.status, 200);
    assert_eq!(changed.body["meta"]["versionId"], "2");
    assert_eq!(changed.body["name"], "Changed");
    assert_eq!(changed.body["active"], true);
    assert!(changed.body.get("comment").is_none());
    assert_eq!(changed.body["extension"].as_array().unwrap().len(), 2);
    check(
        update(Some("\"1\"")),
        409,
        json!({
            "error": {
                "code": "VERSION_CONFLICT",
                "message": "Catalog item has changed since it was last loaded.",
                "details": {
                    "expectedVersion": 1,
                    "currentVersion": 2
                }
            }
        }),
    );
    assert_eq!(update(None).body["meta"]["versionId"], "3");
    let stored = store(&mut tx.borrow_mut())
        .get_product_by_id(id(&product))
        .unwrap();
    assert!(stored["defaultPrice"].is_null() && stored["bookable"].is_null());
    tx.into_inner().rollback().unwrap();
    let tx = RefCell::new(serial(&mut c));
    check(
        call(&tx, request("GET", &path, &V::Null)),
        404,
        json!({"message":"Product not found."}),
    );
}
#[test]
fn practice_permissions() {
    let db = migrated();
    let mut c = db.session(false);
    let tx = RefCell::new(serial(&mut c));
    let mut body = exam();
    body["active"] = json!(true);
    let created = call(&tx, request("POST", JSON, &body)).body;
    let f = format!("{FHIR}/{}", id(&created));
    let j = format!("{JSON}/{}", id(&created));
    for (path, header, q) in [
        (
            &f,
            Some("b"),
            json!({"organization":"Organization/a","provided-by":"b"}),
        ),
        (&f, Some("b"), json!({"provided-by":"a"})),
        (&j, Some("a"), json!({"provided-by":"b","organization":"b"})),
        (&j, None, json!({"organisationId":"a","organizationId":"b"})),
        (&j, Some(" "), json!({"organizationId":"a"})),
    ] {
        check(
            call(
                &tx,
                Request {
                    organisation: header,
                    query: &q,
                    ..request("GET", path, &V::Null)
                },
            ),
            200,
            created.clone(),
        )
    }
    let other = handle(
        Request {
            organisation: Some("b"),
            ..request("GET", &j, &V::Null)
        },
        &tx,
        |o, p| {
            assert_eq!((o, p), ("b", "specialities:view:any"));
            Ok(())
        },
    );
    assert_eq!(other.status, 404);
    let denied = handle(request("PATCH", &f, &body), &tx, |o, p| {
        assert_eq!((o, p), ("a", "specialities:edit:any"));
        Err((403, "Read only"))
    });
    check(denied, 403, json!({"message":"Read only"}));
    let mismatch = json!({"message":"Organisation does not match the authorized organisation."});
    check(
        call(
            &tx,
            Request {
                query: &json!({"organisationId":"b"}),
                ..request("GET", &j, &V::Null)
            },
        ),
        403,
        mismatch.clone(),
    );
    body["providedBy"]["reference"] = json!("Organization/b");
    check(
        call(&tx, request("POST", JSON, &body)),
        403,
        mismatch.clone(),
    );
    check(
        call(&tx, request("PATCH", &f, &body)),
        403,
        mismatch.clone(),
    );
    body["providedBy"]["reference"] = json!("Organization/a");
    body["organisationId"] = json!("b");
    check(call(&tx, request("PATCH", &f, &body)), 403, mismatch);
    check(call(&tx, request("GET", &f, &V::Null)), 200, created);
    assert_eq!(
        tx.borrow_mut()
            .query_one(r#"SELECT count(*) FROM "ProductItem""#, &[])
            .unwrap()
            .get::<_, i64>(0),
        1
    );
}
#[test]
fn malformed_resources() {
    let db = migrated();
    let mut c = db.session(false);
    let tx = RefCell::new(serial(&mut c));
    for (m, p) in [
        ("GET", FHIR),
        ("DELETE", "/v1/catalog/products/x"),
        ("POST", "/v1/catalog/products/x"),
        ("GET", "/fhir/v1/healthcare-service/x/y"),
        ("GET", "/elsewhere"),
    ] {
        assert_eq!(
            handle(request(m, p, &V::Null), &tx, |_, _| panic!()).status,
            404
        )
    }
    for v in [
        exam(),
        json!([{"organisationId":"a"},{"organisationId":"b"}]),
        json!({"organisationId":{"not":""}}),
    ] {
        check(
            handle(
                Request {
                    organisation: None,
                    ..request("POST", JSON, &v)
                },
                &tx,
                |_, _| panic!(),
            ),
            400,
            json!({"message":"Missing userId or organisationId"}),
        )
    }
    for o in ["Organization/", "a/b", "$id", "a\0z"] {
        assert_eq!(
            handle(
                Request {
                    organisation: Some(o),
                    ..request("POST", JSON, &exam())
                },
                &tx,
                |_, _| panic!()
            )
            .status,
            400
        )
    }
    for (v, kind) in [
        (json!([{"organisationId":"a"}]), "array"),
        (V::Null, "null"),
        (json!(false), "boolean"),
        (json!(4), "number"),
        (json!("s"), "string"),
    ] {
        let mut r = request("POST", JSON, &v);
        if v.is_array() {
            r.organisation = None
        }
        check(
            call(&tx, r),
            400,
            json!({
                "message": "Invalid payload. Expected FHIR HealthcareService resource.",
                "errors": {
                    "formErrors": [
                        format!("Invalid input: expected object, received {kind}")
                    ],
                    "fieldErrors": {}
                }
            }),
        )
    }
    let bad = json!({"organisationId":"a","resourceType":"Patient"});
    check(
        call(
            &tx,
            Request {
                organisation: None,
                ..request("POST", FHIR, &bad)
            },
        ),
        400,
        json!({
            "message": "Invalid payload. Expected FHIR HealthcareService resource.",
            "errors": {
                "formErrors": [],
                "fieldErrors": {
                    "resourceType": [
                        "Invalid input: expected \"HealthcareService\""
                    ]
                }
            }
        }),
    );
    for (field, v, msg) in [
        ("providedBy", V::Null, "organisationId is required."),
        (
            "providedBy",
            json!({"reference":3}),
            "Invalid organisationId.",
        ),
        ("extension", json!({}), "Invalid extension."),
        ("name", V::Null, "name is required."),
    ] {
        let mut b = exam();
        b[field] = v;
        check(
            call(&tx, request("POST", FHIR, &b)),
            400,
            json!({"message":msg}),
        )
    }
}
#[test]
fn package_and_conflicts() {
    let db = migrated();
    let mut c = db.session(false);
    let tx = RefCell::new(serial(&mut c));
    let mut unavailable = exam();
    unavailable["specialty"] = json!([{"coding":[{"code":"unknown"}]}]);
    check(
        call(&tx, request("POST", FHIR, &unavailable)),
        404,
        json!({"error":{
            "code":"NOT_FOUND",
            "message":"Speciality not found for the organisation."
        }}),
    );
    let mut leaf = exam();
    leaf["active"] = json!(true);
    let child = call(&tx, request("POST", JSON, &leaf)).body;
    check(
        call(&tx, request("POST", FHIR, &child)),
        409,
        json!({
            "error": {
                "code": "DUPLICATE_CATALOG_CODE",
                "message": "Catalog code already exists in this organisation.",
                "details": {
                    "code": "CS-0001"
                }
            }
        }),
    );
    let mut pkg = json!({
        "resourceType": "HealthcareService",
        "name": "Pack",
        "providedBy": {
            "reference": "Organization/a"
        },
        "extension": [
            {
                "url": format!("{EXT}product-kind"),
                "valueString": "PACKAGE"
            },
            {
                "url": format!("{EXT}package-item"),
                "extension": [
                    {
                        "url": "childProductItemId",
                        "valueString": id(&child)
                    },
                    {
                        "url": "quantity",
                        "valueInteger": 2
                    },
                    {
                        "url": "pricingMode",
                        "valueString": "INHERITED_PRICE"
                    }
                ]
            }
        ]
    });
    let result = call(&tx, request("POST", JSON, &pkg));
    assert_eq!(result.status, 201, "{:?}", result.body);
    let path = format!("{FHIR}/{}", id(&result.body));
    let price = result.body["extension"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["url"] == format!("{EXT}package-gross-amount"))
        .unwrap();
    assert_eq!(price["valueDecimal"].as_f64(), Some(50.0));
    check(call(&tx, request("GET", &path, &V::Null)), 200, result.body);
    pkg["extension"][1]["extension"][1]["valueInteger"] = json!(1.5);
    check(
        call(&tx, request("PATCH", &path, &pkg)),
        400,
        json!({"message":"Expected a safe integer in valueInteger."}),
    );
    pkg["extension"][1]["extension"][1]["valueInteger"] = json!(1);
    pkg["providedBy"] = V::Null;
    let update = call(&tx, request("PATCH", &path, &pkg));
    assert_eq!(update.body["meta"]["versionId"], "2");
    tx.into_inner().commit().unwrap();
    let tx = RefCell::new(serial(&mut c));
    check(call(&tx, request("GET", &path, &V::Null)), 200, update.body)
}
#[test]
fn storage_and_conversion_errors() {
    let db = migrated();
    let mut c = db.session(false);
    let mut d = db.session(false);
    let mut seed = serial(&mut c);
    let v = store(&mut seed).create_product(&service()).unwrap();
    seed.commit().unwrap();
    let path = format!("{JSON}/{}", id(&v));
    let tx = RefCell::new(serial(&mut d));
    assert_eq!(call(&tx, request("GET", &path, &V::Null)).status, 200);
    let mut other = serial(&mut c);
    store(&mut other)
        .update_product(id(&v), &json!({"name":"Other"}))
        .unwrap();
    other.commit().unwrap();
    let race = call(&tx, request("PATCH", &path, &exam()));
    assert!(race.retryable);
    assert_eq!(race.status, 500);
    assert_eq!(
        race.body,
        json!({"message":"Unable to update catalog product."})
    );
    tx.into_inner().rollback().unwrap();
    let tx = RefCell::new(serial(&mut c));
    tx.borrow_mut()
        .batch_execute(r#"UPDATE "ProductPrice" SET "unitPrice"='NaN'"#)
        .unwrap();
    check(
        call(&tx, request("GET", &path, &V::Null)),
        500,
        json!({"message":"Unable to fetch catalog product."}),
    );
    tx.borrow_mut()
        .batch_execute(r#"ALTER TABLE "ProductItem" RENAME TO unavailable"#)
        .unwrap();
    check(
        call(&tx, request("POST", JSON, &exam())),
        500,
        json!({"message":"Unable to create catalog product."}),
    );
}

const CREATE: &str = "/v1/catalog/organisations/a/specialities/spec/packages";
fn package_data(tx: &RefCell<Transaction<'_>>) -> (V, V) {
    tx.borrow_mut()
        .batch_execute(r#"INSERT INTO "Speciality" VALUES ('spec','a'),('other','b')"#)
        .unwrap();
    let mut leaf = service();
    leaf["price"]["unitPrice"] = json!(0.1);
    let child = store(&mut tx.borrow_mut()).create_product(&leaf).unwrap();
    let data = json!({
        "name": " Bundle ",
        "breakdown": [{"childItemId": id(&child),
        "quantity": 3,
        "pricingMode": "INHERITED_PRICE"}]
    });
    (child, data)
}

#[test]
fn package_detail() {
    let db = migrated();
    let mut c = db.session(false);
    let tx = RefCell::new(serial(&mut c));
    let (child, mut data) = package_data(&tx);
    data["organisationId"] = json!("b");
    data["code"] = json!(" KIT ");
    data["description"] = json!(" Notes ");
    data["supportCount"] = json!(2);
    data["additionalDiscountPercent"] = json!(5);
    data["appointmentModes"] = json!(["INPATIENT"]);
    data["maxDiscountPercent"] = json!(100);
    data["breakdown"][0]["isOptional"] = json!(true);
    data["breakdown"][0]["sortOrder"] = json!(7);
    let created = call(
        &tx,
        Request {
            organisation: Some("b"),
            ..request("POST", CREATE, &data)
        },
    );
    assert_eq!(created.status, 201, "{:?}", created.body);
    let product = created.body;
    assert_eq!(product["kind"], "PACKAGE");
    assert_eq!(product["organisationId"], "a");
    assert_eq!(product["specialityId"], "spec");
    assert_eq!(product["version"], 1);
    assert_eq!(
        product["bookable"],
        json!({"durationMinutes":30,"supportsInpatient":true,"supportsOutpatient":false})
    );
    assert_eq!(product["defaultPrice"]["unitPrice"], 0);
    assert!(product["packageItems"][0].get("unitPrice").is_none());
    let path = format!("/v1/catalog/organisations/a/packages/{}", id(&product));
    let short = format!("/v1/catalog/packages/{}", id(&product));
    let gross = 0.1 * 3.;
    let discount = gross * 0.1;
    let extra = (gross - discount) * 0.05;
    let detail = json!({
        "id": id(&product),
        "version": 1,
        "name": "Bundle",
        "description": "Notes",
        "code": "KIT",
        "isBookable": true,
        "isActive": true,
        "durationMinutes": 30,
        "maxDiscountPercent": 100,
        "leadCount": 1,
        "supportCount": 2,
        "additionalDiscountPercent": 5,
        "breakdownItemCount": 1,
        "grossAmount": gross,
        "itemDiscountAmount": discount,
        "additionalDiscountAmount": extra,
        "totalAmount": gross-discount-extra,
        "currency": "USD",
        "items": [{"id": product["packageItems"][0]["id"],
        "type": "CONSULTATION",
        "childItemKind": "CONSULTATION",
        "childItemId": id(&child),
        "childItemCode": child["code"],
        "childItemName": "Exam",
        "name": "Exam",
        "quantity": 3,
        "pricingMode": "INHERITED_PRICE",
        "overridePrice": null,
        "isOptional": true,
        "sortOrder": 7,
        "currency": "USD",
        "unitPrice": 0.1,
        "grossAmount": gross,
        "discountPercent": 10,
        "discountAmount": discount,
        "finalAmount": gross-discount}]
    });
    for url in [&short, &path] {
        check(
            call(&tx, request("GET", url, &V::Null)),
            200,
            detail.clone(),
        );
    }
    let mut edit = json!({
        "name": "Edited",
        "isActive": false,
        "isBookable": false,
        "currency": " EUR ",
        "unitPrice": 25,
        "defaultDiscountPercent": 0,
        "leadCount": 0,
        "breakdown": [{"childItemId": id(&child),
        "quantity": 2,
        "pricingMode": "OVERRIDE_PRICE",
        "overridePrice": 8,
        "discountPercent": 25}]
    });
    let changed = call(
        &tx,
        Request {
            if_match: Some("1"),
            ..request("PATCH", &path, &edit)
        },
    );
    assert_eq!(changed.status, 200, "{:?}", changed.body);
    assert_eq!(changed.body["version"], 2);
    assert_eq!(changed.body["specialityId"], "spec");
    assert_eq!(changed.body["defaultPrice"]["unitPrice"], 25);
    assert_eq!(changed.body["bookable"], V::Null);
    assert_eq!(changed.body["description"], V::Null);
    let updated = call(&tx, request("GET", &short, &V::Null)).body;
    assert_eq!(updated["items"][0]["unitPrice"], 8);
    assert_eq!(updated["totalAmount"].as_f64(), Some(12.));
    assert_eq!(updated["leadCount"], 0);
    assert_eq!(updated["supportCount"], 0);
    assert_eq!(updated["currency"], "EUR");
    assert_eq!(updated["isActive"], false);
    edit = json!({
        "name": "Free",
        "isBookable": true,
        "breakdown": [{"childItemId": id(&child),
        "quantity": 1,
        "pricingMode": "INCLUDED"}]
    });
    let included = call(&tx, request("PATCH", &path, &edit)).body;
    assert_eq!(included["bookable"]["supportsOutpatient"], true);
    assert_eq!(included["defaultPrice"], changed.body["defaultPrice"]);
    let free = call(&tx, request("GET", &short, &V::Null)).body;
    assert_eq!(free["items"][0]["unitPrice"], 0);
    assert_eq!(free["totalAmount"].as_f64(), Some(0.));
}

#[test]
fn package_cross_route() {
    let db = migrated();
    let mut c = db.session(false);
    let tx = RefCell::new(serial(&mut c));
    let (_, data) = package_data(&tx);
    let product = call(&tx, request("POST", CREATE, &data)).body;
    let path = format!("/v1/catalog/organisations/a/packages/{}", id(&product));
    let fhir = format!("{FHIR}/{}", id(&product));
    let mut resource = call(&tx, request("GET", &fhir, &V::Null)).body;
    assert_eq!(resource["meta"]["versionId"], "1");
    resource["name"] = json!("Revised");
    let changed = call(
        &tx,
        Request {
            if_match: Some("1"),
            ..request("PATCH", &fhir, &resource)
        },
    );
    assert_eq!(changed.status, 200, "{:?}", changed.body);
    assert_eq!(changed.body["meta"]["versionId"], "2");
    let before = call(&tx, request("GET", &path, &V::Null)).body;
    assert_eq!(before["name"], "Revised");
    assert_eq!(before["version"], 2);
    check(
        call(
            &tx,
            Request {
                if_match: Some("1"),
                ..request("PATCH", &path, &data)
            },
        ),
        409,
        json!({
            "error": {"code": "VERSION_CONFLICT",
            "message": "Catalog item has changed since it was last loaded.",
            "details": {"expectedVersion": 1,
            "currentVersion": 2}}
        }),
    );
    check(call(&tx, request("GET", &path, &V::Null)), 200, before);
    check(
        call(&tx, request("GET", &fhir, &V::Null)),
        200,
        changed.body,
    );
    tx.into_inner().rollback().unwrap();
    let tx = RefCell::new(serial(&mut c));
    check(
        call(&tx, request("GET", &path, &V::Null)),
        404,
        json!({"message":"Package not found."}),
    );
}

#[test]
fn package_scope() {
    let db = migrated();
    let mut c = db.session(false);
    let tx = RefCell::new(serial(&mut c));
    let (child, data) = package_data(&tx);
    let other = CREATE.replace("/spec/", "/other/");
    check(
        call(&tx, request("POST", &other, &data)),
        404,
        json!({"error":{"code":"NOT_FOUND","message":"Speciality not found for the organisation."}}),
    );
    let leaf = format!("/v1/catalog/packages/{}", id(&child));
    check(
        call(&tx, request("GET", &leaf, &V::Null)),
        404,
        json!({"message":"Package not found."}),
    );
    let product = call(&tx, request("POST", CREATE, &data)).body;
    let path = format!("/v1/catalog/organisations/b/packages/{}", id(&product));
    check(
        handle(request("GET", &path, &V::Null), &tx, |org, p| {
            assert_eq!((org, p), ("b", "specialities:view:any"));
            Ok(())
        }),
        404,
        json!({"message":"Package not found."}),
    );
    check(
        handle(request("PATCH", &path, &data), &tx, |org, p| {
            assert_eq!((org, p), ("b", "specialities:edit:any"));
            Err((403, "Denied"))
        }),
        403,
        json!({"message":"Denied"}),
    );
    check(
        call(
            &tx,
            Request {
                query: &json!({"organisationId":"b"}),
                ..request("GET", &leaf, &V::Null)
            },
        ),
        403,
        json!({"message":"Organisation does not match the authorized organisation."}),
    );
    for url in [
        "/v1/catalog/organisations//packages/p",
        "/v1/catalog/packages",
        "/v1/catalog/packages/p/archive",
    ] {
        check(
            handle(request("GET", url, &V::Null), &tx, |_, _| panic!()),
            404,
            json!({"message":"Not found."}),
        );
    }
    let mut missing = data;
    missing["breakdown"][0]["childItemId"] = json!("unknown");
    let result = call(&tx, request("POST", CREATE, &missing));
    check(
        result,
        409,
        json!({
            "error": {"code": "PACKAGE_CHILD_UNAVAILABLE",
            "message": "One or more package child items are unavailable."}
        }),
    );
    tx.borrow_mut()
        .execute(
            r#"UPDATE "ProductItem" SET kind='PACKAGE' WHERE id=$1"#,
            &[&id(&child)],
        )
        .unwrap();
    let empty = call(&tx, request("GET", &leaf, &V::Null));
    assert_eq!(empty.status, 200);
    assert_eq!(empty.body["leadCount"], 1);
    assert_eq!(empty.body["totalAmount"], 0);
    assert_eq!(empty.body["items"], json!([]));
}

#[test]
fn package_counts_outside_the_integer_range_report_every_field_before_editing() {
    let db = migrated();
    let mut c = db.session(false);
    let tx = RefCell::new(serial(&mut c));
    let body = json!({
        "name":"Screening",
        "leadCount":9_007_199_254_740_992_i64,
        "durationMinutes":-9_007_199_254_740_992_i64,
        "breakdown":[{
            "childItemId":"exam",
            "pricingMode":"INHERITED_PRICE",
            "quantity":9_007_199_254_740_992_i64,
            "sortOrder":-9_007_199_254_740_992_i64
        }]
    });
    let large = "Too big: expected int to be <=9007199254740991";
    let small = "Too small: expected int to be >=-9007199254740991";
    check(
        call(&tx, request("POST", CREATE, &body)),
        400,
        json!({
            "message":"Invalid package payload.",
            "errors":{"formErrors":[],"fieldErrors":{
                "leadCount":[large],
                "durationMinutes":[small,"Too small: expected number to be >0"],
                "breakdown":[large,small,"Too small: expected number to be >=0"]
            }}
        }),
    );
    assert_eq!(
        tx.borrow_mut()
            .query_one(r#"SELECT count(*) FROM "ProductItem""#, &[])
            .unwrap()
            .get::<_, i64>(0),
        0
    );
}

#[test]
fn package_validation() {
    let db = migrated();
    let mut c = db.session(false);
    let tx = RefCell::new(serial(&mut c));
    let (_, data) = package_data(&tx);
    let product = call(&tx, request("POST", CREATE, &data)).body;
    let path = format!("/v1/catalog/organisations/a/packages/{}", id(&product));
    let post = |b: &V| call(&tx, request("POST", CREATE, b));
    check(
        post(&json!({})),
        400,
        json!({"message":"Invalid package payload.","errors":{"fieldErrors":{"name":["Name is required."]}}}),
    );
    check(
        post(&json!([])),
        400,
        json!({
            "message": "Invalid package payload.",
            "errors": {"fieldErrors": {},
            "formErrors": ["Invalid input: expected object, received array"]}
        }),
    );
    let bad = json!({
        "name": " ",
        "description": false,
        "isActive": null,
        "durationMinutes": 0,
        "leadCount": 1.5,
        "unitPrice": -1,
        "maxDiscountPercent": 101,
        "appointmentModes": [],
        "breakdown": [{},7]
    });
    let result = call(
        &tx,
        Request {
            if_match: Some("bad"),
            ..request("PATCH", &path, &bad)
        },
    );
    check(
        result,
        400,
        json!({"message":"Invalid package payload.","errors":{"formErrors":[],"fieldErrors":{
        "name": ["Too small: expected string to have >=1 characters"],
            "description": ["Invalid input: expected string, received boolean"],
            "isActive": ["Invalid input: expected boolean, received null"],
            "durationMinutes": ["Too small: expected number to be >0"],
            "leadCount": ["Invalid input: expected int, received number"],
            "unitPrice": ["Too small: expected number to be >=0"],
            "maxDiscountPercent": ["Too big: expected number to be <=100"],
            "appointmentModes": ["Too small: expected array to have >=1 items"],
            "breakdown": ["Invalid input: expected string, received undefined","Invalid input: expected number, received undefined",r#"Invalid option: expected one of "INCLUDED"|"INHERITED_PRICE"|"OVERRIDE_PRICE""#,"Invalid input: expected object, received number"]
        }}}),
    );
    for b in [
        json!({"appointmentModes":["REMOTE"]}),
        json!({"breakdown":{}}),
        json!({"currency":7,"quantity":2,"isBookable":"yes"}),
        json!({"unitPrice":null}),
        json!({"breakdown":[{"childItemId":"one","quantity":1,"pricingMode":"INCLUDED","sortOrder":-1}]}),
    ] {
        assert_eq!(post(&b).body["errors"]["formErrors"], json!([]));
    }
    check(
        call(
            &tx,
            Request {
                if_match: Some("bad"),
                ..request("PATCH", &path, &data)
            },
        ),
        400,
        json!({"message":"Invalid If-Match header."}),
    );
    check(
        call(&tx, request("PATCH", &path, &json!({}))),
        400,
        json!({"message":"name is required."}),
    );
    let absent =
        post(&json!({"name":"No rows","durationMinutes":null,"currency":null,"description":null}));
    assert_eq!(absent.body["error"]["code"], "VALIDATION_ERROR");
    check(
        call(
            &tx,
            request("POST", &CREATE.replace("/spec/", "/ /"), &data),
        ),
        400,
        json!({"message":"specialityId is required."}),
    );
    assert_eq!(
        call(&tx, request("GET", &path, &V::Null)).body["version"],
        1
    );
}

#[test]
fn package_type_errors_precede_minimum_length_errors() {
    let db = migrated();
    let mut c = db.session(false);
    let tx = RefCell::new(serial(&mut c));
    let body = json!({
        "name": [], "description": [], "code": [], "currency": [], "appointmentModes": "",
        "breakdown": [{"childItemId": [], "quantity": 1, "pricingMode": "INHERITED_PRICE"}]
    });
    let wrong_type = "Invalid input: expected string, received array";
    let empty_array = [wrong_type, "Too small: expected array to have >=1 items"];
    check(
        call(&tx, request("POST", CREATE, &body)),
        400,
        json!({
            "message": "Invalid package payload.",
            "errors": {"formErrors": [], "fieldErrors": {
                "name": empty_array,
                "description": [wrong_type],
                "code": empty_array,
                "currency": empty_array,
                "appointmentModes": [
                    "Invalid input: expected array, received string",
                    "Too small: expected string to have >=1 characters"
                ],
                "breakdown": empty_array
            }}
        }),
    );
}
