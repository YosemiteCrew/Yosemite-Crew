use crate::catalog::{AppointmentKind, PackageItemPricingMode, ProductKind};
use serde::{Deserialize, Serialize};
use serde_json::{Number, Value, json};

#[derive(Default)]
struct Parts(Vec<Value>);

impl Parts {
    fn push(&mut self, name: &str, field: &str, value: impl Serialize) {
        self.0.push(json!({"name":name,(field):value}));
    }

    fn text(&mut self, name: &str, value: &Option<String>) {
        if let Some(text) = value.as_deref().filter(|s| !s.is_empty()) {
            self.push(name, "valueString", text);
        }
    }

    fn number<T: Serialize>(&mut self, name: &str, field: &str, value: &Option<T>) {
        if let Some(number) = value {
            self.push(name, field, number);
        }
    }

    fn items(&mut self, name: &str, rows: impl Iterator<Item = Parts>) {
        let items: Vec<_> = rows
            .map(|row| json!({"name":"item","part":row.0}))
            .collect();
        self.push(name, "part", items);
    }

    fn resource(self) -> Value {
        json!({"resourceType":"Parameters","parameter":self.0})
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Line {
    product_item_id: String,
    code: Option<String>,
    name: String,
    kind: ProductKind,
    quantity: Number,
    currency: Option<String>,
    unit_price: Number,
    gross_amount: Number,
    discount_percent: Number,
    discount_amount: Number,
    final_amount: Number,
    reference_unit_price: Option<Number>,
    package_product_item_id: Option<String>,
}

impl Line {
    fn parts(&self, billed: bool) -> Parts {
        let mut p = Parts::default();
        p.push("productItemId", "valueString", &self.product_item_id);
        p.text("code", &self.code);
        p.push("name", "valueString", &self.name);
        p.push("kind", "valueString", self.kind);
        p.push("quantity", "valueInteger", &self.quantity);
        p.text("currency", &self.currency);
        p.push("unitPrice", "valueDecimal", &self.unit_price);
        p.push("grossAmount", "valueDecimal", &self.gross_amount);
        p.push("discountPercent", "valueDecimal", &self.discount_percent);
        p.push("discountAmount", "valueDecimal", &self.discount_amount);
        p.push("finalAmount", "valueDecimal", &self.final_amount);
        p.number(
            "referenceUnitPrice",
            "valueDecimal",
            &self.reference_unit_price,
        );
        if billed {
            p.text("packageProductItemId", &self.package_product_item_id);
        }
        p
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    product_item_id: String,
    name: String,
    product_kind: ProductKind,
    code: Option<String>,
    currency: Option<String>,
    is_bookable: bool,
    lead_count: Option<i64>,
    support_count: Option<i64>,
    additional_discount_percent: Option<Number>,
    gross_amount: Number,
    item_discount_amount: Number,
    additional_discount_amount: Number,
    final_amount: Number,
    breakdown_item_count: Option<i64>,
    template_kinds: Vec<String>,
    appointment_kinds: Vec<AppointmentKind>,
    billing_items: Vec<Line>,
    included_items: Vec<Line>,
}

impl Selection {
    pub fn parameters(&self) -> Value {
        let mut p = Parts::default();
        p.push("productItemId", "valueString", &self.product_item_id);
        p.push("name", "valueString", &self.name);
        p.push("productKind", "valueString", self.product_kind);
        p.text("code", &self.code);
        p.text("currency", &self.currency);
        p.push("isBookable", "valueBoolean", self.is_bookable);
        p.number("leadCount", "valueInteger", &self.lead_count);
        p.number("supportCount", "valueInteger", &self.support_count);
        p.number(
            "additionalDiscountPercent",
            "valueDecimal",
            &self.additional_discount_percent,
        );
        p.push("grossAmount", "valueDecimal", &self.gross_amount);
        p.push(
            "itemDiscountAmount",
            "valueDecimal",
            &self.item_discount_amount,
        );
        p.push(
            "additionalDiscountAmount",
            "valueDecimal",
            &self.additional_discount_amount,
        );
        p.push("finalAmount", "valueDecimal", &self.final_amount);
        p.number(
            "breakdownItemCount",
            "valueInteger",
            &self.breakdown_item_count,
        );
        for kind in &self.template_kinds {
            p.push("templateKind", "valueString", kind);
        }
        for kind in &self.appointment_kinds {
            p.push("appointmentKind", "valueString", kind);
        }
        p.items(
            "billingItems",
            self.billing_items.iter().map(|item| item.parts(true)),
        );
        p.items(
            "includedItems",
            self.included_items.iter().map(|item| item.parts(false)),
        );
        p.resource()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Component {
    id: String,
    #[serde(rename = "type")]
    kind: ProductKind,
    child_item_id: String,
    child_item_kind: ProductKind,
    child_item_code: Option<String>,
    name: String,
    child_item_name: String,
    quantity: Number,
    currency: Option<String>,
    unit_price: Number,
    gross_amount: Number,
    discount_percent: Option<Number>,
    discount_amount: Number,
    final_amount: Number,
    pricing_mode: PackageItemPricingMode,
    override_price: Option<Number>,
    is_optional: bool,
    sort_order: i64,
}

impl Component {
    fn parts(&self) -> Parts {
        let mut p = Parts::default();
        p.push("id", "valueString", &self.id);
        p.push("kind", "valueString", self.kind);
        p.push("childItemId", "valueString", &self.child_item_id);
        p.push("childItemKind", "valueString", self.child_item_kind);
        p.text("childItemCode", &self.child_item_code);
        p.push("name", "valueString", &self.name);
        p.push("childItemName", "valueString", &self.child_item_name);
        p.push("quantity", "valueInteger", &self.quantity);
        p.text("currency", &self.currency);
        p.push("unitPrice", "valueDecimal", &self.unit_price);
        p.push("grossAmount", "valueDecimal", &self.gross_amount);
        p.number("discountPercent", "valueDecimal", &self.discount_percent);
        p.push("discountAmount", "valueDecimal", &self.discount_amount);
        p.push("finalAmount", "valueDecimal", &self.final_amount);
        p.push("pricingMode", "valueString", self.pricing_mode);
        p.number("overridePrice", "valueDecimal", &self.override_price);
        p.push("isOptional", "valueBoolean", self.is_optional);
        p.push("sortOrder", "valueInteger", self.sort_order);
        p
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchItem {
    id: String,
    organisation_id: String,
    speciality_id: Option<String>,
    code: Option<String>,
    name: String,
    description: Option<String>,
    kind: ProductKind,
    source: String,
    status: String,
    is_bookable: bool,
    duration_minutes: Option<i64>,
    unit_price: Number,
    currency: Option<String>,
    default_discount_percent: Number,
    max_discount_percent: Number,
    total_amount: Number,
    can_be_added_to_package: bool,
    block_reason: Option<String>,
    nested_breakdown: Option<Vec<Component>>,
}

impl SearchItem {
    fn parts(&self) -> Parts {
        let mut p = Parts::default();
        p.push("id", "valueString", &self.id);
        p.push(
            "organization",
            "valueString",
            format!("Organization/{}", self.organisation_id),
        );
        p.text("specialty", &self.speciality_id);
        p.text("code", &self.code);
        p.push("name", "valueString", &self.name);
        p.text("description", &self.description);
        p.push("kind", "valueString", self.kind);
        p.push("source", "valueString", &self.source);
        p.push("status", "valueString", &self.status);
        p.push("isBookable", "valueBoolean", self.is_bookable);
        p.number("durationMinutes", "valueInteger", &self.duration_minutes);
        p.push("unitPrice", "valueDecimal", &self.unit_price);
        p.text("currency", &self.currency);
        p.push(
            "defaultDiscountPercent",
            "valueDecimal",
            &self.default_discount_percent,
        );
        p.push(
            "maxDiscountPercent",
            "valueDecimal",
            &self.max_discount_percent,
        );
        p.push("totalAmount", "valueDecimal", &self.total_amount);
        p.push(
            "canBeAddedToPackage",
            "valueBoolean",
            self.can_be_added_to_package,
        );
        p.text("blockReason", &self.block_reason);
        if let Some(rows) = &self.nested_breakdown {
            p.items("nestedBreakdown", rows.iter().map(Component::parts));
        }
        p
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    query: Option<String>,
    page: i64,
    page_size: i64,
    total: i64,
    items: Vec<SearchItem>,
}

impl SearchResult {
    pub fn parameters(&self) -> Value {
        let mut p = Parts::default();
        match &self.query {
            Some(query) => p.push("query", "valueString", query),
            None => p.0.push(json!({"name":"query"})),
        }
        p.push("page", "valueInteger", self.page);
        p.push("pageSize", "valueInteger", self.page_size);
        p.push("total", "valueInteger", self.total);
        p.items("items", self.items.iter().map(SearchItem::parts));
        p.resource()
    }
}
