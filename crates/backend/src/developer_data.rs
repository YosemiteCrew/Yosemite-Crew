//! Developer data reads inside a caller-owned transaction. The host must verify
//! the key and live membership/permissions before supplying the acting practice.
//! Query parameters never select the actor or practice.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, SecondsFormat};
use postgres::Transaction;
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Debug)]
pub struct Error(u16, &'static str, &'static str);
impl Error {
    pub fn status(&self) -> u16 {
        self.0
    }
    pub fn body(&self) -> Value {
        json!({"message":self.2,"code":self.1})
    }
}
const INTERNAL: Error = Error(500, "internal_error", "Internal server error");
const MISSING: Error = invalid("Missing organisation context");
const MALFORMED: Error =
    invalid("Unknown or malformed cursor. Use pagination.nextCursor from the previous response.");
const EXPIRED: Error =
    invalid("Unknown or expired cursor. Use pagination.nextCursor from the previous response.");
const fn invalid(message: &'static str) -> Error {
    Error(400, "invalid_request", message)
}
impl From<postgres::Error> for Error {
    fn from(_: postgres::Error) -> Self {
        INTERNAL
    }
}
fn whitespace(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}
fn practice(id: &str) -> Result<&str, Error> {
    let id = id.trim_matches(whitespace);
    if id.is_empty() { Err(MISSING) } else { Ok(id) }
}

pub fn organizations(tx: &mut Transaction<'_>, owner: &str) -> Result<Value, Error> {
    let owner = owner.trim_matches(whitespace);
    if owner.is_empty() {
        return Err(Error(401, "missing_api_key", "API key required"));
    }
    let mut roles = HashMap::new();
    for row in tx.query(
        r#"SELECT "organizationReference","roleCode","roleDisplay" FROM "UserOrganization"
        WHERE "practitionerReference"=$1 AND active"#,
        &[&owner],
    )? {
        let reference: &str = row.try_get(0)?;
        let id = reference.strip_prefix("Organization/").unwrap_or(reference);
        roles.insert(
            id.to_owned(),
            (
                row.try_get::<_, String>(1)?,
                row.try_get::<_, Option<String>>(2)?,
            ),
        );
    }
    let mut data = Vec::new();
    if !roles.is_empty() {
        let ids: Vec<_> = roles.keys().collect();
        for row in tx.query(
            r#"SELECT id,name,type::text FROM "Organization" WHERE id=ANY($1) ORDER BY name"#,
            &[&ids],
        )? {
            let id: &str = row.try_get(0)?;
            let (code, display) = roles.get(id).ok_or(INTERNAL)?;
            let name: &str = row.try_get(1)?;
            let kind: &str = row.try_get(2)?;
            data.push(
                json!({"id":id,"name":name,"type":kind,"roleCode":code,"roleDisplay":display}),
            );
        }
    }
    Ok(json!({"data":data}))
}

/// Internal lookup for the host's live permission check. Never expose this
/// result directly or treat finding a practice as permission to read it.
pub fn appointment_organization(
    tx: &mut Transaction<'_>,
    id: &str,
) -> Result<Option<String>, Error> {
    match tx.query_opt(
        r#"SELECT "organisationId" FROM "Appointment" WHERE id=$1"#,
        &[&id],
    )? {
        Some(row) => Ok(Some(row.try_get(0)?)),
        None => Ok(None),
    }
}

const SELECT: &str = r#"SELECT id,"organisationId",patient,lead,"appointmentType",room,
 "appointmentKind"::text,"appointmentDate","startTime","endTime","timeSlot","durationMinutes",
 status::text,"isEmergency",concern,"caseId","encounterId","createdAt","updatedAt"
 FROM "Appointment" WHERE "organisationId"=$1"#;

fn project(row: &postgres::Row) -> Result<Value, Error> {
    let mut object = serde_json::Map::new();
    for column in row.columns() {
        let key = column.name();
        let value = match key {
            "appointmentDate" | "startTime" | "endTime" | "createdAt" | "updatedAt" => {
                let t: NaiveDateTime = row.try_get(key)?;
                Value::String(t.and_utc().to_rfc3339_opts(SecondsFormat::Millis, true))
            }
            "patient" | "lead" | "room" | "appointmentType" => {
                row.try_get::<_, Option<Value>>(key)?.unwrap_or_default()
            }
            "durationMinutes" => row.try_get::<_, i32>(key)?.into(),
            "isEmergency" => row.try_get::<_, bool>(key)?.into(),
            _ => row.try_get::<_, Option<String>>(key)?.into(),
        };
        object.insert(key.to_owned(), value);
    }
    Ok(Value::Object(object))
}
pub fn appointment(tx: &mut Transaction<'_>, organization: &str, id: &str) -> Result<Value, Error> {
    let org = practice(organization)?;
    if id.is_empty() {
        return Err(MISSING);
    }
    let row = tx
        .query_opt(&format!("{SELECT} AND id=$2"), &[&org, &id])?
        .ok_or(Error(404, "not_found", "Appointment not found"))?;
    Ok(json!({"data":project(&row)?}))
}

