use serde_json::{Value, json};
use yc_web::billing::{
    Action::{Checkout, Portal},
    Billing,
};
const SITE: &str = "https://portal.invalid";
fn page(b: &Billing) -> String {
    b.render(str::to_owned, |n| n.to_string())
}
fn loaded(plan: &str) -> Billing {
    let mut b = Billing::default();
    b.settle(
        Some(&json!({"plan":plan,"status":"active"}).to_string()),
        None,
    );
    b
}

#[test]
fn separate_results() {
    let mut b = Billing::default();
    let start = page(&b);
    assert!(start.contains("Loading subscription…"));
    assert_eq!(start.matches("Up to 25 active API keys").count(), 3);
    assert!(start.contains("DevBilling-planCard--recommended"));
    b.settle(
        None,
        Some(r#"{"billingPeriod":"<img>","limit":null,"callCount":1190}"#),
    );
    let html = page(&b);
    assert!(html.contains("Could not load your subscription. Please try again."));
    assert!(
        html.contains("&lt;img&gt;")
            && html.contains("1190")
            && !html.contains("Loading subscription")
    );
    b.settle(Some(r#"{"plan":"free","status":"active"}"#), Some("bad"));
    let html = page(&b);
    assert!(
        html.contains("You are on the Free plan.")
            && !html.contains("billing-usage")
            && !html.contains("DevBilling-error")
    );
    assert!(!html.contains("Manage billing"));
    assert!(b.begin(Portal, SITE).is_none());
}

#[test]
fn periods_and_status() {
    let mut b = Billing::default();
    b.settle(Some(r#"{"plan":"pro","status":"past_due","cancelAtPeriodEnd":true,"currentPeriodStart":"first","currentPeriodEnd":"last"}"#),None);
    let html = b.render(
        |s| {
            if s == "first" {
                "2026-02-28".into()
            } else {
                "—".into()
            }
        },
        |n| n.to_string(),
    );
    assert!(html.contains("DevBilling-planBadge--past_due\">Past due"));
    assert!(html.contains("Metered billing — 2026-02-28 – — · Cancels at period end"));
    assert!(html.contains("Manage billing") && !html.contains("Upgrade to Pro"));
    for plan in ["pro", "enterprise"] {
        let html = page(&loaded(plan));
        assert!(html.contains(&format!("DevBilling-planBadge--{plan}")));
        assert!(html.contains("Metered billing — </span>"));
        assert!(html.contains("Downgrade"));
    }
    assert!(loaded("pro").begin(Checkout, SITE).is_none());
    assert!(!loaded("enterprise").can_contact());
    assert!(loaded("free").can_contact());
}

#[test]
fn included_calls() {
    for n in [999, 1000, 1020] {
        let mut b = Billing::default();
        b.settle(
            None,
            Some(&json!({"billingPeriod":"2026-01","limit":1000,"callCount":n}).to_string()),
        );
        let html = page(&b);
        assert!(html.contains(&format!(r#"value="{}" max="1000""#, n.min(1000))));
        assert_eq!(html.contains("return 429"), n >= 1000);
        assert_eq!(html.contains("usageTrack--exhausted"), n >= 1000);
        assert!(html.contains(" / 1000") && html.contains("Included API calls used this period"));
    }
}

#[test]
fn metering() {
    for (status, pending, limit, code) in [
        ("current", 1, Some(0), Value::Null),
        ("pending", 2, Some(-2), Value::Null),
        ("delivery_error", 10, None, json!("<script>")),
        ("configuration_error", 0, None, Value::Null),
        ("reconciliation_error", 0, None, json!("")),
    ] {
        let mut b = Billing::default();
        b.settle(None,Some(&json!({"billingPeriod":"2026-01","limit":limit,"callCount":12,"metering":{"pending":pending,"failureCode":code,"status":status}}).to_string()));
        let html = page(&b);
        assert!(!html.contains("<progress") && html.contains("Metered — billed"));
        assert_eq!(html.contains("role=\"alert\""), status.ends_with("_error"));
        assert_eq!(html.contains("calls remain safely queued"), pending == 10);
        if status == "delivery_error" {
            assert!(html.contains("<code>&lt;script&gt;</code>"))
        }
        if status == "configuration_error" {
            assert!(html.contains("<code>configuration_error</code>"))
        }
        if status == "reconciliation_error" {
            assert!(html.contains("<code></code>"))
        }
    }
}

#[test]
fn independent_handoffs() {
    let mut b = loaded("enterprise");
    assert_eq!(Checkout.operation(), "createCheckoutSession");
    assert_eq!(Portal.operation(), "createPortalSession");
    assert_eq!(
        b.begin(Checkout, SITE),
        Some(
            json!({"successUrl":"https://portal.invalid/developers/billing?upgraded=1","cancelUrl":"https://portal.invalid/developers/billing"})
        )
    );
    assert!(b.begin(Checkout, SITE).is_none());
    assert_eq!(
        b.begin(Portal, SITE),
        Some(json!({"returnUrl":"https://portal.invalid/developers/billing"}))
    );
    assert!(b.begin(Portal, SITE).is_none());
    assert!(page(&b).contains("Redirecting…") && page(&b).contains("Opening…"));
    b.failed(Checkout);
    assert!(
        page(&b).contains("Could not start the upgrade flow.") && page(&b).contains("Opening…")
    );
    assert!(b.begin(Checkout, SITE).is_some() && !page(&b).contains("DevBilling-error"));
    b.failed(Portal);
    assert!(
        page(&b).contains("Could not open the billing portal.")
            && page(&b).contains("Redirecting…")
    );
    assert!(b.begin(Portal, SITE).is_some());
}

#[test]
fn trusted_destinations() {
    for origin in [
        "bad",
        "http://portal.invalid",
        "https://a.invalid/a",
        "https://a@b.invalid",
        "file:///",
    ] {
        assert!(loaded("free").begin(Checkout, origin).is_none());
    }
    for origin in ["http://localhost:3000", "http://127.0.0.1", "http://[::1]"] {
        assert!(loaded("free").begin(Checkout, origin).is_some())
    }
    for (action, other, url) in [
        (
            Portal,
            Checkout,
            "https://billing.stripe.com/p/session/test_1",
        ),
        (
            Checkout,
            Portal,
            "https://checkout.stripe.com/c/pay/test-2#part",
        ),
    ] {
        assert_eq!(action.destination(url).as_deref(), Some(url));
        assert!(other.destination(url).is_none());
    }
    for url in [
        "https://checkout.stripe.com/c/pay/",
        "https://checkout.stripe.com/c/pay/..",
        "https://checkout.stripe.com/c/pay/X#\n",
        "https://checkout.stripe.com.attacker.invalid/c/pay/x",
        "javascript:void(0)",
    ] {
        assert!(Checkout.destination(url).is_none())
    }
}
