//! Read and edit a practice's services, packages and prices.
use super::{Catalog, Component, Conflict, Inventory, Product};
use postgres::{Transaction, error::SqlState};
use serde_json::{Value as V, json};
use uuid::Uuid;
use yc_shared::ecma_whitespace;

#[derive(Debug)]
pub struct Error {
    pub status: u16,
    pub message: String,
    pub code: Option<&'static str>,
    pub details: Option<Box<V>>,
    pub sqlstate: Option<SqlState>,
}
type Result<T> = std::result::Result<T, Error>;
impl Error {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            code: None,
            details: None,
            sqlstate: None,
        }
    }
    fn missing() -> Self {
        Self::new(404, "Product not found.")
    }
    /// Whether the whole edit can be retried.
    pub fn retryable(&self) -> bool {
        matches!(
            self.sqlstate,
            Some(SqlState::T_R_SERIALIZATION_FAILURE | SqlState::T_R_DEADLOCK_DETECTED)
        )
    }
}
impl From<postgres::Error> for Error {
    fn from(e: postgres::Error) -> Self {
        Self {
            sqlstate: e.code().cloned(),
            ..Self::new(500, "Catalog storage failure.")
        }
    }
}
impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self::new(500, "Invalid catalog graph.")
    }
}
impl From<Conflict> for Error {
    fn from(e: Conflict) -> Self {
        let status = e.status();
        Self {
            code: Some(e.code),
            details: e.details.map(Box::new),
            ..Self::new(status, e.message)
        }
    }
}
fn bad(msg: impl Into<String>) -> Error {
    Error::new(400, msg)
}
fn required(v: &str, field: &str) -> Result<String> {
    let v = v.trim_matches(ecma_whitespace);
    if v.is_empty() {
        return Err(bad(format!("{field} is required.")));
    }
    if v.contains('$') {
        return Err(bad(format!("Invalid {field}.")));
    }
    Ok(v.into())
}
fn optional(v: &V) -> Result<Option<&str>> {
    if v.is_null() {
        return Ok(None);
    }
    let s = v
        .as_str()
        .ok_or_else(|| bad("Invalid string value."))?
        .trim_matches(ecma_whitespace);
    Ok((!s.is_empty()).then_some(s))
}
fn valid_int(v: &V, min: i32) -> bool {
    v.as_f64()
        .is_some_and(|n| n.fract() == 0.0 && n >= min as f64 && n <= i32::MAX as f64)
}
fn percent(v: &V) -> bool {
    v.is_null() || v.as_f64().is_some_and(|n| (0.0..=100.0).contains(&n))
}
fn validate(input: &V) -> Result<()> {
    let b = &input["bookable"];
    if !b.is_null() {
        if !valid_int(&b["durationMinutes"], 1) {
            return Err(bad("Bookable durationMinutes must be a positive integer."));
        }
        if b["supportsOutpatient"] == false && b["supportsInpatient"] != true {
            return Err(bad(
                "Bookable products must support at least one appointment kind.",
            ));
        }
    }
    let p = &input["price"];
    if !p.is_null() {
        if p["unitPrice"].as_f64().is_none_or(|n| n < 0.) {
            return Err(bad("Price unitPrice cannot be negative."));
        }
        for k in ["defaultDiscountPercent", "maxDiscountPercent"] {
            if !percent(&p[k]) {
                return Err(bad(format!("{k} must be between 0 and 100.")));
            }
        }
        if let (Some(d), Some(m)) = (
            p["defaultDiscountPercent"].as_f64(),
            p["maxDiscountPercent"].as_f64(),
        ) && d > m
        {
            return Err(bad(
                "defaultDiscountPercent cannot exceed maxDiscountPercent.",
            ));
        }
    }
    let s = &input["package"];
    if !s.is_null()
        && (!s.is_object()
            || !percent(&s["additionalDiscountPercent"])
            || ["leadCount", "supportCount"]
                .iter()
                .any(|k| !s[*k].is_null() && !valid_int(&s[*k], 0)))
    {
        return Err(bad("Invalid package summary."));
    }
    if !input.is_object()
        || [
            &input["isActive"],
            &b["supportsOutpatient"],
            &b["supportsInpatient"],
        ]
        .iter()
        .any(|v| !v.is_null() && !v.is_boolean())
        || (!p["currency"].is_null() && !p["currency"].is_string())
    {
        return Err(bad("Invalid catalog input."));
    }
    Ok(())
}

