use serde_json::{Value, json};
use yc_backend::pricing::*;

fn price(input: Value) -> InvoicePricingBreakdown {
    calculate_invoice_pricing(&serde_json::from_value(input).unwrap()).unwrap()
}

#[test]
fn registry_and_rejections() {
    assert_eq!(LEDGER_CURRENCY_EXPONENTS.len(), 145);
    for &(code, digits) in LEDGER_CURRENCY_EXPONENTS {
        assert_eq!(resolve_ledger_exponent(Some(code)), Ok(digits));
        assert!(is_ledger_currency_supported(Some(code)));
    }
    for (codes, expected) in [
        ("USD GBP EUR INR XCG ZWG", 2),
        (" jpy KRW ISK", 0),
        ("kwd BHD OMR", 3),
    ] {
        for code in codes.split_whitespace() {
            assert_eq!(resolve_ledger_exponent(Some(code)), Ok(expected));
        }
    }
    assert!(same_currency(" usd ", "USD"));
    assert!(!same_currency("US D", "USD"));
    assert_eq!(resolve_ledger_exponent(Some("\u{feff} jpy ")), Ok(0));
    for missing in [None, Some("  ")] {
        assert_eq!(resolve_ledger_exponent(missing), Ok(2));
        assert!(!is_ledger_currency_supported(missing));
    }
    assert_eq!(AMBIGUOUS_LEDGER_CURRENCIES.len(), 17);
    for code in AMBIGUOUS_LEDGER_CURRENCIES
        .iter()
        .copied()
        .chain(["ZZZ", "US", "\u{85}USD"])
    {
        assert!(!is_ledger_currency_supported(Some(code)));
        let input = InvoicePricingInput {
            currency: Some(format!(" {} ", code.to_lowercase())),
            ..Default::default()
        };
        let err = calculate_invoice_pricing(&input).unwrap_err();
        assert_eq!(err.name(), "UnsupportedLedgerCurrencyError");
        assert_eq!(
            err.to_string(),
            format!("Unsupported ledger currency: {code}")
        );
        assert_eq!(
            err,
            PricingError::UnsupportedLedgerCurrency {
                currency: code.into()
            }
        );
    }
}

#[test]
fn decimal_rounding() {
    for (value, exp, units) in [
        (12.34, 2, 1234.),
        (1234., 0, 1234.),
        (1.234, 3, 1234.),
        (257.83, 2, 25783.),
        (1.005, 2, 101.),
        (10.005, 2, 1001.),
        (2.675, 2, 268.),
        (0.5, 0, 1.),
        (1.5, 0, 2.),
        (1.0005, 3, 1001.),
        (0.1 + 0.2, 2, 30.),
        (1e-7, 2, 0.),
        (1.5e3, 2, 150000.),
        (f64::from_bits(1), 3, 0.),
        (0.005_f64.next_down(), 2, 0.),
        (0.005_f64.next_up(), 2, 1.),
        (9007199254740991., 0, 9007199254740991.),
        (90071992547409.9, 2, 9007199254740990.),
        (1000000000000.0625, 3, 1000000000000063.),
    ] {
        for sign in [-1., 1.] {
            let actual = to_ledger_minor_units(sign * value, exp).unwrap();
            assert_eq!(actual.to_bits(), (sign * units).to_bits());
            let major = sign * units / 10_f64.powi(exp.into());
            assert_eq!(from_ledger_minor_units(actual, exp), major);
            assert_eq!(quantize_money(sign * value, exp), Ok(major));
        }
    }
    assert_eq!(quantize_money(-0., 2).unwrap().to_bits(), 0);
}

