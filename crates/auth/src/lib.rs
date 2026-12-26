//! Request-scoped session policy. Run blocking SDK adapters off the async executor.
//! Never log request headers, session objects or claims.
mod legacy;
use http::{HeaderMap, Method, Uri, header::AUTHORIZATION};
pub use legacy::*;
use serde_json::{Map, Value, json};

pub type Claims = Map<String, Value>;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Profile {
    Web,
    Mobile,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Provider {
    SuperTokens,
    Cognito,
    Firebase,
}
pub struct Mfa {
    pub required: bool,
    pub completed: bool,
    pub completed_factors: Vec<String>,
}
pub struct Session {
    pub app_user_id: String,
    pub provider_user_id: String,
    pub provider: Provider,
    pub auth_profile: Option<Profile>,
    pub login_method: String,
    pub email: Option<String>,
    pub email_verified: Option<bool>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub roles: Vec<String>,
    pub permissions: Vec<String>,
    pub claims: Claims,
    pub mfa: Option<Mfa>,
}
pub struct Context<'a> {
    pub headers: &'a HeaderMap,
    pub method: &'a Method,
    pub uri: &'a Uri,
    pub response: &'a mut HeaderMap,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Required,
    Expired,
    ProfileMismatch,
    // Forward these to the SDK error handler, including on optional routes.
    Refresh,
    InvalidClaims,
    Csrf,
    Inactive,
    Unavailable,
}
pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    Global,
    GlobalWithMfa,
    Logout,
}
/// A verified, active session handle. Never construct from decoded client claims.
pub struct Verified<H> {
    pub handle: H,
    pub user_id: String,
    pub recipe_id: String,
    pub claims: Claims,
}

