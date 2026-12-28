//! Read visible work for the current practice in the staff transaction.
use super::{
    Request, Response, Store, field,
    membership::{Practitioner, grants},
};
use crate::catalog::persistence::{SEARCH_PRODUCTS, finish_view};
use crate::practice_search::{self as search, Failure, Filter, Membership, Plan, Route, Rows};
use postgres::types::Json;
use serde_json::{Number, Value};

struct Directory<'a, 'db> {
    db: &'a Store<'db>,
    member: Membership,
    order: Option<&'a super::NameOrder>,
}

pub(super) fn handle(
    auth: &Practitioner<'_, '_>,
    request: &Request<'_>,
    order: Option<&super::NameOrder>,
) -> Option<Response> {
    if request.method != "GET" {
        return None;
    }
    let (org, _) = Route::parse(request.path)?;
    let permissions = match grants(auth, org) {
        Ok(grants) => grants,
        Err(reply) => return Some(reply),
    };
    let mut store = Directory {
        db: auth.store,
        order,
        member: Membership {
            organisation_id: org.to_owned(),
            user_id: auth.user.to_owned(),
            active: true,
            permissions,
            // The membership is locked until the request finishes.
            revision: 0,
        },
    };
    Some(search::get(&mut store, request.path, request.query))
}

const TEMPLATES: &str = r#"
    SELECT row_to_json(entry) AS item FROM (
        SELECT id, "organisationId", name, description, kind, "ownerUserId", ownership,
               status, scope, "latestVersion",
               to_char("updatedAt",'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS "updatedAt"
        FROM "Template"
        WHERE "organisationId" = $1 AND
            (ownership = 'ORG_TEMPLATE' OR (ownership = 'USER_TEMPLATE' AND "ownerUserId" = $3))
            AND (name ILIKE $2 OR description ILIKE $2)
        ORDER BY "Template"."updatedAt" DESC
    ) entry"#;

const TASKS: &str = r#"
    SELECT row_to_json(entry) AS item FROM (
        SELECT id, "organisationId", name, description, "additionalNotes", category,
               status, audience, source,
               to_char("updatedAt",'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS "updatedAt"
        FROM "Task"
        WHERE "organisationId" = $1
            AND (name ILIKE $2 OR description ILIKE $2 OR "additionalNotes" ILIKE $2
                OR category ILIKE $2 OR subcategory ILIKE $2)
        ORDER BY "Task"."updatedAt" DESC
    ) entry"#;

const DOCUMENTS: &str = r#"
    SELECT row_to_json(entry) AS item FROM (
        SELECT d.id, d.title, d.category, d.subcategory, d."visitType", d."pmsVisible",
               d."appointmentId", d."patientId",
               json_build_object('patientId', p."patientId", 'organisationId', p."organisationId",
                                 'status', p.status) AS link,
               to_char(d."updatedAt",'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS "updatedAt"
        FROM "Document" d JOIN "PatientOrganisation" p ON p."patientId" = d."patientId"
        WHERE p."organisationId" = $1 AND p.status = 'ACTIVE' AND d."pmsVisible"
            AND (d.title ILIKE $2 OR d.category ILIKE $2 OR d.subcategory ILIKE $2 OR d."visitType" ILIKE $2)
        ORDER BY d."updatedAt" DESC
    ) entry"#;

fn entries<T: serde::de::DeserializeOwned>(rows: &[postgres::Row]) -> Result<Vec<T>, Failure> {
    rows.iter()
        .map(|row| {
            field::<Json<T>>(row, "item")
                .map(|entry| entry.0)
                .map_err(|_| Failure::Internal)
        })
        .collect()
}

const INVENTORY: &str = r#"
    WITH selected AS (
        SELECT id, "organisationId", name, sku, "genericName", strength, "dosageForm",
            "routeOfAdministration", "drugClass", "prescriptionRequired", "controlledItem",
            "expiryTrackingRequired", "unitOfMeasure", "stockUnitType", "packageQuantity",
            "onHand", allocated, "itemType", category, status, "createdAt"
        FROM "InventoryItem"
        WHERE "organisationId" = $1 AND status::text = $2
            AND ($3::text IS NULL OR category = $3)
            AND ($4::text IS NULL OR "subCategory" = $4)
            AND (name ILIKE $5 OR sku ILIKE $5 OR description ILIKE $5)
    ), lots AS (
        SELECT b."itemId", min(b."expiryDate") AS nearest,
            json_agg(json_build_object('id', b.id, 'batchNumber', b."batchNumber",
                'lotNumber', b."lotNumber", 'quantity', b.quantity, 'allocated', b.allocated,
                'expiryDate', CASE WHEN b."expiryDate" IS NOT NULL THEN
                    json_build_object('utc', to_char(b."expiryDate",'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"')) END
            )) AS batches
        FROM "InventoryBatch" b JOIN selected i ON i.id = b."itemId"
        WHERE b."organisationId" = $1
        GROUP BY b."itemId"
    )
    SELECT row_to_json(entry) AS item FROM (
        SELECT i.*, l.batches, CASE WHEN l.nearest IS NOT NULL THEN
            json_build_object('utc', to_char(l.nearest,'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'))
            END AS "nearestExpiryDate"
        FROM selected i LEFT JOIN lots l ON l."itemId" = i.id
        ORDER BY i."createdAt" DESC
    ) entry"#;

// The list service quotes regular expression punctuation before its contains query.
fn inventory_pattern(term: &str) -> String {
    let mut pattern = String::from("%");
    for c in term.chars() {
        if ".*+?^${}()|[]\\".contains(c) {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('%');
    pattern
}

impl Directory<'_, '_> {
    fn inventory(&self, filter: &search::InventoryFilter<'_>) -> Result<Rows, Failure> {
        for (field, value) in [
            ("category", filter.category),
            ("subCategory", filter.sub_category),
        ] {
            if value == Some("") {
                return Err(Failure::Service {
                    status: 400,
                    message: format!("Invalid {field}"),
                });
            }
        }
        let order = self.order.ok_or(Failure::Service {
            status: 503,
            message: "Unable to retrieve inventory.".into(),
        })?;
        let status = match filter.status {
            search::Status::Active => "ACTIVE",
            search::Status::Hidden => "HIDDEN",
            search::Status::Deleted => "DELETED",
        };
        let term = inventory_pattern(filter.search.unwrap_or_default());
        let rows = self
            .db
            .query(
                INVENTORY,
                &[
                    &self.member.organisation_id,
                    &status,
                    &filter.category,
                    &filter.sub_category,
                    &term,
                ],
            )
            .map_err(|_| Failure::Internal)?;
        let mut items: Vec<search::InventoryItem> = entries(&rows)?;
        items.sort_by(|a, b| order(&a.name, &b.name));
        Ok(Rows::Inventory(search::Inventory::List(items)))
    }
}

fn catalog_hit(row: &postgres::Row) -> Result<search::CatalogItem, Failure> {
    let product: Value = field(row, "product").map_err(|_| Failure::Internal)?;
    let mut view = finish_view(product, false).map_err(|_| Failure::Internal)?;
    let price = &view["defaultPrice"];
    let total = if view["kind"] == "PACKAGE" {
        view["package"]["finalAmount"].as_f64().unwrap_or(0.)
    } else {
        let unit = price["unitPrice"].as_f64().unwrap_or(0.);
        unit - unit * (price["defaultDiscountPercent"].as_f64().unwrap_or(0.) / 100.)
    };
    let amount = if total.fract() == 0. && total.abs() <= 9_007_199_254_740_991. {
        Number::from(total as i64)
    } else {
        Number::from_f64(total).ok_or(Failure::Internal)?
    };
    let currency = price["currency"]
        .as_str()
        .or_else(|| view["packageItems"][0]["currency"].as_str())
        .map(str::to_owned);
    view["visibleTo"] = view["organisationId"].clone();
    let mut item: search::CatalogItem =
        serde_json::from_value(view).map_err(|_| Failure::Internal)?;
    item.details = search::CatalogDetails {
        source: Some(Some("CATALOG".into())),
        status: Some(Some("ACTIVE".into())),
        total_amount: Some(Some(amount)),
        currency: Some(currency),
    };
    Ok(item)
}

impl search::Store for Directory<'_, '_> {
    fn membership(&self) -> Option<Membership> {
        Some(self.member.clone())
    }

    fn read(&mut self, plan: &Plan<'_>) -> Result<Rows, Failure> {
        let term = match &plan.filter {
            Filter::Inventory(filter) => return self.inventory(filter),
            Filter::Text(term) => *term,
        };
        let pattern = format!("%{}%", term.unwrap_or_default());
        let org = &plan.member.organisation_id;
        match plan.route {
            Route::Templates => self
                .db
                .query(TEMPLATES, &[org, &pattern, &plan.member.user_id])
                .map_err(|_| Failure::Internal)
                .and_then(|rows| entries(&rows).map(Rows::Templates)),
            Route::Tasks => self
                .db
                .query(TASKS, &[org, &pattern])
                .map_err(|_| Failure::Internal)
                .and_then(|rows| entries(&rows).map(Rows::Tasks)),
            Route::Documents => self
                .db
                .query(DOCUMENTS, &[org, &pattern])
                .map_err(|_| Failure::Internal)
                .and_then(|rows| entries(&rows).map(Rows::Documents)),
            Route::Services | Route::Packages => self
                .db
                .query(
                    SEARCH_PRODUCTS,
                    &[
                        org,
                        &(plan.route == Route::Packages),
                        &pattern,
                        &(search::CATALOG_LIMIT as i64),
                    ],
                )
                .map_err(|_| Failure::Internal)?
                .iter()
                .map(catalog_hit)
                .collect::<Result<Vec<_>, _>>()
                .map(Rows::Catalog),
            _ => Err(Failure::Internal),
        }
    }

    fn now(&mut self) -> String {
        format!("{:.3}", jiff::Timestamp::now())
    }
}
