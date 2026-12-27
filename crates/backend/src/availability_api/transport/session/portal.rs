use crate::{
    availability_api::{Request, Response, StorageError, data, message},
    developer_meter::{Error, usage_for_owner},
};
use postgres::{Client, IsolationLevel, Transaction};
use serde_json::{Value, json};
use std::ops::DerefMut;
use yc_auth::Session;

pub(super) enum Report {
    Keys,
    Subscription,
    Usage,
}

fn error(status: u16, reason: &str) -> Response {
    Response {
        status,
        body: json!({"error":reason}),
    }
}

fn keys(tx: &mut Transaction<'_>, owner: &str) -> Result<Value, Error> {
    let rows = tx.query(
        r#"SELECT json_build_object(
               'id', id, 'name', name, 'prefix', prefix, 'last4', last4,
               'scopes', coalesce(scopes, '{}'::text[]), 'environment', environment,
               'status', status,
               'lastUsedAt', to_char("lastUsedAt", 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
               'expiresAt', to_char("expiresAt", 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
               'revokedAt', to_char("revokedAt", 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
               'createdAt', to_char("createdAt", 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'))
           FROM "DeveloperApiKeys" WHERE "ownerUserId" = $1 ORDER BY "createdAt" DESC"#,
        &[&owner],
    )?;
    Ok(Value::Array(rows.iter().map(|row| row.get(0)).collect()))
}

fn subscription(tx: &mut Transaction<'_>, owner: &str) -> Result<Value, Error> {
    let row = tx.query_one(
        r#"SELECT jsonb_build_object(
               'id', s.id, 'ownerUserId', $1::text,
               'plan', coalesce(s.plan::text, 'free'), 'status', coalesce(s.status::text, 'active'),
               'stripeSubscriptionItemId', s."stripeSubscriptionItemId",
               'currentPeriodStart', to_char(s."currentPeriodStart", 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
               'currentPeriodEnd', to_char(s."currentPeriodEnd", 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
               'cancelAtPeriodEnd', coalesce(s."cancelAtPeriodEnd", false),
               'createdAt', to_char(s."createdAt", 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
               'updatedAt', to_char(s."updatedAt", 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'))
           FROM (VALUES ($1::text)) account(owner)
           LEFT JOIN "DeveloperSubscriptions" s ON s."ownerUserId" = account.owner"#,
        &[&owner],
    )?;
    Ok(row.get(0))
}

impl Report {
    pub(super) fn route(method: &str, path: &str) -> Option<Self> {
        if method != "GET" {
            return None;
        }
        let path = path.strip_suffix('/').unwrap_or(path);
        if path.eq_ignore_ascii_case("/v1/developers/api-keys") {
            Some(Self::Keys)
        } else if path.eq_ignore_ascii_case("/v1/developers/billing") {
            Some(Self::Subscription)
        } else if path.eq_ignore_ascii_case("/v1/developers/usage") {
            Some(Self::Usage)
        } else {
            None
        }
    }

    pub(super) fn read<C: DerefMut<Target = Client>>(
        self,
        connection: Result<C, StorageError>,
        session: &Session,
        request: Request<'_>,
    ) -> Response {
        let owner = session.app_user_id.as_str();
        let unavailable = || error(500, "Failed to resolve the account");
        let unauthorized = || error(401, "Unauthorized");
        if owner.is_empty() || owner.trim_matches(yc_shared::ecma_whitespace) != owner {
            return unauthorized();
        }
        let Ok(mut db) = connection else {
            return unavailable();
        };
        // Account status and reporting data must describe the same point in time.
        let Ok(mut tx) = db
            .build_transaction()
            .read_only(true)
            .isolation_level(IsolationLevel::RepeatableRead)
            .start()
        else {
            return unavailable();
        };
        match tx.query_opt(
            r#"SELECT 1 FROM "User" WHERE "userId"=$1 AND "isActive""#,
            &[&owner],
        ) {
            Ok(Some(_)) => {}
            Ok(None) => return unauthorized(),
            Err(_) => return unavailable(),
        }
        let result = match self {
            Self::Keys => keys(&mut tx, owner),
            Self::Subscription => subscription(&mut tx, owner),
            Self::Usage => request
                .now
                .system_time()
                .ok_or(Error::Storage)
                .and_then(|now| {
                    usage_for_owner(&mut tx, owner, request.query["period"].as_str(), now)
                }),
        };
        match result {
            Ok(value) if tx.commit().is_ok() => data(value),
            _ if matches!(self, Self::Keys) => message(500, "Internal server error"),
            _ => error(500, "Internal server error"),
        }
    }
}
