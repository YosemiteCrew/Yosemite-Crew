//! Browse and maintain a practice's specialities.
pub mod storage;
use serde::Serialize;
use serde_json::{Map, Value as V, json};
use yc_shared::{
    ecma_whitespace,
    speciality::{bundle, from_request, to_response},
};
pub const BASE: &str = "/fhir/v1/speciality";
pub const ROUTES: [(&str, &str); 7] = [
    ("POST", "/"),
    ("POST", "/bulk"),
    ("GET", "/"),
    ("GET", "/:id"),
    ("PUT", "/:id"),
    ("DELETE", "/:organisationId/:specialityId"),
    ("GET", "/organization/:organisationId"),
];
pub type Response = (u16, V);
#[derive(Debug)]
pub enum Error {
    Message(u16, String),
    Catalog {
        status: u16,
        message: String,
        code: Option<String>,
        details: Option<Box<Map<String, V>>>,
    },
    Unexpected,
}
pub type Result<T> = std::result::Result<T, Error>;
fn err(status: u16, msg: impl Into<String>) -> Error {
    Error::Message(status, msg.into())
}
fn forbidden() -> Error {
    err(403, "You are not associated with this organisation")
}
fn clean(s: &str) -> &str {
    s.trim_matches(ecma_whitespace)
}
fn bare(s: &str) -> &str {
    let s = clean(s);
    clean(s.strip_prefix("Organization/").unwrap_or(s))
}