fn string(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}
fn date(v: &Value) -> Result<Option<NaiveDateTime>, Error> {
    let Some(raw) = string(v) else {
        return Ok(None);
    };
    // ISO date-only and unzoned timestamps use UTC like the reference host.
    let dt = DateTime::parse_from_rfc3339(raw)
        .map(|d| d.naive_utc())
        .or_else(|_| raw.parse::<NaiveDateTime>())
        .or_else(|_| raw.parse::<NaiveDate>().map(|d| d.into()))
        .map_err(|_| invalid("from and to must be ISO 8601 date-times"))?;
    Ok(DateTime::from_timestamp_millis(dt.and_utc().timestamp_millis()).map(|d| d.naive_utc()))
}
fn limit(v: &Value) -> usize {
    let s = v
        .as_str()
        .unwrap_or_default()
        .trim_start_matches(whitespace);
    let s = s.strip_prefix('+').unwrap_or(s);
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    match s[..digits].parse::<f64>() {
        Ok(n) if n >= 1. && n.is_finite() => n.min(100.) as usize,
        _ => 50,
    }
}
fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}
fn cursor(
    tx: &mut Transaction<'_>,
    org: &str,
    v: &Value,
) -> Result<Option<(NaiveDateTime, String)>, Error> {
    let Some(raw) = string(v) else {
        return Ok(None);
    };
    if uuid(raw) {
        let row=tx.query_opt(r#"SELECT "appointmentDate",id FROM "Appointment" WHERE id=$1 AND "organisationId"=$2"#,&[&raw,&org])?.ok_or(EXPIRED)?;
        return Ok(Some((row.try_get(0)?, row.try_get(1)?)));
    }
    // Buffer's base64url decoder accepts both alphabets and ignores junk.
    // A valid payload is at most 53 bytes (71 encoded characters).
    let mut encoded: Vec<_> = raw
        .encode_utf16()
        .map(|u| u as u8)
        .take_while(|&c| c != b'=')
        .filter_map(|c| match c {
            b'+' => Some(b'-'),
            b'/' => Some(b'_'),
            b'-' | b'_' => Some(c),
            _ => c.is_ascii_alphanumeric().then_some(c),
        })
        .take(72)
        .collect();
    if encoded.len() % 4 == 1 {
        encoded.pop();
    }
    let decoder = base64::engine::GeneralPurpose::new(
        &base64::alphabet::URL_SAFE,
        base64::engine::general_purpose::NO_PAD.with_decode_allow_trailing_bits(true),
    );
    let bytes = decoder.decode(encoded).map_err(|_| MALFORMED)?;
    let (ms, id) = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|s| s.split_once('|'))
        .ok_or(MALFORMED)?;
    let digits = ms.strip_prefix('-').unwrap_or(ms);
    if !uuid(id) || digits.len() > 15 || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return Err(MALFORMED);
    }
    let at = ms
        .parse()
        .ok()
        .and_then(DateTime::from_timestamp_millis)
        .ok_or(MALFORMED)?;
    Ok(Some((at.naive_utc(), id.to_owned())))
}

pub fn appointments(
    tx: &mut Transaction<'_>,
    organization: &str,
    query: &Value,
) -> Result<Value, Error> {
    let org = practice(organization)?;
    let from = date(&query["from"])?;
    let to = date(&query["to"])?;
    let status = string(&query["status"]).map(str::to_uppercase);
    if let Some(s) = status.as_deref()
        && !matches!(
            s,
            "REQUESTED"
                | "UPCOMING"
                | "CHECKED_IN"
                | "IN_PROGRESS"
                | "COMPLETED"
                | "CANCELLED"
                | "NO_SHOW"
        )
    {
        return Err(invalid(
            "status must be one of: REQUESTED, UPCOMING, CHECKED_IN, IN_PROGRESS, COMPLETED, CANCELLED, NO_SHOW",
        ));
    }
    let size = limit(&query["limit"]);
    let (at, id) = cursor(tx, org, &query["cursor"])?.unzip();
    // Prisma rejects expanded ISO years after validation, including valid
    // 15-digit keyset milliseconds outside its four-digit date range.
    for t in [from, to, at].into_iter().flatten() {
        if !(0..=9999).contains(&t.year()) {
            return Err(INTERNAL);
        }
    }
    let sql = format!(
        r#"{SELECT}
        AND ($2::timestamp IS NULL OR "appointmentDate">=$2)
        AND ($3::timestamp IS NULL OR "appointmentDate"<=$3)
        AND ($4::text IS NULL OR status::text=$4)
        AND ($5::timestamp IS NULL OR ("appointmentDate",id)>($5,$6))
        ORDER BY "appointmentDate",id LIMIT $7"#
    );
    let rows = tx.query(
        &sql,
        &[&org, &from, &to, &status, &at, &id, &(size as i64 + 1)],
    )?;
    let next = if rows.len() > size {
        let last = &rows[size - 1];
        let time: NaiveDateTime = last.try_get("appointmentDate")?;
        let key: &str = last.try_get("id")?;
        Some(URL_SAFE_NO_PAD.encode(format!("{}|{key}", time.and_utc().timestamp_millis())))
    } else {
        None
    };
    let data = rows
        .iter()
        .take(size)
        .map(project)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!({"data":data,"pagination":{"limit":size,"nextCursor":next}}))
}
