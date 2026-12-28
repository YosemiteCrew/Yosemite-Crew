use serde_json::{Value, json};
use yc_mobile::{
    configuration_startup::*,
    update_policy::{AppIdentity, Kind, Platform},
    update_sheet::{Action, Effect, Event, Failed, PreferenceRead},
};

fn build<'a>() -> Build<'a> {
    Build {
        app_env: "production",
        production: "primary",
        development: "sandbox",
        path: "/fixture",
        use_dev_api: false,
        skip_remote_fetch: false,
        overrides: Overrides::default(),
        preview: None,
    }
}

#[derive(Default)]
struct Memory {
    ios: bool,
    demo: Option<DemoRead>,
    fetch: Option<Fetch>,
    preference: Option<PreferenceRead<Value>>,
    trace: Vec<&'static str>,
    url: String,
    timeout: u32,
    clients: Option<(String, String)>,
    review: Option<bool>,
    border: bool,
    fail: Option<&'static str>,
}

impl Host for Memory {
    fn read_demo_mode(&mut self, read: DemoRead) {
        self.trace.push("local");
        self.demo = Some(read);
    }
    fn get(&mut self, url: &str, timeout_ms: u32, request: Fetch) {
        self.trace.push("get");
        self.url = url.into();
        self.timeout = timeout_ms;
        self.fetch = Some(request);
    }
    fn restore_demo(&mut self, development: &str) -> Result<(), Failed> {
        self.trace.push("restore");
        assert!(development == "sandbox");
        if self.fail == Some("restore") {
            return Err(Failed);
        }
        Ok(())
    }
    fn configure_clients(&mut self, api: &str, practice: &str) -> Result<(), Failed> {
        self.trace.push("clients");
        self.clients = Some((api.into(), practice.into()));
        if self.fail == Some("clients") {
            return Err(Failed);
        }
        Ok(())
    }
    fn review_login(&mut self, enabled: bool) {
        self.trace.push("review");
        self.review = Some(enabled);
    }
    fn glass_border(&self) -> bool {
        self.border
    }
    fn set_glass_border(&mut self, enabled: bool) {
        self.trace.push("border");
        self.border = enabled;
    }
    fn identity(&mut self) -> AppIdentity<'_> {
        self.trace.push("identity");
        AppIdentity {
            platform: if self.ios {
                Platform::Ios
            } else {
                Platform::Android
            },
            version: Some("1"),
            build_number: Some("1"),
            bundle_id: Some("synthetic"),
        }
    }
    fn read_deferral(&mut self, read: PreferenceRead<Value>) {
        self.trace.push("defer");
        self.preference = Some(read);
    }
}

impl Memory {
    fn start(&mut self, s: &mut Startup<'_>, stored: Option<&str>) {
        s.begin(self);
        if let Some(read) = self.demo.take() {
            s.demo_read(self, read, Ok(stored));
        }
    }
    fn respond(&mut self, s: &mut Startup<'_>, data: Value) {
        let request = self.fetch.take().unwrap();
        s.fetched(self, request, Ok(data));
    }
    fn uses(&self, api: &str, practice: &str) -> bool {
        self.clients
            .as_ref()
            .is_some_and(|(a, p)| a == api && p == practice)
    }
}

fn suggested() -> Value {
    json!({"env":"dev","appUpdate":{"enabled":true,"latestVersion":"2","remindAfterHours":1}})
}

#[test]
fn helpers_recognize_aliases_without_trimming() {
    for s in ["PROD", "Production"] {
        assert!(is_production_mobile_env(Some(s)));
        assert!(!is_development_mobile_env(Some(s)));
    }
    for s in ["DEV", "Development"] {
        assert!(is_development_mobile_env(Some(s)));
        assert!(!is_production_mobile_env(Some(s)));
    }
    for s in [None, Some(""), Some("prod "), Some(" dev"), Some("staging")] {
        assert!(!is_production_mobile_env(s) && !is_development_mobile_env(s));
    }
}

