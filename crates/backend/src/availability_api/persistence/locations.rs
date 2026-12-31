use super::{
    NameOrder, Request, Response, field,
    membership::{Practitioner, grants, normalized_id as normalized, requested},
    message,
};
use crate::rooms::{self, Action, Practice, ROUTES, organisation::Locations};
use crate::speciality::{self, storage::Specialities};
use http::HeaderValue;
use yc_shared::{ecma_whitespace, rooms::Kind};

#[derive(Default)]
struct Params<'a> {
    organisation: &'a str,
    id: &'a str,
}

fn matches<'a>(pattern: &str, path: &'a str) -> Option<Params<'a>> {
    let mut args = Params::default();
    let mut actual = path.split('/');
    for segment in pattern.trim_matches('/').split('/') {
        let value = actual.next()?;
        match segment {
            ":organizationId" | ":organisationId" if !value.is_empty() => args.organisation = value,
            ":id" if !value.is_empty() => args.id = value,
            literal if literal.eq_ignore_ascii_case(value) => (),
            _ => return None,
        }
    }
    actual.next().is_none().then_some(args)
}

fn selected<'a>(
    request: &'a Request<'_>,
    params: &Params<'a>,
    headers: &'a [HeaderValue],
) -> Result<&'a str, Response> {
    if let Some(org) = normalized(params.organisation) {
        return Ok(org);
    }
    requested(request, headers)
}

fn owner(auth: &Practitioner<'_, '_>, kind: Kind, id: &str) -> Result<String, Response> {
    let (sql, missing) = match kind {
        Kind::Unit => (
            r#"SELECT "organisationId" FROM "RoomUnit" WHERE id=$1 FOR SHARE"#,
            "Room unit not found",
        ),
        _ => (
            r#"SELECT "organisationId" FROM "RoomUnitGroup" WHERE id=$1 FOR SHARE"#,
            "Room unit group not found",
        ),
    };
    let rows = auth
        .store
        .query(sql, &[&id])
        .map_err(|_| message(400, "Invalid id"))?;
    rows.first()
        .and_then(|row| field::<String>(row, "organisationId").ok())
        .filter(|org| normalized(org).is_some())
        .ok_or_else(|| message(404, missing))
}

fn dispatch(
    auth: &Practitioner<'_, '_>,
    request: &Request<'_>,
    headers: &[HeaderValue],
    route: usize,
    params: Params<'_>,
) -> Result<Response, Response> {
    let (kind, action, _, _) = ROUTES[route];
    let stored;
    let org = if kind != Kind::Room && matches!(action, Action::Update | Action::Delete) {
        stored = owner(auth, kind, params.id)?;
        stored.trim_matches(ecma_whitespace)
    } else {
        selected(request, &params, headers)?
    };
    let permissions = grants(auth, org)?;
    let practice = Practice {
        organisation: org,
        active: true,
        view: permissions.iter().any(|entry| entry == "room:view:any"),
        edit: permissions.iter().any(|entry| entry == "room:edit:any"),
    };
    let allowed = if request.method == "GET" {
        practice.view
    } else {
        practice.edit
    };
    if !allowed {
        return Err(message(403, "Forbidden – insufficient permissions"));
    }
    let (status, body) = rooms::handle(
        &mut Locations(&mut *auth.store.tx.borrow_mut()),
        Some(&practice),
        route,
        rooms::Request {
            id: params.id,
            organisation: params.organisation,
            body: request.body,
            query: request.query,
        },
    );
    Ok(Response { status, body })
}

fn directory(
    auth: &Practitioner<'_, '_>,
    request: &Request<'_>,
    headers: &[HeaderValue],
    path: &str,
    order: Option<&NameOrder>,
) -> Result<Response, Response> {
    let (route, params) = speciality::ROUTES
        .iter()
        .enumerate()
        .filter(|(_, (method, _))| *method == "GET" && request.method == *method)
        .find_map(|(index, (_, pattern))| matches(pattern, path).map(|p| (index, p)))
        .ok_or_else(|| message(404, "Not found"))?;
    let org = selected(request, &params, headers)?;
    let permissions = grants(auth, org)?;
    let actor = speciality::Actor {
        user: auth.user,
        organisation: org,
        active: true,
        permissions: &permissions.iter().map(String::as_str).collect::<Vec<_>>(),
    };
    let mut store = Specialities {
        client: &mut *auth.store.tx.borrow_mut(),
        practice: org,
        compare: order.ok_or_else(|| message(503, "Unable to retrieve specialities."))?,
    };
    let (status, body) = speciality::read(
        &mut store,
        Some(&actor),
        route,
        speciality::Request {
            id: params.id,
            organisation: params.organisation,
            query: request.query,
            body: request.body,
            base_url: speciality::BASE,
        },
    );
    Ok(Response { status, body })
}

pub(super) fn handle(
    auth: &Practitioner<'_, '_>,
    request: &Request<'_>,
    headers: &[HeaderValue],
    order: Option<&NameOrder>,
) -> Option<Result<Response, Response>> {
    let path = request.path.strip_prefix("/fhir/v1/")?;
    let (resource, rest) = path.split_once('/').unwrap_or((path, ""));
    let path = if rest == "/" {
        rest
    } else {
        rest.strip_suffix('/').unwrap_or(rest)
    };
    let kind = match resource.to_ascii_lowercase().as_str() {
        "organisation-room" => Kind::Room,
        "room-unit" => Kind::Unit,
        "room-unit-group" => Kind::Group,
        "speciality" => return Some(directory(auth, request, headers, path, order)),
        _ => return None,
    };
    for (route, &(target, _, method, pattern)) in ROUTES.iter().enumerate() {
        if kind == target
            && request.method == method
            && let Some(params) = matches(pattern, path)
        {
            return Some(dispatch(auth, request, headers, route, params));
        }
    }
    Some(Err(message(404, "Not found")))
}
