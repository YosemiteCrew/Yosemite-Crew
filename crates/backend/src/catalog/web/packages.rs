use super::{Reply, message, reply, trimmed};
use serde_json::{Value as V, json};
use yc_shared::ecma_whitespace;

enum Rule {
    Text,
    Name,
    Flag,
    Count,
    Positive,
    Money,
    Percent,
    Mode,
    Booking,
    Items,
}
use Rule::*;

fn expected(kind: &str, v: Option<&V>) -> String {
    let received = match v {
        None => "undefined",
        Some(V::Null) => "null",
        Some(V::Array(_)) => "array",
        Some(V::Bool(_)) => "boolean",
        Some(V::Number(_)) => "number",
        Some(V::String(_)) => "string",
        Some(V::Object(_)) => "object",
    };
    format!("Invalid input: expected {kind}, received {received}")
}

fn validate(rule: Rule, value: Option<&V>, errors: &mut Vec<String>) {
    let v = value.unwrap_or(&V::Null);
    // Keep length errors after type errors in the validation response.
    if matches!(rule, Name | Booking) {
        match v {
            V::Array(rows) if rows.is_empty() => {
                if matches!(rule, Name) {
                    errors.push(expected("string", value));
                }
                errors.push("Too small: expected array to have >=1 items".into());
                return;
            }
            V::String(s) if s.is_empty() || (matches!(rule, Name) && trimmed(s).is_none()) => {
                if matches!(rule, Booking) {
                    errors.push(expected("array", value));
                }
                errors.push("Too small: expected string to have >=1 characters".into());
                return;
            }
            _ => {}
        }
    }
    let issue = match rule {
        Text | Name if !v.is_string() => expected("string", value),
        Text | Name => return,
        Flag if !v.is_boolean() => expected("boolean", value),
        Flag => return,
        Mode => match v.as_str() {
            Some("INCLUDED" | "INHERITED_PRICE" | "OVERRIDE_PRICE") => return,
            _ => r#"Invalid option: expected one of "INCLUDED"|"INHERITED_PRICE"|"OVERRIDE_PRICE""#
                .into(),
        },
        Booking | Items => {
            let Some(rows) = v.as_array() else {
                errors.push(expected("array", value));
                return;
            };
            if matches!(rule, Booking) {
                for mode in rows {
                    if !matches!(mode.as_str(), Some("OUTPATIENT" | "INPATIENT")) {
                        errors.push(
                            r#"Invalid option: expected one of "OUTPATIENT"|"INPATIENT""#.into(),
                        );
                    }
                }
            } else {
                for row in rows {
                    if !row.is_object() {
                        errors.push(expected("object", Some(row)));
                        continue;
                    }
                    validate(Name, row.get("childItemId"), errors);
                    validate(Positive, row.get("quantity"), errors);
                    validate(Mode, row.get("pricingMode"), errors);
                    for (key, rule, nullable) in [
                        ("overridePrice", Money, true),
                        ("discountPercent", Percent, true),
                        ("isOptional", Flag, false),
                        ("sortOrder", Count, false),
                    ] {
                        if let Some(field) = row.get(key)
                            && !(nullable && field.is_null())
                        {
                            validate(rule, Some(field), errors);
                        }
                    }
                }
            }
            return;
        }
        Count | Positive | Money | Percent => match v.as_f64() {
            None => expected("number", value),
            Some(n) if matches!(rule, Count | Positive) && n.fract() != 0. => {
                "Invalid input: expected int, received number".into()
            }
            Some(n) if matches!(rule, Count | Positive) && n > 9_007_199_254_740_991. => {
                "Too big: expected int to be <=9007199254740991".into()
            }
            Some(n) if matches!(rule, Count | Positive) && n <= 0. => {
                if n < -9_007_199_254_740_991. {
                    errors.push("Too small: expected int to be >=-9007199254740991".into());
                }
                if matches!(rule, Positive) {
                    "Too small: expected number to be >0".into()
                } else if n < 0. {
                    "Too small: expected number to be >=0".into()
                } else {
                    return;
                }
            }
            Some(n) if n < 0. => "Too small: expected number to be >=0".into(),
            Some(n) if matches!(rule, Percent) && n > 100. => {
                "Too big: expected number to be <=100".into()
            }
            _ => return,
        },
    };
    errors.push(issue)
}

fn invalid(errors: V) -> Reply {
    reply(
        400,
        json!({"message":"Invalid package payload.","errors":errors}),
    )
}
fn schema(body: &V) -> Result<(), Reply> {
    if !body.is_object() {
        return Err(invalid(
            json!({"formErrors":[expected("object",Some(body))],"fieldErrors":{}}),
        ));
    }
    let mut fields = json!({});
    for (key, rule, nullable) in [
        ("name", Name, false),
        ("description", Text, true),
        ("isBookable", Flag, false),
        ("appointmentModes", Booking, false),
        ("durationMinutes", Positive, true),
        ("unitPrice", Money, false),
        ("currency", Name, true),
        ("defaultDiscountPercent", Percent, true),
        ("maxDiscountPercent", Percent, true),
        ("leadCount", Count, false),
        ("supportCount", Count, false),
        ("additionalDiscountPercent", Percent, false),
        ("code", Name, true),
        ("isActive", Flag, false),
        ("breakdown", Items, false),
    ] {
        if let Some(value) = body.get(key)
            && !(nullable && value.is_null())
        {
            let mut errors = vec![];
            validate(rule, Some(value), &mut errors);
            if !errors.is_empty() {
                fields[key] = json!(errors);
            }
        }
    }
    if fields != json!({}) {
        return Err(invalid(json!({"formErrors":[],"fieldErrors":fields})));
    }
    Ok(())
}

