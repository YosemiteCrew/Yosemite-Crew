use serde_json::{Value, from_str, from_value, json, to_value};
use yc_shared::catalog::fhir::operations::{
    SearchResult, Selection, resolve_request, search_request,
};

fn reference() -> Value {
    from_str(include_str!("operations.json")).unwrap()
}

#[test]
fn pagination_accepts_integral_wire_numbers_and_rejects_lossy_inputs() {
    let mut payload: Value = from_str(
        r#"{"resourceType":"Parameters","parameter":[
        {"name":"organization","valueString":"Organization/example"},
        {"name":"page","valueInteger":2.0},{"name":"pageSize","valueInteger":5e1}
    ]}"#,
    )
    .unwrap();
    let request = search_request(&payload).unwrap();
    assert_eq!((request.page, request.page_size), (Some(2), Some(50)));
    payload["parameter"][1]["valueInteger"] = from_str("9007199254740991.0").unwrap();
    payload["parameter"][2]["valueInteger"] = from_str("-9007199254740991").unwrap();
    let request = search_request(&payload).unwrap();
    assert_eq!(request.page, Some(9_007_199_254_740_991));
    assert_eq!(request.page_size, Some(-9_007_199_254_740_991));
    for index in [1, 2] {
        for raw in ["1.25", "9007199254740992", "-9007199254740992", "false"] {
            let mut invalid = payload.clone();
            invalid["parameter"][index]["valueInteger"] = from_str(raw).unwrap();
            assert!(search_request(&invalid).is_err());
        }
    }
}

#[test]
fn requests_reject_wrong_resources_and_missing_required_fields() {
    let bad = "Invalid payload. Expected FHIR Parameters resource.";
    assert_eq!(resolve_request(&Value::Null), Err(bad));
    assert_eq!(
        search_request(&json!({"resourceType":"Bundle"})).unwrap_err(),
        bad
    );
    let params = json!({"resourceType":"Parameters","parameter":[
        {"name":"organization","valueString":"Organization/  "},
        {"name":"productItemId","valueString":" \u{feff}"}
    ]});
    assert_eq!(
        resolve_request(&params),
        Err("Parameters.productItemId is required.")
    );
    assert_eq!(
        search_request(&params).unwrap_err(),
        "Parameters.organization is required."
    );
}

#[test]
fn selection_trims_the_first_product_and_allows_omitted_organisation() {
    let mut resource = json!({"resourceType":"Parameters","parameter":[
        {"name":"productItemId","valueString":"  item "},
        {"name":"productItemId","valueString":"other"}
    ]});
    assert_eq!(
        to_value(resolve_request(&resource).unwrap()).unwrap(),
        json!({"productItemId":"item"})
    );
    resource["parameter"][1] =
        json!({"name":"organization","valueString":"Organization/practice "});
    assert_eq!(
        resolve_request(&resource).unwrap().organisation_id,
        Some("practice")
    );
}

#[test]
fn search_preserves_kinds_paging_and_preferred_specialty_spelling() {
    let params = json!({"resourceType":"Parameters","parameter":[
        {"name":"organization","valueString":"practice"},
        {"name":"q","valueString":"  sample "},
        {"name":"speciality","valueString":"secondary"},
        {"name":"specialty","valueString":" primary "},
        {"name":"kinds","valueString":" LAB,,PACKAGE, LAB ,INVENTORY "},
        {"name":"includeArchived","valueBoolean":true},
        {"name":"excludePackageId","valueString":" set1 "},
        {"name":"includeNestedBreakdown","valueBoolean":true},
        {"name":"page","valueInteger":2},{"name":"pageSize","valueInteger":15}
    ]});
    assert_eq!(
        to_value(search_request(&params).unwrap()).unwrap(),
        json!({
            "organisationId":"practice","q":"sample","specialityId":"primary",
            "kinds":["LAB","PACKAGE","LAB","INVENTORY"],"includeArchived":true,
            "excludePackageId":"set1","includeNestedBreakdown":true,"page":2,"pageSize":15
        })
    );
}

#[test]
fn empty_filters_fall_back_and_invalid_search_kinds_return_the_original_error() {
    let mut params = json!({"resourceType":"Parameters","parameter":[
        {"name":"organization","valueString":"Organization/sample"},
        {"name":"specialty","valueString":" "},
        {"name":"speciality","valueString":" secondary "},
        {"name":"kinds","valueString":" , "}
    ]});
    assert_eq!(
        to_value(search_request(&params).unwrap()).unwrap(),
        json!({
            "organisationId":"sample","specialityId":"secondary","includeArchived":false,
            "includeNestedBreakdown":false
        })
    );
    params["parameter"][3]["valueString"] = json!("LAB, LAB_TEST, example");
    assert_eq!(
        search_request(&params).unwrap_err(),
        "Unsupported catalog search kind: LAB_TEST"
    );
}

#[test]
fn resolved_items_distinguish_charges_from_inclusions_and_keep_repeated_parameters() {
    let reference = reference();
    let result: Selection = from_value(reference["selection"].clone()).unwrap();
    assert_eq!(result.parameters(), reference["resolved"]);
}

#[test]
fn component_search_preserves_nested_prices_boolean_flags_and_sort_order() {
    let reference = reference();
    let result: SearchResult = from_value(reference["results"].clone()).unwrap();
    assert_eq!(result.parameters(), reference["search"]);
}

#[test]
fn empty_search_still_has_query_and_items_parameters() {
    let result: SearchResult =
        from_value(json!({"query":null,"page":1,"pageSize":10,"total":0,"items":[]})).unwrap();
    assert_eq!(
        result.parameters(),
        json!({"resourceType":"Parameters","parameter":[
            {"name":"query"},{"name":"page","valueInteger":1},{"name":"pageSize","valueInteger":10},
            {"name":"total","valueInteger":0},{"name":"items","part":[]}
        ]})
    );
}