fn normalize_items(items: &mut [V]) -> Result<Vec<Component>> {
    let mut components = Vec::new();
    for (i, item) in items.iter_mut().enumerate() {
        let path = format!("packageItems[{i}]");
        let id = required(
            item["childProductItemId"].as_str().unwrap_or_default(),
            &format!("{path}.childProductItemId"),
        )?;
        if !valid_int(&item["quantity"], 1) {
            return Err(bad(format!("{path}.quantity must be a positive integer.")));
        }
        let mode = item["pricingMode"].as_str();
        if mode == Some("OVERRIDE_PRICE") && item["overridePrice"].as_f64().is_none_or(|n| n < 0.) {
            return Err(bad(format!(
                "{path}.overridePrice is required for OVERRIDE_PRICE."
            )));
        }
        if !percent(&item["discountPercent"]) {
            return Err(bad(format!(
                "{path}.discountPercent must be between 0 and 100."
            )));
        }
        if !matches!(
            mode,
            Some("INCLUDED" | "INHERITED_PRICE" | "OVERRIDE_PRICE")
        ) || (!item["sortOrder"].is_null() && !valid_int(&item["sortOrder"], 0))
            || (!item["isOptional"].is_null() && !item["isOptional"].is_boolean())
            || (!item["overridePrice"].is_null() && !item["overridePrice"].is_number())
        {
            return Err(bad(format!("Invalid {path}.")));
        }
        item["childProductItemId"] = json!(id);
        item["id"] = json!(new_id());
        components.push(Component {
            child_product_item_id: id,
            discount_percent: item["discountPercent"].as_f64(),
        });
    }
    Ok(components)
}

// Check every parent package affected by the new selection.
fn check_graph(
    tx: &mut Transaction<'_>,
    org: &str,
    current: Option<&str>,
    items: &mut [V],
    components: &[Component],
) -> Result<()> {
    let row = tx.query_one(
        GRAPH,
        &[
            &org,
            &components
                .iter()
                .map(|c| c.child_product_item_id.as_str())
                .collect::<Vec<_>>(),
        ],
    )?;
    let products: Vec<Product> = serde_json::from_value(row.get(0))?;
    let inventory: Vec<Inventory> = serde_json::from_value(row.get(1))?;
    let graph = Catalog::new(org, &products, &inventory);
    graph.validate_composition(current, components)?;
    for (item, c) in items.iter_mut().zip(components) {
        let id = c.child_product_item_id.as_str();
        item["inventoryItemId"] = V::Null;
        if graph.inventory.contains_key(id) {
            // A component must refer to a single item.
            if graph.products.contains_key(id) {
                return Err(Conflict::unavailable(Some(id)).into());
            }
            item["inventoryItemId"] = json!(id);
            item["childProductItemId"] = V::Null;
        }
    }
    Ok(())
}
fn new_id() -> String {
    Uuid::new_v4().to_string()
}