fn text(v: &V) -> Option<&str> {
    v.as_str().map(|s| s.trim_matches(ecma_whitespace))
}
fn copy(src: &V, dest: &mut V, keys: &[&str]) {
    for key in keys {
        if let Some(v) = src.get(key) {
            dest[*key] = v.clone();
        }
    }
}
pub(super) fn input(b: &V, org: &str, speciality: Option<&str>) -> Result<V, Reply> {
    schema(b)?;
    let mut data = json!({
        "organisationId": org,
        "kind": "PACKAGE",
        "name": text(&b["name"]).unwrap_or_default(),
        "description": text(&b["description"]),
        "code": text(&b["code"])
    });
    if let Some(s) = speciality {
        if b.get("name").is_none() {
            return Err(invalid(
                json!({"fieldErrors":{"name":["Name is required."]}}),
            ));
        }
        data["specialityId"] =
            json!(trimmed(s).ok_or_else(|| message(400, "specialityId is required."))?);
    }
    copy(b, &mut data, &["isActive"]);
    let modes = b["appointmentModes"].as_array();
    if b["isBookable"] == false {
        data["bookable"] = V::Null;
    } else if b["isBookable"] == true || modes.is_some() || !b["durationMinutes"].is_null() {
        data["bookable"] = json!({
            "durationMinutes": b["durationMinutes"].as_f64().unwrap_or(30.) as u64,
            "supportsOutpatient": modes.is_none_or(|v| v.contains(&json!("OUTPATIENT"))),
            "supportsInpatient": modes.is_some_and(|v| v.contains(&json!("INPATIENT")))
        });
    }
    if [
        "unitPrice",
        "currency",
        "defaultDiscountPercent",
        "maxDiscountPercent",
    ]
    .iter()
    .any(|k| b.get(k).is_some())
    {
        data["price"] = json!({
            "unitPrice": b.get("unitPrice").unwrap_or(&json!(0)),
            "currency": text(&b["currency"]),
            "defaultDiscountPercent": b["defaultDiscountPercent"],
            "maxDiscountPercent": b["maxDiscountPercent"]
        });
    }
    let mut items = vec![];
    if let Some(rows) = b["breakdown"].as_array() {
        for row in rows {
            let mut item = json!({
                "childProductItemId": text(&row["childItemId"]),
                "quantity": row["quantity"],
                "pricingMode": row["pricingMode"],
                "overridePrice": row["overridePrice"],
                "discountPercent": row["discountPercent"]
            });
            copy(row, &mut item, &["sortOrder", "isOptional"]);
            items.push(item);
        }
    }
    let keys = ["leadCount", "supportCount", "additionalDiscountPercent"];
    if keys.iter().any(|k| b.get(k).is_some()) {
        let mut summary = json!({
            "leadCount": 1,
            "supportCount": 0,
            "additionalDiscountPercent": 0,
            "grossAmount": 0,
            "itemDiscountAmount": 0,
            "additionalDiscountAmount": 0,
            "breakdownItemCount": items.len()
        });
        copy(b, &mut summary, &keys);
        data["package"] = summary;
    }
    data["packageItems"] = V::Array(items);
    Ok(data)
}

pub(super) fn detail(mut view: V) -> V {
    let mut items = view["packageItems"].take();
    for row in items.as_array_mut().unwrap() {
        for (from, to) in [
            ("childProductItemId", "childItemId"),
            ("childProductName", "childItemName"),
            ("childProductCode", "childItemCode"),
            ("childProductKind", "childItemKind"),
        ] {
            row[to] = row.as_object_mut().unwrap().remove(from).unwrap();
        }
        row["name"] = row["childItemName"].clone();
        row["type"] = row["childItemKind"].clone();
    }
    let price = &view["defaultPrice"];
    let currency = if price["currency"].is_null() {
        &items[0]["currency"]
    } else {
        &price["currency"]
    };
    let mut out = json!({
        "isBookable": !view["bookable"].is_null(),
        "durationMinutes": view["bookable"]["durationMinutes"],
        "maxDiscountPercent": price["maxDiscountPercent"],
        "currency": currency,
        "items": items
    });
    copy(
        &view,
        &mut out,
        &["id", "version", "code", "name", "description", "isActive"],
    );
    let summary = &view["package"];
    for key in [
        "leadCount",
        "supportCount",
        "additionalDiscountPercent",
        "grossAmount",
        "itemDiscountAmount",
        "additionalDiscountAmount",
        "breakdownItemCount",
        "finalAmount",
    ] {
        let dest = if key == "finalAmount" {
            "totalAmount"
        } else {
            key
        };
        out[dest] = summary
            .get(key)
            .cloned()
            .unwrap_or_else(|| json!(u8::from(key == "leadCount")));
    }
    out
}
