pub mod calculations;
pub mod fhir;

use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProductKind {
    Consultation,
    Procedure,
    Diagnostic,
    Medication,
    InventoryItem,
    LabTest,
    Package,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AppointmentKind {
    Outpatient,
    Inpatient,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PackageItemPricingMode {
    Included,
    InheritedPrice,
    OverridePrice,
}

// Omitted fields and explicit nulls carry different meanings on updates.
#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Field<T> {
    #[default]
    Omitted,
    Present(Option<T>),
}

impl<T> Field<T> {
    fn omitted(&self) -> bool {
        matches!(self, Self::Omitted)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Field<T> {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        Option::<T>::deserialize(input).map(Self::Present)
    }
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogPricePolicy {
    pub unit_price: f64,
    #[serde(default, skip_serializing_if = "Field::omitted")]
    pub currency: Field<String>,
    #[serde(default, skip_serializing_if = "Field::omitted")]
    pub default_discount_percent: Field<f64>,
    #[serde(default, skip_serializing_if = "Field::omitted")]
    pub max_discount_percent: Field<f64>,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedCatalogItem {
    pub product_item_id: String,
    pub name: String,
    pub kind: ProductKind,
    pub quantity: f64,
    pub unit_price: f64,
    #[serde(default, skip_serializing_if = "Field::omitted")]
    pub reference_unit_price: Field<f64>,
    #[serde(default, skip_serializing_if = "Field::omitted")]
    pub default_discount_percent: Field<f64>,
    #[serde(default, skip_serializing_if = "Field::omitted")]
    pub max_discount_percent: Field<f64>,
    pub is_package_component: bool,
    #[serde(default, skip_serializing_if = "Field::omitted")]
    pub package_product_item_id: Field<String>,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedCatalogSelection {
    pub product_item_id: String,
    pub product_kind: ProductKind,
    #[serde(default, skip_serializing_if = "Field::omitted")]
    pub legacy_service_id: Field<String>,
    pub is_bookable: bool,
    pub appointment_kinds: Vec<AppointmentKind>,
    pub billing_items: Vec<ResolvedCatalogItem>,
    pub included_items: Vec<ResolvedCatalogItem>,
}