pub struct Identity<'a> {
    pub user_id: &'a str,
    pub recipe_id: &'a str,
    pub profile: Option<Profile>,
    pub verified_email: Option<&'a str>,
    pub login_method: &'a str,
    pub claims: &'a Claims,
}
pub enum Update<'a> {
    Metadata(Claims),
    EnsureRole(&'a str),
    Grant(&'a str, &'a str),
    Remove(&'a str, &'a str),
    Delete,
}
/// Trusted primary boundary. Verify integrity, lifetime, issuer, revocation and
/// anti-CSRF for every policy. Only Logout omits global claim validators.
/// Return None only for absent sessions. Map known revocations and disabled
/// accounts to Inactive, even if the SDK reports unauthorised. Never downgrade
/// refresh, invalid claims or transport errors to absence, which permits grace.
pub trait AuthProvider: Sync {
    type Handle;
    fn verify(
        &self,
        ctx: &mut Context<'_>,
        policy: Policy,
    ) -> Result<Option<Verified<Self::Handle>>>;
    fn revoke(&self, handle: Self::Handle, ctx: &mut Context<'_>) -> Result<()>;
    /// Resolve by the verified provider binding. Never link via raw email claims.
    fn resolve(&self, _input: Identity<'_>) -> Result<Option<String>> {
        Ok(None)
    }
    fn session_roles(&self, _handle: &Self::Handle) -> Result<Value> {
        Ok(Value::Null)
    }
    fn update(&self, _id: &str, _action: Update<'_>) -> Result<()> {
        Ok(())
    }
    fn metadata(&self, _id: &str) -> Result<Claims> {
        Ok(Claims::new())
    }
    fn roles(&self, _id: &str, _tenant: &str) -> Result<Vec<String>> {
        Ok(vec![])
    }
}
fn string(c: &Claims, k: &str) -> Option<String> {
    c.get(k)?.as_str().map(str::to_owned)
}
fn strings(v: &Value) -> Option<Vec<String>> {
    Some(
        v.as_array()?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
    )
}
// Reject ambiguous credentials before an SDK can choose a different
// occurrence from the one seen by the guard or logout handler.
fn check_headers(headers: &HeaderMap) -> Result<()> {
    for (name, error) in [
        ("authorization", Error::Required),
        ("anti-csrf", Error::Csrf),
    ] {
        let mut values = headers.get_all(name).iter();
        if let Some(first) = values.next()
            && (values.next().is_some()
                || first.as_bytes().contains(&b',')
                || first.to_str().is_err())
        {
            return Err(error);
        }
    }
    Ok(())
}
fn mfa(c: &Claims) -> Option<Mfa> {
    let claim = c.get("st-mfa")?.as_object()?;
    let factors_valid = claim.get("c").is_none_or(|v| {
        v.as_object().is_some_and(|factors| {
            factors
                .iter()
                .all(|(name, time)| !name.trim().is_empty() && time.is_u64())
        })
    });
    let completed_factors: Vec<_> = claim
        .get("c")
        .and_then(Value::as_object)
        .into_iter()
        .filter(|_| factors_valid)
        .flat_map(|o| o.keys().cloned())
        .collect();
    let completed = factors_valid && claim.get("v") == Some(&Value::Bool(true));
    Some(Mfa {
        required: !completed || !completed_factors.is_empty(),
        completed,
        completed_factors,
    })
}
const PUBLIC: &str = "public";
pub struct AuthService<P>(pub P);
impl<P: AuthProvider> AuthService<P> {
    pub fn provider_name(&self) -> Provider {
        Provider::SuperTokens
    }
    pub fn get_session(&self, ctx: &mut Context<'_>) -> Result<Option<Session>> {
        self.read(ctx, Policy::Global)
    }
    pub fn require_session(&self, ctx: &mut Context<'_>) -> Result<Session> {
        self.get_session(ctx)?.ok_or(Error::Required)
    }
    pub fn require_mfa(&self, ctx: &mut Context<'_>) -> Result<Session> {
        self.read(ctx, Policy::GlobalWithMfa)?
            .ok_or(Error::Required)
    }
    fn read(&self, ctx: &mut Context<'_>, policy: Policy) -> Result<Option<Session>> {
        check_headers(ctx.headers)?;
        let Some(Verified {
            handle,
            user_id,
            recipe_id,
            claims,
        }) = self.0.verify(ctx, policy)?
        else {
            return Ok(None);
        };
        if user_id.trim().is_empty() || recipe_id.trim().is_empty() {
            return Err(Error::InvalidClaims);
        }
        let auth_profile = match string(&claims, "authProfile").as_deref() {
            Some("pims_web") => Some(Profile::Web),
            Some("pet_parent_mobile") => Some(Profile::Mobile),
            _ => None,
        };
        let login_method = string(&claims, "loginMethod").unwrap_or_else(|| "unknown".into());
        let email = string(&claims, "sessionEmail");
        let email_verified = claims
            .get("st-ev")
            .and_then(Value::as_object)
            .map(|o| o.get("v") == Some(&Value::Bool(true)));
        let mfa = mfa(&claims);
        if policy == Policy::GlobalWithMfa && !mfa.as_ref().is_some_and(|state| state.completed) {
            return Err(Error::InvalidClaims);
        }
        let app_user_id = self
            .0
            .resolve(Identity {
                user_id: &user_id,
                recipe_id: &recipe_id,
                profile: auth_profile,
                verified_email: email.as_deref().filter(|_| email_verified == Some(true)),
                login_method: &login_method,
                claims: &claims,
            })?
            .unwrap_or(user_id);
        if app_user_id.trim().is_empty() {
            return Err(Error::InvalidClaims);
        }
        let roles = match self.0.session_roles(&handle) {
            Ok(value) => strings(&value),
            Err(Error::Unavailable) => None,
            Err(active) => return Err(active),
        }
        .or_else(|| strings(claims.get("st-role")?.get("v")?))
        .unwrap_or_default();
        Ok(Some(Session {
            app_user_id,
            provider_user_id: recipe_id,
            provider: self.provider_name(),
            auth_profile,
            login_method,
            email,
            email_verified,
            first_name: None,
            last_name: None,
            roles,
            permissions: vec![],
            claims,
            mfa,
        }))
    }
    pub fn sign_out(&self, ctx: &mut Context<'_>) -> Result<()> {
        check_headers(ctx.headers)?;
        match self.0.verify(ctx, Policy::Logout) {
            Ok(Some(s)) => self.0.revoke(s.handle, ctx),
            Ok(None)
            | Err(Error::Refresh | Error::InvalidClaims | Error::Expired | Error::Required) => {
                Ok(())
            }
            Err(e) => Err(e),
        }
    }
    pub fn update_user_name(&self, id: &str, first: &str, last: &str) -> Result<()> {
        self.0.update(
            id,
            Update::Metadata(Claims::from_iter([
                ("first_name".into(), json!(first)),
                ("last_name".into(), json!(last)),
            ])),
        )
    }
    pub fn get_user_metadata(&self, id: &str) -> Result<Claims> {
        self.0.metadata(id)
    }
    pub fn get_user_roles(&self, id: &str, tenant: Option<&str>) -> Result<Vec<String>> {
        self.0.roles(id, tenant.unwrap_or(PUBLIC))
    }
    pub fn set_user_role(&self, id: &str, role: &str) -> Result<()> {
        self.0.update(id, Update::EnsureRole(role))?;
        self.0.update(id, Update::Grant(PUBLIC, role))?;
        self.0.update(
            id,
            Update::Metadata(Claims::from_iter([("role".into(), json!(role))])),
        )
    }
    pub fn remove_user_role(&self, id: &str, role: &str) -> Result<()> {
        self.0.update(id, Update::Remove(PUBLIC, role))
    }
    pub fn delete_user(&self, id: &str) -> Result<()> {
        self.0.update(id, Update::Delete)
    }
}
pub trait Primary: Sync {
    fn get(&self, ctx: &mut Context<'_>) -> Result<Option<Session>>;
}
impl<P: AuthProvider> Primary for AuthService<P> {
    fn get(&self, ctx: &mut Context<'_>) -> Result<Option<Session>> {
        self.get_session(ctx)
    }
}

pub struct Route {
    pub profile: Option<Profile>,
    pub optional: bool,
}
pub const REQUIRE_WEB_AUTH: Route = Route {
    profile: Some(Profile::Web),
    optional: false,
};
pub const REQUIRE_MOBILE_AUTH: Route = Route {
    profile: Some(Profile::Mobile),
    optional: false,
};
pub const REQUIRE_ANY_AUTH: Route = Route {
    profile: None,
    optional: false,
};
pub const ATTACH_SESSION_IF_PRESENT: Route = Route {
    profile: None,
    optional: true,
};
/// Borrowed request fields share the exact normalized session and claims.
pub struct Fields<'a> {
    pub auth: &'a Claims,
    pub user_id: &'a str,
    pub provider: Provider,
    pub email: Option<&'a str>,
    pub email_verified: Option<bool>,
    pub first_name: Option<&'a str>,
    pub last_name: Option<&'a str>,
    pub auth_session: &'a Session,
}
impl Session {
    pub fn fields(&self) -> Fields<'_> {
        Fields {
            auth: &self.claims,
            user_id: &self.app_user_id,
            provider: self.provider,
            email: self.email.as_deref(),
            email_verified: self.email_verified,
            first_name: self.first_name.as_deref(),
            last_name: self.last_name.as_deref(),
            auth_session: self,
        }
    }
}
pub enum Outcome {
    Next(Option<Box<Session>>),
    Reply(u16, Value),
    Forward(Error),
}
pub fn guard(
    ctx: &mut Context<'_>,
    route: Route,
    service: Option<&dyn Primary>,
    grace: Option<&Grace>,
) -> Outcome {
    let result = service
        .map_or(Ok(None), |s| {
            check_headers(ctx.headers).and_then(|()| s.get(ctx))
        })
        .and_then(|primary| {
            let session = primary.or_else(|| {
                let verifier = grace?;
                let mut headers = ctx.headers.get_all(AUTHORIZATION).iter();
                let token = headers.next()?.to_str().ok()?.strip_prefix("Bearer ")?;
                if headers.next().is_some() {
                    return None;
                }
                verifier.verify(token.trim())
            });
            match session {
                Some(s) if route.profile.is_none() || s.auth_profile == route.profile => {
                    Ok(Some(Box::new(s)))
                }
                _ if route.optional => Ok(None),
                None => Err(Error::Required),
                Some(_) => Err(Error::ProfileMismatch),
            }
        });
    match result {
        Ok(s) => Outcome::Next(s),
        Err(Error::Required) => Outcome::Reply(401, json!({"message":"Authentication required"})),
        Err(Error::Expired) => Outcome::Reply(401, json!({"message":"try refresh token"})),
        Err(Error::ProfileMismatch) => Outcome::Reply(
            403,
            json!({"message":"Session not valid for this resource"}),
        ),
        Err(e) => Outcome::Forward(e),
    }
}
