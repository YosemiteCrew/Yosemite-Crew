//! Save each speciality independently within a practice.
mod directory;
use super::*;
pub use directory::Specialities;
use postgres::{Client, Transaction};

pub struct Storage<'a, H> {
    db: &'a mut Client,
    practice: &'a str,
    host: H,
    observed: Option<(Row, String)>,
    deleted: Option<Row>,
}
impl<'a, H> Storage<'a, H> {
    pub fn new(db: &'a mut Client, practice: &'a str, host: H) -> Self {
        Self {
            db,
            practice,
            host,
            observed: None,
            deleted: None,
        }
    }
    fn check(&self, org: &str) -> Result<()> {
        if clean(org).is_empty() {
            return Err(forbidden());
        }
        scoped(self.practice, org)
    }
}
fn database(_: postgres::Error) -> Error {
    Error::Unexpected
}
fn conflict() -> Error {
    err(409, "Speciality changed or identifier is ambiguous.")
}
fn mutation<'a>(db: &'a mut Client, org: &str) -> Result<Transaction<'a>> {
    let mut tx = db.transaction().map_err(database)?;
    // Concurrent edits using the same FHIR identifier must see one another.
    tx.batch_execute("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .map_err(database)?;
    tx.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 39142))",
        &[&org],
    )
    .map_err(database)?;
    Ok(tx)
}
const COLUMNS: &str = r#"id,"organisationId","fhirId","departmentMasterId",name,"headUserId","headName","headProfilePicUrl","memberUserIds",services,
 to_char("createdAt",'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),to_char("updatedAt",'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),xmin::text"#;
