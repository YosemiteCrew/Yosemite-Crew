use serde_json::{Value, from_value, json, to_value};
use yc_backend::catalog::{Catalog, Component, Inventory, Product};

fn package(id: &str, members: &[Option<&str>]) -> Product {
    from_value(json!({
        "id":id,"organisationId":"org-a","kind":"PACKAGE","isActive":true,"prices":[],
        "package":{"items":members.iter().map(|id|json!({"childProductItemId":id})).collect::<Vec<_>>()}
    })).unwrap()
}

fn service(id: &str, org: &str, active: bool, prices: Value) -> Product {
    from_value(json!({
        "id":id,"organisationId":org,"kind":"CONSULTATION","isActive":active,"prices":prices
    }))
    .unwrap()
}

fn item(id: &str, discount: Option<f64>) -> Component {
    from_value(json!({"childProductItemId":id,"discountPercent":discount})).unwrap()
}

#[test]
fn missing_and_inactive_components_have_different_conflict_details() {
    let products = [
        service("other", "org-b", true, json!([])),
        service("archived", "org-a", false, json!([])),
    ];
    let inventory: Vec<Inventory> = from_value(json!([
        {"id":"stock","organisationId":"org-a","status":"ACTIVE"},
        {"id":"foreign","organisationId":"org-b","status":"ACTIVE"},
        {"id":"old","organisationId":"org-a","status":"DELETED"}
    ]))
    .unwrap();
    let catalog = Catalog::new("org-a", &products, &inventory);
    let empty = catalog.validate_composition(None, &[]).unwrap_err();
    assert_eq!(empty.status(), 400);
    assert_eq!(empty.code, "VALIDATION_ERROR");
    for id in ["other", "missing", "foreign"] {
        let fault = catalog
            .validate_composition(None, &[item("archived", None), item(id, None)])
            .unwrap_err();
        assert_eq!(fault.status(), 409);
        assert_eq!(
            to_value(fault).unwrap(),
            json!({
                "code":"PACKAGE_CHILD_UNAVAILABLE","message":"One or more package child items are unavailable."
            })
        );
    }
    for id in ["old", "archived"] {
        let fault = catalog
            .validate_composition(None, &[item(id, None)])
            .unwrap_err();
        assert_eq!(
            to_value(fault).unwrap()["details"],
            json!({"childProductItemId":id})
        );
    }
    catalog
        .validate_composition(None, &[item("stock", Some(100.0))])
        .unwrap();
}

#[test]
fn component_ids_and_discounts_follow_the_request_constraints() {
    for value in [
        json!({"childProductItemId":" \u{feff}"}),
        json!({"childProductItemId":"bad$id"}),
        json!({"childProductItemId":"a","discountPercent":-1}),
        json!({"childProductItemId":"a","discountPercent":101}),
    ] {
        assert!(from_value::<Component>(value).is_err());
    }
    let products = [package("parent", &[])];
    let catalog = Catalog::new("org-a", &products, &[]);
    let fault = catalog
        .validate_composition(Some("parent"), &[item("\u{feff}parent ", Some(0.0))])
        .unwrap_err();
    assert_eq!(fault.message, "Package cannot include itself.");
}

#[test]
fn default_price_then_first_price_determine_the_child_discount_limit() {
    let products = [
        service(
            "a",
            "org-a",
            true,
            json!([
                {"isDefault":false,"maxDiscountPercent":80},
                {"isDefault":true,"maxDiscountPercent":4.5}
            ]),
        ),
        service(
            "b",
            "org-a",
            true,
            json!([{"isDefault":false,"maxDiscountPercent":2}]),
        ),
        service("c", "org-a", true, json!([])),
    ];
    let catalog = Catalog::new("org-a", &products, &[]);
    for (id, limit) in [("a", 4.5), ("b", 2.0), ("c", 0.0)] {
        catalog
            .validate_composition(None, &[item(id, Some(limit))])
            .unwrap();
        let error = catalog
            .validate_composition(None, &[item(id, Some(limit + 0.01))])
            .unwrap_err();
        assert_eq!(error.code, "PACKAGE_ITEM_DISCOUNT_TOO_HIGH");
        assert_eq!(
            to_value(error).unwrap()["details"],
            json!({"childProductItemId":id,"maxDiscountPercent":limit})
        );
    }
}

#[test]
fn search_explains_direct_and_indirect_package_cycles() {
    let products = [
        package("root", &[]),
        package("leaf", &[Some("root")]),
        package("branch", &[Some("leaf"), None, Some("")]),
        package("unrelated", &[Some("unrelated")]),
        service("plain", "org-a", true, json!([])),
    ];
    let catalog = Catalog::new("org-a", &products, &[]);
    assert_eq!(
        catalog.block_reason("root", Some("root")),
        Some("Current package cannot include itself.")
    );
    assert_eq!(
        catalog.block_reason("branch", Some("root")),
        Some("Adding this package would create a cycle.")
    );
    assert_eq!(catalog.block_reason("unrelated", Some("root")), None);
    assert_eq!(catalog.block_reason("plain", Some("plain")), None);
    assert_eq!(catalog.block_reason("branch", None), None);
    let error = catalog
        .validate_composition(Some("root"), &[item("branch", None)])
        .unwrap_err();
    assert_eq!(error.message, "Package composition would create a cycle.");
}

#[test]
fn proposed_package_counts_the_new_root_and_all_affected_ancestors() {
    let products = [
        package("top", &[Some("middle")]),
        package("middle", &[Some("bottom")]),
        package("bottom", &[Some("service")]),
        package("other", &[Some("service")]),
        service("service", "org-a", true, json!([])),
    ];
    let catalog = Catalog::new("org-a", &products, &[]);
    for (current, child) in [
        (None, "middle"),
        (Some("middle"), "other"),
        (Some("bottom"), "service"),
    ] {
        catalog
            .validate_composition(current, &[item(child, None)])
            .unwrap();
    }
    for (current, child) in [(None, "top"), (Some("bottom"), "other")] {
        let error = catalog
            .validate_composition(current, &[item(child, None)])
            .unwrap_err();
        assert_eq!(error.status(), 409);
        assert_eq!(error.code, "PACKAGE_HAS_CYCLE");
        assert_eq!(error.message, "Package nesting depth cannot exceed 3.");
        assert_eq!(to_value(error).unwrap()["details"], json!({"maxDepth":3}));
    }
}

#[test]
fn proposed_links_count_package_levels_without_changing_the_original_graph() {
    let products = [
        package("root", &[Some("a")]),
        package("a", &[Some("b"), Some("c")]),
        package("b", &[Some("c")]),
        package("c", &[Some("plain")]),
        service("plain", "org-a", true, json!([])),
    ];
    let catalog = Catalog::new("org-a", &products, &[]);
    let root = Some("root");
    catalog
        .validate_composition(root, &[item("b", None), item("c", None)])
        .unwrap();
    let fault = catalog
        .validate_composition(root, &[item("a", None)])
        .unwrap_err();
    assert_eq!(fault.code, "PACKAGE_HAS_CYCLE");
    assert_eq!(to_value(fault).unwrap()["details"], json!({"maxDepth":3}));
    assert!(catalog.block_reason("root", Some("a")).is_some());
}
