//! Controller boundary only. The host supplies authenticated practice grants separately.
mod fields;
pub mod organisation;
pub mod units;
use serde_json::{Value, json};
use yc_shared::rooms::{
    Kind::{self, *},
    from_location, to_location,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Create,
    Update,
    List,
    Get,
    Summary,
    Toggle,
    Delete,
}
use Action::*;
pub const ROUTES: [(Kind, Action, &str, &str); 15] = [
    (Room, Create, "POST", "/"),
    (Room, Update, "PUT", "/:id"),
    (Room, List, "GET", "/organization/:organizationId"),
    (Room, Get, "GET", "/organization/:organizationId/:id"),
    // Retain original order. The preceding pattern also matches "summary".
    (
        Room,
        Summary,
        "GET",
        "/organization/:organizationId/summary",
    ),
    (
        Room,
        Toggle,
        "PATCH",
        "/organization/:organizationId/:id/availability",
    ),
    (Room, Delete, "DELETE", "/:id"),
    (Unit, Create, "POST", "/"),
    (Unit, Update, "PUT", "/:id"),
    (Unit, List, "GET", "/"),
    (Unit, Delete, "DELETE", "/:id"),
    (Group, Create, "POST", "/"),
    (Group, Update, "PUT", "/:id"),
    (Group, List, "GET", "/"),
    (Group, Delete, "DELETE", "/:id"),
];

