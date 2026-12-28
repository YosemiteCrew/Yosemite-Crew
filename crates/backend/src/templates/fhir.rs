//! Read template details and lists in FHIR format.
use super::*;

const BASE: &str = "https://yosemitecrew.com/fhir";
const QUESTIONNAIRE: &[&str] = &[
    "FORM",
    "CONSENT",
    "SOAP_NOTE",
    "VITAL_RECORD",
    "PRESCRIPTION",
    "DISCHARGE_SUMMARY",
];

#[derive(Clone, Copy, PartialEq)]
enum Resource {
    Questionnaire,
    Plan,
}
use Resource::*;

impl Resource {
    fn name(self) -> &'static str {
        match self {
            Questionnaire => "Questionnaire",
            Plan => "PlanDefinition",
        }
    }
    fn kinds(self) -> &'static [&'static str] {
        match self {
            Questionnaire => QUESTIONNAIRE,
            Plan => TASKS,
        }
    }
}

/// Dispatch the eight paths mounted at /fhir/v1/template.
pub fn get(
    reader: &mut impl Reader,
    caller: Option<&Caller<'_>>,
    path: &str,
    query: &Json,
) -> Response {
    match read(reader, caller, path, query) {
        Ok(v) => (200, v),
        Err(e) => e,
    }
}

fn read(r: &mut impl Reader, c: Option<&Caller<'_>>, path: &str, q: &Json) -> ResultBody<Json> {
    let c = c
        .filter(|c| !c.practice.trim().is_empty() && !c.user.trim().is_empty())
        .ok_or_else(|| error(401, "Unauthorized"))?;
    let path = path
        .strip_prefix("/fhir/v1/template/")
        .ok_or_else(missing)?;
    let (family, rest) = path.split_once('/').ok_or_else(missing)?;
    let resource = match family {
        "questionnaire" => Questionnaire,
        "plan-definition" => Plan,
        _ => return Err(missing()),
    };
    if !(match resource {
        Questionnaire => c.forms,
        Plan => c.tasks,
    }) {
        return Err(forbidden());
    }
    for (key, expected) in [
        ("organisationId", c.practice),
        ("ownerUserId", c.user),
        ("userId", c.user),
    ] {
        if q.get(key)
            .is_some_and(|v| v.as_str().map(str::trim) != Some(expected))
        {
            return Err(forbidden());
        }
    }
    let parts: Vec<_> = rest.split('/').collect();
    let ownership = match parts.as_slice() {
        ["library"] => Library,
        ["organisation", org, tail @ ..] => {
            if *org != c.practice {
                return Err(forbidden());
            }
            match tail {
                [] => Organisation,
                ["users", "me"] => Personal,
                [id] => {
                    let id = id.trim();
                    if id.is_empty() {
                        return Err(error(400, "Invalid templateId"));
                    }
                    let t = r.by_id(c, id)?.ok_or_else(missing)?;
                    check(&t, c)?;
                    if t.id != id {
                        return Err(forbidden());
                    }
                    if !resource.kinds().contains(&t.kind.as_str()) {
                        return Err(error(404, &format!("{} not found", resource.name())));
                    }
                    return convert(resource, &t);
                }
                _ => return Err(missing()),
            }
        }
        _ => return Err(missing()),
    };
    bundle(r, c, resource, ownership, q)
}

fn bundle(
    r: &mut impl Reader,
    c: &Caller<'_>,
    resource: Resource,
    ownership: Ownership,
    q: &Json,
) -> ResultBody<Json> {
    // FHIR strips search and admits CONSENT independently of the PMS library.
    let mut input = json!({});
    for key in ["kind", "status", "scope"] {
        if let Some(v) = q.get(key) {
            input[key] = v.clone()
        }
    }
    let query = validate(&input, false).map_err(|(code, mut body)| {
        body["message"] = json!("Invalid FHIR payload.");
        (code, body)
    })?;
    let requested = field(&query, "kind").map(storage);
    let kinds: Vec<_> = resource
        .kinds()
        .iter()
        .copied()
        .filter(|&k| requested.is_none_or(|v| k == v))
        .collect();
    let filter = Filter {
        ownership,
        practice: (ownership != Library).then_some(c.practice),
        owner: (ownership == Personal).then_some(c.user),
        kinds: Some(kinds.clone()),
        status: field(&query, "status"),
        scope: field(&query, "scope"),
        search: None,
    };
    let mut rows = r.list(&filter, LIMIT)?;
    if rows.len() > LIMIT {
        return Err(Unavailable.into());
    }
    for row in &rows {
        check(row, c)?;
        if row.ownership != ownership {
            return Err(forbidden());
        }
    }
    rows.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    let mut entries = Vec::new();
    for t in rows {
        if kinds.contains(&t.kind.as_str())
            && filter.status.is_none_or(|s| s == t.status)
            && filter.scope.is_none_or(|s| s == t.scope)
        {
            entries.push(json!({"resource":convert(resource,&t)?}));
        }
    }
    Ok(json!({"resourceType":"Bundle","type":"searchset","total":entries.len(),"entry":entries}))
}

