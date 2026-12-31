//! Practice appointment reads for a verified developer.
use super::{
    Client, Request, Response, Store, WebAuth, membership::Practitioner, message, transaction_with,
};
use crate::developer_data as data;
use serde_json::{Value, json};
use yc_shared::ecma_whitespace;

pub(in crate::availability_api) enum Read<'a> {
    Organizations,
    Appointments(Option<&'a str>),
    Appointment(&'a str),
}

pub(in crate::availability_api) fn failed() -> Response {
    Response {
        status: 500,
        body: json!({"message":"Internal server error", "code":"internal_error"}),
    }
}

fn text(raw: &str) -> Option<&str> {
    let value = raw.trim_matches(ecma_whitespace);
    (!value.is_empty()).then_some(value)
}

fn practice<'a>(header: Option<&'a str>, request: &'a Request<'_>) -> Option<&'a str> {
    let field = |value: &'a Value| value["organisationId"].as_str().and_then(text);
    header
        .and_then(text)
        .or_else(|| field(request.query))
        .or_else(|| request.query["organizationId"].as_str().and_then(text))
        .or_else(|| match request.body {
            Value::Array(values) => {
                let mut ids = values.iter().filter_map(field);
                let first = ids.next()?;
                ids.all(|id| id == first).then_some(first)
            }
            body => field(body),
        })
}

fn reply(result: Result<Value, data::Error>) -> Response {
    match result {
        Ok(body) => Response { status: 200, body },
        Err(error) => Response {
            status: error.status(),
            body: error.body(),
        },
    }
}

fn read(store: &Store<'_>, request: &Request<'_>, owner: &str, action: &Read<'_>) -> Response {
    let stored;
    let org = match *action {
        Read::Organizations => {
            return reply(data::organizations(&mut store.tx.borrow_mut(), owner));
        }
        Read::Appointments(header) => {
            let Some(id) = practice(header, request) else {
                return message(400, "Missing userId or organisationId");
            };
            id
        }
        Read::Appointment(id) => {
            stored = match data::appointment_organization(&mut store.tx.borrow_mut(), id) {
                Ok(found) => found,
                Err(_) => return message(400, "Invalid appointmentId"),
            };
            let Some(id) = stored.as_deref().and_then(text) else {
                return message(404, "Appointment not found");
            };
            id
        }
    };
    let actor = Practitioner { user: owner, store };
    match actor.permissions(owner, org) {
        Ok(Some(permissions)) if permissions.iter().any(|p| p == "appointments:view:any") => {}
        Ok(Some(_)) => return message(403, "Forbidden – insufficient permissions"),
        Ok(None) => return message(403, "You are not associated with this organisation"),
        Err(_) => return message(500, "Failed to resolve permissions"),
    }
    let mut tx = store.tx.borrow_mut();
    reply(if let Read::Appointment(id) = *action {
        data::appointment(&mut tx, org, id)
    } else {
        data::appointments(&mut tx, org, request.query)
    })
}

pub(in crate::availability_api) fn dispatch(
    db: &mut Client,
    request: &Request<'_>,
    owner: &str,
    action: Read<'_>,
) -> Response {
    transaction_with(db, |store| read(store, request, owner, &action), failed)
}