fn decode(r: postgres::Row) -> Result<Row> {
    Ok(Row {
        id: r.try_get(0).map_err(database)?,
        organisation: r.try_get(1).map_err(database)?,
        data: Data {
            fhir_id: r.try_get(2).map_err(database)?,
            department: r.try_get(3).map_err(database)?,
            fields: Fields {
                name: r.try_get(4).map_err(database)?,
                head_user_id: r.try_get(5).map_err(database)?,
                head_name: r.try_get(6).map_err(database)?,
                head_profile_pic_url: r.try_get(7).map_err(database)?,
                team_member_ids: r.try_get(8).map_err(database)?,
            },
            services: r.try_get(9).map_err(database)?,
            created: r.try_get(10).map_err(database)?,
            updated: r.try_get(11).map_err(database)?,
        },
    })
}
fn lock(tx: &mut Transaction, org: &str, row: &Row, observed: Option<(Row, String)>) -> Result<()> {
    scoped(org, &row.organisation)?;
    let (old, version) = observed.ok_or_else(conflict)?;
    let (a, b) = (&old.data, &row.data);
    if old.id != row.id
        || a.fhir_id != b.fhir_id
        || a.department != b.department
        || a.services != b.services
        || a.created != b.created
        || a.updated != b.updated
        || json!(a.fields) != json!(b.fields)
    {
        return Err(conflict());
    }
    tx.query_opt(
        r#"SELECT id FROM "Speciality"
            WHERE "organisationId"=$1
            AND id=$2
            AND xmin::text=$3
            FOR UPDATE"#,
        &[&org, &row.id, &version],
    )
    .map_err(database)?
    .ok_or_else(conflict)?;
    Ok(())
}
fn members(tx: &mut Transaction, org: &str, f: &Fields, old: Option<&Row>) -> Result<()> {
    let prior = old.map(|r| &r.data.fields);
    let team = f
        .team_member_ids
        .as_ref()
        .or_else(|| prior.and_then(|v| v.team_member_ids.as_ref()));
    let head = f
        .head_user_id
        .as_ref()
        .or_else(|| prior.and_then(|v| v.head_user_id.as_ref()));
    for user in team.into_iter().flatten().chain(head) {
        if tx
            .query(
                r#"SELECT id FROM "UserOrganization"
            WHERE active
            AND "practitionerReference"=$1
            AND "organizationReference" IN ($2,'Organization/'||$2)
            FOR SHARE"#,
                &[user, &org],
            )
            .map_err(database)?
            .is_empty()
        {
            return Err(forbidden());
        }
    }
    Ok(())
}
fn links(tx: &mut Transaction, org: &str, id: &str) -> Result<()> {
    let rows = tx
        .query(
            r#"SELECT l."organisationId",r."organisationId" FROM "OrganisationRoomSpeciality" l
            JOIN "OrganisationRoom" r ON l."roomId"=r.id
            WHERE l."specialityId"=$1
            FOR UPDATE OF l,r"#,
            &[&id],
        )
        .map_err(database)?;
    for link in rows {
        scoped(org, link.get(0))?;
        scoped(org, link.get(1))?;
    }
    Ok(())
}
impl<H> Store for Storage<'_, H> {
    /// Mutations consume the last observed row. Re-read after a conflict.
    fn find(&mut self, org: &str, key: Lookup<'_>) -> Result<Option<Row>> {
        self.check(org)?;
        self.observed = None;
        let (id, either) = match key {
            Lookup::Fhir(id) => (id, false),
            Lookup::Either(id) => (id, true),
        };
        let sql = format!(
            r#"SELECT {COLUMNS} FROM "Speciality"
            WHERE "organisationId"=$1
            AND ("fhirId"=$2 OR ($3
            AND id=$2)) LIMIT 2"#
        );
        let mut rows = self
            .db
            .query(&sql, &[&org, &id, &either])
            .map_err(database)?;
        if rows.len() > 1 {
            return Err(conflict());
        }
        let Some(r) = rows.pop() else { return Ok(None) };
        let version = r.get(12);
        let row = decode(r)?;
        self.observed = Some((row.clone(), version));
        Ok(Some(row))
    }
    fn write(&mut self, org: &str, previous: Option<&Row>, data: Data) -> Result<Change> {
        self.check(org)?;
        let mut tx = mutation(self.db, org)?;
        if let Some(row) = previous {
            lock(&mut tx, org, row, self.observed.take())?
        }
        let id = previous.map(|r| r.id.as_str());
        if let Some(key) = &data.fhir_id
            && !tx
                .query(
                    r#"SELECT id FROM "Speciality"
            WHERE "organisationId"=$1
            AND ("fhirId"=$2 OR id=$2)
            AND id IS DISTINCT FROM $3"#,
                    &[&org, key, &id],
                )
                .map_err(database)?
                .is_empty()
        {
            return Err(conflict());
        }
        let f = &data.fields;
        members(&mut tx, org, f, previous)?;
        let insert = r#"INSERT INTO "Speciality" ("organisationId","fhirId","departmentMasterId",name,"headUserId","headName","headProfilePicUrl","memberUserIds",services,"createdAt","updatedAt",id)
 VALUES ($1,$2,$3,$4,$5,$6,$7,coalesce($8,ARRAY[]::text[]),coalesce($9,ARRAY[]::text[]),coalesce($10::text::timestamp,statement_timestamp() AT TIME ZONE 'UTC'),coalesce($11::text::timestamp,statement_timestamp() AT TIME ZONE 'UTC'),gen_random_uuid()::text)"#;
        let update = r#"UPDATE "Speciality" SET "fhirId"=coalesce($2,"fhirId"),"departmentMasterId"=coalesce($3,"departmentMasterId"),name=$4,
 "headUserId"=coalesce($5,"headUserId"),"headName"=coalesce($6,"headName"),"headProfilePicUrl"=coalesce($7,"headProfilePicUrl"),
 "memberUserIds"=coalesce($8,"memberUserIds"),services=coalesce($9,services),"createdAt"=coalesce($10::text::timestamp,"createdAt"),"updatedAt"=coalesce($11::text::timestamp,statement_timestamp() AT TIME ZONE 'UTC')
 WHERE "organisationId"=$1 AND id=$12"#;
        let mut args: Vec<&(dyn postgres::types::ToSql + Sync)> = vec![
            &org,
            &data.fhir_id,
            &data.department,
            &f.name,
            &f.head_user_id,
            &f.head_name,
            &f.head_profile_pic_url,
            &f.team_member_ids,
            &data.services,
            &data.created,
            &data.updated,
        ];
        let op = if let Some(row) = previous {
            args.push(&row.id);
            update
        } else {
            insert
        };
        let row = decode(
            tx.query_one(&format!("{op} RETURNING {COLUMNS}"), &args)
                .map_err(database)?,
        )?;
        scoped(org, &row.organisation)?;
        tx.commit().map_err(database)?;
        Ok(Change {
            row,
            previous_head: previous.and_then(|r| r.data.fields.head_user_id.clone()),
            created: previous.is_none(),
        })
    }
    fn rows(&mut self, org: &str) -> Result<Vec<Row>> {
        self.check(org)?;
        // Preserve the original list order.
        self.db
            .query(
                &format!(
                    r#"SELECT {COLUMNS} FROM "Speciality"
            WHERE "organisationId"=$1"#
                ),
                &[&org],
            )
            .map_err(database)?
            .into_iter()
            .map(decode)
            .collect()
    }
    fn archive(&mut self, org: &str) -> Result<()> {
        self.check(org)?;
        let mut tx = mutation(self.db, org)?;
        tx.execute(
            r#"UPDATE "Speciality"
            SET "isActive"=false,"updatedAt"=statement_timestamp() AT TIME ZONE 'UTC'
            WHERE "organisationId"=$1"#,
            &[&org],
        )
        .map_err(database)?;
        tx.commit().map_err(database)
    }
    fn remove(&mut self, org: &str, row: &Row) -> Result<()> {
        self.check(org)?;
        let mut tx = mutation(self.db, org)?;
        lock(&mut tx, org, row, self.observed.take())?;
        links(&mut tx, org, &row.id)?;
        tx.query_one(
            r#"DELETE FROM "Speciality"
            WHERE "organisationId"=$1
            AND id=$2 RETURNING id"#,
            &[&org, &row.id],
        )
        .map_err(database)?;
        tx.commit().map_err(database)?;
        self.deleted = Some(row.clone());
        Ok(())
    }
    fn unlink_rooms(&mut self, org: &str, id: &str) -> Result<()> {
        self.check(org)?;
        // A retired FHIR alias cannot identify a different speciality.
        let mut tx = mutation(self.db, org)?;
        if let Some(r) = &self.deleted
            && (r.id == id || r.key() == id)
        {
            if !tx
                .query(
                    r#"SELECT id FROM "OrganisationRoomSpeciality"
            WHERE "specialityId"=$1"#,
                    &[&r.id],
                )
                .map_err(database)?
                .is_empty()
            {
                return Err(conflict());
            }
        } else {
            tx.query_opt(
                r#"SELECT id FROM "Speciality"
            WHERE id=$1
            AND "organisationId"=$2
            FOR UPDATE"#,
                &[&id, &org],
            )
            .map_err(database)?
            .ok_or_else(forbidden)?;
            links(&mut tx, org, id)?;
            tx.execute(
                r#"DELETE FROM "OrganisationRoomSpeciality"
            WHERE "organisationId"=$1
            AND "specialityId"=$2"#,
                &[&org, &id],
            )
            .map_err(database)?;
        }
        tx.commit().map_err(database)
    }
}
impl<H: Notifications> Notifications for Storage<'_, H> {
    fn head_assigned(&mut self, intent: HeadAssigned<'_>) -> Result<()> {
        self.host.head_assigned(intent)
    }
}
impl<H: Services> Services for Storage<'_, H> {
    fn active_services(&mut self, org: &str, key: &str) -> Result<Vec<Related>> {
        self.check(org)?;
        self.host.active_services(org, key)
    }
    fn archive_services(&mut self, org: &str, key: &str) -> Result<()> {
        self.check(org)?;
        self.host.archive_services(org, key)
    }
}
impl<H: Directory> Directory for Storage<'_, H> {
    fn summary(&mut self, org: &str, id: &str) -> Result<Summary> {
        self.check(org)?;
        self.host.summary(org, id)
    }
    fn list(&mut self, org: &str, filter: Filter<'_>) -> Result<Vec<Summary>> {
        self.check(org)?;
        self.host.list(org, filter)
    }
}
impl<H: Catalog> Catalog for Storage<'_, H> {
    fn save(&mut self, org: &str, id: Option<&str>, fields: Fields, active: bool) -> Result<Saved> {
        self.check(org)?;
        self.host.save(org, id, fields, active)
    }
    fn delete(&mut self, org: &str, id: &str) -> Result<()> {
        self.check(org)?;
        self.host.delete(org, id)
    }
}