#[test]
fn range_errors() {
    for (value, label) in [
        (f64::NAN, "NaN"),
        (f64::INFINITY, "Infinity"),
        (f64::NEG_INFINITY, "-Infinity"),
    ] {
        let err = quantize_money(value, 2).unwrap_err();
        assert_eq!(err.name(), "RangeError");
        assert_eq!(
            err.to_string(),
            format!("Cannot quantize a non-finite amount: {label}")
        );
    }
    for (value, exp, label) in [
        (1e17, 2, "100000000000000000"),
        (-1e21, 2, "-1e+21"),
        (9007199254740992., 0, "9007199254740992"),
        (90071992547409.92, 2, "90071992547409.92"),
        (1e15 + 0.25, 2, "1000000000000000.2"),
    ] {
        let err = quantize_money(value, exp).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("Amount exceeds exact integer range at {exp} decimals: {label}")
        );
    }
    // Overflow can occur after each individual line has been posted safely.
    for (count, amount, rate, expected) in [
        (2, 5e15, 0., 1e16),
        (1, 5e15, 200., 1e16),
        (1, 5e15, 100., 1e16),
        (2, 3e15, 175., 1.05e16),
        (2, 3e15, 100., 1.2e16),
    ] {
        let input = InvoicePricingInput {
            currency: Some("JPY".into()),
            tax_rate_percent: Some(rate),
            lines: vec![
                InvoicePricingLineInput {
                    quantity: 1.,
                    unit_amount: amount,
                    ..Default::default()
                };
                count
            ],
            ..Default::default()
        };
        assert_eq!(
            calculate_invoice_pricing(&input),
            Err(PricingError::OutOfRange {
                value: expected,
                exponent: 0
            })
        );
    }
    let input = InvoicePricingInput {
        lines: vec![InvoicePricingLineInput {
            quantity: 2.,
            unit_amount: f64::MAX,
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(matches!(
        calculate_invoice_pricing(&input),
        Err(PricingError::NonFinite { .. })
    ));
}

#[test]
fn tax_and_refund_inputs_retain_optional_fields_and_ledger_errors() {
    let input = json!({
        "currency":"KWD",
        "lines":[{"quantity":1.0,"unitAmount":12.345,"taxBehavior":"INCLUSIVE",
                  "discountType":"FIXED_AMOUNT","discountValue":0.001}]
    });
    let invoice: InvoicePricingInput = serde_json::from_value(input.clone()).unwrap();
    assert_eq!(serde_json::to_value(&invoice).unwrap(), input);
    let priced = calculate_invoice_pricing(&invoice).unwrap();
    assert_eq!((priced.taxable_subtotal, priced.tax_total), (12.344, 0.0));

    for data in [
        json!({"amount":1.0}),
        json!({"amount":1.0,"refunds":[]}),
        json!({"amount":1.0,"refunds":[{"status":"SUCCEEDED","amount":0.25}]}),
    ] {
        let payment: Payment = serde_json::from_value(data.clone()).unwrap();
        assert_eq!(serde_json::to_value(payment).unwrap(), data);
    }

    let payment = Payment {
        amount: 0.0,
        refunds: Some(vec![Refund {
            status: "SUCCEEDED".into(),
            amount: 1e17,
        }]),
    };
    assert_eq!(
        get_net_payment_amount(&payment, Some("JPY")),
        Err(PricingError::OutOfRange {
            value: 1e17,
            exponent: 0
        })
    );
    assert!(matches!(
        calculate_invoice_discount_percent_of_base(1.0, f64::MIN_POSITIVE),
        Err(PricingError::NonFinite { .. })
    ));
}

#[test]
fn payment_rounding() {
    for (value, currency, expected) in [
        (10.004, None, 10.),
        (10.005, None, 10.01),
        (8.165, None, 8.17),
        (-2.675, None, -2.68),
        (1.5, Some("JPY"), 2.),
        (1.2345, Some("KWD"), 1.235),
        (1234.565, Some("HUF"), 1234.57),
        (10.005, Some("idr"), 10.01),
        (10.005, Some("ZZZ"), 10.01),
    ] {
        assert_eq!(round_money(value, currency), Ok(expected));
    }
    let mut payment:Payment=serde_json::from_value(json!({"amount":5000.5,"refunds":[{"amount":0.255,"status":"SUCCEEDED"},{"amount":100,"status":"FAILED"}]})).unwrap();
    assert_eq!(get_net_payment_amount(&payment, Some("HUF")), Ok(5000.24));
    payment.amount = 0.1;
    assert_eq!(get_net_payment_amount(&payment, None), Ok(0.));
    payment.refunds = None;
    assert_eq!(get_net_payment_amount(&payment, None), Ok(0.1));
    payment.refunds = Some(vec![Refund {
        status: "SUCCEEDED".into(),
        amount: f64::INFINITY,
    }]);
    assert!(matches!(
        get_net_payment_amount(&payment, None),
        Err(PricingError::NonFinite { .. })
    ));
    payment.refunds = None;
    payment.amount = f64::NAN;
    assert!(get_net_payment_amount(&payment, None).is_err());
    let multiple:Payment=serde_json::from_value(json!({"amount":10,"refunds":[{"amount":0.4,"status":"SUCCEEDED"},{"amount":0.4,"status":"SUCCEEDED"}]})).unwrap();
    assert_eq!(get_net_payment_amount(&multiple, Some("JPY")), Ok(9.));
}

#[test]
fn discount_share() {
    for (amount, base, expected) in [
        (50., 200., 25.),
        (200., 200., 100.),
        (33.33, 100., 33.33),
        (50., 0., 0.),
        (50., -10., 0.),
        (0., 200., 0.),
        (-5., 200., 0.),
        (1., 6., 16.67),
        (3., 2., 150.),
    ] {
        assert_eq!(
            calculate_invoice_discount_percent_of_base(amount, base),
            Ok(expected)
        );
    }
}

#[test]
fn invoice_precision() {
    for (currency, unit, total) in [
        (Some("USD"), 0.1, 0.3),
        (Some("KWD"), 1.2345, 3.704),
        (None, 0.335, 1.01),
    ] {
        let p = price(json!({"currency":currency,"lines":[{"quantity":3,"unitAmount":unit}]}));
        assert_eq!((p.subtotal, p.total_amount), (total, total));
    }
    let p = price(
        json!({"currency":"JPY","taxRatePercent":10,"lines":[{"quantity":3,"unitAmount":1200.5},{"quantity":1,"unitAmount":990.4}]}),
    );
    assert_eq!(
        (p.subtotal, p.tax_total, p.total_amount),
        (4592., 459., 5051.)
    );
    assert_eq!(
        (p.lines[0].total_amount, p.lines[1].total_amount),
        (3962., 1089.)
    );
}

#[test]
fn allocation_order() {
    let line = json!({"quantity":1,"unitAmount":1000});
    let p = price(
        json!({"currency":"JPY","lines":[line,line,line],"invoiceDiscount":{"type":"FIXED_AMOUNT","value":1000}}),
    );
    assert_eq!((p.invoice_discount_total, p.total_amount), (1000., 2000.));
    assert_eq!(
        p.lines.iter().map(|l| l.total_amount).collect::<Vec<_>>(),
        [666., 667., 667.]
    );
    let p = price(
        json!({"currency":"KWD","lines":[{"quantity":0,"unitAmount":1},{"quantity":1,"unitAmount":1},{"quantity":1,"unitAmount":3}],"invoiceDiscount":{"type":"FIXED_AMOUNT","value":0.003}}),
    );
    assert_eq!(
        p.lines.iter().map(|l| l.total_amount).collect::<Vec<_>>(),
        [0., 0.999, 2.998]
    );
}

#[test]
fn exclusive_wire_breakdown() {
    let input = json!({"lines":[{"quantity":2.0,"unitAmount":100.0,"discountType":"PERCENTAGE","discountValue":10.0},{"quantity":1.0,"unitAmount":50.0}],"taxRatePercent":18.0,"invoiceDiscount":{"type":"PERCENTAGE","value":5.0}});
    let parsed: InvoicePricingInput = serde_json::from_value(input.clone()).unwrap();
    assert_eq!(serde_json::to_value(parsed).unwrap(), input);
    assert_eq!(
        serde_json::to_value(price(input)).unwrap(),
        json!({
            "subtotal":250.0,"lineDiscountTotal":20.0,"taxableSubtotal":218.5,"taxTotal":39.33,"invoiceDiscountTotal":11.5,"totalAmount":257.83,
            "lines":[{"grossAmount":200.0,"lineDiscountAmount":20.0,"netAmount":180.0,"taxableAmount":171.0,"taxAmount":30.78,"totalAmount":201.78},
            {"grossAmount":50.0,"lineDiscountAmount":0.0,"netAmount":50.0,"taxableAmount":47.5,"taxAmount":8.55,"totalAmount":56.05}]
        })
    );
}

#[test]
fn caps_and_normalization() {
    let p = price(
        json!({"lines":[{"quantity":1,"unitAmount":40,"discountType":"FIXED_AMOUNT","discountValue":60}],"invoiceDiscount":{"type":"FIXED_AMOUNT","value":100}}),
    );
    assert_eq!(
        (
            p.subtotal,
            p.line_discount_total,
            p.tax_total,
            p.invoice_discount_total,
            p.total_amount
        ),
        (40., 40., 0., 0., 0.)
    );
    let p = price(
        json!({"lines":[{"quantity":1,"unitAmount":40,"discountValue":5},{"quantity":1,"unitAmount":10,"discountType":"PERCENTAGE","discountValue":200}],"invoiceDiscount":{"type":"PERCENTAGE","value":120}}),
    );
    assert_eq!(
        (
            p.line_discount_total,
            p.invoice_discount_total,
            p.total_amount
        ),
        (10., 40., 0.)
    );
    let input = InvoicePricingInput {
        lines: vec![InvoicePricingLineInput {
            quantity: f64::INFINITY,
            unit_amount: 5.,
            ..Default::default()
        }],
        tax_rate_percent: Some(f64::NAN),
        ..Default::default()
    };
    assert_eq!(
        calculate_invoice_pricing(&input).unwrap().lines,
        [Default::default()]
    );
    assert_eq!(price(json!({"lines":[]})), Default::default());
}

#[test]
fn inclusive_and_mixed_tax() {
    let p = price(
        json!({"lines":[{"quantity":1,"unitAmount":110,"taxBehavior":"INCLUSIVE"},{"quantity":-1,"unitAmount":999,"discountType":"PERCENTAGE","discountValue":25}],"taxRatePercent":10}),
    );
    assert_eq!(
        (
            p.subtotal,
            p.line_discount_total,
            p.taxable_subtotal,
            p.tax_total,
            p.total_amount
        ),
        (110., 0., 100., 10., 110.)
    );
    assert_eq!(
        p.lines[0],
        InvoicePricingLineBreakdown {
            gross_amount: 110.,
            line_discount_amount: 0.,
            net_amount: 110.,
            taxable_amount: 100.,
            tax_amount: 10.,
            total_amount: 110.
        }
    );
    assert_eq!(p.lines[1], Default::default());
    let p = price(
        json!({"lines":[{"quantity":1,"unitAmount":11,"taxBehavior":"INCLUSIVE","discountType":"FIXED_AMOUNT","discountValue":1},{"quantity":1,"unitAmount":10,"taxBehavior":"EXCLUSIVE"}],"taxRatePercent":10,"invoiceDiscount":{"type":"FIXED_AMOUNT","value":0.01}}),
    );
    assert_eq!(
        (
            p.lines[0].taxable_amount,
            p.lines[0].tax_amount,
            p.lines[1].tax_amount,
            p.total_amount
        ),
        (9.08, 0.91, 1., 20.99)
    );
}

#[test]
fn included_tax_uses_the_posted_base_while_exclusive_tax_rounds_up() {
    for (currency, amount, unit, exclusive, total) in [
        ("JPY", 3.0, 1.0, 4.0, 7.0),
        ("USD", 0.03, 0.01, 0.04, 0.07),
        ("KWD", 0.003, 0.001, 0.004, 0.007),
    ] {
        let lines = ["INCLUSIVE", "EXCLUSIVE"]
            .map(|behavior| json!({"quantity":1,"unitAmount":amount,"taxBehavior":behavior}));
        let priced = price(json!({"currency":currency,"taxRatePercent":20,"lines":lines}));
        let [included, added] = &priced.lines[..] else {
            panic!("expected both invoice lines");
        };
        assert_eq!(
            (
                included.taxable_amount,
                included.tax_amount,
                included.total_amount
            ),
            (amount, 0.0, amount)
        );
        assert_eq!(
            (added.taxable_amount, added.tax_amount, added.total_amount),
            (amount, unit, exclusive)
        );
        assert_eq!((priced.tax_total, priced.total_amount), (unit, total));

        let untaxed = price(json!({"currency":currency,"taxRatePercent":0,"lines":lines}));
        assert_eq!(untaxed.tax_total, 0.0);
        assert_eq!(untaxed.lines[0].total_amount, amount);
        assert_eq!(untaxed.lines[1].total_amount, amount);
    }
}

#[test]
fn net_base_overflows_even_when_the_posted_subtotal_fits() {
    // Posting after each addition rounds the first two lines to .54.
    // Summing the net lines without that intermediate posting crosses the limit.
    let amounts = [
        13_507_078_254_562.24,
        483_766_501_326.3,
        76_081_147_791_521.38,
    ];
    let posted = amounts.into_iter().fold(0.0, |sum, amount| {
        round_money(sum + amount, Some("USD")).unwrap()
    });
    assert_eq!(posted, 90_071_992_547_409.9);
    let input = InvoicePricingInput {
        currency: Some("USD".into()),
        lines: amounts
            .into_iter()
            .map(|unit_amount| InvoicePricingLineInput {
                quantity: 1.0,
                unit_amount,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    assert_eq!(
        calculate_invoice_pricing(&input),
        Err(PricingError::OutOfRange {
            value: 90_071_992_547_409.92,
            exponent: 2
        })
    );
}

#[test]
fn capped_line_leaves_the_extra_fils_for_the_first_taxable_line() {
    let p = price(json!({
        "currency": "KWD", "taxRatePercent": 5,
        "invoiceDiscount": {"type": "FIXED_AMOUNT", "value": 0.003},
        "lines": [
            {"quantity": 1, "unitAmount": 2.3455, "discountType": "PERCENTAGE", "discountValue": 150},
            {"quantity": 1, "unitAmount": 1.001, "taxBehavior": "INCLUSIVE"},
            {"quantity": 1, "unitAmount": 1.001, "taxBehavior": "EXCLUSIVE"}
        ]
    }));
    assert_eq!(
        (p.subtotal, p.line_discount_total, p.invoice_discount_total),
        (4.348, 2.346, 0.003)
    );
    assert_eq!(
        (p.taxable_subtotal, p.tax_total, p.total_amount),
        (1.951, 0.098, 2.049)
    );
    let amounts: Vec<_> = p
        .lines
        .iter()
        .map(|l| (l.taxable_amount, l.tax_amount, l.total_amount))
        .collect();
    assert_eq!(
        amounts,
        [(0.0, 0.0, 0.0), (0.951, 0.048, 0.999), (1.0, 0.05, 1.05)]
    );
}

#[test]
fn successful_quarter_fils_refunds_round_once_as_a_batch() {
    let payment: Payment = serde_json::from_value(json!({
        "amount": 1,
        "refunds": [
            {"amount": 0.00025, "status": "SUCCEEDED"},
            {"amount": f64::MAX, "status": "FAILED"},
            {"amount": 0.00025, "status": "SUCCEEDED"}
        ]
    }))
    .unwrap();
    assert_eq!(get_net_payment_amount(&payment, Some("KWD")), Ok(0.999));
}

#[test]
fn aggregate_refund_overflow_precedes_the_zero_floor() {
    let payment = Payment {
        amount: 1.0,
        refunds: Some(vec![
            Refund {
                amount: 5e12,
                status: "SUCCEEDED".into()
            };
            2
        ]),
    };
    assert_eq!(
        get_net_payment_amount(&payment, Some("KWD")),
        Err(PricingError::OutOfRange {
            value: 1e13,
            exponent: 3
        })
    );
}

#[test]
fn largest_postable_amount_caps_discounts_before_rounding() {
    // The shortest decimals for the largest USD and KWD amounts map back to
    // one unit below MAX_SAFE_INTEGER. The next float skips that last unit.
    for (code, exponent, maximum, step, units) in [
        (
            "JPY",
            0,
            9_007_199_254_740_991.0,
            1.0,
            9_007_199_254_740_991.0,
        ),
        (
            "USD",
            2,
            90_071_992_547_409.9,
            0.01,
            9_007_199_254_740_990.0,
        ),
        (
            "KWD",
            3,
            9_007_199_254_740.99,
            0.001,
            9_007_199_254_740_990.0,
        ),
    ] {
        let line = json!({"quantity":1,"unitAmount":maximum,"taxBehavior":"INCLUSIVE"});
        let mut input = json!({"currency":code,"lines":[line],"taxRatePercent":f64::MAX});
        let p = price(input.clone());
        assert_eq!(to_ledger_minor_units(p.subtotal, exponent), Ok(units));
        assert_eq!(
            (p.taxable_subtotal, p.tax_total, p.total_amount),
            (0.0, maximum, maximum)
        );

        let mut extra = input.clone();
        extra["lines"] = json!([line, {"quantity":1,"unitAmount":step}]);
        assert_eq!(
            calculate_invoice_pricing(&serde_json::from_value(extra).unwrap()),
            Err(PricingError::OutOfRange {
                value: maximum + step,
                exponent
            })
        );

        let mut full = input.clone();
        full["lines"][0]["discountType"] = json!("PERCENTAGE");
        full["lines"][0]["discountValue"] = json!(f64::MAX);
        let p = price(full);
        assert_eq!(
            (p.line_discount_total, p.lines[0].net_amount, p.total_amount),
            (maximum, 0.0, 0.0)
        );

        input["invoiceDiscount"] = json!({"type":"FIXED_AMOUNT","value":f64::MAX});
        let p = price(input);
        assert_eq!(
            (
                p.invoice_discount_total,
                p.lines[0].total_amount,
                p.total_amount
            ),
            (maximum, 0.0, 0.0)
        );
    }
}
