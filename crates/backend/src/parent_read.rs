//! Read a client profile or search the signed-in practice's client list.

mod storage;
pub use storage::read_postgres;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use yc_shared::ecma_whitespace;
use yc_shared::parent::{Field, Parent, ParentResponseDto, to_parent_response_dto};

pub enum Request<'a> {
    Mobile { id: Option<&'a str> },
    Practice { id: Option<&'a str> },
    Search { name: Option<&'a Value> },
}

/// A profile can be viewed by a family member or a practice.
#[derive(Clone, Copy)]
pub enum Actor<'a> {
    Mobile {
        user_id: &'a str,
    },
    Practice {
        user_id: &'a str,
        organisation_id: &'a str,
    },
}

/// Identifies the client list for this lookup.
#[derive(Clone, Copy)]
pub struct Scope<'a>(Actor<'a>);

impl<'a> Scope<'a> {
    pub fn actor(self) -> Actor<'a> {
        self.0
    }

    fn allows(self, row: &BoundProfile) -> bool {
        if trim(&row.parent_id).is_empty() || row.record.parent.id.value() != Some(&row.parent_id) {
            return false;
        }
        match (self.0, &row.binding) {
            (Actor::Mobile { user_id }, Binding::Mobile { provider_user_id }) => {
                user_id == provider_user_id
            }
            (
                Actor::Practice {
                    organisation_id, ..
                },
                Binding::Practice {
                    organisation_id: bound,
                    parent_link_active: true,
                    membership_active: true,
                },
            ) => organisation_id == bound,
            _ => false,
        }
    }
}

/// A client and practice are connected through the same companion.
pub enum Binding {
    Mobile {
        provider_user_id: String,
    },
    Practice {
        organisation_id: String,
        parent_link_active: bool,
        membership_active: bool,
    },
}

/// Client notes appear only in the practice view.
#[derive(Deserialize)]
pub struct Record {
    alerts: Option<Value>,
    #[serde(flatten)]
    parent: Parent,
}

pub struct BoundProfile {
    /// The client ID on the companion record.
    pub parent_id: String,
    pub binding: Binding,
    pub record: Record,
}

pub enum ReadError {
    Unavailable,
    /// Only messages suitable for display to the client.
    Service {
        status: u16,
        message: &'static str,
    },
}

/// Read a single snapshot of the client's own record or the practice list.
/// Return no record when the client is outside the chosen list.
pub trait ProfileRead {
    fn actor(&self) -> Option<Actor<'_>>;

