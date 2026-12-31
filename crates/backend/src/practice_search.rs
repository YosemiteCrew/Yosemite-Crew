//! Search within the signed-in member's practice.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Number, Value, json};
use std::collections::BTreeSet;

#[derive(Clone, PartialEq, Eq)]
pub struct Membership {
    pub organisation_id: String,
    pub user_id: String,
    pub active: bool,
    pub permissions: Vec<String>,
    /// Changes when the session or its grants change.
    pub revision: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Medications,
    InventoryItems,
    Templates,
    Tasks,
    Documents,
    Services,
    Packages,
}
impl Route {
    fn permission(self) -> &'static str {
        match self {
            Self::Medications | Self::InventoryItems => "inventory:view:any",
            Self::Templates | Self::Services | Self::Packages => "specialities:view:any",
            Self::Tasks => "tasks:view:any",
            Self::Documents => "document:view:any",
        }
    }
    pub(crate) fn parse(path: &str) -> Option<(&str, Self)> {
        let path = path.strip_prefix("/v1/search/organisations/")?;
        let (org, part) = path.strip_suffix('/').unwrap_or(path).split_once('/')?;
        if org.is_empty() {
            return None;
        }
        let route = match part {
            "medications" => Self::Medications,
            "inventory-items" => Self::InventoryItems,
            "templates" => Self::Templates,
            "tasks" => Self::Tasks,
            "documents" => Self::Documents,
            "services" => Self::Services,
            "packages" => Self::Packages,
            _ => return None,
        };
        Some((org, route))
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Status {
    Active,
    Hidden,
    Deleted,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InventoryFilter<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sub_category: Option<&'a str>,
    pub status: Status,
}
pub enum Filter<'a> {
    Inventory(InventoryFilter<'a>),
    Text(Option<&'a str>),
}
pub struct Plan<'a> {
    pub member: &'a Membership,
    pub route: Route,
    pub filter: Filter<'a>,
}
impl Plan<'_> {
    pub fn arguments(&self) -> Value {
        let org = &self.member.organisation_id;
        let q = match &self.filter {
            Filter::Inventory(filter) => {
                let mut args = json!(filter);
                args["organisationId"] = json!(org);
                args["sortBy"] = json!("name");
                return args;
            }
            Filter::Text(q) => *q,
        };
        if matches!(self.route, Route::Services | Route::Packages) {
            let kinds = if self.route == Route::Services {
                json!(["CONSULTATION", "PROCEDURE", "LAB"])
            } else {
                json!(["PACKAGE"])
            };
            let mut args = json!({"organisationId":org,"kinds":kinds,"includeArchived":false,"page":1,"pageSize":CATALOG_LIMIT});
            if let Some(q) = q {
                args["q"] = json!(q)
            }
            return args;
        }
        let mut predicate = json!({"organisationId":org});
        let fields: &[&str] = match self.route {
            Route::Templates => {
                predicate["AND"] = json!([{"OR":[{"ownership":"ORG_TEMPLATE"},{"ownership":"USER_TEMPLATE","ownerUserId":self.member.user_id}]}]);
                &["name", "description"]
            }
            Route::Documents => {
                predicate = json!({"pmsVisible":true,"patient":{"organisations":{"some":{"organisationId":org,"status":"ACTIVE"}}}});
                &["title", "category", "subcategory", "visitType"]
            }
            _ => &[
                "name",
                "description",
                "additionalNotes",
                "category",
                "subcategory",
            ],
        };
        if let Some(term) = q.filter(|s| !s.is_empty()) {
            let any = fields
                .iter()
                .map(|field| json!({(*field):{"contains":term,"mode":"insensitive"}}))
                .collect::<Vec<_>>();
            if self.route == Route::Templates {
                predicate["AND"]
                    .as_array_mut()
                    .expect("ownership criteria")
                    .push(json!({"OR":any}));
            } else {
                predicate["OR"] = Value::Array(any);
            }
        }
        json!({"where":predicate,"orderBy":[{"updatedAt":"desc"}]})
    }
}
pub(crate) const CATALOG_LIMIT: usize = 200;

