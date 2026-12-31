//! Room operations on a client or caller transaction. Only host grants select the practice.
use super::fields::{Result, clean, db, error, optional, required, strict};
use super::{Failure, Operation, Records, Storage, units::Units as Hierarchy};
use postgres::{GenericClient, Transaction};
use serde_json::{Value as V, json};
use yc_shared::{ecma_whitespace, rooms::Kind};

pub struct Locations<'a, C>(pub &'a mut C);
const SPECIAL: &str = "assignedSpecialiteis";
const STAFF: &str = "assignedStaffs";
fn invalid(s: impl Into<String>) -> Failure {
    error(400, s)
}
fn missing() -> Failure {
    error(404, "Organisation room not found.")
}
fn token(s: &str) -> String {
    let mut t = String::new();
    for c in clean(s).to_uppercase().chars() {
        if ecma_whitespace(c) || c == '-' || c == '_' {
            if !t.ends_with('_') {
                t.push('_')
            }
        } else {
            t.push(c)
        }
    }
    t
}
fn references(v: &V, key: &str) -> Result<Vec<String>> {
    if v.is_null() {
        return Ok(vec![]);
    }
    let mut ids = vec![];
    for (i, r) in v
        .as_array()
        .ok_or_else(|| invalid(format!("{key} must be an array.")))?
        .iter()
        .enumerate()
    {
        let prefix = format!("{key} at index {i}");
        if !r.is_object() && !r.is_array() {
            return Err(invalid(format!("{prefix} must be an object.")));
        }
        let id = clean(r["id"].as_str().unwrap_or_default());
        if id.is_empty() {
            return Err(invalid(format!("{prefix} must have an id.")));
        }
        if clean(r["name"].as_str().unwrap_or_default()).is_empty() {
            return Err(invalid(format!("{prefix} must have a name.")));
        }
        if !ids.iter().any(|x| x == id) {
            ids.push(id.to_owned())
        }
    }
    Ok(ids)
}
fn code(
    tx: &mut Transaction,
    org: &str,
    id: Option<&str>,
    name: &str,
    input: &V,
) -> Result<String> {
    let explicit = optional(input)?;
    if explicit.is_some_and(|s| s.contains('$')) {
        return Err(invalid("Invalid character in code."));
    }
    let slug = name
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let base = explicit.unwrap_or(if slug.is_empty() { "room" } else { &slug });
    let sql = r#"SELECT c FROM generate_series(1,$4::int) n
 CROSS JOIN LATERAL (SELECT CASE WHEN n=1 THEN $2::text ELSE $2||'-'||n END c) candidate
 WHERE NOT EXISTS (SELECT FROM "OrganisationRoom" WHERE "organisationId"=$1 AND code=c AND id IS DISTINCT FROM $3)
 ORDER BY n LIMIT 1"#;
    tx.query_opt(
        sql,
        &[&org, &base, &id, &if explicit.is_some() { 1 } else { 1000 }],
    )
    .map_err(db)?
    .map(|r| r.get(0))
    .ok_or_else(|| {
        error(
            409,
            if explicit.is_some() {
                "Room code must be unique within the organisation."
            } else {
                "Unable to generate a unique room code."
            },
        )
    })
}
fn normalize(tx: &mut Transaction, org: &str, id: Option<&str>, v: &V) -> Result<V> {
    let name = required(v["name"].as_str(), "name")?;
    let kind = token(
        v["type"]
            .as_str()
            .ok_or_else(|| invalid("Room type is required."))?,
    );
    let kind = match kind.as_str() {
        "EXAM" | "EXAMROOM" => "EXAM_ROOM",
        "WAITINGAREA" | "WAITING_AREA" => "WAITING",
        "EXAM_ROOM" | "TREATMENT" | "SURGERY" | "DENTAL" | "IMAGING" | "WAITING" | "GROOMING"
        | "ICU" | "INPATIENT" | "ISOLATION" | "BOARDING" | "RECEPTION" | "CONSULTATION" => &kind,
        _ => {
            return Err(invalid(
                "Room type must be one of: EXAM_ROOM, TREATMENT, SURGERY, DENTAL, IMAGING, WAITING, GROOMING, ICU, INPATIENT, ISOLATION, BOARDING, RECEPTION, CONSULTATION.",
            ));
        }
    };
    let code = code(tx, org, id, name, &v["code"])?;
    let description = optional(&v["description"])?;
    let status = match &v["occupancyStatus"] {
        V::Null => "VACANT".to_owned(),
        V::String(s) => token(s),
        _ => return Err(invalid("Occupancy status is required.")),
    };
    if !matches!(status.as_str(), "VACANT" | "OCCUPIED") {
        return Err(invalid(
            "Occupancy status must be one of: VACANT, OCCUPIED.",
        ));
    }
    let mode = optional(&v["availabilityMode"])
        .map_err(|_| invalid("Availability mode must be a string."))?
        .unwrap_or("ALL_DAY")
        .to_uppercase();
    if !matches!(mode.as_str(), "WORKING_HOURS" | "CUSTOM" | "ALL_DAY") {
        return Err(invalid("Invalid availability mode."));
    }
    let days = strict(&v["availabilityDays"], "availabilityDays")?;
    let start = optional(&v["availabilityStartTime"])?;
    let end = optional(&v["availabilityEndTime"])?;
    let capabilities = strict(&v["capabilities"], "capabilities")?;
    Ok(
        json!({"organisationId":org,"name":name,"type":kind,"code":code,"description":description,
 "occupancyStatus":status,"availableNow":v["availableNow"].as_bool().unwrap_or(true),"availabilityMode":mode,
 "availabilityDays":days,"availabilityStartTime":start,"availabilityEndTime":end,"capabilities":capabilities,"isActive":true}),
    )
}