#[test]
fn explicit_url_beats_local_and_only_exact_production_selects_primary() {
    let mut b = build();
    assert!(b.config_url(None) == "primary/fixture");
    b.app_env = "prod";
    b.overrides.config_url = Some("");
    assert!(b.config_url(None) == "sandbox/fixture");
    b.overrides.config_url = Some("custom");
    assert!(b.config_url(None) == "custom");
    assert!(b.config_url(Some("")).is_empty());
    assert!(b.config_url(Some("chosen")) == "chosen");
}

#[test]
fn stored_choice_precedes_one_timed_request_and_remote_origins_are_inert() {
    let mut b = build();
    b.overrides.config_url = Some("alternate");
    let mut h = Memory::default();
    let mut s = Startup::new(b);
    s.begin(&mut h);
    assert_eq!(h.trace, ["local"]);
    assert!(s.sheet().loading() && s.sheet_mut().is_none());
    let read = h.demo.take().unwrap();
    s.demo_read(&mut h, read, Ok(Some("true")));
    assert!(h.url == "sandbox/fixture" && h.timeout == 8000);
    h.respond(&mut s,json!({"env":"production","apiBaseUrl":"remote","pmsBaseUrl":"remote","mobileConfigUrl":"remote","enableReviewLogin":true}));
    assert!(h.uses("sandbox", "sandbox"));
    assert_eq!(
        h.trace,
        [
            "local", "get", "restore", "clients", "review", "border", "identity"
        ]
    );
    assert!(!s.sheet().loading());
}

#[test]
fn local_api_beats_dev_clients_but_dev_get_beats_config_override() {
    for use_dev_api in [false, true] {
        let mut b = build();
        b.use_dev_api = use_dev_api;
        b.overrides.api_base = Some("custom");
        b.overrides.practice_base = Some("");
        b.overrides.config_url = Some("alternate");
        let mut h = Memory::default();
        let mut s = Startup::new(b);
        h.start(&mut s, None);
        assert!(
            h.url
                == if use_dev_api {
                    "sandbox/fixture"
                } else {
                    "alternate"
                }
        );
        h.respond(
            &mut s,
            json!({"env":"dev","apiBaseUrl":"other","pmsBaseUrl":"other"}),
        );
        assert!(h.uses("custom", ""));
        assert_eq!(h.trace, ["get", "clients", "border", "identity"]);
    }
}

#[test]
fn app_env_and_client_mode_are_independent() {
    let mut b = build();
    b.app_env = "development";
    b.overrides.api_base = Some("");
    b.overrides.practice_base = Some("practice");
    let mut h = Memory::default();
    let mut s = Startup::new(b);
    h.start(&mut s, Some("TRUE"));
    assert!(h.url == "sandbox/fixture");
    h.respond(
        &mut s,
        json!({"env":"dev","useDevApi":true,"apiBaseUrl":"other","pmsBaseUrl":"other"}),
    );
    assert!(h.uses("primary", "practice"));
    assert_eq!(h.trace, ["local", "get", "clients", "border", "identity"]);
}

#[test]
fn skip_still_reads_local_selection_and_production_denies_review() {
    let mut b = build();
    b.skip_remote_fetch = true;
    b.overrides.review_login = Some(&Value::Bool(true));
    let mut s = Startup::new(b);
    let mut h = Memory::default();
    h.start(&mut s, Some("true"));
    assert_eq!(
        h.trace,
        [
            "local", "restore", "clients", "review", "border", "identity"
        ]
    );
    assert!(h.uses("sandbox", "sandbox"));
    assert!(h.review == Some(false));
    let value = s.sheet().config().unwrap();
    assert!(
        value["env"] == "production"
            && value["enablePayments"] == false
            && value["enableReviewLogin"] == true
    );
}