fn extension(name: &str, key: &str, value: impl Serialize) -> Json {
    json!({"url":format!("{BASE}/StructureDefinition/{name}"),(key):value})
}
fn string(name: &str, value: &str) -> Json {
    extension(name, "valueString", value)
}
fn snapshot(name: &str, value: &Json, default: &str) -> Json {
    let text = if value.is_null() {
        default.into()
    } else {
        value.to_string()
    };
    string(name, &text)
}
fn metadata(t: &Template, v: Option<&Version>, kind: &str) -> Vec<Json> {
    let mut out = vec![
        string("template-kind", kind),
        extension("template-ownership", "valueString", t.ownership),
        string("template-scope", &t.scope),
        extension("template-latest-version", "valueInteger", t.latest_version),
    ];
    if let Some(org) = &t.organisation_id {
        out.push(string("template-organisation", org))
    }
    if let Some(user) = &t.owner_user_id {
        out.push(string("template-owner-user", user))
    }
    if let Some(n) = t.published_version {
        out.push(extension("template-published-version", "valueInteger", n))
    }
    if let Some(v) = v {
        out.extend([
            extension("template-version", "valueInteger", v.version),
            snapshot(
                "template-schema-snapshot",
                &v.schema_snapshot,
                r#"{"sections":[]}"#,
            ),
            snapshot(
                "template-render-config-snapshot",
                &v.render_config_snapshot,
                "{}",
            ),
            snapshot("template-validation-snapshot", &v.validation_snapshot, "{}"),
        ]);
    }
    out
}

fn copy(out: &mut Json, key: &str, src: &Json, from: &str) {
    if let Some(v) = src.get(from) {
        out[key] = v.clone()
    }
}
fn array(v: &Json) -> ResultBody<&[Json]> {
    if v.is_null() {
        return Ok(&[]);
    }
    v.as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| Unavailable.into())
}

fn convert(resource: Resource, t: &Template) -> ResultBody<Json> {
    let version = t.versions.iter().max_by_key(|v| v.version);
    let empty = json!({"sections":[]});
    let schema = version
        .map(|v| &v.schema_snapshot)
        .filter(|s| s.is_object() || s.is_array())
        .unwrap_or(&empty);
    let sections = schema["sections"].as_array().ok_or(Unavailable)?;
    let kind = contract(&t.kind);
    let status = match t.status.as_str() {
        "PUBLISHED" => "active",
        "ARCHIVED" => "retired",
        _ => "draft",
    };
    let mut out = json!({"resourceType":resource.name(),"id":t.id,"title":t.name,"status":status,"meta":{"lastUpdated":t.updated_at}});
    if let Some(d) = &t.description {
        out["description"] = json!(d)
    }
    let mut extensions = metadata(t, version, kind);
    match resource {
        Plan => {
            out["name"] = json!(t.name);
            out["type"] = json!({"coding":[{"system":format!("{BASE}/CodeSystem/template-kind"),"code":kind,"display":kind}],"text":kind});
            // The reference repeats the effective schema after version metadata.
            extensions.push(string("template-schema-snapshot", &schema.to_string()));
            let mut actions = vec![];
            for section in sections {
                if section.is_null() {
                    return Err(Unavailable.into());
                }
                let mut action = json!({});
                for key in ["id", "title", "description"] {
                    copy(&mut action, key, section, key)
                }
                actions.push(action);
            }
            out["action"] = Json::Array(actions);
        }
        Questionnaire => {
            out["identifier"] = json!([{"system":format!("{BASE}/NamingSystem/form-organisation"),"value":t.organisation_id.as_deref().unwrap_or("")}]);
            out["code"] = json!([{"system":format!("{BASE}/CodeSystem/form-category"),"code":kind,"display":kind}]);
            let mut form = vec![
                string("form-visibility", "Internal"),
                string("form-category", kind),
            ];
            for (name, value) in [
                ("form-created-by", &t.created_by),
                ("form-updated-by", &t.updated_by),
            ] {
                if !value.is_empty() {
                    form.push(string(name, value))
                }
            }
            form.push(extension("form-created-at", "valueDateTime", &t.created_at));
            form.push(extension("form-updated-at", "valueDateTime", &t.updated_at));
            form.append(&mut extensions);
            extensions = form;
            let mut groups = Vec::new();
            for section in sections {
                if section.is_null() {
                    return Err(Unavailable.into());
                }
                let mut group =
                    json!({"type":"group","extension":[string("form-field-type","group")]});
                copy(&mut group, "linkId", section, "id");
                copy(&mut group, "text", section, "title");
                group["item"] = Json::Array(
                    array(&section["fields"])?
                        .iter()
                        .map(item)
                        .collect::<ResultBody<_>>()?,
                );
                groups.push(group);
            }
            out["item"] = Json::Array(groups);
        }
    }
    out["extension"] = Json::Array(extensions);
    Ok(out)
}

