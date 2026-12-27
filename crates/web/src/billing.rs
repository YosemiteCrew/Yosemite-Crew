//! Developer subscription summary, usage and plan actions.
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

#[cfg(target_arch = "wasm32")]
mod browser;

pub const PATH: &str = "/developers/billing";
pub const CONTACT: &str = "mailto:enterprise@yosemitecrew.com";

#[derive(Deserialize, Copy, Clone, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Tier {
    Free,
    Pro,
    Enterprise,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Subscription {
    plan: Tier,
    status: String,
    current_period_start: Option<String>,
    current_period_end: Option<String>,
    #[serde(default)]
    cancel_at_period_end: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Usage {
    billing_period: String,
    call_count: u64,
    limit: Option<i64>,
    metering: Option<Metering>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metering {
    status: String,
    pending: u64,
    failure_code: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Checkout,
    Portal,
}

impl Action {
    pub fn operation(self) -> &'static str {
        match self {
            Self::Checkout => "createCheckoutSession",
            Self::Portal => "createPortalSession",
        }
    }

    /// Accept only the hosted session for the requested action.
    pub fn destination(self, raw: &str) -> Option<String> {
        let prefix = match self {
            Self::Checkout => "https://checkout.stripe.com/c/pay/",
            Self::Portal => "https://billing.stripe.com/p/session/",
        };
        let tail = raw.strip_prefix(prefix)?;
        let id = tail.split(['?', '#']).next()?;
        if id.is_empty()
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            || raw.contains(['\\', '\r', '\n', '\t'])
        {
            return None;
        }
        Url::parse(raw).ok().map(Into::into)
    }
}

#[derive(Default)]
pub struct Billing {
    settled: bool,
    subscription: Option<Subscription>,
    usage: Option<Usage>,
    error: Option<&'static str>,
    checkout: bool,
    portal: bool,
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

impl Billing {
    /// Supply both settled results, with absent values for failed reads.
    pub fn settle(&mut self, subscription: Option<&str>, usage: Option<&str>) {
        self.subscription = subscription.and_then(|s| serde_json::from_str(s).ok());
        self.usage = usage.and_then(|s| serde_json::from_str(s).ok());
        self.error = self
            .subscription
            .is_none()
            .then_some("Could not load your subscription. Please try again.");
        self.settled = true;
    }
    fn tier(&self) -> Tier {
        self.subscription.as_ref().map_or(Tier::Free, |s| s.plan)
    }
    pub fn can_contact(&self) -> bool {
        self.tier() != Tier::Enterprise
    }
    pub fn begin(&mut self, action: Action, origin: &str) -> Option<Value> {
        let url = Url::parse(origin).ok()?;
        if url.origin().ascii_serialization() != origin
            || !(url.scheme() == "https"
                || (url.scheme() == "http"
                    && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))))
        {
            return None;
        }
        let path = format!("{origin}{PATH}");
        let payload = match action {
            Action::Checkout if !self.checkout && self.tier() != Tier::Pro => {
                self.checkout = true;
                json!({"successUrl":format!("{path}?upgraded=1"),"cancelUrl":path})
            }
            Action::Portal if !self.portal && self.tier() != Tier::Free => {
                self.portal = true;
                json!({"returnUrl":path})
            }
            _ => return None,
        };
        self.error = None;
        Some(payload)
    }
    pub fn failed(&mut self, action: Action) {
        self.error = Some(match action {
            Action::Checkout => {
                self.checkout = false;
                "Could not start the upgrade flow. Please try again."
            }
            Action::Portal => {
                self.portal = false;
                "Could not open the billing portal. Please try again."
            }
        })
    }

    pub fn render(&self, date: impl Fn(&str) -> String, count: impl Fn(u64) -> String) -> String {
        let mut summary = String::new();
        if !self.settled {
            summary
                .push_str(r#"<p class="text-body-3 text-text-secondary">Loading subscription…</p>"#)
        }
        if let Some(s) = &self.subscription {
            summary = s.row(self.portal, date)
        }
        if let Some(u) = &self.usage {
            summary.push_str(&u.meter(count))
        }
        if let Some(error) = self.error {
            summary.push_str(&format!(r#"<p class="DevBilling-error">{error}</p>"#))
        }
        let current = self.tier();
        let mut plans = String::new();
        for (tier, key, copy) in [
            (Tier::Free, "free", include_str!("billing/free.html")),
            (Tier::Pro, "pro", include_str!("billing/pro.html")),
            (
                Tier::Enterprise,
                "enterprise",
                include_str!("billing/enterprise.html"),
            ),
        ] {
            let selected = tier == current;
            let copy = copy.trim_end();
            let modifier = if selected {
                " DevBilling-planCard--current"
            } else if tier == Tier::Pro {
                " DevBilling-planCard--recommended"
            } else {
                ""
            };
            let label = if selected {
                "Current plan"
            } else {
                match tier {
                    Tier::Free => "Downgrade",
                    Tier::Pro if self.checkout => "Redirecting…",
                    Tier::Pro => "Upgrade to Pro",
                    Tier::Enterprise => "Contact us",
                }
            };
            let control = button(
                key,
                label,
                selected || tier == Tier::Free || (tier == Tier::Pro && self.checkout),
            );
            plans.push_str(&format!(r#"<div class="DevBilling-planCard{modifier}" data-testid="plan-card-{key}">{copy}{control}</div>"#))
        }
        format!(
            r#"<div class="OperationsWrapper"><div class="TitleContainer"><h1 class="text-heading-1 text-text-primary">Billing</h1></div><p class="text-body-3 text-text-secondary DevBilling-intro">API usage is billed at the end of each calendar month based on the number of requests made with your live API keys. Test-environment calls are always free.</p>{summary}<div class="DevBilling-plans">{plans}</div></div>"#
        )
    }
}
fn button(key: &str, label: &str, disabled: bool) -> String {
    let classes = if key == "pro" {
        "yc-primary-button gap-[7px] flex items-center justify-center rounded-full! transition-[background-color] duration-200 ease-out text-center"
    } else {
        "text-[13.5px] gap-[7px] flex items-center justify-center rounded-full! transition-all duration-200 ease-out font-semibold text-center font-satoshi border border-[var(--divider)]! text-[var(--ink-body)]! hover:text-[var(--blue-text)]! hover:border-[var(--blue)]!"
    };
    let style = match key {
        "portal" => "max-width:160px;margin-left:auto",
        "pro" => "background-color:var(--cta);max-width:100%",
        _ => "max-width:100%",
    };
    let (attr, extra) = if disabled {
        (" disabled", " pointer-events-none opacity-60")
    } else {
        ("", "")
    };
    format!(
        r#"<button type="button"{attr} aria-disabled="{disabled}" class="min-h-10 px-[18px] {classes}{extra}" style="{style}" data-billing="{key}"><span>{label}</span></button>"#
    )
}

impl Subscription {
    fn row(&self, opening: bool, date: impl Fn(&str) -> String) -> String {
        let (key, label) = if self.status == "past_due" {
            ("past_due", "Past due")
        } else {
            match self.plan {
                Tier::Free => ("free", "Free"),
                Tier::Pro => ("pro", "Pro"),
                Tier::Enterprise => ("enterprise", "Enterprise"),
            }
        };
        let mut meta = "You are on the Free plan.".to_string();
        let mut manage = String::new();
        if self.plan != Tier::Free {
            meta = "Metered billing — ".into();
            if let (Some(a), Some(b)) = (&self.current_period_start, &self.current_period_end)
                && !a.is_empty()
                && !b.is_empty()
            {
                meta.push_str(&format!("{} – {}", escape(&date(a)), escape(&date(b))));
            }
            manage = button(
                "portal",
                if opening {
                    "Opening…"
                } else {
                    "Manage billing"
                },
                false,
            );
        }
        if self.cancel_at_period_end {
            meta.push_str(" · Cancels at period end")
        }
        format!(
            r#"<div class="DevBilling-currentPlan"><span class="DevBilling-planBadge DevBilling-planBadge--{key}">{label}</span><span class="text-body-3 text-text-secondary DevBilling-planMeta" data-testid="billing-plan-meta">{meta}</span>{manage}</div>"#
        )
    }
}
impl Usage {
    fn meter(&self, count: impl Fn(u64) -> String) -> String {
        let period = escape(&self.billing_period);
        let number = |n| escape(&count(n));
        let mut calls = number(self.call_count);
        let mut details;
        if let Some(limit) = self.limit.filter(|n| *n > 0) {
            let limit = limit as u64;
            calls.push_str(&format!(
                r#"<span class="DevBilling-usageLimit"> / {}</span>"#,
                number(limit)
            ));
            let exhausted = self.call_count >= limit;
            let class = if exhausted {
                " DevBilling-usageTrack--exhausted"
            } else {
                ""
            };
            details = format!(
                r#"<progress class="DevBilling-usageTrack{class}" value="{}" max="{limit}" aria-label="Included API calls used this period"></progress>"#,
                self.call_count.min(limit)
            );
            if exhausted {
                details.push_str(r#"<p class="DevBilling-usageWarning" role="alert">You have used your monthly allowance. Further API calls return 429 until the period resets — upgrade to Pro to keep going.</p>"#)
            }
        } else {
            details=r#"<p class="DevBilling-usageNote">Metered — billed at the end of the period. Test-environment calls are not counted.</p>"#.to_owned()
        }
        if let Some(m) = &self.metering
            && !matches!(m.status.as_str(), "current" | "pending")
        {
            let queued = if m.pending > 0 {
                format!("{} calls remain safely queued. ", number(m.pending))
            } else {
                String::new()
            };
            let code = escape(m.failure_code.as_ref().unwrap_or(&m.status));
            details.push_str(&format!(r#"<p class="DevBilling-usageWarning" role="alert">Billing usage reporting needs attention. {queued}Contact support and mention <code>{code}</code>.</p>"#));
        }
        format!(
            r#"<div class="DevBilling-usage" data-testid="billing-usage"><div class="DevBilling-usageHead"><span class="DevBilling-usageLabel">API calls this period</span><span class="DevBilling-usagePeriod">{period}</span></div><p class="DevBilling-usageCount">{calls}</p>{details}</div>"#
        )
    }
}