fn resolve_code(
    tx: &mut Transaction<'_>,
    org: &str,
    kind: &str,
    requested: Option<&str>,
    current: Option<&str>,
) -> Result<String> {
    let prefix = match kind {
        "CONSULTATION" => "CS",
        "PROCEDURE" => "PR",
        "DIAGNOSTIC" => "DX",
        "MEDICATION" => "MD",
        "INVENTORY_ITEM" => "IV",
        "LAB_TEST" => "LB",
        "PACKAGE" => "PK",
        _ => return Err(bad("Invalid product kind.")),
    };
    let code = if let Some(code) = requested {
        code.to_owned()
    } else {
        let pattern = format!("^{prefix}-[0-9]+$");
        let row = tx.query_one(NEXT_CODE, &[&org, &pattern])?;
        let n: String = row.get(0);
        format!("{prefix}-{n:0>4}")
    };
    if tx
        .query_opt(CODE_EXISTS, &[&org, &code, &current])?
        .is_some()
    {
        return Err(Error {
            code: Some("DUPLICATE_CATALOG_CODE"),
            details: Some(Box::new(json!({"code":code}))),
            ..Error::new(409, "Catalog code already exists in this organisation.")
        });
    }
    Ok(code)
}

fn read(tx: &mut Transaction<'_>, org: &str, id: &str) -> Result<V> {
    read_view(tx, org, id, false)
}

fn read_view(tx: &mut Transaction<'_>, org: &str, id: &str, package_detail: bool) -> Result<V> {
    let row = tx
        .query_opt(PRODUCT_VIEW, &[&org, &id])?
        .ok_or_else(Error::missing)?;
    finish_view(row.get(0), package_detail)
}

pub(crate) fn finish_view(mut view: V, package_detail: bool) -> Result<V> {
    if package_detail && view["kind"] != "PACKAGE" {
        return Err(Error::missing());
    }
    if !view["package"].is_null() {
        let mut gross = 0.;
        let mut discounts = 0.;
        let items = view["packageItems"].as_array_mut().unwrap();
        for item in items.iter_mut() {
            let fields = item.as_object_mut().unwrap();
            if fields.remove("valid") != Some(V::Bool(true)) {
                return Err(Conflict::unavailable(None).into());
            }
            let unit = fields.remove("unit").unwrap();
            if package_detail {
                item["unitPrice"] = unit.clone();
            }
            let amount = unit.as_f64().unwrap_or(f64::NAN) * item["quantity"].as_f64().unwrap();
            let discount = amount * (item["discountPercent"].as_f64().unwrap_or(f64::NAN) / 100.);
            gross += amount;
            discounts += discount;
            item["grossAmount"] = json!(amount);
            item["discountAmount"] = json!(discount);
            item["finalAmount"] = json!(amount - discount);
        }
        let count = items.len();
        let s = &mut view["package"];
        let extra = (gross - discounts)
            * (s["additionalDiscountPercent"].as_f64().unwrap_or(f64::NAN) / 100.);
        let total = gross - discounts - extra;
        if !total.is_finite() {
            return Err(bad("Invalid package amounts."));
        }
        s["grossAmount"] = json!(gross);
        s["itemDiscountAmount"] = json!(discounts);
        s["additionalDiscountAmount"] = json!(extra);
        s["finalAmount"] = json!(total);
        s["breakdownItemCount"] = json!(count);
    }
    Ok(view)
}

fn price_and_booking(tx: &mut Transaction<'_>, id: &str, input: &V) -> Result<()> {
    if let Some(price) = input.get("price") {
        tx.execute(WRITE_PRICE, &[&id, price, &new_id()])?;
    }
    if let Some(b) = input.get("bookable") {
        tx.execute(WRITE_BOOKING, &[&id, b, &new_id()])?;
    }
    Ok(())
}

fn package(
    tx: &mut Transaction<'_>,
    id: &str,
    kind: &str,
    summary: Option<&V>,
    items: Option<Vec<V>>,
) -> Result<()> {
    if kind != "PACKAGE" {
        tx.execute(
            r#"DELETE FROM "ProductPackage" WHERE "productItemId"=$1"#,
            &[&id],
        )?;
        return Ok(());
    }
    let key: String = tx
        .query_one(UPSERT_PACKAGE, &[&new_id(), &id, &summary])?
        .get(0);
    if let Some(items) = items {
        tx.execute(
            r#"DELETE FROM "ProductPackageItem" WHERE "packageId"=$1"#,
            &[&key],
        )?;
        tx.execute(INSERT_COMPONENTS, &[&key, &V::Array(items)])?;
    }
    Ok(())
}