// Keep the original field order in the FHIR metadata string.
fn meta(pairs: &[(&str, Option<&Json>)]) -> Json {
    let fields = pairs
        .iter()
        .filter_map(|(key, value)| value.map(|v| format!("\"{key}\":{v}")))
        .collect::<Vec<_>>();
    string("form-field-meta", &format!("{{{}}}", fields.join(",")))
}
fn item(f: &Json) -> ResultBody<Json> {
    if f.is_null() {
        return Err(Unavailable.into());
    }
    let (form, ty) = match field(f, "type") {
        Some("medicationLine") => ("group", "group"),
        Some("repeater") if f["key"] == "taskBlocks" => ("group", "group"),
        Some("select") => ("dropdown", "choice"),
        Some("multiSelect") => ("checkbox", "choice"),
        Some("signature") => ("signature", "attachment"),
        Some("date") => ("date", "date"),
        Some("boolean") => ("boolean", "boolean"),
        Some("number") => ("number", "decimal"),
        Some("richText") => ("richtext", "text"),
        Some("instructionBlock" | "textarea") => ("textarea", "text"),
        _ => ("input", "string"),
    };
    let mut out = json!({"type":ty});
    copy(&mut out, "linkId", f, "key");
    copy(&mut out, "text", f, "label");
    copy(&mut out, "required", f, "required");
    let mut ex = vec![string("form-field-type", form)];
    if f["order"].is_number() {
        ex.push(extension("form-field-order", "valueInteger", &f["order"]))
    }
    if let Some(group) = field(f, "section").filter(|s| !s.is_empty()) {
        ex.push(string("form-field-group", group))
    }
    let mut attrs = vec![
        ("defaultValue", f.get("defaultValue")),
        ("rules", f.get("rules")),
        ("visibilityConditions", f.get("visibilityConditions")),
        ("source", f.get("source")),
    ];
    if ty == "group" {
        let task = f["type"] == "repeater";
        let yes = Json::Bool(true);
        attrs.push((
            if task { "taskGroup" } else { "medicationGroup" },
            Some(&yes),
        ));
        ex.push(meta(&attrs));
        let items = f["defaultValue"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|v| v.is_object() || v.is_array())
            .enumerate()
            .map(|(i, row)| {
                if task {
                    task_row(row, i + 1)
                } else {
                    med_row(row, i + 1)
                }
            })
            .collect();
        out["item"] = Json::Array(items);
    } else {
        ex.push(meta(&attrs))
    }
    if ty == "choice" {
        out["repeats"] = json!(form == "checkbox" || f["repeatable"] == true);
        let mut answers = vec![];
        for option in array(&f["options"])? {
            if option.is_null() {
                return Err(Unavailable.into());
            }
            let mut coding = json!({"system":format!("{BASE}/CodeSystem/form-field-option")});
            copy(&mut coding, "code", option, "value");
            copy(&mut coding, "display", option, "label");
            answers.push(json!({"valueCoding":coding}));
        }
        out["answerOption"] = Json::Array(answers);
    }
    out["extension"] = Json::Array(ex);
    Ok(out)
}
fn nested(id: &str, title: &str, form: &str, placeholder: &str, attrs: Json) -> Json {
    let ty = match form {
        "group" => "group",
        "number" => "decimal",
        "textarea" => "text",
        _ => "string",
    };
    let mut ex = vec![string("form-field-type", form)];
    if !placeholder.is_empty() {
        ex.push(string("form-field-placeholder", placeholder))
    }
    ex.push(attrs);
    json!({"linkId":id,"text":title,"type":ty,"extension":ex})
}

