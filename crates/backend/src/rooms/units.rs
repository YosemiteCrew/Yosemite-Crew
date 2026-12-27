//! Unit and group service. Wrap a client or caller-owned transaction.
//! Room actions are handled separately by the host.
use super::{Failure, Operation, Records, Storage};
use postgres::{GenericClient, Transaction};
use serde_json::{Value as V, json};
use yc_shared::{
    ecma_whitespace,
    rooms::Kind::{self, Group, Room, Unit},
};

pub struct Units<'a, C>(pub &'a mut C);
type Result<T> = std::result::Result<T, Failure>;
fn db(_: postgres::Error) -> Failure {
    Failure::Unexpected
}
fn error(code: u16, message: impl Into<String>) -> Failure {
    Failure::Service(code, message.into())
}
fn clean(s: &str) -> &str {
    s.trim_matches(ecma_whitespace)
}
fn required<'a>(s: Option<&'a str>, key: &str) -> Result<&'a str> {
    let s = s
        .map(clean)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| error(400, format!("{key} is required.")))?;
    if s.contains('$') {
        return Err(error(400, format!("Invalid character in {key}.")));
    }
    Ok(s)
}
fn optional(v: &V) -> Result<Option<&str>> {
    if v.is_null() {
        return Ok(None);
    }
    Ok(Some(clean(
        v.as_str()
            .ok_or_else(|| error(400, "Invalid string value."))?,
    ))
    .filter(|x| !x.is_empty()))
}
fn strict(v: &V, key: &str) -> Result<Vec<String>> {
    if v.is_null() {
        return Ok(vec![]);
    }
    let a = v
        .as_array()
        .ok_or_else(|| error(400, format!("{key} must be an array.")))?;
    let mut result = vec![];
    for (i, x) in a.iter().enumerate() {
        let s = clean(
            x.as_str()
                .ok_or_else(|| error(400, format!("{key} at index {i} must be a string.")))?,
        );
        if s.is_empty() {
            return Err(error(400, format!("{key} at index {i} cannot be empty.")));
        }
        if !result.iter().any(|old| old == s) {
            result.push(s.to_owned())
        }
    }
    Ok(result)
}
fn table(k: Kind) -> &'static str {
    match k {
        Unit => "RoomUnit",
        Group => "RoomUnitGroup",
        Room => "OrganisationRoom",
    }
}
fn domain(mut x: V) -> V {
    if let Some(a) = x["speciesConstraints"].as_array_mut() {
        a.retain(|v| v.as_str().is_some_and(|s| !clean(s).is_empty()))
    } else {
        x["speciesConstraints"] = V::Null
    }
    x.as_object_mut()
        .unwrap()
        .retain(|k, v| !v.is_null() && k != "createdAt" && k != "updatedAt");
    x
}
impl<C: GenericClient> Storage for Units<'_, C> {
    fn owner(&mut self, org: &str, k: Kind, id: &str) -> Result<Option<String>> {
        let sql = format!(
            r#"SELECT "organisationId" FROM "{}" WHERE id=$1 AND "organisationId"=$2"#,
            table(k)
        );
        Ok(self
            .0
            .query_opt(&sql, &[&clean(id), &org])
            .map_err(db)?
            .map(|r| r.get(0)))
    }
    fn execute(&mut self, org: &str, k: Kind, op: Operation<'_>) -> Result<Records> {
        if k == Room {
            return Err(Failure::Unexpected);
        }
        if org != clean(org) {
            return Err(error(403, "Forbidden"));
        }
        let org = required(Some(org), "organisationId")?;
        let mut tx = self.0.transaction().map_err(db)?;
        let result = match op {
            Operation::Units {
                room,
                group,
                active,
            } => {
                let filter =
                    |s: Option<&str>| s.map(clean).filter(|s| !s.is_empty()).map(str::to_owned);
                let room = filter(room);
                let rows = if k == Unit {
                    tx.query(
                        r#"
            SELECT to_jsonb(u)||jsonb_build_object('isOccupied',EXISTS(
                SELECT FROM "Admission" a
                WHERE a."organisationId"=$1 AND a."dischargedAt" IS NULL
                AND a."unitId"=u.id))            FROM "RoomUnit" u
            WHERE "organisationId"=$1
            AND ($2::text IS NULL OR "roomId"=$2)
            AND ($3::boolean IS NULL OR "isActive"=$3)
            AND ($4::text IS NULL OR "unitGroupId"=$4)
            ORDER BY "displayName""#,
                        &[&org, &room, &active, &filter(group)],
                    )
                } else {
                    tx.query(
                        r#"
            SELECT to_jsonb(g)
            FROM "RoomUnitGroup" g
            WHERE "organisationId"=$1
            AND ($2::text IS NULL OR "roomId"=$2)
            AND ($3::boolean IS NULL OR "isActive"=$3)
            ORDER BY "roomId",name"#,
                        &[&org, &room, &active],
                    )
                }
                .map_err(db)?;
                Records::Many(rows.iter().map(|r| domain(r.get(0))).collect())
            }
            Operation::Create(input) => Records::One(save(&mut tx, k, org, None, input)?),
            Operation::Update(id, input) => Records::One(save(&mut tx, k, org, Some(id), input)?),
            Operation::Delete(id) => {
                let old = current(&mut tx, k, org, id)?;
                let id = old["id"].as_str().unwrap();
                // Guard foreign rows that an FK cascade or SET NULL would otherwise touch.
                let sql = if k == Group {
                    r#"SELECT EXISTS(SELECT FROM "RoomUnit" WHERE "unitGroupId"=$1 AND "organisationId"<>$2)"#
                } else {
                    r#"
            SELECT EXISTS(SELECT FROM "Admission" a
                WHERE a."organisationId"<>$2 AND
                (a."unitId"=$1 OR EXISTS(SELECT FROM "RoomUnitAssignment" s
                    WHERE s."unitId"=$1
                    AND a."encounterId" IN (s."admissionId",s."encounterId"))))"#
                };
                if tx
                    .query_one(sql, &[&id, &org])
                    .map_err(db)?
                    .get::<_, bool>(0)
                {
                    return Err(error(403, "Forbidden"));
                }
                let sql = format!(
                    r#"DELETE FROM "{}" t WHERE id=$1 AND "organisationId"=$2 RETURNING to_jsonb(t)"#,
                    table(k)
                );
                Records::One(domain(tx.query_one(&sql, &[&id, &org]).map_err(db)?.get(0)))
            }
            _ => return Err(Failure::Unexpected),
        };
        tx.commit().map_err(db)?;
        Ok(result)
    }
}
fn current(tx: &mut Transaction<'_>, k: Kind, org: &str, id: &str) -> Result<V> {
    let id = required(Some(id), if k == Unit { "unitId" } else { "groupId" })?;
    let sql = format!(
        r#"SELECT to_jsonb(t) FROM "{}" t WHERE id=$1 AND "organisationId"=$2 FOR UPDATE"#,
        table(k)
    );
    tx.query_opt(&sql, &[&id, &org])
        .map_err(db)?
        .map(|r| r.get(0))
        .ok_or_else(|| {
            error(
                404,
                if k == Unit {
                    "Room unit not found."
                } else {
                    "Room unit group not found."
                },
            )
        })
}
fn count(v: &V, old: &V) -> Result<i32> {
    let n = v
        .as_f64()
        .filter(|x| x.fract() == 0.)
        .or_else(|| old["unitCount"].as_f64())
        .unwrap_or(0.);
    if n <= 0. {
        return Err(error(400, "unitCount must be greater than 0."));
    }
    if n > i32::MAX as f64 {
        return Err(Failure::Unexpected);
    }
    Ok(n as i32)
}
fn save(tx: &mut Transaction<'_>, k: Kind, org: &str, id: Option<&str>, v: V) -> Result<V> {
    let old = match id {
        Some(id) => current(tx, k, org, id)?,
        None => V::Null,
    };
    let field = |key: &str| v.get(key).unwrap_or(&old[key]);
    let room = if id.is_some() {
        optional(&v["roomId"])?.unwrap_or(old["roomId"].as_str().unwrap())
    } else {
        required(v["roomId"].as_str(), "roomId")?
    };
    // The legacy services validate required fields before room lookup on create,
    // but check existing links and room type first on update.
    let validate = || {
        if k == Unit {
            required(field("code").as_str(), "code")?;
            required(field("displayName").as_str(), "displayName")?;
            Ok(0)
        } else {
            if id.is_none() {
                required(v["name"].as_str(), "name")?;
            }
            let n = count(&v["unitCount"], &old)?;
            required(field("name").as_str(), "name")?;
            Ok(n)
        }
    };
    let initial = if id.is_none() {
        Some(validate()?)
    } else {
        None
    };
    let row = tx
        .query_opt(
            r#"SELECT type::text FROM "OrganisationRoom"
            WHERE id=$1 AND "organisationId"=$2 FOR SHARE"#,
            &[&room, &org],
        )
        .map_err(db)?
        .ok_or_else(|| error(404, "Organisation room not found."))?;
    if (old["roomId"] != room || v["isActive"] != false)
        && !matches!(
            row.get::<_, &str>(0),
            "ICU" | "INPATIENT" | "ISOLATION" | "BOARDING"
        )
    {
        return Err(error(
            409,
            "Units are only supported for ICU, Inpatient, Isolation and Boarding rooms.",
        ));
    }
    let mut group = None;
    if k == Unit {
        group = optional(field("unitGroupId"))?;
        if let Some(g) = group {
            let lookup = if id.is_none() {
                v["unitGroupId"].as_str().unwrap()
            } else {
                g
            };
            let link = tx
                .query_opt(
                    r#"SELECT "roomId" FROM "RoomUnitGroup"
            WHERE id=$1 AND "organisationId"=$2 FOR SHARE"#,
                    &[&lookup, &org],
                )
                .map_err(db)?
                .ok_or_else(|| error(404, "Room unit group not found."))?;
            if link.get::<_, &str>(0) != room {
                return Err(error(409, "Room unit group room mismatch."));
            }
        }
    }
    let n = match initial {
        Some(n) => n,
        None => validate()?,
    };
    let size = optional(field("size"))?;
    let active = match field("isActive") {
        V::Null => true,
        V::Bool(b) => *b,
        _ => return Err(Failure::Unexpected),
    };
    let species = &v["speciesConstraints"];
    let id = old["id"].as_str();
    let row = if k == Unit {
        let code = clean(field("code").as_str().unwrap());
        let name = clean(field("displayName").as_str().unwrap());
        let species = if species.is_null() && id.is_none() {
            Some(json!([]))
        } else {
            v.get("speciesConstraints")
                .filter(|x| !x.is_null())
                .cloned()
        };
        let sql = if id.is_some() { CHANGE_UNIT } else { NEW_UNIT };
        tx.query_one(
            sql,
            &[
                &org, &room, &group, &code, &name, &size, &species, &active, &id,
            ],
        )
    } else {
        let name = clean(field("name").as_str().unwrap());
        let list = |key: &str| -> Result<V> {
            if id.is_some() && v.get(key).is_none() {
                Ok(old[key].clone())
            } else {
                Ok(json!(strict(&v[key], key)?))
            }
        };
        let species = if id.is_some() && v.get("speciesConstraints").is_none() {
            None
        } else {
            Some(list("speciesConstraints")?)
        };
        let capabilities: V = list("capabilities")?;
        let sql = if id.is_some() {
            CHANGE_GROUP
        } else {
            NEW_GROUP
        };
        tx.query_one(
            sql,
            &[
                &org,
                &room,
                &name,
                &size,
                &n,
                &species,
                &capabilities,
                &active,
                &id,
            ],
        )
    }
    .map_err(db)?;
    Ok(domain(row.get(0)))
}