fn write(tx: &mut Transaction<'_>, org: &str, current: Option<&str>, input: &V) -> Result<V> {
    if input.get("organisationId").is_some_and(|o| o != org) {
        return Err(bad("Invalid organisationId."));
    }
    let existing = match current {
        Some(id) => read(tx, org, id)?,
        None => V::Null,
    };
    if current.is_some()
        && !input["expectedVersion"].is_null()
        && input["expectedVersion"].as_f64() != existing["version"].as_f64()
    {
        return Err(Error {
            code: Some("VERSION_CONFLICT"),
            details: Some(Box::new(
                json!({"expectedVersion":input["expectedVersion"],"currentVersion":existing["version"]}),
            )),
            ..Error::new(409, "Catalog item has changed since it was last loaded.")
        });
    }
    let kind = input
        .get("kind")
        .unwrap_or(&existing["kind"])
        .as_str()
        .unwrap_or_default();
    let name = if input["name"].is_null() && current.is_some() {
        existing["name"].as_str().unwrap().to_owned()
    } else {
        required(input["name"].as_str().unwrap_or_default(), "name")?
    };
    // Omit the list to keep a package's current components.
    let mut items = match input.get("packageItems") {
        None | Some(V::Null) => None,
        Some(V::Array(v)) => Some(v.clone()),
        _ => return Err(bad("Invalid packageItems.")),
    };
    let components = normalize_items(items.as_deref_mut().unwrap_or_default())?;
    let prior = existing["packageItems"].as_array();
    if kind == "PACKAGE"
        && items.is_none()
        && (prior.is_none_or(Vec::is_empty) || input.get("packageItems").is_some())
    {
        return Err(bad("Package products must include packageItems."));
    }
    if kind != "PACKAGE" && items.as_ref().or(prior).is_some_and(|v| !v.is_empty()) {
        return Err(bad(
            "Only products with kind PACKAGE can define package items.",
        ));
    }
    validate(input)?;
    let field = |k: &str| match input.get(k) {
        Some(value) => optional(value),
        None => Ok(existing[k].as_str()),
    };
    let speciality = field("specialityId")?;
    if let Some(s) = speciality
        && tx
            .query_opt(
                r#"SELECT id FROM "Speciality" WHERE "organisationId"=$1 AND id=$2"#,
                &[&org, &s],
            )?
            .is_none()
    {
        return Err(Error {
            code: Some("NOT_FOUND"),
            ..Error::new(404, "Speciality not found for the organisation.")
        });
    }
    if kind == "PACKAGE"
        && let Some(v) = &mut items
    {
        check_graph(tx, org, current, v, &components)?
    }
    let requested = if !input["kind"].is_null() && existing["kind"] != kind {
        optional(&input["code"])?
    } else {
        field("code")?
    };
    let code = resolve_code(tx, org, kind, requested, current)?;
    let id = current.map_or_else(new_id, str::to_owned);
    let active = input["isActive"]
        .as_bool()
        .or_else(|| existing["isActive"].as_bool())
        .unwrap_or(true);
    let description = field("description")?;
    let legacy = field("legacyServiceId")?;
    let args: [&(dyn postgres::types::ToSql + Sync); 9] = [
        &id,
        &org,
        &name,
        &description,
        &code,
        &kind,
        &speciality,
        &legacy,
        &active,
    ];
    if current.is_some() {
        let version = existing["version"].as_i64().unwrap() as i32;
        let mut params = args.to_vec();
        params.push(&version);
        tx.query_one(UPDATE_PRODUCT, &params)?;
    } else {
        tx.execute(INSERT_PRODUCT, &args)?;
    }
    price_and_booking(tx, &id, input)?;
    package(tx, &id, kind, input.get("package"), items)?;
    read(tx, org, &id)
}

