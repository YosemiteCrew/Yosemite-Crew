use serde_json::{from_value, json, to_value};
use yc_shared::catalog::{
    CatalogPricePolicy, Field, PackageItemPricingMode, ProductKind, ResolvedCatalogSelection,
};
use yc_shared::{PaymentCollectionMethod, build_geo_point, resolve_payment_collection_method};

#[test]
fn location_uses_longitude_first_preserving_zero_and_fractional_coordinates() {
    for (lat, lon) in [(0.0, -72.5), (19.25, 0.0), (0.0, 0.0)] {
        let point = build_geo_point(Some(lat), Some(lon)).unwrap();
        assert_eq!(
            to_value(point).unwrap(),
            json!({"type":"Point","coordinates":[lon,lat]})
        );
    }
}

#[test]
fn incomplete_and_non_finite_locations_are_absent() {
    for invalid in [
        None,
        Some(f64::NAN),
        Some(f64::INFINITY),
        Some(f64::NEG_INFINITY),
    ] {
        assert!(build_geo_point(invalid, Some(1.0)).is_none());
        assert!(build_geo_point(Some(1.0), invalid).is_none());
    }
}

#[test]
fn collection_methods_keep_their_wire_names_after_normalisation() {
    for (name, expected) in [
        ("PAYMENT_INTENT", PaymentCollectionMethod::Intent),
        ("PAYMENT_LINK", PaymentCollectionMethod::Link),
        ("PAYMENT_AT_CLINIC", PaymentCollectionMethod::AtClinic),
    ] {
        let input = format!("\u{feff}{}\n", name.to_lowercase());
        assert_eq!(
            resolve_payment_collection_method(Some(&input)),
            Ok(Some(expected))
        );
        assert_eq!(to_value(expected).unwrap(), name);
    }
}

#[test]
fn blank_and_unrecognised_methods_remain_distinct_from_missing_input() {
    for input in [None, Some("")] {
        assert_eq!(resolve_payment_collection_method(input), Ok(None));
    }
    for value in [" ", "link", "\u{85}PAYMENT_LINK", "PAYMENT_LINKS"] {
        assert_eq!(
            resolve_payment_collection_method(Some(value)),
            Err("Invalid payment collection method.")
        );
    }
}

#[test]
fn pricing_keeps_explicit_nulls_and_omissions_distinct() {
    let input = json!({"unitPrice": 15.75,"currency": null,"maxDiscountPercent": 0.0});
    let policy: CatalogPricePolicy = from_value(input.clone()).unwrap();
    assert_eq!(policy.default_discount_percent, Field::Omitted);
    assert_eq!(policy.currency, Field::Present(None));
    assert_eq!(policy.max_discount_percent, Field::Present(Some(0.0)));
    assert_eq!(to_value(policy).unwrap(), input);
    assert!(from_value::<CatalogPricePolicy>(json!({"unitPrice":null})).is_err());
}

#[test]
fn package_contents_preserve_billing_and_included_items_separately() {
    let input = json!({
        "productItemId":"kit", "productKind":"PACKAGE", "legacyServiceId":null,
        "isBookable":true, "appointmentKinds":["OUTPATIENT","INPATIENT"],
        "billingItems":[{"productItemId":"kit","kind":"PACKAGE","name":"Kit","quantity":1.0,
                         "unitPrice":26.5,"isPackageComponent":false}],
        "includedItems":[{"productItemId":"sample","kind":"LAB_TEST","name":"Sample",
                         "quantity":1.0,"unitPrice":0.0,"referenceUnitPrice":12.5,
                         "isPackageComponent":true,"packageProductItemId":"kit",
                         "defaultDiscountPercent":null,"maxDiscountPercent":15.0}]
    });
    let selection: ResolvedCatalogSelection = from_value(input.clone()).unwrap();
    assert_eq!(selection.included_items[0].kind, ProductKind::LabTest);
    assert_eq!(selection.billing_items[0].kind, ProductKind::Package);
    assert_eq!(to_value(selection).unwrap(), input);
}

#[test]
fn only_known_product_and_pricing_values_are_accepted() {
    let kinds = json!([
        "CONSULTATION",
        "PROCEDURE",
        "DIAGNOSTIC",
        "MEDICATION",
        "INVENTORY_ITEM",
        "LAB_TEST",
        "PACKAGE"
    ]);
    let modes = json!(["INCLUDED", "INHERITED_PRICE", "OVERRIDE_PRICE"]);
    let products: Vec<ProductKind> = from_value(kinds.clone()).unwrap();
    let pricing: Vec<PackageItemPricingMode> = from_value(modes.clone()).unwrap();
    assert_eq!(to_value(products).unwrap(), kinds);
    assert_eq!(to_value(pricing).unwrap(), modes);
    assert!(from_value::<ProductKind>(json!("TEST")).is_err());
    assert!(from_value::<PackageItemPricingMode>(json!("FIXED")).is_err());
}