const CHANGE_UNIT: &str = r#"
            UPDATE "RoomUnit" AS u
            SET "roomId"=$2,"unitGroupId"=$3,code=$4,"displayName"=$5,size=$6,
            "speciesConstraints"=COALESCE($7,"speciesConstraints"),"isActive"=$8,"updatedAt"=timezone('UTC',clock_timestamp())
            WHERE "organisationId"=$1
            AND id=$9
            RETURNING to_jsonb(u)"#;

const NEW_UNIT: &str = r#"
            INSERT INTO "RoomUnit" AS u ("organisationId","roomId","unitGroupId",code,"displayName",size,
            "speciesConstraints","isActive",id,"updatedAt","createdAt")
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8,COALESCE($9,gen_random_uuid()::text),
            timezone('UTC',statement_timestamp()),
            timezone('UTC',statement_timestamp()))
            RETURNING to_jsonb(u)"#;

const CHANGE_GROUP: &str = r#"
            UPDATE "RoomUnitGroup" AS g
            SET "roomId"=$2,name=$3,size=$4,"unitCount"=$5,
            "speciesConstraints"=COALESCE($6,"speciesConstraints"),capabilities=ARRAY(SELECT jsonb_array_elements_text($7)),"isActive"=$8,"updatedAt"=timezone('UTC',clock_timestamp())
            WHERE "organisationId"=$1
            AND id=$9
            RETURNING to_jsonb(g)"#;

const NEW_GROUP: &str = r#"
            INSERT INTO "RoomUnitGroup" AS g ("organisationId","roomId",name,size,"unitCount",
            "speciesConstraints",capabilities,"isActive",id,"updatedAt","createdAt")
            VALUES ($1,$2,$3,$4,$5,$6,ARRAY(SELECT jsonb_array_elements_text($7)),$8,COALESCE($9,gen_random_uuid()::text),
            timezone('UTC',statement_timestamp()),
            timezone('UTC',statement_timestamp()))
            RETURNING to_jsonb(g)"#;