/// Actions available to the current staff member.
pub struct Actor<'a> {
    pub user: &'a str,
    pub organisation: &'a str,
    pub active: bool,
    pub permissions: &'a [&'a str],
}
#[derive(Clone, Copy)]
pub enum Access {
    View,
    Edit,
}
fn authorize<'a>(actor: Option<&Actor<'a>>, access: Access) -> Result<&'a str> {
    let a = actor.ok_or_else(|| err(401, "Unauthorized"))?;
    let org = bare(a.organisation);
    if clean(a.user).is_empty() || org.is_empty() {
        return Err(err(400, "Missing userId or organisationId"));
    }
    if !a.active {
        return Err(forbidden());
    }
    let grant = match access {
        Access::View => "specialities:view:any",
        Access::Edit => "specialities:edit:any",
    };
    if !a.permissions.contains(&grant) {
        return Err(err(403, "Forbidden – insufficient permissions"));
    }
    Ok(org)
}
fn scoped(org: &str, other: &str) -> Result<()> {
    if org != other {
        return Err(forbidden());
    }
    Ok(())
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fields {
    pub name: String,
    pub head_user_id: Option<String>,
    pub head_name: Option<String>,
    pub head_profile_pic_url: Option<String>,
    pub team_member_ids: Option<Vec<String>>,
}
#[derive(Debug, Clone)]
pub struct Summary {
    pub id: String,
    pub organisation: String,
    pub fields: Fields,
    pub active: bool,
    pub active_services: u32,
    pub active_packages: u32,
    pub archived_services: u32,
    pub archived_packages: u32,
    pub created: String,
    pub updated: String,
}
impl Summary {
    fn attributes(self, org: &str) -> Result<V> {
        scoped(org, &self.organisation)?;
        let mut v = json!(self.fields);
        v["_id"] = json!(self.id);
        v["organisationId"] = json!(org);
        v["isActive"] = json!(self.active);
        v["activeServiceCount"] = json!(self.active_services);
        v["activePackageCount"] = json!(self.active_packages);
        v["archivedServiceCount"] = json!(self.archived_services);
        v["archivedPackageCount"] = json!(self.archived_packages);
        v["createdAt"] = json!(self.created);
        v["updatedAt"] = json!(self.updated);
        Ok(v)
    }
}
#[derive(Debug)]
pub struct Filter<'a> {
    pub search: Option<&'a str>,
    pub status: Option<&'static str>,
    pub page: Option<f64>,
    pub page_size: Option<f64>,
}
pub struct Saved {
    pub id: String,
    pub organisation: String,
}
/// A practice directory and its linked staff members.
pub trait Directory {
    fn summary(&mut self, org: &str, id: &str) -> Result<Summary>;
    fn list(&mut self, org: &str, filter: Filter<'_>) -> Result<Vec<Summary>>;
}
pub trait Catalog: Directory {
    fn save(&mut self, org: &str, id: Option<&str>, fields: Fields, active: bool) -> Result<Saved>;
    fn delete(&mut self, org: &str, id: &str) -> Result<()>;
}

#[derive(Clone, Debug)]
pub struct Data {
    pub fhir_id: Option<String>,
    pub department: Option<String>,
    pub fields: Fields,
    pub services: Option<Vec<String>>,
    pub created: Option<String>,
    pub updated: Option<String>,
}
#[derive(Clone, Debug)]
pub struct Row {
    pub id: String,
    pub organisation: String,
    pub data: Data,
}
impl Row {
    fn key(&self) -> &str {
        self.data.fhir_id.as_deref().unwrap_or(&self.id)
    }
    fn resource(&self, org: &str) -> Result<V> {
        scoped(org, &self.organisation)?;
        let d = &self.data;
        let mut v = json!(d.fields);
        let mut members = vec![];
        for m in d
            .fields
            .team_member_ids
            .iter()
            .flatten()
            .chain(d.fields.head_user_id.iter())
        {
            if !m.is_empty() && !members.contains(&m) {
                members.push(m)
            }
        }
        v["_id"] = json!(self.key());
        v["organisationId"] = json!(org);
        v["teamMemberIds"] = json!(members);
        v["departmentMasterId"] = json!(d.department);
        v["services"] = json!(d.services);
        v["createdAt"] = json!(d.created);
        v["updatedAt"] = json!(d.updated);
        // The summary omits isActive even for archived entries.
        Ok(to_response(&v))
    }
}
pub struct Change {
    pub row: Row,
    pub previous_head: Option<String>,
    pub created: bool,
}
#[derive(Clone, Copy)]
pub enum Lookup<'a> {
    Fhir(&'a str),
    Either(&'a str),
}
/// Keep omitted fields and reject stale changes. In a bulk request, each
/// speciality and its staff assignments form one independent update.
pub trait Store {
    fn find(&mut self, org: &str, key: Lookup<'_>) -> Result<Option<Row>>;
    fn write(&mut self, org: &str, previous: Option<&Row>, data: Data) -> Result<Change>;
    fn rows(&mut self, org: &str) -> Result<Vec<Row>>;
    fn archive(&mut self, org: &str) -> Result<()>;
    fn remove(&mut self, org: &str, row: &Row) -> Result<()>;
    fn unlink_rooms(&mut self, org: &str, id: &str) -> Result<()>;
}
pub struct Related {
    pub organisation: String,
    pub speciality: String,
    pub active: bool,
    pub resource: V,
}
pub trait Services {
    fn active_services(&mut self, org: &str, key: &str) -> Result<Vec<Related>>;
    fn archive_services(&mut self, org: &str, key: &str) -> Result<()>;
}
pub struct HeadAssigned<'a> {
    pub organisation: &'a str,
    pub user: &'a str,
    pub speciality: &'a str,
}
/// Resolve the recipient within practice, skip missing email, and enqueue the
/// specialityHeadAssigned template with employee, practice and PMS support details.
pub trait Notifications {
    fn head_assigned(&mut self, intent: HeadAssigned<'_>) -> Result<()>;
}

fn safe(value: &V, key: &str) -> Result<Option<String>> {
    if value.is_null() {
        return Ok(None);
    }
    let s = clean(
        value
            .as_str()
            .ok_or_else(|| err(400, format!("{key} must be a string.")))?,
    );
    if s.contains('$') {
        return Err(err(400, format!("Invalid character in {key}.")));
    }
    Ok((!s.is_empty()).then(|| s.to_owned()))
}
fn identifier(id: &str) -> Result<&str> {
    let id = clean(id);
    if id.is_empty() {
        return Err(err(400, "Speciality identifier is required."));
    }
    if id.contains('$') {
        return Err(err(400, "Invalid character in Speciality identifier."));
    }
    Ok(id)
}
fn strings(v: &V, team: bool) -> Result<Option<Vec<String>>> {
    let mut out = vec![];
    let key = if team {
        "Team member identifier"
    } else {
        "Service"
    };
    for (i, x) in v.as_array().into_iter().flatten().enumerate() {
        if let Some(s) = safe(x, &format!("{key} at index {i}"))?
            && (!team || !out.contains(&s))
        {
            out.push(s)
        }
    }
    Ok((!out.is_empty()).then_some(out))
}
fn payload(v: &V) -> Result<V> {
    if v["resourceType"] != "Organization" {
        return Err(err(
            400,
            "Invalid payload. Expected FHIR Organization resource.",
        ));
    }
    from_request(v).map_err(|_| Error::Unexpected)
}
fn parse(org: &str, v: &V) -> Result<Data> {
    let dto = payload(v)?;
    check_body(org, v)?;
    let practice = safe(&dto["organisationId"], "Organisation identifier")?
        .ok_or_else(|| err(400, "Organisation identifier cannot be empty."))?;
    scoped(org, bare(&practice))?;
    let name = safe(&dto["name"], "Speciality name")?
        .ok_or_else(|| err(400, "Speciality name cannot be empty."))?;
    Ok(Data {
        fhir_id: safe(&dto["id"], "Identifier")?,
        department: safe(&dto["departmentMasterId"], "Department master identifier")?,
        fields: Fields {
            name,
            head_user_id: safe(&dto["headUserId"], "Head user identifier")?,
            head_name: safe(&dto["headName"], "Head name")?,
            head_profile_pic_url: safe(&dto["headProfilePicUrl"], "Head profile picture URL")?,
            team_member_ids: strings(&dto["teamMemberIds"], true)?,
        },
        services: strings(&dto["services"], false)?,
        created: dto["createdAt"].as_str().map(str::to_owned),
        updated: dto["updatedAt"].as_str().map(str::to_owned),
    })
}
fn find(h: &mut impl Store, org: &str, key: Lookup) -> Result<Option<Row>> {
    let row = h.find(org, key)?;
    if let Some(r) = &row {
        scoped(org, &r.organisation)?;
        let valid = match key {
            Lookup::Fhir(s) => r.data.fhir_id.as_deref() == Some(s),
            Lookup::Either(s) => s == r.id || s == r.key(),
        };
        if !valid {
            return Err(Error::Unexpected);
        }
    }
    Ok(row)
}
fn persist(
    h: &mut (impl Store + Notifications),
    org: &str,
    old: Option<Row>,
    data: Data,
) -> Result<(V, bool)> {
    let expected = data
        .fhir_id
        .clone()
        .or_else(|| old.as_ref().and_then(|r| r.data.fhir_id.clone()));
    let head = data.fields.head_user_id.clone().or_else(|| {
        old.as_ref()
            .and_then(|r| r.data.fields.head_user_id.clone())
    });
    let name = data.fields.name.clone();
    let c = h.write(org, old.as_ref(), data)?;
    let row = c.row;
    scoped(org, &row.organisation)?;
    if c.created != old.is_none()
        || old
            .as_ref()
            .is_some_and(|r| r.id != row.id || r.data.fields.head_user_id != c.previous_head)
        || expected != row.data.fhir_id
        || head != row.data.fields.head_user_id
        || name != row.data.fields.name
        || row.id.is_empty()
        || c.created && c.previous_head.is_some()
    {
        return Err(Error::Unexpected);
    }
    let f = &row.data.fields;
    if let Some(user) = f.head_user_id.as_deref().filter(|x| !x.is_empty())
        && Some(user) != c.previous_head.as_deref()
    {
        // A delivery failure must not turn an already committed write into a retry.
        let _ = h.head_assigned(HeadAssigned {
            organisation: org,
            user,
            speciality: &f.name,
        });
    }
    Ok((row.resource(org)?, c.created))
}
fn upsert(h: &mut (impl Store + Notifications), org: &str, v: &V) -> Result<(V, bool)> {
    let data = parse(org, v)?;
    let old = match &data.fhir_id {
        Some(id) => find(h, org, Lookup::Fhir(id))?,
        None => None,
    };
    persist(h, org, old, data)
}
pub fn create_one(h: &mut (impl Store + Notifications), actor: &Actor, v: &V) -> Result<(V, bool)> {
    upsert(h, authorize(Some(actor), Access::Edit)?, v)
}
pub fn update(
    h: &mut (impl Store + Notifications),
    actor: &Actor,
    id: &str,
    v: &V,
) -> Result<Option<V>> {
    let org = authorize(Some(actor), Access::Edit)?;
    let key = identifier(id)?;
    let data = parse(org, v)?;
    let Some(old) = find(h, org, Lookup::Either(key))? else {
        return Ok(None);
    };
    Ok(Some(persist(h, org, Some(old), data)?.0))
}
pub fn get(h: &mut impl Store, actor: &Actor, id: &str) -> Result<Option<V>> {
    let org = authorize(Some(actor), Access::View)?;
    find(h, org, Lookup::Either(identifier(id)?))?
        .map(|r| r.resource(org))
        .transpose()
}
pub fn with_services(h: &mut (impl Store + Services), actor: &Actor) -> Result<Vec<V>> {
    let org = authorize(Some(actor), Access::View)?;
    let mut out = vec![];
    for r in h.rows(org)? {
        let resource = r.resource(org)?;
        let mut services = vec![];
        for s in h.active_services(org, r.key())? {
            scoped(org, &s.organisation)?;
            if !s.active || s.speciality != r.key() {
                return Err(Error::Unexpected);
            }
            services.push(s.resource)
        }
        out.push(json!({"speciality":resource,"services":services}))
    }
    Ok(out)
}
pub fn archive_all(h: &mut impl Store, actor: &Actor) -> Result<()> {
    h.archive(authorize(Some(actor), Access::Edit)?)
}
pub fn delete_speciality(h: &mut (impl Store + Services), actor: &Actor, id: &str) -> Result<()> {
    let org = authorize(Some(actor), Access::Edit)?;
    let key = identifier(id)?;
    let r = find(h, org, Lookup::Either(key))?
        .ok_or_else(|| err(404, "Speciality not found for the organisation."))?;
    h.archive_services(org, r.key())?;
    h.remove(org, &r)?;
    h.unlink_rooms(org, key)
}

pub struct Request<'a> {
    pub id: &'a str,
    pub organisation: &'a str,
    pub query: &'a V,
    pub body: &'a V,
    pub base_url: &'a str,
}
fn number(v: &V) -> Option<f64> {
    let s = clean(v.as_str()?);
    let sign = usize::from(s.starts_with(['-', '+']));
    let n = s[sign..].bytes().take_while(u8::is_ascii_digit).count();
    Some(s[..sign + n].parse().unwrap_or(f64::NAN))
}
fn check_body(org: &str, v: &V) -> Result<()> {
    for value in [
        &v["organisationId"],
        &v["organizationId"],
        &v["partOf"]["reference"],
    ] {
        if let Some(s) = value.as_str().filter(|s| !clean(s).is_empty()) {
            let id = clean(s).rsplit('/').next().unwrap();
            scoped(org, id)?;
        }
    }
    for item in v["identifier"].as_array().into_iter().flatten() {
        if item["system"] == "http://example.org/fhir/NamingSystem/speciality-organisation-id"
            && let Some(s) = item["value"].as_str()
        {
            scoped(org, bare(s))?
        }
    }
    Ok(())
}
fn fetch(h: &mut impl Directory, org: &str, id: &str) -> Result<V> {
    let row = h.summary(org, id)?;
    if row.id != id {
        return Err(Error::Unexpected);
    }
    Ok(to_response(&row.attributes(org)?))
}
fn requested(query: &V) -> Option<&str> {
    query["organization"]
        .as_str()
        .map(|s| s.strip_prefix("Organization/").unwrap_or(s))
}
fn scope<'a>(actor: Option<&Actor<'a>>, access: Access, r: &Request) -> Result<&'a str> {
    let org = authorize(actor, access)?;
    let q = r.query;
    for s in [
        Some(r.organisation),
        requested(q),
        q["organisationId"].as_str(),
        q["organizationId"].as_str(),
    ]
    .into_iter()
    .flatten()
    .filter(|s| !s.is_empty())
    {
        scoped(org, bare(s))?
    }
    Ok(org)
}

