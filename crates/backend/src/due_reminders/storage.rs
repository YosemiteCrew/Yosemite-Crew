use super::{
    NamesQuery, Owner, OwnerRead, PageQuery, Response, Row, Status, Unavailable, error, get_due,
};
use crate::notification_inbox::{Owner as Account, storage::linked_owner};
use postgres::{Client, IsolationLevel, Transaction};
use serde_json::Value;

#[cfg(test)]
mod tests;

impl From<postgres::Error> for Unavailable {
    fn from(_: postgres::Error) -> Self {
        Self
    }
}

struct Read<'a> {
    tx: Transaction<'a>,
    user: &'a str,
    provider: &'static str,
    binding: Option<(Account, String)>,
    links: Vec<(String, String)>,
}

pub(crate) fn serve(
    db: &mut Client,
    user: &str,
    provider: &'static str,
    query: &Value,
    now: impl FnOnce() -> i64,
    current: &dyn Fn() -> bool,
) -> Response {
    let run = || -> Result<Response, Unavailable> {
        let tx = db
            .build_transaction()
            .read_only(true)
            .isolation_level(IsolationLevel::ReadCommitted)
            .start()?;
        let mut read = Read {
            tx,
            user: user.trim_matches(yc_shared::ecma_whitespace),
            provider,
            binding: None,
            links: Vec::new(),
        };
        let response = get_due(&mut read, query, now);
        read.finish(response, current)
    };
    run().unwrap_or_else(|_| error(500, "Failed to list care reminders."))
}

fn pair(row: postgres::Row) -> Result<(String, String), Unavailable> {
    Ok((row.try_get(0)?, row.try_get(1)?))
}

impl Read<'_> {
    fn finish(
        mut self,
        response: Response,
        current: &dyn Fn() -> bool,
    ) -> Result<Response, Unavailable> {
        let allowed = if response.status != 200 {
            Ok(true)
        } else if current() {
            self.still_permitted()
        } else {
            Ok(false)
        };
        self.tx.rollback()?;
        if allowed? {
            Ok(response)
        } else {
            Ok(error(401, "Authentication required."))
        }
    }

    fn permitted(&mut self, parent: &str) -> Result<Vec<(String, String)>, Unavailable> {
        self.tx
            .query(
                r#"SELECT "patientId", id || ':' || xmin::text FROM "ParentPatient"
               WHERE "parentId" = $1 AND status = 'ACTIVE'
                 AND (role = 'PRIMARY' OR permissions->'medicalRecords' = 'true'::jsonb)
               ORDER BY "patientId""#,
                &[&parent],
            )?
            .into_iter()
            .map(pair)
            .collect()
    }

    fn still_permitted(&mut self) -> Result<bool, Unavailable> {
        let Some(binding) = self.binding.take() else {
            return Ok(false);
        };
        let latest =
            linked_owner(&mut self.tx, self.provider, self.user).map_err(|_| Unavailable)?;
        Ok(
            latest.as_ref() == Some(&binding)
                && self.permitted(&binding.0.parent_id)? == self.links,
        )
    }
}

impl OwnerRead for Read<'_> {
    fn verified_user(&mut self) -> Result<Option<String>, Unavailable> {
        Ok(Some(self.user.to_owned()))
    }

    fn parent_for(&mut self, id: &str) -> Result<Option<String>, Unavailable> {
        self.binding = linked_owner(&mut self.tx, self.provider, id).map_err(|_| Unavailable)?;
        Ok(self
            .binding
            .as_ref()
            .map(|(owner, _)| owner.parent_id.clone()))
    }

    fn active_permitted_ids(&mut self, owner: &Owner) -> Result<Vec<String>, Unavailable> {
        self.links = self.permitted(&owner.parent_id)?;
        Ok(self.links.iter().map(|(id, _)| id.clone()).collect())
    }

    fn open_reminders(&mut self, _: &Owner, query: PageQuery<'_>) -> Result<Vec<Row>, Unavailable> {
        // The stored-date query accepts four-digit years, including year zero.
        let after = query
            .after
            .map(|p| {
                crate::utc::from_millis(p.due_ms)
                    .filter(|date| date.year() >= 0)
                    .ok_or(Unavailable)
            })
            .transpose()?;
        self.tx
            .query(
                r#"SELECT id, "patientId", "organisationId", "reminderType"::text, "customMessage",
                       "dueDate", status::text, "sentAt"
                FROM "CareReminder"
                WHERE "patientId" = ANY($1) AND status IN ('PENDING','SENT')
                  AND ($2::timestamp IS NULL OR ("dueDate", id) > ($2, $3))
                ORDER BY "dueDate", id LIMIT $4"#,
                &[
                    &query.patient_ids,
                    &after,
                    &query.after.map(|p| &p.id),
                    &(query.take as i64),
                ],
            )?
            .into_iter()
            .map(reminder)
            .collect()
    }

    fn companion_names(
        &mut self,
        _: &Owner,
        query: NamesQuery<'_>,
    ) -> Result<Vec<(String, String)>, Unavailable> {
        self.tx
            .query(
                r#"SELECT id, name FROM "Patient" WHERE id = ANY($1)"#,
                &[&query.ids],
            )?
            .into_iter()
            .map(pair)
            .collect()
    }
}

fn reminder(row: postgres::Row) -> Result<Row, Unavailable> {
    let status = match row.try_get::<_, &str>("status")? {
        "PENDING" => Status::Pending,
        "SENT" => Status::Sent,
        _ => return Err(Unavailable),
    };
    Ok(Row {
        id: row.try_get("id")?,
        patient_id: row.try_get("patientId")?,
        organisation_id: row.try_get("organisationId")?,
        reminder_type: row.try_get("reminderType")?,
        custom_message: row.try_get("customMessage")?,
        due_ms: crate::utc::millis(row.try_get("dueDate")?),
        status,
        sent_ms: row
            .try_get::<_, Option<jiff::civil::DateTime>>("sentAt")?
            .map(crate::utc::millis),
    })
}
