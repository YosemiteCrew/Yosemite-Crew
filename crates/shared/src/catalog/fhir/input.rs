use super::{ITEM_DISCOUNT, PREFIX, integer};
use serde_json::{Value, json};

struct Extensions<'a>(&'a [Value]);

impl<'a> Extensions<'a> {
    fn of(resource: &'a Value) -> Self {
        Self(resource["extension"].as_array().map_or(&[], Vec::as_slice))
    }

    fn get(&self, name: &str, field: &str) -> &'a Value {
        self.0
            .iter()
            .find(|e| e["url"].as_str().and_then(|u| u.strip_prefix(PREFIX)) == Some(name))
            .map_or(&Value::Null, |e| &e[field])
    }

    fn package(&self) -> Option<Value> {
        let fields = [
            ("leadCount", "lead-count", "valueInteger", 1),
            ("supportCount", "support-count", "valueInteger", 0),
            (
                "additionalDiscountPercent",
                "additional-discount-percent",
                "valueDecimal",
                0,
            ),
            ("grossAmount", "package-gross-amount", "valueDecimal", 0),
            (
                "itemDiscountAmount",
                "package-item-discount-amount",
                "valueDecimal",
                0,
            ),
            (
                "additionalDiscountAmount",
                "package-additional-discount-amount",
                "valueDecimal",
                0,
            ),
            (
                "breakdownItemCount",
                "package-breakdown-item-count",
                "valueInteger",
                0,
            ),
        ];
        let mut result = json!({});
        let mut present = false;
        for (key, name, field, fallback) in fields {
            let value = self.get(name, field);
            result[key] = if value.is_null() {
                json!(fallback)
            } else {
                present = true;
                value.clone()
            };
        }
        present.then_some(result)
    }

    fn items(&self) -> Result<Option<Vec<Value>>, &'static str> {
        let url = format!("{PREFIX}package-item");
        let items: Vec<_> = self
            .0
            .iter()
            .filter(|e| e["url"] == url)
            .enumerate()
            .map(|(index, item)| package_item(index, Self::of(item)))
            .collect::<Result<_, _>>()?;
        Ok((!items.is_empty()).then_some(items))
    }

    fn price(&self) -> Option<Value> {
        let amount = self.get("unit-price", "valueDecimal");
        (!amount.is_null()).then(|| {
            json!({
                "unitPrice":amount,
                "defaultDiscountPercent":self.get("default-discount-percent","valueDecimal"),
                "maxDiscountPercent":self.get("max-discount-percent","valueDecimal"),
            })
        })
    }

    fn booking(&self, product_id: &str) -> Option<Value> {
        let duration = self.get("duration-minutes", "valueInteger");
        (!duration.is_null()).then(|| json!({
            "id":"", "productItemId":product_id, "durationMinutes":duration,
            "supportsOutpatient":self.get("supports-outpatient","valueBoolean").as_bool().unwrap_or(true),
            "supportsInpatient":self.get("supports-inpatient","valueBoolean").as_bool().unwrap_or(false)
        }))
    }
}

fn package_item(index: usize, nested: Extensions<'_>) -> Result<Value, &'static str> {
    let get = |name: &str, field: &str| {
        nested
            .0
            .iter()
            .find(|e| e["url"] == name)
            .map_or(&Value::Null, |e| &e[field])
    };
    Ok(json!({
        "id":format!("package-item-{}",index+1),
        "packageId":"",
        "childProductItemId":get("childProductItemId","valueString").as_str().unwrap_or_default(),
        "quantity":integer(get("quantity","valueInteger"))?.unwrap_or(1),
        "pricingMode":get("pricingMode","valueString").as_str().unwrap_or("INCLUDED"),
        "overridePrice":get("overridePrice","valueDecimal"),
        "discountPercent":get(ITEM_DISCOUNT,"valueDecimal"),
        "sortOrder":integer(get("sortOrder","valueInteger"))?.unwrap_or(index as i64),
        "isOptional":get("isOptional","valueBoolean").as_bool().unwrap_or(false),
    }))
}

/// Project an R4 HealthcareService to the catalog request fields.
pub fn catalog_input(resource: &Value) -> Result<Value, &'static str> {
    if resource["resourceType"] != "HealthcareService" {
        return Err("Invalid payload. Expected FHIR HealthcareService resource.");
    }
    let ext = Extensions::of(resource);
    let organisation = resource["providedBy"]["reference"]
        .as_str()
        .and_then(|r| r.rsplit('/').next())
        .unwrap_or_default();
    Ok(json!({
        "organisationId":organisation,
        "name":resource["name"].as_str().unwrap_or_default(),
        "description":resource["comment"],
        "code":ext.get("code","valueString"),
        "kind":ext.get("product-kind","valueString").as_str().unwrap_or("CONSULTATION"),
        "specialityId":resource["specialty"][0]["coding"][0]["code"],
        "legacyServiceId":ext.get("legacy-service-id","valueString"),
        "isActive":resource["active"].as_bool().unwrap_or(true),
        "price":ext.price(),
        "bookable":ext.booking(resource["id"].as_str().unwrap_or_default()),
        "package":ext.package(),
        "packageItems":ext.items()?,
    }))
}
