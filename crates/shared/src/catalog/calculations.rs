use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CatalogItemType {
    Consultation,
    Procedure,
    Inventory,
    Lab,
    Medication,
    Package,
}

#[derive(Default, Deserialize)]
#[serde(transparent)]
pub struct CodeCounters(BTreeMap<CatalogItemType, u64>);

impl CodeCounters {
    pub fn generate_code(&mut self, kind: CatalogItemType) -> Option<String> {
        let prefix = match kind {
            CatalogItemType::Consultation => "CS",
            CatalogItemType::Procedure => "PR",
            CatalogItemType::Inventory => "IN",
            CatalogItemType::Lab => "LB",
            CatalogItemType::Medication => "ME",
            CatalogItemType::Package => "PK",
        };
        let counter = self.0.entry(kind).or_default();
        *counter = counter.checked_add(1)?;
        Some(format!("{prefix}-{counter:04}"))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BreakdownItem {
    pub unit_price: f64,
    pub quantity: f64,
    pub discount: f64,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LineTotal {
    pub gross: f64,
    pub discount_amt: f64,
    pub net: f64,
}

impl BreakdownItem {
    pub fn total(&self) -> LineTotal {
        let gross = self.unit_price * self.quantity;
        let discount_amt = gross * self.discount / 100.0;
        LineTotal {
            gross,
            discount_amt,
            net: gross - discount_amt,
        }
    }
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageTotals {
    pub gross_total: f64,
    pub after_item_discounts: f64,
    pub additional_discount_amt: f64,
    pub total_cost: f64,
}

pub fn package_totals(
    items: &[BreakdownItem],
    additional_discount: f64,
    server_final_amount: Option<f64>,
) -> PackageTotals {
    let mut gross_total = 0.0;
    let mut after_item_discounts = 0.0;
    for line in items.iter().map(BreakdownItem::total) {
        gross_total += line.gross;
        after_item_discounts += line.net;
    }
    let additional_discount_amt = after_item_discounts * additional_discount / 100.0;
    let computed = after_item_discounts - additional_discount_amt;
    PackageTotals {
        gross_total,
        after_item_discounts,
        additional_discount_amt,
        total_cost: if items.is_empty() {
            server_final_amount.unwrap_or(computed)
        } else {
            computed
        },
    }
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceTotal {
    pub default_discount_amt: f64,
    pub total: f64,
}

pub fn service_total(gross: f64, default_discount: f64) -> ServiceTotal {
    let default_discount_amt = gross * default_discount / 100.0;
    ServiceTotal {
        default_discount_amt,
        total: gross - default_discount_amt,
    }
}
