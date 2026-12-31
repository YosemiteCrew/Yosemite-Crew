use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as URL};
use http::{
    HeaderMap, Method, Uri,
    header::{AUTHORIZATION, COOKIE},
};
use openssl::{
    hash::MessageDigest,
    pkey::{PKey, Private, Public},
    rsa::Rsa,
    sign::Signer,
};
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering::SeqCst},
};
use yc_auth::*;

fn context<T>(headers: &HeaderMap, f: impl FnOnce(&mut Context<'_>) -> T) -> T {
    f(&mut Context {
        headers,
        method: &Method::POST,
        uri: &Uri::default(),
        response: &mut HeaderMap::new(),
    })
}
fn call(h: &HeaderMap, r: Route, s: Option<&dyn Primary>, g: Option<&Grace>) -> Outcome {
    context(h, |ctx| guard(ctx, r, s, g))
}
fn attached(o: Outcome) -> Box<Session> {
    let Outcome::Next(Some(s)) = o else {
        panic!("missing session")
    };
    s
}
fn reply(o: Outcome, n: u16, msg: &str) {
    let Outcome::Reply(status, body) = o else {
        panic!("missing rejection")
    };
    assert_eq!((status, body), (n, json!({"message":msg})));
}
fn missing(o: Outcome) {
    reply(o, 401, "Authentication required")
}
fn mismatch(o: Outcome) {
    reply(o, 403, "Session not valid for this resource")
}
fn anonymous(o: Outcome) {
    assert!(matches!(o, Outcome::Next(None)))
}
fn forwarded(o: Outcome, e: Error) {
    assert!(matches!(o,Outcome::Forward(x) if x==e))
}
#[derive(Default)]
struct Sdk {
    payload: Value,
    error: Option<Error>,
    roles: Option<Value>,
    trace: Mutex<Vec<String>>,
    hook_error: bool,
    role_error: bool,
    revoked: Mutex<Vec<String>>,
}
impl Sdk {
    fn record(&self, s: String) {
        self.trace.lock().unwrap().push(s)
    }
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.trace.lock().unwrap())
    }
}
impl AuthProvider for Sdk {
    type Handle = String;
    fn verify(&self, c: &mut Context<'_>, p: Policy) -> Result<Option<Verified<String>>> {
        self.record(format!("{p:?}"));
        if let Some(e) = self.error {
            return Err(e);
        }
        let Some(claims) = self.payload.as_object() else {
            return Ok(None);
        };
        if c.method == Method::POST
            && c.headers.contains_key(COOKIE)
            && !c.headers.contains_key("anti-csrf")
        {
            return Err(Error::Csrf);
        }
        c.response.insert("x-checked", "yes".parse().unwrap());
        let id = c
            .headers
            .get("x-synthetic-case")
            .map_or("u", |v| v.to_str().unwrap());
        if self.revoked.lock().unwrap().iter().any(|r| r == id) {
            return Err(Error::Inactive);
        }
        Ok(Some(Verified {
            handle: id.into(),
            user_id: id.into(),
            recipe_id: format!("r{id}"),
            claims: claims.clone(),
        }))
    }
    fn resolve(&self, i: Identity<'_>) -> Result<Option<String>> {
        self.record(format!(
            "resolve {} {} {}",
            i.user_id,
            i.recipe_id,
            i.verified_email.is_some()
        ));
        if i.user_id == "denied" {
            return Err(Error::Inactive);
        }
        if self.hook_error {
            return Err(Error::Unavailable);
        }
        Ok((i.user_id != "original").then(|| format!("mapped-{}", i.user_id)))
    }
    fn session_roles(&self, h: &String) -> Result<Value> {
        self.record(format!("roles {h}"));
        if self.role_error {
            return Err(Error::Refresh);
        }
        self.roles.clone().ok_or(Error::Unavailable)
    }
    fn revoke(&self, h: String, _: &mut Context<'_>) -> Result<()> {
        self.record(format!("revoke {h}"));
        if self.role_error {
            Err(Error::Unavailable)
        } else {
            self.revoked.lock().unwrap().push(h);
            Ok(())
        }
    }
    fn roles(&self, id: &str, t: &str) -> Result<Vec<String>> {
        Ok(vec![id.into(), t.into()])
    }
    fn update(&self, id: &str, a: Update<'_>) -> Result<()> {
        let event = match a {
            Update::EnsureRole(r) => format!("ensure {r}"),
            Update::Grant(t, r) => format!("grant {t} {r}"),
            Update::Remove(t, r) => format!("remove {t} {r}"),
            Update::Metadata(m) => Value::Object(m).to_string(),
            Update::Delete => "delete".into(),
        };
        self.record(format!("{id} {event}"));
        if self.role_error && event.starts_with("grant") {
            return Err(Error::Unavailable);
        }
        Ok(())
    }
}
struct Bare;
impl AuthProvider for Bare {
    type Handle = ();
    fn verify(&self, _: &mut Context<'_>, _: Policy) -> Result<Option<Verified<()>>> {
        Ok(Some(Verified {
            handle: (),
            user_id: "u".into(),
            recipe_id: "r".into(),
            claims: Claims::new(),
        }))
    }
    fn revoke(&self, _: (), _: &mut Context<'_>) -> Result<()> {
        Ok(())
    }
}
fn primary(payload: Value) -> AuthService<Sdk> {
    AuthService(Sdk {
        payload,
        ..Sdk::default()
    })
}
#[test]
fn boundaries() {
    let h = HeaderMap::new();
    missing(call(&h, REQUIRE_ANY_AUTH, None, None));
    anonymous(call(&h, ATTACH_SESSION_IF_PRESENT, None, None));
    let svc = primary(Value::Null);
    missing(call(&h, REQUIRE_WEB_AUTH, Some(&svc), None));
    assert!(matches!(
        context(&h, |c| svc.require_session(c)),
        Err(Error::Required)
    ));
    let svc = primary(json!({"authProfile":"pet_parent_mobile"}));
    mismatch(call(&h, REQUIRE_WEB_AUTH, Some(&svc), None));
    anonymous(call(
        &h,
        Route {
            optional: true,
            ..REQUIRE_WEB_AUTH
        },
        Some(&svc),
        None,
    ));
    for r in [
        REQUIRE_MOBILE_AUTH,
        REQUIRE_ANY_AUTH,
        ATTACH_SESSION_IF_PRESENT,
    ] {
        assert_eq!(
            attached(call(&h, r, Some(&svc), None)).auth_profile,
            Some(Profile::Mobile)
        )
    }
    for payload in [
        json!({}),
        json!({"authProfile":"other","sessionEmail":1,"loginMethod":false,"st-ev":null,"st-mfa":"bad"}),
    ] {
        let svc = primary(payload);
        mismatch(call(&h, REQUIRE_WEB_AUTH, Some(&svc), None));
        let s = attached(call(&h, REQUIRE_ANY_AUTH, Some(&svc), None));
        assert_eq!(
            (&*s.login_method, s.email.as_ref(), s.email_verified),
            ("unknown", None, None)
        );
        assert!(s.mfa.is_none() && s.auth_profile.is_none() && s.roles.is_empty());
    }
}
#[test]
fn normalized() {
    let mut svc = primary(
        json!({"authProfile":"pims_web","sessionEmail":"a@example.invalid","st-ev":{"v":true},"loginMethod":"emailpassword","st-role":{"v":[false,"old"]},"st-mfa":{"c":{"totp":10,"otp":11},"v":true}}),
    );
    svc.0.roles = Some(json!(["live", 5]));
    let h = HeaderMap::new();
    let s = context(&h, |c| {
        let s = attached(guard(c, REQUIRE_WEB_AUTH, Some(&svc), None));
        assert_eq!(c.response["x-checked"], "yes");
        s
    });
    let f = s.fields();
    assert_eq!(
        (f.user_id, f.provider, f.email, f.email_verified),
        (
            "mapped-u",
            Provider::SuperTokens,
            Some("a@example.invalid"),
            Some(true)
        )
    );
    assert_eq!(
        (&*f.auth_session.provider_user_id, &*s.login_method),
        ("ru", "emailpassword")
    );
    assert_eq!(f.auth["authProfile"], "pims_web");
    assert!(s.permissions.is_empty());
    assert_eq!(s.roles, ["live"]);
    let m = s.mfa.as_ref().unwrap();
    assert!(m.completed && m.required);
    assert_eq!(m.completed_factors, ["totp", "otp"]);
    assert_eq!(svc.0.take(), ["Global", "resolve u ru true", "roles u"]);
    svc.0.roles = Some(json!([]));
    assert!(
        context(&h, |c| svc.require_mfa(c))
            .unwrap()
            .roles
            .is_empty()
    );
    assert_eq!(svc.0.take()[0], "GlobalWithMfa");
    for role in [Some(json!(false)), None] {
        svc.0.roles = role;
        assert_eq!(
            context(&h, |c| svc.require_session(c)).unwrap().roles,
            ["old"]
        )
    }
}
#[test]
fn claim_policy() {
    let mut h = HeaderMap::new();
    let svc = primary(
        json!({"st-mfa":{"v":false},"sessionEmail":"a@example.invalid","st-ev":{"v":"false"}}),
    );
    let s = context(&h, |c| svc.require_session(c)).unwrap();
    assert_eq!(s.email_verified, Some(false));
    let m = s.mfa.unwrap();
    assert!(m.required && !m.completed);
    assert_eq!(svc.0.take()[1], "resolve u ru false");
    assert!(matches!(
        context(&h, |c| svc.require_mfa(c)),
        Err(Error::InvalidClaims)
    ));
    h.insert(COOKIE, "".parse().unwrap());
    forwarded(
        call(&h, ATTACH_SESSION_IF_PRESENT, Some(&svc), None),
        Error::Csrf,
    );
    assert_eq!(context(&h, |c| svc.sign_out(c)), Err(Error::Csrf));
    h.insert("anti-csrf", "".parse().unwrap());
    h.insert("x-synthetic-case", "".parse().unwrap());
    forwarded(
        call(&h, REQUIRE_ANY_AUTH, Some(&svc), None),
        Error::InvalidClaims,
    );
    h.insert("x-synthetic-case", "original".parse().unwrap());
    assert_eq!(
        attached(call(&h, REQUIRE_ANY_AUTH, Some(&svc), None)).app_user_id,
        "original"
    );
}
#[test]
fn logout() {
    let svc = primary(json!({"st-mfa":{"v":false}}));
    let h = HeaderMap::new();
    context(&h, |c| svc.sign_out(c)).unwrap();
    assert_eq!(svc.0.take(), ["Logout", "revoke u"]);
    let mut svc = primary(json!({"st-mfa":{"v":false}}));
    svc.0.role_error = true;
    assert_eq!(context(&h, |c| svc.sign_out(c)), Err(Error::Unavailable));
    svc.0.take();
    for e in [
        Error::Expired,
        Error::InvalidClaims,
        Error::Required,
        Error::Refresh,
    ] {
        svc.0.error = Some(e);
        context(&h, |c| svc.sign_out(c)).unwrap();
        assert_eq!(svc.0.take(), ["Logout"])
    }
    context(&h, |c| primary(Value::Null).sign_out(c)).unwrap();
}
#[test]
fn admin() {
    let svc = AuthService(Bare);
    assert_eq!(svc.provider_name(), Provider::SuperTokens);
    assert_eq!(
        context(&HeaderMap::new(), |c| svc.require_session(c))
            .unwrap()
            .app_user_id,
        "u"
    );
    svc.remove_user_role("a", "r").unwrap();
    svc.set_user_role("a", "r").unwrap();
    assert!(
        svc.get_user_metadata("a").unwrap().is_empty()
            && svc.get_user_roles("a", None).unwrap().is_empty()
    );
    let mut svc = primary(Value::Null);
    svc.remove_user_role("a", "old").unwrap();
    svc.set_user_role("a", "new").unwrap();
    svc.update_user_name("a", "A", "B").unwrap();
    svc.delete_user("a").unwrap();
    assert_eq!(
        svc.0.take(),
        [
            "a remove public old",
            "a ensure new",
            "a grant public new",
            r#"a {"role":"new"}"#,
            r#"a {"first_name":"A","last_name":"B"}"#,
            "a delete"
        ]
    );
    assert_eq!(svc.get_user_roles("a", None).unwrap(), ["a", "public"]);
    assert_eq!(
        svc.get_user_roles("a", Some("custom")).unwrap(),
        ["a", "custom"]
    );
    svc.0.role_error = true;
    assert_eq!(svc.set_user_role("a", "new"), Err(Error::Unavailable));
    assert_eq!(svc.0.take(), ["a ensure new", "a grant public new"]);
}
struct Keys(PKey<Public>, Arc<AtomicUsize>);
impl KeyLoader for Keys {
    fn load(&self, uri: &str, _kid: &str) -> Option<SigningKey> {
        assert!(uri.starts_with("https://keys.invalid/"));
        self.1.fetch_add(1, SeqCst);
        Some(SigningKey {
            kid: "one".into(),
            public: self.0.clone(),
        })
    }
}
fn issuer(s: &str, pool: Pool) -> Issuer {
    Issuer {
        pool,
        issuer: format!("https://issuer.invalid/{s}"),
        jwks_uri: format!("https://keys.invalid/{s}@example.invalid"),
        audience: "app".into(),
    }
}
struct Fixture {
    key: PKey<Private>,
    calls: Arc<AtomicUsize>,
}
impl Fixture {
    fn new() -> Self {
        Self {
            key: PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap(),
            calls: Arc::default(),
        }
    }
    fn loader(&self) -> Box<dyn KeyLoader> {
        Box::new(Keys(
            PKey::public_key_from_der(&self.key.public_key_to_der().unwrap()).unwrap(),
            self.calls.clone(),
        ))
    }
    fn grace(&self) -> Grace {
        Grace::configure(
            "true",
            vec![
                issuer("w", Pool::Staff),
                issuer("m", Pool::Parent),
                issuer("f", Pool::Firebase),
            ],
            self.loader(),
        )
        .unwrap()
    }
    fn headers(&self, head: Value, body: Value) -> HeaderMap {
        self.raw(&head.to_string(), &body.to_string())
    }
    fn raw(&self, head: &str, body: &str) -> HeaderMap {
        let input = format!("{}.{}", URL.encode(head), URL.encode(body));
        let mut signer = Signer::new(MessageDigest::sha256(), &self.key).unwrap();
        let sig = signer.sign_oneshot_to_vec(input.as_bytes()).unwrap();
        let mut h = HeaderMap::new();
        let mut value =
            http::HeaderValue::from_str(&format!("Bearer  {input}.{} ", URL.encode(sig))).unwrap();
        value.set_sensitive(true);
        h.insert(AUTHORIZATION, value);
        h
    }
    fn count(&self) -> usize {
        self.calls.load(SeqCst)
    }
}
fn header() -> Value {
    json!({"alg":"RS256","kid":"one"})
}
fn body(s: &str) -> Value {
    json!({"iss":format!("https://issuer.invalid/{s}"),"sub":"legacy","aud":["app"],"exp":4102444800u64,"email":"a@example.invalid","email_verified":"true","given_name":"A","family_name":"B","authProfile":"pims_web"})
}
#[test]
fn signed_profiles() {
    let f = Fixture::new();
    let g = f.grace();
    for (id, provider, profile) in [
        ("w", Provider::Cognito, Profile::Web),
        ("m", Provider::Cognito, Profile::Mobile),
        ("f", Provider::Firebase, Profile::Mobile),
    ] {
        let mut b = body(id);
        if id == "w" {
            b["email_verified"] = json!(true);
            b["aud"] = json!("app")
        }
        let h = f.headers(header(), b);
        let (r, other) = if profile == Profile::Web {
            (REQUIRE_WEB_AUTH, REQUIRE_MOBILE_AUTH)
        } else {
            (REQUIRE_MOBILE_AUTH, REQUIRE_WEB_AUTH)
        };
        let s = attached(call(&h, r, None, Some(&g)));
        let fields = s.fields();
        assert_eq!(
            (
                fields.user_id,
                fields.provider,
                s.auth_profile,
                s.provider_user_id.as_str()
            ),
            ("legacy", provider, Some(profile), "legacy")
        );
        assert_eq!(
            (
                fields.first_name,
                fields.last_name,
                fields.email,
                fields.email_verified
            ),
            (Some("A"), Some("B"), Some("a@example.invalid"), Some(true))
        );
        assert!(s.roles.is_empty() && s.permissions.is_empty() && s.mfa.is_none());
        mismatch(call(&h, other, None, Some(&g)));
    }
    assert_eq!(f.count(), 3);
}
#[test]
fn incomplete_or_shared_issuer_settings_are_rejected_before_loading() {
    let f = Fixture::new();
    let configure =
        |other| Grace::configure("true", vec![issuer("w", Pool::Staff), other], f.loader());
    let mobile = || issuer("m", Pool::Parent);
    assert!(configure(mobile()).is_some());
    for invalid in [
        Issuer {
            audience: " \t".into(),
            ..mobile()
        },
        Issuer {
            issuer: "http://issuer.invalid/m".into(),
            ..mobile()
        },
        Issuer {
            jwks_uri: "https://keys.invalid/m?mode=mobile".into(),
            ..mobile()
        },
        Issuer {
            jwks_uri: issuer("w", Pool::Staff).jwks_uri,
            ..mobile()
        },
    ] {
        assert!(configure(invalid).is_none());
    }
    assert_eq!(f.count(), 0);
}

