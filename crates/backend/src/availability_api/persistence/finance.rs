//! Client payment terms and previously issued statements.
use super::{
    Db, Request, Response, Store, Value, WebAuth, field, instant, json, membership::Practitioner,
    message,
};
use uuid::{Uuid, Variant};
use yc_shared::ecma_whitespace;

fn uuid(value: &str) -> bool {
    value.len() == 36
        && Uuid::try_parse(value).is_ok_and(|id| {
            id.is_nil()
                || value == "ffffffff-ffff-ffff-ffff-ffffffffffff"
                || ((1..=8).contains(&id.get_version_num()) && id.get_variant() == Variant::RFC4122)
        })
}

fn success(data: Value) -> Response {
    Response {
        status: 200,
        body: json!({"data":data,"error":null}),
    }
}

fn lookup(store: &Store<'_>, org: &str, parent: &str, statement: &str) -> Db<Response> {
    let rows = store.query(
        r#"SELECT id, "createdAt", snapshot FROM "ClientStatement"
           WHERE "organisationId"=$1 AND "parentId"=$2 AND id=$3"#,
        &[&org, &parent, &statement],
    )?;
    let Some(row) = rows.first() else {
        return Ok(message(404, "Statement not found."));
    };
    Ok(success(json!({
        "id":field::<String>(row,"id")?,
        "createdAt": instant(row,"createdAt")?,
        "snapshot":field::<Value>(row,"snapshot")?
    })))
}

fn terms(
    auth: &Practitioner<'_, '_>,
    org: &str,
    parent: &str,
    net_days: Option<i32>,
) -> Db<Response> {
    let store = auth.store;
    let account = store.query(
        r#"SELECT id FROM "Invoice" WHERE "organisationId"=$1 AND "parentId"=$2 LIMIT 1"#,
        &[&org, &parent],
    )?;
    if account.is_empty() {
        return Ok(message(404, "Client account not found."));
    }
    let rows = if let Some(days) = net_days {
        store.query(
            r#"INSERT INTO "ClientPaymentTerm" (id, "organisationId", "parentId", "netDays", "updatedBy", "updatedAt")
               VALUES ($1,$2,$3,$4,$5,now() AT TIME ZONE 'UTC')
               ON CONFLICT ("organisationId","parentId") DO UPDATE SET
                 "netDays"=EXCLUDED."netDays", "updatedBy"=EXCLUDED."updatedBy", "updatedAt"=EXCLUDED."updatedAt"
               RETURNING "netDays","updatedBy","updatedAt""#,
            &[&Uuid::new_v4().to_string(), &org, &parent, &days, &auth.user],
        )?
    } else {
        store.query(
            r#"SELECT "netDays","updatedBy","updatedAt" FROM "ClientPaymentTerm"
               WHERE "organisationId"=$1 AND "parentId"=$2"#,
            &[&org, &parent],
        )?
    };
    let Some(row) = rows.first() else {
        if net_days.is_some() {
            return Ok(message(500, "Internal server error"));
        }
        return Ok(success(
            json!({"netDays":0,"updatedBy":null,"updatedAt":null}),
        ));
    };
    Ok(success(json!({
        "netDays":field::<i32>(row,"netDays")?,
        "updatedBy":field::<Option<String>>(row,"updatedBy")?,
        "updatedAt":instant(row,"updatedAt")?
    })))
}

pub(super) fn handle(
    auth: &Practitioner<'_, '_>,
    request: &Request<'_>,
    path: &str,
) -> Result<Response, Response> {
    let path: Vec<_> = path.strip_suffix('/').unwrap_or(path).split('/').collect();
    let (org, parent, statement) = match (request.method, path.as_slice()) {
        ("GET", [org, "clients", parent, "statements", id]) => (*org, *parent, Some(*id)),
        ("GET" | "PUT", [org, "clients", parent, "payment-terms"]) => (*org, *parent, None),
        _ => return Err(message(404, "Not found")),
    };
    let org = org.trim_matches(ecma_whitespace);
    if org.is_empty() {
        return Err(message(400, "Missing userId or organisationId"));
    }
    let write = request.method == "PUT";
    let required = if write {
        "billing:edit:any"
    } else {
        "billing:view:any"
    };
    let permissions = auth
        .permissions(auth.user, org)
        .map_err(|_| message(500, "Failed to resolve permissions"))?
        .ok_or_else(|| message(403, "You are not associated with this organisation"))?;
    if !permissions.iter().any(|permission| permission == required) {
        return Err(message(403, "Forbidden – insufficient permissions"));
    }
    let result = if let Some(id) = statement {
        if !uuid(parent) || !uuid(id) {
            return Err(message(400, "Invalid statement request."));
        }
        lookup(auth.store, org, parent, id)
    } else {
        if !uuid(parent) {
            return Err(message(400, "Invalid client id."));
        }
        let days = if write {
            let days = request.body["netDays"]
                .as_f64()
                .filter(|n| n.fract() == 0.0 && (0.0..=365.0).contains(n))
                .ok_or_else(|| message(400, "Payment terms must be between 0 and 365 days."))?;
            Some(days as i32)
        } else {
            None
        };
        terms(auth, org, parent, days)
    };
    result.map_err(|_| message(500, "Internal server error"))
}
