use serde_json::{from_value, json, to_value};
use yc_backend::{pricing::*, tax::*};

fn now() -> String {
    "2026-01-01T00:00:00.000Z".into()
}

fn input(currency: &str, amount: f64, discount: f64) -> TaxInput {
    let pricing = calculate_invoice_pricing(&InvoicePricingInput {
        lines: vec![
            InvoicePricingLineInput {
                quantity: 1.0,
                unit_amount: amount,
                ..Default::default()
            };
            2
        ],
        invoice_discount: Some(InvoiceDiscountInput {
            discount_type: DiscountType::FixedAmount,
            value: discount,
        }),
        currency: Some(currency.into()),
        ..Default::default()
    })
    .unwrap();
    from_value(json!({
        "pricing":pricing,"currency":currency,"taxRatePercent":0,
        "invoiceDiscount":{"type":"FIXED_AMOUNT","value":discount},
        "lineItems":[{"description":"Sample","quantity":1,"unitPrice":amount}],
        "customerAddress":{"country":"US","state":"CA","city":"Example"}
    }))
    .unwrap()
}

#[test]
fn charge_scale() {
    for c in [
        "bif", "clp", "djf", "gnf", " JpY ", "kmf", "krw", "mga", "pyg", "rwf", "vnd", "vuv",
        "xaf", "xof", "xpf",
    ] {
        assert_eq!(to_stripe_minor_units(1.5, c), Ok(2.0));
        assert_eq!(from_stripe_minor_units(123.0, c), 123.0);
    }
    for c in ["usd", "ugx", "isk", "HUF", "TWD", "unknown", ""] {
        assert_eq!(to_stripe_minor_units(1.005, c), Ok(101.0));
        assert_eq!(to_stripe_minor_units(-1.005, c), Ok(-101.0));
        assert_eq!(from_stripe_minor_units(123.0, c), 1.23);
    }
}

#[test]
fn currency_errors() {
    for c in ["bhd", "jod", "kwd", "lyd", "omr", "tnd"] {
        assert!(!is_stripe_charge_currency_supported(c));
        assert_eq!(
            to_stripe_minor_units(1.234, c),
            Err(TaxError::UnsupportedStripeCurrency { currency: c.into() })
        );
    }
    let err = to_stripe_minor_units(1.234, " \u{feff}KwD ").unwrap_err();
    assert_eq!(err.name(), "UnsupportedStripeCurrencyError");
    assert_eq!(err.to_string(), "Stripe charges are not supported in KWD");
    assert_eq!(from_stripe_minor_units(123.0, "kwd"), 1.23);
    let err = to_stripe_minor_units(f64::INFINITY, "usd").unwrap_err();
    assert_eq!(err.name(), "RangeError");
    assert_eq!(
        err.to_string(),
        "Cannot quantize a non-finite amount: Infinity"
    );
    assert!(matches!(
        to_stripe_minor_units(1e20, "usd"),
        Err(TaxError::Pricing(PricingError::OutOfRange { .. }))
    ));
}

#[test]
fn allocation() {
    let split = allocate_invoice_discount_across_lines;
    assert!(matches!(
        split(&[1.0], 0.0, "kwd"),
        Err(TaxError::UnsupportedStripeCurrency { .. })
    ));
    assert!(split(&[], 0.0, "kwd").is_err());
    assert!(split(&[1.0], f64::INFINITY, "usd").is_err());
    assert_eq!(
        split(&[-1.0, 1.0, 1.0], 0.03, "usd").unwrap(),
        [0.0, 0.02, 0.01]
    );
    assert_eq!(split(&[1.005, 0.004], 9.0, "usd").unwrap(), [1.01, 0.0]);
    assert_eq!(split(&[0.0], 1.0, "usd").unwrap(), [0.0]);
    assert_eq!(split(&[1.0], 0.0, "usd").unwrap(), [0.0]);
    assert_eq!(split(&[1.5, 1.0], 1.0, "isk").unwrap(), [0.67, 0.33]);
}

#[test]
fn fallback() {
    for name in [None, Some(" Stripe "), Some("other")] {
        assert_eq!(resolve_configured_tax_provider(name), "STRIPE");
    }
    let mut i = input("kwd", 12.345, 0.0);
    i.pricing = calculate_invoice_pricing(&InvoicePricingInput {
        currency: Some("kwd".into()),
        tax_rate_percent: Some(10.0),
        lines: vec![InvoicePricingLineInput {
            quantity: 1.0,
            unit_amount: 12.345,
            ..Default::default()
        }],
        ..Default::default()
    })
    .unwrap();
    i.tax_rate_percent = 10.0;
    i.invoice_discount = None;
    let s = invoice_tax_snapshot(&i, Mode::Finalize, None, now).unwrap();
    assert_eq!((s.taxable_subtotal, s.tax_amount), (12.345, 1.235));
    assert_eq!(s.tax_behavior, TaxBehavior::Exclusive);
    assert_eq!(s.tax_breakdown["mode"], "finalize");
    assert_eq!(s.tax_breakdown["lines"], json!(i.pricing.lines));
    assert_eq!(s.raw_provider_payload["calculationMode"], "fallback");
    assert_eq!(s.jurisdiction_country, None);
    assert_eq!(s.provider_reference_id, None);
    i.customer_address = None;
    i.currency = "usd".into();
    i.tax_behavior = Some(TaxBehavior::Inclusive);
    i.pricing.taxable_subtotal = 90.0;
    i.pricing.tax_total = 16.2;
    let s = invoice_tax_snapshot(&i, Mode::Preview, None, now).unwrap();
    assert_eq!(s.tax_amount, 16.2);
    assert_eq!(s.raw_provider_payload["taxBehavior"], "INCLUSIVE");
    assert_eq!(s.raw_provider_payload["mode"], "preview");
}