/// A failed edit leaves earlier successful edits intact.
pub struct Store<'a, 'c> {
    tx: &'a mut Transaction<'c>,
    org: String,
}
impl<'a, 'c> Store<'a, 'c> {
    /// Open the catalog for the selected practice.
    pub fn new(tx: &'a mut Transaction<'c>, organisation_id: &str) -> Result<Self> {
        let org = required(organisation_id, "organisationId")?;
        let isolation: String = tx.query_one("SHOW transaction_isolation", &[])?.get(0);
        if isolation != "serializable" {
            return Err(Error::new(
                500,
                "Serializable catalog transaction required.",
            ));
        }
        Ok(Self { tx, org })
    }
    pub fn get_product_by_id(&mut self, id: &str) -> Result<V> {
        read(self.tx, &self.org, &required(id, "productId")?)
    }
    pub(super) fn get_package_by_id(&mut self, id: &str) -> Result<V> {
        read_view(self.tx, &self.org, &required(id, "productId")?, true).map_err(|e| {
            if e.status == 404 {
                Error::new(404, "Package not found.")
            } else {
                e
            }
        })
    }
    /// Create a service or package for this practice.
    pub fn create_product(&mut self, input: &V) -> Result<V> {
        self.save(None, input)
    }
    /// Omitted fields preserve stored values. Explicit null clears price and booking,
    /// resets package summary defaults, or regenerates a code.
    pub fn update_product(&mut self, id: &str, input: &V) -> Result<V> {
        self.save(Some(&required(id, "productId")?), input)
    }
    fn save(&mut self, id: Option<&str>, input: &V) -> Result<V> {
        let mut savepoint = self.tx.transaction()?;
        let view = write(&mut savepoint, &self.org, id, input)?;
        savepoint.commit()?;
        Ok(view)
    }
}

const GRAPH: &str = r#"
    SELECT
    (SELECT coalesce(jsonb_agg(jsonb_build_object(
    'id', p.id, 'organisationId', p."organisationId", 'kind', p.kind, 'isActive', p."isActive",
    'prices', coalesce((SELECT jsonb_agg(jsonb_build_object('isDefault', r."isDefault",
        'maxDiscountPercent', r."maxDiscountPercent") ORDER BY r."isDefault" DESC, r.id)
FROM "ProductPrice" r WHERE r."productItemId"=p.id), '[]'),
    'package', jsonb_build_object('items',
        coalesce((SELECT jsonb_agg(jsonb_build_object('childProductItemId', i."childProductItemId"))
FROM "ProductPackage" k JOIN "ProductPackageItem" i ON k.id=i."packageId" WHERE
        k."productItemId"=p.id), '[]')))), '[]')
FROM "ProductItem" p WHERE p."organisationId"=$1),
    (SELECT coalesce(jsonb_agg(jsonb_build_object('id', id, 'organisationId', "organisationId", 'status',
        status)), '[]')
FROM "InventoryItem" WHERE "organisationId"=$1 AND id=ANY($2))
"#;

const NEXT_CODE: &str = r#"
SELECT (coalesce(max(substring(code from 4)::numeric),
        0)+1)::text FROM "ProductItem" WHERE "organisationId"=$1 AND code ~ $2
"#;

const CODE_EXISTS: &str = r#"
SELECT 1 FROM "ProductItem" WHERE "organisationId"=$1 AND code=$2 AND id IS DISTINCT FROM $3 LIMIT 1
"#;

