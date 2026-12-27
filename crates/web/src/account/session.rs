use super::{Failure, Operation, Request, Scope};
use url::{Origin, Url};

pub(super) fn allowed(origin: &Origin) -> bool {
    matches!(origin, Origin::Tuple(s,h,_) if s=="https"
        || (s=="http" && matches!(h.to_string().as_str(),"localhost"|"127.0.0.1"|"[::1]")))
}

/// A fixed API base, including any path prefix used by this installation.
pub struct Endpoint(String);

pub struct Outbound<'a> {
    pub request: Request,
    pub url: String,
    pub practice: Option<&'a str>,
}

impl Endpoint {
    /// The expected origin comes from the signed-in session provider.
    pub fn new(base: &str, expected_origin: &str) -> Result<Self, Failure> {
        let api = Url::parse(base).map_err(|_| Failure::Denied)?;
        let origin = api.origin();
        if !allowed(&origin)
            || origin.ascii_serialization() != expected_origin
            || !api.username().is_empty()
            || api.password().is_some()
            || api.query().is_some()
            || api.fragment().is_some()
            || base.contains(['\\', '\r', '\n', '\t'])
        {
            return Err(Failure::Denied);
        }
        Ok(Self(api.as_str().trim_end_matches('/').to_owned()))
    }

    pub fn prepare<'a>(
        &self,
        page: &Origin,
        scope: &'a Scope,
        operation: &Operation,
    ) -> Result<Outbound<'a>, Failure> {
        if !allowed(page) {
            return Err(Failure::Denied);
        }
        let request = operation.request(page)?;
        let (base, practice) = if *operation == Operation::Status {
            (page.ascii_serialization(), None)
        } else {
            let practice = scope.practice_id.as_deref().filter(|s| !s.is_empty());
            if practice.is_some_and(|s| s.trim() != s || s.chars().any(char::is_control)) {
                return Err(Failure::Denied);
            }
            (self.0.clone(), practice)
        };
        Ok(Outbound {
            url: format!("{base}{}", request.path),
            request,
            practice,
        })
    }
}