fn lookup(
    h: &mut impl Directory,
    actor: Option<&Actor>,
    route: usize,
    r: Request,
) -> Result<Response> {
    let org = scope(actor, Access::View, &r)?;
    let q = r.query;
    let id = r.id;
    match route {
        2 | 6 => {
            if requested(q).unwrap_or(r.organisation).is_empty() {
                return Err(err(400, "Organization identifier is required."));
            }
            let filter = Filter {
                search: q["name"].as_str(),
                status: match q["active"].as_str() {
                    Some("false") => Some("ARCHIVED"),
                    Some("true") => Some("ACTIVE"),
                    _ => None,
                },
                page: number(&q["page"]),
                page_size: number(&q["pageSize"]),
            };
            let rows = h
                .list(org, filter)?
                .into_iter()
                .map(|s| s.attributes(org))
                .collect::<Result<Vec<_>>>()?;
            Ok((200, bundle(&rows, r.base_url, None)))
        }
        3 if id.is_empty() => Err(err(400, "Speciality identifier is required.")),
        3 => Ok((200, fetch(h, org, id)?)),
        _ => Err(err(404, "Not found")),
    }
}

/// Browse the directory and open a speciality.
pub fn read(h: &mut impl Directory, actor: Option<&Actor>, route: usize, r: Request) -> Response {
    reply(route, lookup(h, actor, route, r))
}