#[test]
fn oversized_session_inputs_stop_before_key_lookup() {
    let f = Fixture::new();
    let g = f.grace();
    let mut large = body("w");
    large["given_name"] = json!("x".repeat(16_384));
    let mut long_id = header();
    long_id["kid"] = json!("a".repeat(257));
    for h in [f.headers(header(), large), f.headers(long_id, body("w"))] {
        missing(call(&h, REQUIRE_WEB_AUTH, None, Some(&g)));
        assert_eq!(f.count(), 0);
    }
    let h = f.headers(header(), body("w"));
    let session = attached(call(&h, REQUIRE_WEB_AUTH, None, Some(&g)));
    assert_eq!(session.provider_user_id, "legacy");
    assert_eq!(f.count(), 1);
}

#[test]
fn legacy_rejections() {
    let f = Fixture::new();
    for flag in ["false", "TRUE", ""] {
        assert!(Grace::configure(flag, vec![issuer("w", Pool::Staff)], f.loader()).is_none())
    }
    assert!(Grace::configure("true", vec![], f.loader()).is_none());
    assert!(
        Grace::configure(
            "true",
            vec![issuer("w", Pool::Staff), issuer("w", Pool::Parent)],
            f.loader()
        )
        .is_none()
    );
    let g = f.grace();
    for uri in [
        "http://keys.invalid/w",
        "https://",
        "https://name@keys.invalid/w",
    ] {
        let mut i = issuer("w", Pool::Staff);
        i.jwks_uri = uri.into();
        assert!(Grace::configure("true", vec![i], f.loader()).is_none());
    }
    let deny = |h: &HeaderMap| missing(call(h, REQUIRE_ANY_AUTH, None, Some(&g)));
    deny(&HeaderMap::new());
    let mut h = f.headers(header(), body("w"));
    missing(call(&h, REQUIRE_WEB_AUTH, None, None));
    h.append(AUTHORIZATION, "".parse().unwrap());
    deny(&h);
    h.insert(
        AUTHORIZATION,
        http::HeaderValue::from_bytes(&[0xff]).unwrap(),
    );
    deny(&h);
    for raw in [
        "Bearer a.",
        "bearer ignored",
        "Bearer malformed",
        "Bearer a.b.c",
        "Bearer ..",
        "Bearer ",
    ] {
        h.insert(AUTHORIZATION, raw.parse().unwrap());
        deny(&h)
    }
    for raw in [
        format!("Bearer {}", "x".repeat(16385)),
        format!("Bearer {}.a.!!!", URL.encode(header().to_string())),
        format!("Bearer {}.!.AA", URL.encode(header().to_string())),
    ] {
        h.insert(AUTHORIZATION, raw.parse().unwrap());
        deny(&h);
    }
    for head in [
        json!({"kid":"one","alg":"HS256"}),
        json!({"alg":"RS256"}),
        json!({"alg":"RS256","kid":""}),
        json!({"alg":"RS256","kid":"one","crit":["x"]}),
    ] {
        deny(&f.headers(head, body("w")))
    }
    deny(&f.headers(header(), body("other")));
    let mut no_exp = body("w");
    no_exp.as_object_mut().unwrap().remove("exp");
    deny(&f.headers(header(), no_exp));
    for (field, value) in [
        ("aud", json!("wrong")),
        ("sub", json!("")),
        ("sub", json!(5)),
        ("exp", Value::Null),
    ] {
        let mut b = body("w");
        b[field] = value;
        deny(&f.headers(header(), b))
    }
    assert_eq!(f.count(), 0);
    for field in ["exp", "iat", "nbf"] {
        let mut b = body("w");
        b[field] = if field == "exp" {
            json!(1)
        } else {
            json!(4102444800u64)
        };
        deny(&f.headers(header(), b))
    }
    deny(&Fixture::new().headers(header(), body("w")));
    deny(&f.headers(json!({"alg":"RS256","kid":"other"}), body("w")));
    assert_eq!(f.count(), 2);
}
#[test]
fn precedence() {
    let f = Fixture::new();
    let g = f.grace();
    let h = f.headers(header(), body("w"));
    let mut svc = primary(json!({"authProfile":"pet_parent_mobile"}));
    let check = |s: &AuthService<Sdk>, r| call(&h, r, Some(s), Some(&g));
    mismatch(check(&svc, REQUIRE_WEB_AUTH));
    assert_eq!(
        attached(check(&svc, REQUIRE_ANY_AUTH)).provider,
        Provider::SuperTokens
    );
    svc.0.role_error = true;
    forwarded(check(&svc, ATTACH_SESSION_IF_PRESENT), Error::Refresh);
    svc.0.role_error = false;
    svc.0.hook_error = true;
    forwarded(check(&svc, REQUIRE_WEB_AUTH), Error::Unavailable);
    assert_eq!(svc.0.take().last().unwrap(), "resolve u ru false");
    for e in [
        Error::Refresh,
        Error::InvalidClaims,
        Error::Csrf,
        Error::Unavailable,
        Error::Inactive,
    ] {
        svc.0.error = Some(e);
        for r in [ATTACH_SESSION_IF_PRESENT, REQUIRE_ANY_AUTH] {
            forwarded(check(&svc, r), e)
        }
    }
    svc.0.error = Some(Error::Expired);
    reply(
        check(&svc, ATTACH_SESSION_IF_PRESENT),
        401,
        "try refresh token",
    );
    svc.0.error = Some(Error::Required);
    missing(check(&svc, ATTACH_SESSION_IF_PRESENT));
    assert_eq!(f.count(), 0);
    assert_eq!(
        attached(check(&primary(Value::Null), REQUIRE_WEB_AUTH)).provider,
        Provider::Cognito
    );
}
#[test]
fn concurrent_requests() {
    let f = Fixture::new();
    let g = f.grace();
    let h = f.headers(header(), body("w"));
    let svc = primary(json!({}));
    std::thread::scope(|scope| {
        for n in 0..12 {
            let (g, h, svc) = (&g, &h, &svc);
            scope.spawn(move || {
                assert_eq!(
                    attached(call(h, REQUIRE_WEB_AUTH, None, Some(g))).app_user_id,
                    "legacy"
                );
                let mut req = h.clone();
                req.insert("x-synthetic-case", n.to_string().parse().unwrap());
                assert_eq!(
                    attached(call(&req, REQUIRE_ANY_AUTH, Some(svc), Some(g))).app_user_id,
                    format!("mapped-{n}")
                );
            });
        }
    });
    assert_eq!(f.count(), 1);
}

