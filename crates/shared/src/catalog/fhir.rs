//! Catalog projections for R4 HealthcareService resources.
mod input;
pub mod operations;
pub use input::catalog_input;

use super::{PackageItemPricingMode, ProductKind};
use serde::Deserialize;
use serde_json::{Number, Value, json};

const PREFIX: &str = "https://yosemitecrew.com/fhir/StructureDefinition/catalog-";
const CODE_SYSTEM: &str = "https://yosemitecrew.com/fhir/NamingSystem/catalog-code";
const SPECIALITIES: &str = "https://yosemite.health/fhir/CodeSystem/specialities";
const ITEM_DISCOUNT: &str =
    "https://yosemitecrew.com/fhir/StructureDefinition/catalog-package-item-discount-percent";

// JSON clients also send whole numbers in decimal and exponent notation.
fn integer(value: &Value) -> Result<Option<i64>, &'static str> {
    const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
    if value.is_null() {
        return Ok(None);
    }
    let number = value
        .as_f64()
        .filter(|n| n.fract() == 0.0 && n.abs() <= MAX_SAFE_INTEGER)
        .ok_or("Expected a safe integer in valueInteger.")?;
    Ok(Some(number as i64))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogProduct {
    pub id: String,
    pub version: Option<u64>,
    pub organisation_id: String,
    pub name: String,
    pub description: Option<String>,
    pub code: Option<String>,
    pub kind: ProductKind,
    pub speciality_id: Option<String>,
    pub legacy_service_id: Option<String>,
    pub is_active: bool,
    pub default_price: Option<Price>,
    pub bookable: Option<Bookable>,
    pub package: Option<Package>,
    pub package_items: Option<Vec<PackageItem>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Price {
    pub unit_price: Number,
    pub default_discount_percent: Option<Number>,
    pub max_discount_percent: Option<Number>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bookable {
    pub duration_minutes: i64,
    pub supports_outpatient: bool,
    pub supports_inpatient: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Package {
    pub lead_count: i64,
    pub support_count: i64,
    pub additional_discount_percent: Number,
    pub gross_amount: Number,
    pub item_discount_amount: Number,
    pub additional_discount_amount: Number,
    pub breakdown_item_count: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageItem {
    pub child_product_item_id: String,
    pub child_product_code: Option<String>,
    pub child_product_name: Option<String>,
    pub child_product_kind: Option<ProductKind>,
    pub quantity: i64,
    pub pricing_mode: PackageItemPricingMode,
    pub override_price: Option<Number>,
    pub discount_percent: Option<Number>,
    pub currency: Option<String>,
    pub gross_amount: Option<Number>,
    pub discount_amount: Option<Number>,
    pub final_amount: Option<Number>,
    pub sort_order: i64,
    pub is_optional: bool,
}

fn extension(name: &str, field: &str, value: impl serde::Serialize) -> Value {
    json!({"url": format!("{PREFIX}{name}"), (field): value})
}

fn item_extension(item: &PackageItem) -> Value {
    let fields = [
        (
            "childProductItemId",
            "valueString",
            json!(item.child_product_item_id),
        ),
        (
            "childProductCode",
            "valueString",
            json!(item.child_product_code),
        ),
        (
            "childProductName",
            "valueString",
            json!(item.child_product_name),
        ),
        (
            "childProductKind",
            "valueString",
            json!(item.child_product_kind),
        ),
        ("quantity", "valueInteger", json!(item.quantity)),
        ("pricingMode", "valueString", json!(item.pricing_mode)),
        ("overridePrice", "valueDecimal", json!(item.override_price)),
        (ITEM_DISCOUNT, "valueDecimal", json!(item.discount_percent)),
        ("currency", "valueString", json!(item.currency)),
        ("grossAmount", "valueDecimal", json!(item.gross_amount)),
        (
            "discountAmount",
            "valueDecimal",
            json!(item.discount_amount),
        ),
        ("finalAmount", "valueDecimal", json!(item.final_amount)),
        ("sortOrder", "valueInteger", json!(item.sort_order)),
        ("isOptional", "valueBoolean", json!(item.is_optional)),
    ];
    let nested: Vec<_> = fields
        .into_iter()
        .filter(|(_, _, v)| !v.is_null())
        .map(|(url, key, v)| json!({"url":url, (key):v}))
        .collect();
    extension("package-item", "extension", nested)
}

fn extensions(product: &CatalogProduct) -> Vec<Value> {
    let mut result = vec![extension("product-kind", "valueString", product.kind)];
    for (name, value) in [
        ("code", &product.code),
        ("legacy-service-id", &product.legacy_service_id),
    ] {
        if let Some(text) = value.as_deref().filter(|s| !s.is_empty()) {
            result.push(extension(name, "valueString", text));
        }
    }
    if let Some(price) = &product.default_price {
        result.push(extension("unit-price", "valueDecimal", &price.unit_price));
        for (name, amount) in [
            ("default-discount-percent", &price.default_discount_percent),
            ("max-discount-percent", &price.max_discount_percent),
        ] {
            if let Some(value) = amount {
                result.push(extension(name, "valueDecimal", value));
            }
        }
    }
    if let Some(p) = &product.package {
        result.extend([
            extension("lead-count", "valueInteger", p.lead_count),
            extension("support-count", "valueInteger", p.support_count),
            extension(
                "additional-discount-percent",
                "valueDecimal",
                &p.additional_discount_percent,
            ),
            extension("package-gross-amount", "valueDecimal", &p.gross_amount),
            extension(
                "package-item-discount-amount",
                "valueDecimal",
                &p.item_discount_amount,
            ),
            extension(
                "package-additional-discount-amount",
                "valueDecimal",
                &p.additional_discount_amount,
            ),
            extension(
                "package-breakdown-item-count",
                "valueInteger",
                p.breakdown_item_count,
            ),
        ]);
    }
    if let Some(b) = &product.bookable {
        result.extend([
            extension("duration-minutes", "valueInteger", b.duration_minutes),
            extension("supports-outpatient", "valueBoolean", b.supports_outpatient),
            extension("supports-inpatient", "valueBoolean", b.supports_inpatient),
        ]);
    }
    result.extend(product.package_items.iter().flatten().map(item_extension));
    result
}

pub fn healthcare_service(product: &CatalogProduct) -> Value {
    let mut service = json!({
        "resourceType":"HealthcareService", "id":product.id, "active":product.is_active,
        "meta":{"profile":[format!("{PREFIX}healthcare-service")]},
        "providedBy":{"reference":format!("Organization/{}",product.organisation_id)},
        "name":product.name, "extension":extensions(product),
    });
    if let Some(version) = product.version {
        service["meta"]["versionId"] = json!(version.to_string());
    }
    if let Some(code) = product.code.as_deref().filter(|s| !s.is_empty()) {
        service["identifier"] = json!([{"system":CODE_SYSTEM, "value":code}]);
    }
    if let Some(description) = &product.description {
        service["comment"] = json!(description);
    }
    if let Some(speciality) = product.speciality_id.as_deref().filter(|s| !s.is_empty()) {
        service["specialty"] = json!([{"coding":[{"system":SPECIALITIES,"code":speciality}]}]);
    }
    service
}

#[derive(Clone, Copy, Default, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchMode {
    #[default]
    Match,
    Include,
    Outcome,
}

pub fn bundle(products: &[CatalogProduct], base_url: Option<&str>, mode: SearchMode) -> Value {
    let base = base_url
        .filter(|s| !s.is_empty())
        .unwrap_or("HealthcareService");
    let base = base.strip_suffix('/').unwrap_or(base);
    let entries: Vec<_> = products
        .iter()
        .map(|product| {
            json!({
                "fullUrl":format!("{base}/{}",product.id),
                "search":{"mode":mode}, "resource":healthcare_service(product)
            })
        })
        .collect();
    json!({"resourceType":"Bundle","type":"searchset","total":entries.len(),"entry":entries})
}
