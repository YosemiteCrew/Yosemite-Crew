use serde_json::{Value, from_str, from_value, json};
use yc_shared::catalog::calculations::{BreakdownItem, package_totals};
use yc_shared::catalog::fhir::{
    CatalogProduct, SearchMode, bundle, catalog_input, healthcare_service,
};

fn reference() -> Value {
    from_str(include_str!("catalog.json")).unwrap()
}

fn minimal() -> CatalogProduct {
    from_value(json!({
        "id":"a", "name":"Exam", "isActive":true, "organisationId":"org",
        "kind":"CONSULTATION", "code":"", "legacyServiceId":"", "specialityId":""
    }))
    .unwrap()
}

#[test]
fn decimal_quantities_and_exponent_sort_order_survive_through_package_totals() {
    let payload: Value = from_str(r#"{
        "resourceType":"HealthcareService",
        "extension":[{"url":"https://yosemitecrew.com/fhir/StructureDefinition/catalog-package-item",
          "extension":[{"url":"quantity","valueInteger":2.0},{"url":"sortOrder","valueInteger":3e0},
            {"url":"overridePrice","valueDecimal":25}]}]
    }"#).unwrap();
    let package = catalog_input(&payload).unwrap();
    let item = &package["packageItems"][0];
    assert_eq!(item["quantity"], 2);
    assert_eq!(item["sortOrder"], 3);
    let line = BreakdownItem {
        quantity: item["quantity"].as_f64().unwrap(),
        unit_price: item["overridePrice"].as_f64().unwrap(),
        discount: 10.0,
    };
    let totals = package_totals(&[line], 20.0, None);
    assert_eq!((totals.gross_total, totals.total_cost), (50.0, 36.0));
    for field in [0, 1] {
        for invalid in ["2.5", "9007199254740992", "-9007199254740992", r#""2""#] {
            let mut bad = payload.clone();
            bad["extension"][0]["extension"][field]["valueInteger"] = from_str(invalid).unwrap();
            assert!(catalog_input(&bad).is_err());
        }
    }
}

#[test]
fn package_service_matches_the_existing_resource_including_extension_order() {
    let example = reference();
    let product = from_value(example["product"].clone()).unwrap();
    assert_eq!(healthcare_service(&product), example["service"]);
}

#[test]
fn package_request_keeps_zero_false_null_and_separate_item_discounts() {
    let example = reference();
    assert_eq!(
        catalog_input(&example["service"]).unwrap(),
        example["request"]
    );
}

#[test]
fn unrelated_resources_never_become_catalog_requests() {
    for invalid in [Value::Null, json!({"resourceType":"Patient"}), json!({})] {
        assert_eq!(
            catalog_input(&invalid),
            Err("Invalid payload. Expected FHIR HealthcareService resource.")
        );
    }
}

#[test]
fn sparse_service_defaults_do_not_create_empty_packages_prices_or_bookings() {
    let input = catalog_input(&json!({"resourceType":"HealthcareService"})).unwrap();
    assert_eq!(
        input,
        json!({
            "organisationId":"", "name":"", "description":null, "code":null,
            "kind":"CONSULTATION","specialityId":null,"legacyServiceId":null,
            "isActive":true, "price":null, "bookable":null, "package":null, "packageItems":null
        })
    );
    let service = healthcare_service(&minimal());
    assert_eq!(service["extension"].as_array().unwrap().len(), 1);
    for key in ["identifier", "specialty", "comment"] {
        assert!(service.get(key).is_none());
    }
    assert!(service["meta"].get("versionId").is_none());
}

#[test]
fn partial_extensions_use_first_values_and_fill_only_missing_fields() {
    let url = |suffix: &str| {
        format!("https://yosemitecrew.com/fhir/StructureDefinition/catalog-{suffix}")
    };
    let result = catalog_input(&json!({
        "resourceType":"HealthcareService", "providedBy":{"reference":"Organization/"},
        "extension":[
            {"url":url("duration-minutes"),"valueInteger":0},
            {"url":url("duration-minutes"),"valueInteger":20},
            {"url":url("support-count"),"valueInteger":0},
            {"url":url("package-item")},
            {"url":url("package-item"), "extension":[]}
        ]
    }))
    .unwrap();
    assert_eq!(result["organisationId"], "");
    assert_eq!(
        result["package"],
        json!({
            "leadCount":1, "supportCount":0, "additionalDiscountPercent":0, "grossAmount":0,
            "itemDiscountAmount":0, "additionalDiscountAmount":0, "breakdownItemCount":0
        })
    );
    assert_eq!(
        result["bookable"],
        json!({
            "id":"", "productItemId":"", "durationMinutes":0,
            "supportsOutpatient":true, "supportsInpatient":false
        })
    );
    assert_eq!(
        result["packageItems"][1],
        json!({
            "id":"package-item-2", "packageId":"", "childProductItemId":"",
            "quantity":1, "pricingMode":"INCLUDED", "overridePrice":null,
            "discountPercent":null, "sortOrder":1, "isOptional":false
        })
    );
}

#[test]
fn bundles_keep_search_modes_and_relative_or_prefixed_resource_urls() {
    let products = [
        minimal(),
        from_value(reference()["product"].clone()).unwrap(),
    ];
    let default = bundle(&products, None, SearchMode::default());
    assert_eq!(default["resourceType"], "Bundle");
    assert_eq!(default["type"], "searchset");
    assert_eq!(default["total"], 2);
    assert_eq!(default["entry"][0]["fullUrl"], "HealthcareService/a");
    assert_eq!(default["entry"][1]["search"]["mode"], "match");
    assert_eq!(default["entry"][1]["resource"], reference()["service"]);
    for (base, mode, name, url) in [
        ("", SearchMode::Include, "include", "HealthcareService/a"),
        ("/services/", SearchMode::Outcome, "outcome", "/services/a"),
        ("/services", SearchMode::Match, "match", "/services/a"),
    ] {
        let response = bundle(&products, Some(base), mode);
        assert_eq!(response["entry"][0]["fullUrl"], url);
        assert_eq!(response["entry"][0]["search"]["mode"], name);
    }
    assert_eq!(bundle(&[], None, SearchMode::Match)["entry"], json!([]));
}