fn dispatch(
    h: &mut (impl Store + Catalog + Notifications),
    actor: Option<&Actor>,
    route: usize,
    r: Request,
) -> Result<Response> {
    let org = scope(actor, Access::Edit, &r)?;
    let id = r.id;
    if route == 4 && id.is_empty() {
        return Err(err(400, "Speciality identifier is required."));
    }
    let body = r.body;
    match route {
        0 | 4 => {
            let dto = payload(body)?;
            check_body(org, body)?;
            scoped(
                org,
                bare(dto["organisationId"].as_str().unwrap_or_default()),
            )?;
            let fields = Fields {
                name: dto["name"].as_str().ok_or(Error::Unexpected)?.into(),
                head_user_id: dto["headUserId"].as_str().map(str::to_owned),
                head_name: dto["headName"].as_str().map(str::to_owned),
                head_profile_pic_url: dto["headProfilePicUrl"].as_str().map(str::to_owned),
                team_member_ids: dto["teamMemberIds"].as_array().map(|items| {
                    items
                        .iter()
                        .filter_map(V::as_str)
                        .map(str::to_owned)
                        .collect()
                }),
            };
            let saved = h.save(
                org,
                (route == 4).then_some(id),
                fields,
                dto["isActive"].as_bool().ok_or(Error::Unexpected)?,
            )?;
            scoped(org, &saved.organisation)?;
            if route == 4 && saved.id != id {
                return Err(Error::Unexpected);
            }
            Ok((
                if route == 0 { 201 } else { 200 },
                fetch(h, org, &saved.id)?,
            ))
        }
        1 => {
            let items = body
                .as_array()
                .filter(|a| a.iter().all(|x| x["resourceType"] == "Organization"))
                .ok_or_else(|| {
                    err(
                        400,
                        "Invalid payload list. Expected array of FHIR Organization resources.",
                    )
                })?;
            if items.is_empty() {
                return Err(err(400, "Payload list cannot be empty."));
            }
            // Reject conflicting practice references before committing any item.
            for item in items {
                check_body(org, item)?
            }
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(upsert(h, org, item)?.0)
            }
            Ok((201, V::Array(out)))
        }
        5 => {
            if id.is_empty() || r.organisation.is_empty() {
                return Err(err(
                    400,
                    "Organization identifier and Speciality identifier is required.",
                ));
            }
            h.delete(org, id)?;
            Ok((204, V::Null))
        }
        _ => Err(err(404, "Not found")),
    }
}
/// The host sends no body for a 204 response.
pub fn handle(
    h: &mut (impl Store + Catalog + Notifications),
    actor: Option<&Actor>,
    route: usize,
    r: Request,
) -> Response {
    if matches!(route, 2 | 3 | 6) {
        return read(h, actor, route, r);
    }
    reply(route, dispatch(h, actor, route, r))
}

fn reply(route: usize, outcome: Result<Response>) -> Response {
    match outcome {
        Ok(response) => response,
        Err(Error::Catalog {
            status,
            message,
            code,
            details,
        }) => {
            if code.as_deref().is_none_or(str::is_empty) && details.is_none() {
                return (status, json!({"message":message}));
            }
            let mut e = json!({"code":code.as_deref().unwrap_or("CONFLICT"),"message":message});
            if let Some(record) = details {
                e["details"] = V::Object(*record);
            }
            (status, json!({"error":e}))
        }
        Err(Error::Message(status, message)) => (status, json!({"message":message})),
        Err(Error::Unexpected) => {
            let action = match route {
                0 => "create speciality",
                1 => "create specialities",
                2 | 6 => "retrieve specialities",
                3 => "retrieve speciality",
                4 => "update speciality",
                _ => "delete speciality",
            };
            (500, json!({"message":format!("Unable to {action}.")}))
        }
    }
}
