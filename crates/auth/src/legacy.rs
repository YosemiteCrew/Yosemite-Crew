//! Time-boxed migration path. Configuration comes exclusively from the host.
use super::{Claims, Profile, Provider, Session, string};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as URL};
use openssl::{
    hash::MessageDigest,
    pkey::{PKey, Public},
    rsa::Padding,
    sign::Verifier,
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub enum Pool {
    Staff,
    Parent,
    Firebase,
}
pub struct Issuer {
    pub pool: Pool,
    pub issuer: String,
    pub audience: String,
    pub jwks_uri: String,
}
pub struct SigningKey {
    pub kid: String,
    pub public: PKey<Public>,
}
/// Fetch only the configured HTTPS endpoint with a bounded timeout and no
/// redirects. Return exactly one matching RS256 signing key, never a default.
/// Treat the opaque kid as data, never as a path or network address.
pub trait KeyLoader: Send + Sync {
    fn load(&self, jwks_uri: &str, kid: &str) -> Option<SigningKey>;
}
#[derive(Default)]
struct Cache {
    keys: VecDeque<(String, Instant, PKey<Public>)>,
    requests: VecDeque<Instant>,
}
impl Cache {
    fn key(
        &mut self,
        now: Instant,
        kid: &str,
        fetch: impl FnOnce() -> Option<PKey<Public>>,
    ) -> Option<PKey<Public>> {
        self.keys
            .retain(|(_, at, _)| now.duration_since(*at) < Duration::from_secs(600));
        if let Some(i) = self.keys.iter().position(|(id, _, _)| id == kid) {
            let entry = self.keys.remove(i)?;
            let key = entry.2.clone();
            self.keys.push_back(entry);
            return Some(key);
        }
        self.requests
            .retain(|at| now.duration_since(*at) < Duration::from_secs(60));
        if self.requests.len() >= 5 {
            return None;
        }
        self.requests.push_back(now);
        let key = fetch()?;
        if key.rsa().ok()?.n().num_bits() < 2048 {
            return None;
        }
        if self.keys.len() >= 20 {
            self.keys.pop_front();
        }
        self.keys.push_back((kid.into(), now, key.clone()));
        Some(key)
    }
}
struct Source {
    config: Issuer,
    cache: Mutex<Cache>,
}
pub struct Grace {
    sources: Vec<Source>,
    loader: Box<dyn KeyLoader>,
}
// Serde structs can also accept positional arrays. Require JSON objects
// with unique top-level names before interpreting any JOSE or claim fields.
struct Object;
impl<'de> serde::de::Visitor<'de> for Object {
    type Value = Claims;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a JSON object")
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Claims, A::Error> {
        let mut fields = Claims::new();
        while let Some((name, value)) = map.next_entry::<String, Value>()? {
            if fields.insert(name, value).is_some() {
                return Err(serde::de::Error::custom("duplicate field"));
            }
        }
        Ok(fields)
    }
}
fn object(data: &[u8]) -> Option<Claims> {
    let mut parser = serde_json::Deserializer::from_slice(data);
    let fields = serde::Deserializer::deserialize_map(&mut parser, Object).ok()?;
    parser.end().ok()?;
    Some(fields)
}
#[derive(Deserialize)]
struct Payload {
    iss: String,
    sub: String,
    aud: Value,
    exp: u64,
    #[serde(default)]
    nbf: u64,
    #[serde(default)]
    iat: u64,
}
fn secure_uri(value: &str) -> bool {
    value.parse::<http::Uri>().is_ok_and(|u| {
        u.scheme_str() == Some("https")
            && u.host().is_some_and(|h| !h.is_empty())
            && u.authority().is_some_and(|a| !a.as_str().contains('@'))
            && u.query().is_none()
    })
}
impl Grace {
    /// None means disabled or incomplete. Reject ambiguous profile/endpoint mappings.
    pub fn configure(flag: &str, issuers: Vec<Issuer>, loader: Box<dyn KeyLoader>) -> Option<Self> {
        if flag != "true" || issuers.is_empty() {
            return None;
        }
        let mut sources: Vec<Source> = vec![];
        for config in issuers {
            if config.audience.trim().is_empty()
                || !secure_uri(&config.issuer)
                || !secure_uri(&config.jwks_uri)
                || sources.iter().any(|s| {
                    s.config.issuer == config.issuer || s.config.jwks_uri == config.jwks_uri
                })
            {
                return None;
            }
            sources.push(Source {
                config,
                cache: Mutex::default(),
            })
        }
        Some(Self { sources, loader })
    }
    pub(crate) fn verify(&self, token: &str) -> Option<Session> {
        if token.len() > 16384 {
            return None;
        }
        let (input, sig) = token.rsplit_once('.')?;
        let (header, body) = input.split_once('.')?;
        let h = object(&URL.decode(header).ok()?)?;
        let kid = h.get("kid")?.as_str()?;
        if h.get("alg")? != "RS256"
            || kid.trim().is_empty()
            || kid.len() > 256
            || h.contains_key("crit")
            || h.contains_key("b64")
        {
            return None;
        }
        let signature = URL.decode(sig).ok()?;
        let bytes = URL.decode(body).ok()?;
        let claims = object(&bytes)?;
        let p: Payload = serde_json::from_slice(&bytes).ok()?;
        let source = self.sources.iter().find(|s| s.config.issuer == p.iss)?;
        let config = &source.config;
        let audience = match &p.aud {
            Value::Array(list) => {
                list.iter().all(Value::is_string) && list.iter().any(|a| a == &config.audience)
            }
            a => a == &config.audience,
        };
        if !audience || p.sub.trim().is_empty() {
            return None;
        }
        // Single flight per endpoint. Hold the lock across the bounded fetch only.
        let key = source.cache.lock().ok()?.key(Instant::now(), kid, || {
            self.loader
                .load(&config.jwks_uri, kid)
                .filter(|k| k.kid == kid)
                .map(|k| k.public)
        })?;
        let mut verifier = Verifier::new(MessageDigest::sha256(), &key).ok()?;
        verifier.set_rsa_padding(Padding::PKCS1).ok()?;
        if !verifier.verify_oneshot(&signature, input.as_bytes()).ok()? {
            return None;
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        if now >= p.exp || now < p.nbf || now < p.iat {
            return None;
        }
        let (provider, profile) = match config.pool {
            Pool::Staff => (Provider::Cognito, Profile::Web),
            Pool::Parent => (Provider::Cognito, Profile::Mobile),
            Pool::Firebase => (Provider::Firebase, Profile::Mobile),
        };
        Some(Session {
            app_user_id: p.sub.clone(),
            provider_user_id: p.sub,
            provider,
            auth_profile: Some(profile),
            login_method: "unknown".into(),
            email: string(&claims, "email"),
            email_verified: Some(
                claims
                    .get("email_verified")
                    .is_some_and(|v| v == true || v == "true"),
            ),
            first_name: string(&claims, "given_name"),
            last_name: string(&claims, "family_name"),
            roles: vec![],
            permissions: vec![],
            claims,
            mfa: None,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_boundaries() {
        let mut c = Cache::default();
        let start = Instant::now();
        for der in [
            PKey::generate_ed25519()
                .unwrap()
                .public_key_to_der()
                .unwrap(),
            openssl::rsa::Rsa::generate(1024)
                .unwrap()
                .public_key_to_der()
                .unwrap(),
        ] {
            let mut separate = Cache::default();
            assert!(
                separate
                    .key(start, "wrong", || PKey::public_key_from_der(&der).ok())
                    .is_none()
            );
            assert!(separate.keys.is_empty());
        }
        let key = PKey::public_key_from_der(
            &openssl::rsa::Rsa::generate(2048)
                .unwrap()
                .public_key_to_der()
                .unwrap(),
        )
        .unwrap();
        let t = Instant::now();
        let calls = std::cell::Cell::new(0);
        let fetch = || {
            calls.set(calls.get() + 1);
            Some(key.clone())
        };
        let miss = || None;
        for i in 0..20 {
            let when = t + Duration::from_secs(i / 5 * 60);
            assert!(c.key(when, &i.to_string(), fetch).is_some());
        }
        assert!(c.key(t + Duration::from_secs(239), "x", fetch).is_none());
        assert_eq!(calls.get(), 20);
        let at = t + Duration::from_secs(240);
        assert!(c.key(at, "0", miss).is_some());
        assert!(c.key(at, "x", fetch).is_some());
        assert_eq!(calls.get(), 21);
        assert!(c.key(at, "1", miss).is_none());
        assert!(c.key(t + Duration::from_secs(599), "0", miss).is_some());
        assert!(c.key(t + Duration::from_secs(600), "0", miss).is_none());
    }
}