pub struct Practice<'a> {
    pub organisation: &'a str,
    pub active: bool,
    pub view: bool,
    pub edit: bool,
}
pub struct Request<'a> {
    pub id: &'a str,
    pub organisation: &'a str,
    pub query: &'a Value,
    pub body: &'a Value,
}
#[derive(Debug)]
pub enum Operation<'a> {
    Create(Value),
    Update(&'a str, Value),
    Delete(&'a str),
    Get(&'a str),
    Toggle(&'a str),
    Rooms {
        vacant_only: Option<bool>,
    },
    Units {
        room: Option<&'a str>,
        group: Option<&'a str>,
        active: Option<bool>,
    },
}
pub enum Failure {
    Service(u16, String),
    Unexpected,
}
pub enum Records {
    One(Value),
    Many(Vec<Value>),
}
/// Resolve against storage. Recheck ownership and parent/group relationships atomically
/// with each scoped operation, including retained links on partial updates.
pub trait Storage {
    /// Validate creation fields before looking up linked rooms or groups.
    fn validate_create(&self, practice: &str, kind: Kind, payload: &Value) -> Result<(), Failure> {
        units::validate_create(practice, kind, payload)
    }
    fn owner(&mut self, practice: &str, kind: Kind, id: &str) -> Result<Option<String>, Failure>;
    fn execute(
        &mut self,
        practice: &str,
        kind: Kind,
        operation: Operation<'_>,
    ) -> Result<Records, Failure>;
}
pub type Response = (u16, Value);
fn message(code: u16, s: &str) -> Response {
    (code, json!({"message":s}))
}
fn denied() -> Response {
    message(403, "Forbidden")
}
fn fallback(k: Kind, a: Action) -> String {
    let name = match k {
        Room => "organisation room",
        Unit => "room unit",
        Group => "room unit group",
    };
    let verb = match a {
        Create => "create",
        Update => "update",
        Delete => "delete",
        List if k != Room => "list",
        List | Summary | Get => "retrieve",
        Toggle => "toggle",
    };
    let prefix = if k == Room { "Unable" } else { "Failed" };
    let suffix = match a {
        List | Summary => "s",
        Toggle => " availability",
        _ => "",
    };
    format!("{prefix} to {verb} {name}{suffix}.")
}
pub fn handle(
    storage: &mut impl Storage,
    context: Option<&Practice<'_>>,
    route: usize,
    req: Request<'_>,
) -> Response {
    let Some(&(kind, action, _, _)) = ROUTES.get(route) else {
        return message(404, "Not found");
    };
    let Some(p) = context else {
        return message(401, "Unauthorized");
    };
    let read = matches!(action, List | Summary | Get);
    if !p.active
        || p.organisation
            .trim_matches(yc_shared::ecma_whitespace)
            .is_empty()
        || !(if read { p.view } else { p.edit })
    {
        return denied();
    }
    match dispatch(storage, p.organisation, kind, action, req) {
        Ok(response) => response,
        Err(Failure::Service(code, s)) => message(code, &s),
        Err(Failure::Unexpected) => message(500, &fallback(kind, action)),
    }
}
fn dispatch(
    storage: &mut impl Storage,
    org: &str,
    k: Kind,
    a: Action,
    r: Request<'_>,
) -> Result<Response, Failure> {
    if k == Room && matches!(a, List | Get | Summary | Toggle) {
        if r.organisation.is_empty() {
            return Ok(message(400, "Organization identifier is required."));
        }
        if r.organisation != org {
            return Ok(denied());
        }
    }
    let missing = matches!(a, Update | Get | Toggle | Delete) && r.id.is_empty();
    if missing && k == Room {
        return Ok(message(400, "Room identifier is required."));
    }
    let mut payload = Value::Null;
    if matches!(a, Create | Update) {
        if r.body["resourceType"] != "Location" {
            return Ok(message(
                400,
                "Invalid payload. Expected FHIR Location resource.",
            ));
        }
        payload = from_location(k, r.body).map_err(|_| Failure::Unexpected)?;
        if a == Create || k == Room {
            payload["organisationId"] = json!(org)
        }
    }
    if missing {
        return Ok(message(
            400,
            if k == Unit {
                "Unit identifier is required."
            } else {
                "Group identifier is required."
            },
        ));
    }
    if a == Update && payload["organisationId"] != "" && payload["organisationId"] != org {
        return Ok(message(
            403,
            "Organization identifier does not match the authorized organisation.",
        ));
    }
    if k != Room && a == Create {
        storage.validate_create(org, k, &payload)?;
    }
    let mut owned = |kind, id: &str| {
        storage
            .owner(org, kind, id)
            .map(|o| o.as_deref() == Some(org))
    };
    if matches!(a, Get | Toggle | Delete | Update) && !owned(k, r.id)? {
        return Ok(denied());
    }
    let filter = |name: &str| r.query[name].as_str();
    let room = filter("roomId");
    let group = filter("unitGroupId").filter(|_| k == Unit);
    if k != Room {
        for (kind, key, query) in [(Room, "roomId", room), (Group, "unitGroupId", group)] {
            let link = if a == List {
                query
            } else {
                payload[key].as_str()
            };
            if let Some(id) = link
                .map(|id| id.trim_matches(yc_shared::ecma_whitespace))
                .filter(|id| !id.is_empty())
                && !owned(kind, id)?
            {
                return Ok(denied());
            }
        }
    }
    let op = match a {
        Create => Operation::Create(payload),
        Update => Operation::Update(r.id, payload),
        Get => Operation::Get(r.id),
        Delete => Operation::Delete(r.id),
        Toggle => Operation::Toggle(r.id),
        List if k != Room => Operation::Units {
            room,
            group,
            active: filter("isActive").map(|s| s == "true"),
        },
        List | Summary => Operation::Rooms {
            vacant_only: filter("vacantOnly").and_then(|s| s.parse().ok()),
        },
    };
    let rows = storage.execute(org, k, op)?;
    let list = matches!(a, List | Summary);
    let convert = |row: Value| {
        if row["organisationId"] == org {
            Ok(to_location(k, &row))
        } else {
            Err(Failure::Unexpected)
        }
    };
    let body = match rows {
        Records::One(row) if !list => convert(row)?,
        Records::Many(rows) if list => {
            Value::Array(rows.into_iter().map(convert).collect::<Result<_, _>>()?)
        }
        _ => return Err(Failure::Unexpected),
    };
    Ok((if a == Create { 201 } else { 200 }, body))
}
