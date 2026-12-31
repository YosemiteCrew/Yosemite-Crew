//! Store patient flags in the same practice transaction as the staff request.
use super::{Request, Response, Store, WebAuth, field, membership::Practitioner, read_json};
use crate::patient_flags::{
    self as flags, Access, Audit, Change, Filter, Flag, NewFlag, ResultOf, Snapshot, Unavailable,
    Write,
};
use serde_json::{Value, json};
use uuid::Uuid;
use yc_shared::{companion::Date, ecma_whitespace};

struct Records<'a, 'db> {
    db: &'a Store<'db>,
    actor: &'a str,
    request: &'a Request<'a>,
}

pub(super) fn handle(auth: &Practitioner<'_, '_>, request: &Request<'_>) -> Option<Response> {
    let mut records = Records {
        db: auth.store,
        actor: auth.user,
        request,
    };
    let reply = flags::try_handle(
        &mut records,
        request.method,
        request.path,
        request.query,
        request.body,
    )?;
    Some(Response {
        status: reply.status,
        body: reply.body,
    })
}

impl From<super::StorageError> for Unavailable {
    fn from(_: super::StorageError) -> Self {
        Self
    }
}

impl flags::Store for Records<'_, '_> {
    fn practice(&mut self, org: &str) -> ResultOf<Access> {
        let auth = Practitioner {
            user: self.actor,
            store: self.db,
        };
        let Some(permissions) = auth.permissions(self.actor, org)? else {
            return Ok(Access::Inactive);
        };
        Ok(Access::Active {
            organisation_id: org.to_owned(),
            user_id: self.actor.to_owned(),
            permissions,
        })
    }

    fn active_patient(&mut self, org: &str, patient: &str) -> ResultOf<bool> {
        let matches = self.db.query(
            r#"SELECT id FROM "PatientOrganisation"
               WHERE "organisationId"=$1 AND "patientId"=$2 AND status='ACTIVE'
               LIMIT 1 FOR SHARE"#,
            &[&org, &patient],
        )?;
        Ok(!matches.is_empty())
    }

    fn insert(&mut self, data: &NewFlag) -> ResultOf<Option<Flag>> {
        // active_patient holds the patient's shared row lock through commit.
        let id = Uuid::new_v4().to_string();
        let rows = self.db.query(
            r#"INSERT INTO "PatientFlag" AS f
              (id, "organisationId", "patientId", "flagType", severity, title, description,
               "createdBy", "createdAt", "updatedAt")
              VALUES ($1,$2,$3,($4::jsonb->>'flagType')::"PatientFlagType",
                ($4->>'severity')::"FlagSeverity",$5,$6,$7,$8,$8)
              RETURNING row_to_json(f) AS flag"#,
            &[
                &id,
                &data.organisation_id,
                &data.patient_id,
                &json!(data),
                &data.title,
                &data.description,
                &data.created_by,
                &self.request.now.0,
            ],
        )?;
        let row = rows.first().ok_or(Unavailable)?;
        Ok(Some(read_json(row, "flag")?))
    }

    fn find(&mut self, org: &str, id: &str) -> ResultOf<Option<Snapshot>> {
        let rows = self.db.query(
            r#"SELECT row_to_json(f) AS flag, xmin::text AS revision FROM "PatientFlag" f
               WHERE "organisationId"=$1 AND id=$2"#,
            &[&org, &id],
        )?;
        rows.first()
            .map(|row| {
                Ok(Snapshot {
                    flag: read_json(row, "flag")?,
                    revision: field(row, "revision")?,
                })
            })
            .transpose()
    }

