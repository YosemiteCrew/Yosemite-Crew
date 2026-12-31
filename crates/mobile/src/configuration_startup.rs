use crate::{
    update_policy::{
        AppIdentity, Kind, Platform, Prompt, enabled, evaluate_app_update_prompt, has_destination,
        is_trusted_store_url,
    },
    update_sheet::{Failed, Load, PreferenceRead, UpdateSheet},
};
use serde_json::{Value, json};
use std::sync::Arc;

pub fn is_production_mobile_env(env: Option<&str>) -> bool {
    env.is_some_and(|s| s.eq_ignore_ascii_case("prod") || s.eq_ignore_ascii_case("production"))
}

pub fn is_development_mobile_env(env: Option<&str>) -> bool {
    env.is_some_and(|s| s.eq_ignore_ascii_case("dev") || s.eq_ignore_ascii_case("development"))
}

fn text(value: &Value) -> Result<&str, Failed> {
    match value {
        Value::Null => Ok(""),
        Value::String(s) => Ok(s.trim_matches(yc_shared::ecma_whitespace)),
        _ => Err(Failed),
    }
}

fn evaluate(config: &Value, identity: AppIdentity<'_>) -> Result<Option<Prompt>, Failed> {
    let base = &config["appUpdate"];
    let local = match identity.platform {
        Platform::Ios => &base["ios"],
        Platform::Android => &base["android"],
        Platform::Other => &Value::Null,
    };
    for key in ["minimumSupportedVersion", "latestVersion"] {
        if text(&local[key])?.is_empty() {
            text(&base[key])?;
        }
    }

    let prompt = evaluate_app_update_prompt(config, &identity);
    if prompt.is_some() && identity.platform == Platform::Ios {
        let direct = [&local["storeUrl"], &base["iosStoreUrl"], &base["storeUrl"]]
            .into_iter()
            .find(|url| !url.is_null());
        if !direct.is_some_and(has_destination) {
            let id = local
                .get("appStoreId")
                .filter(|v| !v.is_null())
                .unwrap_or(&base["appStoreId"]);
            text(id)?;
        }
    }
    Ok(prompt)
}

/// A preview is selected locally and replaces the whole update policy.
pub struct Preview<'a> {
    kind: Kind,
    ios: &'a str,
    android: &'a str,
}

impl<'a> Preview<'a> {
    pub fn new(kind: Kind, ios: &'a str, android: &'a str) -> Option<Self> {
        (is_trusted_store_url(ios) && is_trusted_store_url(android)).then_some(Self {
            kind,
            ios,
            android,
        })
    }

    fn policy(&self) -> Value {
        let mut policy = match self.kind {
            Kind::Required => json!({
                "force": true, "minimumSupportedVersion": "99.0.0",
                "minimumSupportedBuildNumber": 99999, "title": "Update required",
                "message": "Please update the app to continue."
            }),
            Kind::Optional => json!({
                "enabled": true, "latestVersion": "99.0.0", "latestBuildNumber": 99999,
                "remindAfterHours": 1, "title": "Update available",
                "message": "A newer version is ready to install."
            }),
        };
        let mut ios = policy.clone();
        let mut android = policy.clone();
        ios["storeUrl"] = json!(self.ios);
        android["storeUrl"] = json!(self.android);
        policy["ios"] = ios;
        policy["android"] = android;
        policy
    }
}

#[derive(Default)]
pub struct Overrides<'a> {
    pub config_url: Option<&'a str>,
    pub api_base: Option<&'a str>,
    pub practice_base: Option<&'a str>,
    pub mobile_config: Option<&'a Value>,
    pub publishable_key: Option<&'a Value>,
    pub glass_border: Option<&'a Value>,
    pub review_login: Option<&'a Value>,
}

/// Only trusted local inputs select the configuration and client origins.
pub struct Build<'a> {
    pub app_env: &'a str,
    pub production: &'a str,
    pub development: &'a str,
    pub path: &'a str,
    pub use_dev_api: bool,
    pub skip_remote_fetch: bool,
    pub overrides: Overrides<'a>,
    pub preview: Option<Preview<'a>>,
}

impl Build<'_> {
    pub fn config_url(&self, explicit: Option<&str>) -> String {
        if let Some(url) = explicit.or(self.overrides.config_url.filter(|s| !s.is_empty())) {
            return url.to_owned();
        }
        let base = if self.app_env == "production" {
            self.production
        } else {
            self.development
        };
        format!("{base}{}", self.path)
    }

    fn api_override(&self) -> Option<&str> {
        self.overrides.api_base.filter(|s| !s.is_empty())
    }

    fn merge(&self, mut config: Value) -> Result<Value, Failed> {
        let fields = config.as_object_mut().ok_or(Failed)?;
        let local = &self.overrides;
        if let Some(extra) = local.mobile_config.and_then(Value::as_object) {
            fields.extend(extra.clone());
        }
        for (key, value) in [
            ("stripePublishableKey", local.publishable_key),
            ("forceLiquidGlassBorder", local.glass_border),
            ("enableReviewLogin", local.review_login),
        ] {
            if let Some(value) = value {
                fields.insert(key.into(), value.clone());
            }
        }
        if let Some(preview) = &self.preview {
            fields.insert("appUpdate".into(), preview.policy());
        }
        Ok(config)
    }
}