#[test]
fn signed_objects_are_unambiguous() {
    let f = Fixture::new();
    let g = f.grace();
    let payload = body("w").to_string();
    let head = header().to_string();
    for invalid in [
        r#"["RS256","one"]"#,
        r#"{"kid":"one"}"#,
        r#"{"alg":"RS256","kid":7}"#,
        r#"{"alg":"RS256","kid":"one"}{}"#,
        r#"{"alg":"RS256","kid":"one","typ":}"#,
        r#"{"alg":"RS256","kid":"one","crit":null}"#,
        r#"{"kid":"one","alg":"RS256","b64":null}"#,
        r#"{"kid":"zero","kid":"one","alg":"RS256"}"#,
    ] {
        missing(call(
            &f.raw(invalid, &payload),
            REQUIRE_WEB_AUTH,
            None,
            Some(&g),
        ));
    }
    for name in ["email_verified", "sub", "iss", "aud", "exp", "given_name"] {
        let duplicate = format!("{{\"{name}\":false,{}", &payload[1..]);
        missing(call(
            &f.raw(&head, &duplicate),
            REQUIRE_WEB_AUTH,
            None,
            Some(&g),
        ));
        let mut absent = body("w");
        absent.as_object_mut().unwrap().remove(name);
        if name == "given_name" || name == "email_verified" {
            let s = attached(call(
                &f.headers(header(), absent),
                REQUIRE_WEB_AUTH,
                None,
                Some(&g),
            ));
            if name == "given_name" {
                assert!(s.first_name.is_none())
            } else {
                assert_eq!(s.email_verified, Some(false))
            }
        } else {
            missing(call(
                &f.headers(header(), absent),
                REQUIRE_WEB_AUTH,
                None,
                Some(&g),
            ))
        }
    }
}
#[test]
fn ambiguous_transport() {
    let f = Fixture::new();
    let g = f.grace();
    let svc = primary(json!({"authProfile":"pims_web"}));
    let mut h = f.headers(header(), body("w"));
    h.append(AUTHORIZATION, "".parse().unwrap());
    missing(call(&h, REQUIRE_WEB_AUTH, Some(&svc), Some(&g)));
    assert_eq!(context(&h, |c| svc.sign_out(c)), Err(Error::Required));
    assert!(matches!(
        context(&h, |c| svc.get_session(c)),
        Err(Error::Required)
    ));
    h.insert(AUTHORIZATION, "Bearer ,".parse().unwrap());
    missing(call(&h, ATTACH_SESSION_IF_PRESENT, Some(&svc), Some(&g)));
    h.remove(AUTHORIZATION);
    h.insert(COOKIE, "".parse().unwrap());
    h.append("anti-csrf", "".parse().unwrap());
    h.append("anti-csrf", "".parse().unwrap());
    forwarded(
        call(&h, ATTACH_SESSION_IF_PRESENT, Some(&svc), Some(&g)),
        Error::Csrf,
    );
    assert_eq!(context(&h, |c| svc.sign_out(c)), Err(Error::Csrf));
    assert!(svc.0.take().is_empty());
    assert_eq!(f.count(), 0);
}
#[test]
fn malformed_mfa_never_completes() {
    for claim in [
        json!({}),
        json!({"v":null}),
        json!({"v":"false"}),
        json!({"v":true,"c":{"totp":false}}),
        json!({"v":true,"c":[]}),
    ] {
        let svc = primary(json!({"st-mfa":claim}));
        let h = HeaderMap::new();
        let m = attached(call(&h, REQUIRE_ANY_AUTH, Some(&svc), None))
            .mfa
            .unwrap();
        assert!(m.required && !m.completed && m.completed_factors.is_empty());
        assert!(matches!(
            context(&h, |c| svc.require_mfa(c)),
            Err(Error::InvalidClaims)
        ));
    }
}
#[test]
fn revocation_does_not_reopen_grace() {
    let f = Fixture::new();
    let g = f.grace();
    let h = f.headers(header(), body("w"));
    let svc = primary(json!({"authProfile":"pims_web"}));
    assert_eq!(
        attached(call(&h, REQUIRE_WEB_AUTH, Some(&svc), Some(&g))).provider,
        Provider::SuperTokens
    );
    context(&h, |c| svc.sign_out(c)).unwrap();
    for r in [ATTACH_SESSION_IF_PRESENT, REQUIRE_ANY_AUTH] {
        forwarded(call(&h, r, Some(&svc), Some(&g)), Error::Inactive)
    }
    let mut other = h.clone();
    other.insert("x-synthetic-case", "denied".parse().unwrap());
    forwarded(
        call(&other, ATTACH_SESSION_IF_PRESENT, Some(&svc), Some(&g)),
        Error::Inactive,
    );
    assert_eq!(svc.0.take().last().unwrap(), "resolve denied rdenied false");
    other.insert("x-synthetic-case", "other".parse().unwrap());
    assert_eq!(
        attached(call(&other, REQUIRE_WEB_AUTH, Some(&svc), Some(&g))).app_user_id,
        "mapped-other"
    );
    assert_eq!(f.count(), 0);
}

#[test]
fn failed_lookups_count_towards_limit_but_cached_sessions_still_work() {
    let f = Fixture::new();
    let g = f.grace();
    let unknown = f.headers(json!({"alg":"RS256","kid":"other"}), body("w"));
    let valid = f.headers(header(), body("w"));
    let check = |h| call(h, REQUIRE_WEB_AUTH, None, Some(&g));
    for _ in 0..4 {
        missing(check(&unknown));
    }
    assert_eq!(f.count(), 4);
    attached(check(&valid));
    assert_eq!(f.count(), 5);
    missing(check(&unknown));
    attached(check(&valid));
    assert_eq!(f.count(), 5);
}