#[test]
fn field_overrides_follow_shallow_local_policy_replacement() {
    let local = json!({"env":"staging","appUpdate":{"enabled":false},"stripePublishableKey":"nested","enableReviewLogin":false,"forceLiquidGlassBorder":true});
    let marker = json!("field");
    let yes = json!("\u{feff}TrUe\n");
    let mut b = build();
    b.overrides.mobile_config = Some(&local);
    b.overrides.publishable_key = Some(&marker);
    b.overrides.glass_border = Some(&Value::Bool(false));
    b.overrides.review_login = Some(&yes);
    let mut h = Memory {
        border: true,
        ..Memory::default()
    };
    let mut s = Startup::new(b);
    h.start(&mut s, None);
    h.respond(&mut s,json!({"env":"production","enablePayments":false,"appUpdate":{"force":true},"stripePublishableKey":"remote"}));
    assert!(h.review == Some(true) && !h.border);
    let value = s.sheet().config().unwrap();
    assert!(value["stripePublishableKey"] == marker && value["enablePayments"] == false);
    assert!(value["appUpdate"] == local["appUpdate"]);
    assert!(s.sheet().presentation(str::to_owned).is_none());
}

#[test]
fn review_and_border_flags_distinguish_omission_null_and_invalid_values() {
    for (data, review, border) in [
        (
            json!({"env":"PrOD","enableReviewLogin":true}),
            Some(false),
            true,
        ),
        (
            json!({"env":"development","forceLiquidGlassBorder":null}),
            None,
            true,
        ),
        (
            json!({"env":"Dev","enableReviewLogin":null,"forceLiquidGlassBorder":1}),
            Some(false),
            false,
        ),
        (
            json!({"env":"staging","enableReviewLogin":true,"forceLiquidGlassBorder":" false "}),
            Some(true),
            false,
        ),
        (
            json!({"env":"dev","enableReviewLogin":"\u{85}true","forceLiquidGlassBorder":" tRuE "}),
            Some(false),
            true,
        ),
        (json!({"enableReviewLogin":true}), Some(false), true),
        (
            json!({"env":" production ","enableReviewLogin":true}),
            Some(false),
            true,
        ),
    ] {
        let mut s = Startup::new(build());
        let mut h = Memory {
            border: true,
            ..Memory::default()
        };
        h.start(&mut s, None);
        h.respond(&mut s, data);
        assert!(h.review == review && h.border == border);
    }
}

#[test]
fn local_lookup_and_request_failures_finish_without_fallback() {
    for lookup in [true, false] {
        let mut s = Startup::new(build());
        let mut h = Memory::default();
        s.begin(&mut h);
        let read = h.demo.take().unwrap();
        if lookup {
            s.demo_read(&mut h, read, Err(Failed));
            assert_eq!(h.trace, ["local"]);
        } else {
            s.demo_read(&mut h, read, Ok(None));
            let get = h.fetch.take().unwrap();
            s.fetched(&mut h, get, Err(Failed));
            assert_eq!(h.trace, ["local", "get"]);
        }
        assert!(!s.sheet().loading() && s.sheet().config().is_none());
    }
}

#[test]
fn malformed_responses_cannot_install_settings() {
    for invalid in [Value::Null, json!("bad"), json!([]), json!(false)] {
        let mut s = Startup::new(build());
        let mut h = Memory::default();
        h.start(&mut s, None);
        h.respond(&mut s, invalid);
        assert_eq!(h.trace, ["local", "get"]);
        assert!(!s.sheet().loading() && s.sheet().config().is_none());
    }
}

#[test]
fn failed_client_setup_stops_before_flags_and_identity() {
    for fail in ["restore", "clients"] {
        let mut s = Startup::new(build());
        let mut h = Memory {
            fail: Some(fail),
            ..Memory::default()
        };
        h.start(&mut s, Some("true"));
        h.respond(&mut s, suggested());
        assert_eq!(h.trace.last(), Some(&fail));
        assert!(!s.sheet().loading() && s.sheet().config().is_none());
    }
}

const LAST: &str = "1970-01-01T00:00:00.000Z";

#[test]
fn optional_result_waits_for_deferral_and_observes_deadline() {
    for (now, visible) in [(3_599_999, false), (3_600_000, true)] {
        let mut b = build();
        b.use_dev_api = true;
        let mut h = Memory::default();
        let mut s = Startup::new(b);
        h.start(&mut s, None);
        h.respond(&mut s, suggested());
        assert_eq!(h.trace, ["get", "clients", "border", "identity", "defer"]);
        assert!(
            h.uses("sandbox", "sandbox") && s.sheet().loading() && s.sheet().config().is_none()
        );
        s.deferral_read(h.preference.take().unwrap(), Ok(Some(LAST)), now);
        assert_eq!(s.sheet().presentation(str::to_owned).is_some(), visible);
        assert!(s.sheet().config().is_some() && !s.sheet().loading());
    }
}