    fn list(&mut self, filter: &Filter) -> ResultOf<Vec<Flag>> {
        // The HTTP parser represents repeated keys with null. A duplicate
        // scalar filter must not silently expand the result to all patients.
        if ["patientId", "flagType", "severity"]
            .iter()
            .any(|k| self.request.query.get(*k) == Some(&Value::Null))
        {
            return Err(Unavailable);
        }
        let rows = self.db.query(
            r#"SELECT row_to_json(f) AS flag FROM "PatientFlag" f
               WHERE "organisationId"=$1
                 AND ($2::text IS NULL OR "patientId"=$2)
                 AND (NOT ($3::jsonb ? 'flagType') OR "flagType"=($3->>'flagType')::"PatientFlagType")
                 AND (NOT ($3 ? 'severity') OR severity=($3->>'severity')::"FlagSeverity")
                 AND ($4::boolean IS NULL OR "isActive"=$4)
               ORDER BY severity DESC, "createdAt" DESC"#,
            &[
                &filter.organisation_id,
                &filter.patient_id,
                &json!(filter),
                &filter.is_active,
            ],
        )?;
        rows.iter().map(|r| Ok(read_json(r, "flag")?)).collect()
    }

    fn compare_and_write(&mut self, expected: &Snapshot, change: &Change) -> ResultOf<Write> {
        let old = &expected.flag;
        if !self.active_patient(&old.organisation_id, &old.patient_id)? {
            return Ok(Write::Missing);
        }
        let update = json!(change);
        if update == json!({}) {
            return Ok(Write::Applied(Box::new(old.clone())));
        }
        let rows = self.db.query(
            r#"UPDATE "PatientFlag" AS f SET
                "flagType"=COALESCE(($5::jsonb->>'flagType')::"PatientFlagType","flagType"),
                severity=COALESCE(($5->>'severity')::"FlagSeverity",severity),
                title=COALESCE($5->>'title',title),
                description=COALESCE($5->>'description',description),
                "isActive"=COALESCE(($5->>'isActive')::boolean,"isActive"),
                "resolvedAt"=CASE WHEN $5 ? 'resolvedAt' THEN $6 ELSE "resolvedAt" END,
                "resolvedBy"=CASE WHEN $5 ? 'resolvedBy' THEN $5->>'resolvedBy' ELSE "resolvedBy" END,
                "updatedAt"=$6
               WHERE "organisationId"=$1 AND id=$2 AND "patientId"=$3
                 AND xmin::text=$4 AND "isActive"
               RETURNING row_to_json(f) AS flag"#,
            &[
                &old.organisation_id,
                &old.id,
                &old.patient_id,
                &expected.revision,
                &update,
                &self.request.now.0,
            ],
        )?;
        match rows.first() {
            None => Ok(Write::Stale),
            Some(row) => Ok(Write::Applied(Box::new(read_json(row, "flag")?))),
        }
    }

    fn now(&self) -> Date {
        Date::from_unix_ms(self.request.now.millis())
            .expect("A civil timestamp fits the date range")
    }

    fn record_safely(&mut self, intent: Audit<'_>) -> ResultOf<()> {
        let org = intent.organisation_id.trim_matches(ecma_whitespace);
        let patient = intent.patient_id.trim_matches(ecma_whitespace);
        if [org, patient]
            .iter()
            .any(|id| id.is_empty() || id.contains(['.', '$']))
        {
            return Err(Unavailable);
        }
        self.db.write(
            r#"INSERT INTO "AuditTrail"
              (id,"organisationId","patientId","eventType","actorType","actorId","actorName",
               "entityType","entityId",metadata,"occurredAt","createdAt","updatedAt")
              VALUES ($1,$2,$3,$4::text::"AuditEventType",'PMS_USER',$5,
                (SELECT NULLIF(concat_ws(' ',NULLIF("firstName",''),NULLIF("lastName",'')),'')
                 FROM "User" WHERE "userId"=$5 LIMIT 1),
                 'COMPANION',$6,$7,$8,$8,$8)"#,
            &[
                &Uuid::new_v4().to_string(),
                &org,
                &patient,
                &intent.event_type,
                &intent.actor_id,
                &intent.entity_id,
                &json!(intent.metadata),
                &self.request.now.0,
            ],
            Some(1),
        )?;
        Ok(())
    }
}