fn zero() -> Number {
    Number::from(0)
}
fn numeric<'de, D: Deserializer<'de>>(d: D) -> Result<Number, D::Error> {
    Ok(Option::<Number>::deserialize(d)?.unwrap_or_else(zero))
}
fn default_if_null<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(
    d: D,
) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}
/// Only a date value can supply an expiry. Plain text leaves it unset.
#[derive(Deserialize)]
#[serde(untagged)]
pub enum Expiry {
    Date { utc: String },
    Text(String),
}
impl Expiry {
    fn as_date(&self) -> Option<&str> {
        match self {
            Self::Date { utc } => Some(utc),
            Self::Text(_) => None,
        }
    }
}
impl Serialize for Expiry {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.as_date().serialize(serializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Batch {
    pub id: String,
    pub batch_number: Option<String>,
    pub lot_number: Option<String>,
    pub expiry_date: Option<Expiry>,
    #[serde(default = "zero", deserialize_with = "numeric")]
    pub quantity: Number,
    #[serde(default = "zero", deserialize_with = "numeric")]
    pub allocated: Number,
    #[serde(skip_serializing)]
    pub item_id: Option<String>,
    #[serde(skip_serializing)]
    pub organisation_id: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InventoryItem {
    #[serde(rename(serialize = "itemId"))]
    pub id: String,
    pub organisation_id: String,
    pub name: String,
    #[serde(rename(serialize = "code"))]
    pub sku: Option<String>,
    pub generic_name: Option<String>,
    pub strength: Option<String>,
    pub dosage_form: Option<String>,
    pub route_of_administration: Option<String>,
    pub drug_class: Option<String>,
    #[serde(default, deserialize_with = "default_if_null")]
    pub prescription_required: bool,
    #[serde(default, deserialize_with = "default_if_null")]
    pub controlled_item: bool,
    #[serde(default, deserialize_with = "default_if_null")]
    pub expiry_tracking_required: bool,
    pub unit_of_measure: Option<String>,
    pub stock_unit_type: Option<String>,
    pub package_quantity: Option<Number>,
    #[serde(default = "zero", deserialize_with = "numeric")]
    pub on_hand: Number,
    #[serde(default = "zero", deserialize_with = "numeric")]
    pub allocated: Number,
    pub nearest_expiry_date: Option<Expiry>,
    #[serde(default, deserialize_with = "default_if_null")]
    pub batches: Vec<Batch>,
    #[serde(skip_serializing)]
    pub item_type: Option<String>,
    #[serde(skip_serializing)]
    pub category: Option<String>,
    #[serde(skip_serializing)]
    pub status: Option<Status>,
}
#[derive(Deserialize)]
#[serde(untagged)]
pub enum Inventory {
    List(Vec<InventoryItem>),
    Page { items: Vec<InventoryItem> },
}

// Preserve the difference between omitted metadata and a value cleared to null.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::deserialize(d).map(Some)
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Named {
    pub id: String,
    pub organisation_id: String,
    pub name: String,
    pub description: Option<String>,
    pub updated_at: String,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateDetails {
    pub ownership: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub status: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub scope: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub latest_version: Option<Option<u64>>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Template {
    #[serde(flatten)]
    pub record: Named,
    pub kind: Option<String>,
    pub owner_user_id: Option<String>,
    #[serde(flatten)]
    pub details: TemplateDetails,
}
#[derive(Serialize, Deserialize)]
pub struct TaskDetails {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub status: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub audience: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub source: Option<Option<String>>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    #[serde(flatten)]
    pub record: Named,
    pub additional_notes: Option<String>,
    pub category: Option<String>,
    #[serde(flatten)]
    pub details: TaskDetails,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentDetails {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub appointment_id: Option<Option<String>>,
    pub patient_id: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub patient_id: String,
    pub organisation_id: String,
    pub status: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub id: String,
    pub title: String,
    pub category: Option<String>,
    pub subcategory: Option<String>,
    pub visit_type: Option<String>,
    pub updated_at: String,
    pub pms_visible: bool,
    pub link: Link,
    #[serde(flatten)]
    pub details: DocumentDetails,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogDetails {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub source: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub status: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub total_amount: Option<Option<Number>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub currency: Option<Option<String>>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogItem {
    /// Practice allowed to see this entry, including a shared entry.
    pub visible_to: String,
    pub organisation_id: Option<String>,
    pub id: String,
    pub name: String,
    pub kind: String,
    pub description: Option<String>,
    #[serde(flatten)]
    pub details: CatalogDetails,
}
#[derive(Deserialize)]
pub enum Rows {
    Inventory(Inventory),
    Templates(Vec<Template>),
    Tasks(Vec<Task>),
    Documents(Vec<Document>),
    Catalog(Vec<CatalogItem>),
}

pub enum Failure {
    Forbidden,
    Internal,
    /// Only messages approved for display may be returned here.
    Service {
        status: u16,
        message: String,
    },
}
pub trait Store {
    fn membership(&self) -> Option<Membership>;
    /// Enforce current access and the complete filter together on every read.
    fn read(&mut self, plan: &Plan<'_>) -> Result<Rows, Failure>;
    /// UTC with millisecond precision, sampled for each catalog result.
    fn now(&mut self) -> String;
}

pub use crate::availability_api::Response;

fn response(status: u16, body: impl Serialize) -> Response {
    Response {
        status,
        body: json!(body),
    }
}
fn message(status: u16, text: &str) -> Response {
    response(status, json!({"message":text}))
}
fn failed(err: Failure) -> Response {
    match err {
        Failure::Service {
            status,
            message: text,
        } if (400..=599).contains(&status) => message(status, &text),
        Failure::Forbidden => message(403, "Forbidden – insufficient permissions"),
        _ => message(500, "Internal Server Error"),
    }
}

fn trim(s: &str) -> &str {
    s.trim_matches(yc_shared::ecma_whitespace)
}
#[derive(Serialize)]
struct Issue {
    path: &'static str,
    message: String,
}
fn wrong(value: &Value, expected: &str) -> String {
    let received = match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    };
    format!("Invalid input: expected {expected}, received {received}")
}
fn text<'a>(obj: &'a Value, path: &'static str, issues: &mut Vec<Issue>) -> Option<&'a str> {
    match obj.get(path)? {
        Value::String(s) => Some(trim(s)),
        v => {
            issues.push(Issue {
                path,
                message: wrong(v, "string"),
            });
            None
        }
    }
}
fn coerce(value: &Value) -> Option<f64> {
    let mut v = value;
    while let Value::Array(values) = v {
        match values.as_slice() {
            [] => return Some(0.0),
            [only] => v = only,
            _ => return None,
        }
    }
    match v {
        Value::Null => Some(0.0),
        Value::Bool(b) if value.is_boolean() => Some(f64::from(*b)),
        Value::String(s) => yc_shared::ecma_number(s),
        _ => v.as_f64(),
    }
}
fn positive(obj: &Value, path: &'static str, default: u64, issues: &mut Vec<Issue>) -> u64 {
    let Some(value) = obj.get(path) else {
        return default;
    };
    let message = match coerce(value) {
        None => "Invalid input: expected number, received NaN",
        Some(f64::NEG_INFINITY) => "Invalid input: expected number, received -Infinity",
        Some(f64::INFINITY) => "Invalid input: expected number, received Infinity",
        Some(n) if n.fract() != 0.0 => "Invalid input: expected int, received number",
        Some(n) if n > 9007199254740991.0 => "Too big: expected int to be <=9007199254740991",
        Some(n) if n < -9007199254740991.0 => "Too small: expected int to be >=-9007199254740991",
        Some(n) if n <= 0.0 => "Too small: expected number to be >0",
        Some(n) => return n as u64,
    };
    issues.push(Issue {
        path,
        message: message.into(),
    });
    default
}
#[derive(Clone, Copy)]
struct Page {
    page: u64,
    size: u64,
}
impl Page {
    fn slice<T>(self, items: &[T]) -> &[T] {
        let start = (self.page - 1)
            .saturating_mul(self.size)
            .min(items.len() as u64);
        let end = start.saturating_add(self.size).min(items.len() as u64);
        &items[start as usize..end as usize]
    }
}
#[derive(Serialize)]
struct Invalid {
    message: &'static str,
    issues: Vec<Issue>,
}
fn parse(route: Route, query: &Value) -> Result<(Filter<'_>, Page), Invalid> {
    let mut error = Invalid {
        message: "Invalid search query.",
        issues: Vec::new(),
    };
    if !query.is_object() {
        error.issues.push(Issue {
            path: "",
            message: wrong(query, "object"),
        });
        return Err(error);
    }
    let issues = &mut error.issues;
    let filter = if matches!(route, Route::InventoryItems | Route::Medications) {
        let search = text(query, "search", issues);
        let category = text(query, "category", issues);
        let sub_category = text(query, "subCategory", issues);
        let status = match query.get("status") {
            None => Status::Active,
            Some(v) => match v.as_str() {
                Some("ACTIVE") => Status::Active,
                Some("HIDDEN") => Status::Hidden,
                Some("DELETED") => Status::Deleted,
                _ => {
                    issues.push(Issue {
                        path: "status",
                        message: r#"Invalid option: expected one of "ACTIVE"|"HIDDEN"|"DELETED""#
                            .into(),
                    });
                    Status::Active
                }
            },
        };
        Filter::Inventory(InventoryFilter {
            search,
            category,
            sub_category,
            status,
        })
    } else {
        Filter::Text(text(query, "q", issues))
    };
    let page = Page {
        page: positive(query, "page", 1, issues),
        size: positive(query, "pageSize", 25, issues),
    };
    if issues.is_empty() {
        Ok((filter, page))
    } else {
        Err(error)
    }
}

fn validate(condition: bool) -> Result<(), Failure> {
    condition.then_some(()).ok_or(Failure::Internal)
}
fn authorize(condition: bool) -> Result<(), Failure> {
    condition.then_some(()).ok_or(Failure::Forbidden)
}
fn timestamp(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 24
        || !b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b'T',
            13 | 16 => *c == b':',
            19 => *c == b'.',
            23 => *c == b'Z',
            _ => c.is_ascii_digit(),
        })
    {
        return false;
    }
    let pair = |i: usize| u16::from(b[i] - b'0') * 10 + u16::from(b[i + 1] - b'0');
    let year = pair(0) * 100 + pair(2);
    let last = match pair(5) {
        2 if year.is_multiple_of(400) || (year.is_multiple_of(4) && !year.is_multiple_of(100)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return false,
    };
    (1..=last).contains(&pair(8)) && pair(11) < 24 && pair(14) < 60 && pair(17) < 60
}
fn distinct<'a>(ids: &mut BTreeSet<&'a str>, id: &'a str) -> bool {
    !trim(id).is_empty() && ids.insert(id)
}
fn medication(row: &InventoryItem) -> bool {
    row.item_type.as_deref() == Some("MEDICAL")
        || row.prescription_required
        || row
            .category
            .as_ref()
            .is_some_and(|s| s.to_lowercase().contains("medication"))
}
fn inventory(
    plan: &Plan<'_>,
    filter: &InventoryFilter<'_>,
    rows: Inventory,
    page: Page,
) -> Result<Response, Failure> {
    let mut items = match rows {
        Inventory::List(items) | Inventory::Page { items } => items,
    };
    let org = &plan.member.organisation_id;
    let mut ids = BTreeSet::new();
    for row in &mut items {
        authorize(&row.organisation_id == org)?;
        validate(
            distinct(&mut ids, &row.id)
                && !trim(&row.name).is_empty()
                && row.status.is_none_or(|s| s == filter.status)
                && row
                    .nearest_expiry_date
                    .as_ref()
                    .and_then(Expiry::as_date)
                    .is_none_or(timestamp),
        )?;
        let mut batches = BTreeSet::new();
        for batch in &row.batches {
            authorize(
                batch.item_id.as_ref().is_none_or(|id| id == &row.id)
                    && batch.organisation_id.as_ref().is_none_or(|id| id == org),
            )?;
            validate(
                distinct(&mut batches, &batch.id)
                    && batch
                        .expiry_date
                        .as_ref()
                        .and_then(Expiry::as_date)
                        .is_none_or(timestamp),
            )?;
        }
        if row.stock_unit_type.is_none() {
            row.stock_unit_type.clone_from(&row.unit_of_measure)
        }
    }
    if plan.route == Route::Medications {
        items.retain(medication)
    }
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct InventoryPage<'a> {
        items: &'a [InventoryItem],
        page: u64,
        page_size: u64,
        total: usize,
    }
    Ok(response(
        200,
        InventoryPage {
            items: page.slice(&items),
            page: page.page,
            page_size: page.size,
            total: items.len(),
        },
    ))
}

#[derive(Serialize)]
#[serde(untagged)]
enum Details {
    Template(TemplateDetails),
    Task(TaskDetails),
    Document(DocumentDetails),
    Catalog(CatalogDetails),
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    id: String,
    scope: &'static str,
    label: String,
    description: Option<String>,
    kind: Option<String>,
    updated_at: String,
    metadata: Details,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SearchPage<'a> {
    query: Option<&'a str>,
    page: u64,
    page_size: u64,
    total: usize,
    items: &'a [Item],
}
fn catalog(
    store: &mut impl Store,
    plan: &Plan<'_>,
    rows: Vec<CatalogItem>,
) -> Result<Vec<Item>, Failure> {
    validate(rows.len() <= CATALOG_LIMIT)?;
    let mut items = Vec::new();
    for r in rows {
        let org = &plan.member.organisation_id;
        authorize(&r.visible_to == org && r.organisation_id.as_ref().is_none_or(|id| id == org))?;
        validate(r.details.status.as_ref().and_then(|s| s.as_deref()) != Some("ARCHIVED"))?;
        let scope = match (plan.route, r.kind.as_str()) {
            (Route::Services, "PACKAGE") => continue,
            (Route::Services, "CONSULTATION" | "PROCEDURE" | "LAB" | "LAB_TEST" | "DIAGNOSTIC") => {
                "SERVICE"
            }
            (Route::Packages, "PACKAGE") => "PACKAGE",
            _ => return Err(Failure::Internal),
        };
        items.push(Item {
            id: r.id,
            scope,
            label: r.name,
            description: r.description,
            kind: Some(r.kind),
            updated_at: store.now(),
            metadata: Details::Catalog(r.details),
        });
    }
    Ok(items)
}
fn project(
    store: &mut impl Store,
    plan: &Plan<'_>,
    page: Page,
    rows: Rows,
) -> Result<Response, Failure> {
    let member = plan.member;
    let query = match &plan.filter {
        Filter::Inventory(filter) => {
            return match rows {
                Rows::Inventory(results) => inventory(plan, filter, results, page),
                _ => Err(Failure::Internal),
            };
        }
        Filter::Text(q) => *q,
    };
    let mut items = Vec::new();
    match (plan.route, rows) {
        (Route::Templates, Rows::Templates(rows)) => {
            for row in rows {
                let r = row.record;
                let visible = match row.details.ownership.as_str() {
                    "ORG_TEMPLATE" => true,
                    "USER_TEMPLATE" => row.owner_user_id.as_ref() == Some(&member.user_id),
                    _ => false,
                };
                authorize(r.organisation_id == member.organisation_id && visible)?;
                items.push(Item {
                    id: r.id,
                    scope: "TEMPLATE",
                    label: r.name,
                    description: r.description,
                    kind: row.kind,
                    updated_at: r.updated_at,
                    metadata: Details::Template(row.details),
                });
            }
        }
        (Route::Tasks, Rows::Tasks(rows)) => {
            for row in rows {
                let r = row.record;
                authorize(r.organisation_id == member.organisation_id)?;
                items.push(Item {
                    id: r.id,
                    scope: "TASK",
                    label: r.name,
                    description: r.description.or(row.additional_notes),
                    kind: row.category,
                    updated_at: r.updated_at,
                    metadata: Details::Task(row.details),
                });
            }
        }
        (Route::Documents, Rows::Documents(rows)) => {
            for r in rows {
                authorize(
                    r.pms_visible
                        && r.link.status == "ACTIVE"
                        && r.link.organisation_id == member.organisation_id
                        && !trim(&r.details.patient_id).is_empty()
                        && r.link.patient_id == r.details.patient_id,
                )?;
                items.push(Item {
                    id: r.id,
                    scope: "DOCUMENT",
                    label: r.title,
                    description: r.category,
                    kind: r.subcategory.or(r.visit_type),
                    updated_at: r.updated_at,
                    metadata: Details::Document(r.details),
                });
            }
        }
        (Route::Services | Route::Packages, Rows::Catalog(rows)) => {
            items = catalog(store, plan, rows)?
        }
        _ => return Err(Failure::Internal),
    }
    let mut ids = BTreeSet::new();
    for item in &items {
        validate(
            distinct(&mut ids, &item.id)
                && !trim(&item.label).is_empty()
                && timestamp(&item.updated_at),
        )?;
    }
    if !matches!(plan.route, Route::Services | Route::Packages) {
        validate(
            items
                .windows(2)
                .all(|pair| pair[0].updated_at >= pair[1].updated_at),
        )?;
    }
    Ok(response(
        200,
        SearchPage {
            query,
            page: page.page,
            page_size: page.size,
            total: items.len(),
            items: page.slice(&items),
        },
    ))
}

/// Search a decoded GET path using the current session's practice and permissions.
pub fn get(store: &mut impl Store, path: &str, query: &Value) -> Response {
    let Some((org, route)) = Route::parse(path) else {
        return message(404, "Not found");
    };
    let Some(member) = store.membership() else {
        return message(401, "User not authenticated.");
    };
    if trim(&member.user_id).is_empty() {
        return message(401, "User not authenticated.");
    }
    if !member.active || trim(org).is_empty() || org != member.organisation_id {
        return message(403, "You are not associated with this organisation");
    }
    if !member.permissions.iter().any(|p| p == route.permission()) {
        return failed(Failure::Forbidden);
    }
    let (filter, page) = match parse(route, query) {
        Ok(parsed) => parsed,
        Err(e) => return response(400, e),
    };
    let plan = Plan {
        route,
        member: &member,
        filter,
    };
    let result = store
        .read(&plan)
        .and_then(|rows| project(store, &plan, page, rows));
    if store.membership().as_ref() != Some(&member) {
        return failed(Failure::Forbidden);
    }
    result.unwrap_or_else(failed)
}
