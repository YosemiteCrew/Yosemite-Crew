//! Read a practice's stock counts, including outstanding discrepancies.
use super::{
    Request, Response, Timestamp, field,
    membership::{Practitioner, grants},
    message,
};
use serde::Deserialize;
use serde_json::{Value, json};

enum View<'a> {
    All,
    Open,
    One(&'a str),
}

fn route(path: &str) -> Option<(&str, View<'_>)> {
    let path = path.strip_suffix('/').unwrap_or(path);
    let mut parts = path.strip_prefix('/')?.split('/');
    for expected in ["v1", "pms", "organisation"] {
        if !parts.next()?.eq_ignore_ascii_case(expected) {
            return None;
        }
    }
    let org = parts.next()?;
    if org.is_empty() || !parts.next()?.eq_ignore_ascii_case("inventory-counts") {
        return None;
    }
    let view = match parts.next() {
        None => View::All,
        Some("") => return None,
        Some(s) if s.eq_ignore_ascii_case("unreconciled") => View::Open,
        Some(id) => View::One(id),
    };
    parts.next().is_none().then_some((org, view))
}

fn failure() -> Response {
    Response {
        status: 500,
        body: json!({"error":"Internal server error."}),
    }
}

fn bound(value: &Value) -> Result<Option<jiff::civil::DateTime>, Response> {
    match value.as_str() {
        None | Some("") => Ok(None),
        Some(_) => Timestamp::deserialize(value)
            .map(|t| Some(t.0))
            .map_err(|_| failure()),
    }
}

fn read(
    auth: &Practitioner<'_, '_>,
    org: &str,
    view: View<'_>,
    query: &Value,
) -> Result<Response, Response> {
    let allowed = grants(auth, org)?;
    if !allowed.iter().any(|grant| grant == "inventory:view:any") {
        return Err(message(403, "Forbidden – insufficient permissions"));
    }
    let text = |field: &str| query[field].as_str().filter(|s| !s.is_empty());
    let (id, item, batch, closed, from, to) = match view {
        View::One(id) => (Some(id), None, None, None, None, None),
        View::Open => (None, None, None, Some(false), None, None),
        View::All => {
            // A repeated item or date parameter cannot represent one filter.
            if ["inventoryItemId", "fromDate", "toDate"]
                .iter()
                .any(|key| query.get(*key) == Some(&Value::Null))
            {
                return Err(failure());
            }
            (
                None,
                text("inventoryItemId"),
                text("inventoryBatchId"),
                text("reconciled").and_then(|v| v.parse::<bool>().ok()),
                bound(&query["fromDate"])?,
                bound(&query["toDate"])?,
            )
        }
    };
    let mut counts = auth
        .store
        .query(
            r#"SELECT row_to_json(result) AS record FROM (
          SELECT id,"organisationId","inventoryItemId","inventoryBatchId","countedBy",
            to_char("countedAt",'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS "countedAt",
            "systemCount","physicalCount",discrepancy,notes,resolution,"resolutionNotes",reconciled,
            to_char("reconciledAt",'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS "reconciledAt",
            "reconciledBy",
            to_char("createdAt",'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS "createdAt",
            to_char("updatedAt",'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS "updatedAt"
          FROM "InventoryCount"
          WHERE "organisationId"=$1
            AND ($2::text IS NULL OR id=$2)
            AND ($3::text IS NULL OR "inventoryItemId"=$3)
            AND ($4::text IS NULL OR "inventoryBatchId"=$4)
            AND ($5::boolean IS NULL OR reconciled=$5)
            AND ($6::timestamp IS NULL OR "countedAt">=$6)
            AND ($7::timestamp IS NULL OR "countedAt"<=$7)
          ORDER BY "countedAt" DESC
        ) result"#,
            &[&org, &id, &item, &batch, &closed, &from, &to],
        )
        .and_then(|rows| {
            rows.iter()
                .map(|row| field(row, "record"))
                .collect::<Result<Vec<Value>, _>>()
        })
        .map_err(|_| failure())?;
    let body = if id.is_some() {
        counts.pop().ok_or_else(|| Response {
            status: 404,
            body: json!({"error":"Inventory count record not found."}),
        })?
    } else {
        Value::Array(counts)
    };
    Ok(Response { status: 200, body })
}

pub(super) fn handle(auth: &Practitioner<'_, '_>, request: &Request<'_>) -> Option<Response> {
    if request.method != "GET" {
        return None;
    }
    let (org, view) = route(request.path)?;
    Some(read(auth, org, view, request.query).unwrap_or_else(|error| error))
}