#[test]
fn failed_deferral_preserves_earlier_config_and_completed_settings() {
    let mut s = Startup::new(build());
    let mut h = Memory::default();
    h.start(&mut s, None);
    h.respond(
        &mut s,
        json!({"env":"production","appUpdate":{"force":true}}),
    );
    assert!(h.preference.is_none());
    h.start(&mut s, Some("true"));
    h.respond(&mut s, suggested());
    s.deferral_read(h.preference.take().unwrap(), Err(Failed), 0);
    assert!(!s.sheet().loading() && h.uses("sandbox", "sandbox"));
    assert!(s.sheet().config().unwrap()["env"] == "production");
    assert_eq!(
        s.sheet().presentation(str::to_owned).unwrap().kind,
        Kind::Required
    );
}

#[test]
fn preview_is_local_replaces_remote_and_only_optional_bypasses_delay() {
    let ios = "market://details?fixture-ios";
    let android = "market://details?fixture-android";
    assert!(Preview::new(Kind::Optional, ios, "refused").is_none());
    assert!(Preview::new(Kind::Required, "", android).is_none());
    for kind in [Kind::Optional, Kind::Required] {
        let mut b = build();
        b.preview = Preview::new(kind, ios, android);
        let mut s = Startup::new(b);
        let mut h = Memory::default();
        h.start(&mut s, None);
        h.respond(
            &mut s,
            json!({"env":"dev","appUpdate":{"enabled":false,"force":false,"title":"remote"}}),
        );
        if kind == Kind::Optional {
            s.deferral_read(h.preference.take().unwrap(), Ok(Some(LAST)), 0);
        } else {
            assert!(h.preference.is_none());
        }
        let v = s.sheet().presentation(str::to_owned).unwrap();
        assert_eq!(v.kind, kind);
        assert_eq!(v.initial_index, if kind == Kind::Optional { 0 } else { -1 });
        assert!(v.title != "remote");
        let effects = s
            .sheet_mut()
            .unwrap()
            .event(&v.visit, Event::Press(Action::UpdateNow), None);
        assert!(
            matches!(effects.as_slice(),[Effect::OpenStore(intent)] if intent.target()==android)
        );
    }
}

#[test]
fn remote_preview_fields_do_not_bypass_a_recent_deferral() {
    let mut s = Startup::new(build());
    let mut h = Memory::default();
    let mut response = suggested();
    response["mockAppUpdateFlow"] = json!("optional");
    h.start(&mut s, None);
    h.respond(&mut s, response);
    s.deferral_read(h.preference.take().unwrap(), Ok(Some(LAST)), 0);
    assert!(s.sheet().presentation(str::to_owned).is_none());
}

#[test]
fn superseded_local_read_cannot_issue_another_get() {
    let mut h = Memory::default();
    let mut s = Startup::new(build());
    s.begin(&mut h);
    let old = h.demo.take().unwrap();
    h.start(&mut s, None);
    s.demo_read(&mut h, old, Ok(Some("true")));
    assert_eq!(h.trace, ["local", "local", "get"]);
    h.respond(&mut s, json!({"env":"production"}));
    assert!(h.uses("primary", "primary"));
}

#[test]
fn late_response_cannot_reconfigure_clients_or_replace_the_newer_prompt() {
    let mut h = Memory::default();
    let mut s = Startup::new(build());
    h.start(&mut s, Some("true"));
    let old = h.fetch.take().unwrap();
    h.start(&mut s, None);
    s.fetched(&mut h, old, Ok(suggested()));
    assert!(h.clients.is_none() && s.sheet().loading());
    h.respond(
        &mut s,
        json!({"env":"production","appUpdate":{"force":true}}),
    );
    assert!(h.uses("primary", "primary"));
    assert_eq!(
        s.sheet().presentation(str::to_owned).unwrap().kind,
        Kind::Required
    );
}