macro_rules! product_view {
    ($selection:literal) => {
        concat!(r#"
SELECT jsonb_build_object(
    'id', p.id, 'version', p.version, 'organisationId', p."organisationId", 'name', p.name,
    'kind', p.kind, 'description', p.description, 'code', p.code, 'specialityId', p."specialityId",
    'legacyServiceId', p."legacyServiceId", 'isActive', p."isActive",
    'defaultPrice', (SELECT jsonb_build_object('unitPrice', r."unitPrice", 'currency', r.currency,
    'defaultDiscountPercent', r."defaultDiscountPercent", 'maxDiscountPercent', r."maxDiscountPercent",
        'isDefault', r."isDefault")
FROM "ProductPrice" r WHERE r."productItemId"=p.id ORDER BY r."isDefault" DESC, r.id LIMIT 1),
    'bookable', (SELECT jsonb_build_object('durationMinutes', b."durationMinutes", 'supportsInpatient',
        b."supportsInpatient", 'supportsOutpatient', b."supportsOutpatient")
FROM "ProductBookable" b WHERE b."productItemId"=p.id),
    'package', CASE WHEN k.id IS NOT NULL THEN jsonb_build_object('leadCount', k."leadCount",
        'supportCount', k."supportCount", 'additionalDiscountPercent', k."additionalDiscountPercent") END,
    'packageItems', coalesce((SELECT jsonb_agg(jsonb_build_object(
    'id', i.id, 'childProductItemId', coalesce(c.id, v.id), 'childProductName', coalesce(c.name, v.name),
    'childProductKind', coalesce(c.kind::text, 'INVENTORY_ITEM'), 'childProductCode', coalesce(c.code, v.sku),
    'quantity', i.quantity, 'pricingMode', i."pricingMode", 'overridePrice', i."overridePrice",
    'discountPercent', CASE WHEN i."pricingMode"='INCLUDED' THEN 0 ELSE coalesce(i."discountPercent",
        r."defaultDiscountPercent", 0) END,
    'sortOrder', i."sortOrder", 'isOptional', i."isOptional", 'currency', coalesce(r.currency, v.currency),
    'unit', CASE i."pricingMode" WHEN 'INCLUDED' THEN 0 WHEN 'OVERRIDE_PRICE' THEN
        coalesce(i."overridePrice", 0) ELSE coalesce(r."unitPrice", v."sellingPrice", 0) END,
    'valid', num_nonnulls(i."childProductItemId", i."inventoryItemId")=1 AND num_nonnulls(c.id, v.id)=1)
ORDER BY i."sortOrder", i."createdAt", i.id)
FROM "ProductPackageItem" i
LEFT JOIN "ProductItem" c ON c.id=i."childProductItemId" AND c."organisationId"=p."organisationId"
LEFT JOIN "InventoryItem" v ON v.id=i."inventoryItemId" AND v."organisationId"=p."organisationId"
LEFT JOIN LATERAL (SELECT * FROM "ProductPrice" WHERE "productItemId"=c.id ORDER BY "isDefault" DESC,
        id LIMIT 1) r ON true
WHERE i."packageId"=k.id), '[]')) AS product
FROM "ProductItem" p LEFT JOIN "ProductPackage" k ON k."productItemId"=p.id AND p.kind='PACKAGE'
WHERE p."organisationId"=$1 AND "#, $selection)
    };
}
const PRODUCT_VIEW: &str = product_view!("p.id=$2");

pub(crate) const SEARCH_PRODUCTS: &str = product_view!(
    r#"
    p."isActive" AND CASE WHEN $2 THEN p.kind='PACKAGE'
        ELSE p.kind IN ('CONSULTATION','PROCEDURE','LAB_TEST','DIAGNOSTIC') END
    AND (p.name ILIKE $3 OR p.code ILIKE $3 OR p.description ILIKE $3)
    ORDER BY p.name ASC LIMIT $4
"#
);

const WRITE_PRICE: &str = r#"
WITH chosen AS (SELECT id FROM "ProductPrice" WHERE "productItemId"=$1 AND "isDefault" ORDER BY id
        LIMIT 1),
    cleared AS (DELETE FROM "ProductPrice" WHERE id IN (SELECT id FROM chosen) AND $2::jsonb='null')
INSERT INTO "ProductPrice" (id, "productItemId", "unitPrice", currency, "defaultDiscountPercent",
        "maxDiscountPercent", "updatedAt")
SELECT coalesce((SELECT id FROM chosen), $3), $1, ($2->>'unitPrice')::float8, $2->>'currency',
        ($2->>'defaultDiscountPercent')::float8, ($2->>'maxDiscountPercent')::float8, now()
WHERE $2<>'null'
ON CONFLICT(id) DO UPDATE SET "unitPrice"=excluded."unitPrice", currency=excluded.currency,
        "defaultDiscountPercent"=excluded."defaultDiscountPercent",
        "maxDiscountPercent"=excluded."maxDiscountPercent", "updatedAt"=now()
WHERE "ProductPrice"."productItemId"=$1
"#;

const WRITE_BOOKING: &str = r#"
WITH cleared AS (DELETE FROM "ProductBookable" WHERE "productItemId"=$1 AND $2::jsonb='null')
INSERT INTO "ProductBookable" (id, "productItemId", "durationMinutes", "supportsOutpatient",
        "supportsInpatient", "updatedAt")
SELECT $3, $1, ($2->'durationMinutes')::int, coalesce(($2->>'supportsOutpatient')::bool, true),
        coalesce(($2->>'supportsInpatient')::bool, false), now()
WHERE $2<>'null'
ON CONFLICT("productItemId") DO UPDATE SET "durationMinutes"=excluded."durationMinutes",
        "supportsOutpatient"=excluded."supportsOutpatient", "supportsInpatient"=excluded."supportsInpatient",
        "updatedAt"=now()
"#;

const UPSERT_PACKAGE: &str = r#"
INSERT INTO "ProductPackage" (id, "productItemId", "leadCount", "supportCount",
        "additionalDiscountPercent", "updatedAt")
VALUES($1, $2, coalesce(($3::jsonb->>'leadCount')::numeric::int, 1),
        coalesce(($3->>'supportCount')::numeric::int, 0),
    coalesce(($3->>'additionalDiscountPercent')::float8, 0), now())
ON CONFLICT ("productItemId") DO UPDATE SET
    "leadCount"=CASE WHEN $3 IS NULL THEN "ProductPackage"."leadCount" ELSE excluded."leadCount" END,
    "supportCount"=CASE WHEN $3 IS NULL THEN "ProductPackage"."supportCount" ELSE excluded."supportCount" END,
    "additionalDiscountPercent"=CASE WHEN $3 IS NULL THEN "ProductPackage"."additionalDiscountPercent"
        ELSE excluded."additionalDiscountPercent" END,
    "updatedAt"=CASE WHEN $3 IS NULL THEN "ProductPackage"."updatedAt" ELSE now() END RETURNING id
"#;

const INSERT_COMPONENTS: &str = r#"
INSERT INTO "ProductPackageItem" (id, "packageId", "childProductItemId", "inventoryItemId", quantity,
        "pricingMode", "overridePrice", "discountPercent", "sortOrder", "isOptional", "updatedAt")
SELECT x->>'id', $1, x->>'childProductItemId', x->>'inventoryItemId', (x->'quantity')::int,
        (x->>'pricingMode')::"PackageItemPricingMode",
    (x->>'overridePrice')::float8, (x->>'discountPercent')::float8,
        coalesce((x->>'sortOrder')::numeric::int, n-1), coalesce((x->>'isOptional')::bool, false), now()
FROM jsonb_array_elements($2) WITH ORDINALITY AS t(x, n)
"#;

const UPDATE_PRODUCT: &str = r#"
UPDATE "ProductItem" SET name=$3, description=$4, code=$5, kind=$6::text::"ProductKind",
        "specialityId"=$7, "legacyServiceId"=$8, "isActive"=$9, version=version+1, "updatedAt"=now()
WHERE id=$1 AND "organisationId"=$2 AND version=$10 RETURNING id
"#;

const INSERT_PRODUCT: &str = r#"
INSERT INTO "ProductItem" (id, "organisationId", name, description, code, kind, "specialityId",
        "legacyServiceId", "isActive", "updatedAt")
VALUES($1, $2, $3, $4, $5, $6::text::"ProductKind", $7, $8, $9, now())
"#;
