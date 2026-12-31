//! Shared inbox for the mobile account, including archived messages.
use super::{
    InboxStore, Kind, Notification, Owner, Request, ScopedInbox, StoreError, Target, Timestamp,
    Update, UpdateResult, VerifiedMobile,
};
use crate::{availability_api::Response, utc};
use jiff::civil::DateTime;
use postgres::{Client, IsolationLevel, Row, Transaction};

#[cfg(test)]
mod tests;

impl From<postgres::Error> for StoreError {
    fn from(_: postgres::Error) -> Self {
        Self
    }
}

struct Account<'a> {
    messages: Messages<'a>,
    provider: &'static str,
    binding: Option<(Owner, String)>,
}

struct Messages<'a> {
    tx: Transaction<'a>,
    at: DateTime,
}

pub(crate) fn serve(
    db: &mut Client,
    user: &str,
    provider: &'static str,
    request: Request<'_>,
    now: DateTime,
    current: &dyn Fn() -> bool,
) -> Result<Response, StoreError> {
    let mut store = Account {
        messages: Messages {
            tx: db
                .build_transaction()
                .isolation_level(IsolationLevel::ReadCommitted)
                .start()?,
            at: now,
        },
        provider,
        binding: None,
    };
    let identity = Some(VerifiedMobile {
        provider_user_id: user,
    });
    let mut result = super::dispatch(&mut store, identity, request, || {
        Timestamp(utc::millis(now))
    });
    if result.status == 200 && (!current() || !store.same_owner()?) {
        result = super::message(401, "Authentication required.");
    }
    let body = serde_json::to_value(result.body).map_err(|_| StoreError)?;
    if result.status == 200 {
        store.messages.tx.commit()?;
    } else {
        store.messages.tx.rollback()?;
    }
    Ok(Response {
        status: result.status,
        body,
    })
}

pub(crate) fn linked_owner(
    tx: &mut Transaction<'_>,
    provider: &str,
    id: &str,
) -> Result<Option<(Owner, String)>, StoreError> {
    if !id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"@_+-".contains(&b))
    {
        return Err(StoreError);
    }
    let row = tx.query_opt(
        r#"SELECT "parentId", id || ':' || xmin::text AS revision FROM "AuthUser"
                WHERE "providerUserId"=$1 AND "authProvider"::text=$2"#,
        &[&id, &provider],
    )?;
    let Some(row) = row else { return Ok(None) };
    let version = row.try_get("revision")?;
    let parent: Option<String> = row.try_get("parentId")?;
    Ok(parent.map(|parent_id| {
        (
            Owner {
                provider_user_id: id.into(),
                parent_id,
            },
            version,
        )
    }))
}

impl Account<'_> {
    fn same_owner(&mut self) -> Result<bool, StoreError> {
        // Check a fresh snapshot after the last operation, including a relink to the same parent.
        let Some(binding) = self.binding.take() else {
            return Ok(false);
        };
        Ok(linked_owner(
            &mut self.messages.tx,
            self.provider,
            &binding.0.provider_user_id,
        )? == Some(binding))
    }
}

impl<'a> InboxStore for Account<'a> {
    type Inbox = Messages<'a>;

    fn get_by_provider_user_id(&mut self, id: &str) -> Result<Option<Owner>, StoreError> {
        self.binding = linked_owner(&mut self.messages.tx, self.provider, id)?;
        Ok(self.binding.as_ref().map(|(owner, _)| owner.clone()))
    }

    fn transaction<T>(
        &mut self,
        owner: &Owner,
        operation: impl FnOnce(&mut Self::Inbox) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        if self.binding.as_ref().map(|(bound, _)| bound) != Some(owner) {
            return Err(StoreError);
        }
        operation(&mut self.messages)
    }
}

fn notification(row: Row) -> Result<Notification, StoreError> {
    let kind = match row.try_get::<_, &str>("type")? {
        "CHAT_MESSAGE" => Kind::ChatMessage,
        "APPOINTMENTS" => Kind::Appointments,
        "REMINDERS" => Kind::Reminders,
        "PROMOTIONS" => Kind::Promotions,
        "PAYMENTS" => Kind::Payments,
        _ => return Err(StoreError),
    };
    let timestamp = |at| Timestamp(utc::millis(at));
    Ok(Notification {
        id: row.try_get("id")?,
        user_id: row.try_get("userId")?,
        title: row.try_get("title")?,
        body: row.try_get("body")?,
        kind,
        enabled: row.try_get("enabled")?,
        is_seen: row.try_get("isSeen")?,
        archived_at: row
            .try_get::<_, Option<DateTime>>("archivedAt")?
            .map(timestamp),
        created_at: timestamp(row.try_get("createdAt")?),
        updated_at: timestamp(row.try_get("updatedAt")?),
        data: None,
    })
}

fn target(row: Row) -> Result<Target, StoreError> {
    Ok(Target {
        id: row.try_get("id")?,
        user_id: row.try_get("userId")?,
    })
}

impl ScopedInbox for Messages<'_> {
    fn list_newest_first(&mut self, user_id: &str) -> Result<Vec<Notification>, StoreError> {
        self.tx
            .query(
                r#"SELECT id, "userId", title, body, type::text, enabled, "isSeen",
                      "archivedAt", "createdAt", "updatedAt"
                FROM "Notification" WHERE "userId"=$1 ORDER BY "createdAt" DESC"#,
                &[&user_id],
            )?
            .into_iter()
            .map(notification)
            .collect()
    }

    fn update_many(&mut self, key: &Target, update: Update) -> Result<UpdateResult, StoreError> {
        let row = match update {
            Update::MarkSeen => self.tx.query_opt(
                r#"UPDATE "Notification" SET "isSeen"=TRUE, "updatedAt"=$3
                    WHERE id=$1 AND "userId"=$2 RETURNING id, "userId""#,
                &[&key.id, &key.user_id, &self.at],
            )?,
            Update::ArchiveIfNull(at) => self.tx.query_opt(
                r#"UPDATE "Notification" SET "archivedAt"=$3, "updatedAt"=$4
                    WHERE id=$1 AND "userId"=$2 AND "archivedAt" IS NULL RETURNING id, "userId""#,
                &[
                    &key.id,
                    &key.user_id,
                    &utc::from_millis(at.0).ok_or(StoreError)?,
                    &self.at,
                ],
            )?,
        };
        let count = u64::from(row.is_some());
        Ok(UpdateResult {
            target: row.map(target).transpose()?.unwrap_or_else(|| key.clone()),
            count,
        })
    }

    fn find_first_id(&mut self, key: &Target) -> Result<Option<Target>, StoreError> {
        self.tx
            .query_opt(
                r#"SELECT id, "userId" FROM "Notification" WHERE id=$1 AND "userId"=$2"#,
                &[&key.id, &key.user_id],
            )?
            .map(target)
            .transpose()
    }
}