// Lock reference rows until the room and both link sets have been replaced.
fn replace(tx: &mut Transaction, org: &str, id: &str, ids: &[String], staff: bool) -> Result<()> {
    let (table, column, label, query) = if staff {
        (
            "OrganisationRoomStaff",
            "staffUserId",
            "staff",
            r#"SELECT "userId",true FROM "User" WHERE "userId"=ANY($1) FOR SHARE"#,
        )
    } else {
        (
            "OrganisationRoomSpeciality",
            "specialityId",
            "speciality",
            r#"SELECT id,"organisationId"=$2 FROM "Speciality" WHERE id=ANY($1) FOR SHARE"#,
        )
    };
    let rows = if staff {
        tx.query(query, &[&ids])
    } else {
        tx.query(query, &[&ids, &org])
    }
    .map_err(db)?;
    let absent: Vec<_> = ids
        .iter()
        .filter(|x| !rows.iter().any(|r| r.get::<_, &str>(0) == *x))
        .cloned()
        .collect();
    if !absent.is_empty() {
        return Err(invalid(format!(
            "Invalid {label} reference(s): {}",
            absent.join(", ")
        )));
    }
    let (title, bad) = if staff {
        let members=tx.query(r#"SELECT "practitionerReference" FROM "UserOrganization" WHERE active
 AND "organizationReference" IN ($1,'Organization/'||$1)
 AND "practitionerReference" IN (SELECT p||i FROM unnest($2::text[]) i CROSS JOIN unnest(ARRAY['','Practitioner/','User/']) p) FOR SHARE"#,&[&org,&ids]).map_err(db)?;
        (
            "Staff",
            ids.iter()
                .filter(|x| {
                    !members
                        .iter()
                        .any(|r| r.get::<_, &str>(0).rsplit('/').next() == Some(x))
                })
                .cloned()
                .collect::<Vec<String>>(),
        )
    } else {
        (
            "Speciality",
            rows.iter()
                .filter(|r| !r.get::<_, bool>(1))
                .map(|r| r.get(0))
                .collect(),
        )
    };
    if !bad.is_empty() {
        return Err(invalid(format!(
            "{title} must belong to the organisation: {}",
            bad.join(", ")
        )));
    }
    tx.execute(
        &format!(r#"DELETE FROM "{table}" WHERE "organisationId"=$1 AND "roomId"=$2"#),
        &[&org, &id],
    )
    .map_err(db)?;
    tx.execute(&format!(r#"INSERT INTO "{table}" (id,"organisationId","roomId","{column}","updatedAt")
 SELECT gen_random_uuid()::text,$1,$2,i,timezone('UTC',statement_timestamp()) FROM unnest($3::text[]) i"#),&[&org,&id,&ids]).map_err(db)?;
    Ok(())
}

fn save(tx: &mut Transaction, org: &str, id: Option<&str>, mut input: V) -> Result<String> {
    if !input.is_object() {
        return Err(invalid("name is required."));
    }
    if let Some(key) = id {
        let current = detail(tx, org, key)?;
        for (k, v) in current.as_object().unwrap() {
            if k != "code" && input[k].is_null() && !(k == "description" && input.get(k).is_some())
            {
                input[k] = v.clone();
            }
        }
    }
    let data = normalize(tx, org, id, &input)?;
    let specs = references(&input[SPECIAL], SPECIAL)?;
    let staff = references(&input[STAFF], STAFF)?;
    let fields = r#"name,type,code,description,"occupancyStatus","availableNow","availabilityMode","availabilityDays","availabilityStartTime","availabilityEndTime",capabilities,"isActive""#;
    let source = r#"jsonb_populate_record(NULL::"OrganisationRoom",$1)"#;
    let row=if let Some(id)=id{
 tx.query_opt(&format!(r#"UPDATE "OrganisationRoom" SET ({fields})=(SELECT {fields} FROM {source}),
 "updatedAt"=timezone('UTC',statement_timestamp()) WHERE "organisationId"=$2 AND id=$3 RETURNING id"#),&[&data,&org,&id])
 }else{
 tx.query_opt(&format!(r#"INSERT INTO "OrganisationRoom" (id,"organisationId",{fields},"updatedAt")
 SELECT gen_random_uuid()::text,$2,{fields},timezone('UTC',statement_timestamp()) FROM {source} RETURNING id"#),&[&data,&org])
 }.map_err(db)?.ok_or_else(missing)?;
    let key = row.get::<_, String>(0);
    replace(tx, org, &key, &specs, false)?;
    replace(tx, org, &key, &staff, true)?;
    Ok(key)
}

// One snapshot for rooms, links and capacity, even at READ COMMITTED.
const READ: &str = r#"SELECT to_jsonb(r),
 (SELECT jsonb_agg(jsonb_build_object('id',l."specialityId",'name',coalesce(s.name,l."specialityId")) ORDER BY l."specialityId")
 FROM "OrganisationRoomSpeciality" l LEFT JOIN "Speciality" s ON s.id=l."specialityId" AND s."organisationId"=$1
 WHERE l."roomId"=r.id AND l."organisationId"=$1),
 (SELECT jsonb_agg(jsonb_build_object('id',l."staffUserId",'name',concat_ws(' ',u."firstName",u."lastName")) ORDER BY l."staffUserId")
 FROM "OrganisationRoomStaff" l LEFT JOIN "User" u ON u."userId"=l."staffUserId"
 AND EXISTS (SELECT FROM "UserOrganization" m WHERE m.active
 AND m."organizationReference" IN ($1,'Organization/'||$1)
 AND m."practitionerReference" IN (u."userId",'Practitioner/'||u."userId",'User/'||u."userId"))
 WHERE l."roomId"=r.id AND l."organisationId"=$1),
 (SELECT jsonb_agg(to_jsonb(u) || jsonb_build_object('isOccupied',EXISTS(
 SELECT FROM "Admission" a WHERE a."organisationId"=$1 AND a."unitId"=u.id AND a."dischargedAt" IS NULL))
 ORDER BY u."displayName") FROM "RoomUnit" u WHERE u."roomId"=r.id AND u."organisationId"=$1),
 (SELECT jsonb_agg(to_jsonb(g) ORDER BY g.name) FROM "RoomUnitGroup" g WHERE g."roomId"=r.id AND g."organisationId"=$1)
 FROM "OrganisationRoom" r WHERE r."organisationId"=$1 AND ($2::text IS NULL OR r.id=$2) ORDER BY r.name"#;
fn record(mut v: V) -> Result<V> {
    v.as_object_mut().unwrap().retain(|_, x| !x.is_null());
    for key in ["createdAt", "updatedAt"] {
        let t = v[key].as_str().unwrap();
        v[key] = json!(format!(
            "{}.{:0<3}Z",
            t.get(..19).ok_or(Failure::Unexpected)?,
            t.get(20..).unwrap_or_default()
        ));
    }
    v[SPECIAL] = json!([]);
    v[STAFF] = json!([]);
    Ok(v)
}
fn child(v: &mut V) {
    let mut species = vec![];
    for item in v["speciesConstraints"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(V::as_str)
    {
        let name = clean(item).to_lowercase();
        if !name.is_empty() && !species.contains(&name) {
            species.push(name)
        }
    }
    v["speciesConstraints"] = json!(species);
    for key in [
        "organisationId",
        "roomId",
        "createdAt",
        "updatedAt",
        "unitGroupId",
    ] {
        v.as_object_mut().unwrap().remove(key);
    }
}
fn read(
    tx: &mut Transaction,
    org: &str,
    id: Option<&str>,
    vacant: bool,
    summary: bool,
) -> Result<Vec<V>> {
    let mut out = vec![];
    for row in tx.query(READ, &[&org, &id]).map_err(db)? {
        let mut v = record(row.get(0))?;
        let array = |i: usize| row.get::<_, Option<V>>(i).unwrap_or(json!([]));
        v[SPECIAL] = array(1);
        v[STAFF] = array(2);
        for staff in v[STAFF].as_array_mut().unwrap() {
            let name = clean(staff["name"].as_str().unwrap());
            staff["name"] = if name.is_empty() {
                staff["id"].clone()
            } else {
                json!(name)
            };
        }
        if summary {
            let mut units = array(3);
            let mut groups = array(4);
            let us = units.as_array_mut().unwrap();
            let gs = groups.as_array_mut().unwrap();
            let mut total = if gs.is_empty() { us.len() as i64 } else { 0 };
            for group in gs {
                let n = group["unitCount"].as_i64().unwrap();
                total += n.max(0);
                let used = us
                    .iter()
                    .filter(|u| {
                        u["unitGroupId"] == group["id"]
                            && u["isActive"] == true
                            && u["isOccupied"] == true
                    })
                    .count() as i64;
                group["occupiedCount"] = json!(used);
                group["vacantCount"] = json!((n - used).max(0));
                child(group);
            }
            let occupied = us.iter().filter(|u| u["isOccupied"] == true).count() as i64;
            let free = (total - occupied).max(0);
            if vacant && total > 0 && free == 0 {
                continue;
            }
            us.retain(|u| !vacant || u["isOccupied"] == false);
            for unit in us {
                child(unit)
            }
            v["totalUnits"] = json!(total);
            v["occupiedUnits"] = json!(occupied);
            v["vacantUnits"] = json!(free);
            v["occupancyDisplay"] = if total == 0 {
                v["occupancyStatus"].clone()
            } else if free == 0 {
                json!("Occupied")
            } else {
                json!(format!("Vacant ({free})"))
            };
            v["units"] = units;
            v["unitGroups"] = groups;
            if id.is_some() {
                v["occupancySource"] = json!(if total > 0 { "UNITS" } else { "ROOM" })
            }
        }
        out.push(v);
    }
    Ok(out)
}
fn detail(tx: &mut Transaction, org: &str, key: &str) -> Result<V> {
    read(tx, org, Some(key), false, false)?
        .pop()
        .ok_or_else(missing)
}

// Lock parents before checking indirect cascades and SET NULL edges.
fn remove(tx: &mut Transaction, org: &str, id: &str) -> Result<V> {
    for table in [
        "RoomUnitGroup",
        "RoomUnit",
        "OrganisationRoomStaff",
        "OrganisationRoomSpeciality",
    ] {
        let rows = tx
            .query(
                &format!(r#"SELECT "organisationId" FROM "{table}" WHERE "roomId"=$1 FOR UPDATE"#),
                &[&id],
            )
            .map_err(db)?;
        if rows.iter().any(|r| r.get::<_, &str>(0) != org) {
            return Err(error(403, "Forbidden"));
        }
    }
    // A parent lock stops new references. Lock existing referrals against reassignment.
    tx.query(
        r#"SELECT FROM "RoomUnit" u JOIN "RoomUnitAssignment" x ON x."unitId"=u.id
 WHERE u."roomId"=$1 FOR UPDATE OF x"#,
        &[&id],
    )
    .map_err(db)?;
    tx.query(
        r#"SELECT FROM "Admission" a WHERE EXISTS (
 SELECT FROM "RoomUnit" u LEFT JOIN "RoomUnitAssignment" x ON x."unitId"=u.id
 WHERE u."roomId"=$1 AND (a."unitId"=u.id OR a."encounterId"=x."admissionId")) FOR UPDATE"#,
        &[&id],
    )
    .map_err(db)?;
    let unsafe_links=tx.query_one(r#"SELECT EXISTS(
 SELECT FROM "RoomUnitGroup" g JOIN "RoomUnit" u ON u."unitGroupId"=g.id WHERE g."roomId"=$1 AND u."roomId"<>$1
 UNION ALL SELECT FROM "RoomUnit" u JOIN "Admission" a ON a."unitId"=u.id WHERE u."roomId"=$1 AND a."organisationId"<>$2
 UNION ALL SELECT FROM "RoomUnit" u JOIN "RoomUnitAssignment" x ON x."unitId"=u.id
 JOIN "Admission" a ON a."encounterId"=x."admissionId" WHERE u."roomId"=$1 AND (a."organisationId"<>$2 OR x."encounterId"<>x."admissionId"))"#,&[&id,&org]).map_err(db)?;
    if unsafe_links.get::<_, bool>(0) {
        return Err(error(403, "Forbidden"));
    }
    let row=tx.query_one(r#"DELETE FROM "OrganisationRoom" r WHERE id=$1 AND "organisationId"=$2 RETURNING to_jsonb(r)"#,&[&id,&org]).map_err(db)?;
    record(row.get(0))
}
impl<C: GenericClient> Storage for Locations<'_, C> {
    fn owner(&mut self, org: &str, k: Kind, id: &str) -> Result<Option<String>> {
        Hierarchy(self.0).owner(org, k, id)
    }
    fn execute(&mut self, org: &str, k: Kind, op: Operation<'_>) -> Result<Records> {
        use Operation::*;
        if k != Kind::Room {
            return Hierarchy(self.0).execute(org, k, op);
        }
        if clean(org) != org {
            return Err(error(403, "Forbidden"));
        }
        required(Some(org), "organisationId")?;
        let mut tx = self.0.transaction().map_err(db)?;
        let result = match op {
            Rooms { vacant_only } => {
                Records::Many(read(&mut tx, org, None, vacant_only == Some(true), true)?)
            }
            Get(id) => Records::One(
                read(&mut tx, org, Some(required(Some(id), "id")?), false, true)?
                    .pop()
                    .ok_or_else(missing)?,
            ),
            Units { .. } => return Err(Failure::Unexpected),
            _ => {
                // Serialize generated code selection within a practice. Row locks also cover independent unit writers.
                tx.query_one(
                    "SELECT pg_advisory_xact_lock(hashtextextended($1,71))",
                    &[&org],
                )
                .map_err(db)?;
                let mut lock = |id: &str| {
                    tx.query_opt(r#"SELECT id FROM "OrganisationRoom" WHERE "organisationId"=$1 AND id=$2 FOR UPDATE"#,&[&org,&required(Some(id),"id")?]).map_err(db)?.map(|r|r.get::<_,String>(0)).ok_or_else(missing)
                };
                Records::One(match op {
                    Create(v) => {
                        let key = save(&mut tx, org, None, v)?;
                        detail(&mut tx, org, &key)?
                    }
                    Update(id, v) => {
                        let key = lock(id)?;
                        save(&mut tx, org, Some(&key), v)?;
                        detail(&mut tx, org, &key)?
                    }
                    Toggle(id) => {
                        let key = lock(id)?;
                        tx.execute(r#"UPDATE "OrganisationRoom" SET "availableNow"=NOT "availableNow","updatedAt"=timezone('UTC',statement_timestamp()) WHERE id=$1 AND "organisationId"=$2"#,&[&key,&org]).map_err(db)?;
                        detail(&mut tx, org, &key)?
                    }
                    Delete(id) => {
                        let key = lock(id)?;
                        remove(&mut tx, org, &key)?
                    }
                    _ => unreachable!(),
                })
            }
        };
        tx.commit().map_err(db)?;
        Ok(result)
    }
}