#[test]
fn automatic() {
    let mut i = input("usd", 1.0, 0.03);
    i.tax_behavior = Some(TaxBehavior::Inclusive);
    i.liability_account_id = Some("sample".into());
    let mut send = |req: PreviewRequest<'_>| {
        let r = to_value(req).unwrap();
        assert_eq!(r["issuer"], json!({"type":"account","account":"sample"}));
        assert_eq!(
            r["automatic_tax"],
            json!({"enabled":true,"liability":r["issuer"]})
        );
        assert_eq!(r["customer_details"]["address"]["city"], "Example");
        assert_eq!(
            r["invoice_items"],
            json!([
                {"amount":98.0,"description":"Sample","currency":"usd","tax_behavior":"inclusive"},
                {"amount":99.0,"description":"Line 2","currency":"usd","tax_behavior":"inclusive"}
            ])
        );
        Ok(from_value(json!({"id":"preview","total_excluding_tax":197,
            "total_taxes":[{"amount":5,"kind":"local"},{"amount":6}],
            "automatic_tax":{"enabled":true}}))
        .unwrap())
    };
    let s = invoice_tax_snapshot(&i, Mode::Finalize, Some(&mut send), now).unwrap();
    assert_eq!((s.taxable_subtotal, s.tax_amount), (1.97, 0.11));
    assert_eq!(s.tax_breakdown["totalAmount"], 2.08);
    assert_eq!(s.tax_breakdown["automaticTax"]["enabled"], true);
    assert_eq!(s.raw_provider_payload["totalTaxes"][0]["kind"], "local");
    assert_eq!(s.raw_provider_payload["mode"], "finalize");
    assert_eq!(s.provider_reference_id.as_deref(), Some("preview"));
    assert_eq!(s.jurisdiction_state.as_deref(), Some("CA"));
    assert_eq!(s.calculated_at, now());
}

#[test]
fn yen() {
    let i = input("jpy", 1000.0, 3.0);
    let mut send = |req: PreviewRequest<'_>| {
        assert_eq!(to_value(req.issuer).unwrap(), json!({"type":"self"}));
        assert_eq!(req.invoice_items[0].tax_behavior, "exclusive");
        assert_eq!(
            req.invoice_items
                .iter()
                .map(|l| l.amount)
                .collect::<Vec<_>>(),
            [998.0, 999.0]
        );
        Ok(from_value(
            json!({"id":"example","total_excluding_tax":1997,"total_taxes":[{"amount":300}]}),
        )
        .unwrap())
    };
    let s = invoice_tax_snapshot(&i, Mode::Preview, Some(&mut send), now).unwrap();
    assert_eq!((s.taxable_subtotal, s.tax_amount), (1997.0, 300.0));
    assert_eq!(s.tax_breakdown["totalAmount"], 2297.0);
}

#[test]
fn missing_totals() {
    let i = input("usd", 1.0, 0.03);
    for response in [
        json!({"id":"p"}),
        json!({"id":"p","total_excluding_tax":null,"total_taxes":null}),
    ] {
        let mut send = |_: PreviewRequest<'_>| Ok(from_value(response.clone()).unwrap());
        let s = invoice_tax_snapshot(&i, Mode::Preview, Some(&mut send), now).unwrap();
        assert_eq!((s.taxable_subtotal, s.tax_amount), (1.97, 0.0));
        assert_eq!(
            s.raw_provider_payload.get("totalExcludingTax"),
            response.get("total_excluding_tax")
        );
        assert_eq!(s.tax_breakdown["totalTaxes"], json!([]));
    }
}

#[test]
fn preview_errors() {
    let mut i = input("usd", 1.0, 0.0);
    let err = invoice_tax_snapshot(&i, Mode::Preview, None, now).unwrap_err();
    assert_eq!(err.name(), "Error");
    assert_eq!(err.to_string(), "STRIPE_SECRET_KEY is not configured");
    let mut send = |_: PreviewRequest<'_>| {
        Err(TaxError::Transport {
            name: "PreviewError".into(),
            message: "rejected".into(),
        })
    };
    let err = invoice_tax_snapshot(&i, Mode::Finalize, Some(&mut send), now).unwrap_err();
    assert_eq!(err.name(), "PreviewError");
    assert_eq!(err.to_string(), "rejected");
    i.pricing.lines[0].net_amount = f64::INFINITY;
    let err = invoice_tax_snapshot(&i, Mode::Preview, Some(&mut send), now).unwrap_err();
    assert_eq!(err.name(), "RangeError");
}
