use serde_json::{from_value, json, to_value};
use yc_shared::catalog::calculations::{
    BreakdownItem, CatalogItemType, CodeCounters, package_totals, service_total,
};

#[test]
fn independent_codes_resume_at_the_next_number_without_truncating_it() {
    let mut counters: CodeCounters = from_value(json!({"LAB": 9999})).unwrap();
    for (kind, expected) in [
        (CatalogItemType::Consultation, "CS-0001"),
        (CatalogItemType::Procedure, "PR-0001"),
        (CatalogItemType::Inventory, "IN-0001"),
        (CatalogItemType::Lab, "LB-10000"),
        (CatalogItemType::Medication, "ME-0001"),
        (CatalogItemType::Package, "PK-0001"),
        (CatalogItemType::Consultation, "CS-0002"),
    ] {
        assert_eq!(counters.generate_code(kind).as_deref(), Some(expected));
    }
    let mut exhausted: CodeCounters = from_value(json!({"PACKAGE": u64::MAX})).unwrap();
    assert_eq!(exhausted.generate_code(CatalogItemType::Package), None);
}

#[test]
fn additional_discount_applies_after_line_discounts_without_intermediate_rounding() {
    let items: Vec<BreakdownItem> = from_value(json!([
        {"unitPrice": 12.5, "quantity": 3, "discount": 5},
        {"unitPrice": 8, "quantity": 2, "discount": 0}
    ]))
    .unwrap();
    assert_eq!(
        to_value(items[0].total()).unwrap(),
        json!({"gross": 37.5, "discountAmt": 1.875, "net": 35.625})
    );
    assert_eq!(
        to_value(package_totals(&items, 10.0, Some(99.0))).unwrap(),
        json!({"grossTotal": 53.5, "afterItemDiscounts": 51.625,
               "additionalDiscountAmt": 5.1625, "totalCost": 46.4625})
    );
}

#[test]
fn server_amount_only_applies_when_the_breakdown_is_empty() {
    let included = BreakdownItem {
        unit_price: 70.0,
        quantity: 1.0,
        discount: 100.0,
    };
    assert_eq!(
        package_totals(&[included], 0.0, Some(250.0)).total_cost,
        0.0
    );
    assert_eq!(package_totals(&[], 5.0, Some(130.15)).total_cost, 130.15);
    assert_eq!(package_totals(&[], 5.0, None).total_cost, 0.0);
}

#[test]
fn service_discount_and_total_have_distinct_wire_fields() {
    assert_eq!(
        to_value(service_total(1000.0, 10.0)).unwrap(),
        json!({"defaultDiscountAmt": 100.0, "total": 900.0})
    );
    assert_eq!(service_total(12.5, 0.0).total, 12.5);
}