#[test]
fn unmount_invalidates_all_three_asynchronous_steps() {
    for phase in 0..3 {
        let mut s = Startup::new(build());
        let mut h = Memory::default();
        s.begin(&mut h);
        if phase > 0 {
            let read = h.demo.take().unwrap();
            s.demo_read(&mut h, read, Ok(None));
        }
        if phase == 2 {
            h.respond(&mut s, suggested());
        }
        let before = h.trace.clone();
        s.unmount();
        if let Some(read) = h.demo.take() {
            s.demo_read(&mut h, read, Ok(None));
        }
        if h.fetch.is_some() {
            h.respond(&mut s, suggested());
        }
        if let Some(pref) = h.preference.take() {
            s.deferral_read(pref, Ok(None), 0);
        }
        s.begin(&mut h);
        assert_eq!(h.trace, before);
        assert!(
            !s.sheet().loading()
                && s.sheet().config().is_none()
                && s.sheet().presentation(str::to_owned).is_none()
        );
    }
}

#[test]
fn malformed_destination_cannot_turn_into_an_automatic_store_link() {
    for invalid in [json!(5), json!(true), json!([]), json!({})] {
        let mut s = Startup::new(build());
        let mut h = Memory::default();
        h.start(&mut s, None);
        h.respond(
            &mut s,
            json!({"env":"production","appUpdate":{"force":true,"android":{"storeUrl":invalid}}}),
        );
        let v = s.sheet().presentation(str::to_owned).unwrap();
        assert_eq!(v.kind, Kind::Required);
        let effects = s
            .sheet_mut()
            .unwrap()
            .event(&v.visit, Event::Press(Action::UpdateNow), None);
        assert!(matches!(
            effects.as_slice(),
            [Effect::Alert(yc_mobile::update_sheet::Alert::OpenFailed)]
        ));
    }
}

#[test]
fn refused_destination_preserves_the_original_settings() {
    for ios in [false, true] {
        let config = json!({
            "env":"production",
            "appUpdate":{"force":true,"storeUrl":42,"appStoreId":"123"}
        });
        let mut host = Memory {
            ios,
            ..Memory::default()
        };
        let mut startup = Startup::new(build());
        host.start(&mut startup, None);
        host.respond(&mut startup, config.clone());
        assert_eq!(startup.sheet().config(), Some(&config));
        let sheet = startup.sheet().presentation(str::to_owned).unwrap();
        assert_eq!(sheet.kind, Kind::Required);
        assert!(matches!(
            startup
                .sheet_mut()
                .unwrap()
                .event(&sheet.visit, Event::Press(Action::UpdateNow), None)
                .as_slice(),
            [Effect::Alert(yc_mobile::update_sheet::Alert::OpenFailed)]
        ));
    }
}

#[test]
fn invalid_version_fails_only_when_used() {
    for (local, loaded) in [
        (json!("2"), true),
        (json!("\u{feff} "), false),
        (json!(1), false),
    ] {
        let mut s = Startup::new(build());
        let mut h = Memory::default();
        h.start(&mut s, None);
        h.respond(&mut s,json!({"env":"production","appUpdate":{"latestVersion":3,"android":{"latestVersion":local}}}));
        assert_eq!(s.sheet().config().is_some(), loaded);
        assert!(!s.sheet().loading());
        assert_eq!(h.trace.last(), Some(&"identity"));
    }
}

#[test]
fn invalid_apple_identifier_is_checked_only_for_the_fallback() {
    for (direct, loaded) in [
        (Value::Null, false),
        (json!("refused"), true),
        (json!(""), false),
    ] {
        let mut s = Startup::new(build());
        let mut h = Memory {
            ios: true,
            ..Memory::default()
        };
        h.start(&mut s, None);
        h.respond(
            &mut s,
            json!({"env":"dev","appUpdate":{"force":true,"storeUrl":direct,"appStoreId":false}}),
        );
        assert_eq!(s.sheet().config().is_some(), loaded);
        assert!(!s.sheet().loading());
    }
}