/// Return each asynchronous result to the same startup instance with its ticket.
pub trait Host {
    fn read_demo_mode(&mut self, read: DemoRead);
    fn get(&mut self, url: &str, timeout_ms: u32, request: Fetch);
    fn restore_demo(&mut self, development: &str) -> Result<(), Failed>;
    fn configure_clients(&mut self, api: &str, practice: &str) -> Result<(), Failed>;
    fn review_login(&mut self, enabled: bool);
    fn glass_border(&self) -> bool;
    fn set_glass_border(&mut self, enabled: bool);
    fn identity(&mut self) -> AppIdentity<'_>;
    fn read_deferral(&mut self, read: PreferenceRead<Value>);
}

pub struct DemoRead {
    load: Load,
    visit: Arc<()>,
}

pub struct Fetch {
    read: DemoRead,
    stored_dev: bool,
}

pub struct Startup<'a> {
    build: Build<'a>,
    sheet: UpdateSheet<Value>,
    current: Option<Arc<()>>,
}

impl<'a> Startup<'a> {
    pub fn new(build: Build<'a>) -> Self {
        Self {
            build,
            sheet: UpdateSheet::default(),
            current: None,
        }
    }

    pub fn sheet(&self) -> &UpdateSheet<Value> {
        &self.sheet
    }

    pub fn sheet_mut(&mut self) -> Option<&mut UpdateSheet<Value>> {
        self.current.is_none().then_some(&mut self.sheet)
    }

    pub fn unmount(&mut self) {
        self.current = None;
        self.sheet.unmount();
    }

    pub fn begin(&mut self, host: &mut impl Host) {
        let Some(load) = self.sheet.begin() else {
            return;
        };
        let visit = Arc::new(());
        self.current = Some(visit.clone());
        let read = DemoRead { load, visit };
        if self.build.api_override().is_none() && !self.build.use_dev_api {
            host.read_demo_mode(read);
        } else {
            self.demo_read(host, read, Ok(None));
        }
    }

    fn current(&self, read: &DemoRead) -> bool {
        self.current
            .as_ref()
            .is_some_and(|v| Arc::ptr_eq(v, &read.visit))
    }

    pub fn demo_read(
        &mut self,
        host: &mut impl Host,
        read: DemoRead,
        stored: Result<Option<&str>, Failed>,
    ) {
        if !self.current(&read) {
            return;
        }
        let Ok(value) = stored else {
            self.current = None;
            self.sheet.evaluated(read.load, Err(Failed), false);
            return;
        };
        let stored_dev = value == Some("true");
        let request = Fetch { read, stored_dev };
        if self.build.skip_remote_fetch {
            self.fetched(
                host,
                request,
                Ok(json!({"env":"production","enablePayments":false})),
            );
        } else {
            let dev = (stored_dev || self.build.use_dev_api)
                .then(|| format!("{}{}", self.build.development, self.build.path));
            host.get(&self.build.config_url(dev.as_deref()), 8000, request);
        }
    }

    pub fn fetched(
        &mut self,
        host: &mut impl Host,
        request: Fetch,
        response: Result<Value, Failed>,
    ) {
        if !self.current(&request.read) {
            return;
        }
        self.current = None;
        let result = response.and_then(|data| self.apply(host, request.stored_dev, data));
        let optional = self
            .build
            .preview
            .as_ref()
            .is_some_and(|p| p.kind == Kind::Optional);
        if let Some(read) = self.sheet.evaluated(request.read.load, result, optional) {
            host.read_deferral(read);
        }
    }

    pub fn deferral_read(
        &mut self,
        read: PreferenceRead<Value>,
        last: Result<Option<&str>, Failed>,
        now_ms: i64,
    ) {
        self.sheet.preference_read(read, last, now_ms);
    }

    fn apply(
        &self,
        host: &mut impl Host,
        stored_dev: bool,
        response: Value,
    ) -> Result<(Value, Option<Prompt>), Failed> {
        let b = &self.build;
        let config = b.merge(response)?;
        let api = if let Some(local) = b.api_override() {
            local
        } else if b.use_dev_api {
            b.development
        } else if stored_dev {
            host.restore_demo(b.development)?;
            b.development
        } else {
            b.production
        };
        host.configure_clients(api, b.overrides.practice_base.unwrap_or(api))?;

        let env = config["env"].as_str();
        let nonproduction = is_development_mobile_env(env)
            || env.is_some_and(|s| s.eq_ignore_ascii_case("staging"));
        if is_production_mobile_env(env) || !nonproduction {
            host.review_login(false);
        } else if let Some(value) = config.get("enableReviewLogin") {
            host.review_login(enabled(value));
        }
        let border = &config["forceLiquidGlassBorder"];
        host.set_glass_border(if border.is_null() {
            host.glass_border()
        } else {
            enabled(border)
        });
        let prompt = evaluate(&config, host.identity())?;
        Ok((config, prompt))
    }
}