    fn get(&self, scope: Scope<'_>, id: &str) -> Result<Option<BoundProfile>, ReadError>;

    /// Match first name, last name or email case-insensitively with the
    /// supplied backslash-escaped contains pattern, in storage order.
    fn search(&self, scope: Scope<'_>, pattern: &str) -> Result<Vec<BoundProfile>, ReadError>;
}

#[derive(Serialize)]
pub struct Response {
    pub status: u16,
    pub body: Body,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum Body {
    Profile(Box<ParentResponseDto>),
    Matches(Vec<ParentResponseDto>),
    Error { message: &'static str },
}

fn trim(value: &str) -> &str {
    value.trim_matches(ecma_whitespace)
}

fn pattern(text: &str) -> String {
    let mut result = String::from("%");
    for c in text.chars() {
        if matches!(c, '\\' | '%' | '_') {
            result.push('\\');
        }
        result.push(c);
    }
    result.push('%');
    result
}

fn omit_null<T>(field: &mut Field<T>) {
    if matches!(field, Field::Null) {
        *field = Field::Missing;
    }
}

impl Record {
    fn response(self, scope: Scope<'_>) -> Result<ParentResponseDto, ReadError> {
        let mut parent = self.parent;
        parent.is_profile_complete.get_or_insert(false);
        parent.alerts = match (scope.0, self.alerts) {
            (Actor::Practice { .. }, Some(value @ Value::Array(_))) => {
                Some(serde_json::from_value(value).map_err(|_| ReadError::Unavailable)?)
            }
            _ => None,
        };
        if let Some(address) = &mut parent.address {
            omit_null(&mut address.country);
            omit_null(&mut address.city);
            omit_null(&mut address.state);
            omit_null(&mut address.postal_code);
            omit_null(&mut address.latitude);
            omit_null(&mut address.longitude);
        }
        to_parent_response_dto(&parent).map_err(|_| ReadError::Unavailable)
    }
}

fn bad_request(message: &'static str) -> ReadError {
    ReadError::Service {
        status: 400,
        message,
    }
}

const MISSING: ReadError = ReadError::Service {
    status: 404,
    message: "Parent not found.",
};

fn required_id(id: Option<&str>) -> Result<&str, ReadError> {
    id.filter(|s| !s.is_empty())
        .ok_or(bad_request("Parent ID is required."))
}

fn get(store: &impl ProfileRead, scope: Scope<'_>, id: &str) -> Result<Body, ReadError> {
    let row = store.get(scope, id)?.ok_or(MISSING)?;
    if row.parent_id != id || !scope.allows(&row) {
        return Err(MISSING);
    }
    Ok(Body::Profile(Box::new(row.record.response(scope)?)))
}

fn practice(store: &impl ProfileRead) -> Option<(&str, &str)> {
    match store.actor()? {
        Actor::Practice {
            user_id,
            organisation_id,
        } if !trim(user_id).is_empty() && !organisation_id.is_empty() => {
            Some((trim(user_id), trim(organisation_id)))
        }
        _ => None,
    }
}

fn serve(store: &impl ProfileRead, request: Request<'_>) -> Result<Body, ReadError> {
    match request {
        Request::Mobile { id } => {
            let user_id = match store.actor() {
                Some(Actor::Mobile { user_id }) if !trim(user_id).is_empty() => trim(user_id),
                _ => {
                    return Err(ReadError::Service {
                        status: 401,
                        message: "Authentication required",
                    });
                }
            };
            get(store, Scope(Actor::Mobile { user_id }), required_id(id)?)
        }
        Request::Practice { id } => {
            let id = required_id(id)?;
            let (user_id, organisation_id) = practice(store).ok_or(MISSING)?;
            if organisation_id.is_empty() {
                return Err(MISSING);
            }
            get(
                store,
                Scope(Actor::Practice {
                    user_id,
                    organisation_id,
                }),
                id,
            )
        }
        Request::Search { name } => {
            let name = name
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or(bad_request("A valid search name is required."))?;
            let (user_id, organisation_id) =
                practice(store).ok_or(bad_request("Organisation context is required."))?;
            let text = trim(name);
            if text.is_empty() {
                return Err(bad_request("Name is required for searching."));
            }
            if organisation_id.is_empty() {
                return Err(bad_request("Organisation is required for searching."));
            }
            let scope = Scope(Actor::Practice {
                user_id,
                organisation_id,
            });
            let rows = store.search(scope, &pattern(text))?;
            let mut profiles = Vec::with_capacity(rows.len());
            for row in rows {
                if !scope.allows(&row) {
                    return Err(ReadError::Unavailable);
                }
                profiles.push(row.record.response(scope)?);
            }
            Ok(Body::Matches(profiles))
        }
    }
}

pub fn read(store: &impl ProfileRead, request: Request<'_>) -> Response {
    let fallback = match request {
        Request::Search { .. } => "Unable to search companions.",
        _ => "Unable to fetch parent.",
    };
    match serve(store, request) {
        Ok(body) => Response { status: 200, body },
        Err(ReadError::Service { status, message }) if (400..600).contains(&status) => Response {
            status,
            body: Body::Error { message },
        },
        Err(_) => Response {
            status: 500,
            body: Body::Error { message: fallback },
        },
    }
}