fn task_row(row: &Json, n: usize) -> Json {
    let prefix = format!("task_{n}");
    let name = format!("Task {n}");
    let label = field(row, "name")
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&name);
    let mut group = nested(
        &format!("{prefix}_group"),
        label,
        "group",
        "",
        meta(&[("taskBlock", Some(&json!(true)))]),
    );
    let mut items = vec![];
    for (key, label, form, hint) in [
        ("name", "Task name", "input", "Task name"),
        ("dayOffset", "Day after start", "number", "0"),
        ("timeOfDay", "Time", "input", "09:00"),
        (
            "reminderOffsetMinutes",
            "Reminder before (minutes)",
            "number",
            "15",
        ),
        (
            "additionalNotes",
            "Instructions",
            "textarea",
            "What should be done for this task",
        ),
    ] {
        items.push(nested(
            &format!("{prefix}_{key}"),
            label,
            form,
            hint,
            meta(&[("taskBlockKey", Some(&json!(key)))]),
        ));
    }
    group["item"] = Json::Array(items);
    group
}

fn med_row(row: &Json, n: usize) -> Json {
    let inventory = row.get("inventoryItemId").filter(|v| v.is_string());
    let medicine = row
        .get("medicineId")
        .filter(|v| v.is_string())
        .or(inventory);
    let fallback = format!("med_{n}");
    let prefix = inventory
        .or(medicine)
        .and_then(Json::as_str)
        .unwrap_or(&fallback);
    let name = format!("Medication {n}");
    let label = field(row, "medicineName")
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&name);
    let attrs = meta(&[
        ("medicationGroup", Some(&json!(true))),
        ("medicineId", medicine),
        ("inventoryItemId", inventory),
        ("medicineName", Some(&json!(label))),
    ]);
    let mut group = nested(&format!("{prefix}_group"), label, "group", "", attrs);
    let mut items = Vec::new();
    for (suffix, key, title, form, readonly) in [
        ("name", "medicineName", "Name", "input", true),
        ("brand", "brand", "Brand", "input", true),
        ("genericName", "genericName", "Generic name", "input", true),
        ("sku", "sku", "SKU", "input", true),
        ("strength", "strength", "Strength", "input", true),
        (
            "strengthUnit",
            "strengthUnit",
            "Strength unit",
            "input",
            true,
        ),
        ("form", "dosageForm", "Form", "input", false),
        ("dosage", "dosage", "Dose label", "input", true),
        ("route", "route", "Route", "input", false),
        ("frequency", "frequency", "Frequency", "input", false),
        ("duration", "durationDays", "Duration", "input", false),
        (
            "durationUnit",
            "durationUnit",
            "Duration unit",
            "input",
            false,
        ),
        ("qty", "qty", "Quantity", "number", false),
        ("refill", "refill", "Refills", "number", false),
        ("remark", "instructions", "Instructions", "textarea", false),
        ("fulfillment", "fulfillment", "Fulfillment", "input", true),
        (
            "inventoryBatchId",
            "inventoryBatchId",
            "Batch",
            "input",
            true,
        ),
        ("priceCents", "priceCents", "Price (cents)", "number", true),
        (
            "controlledSubstance",
            "controlledSubstance",
            "Controlled substance",
            "input",
            true,
        ),
        (
            "prescriptionRequired",
            "prescriptionRequired",
            "Prescription required",
            "input",
            true,
        ),
        (
            "drugSchedule",
            "drugSchedule",
            "Drug schedule",
            "input",
            true,
        ),
    ] {
        let value = match key {
            "medicineName" if row[key].is_null() => label,
            "durationUnit" if row[key].is_null() => "days",
            _ => field(row, key)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(""),
        };
        let flag = if readonly {
            "readonly"
        } else {
            "templateDefault"
        };
        let attrs = meta(&[
            ("inventoryItemId", inventory),
            ("prescriptionField", Some(&json!(key))),
            (flag, Some(&json!(true))),
        ]);
        items.push(nested(
            &format!("{prefix}_{suffix}"),
            title,
            form,
            value,
            attrs,
        ));
    }
    group["item"] = Json::Array(items);
    group
}
