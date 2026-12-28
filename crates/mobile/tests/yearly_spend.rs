use yc_mobile::yearly_spend::*;

fn props(code: &str, amount: f64) -> Props<'_> {
    Props {
        amount: Some(amount),
        currency_code: Some(code),
        ..Props::default()
    }
}
fn card(p: Props<'_>) -> Card<'_> {
    render(p, Some(&mut EnUsCard)).ok().unwrap()
}

#[test]
fn summary_tracks_only_the_selected_alias_and_never_uses_the_first() {
    let mut store = Summaries::default();
    for (id, total) in [("", 7.0), ("A", 8.0), ("B", 9.0)] {
        store.by_companion.insert(
            id,
            Summary {
                total: Some(total),
                currency_code: Some("USD"),
            },
        );
    }
    for (id, total) in [("A", 8.0), ("B", 9.0), ("A", 8.0)] {
        let s = store.select(Some(id));
        assert_eq!(s.companion, Some(id));
        assert_eq!(s.summary.unwrap().total, Some(total));
        assert_eq!(s.home_props("EUR", View(2)).currency_code, Some("USD"));
    }
    for id in [None, Some(""), Some("C")] {
        let s = store.select(id);
        assert!(s.summary.is_none());
        let p = s.home_props("EUR", View(1));
        assert_eq!(p.amount, Some(0.0));
        assert_eq!(p.currency_code, Some("EUR"));
    }
}

#[test]
fn summary_failure_can_coexist_with_cached_total_and_clear_on_retry() {
    let mut store = Summaries::default();
    store.by_companion.insert(
        "B",
        Summary {
            total: Some(9.0),
            currency_code: None,
        },
    );
    store.failures.extend([("B", "F2"), ("A", "F1"), ("", "X")]);
    let b = store.select(Some("B"));
    assert_eq!(b.summary.unwrap().total, Some(9.0));
    assert_eq!(b.failure, Some("F2"));
    assert_eq!(store.select(Some("A")).failure, Some("F1"));
    assert_eq!(store.select(None).failure, None);
    assert_eq!(store.select(Some("")).failure, None);
    store.failures.remove("B");
    assert_eq!(store.select(Some("B")).failure, None);
    store.failures.insert("B", "");
    assert_eq!(store.select(Some("B")).failure, Some(""));
    assert_eq!(store.select(Some("A")).failure, Some("F1"));
}

#[test]
fn home_uses_nullish_currency_and_passes_the_view_handle() {
    let mut store = Summaries::default();
    for (code, expected, currency, symbol) in [
        (None, "€0", "EUR", "€"),
        (Some(""), "$0", "", "$"),
        (Some("eUr"), "€0", "eUr", "€"),
        (Some("JPY"), "$0", "JPY", "$"),
    ] {
        store.by_companion.insert(
            "A",
            Summary {
                total: None,
                currency_code: code,
            },
        );
        let p = store.select(Some("A")).home_props("EUR", View(29));
        assert_eq!(
            (p.amount, p.currency_code, p.currency_symbol),
            (Some(0.0), Some(currency), Some(symbol))
        );
        assert!(p.compact && !p.disable_swipe && p.on_view == Some(View(29)));
        assert_eq!(card(p).amount.content, expected);
    }
}

#[test]
fn default_pressable_and_text_have_the_original_semantics() {
    let c = card(Props::default());
    assert_eq!(c.label.content, "Yearly spend summary");
    assert_eq!(c.amount.content, "$0");
    assert_eq!(c.accessibility_label, "Yearly spend summary, $0");
    assert_eq!((Card::ROLE, Card::ACTIVE_OPACITY), ("button", 0.85));
    assert_eq!(
        serde_json::to_value(Card::ACTIVE_OPACITY).unwrap(),
        serde_json::json!(0.85)
    );
    assert!(c.press.on_view.is_none());
    assert!(c.glass.swipe.unwrap().action.on_view.is_none());
    assert_eq!(
        (Text::<String>::LINES, Text::<&str>::ELLIPSIZE_MODE),
        (1, "tail")
    );
    assert_eq!((c.label.typography, c.label.color), ("caption", "inkMuted"));
    assert!(
        c.label.font_size.is_none()
            && c.label.line_height.is_none()
            && c.label.font_variant.is_none()
    );
    assert_eq!((c.amount.font_size, c.amount.line_height), (None, None));
    assert!(c.avatar.is_none());
}

#[test]
fn compact_keeps_tabular_hero_with_size_and_line_height_override() {
    let c = card(Props {
        compact: true,
        label: Some(""),
        avatar: Some(Avatar(3)),
        ..props("EUR", 1.25)
    });
    assert!(c.avatar == Some(Avatar(3)));
    assert_eq!(
        (c.amount.font_size, c.amount.line_height),
        (Some(24), Some(30))
    );
    assert_eq!(
        (c.amount.typography, c.amount.color, c.amount.font_variant),
        ("amountHero", "ink", Some("tabular-nums"))
    );
    assert_eq!(c.accessibility_label, ", €1.25");
    assert_eq!((Avatar::SIZE, Avatar::RESIZE_MODE), ("spacing.10", "cover"));
}

#[test]
fn swipe_uses_the_same_callback_and_exact_spring() {
    let c = card(Props {
        on_view: Some(View(7)),
        ..Props::default()
    });
    let swipe = c.glass.swipe.unwrap();
    assert!(c.press.on_view == Some(View(7)) && swipe.action.on_view == c.press.on_view);
    assert!(swipe.use_native_driver);
    assert_eq!((swipe.damping, swipe.stiffness, swipe.mass), (18, 180, 0.8));
    assert_eq!(
        serde_json::to_value(swipe.mass).unwrap(),
        serde_json::json!(0.8)
    );
    assert_eq!((swipe.icon, swipe.background), ("viewIconSlide", "success"));
    assert_eq!((Swipe::WIDTH, Swipe::ALIGN_SELF), ("100%", "center"));
}

#[test]
fn disabling_swipe_keeps_interactive_glass_and_press() {
    for on_view in [Some(View(1)), None] {
        let c = card(Props {
            disable_swipe: true,
            on_view,
            ..Props::default()
        });
        assert!(c.glass.swipe.is_none() && c.glass.interactive);
        assert_eq!((c.glass.effect, c.glass.shadow), ("clear", "card"));
        assert!(c.press.on_view == on_view);
        assert_eq!(Glass::PADDING, [Some("spacing.4.5"), None]);
        assert_eq!((Glass::BACKGROUND, Glass::BORDER), ("screen", "hairline"));
    }
}

#[test]
fn en_us_groups_and_rounds_shortest_decimal_at_midpoints() {
    for (value, expected) in [
        (0.005, "$0.01"),
        (1.005, "$1.01"),
        (2.675, "$2.68"),
        (-1.225, "-$1.23"),
        (0.004999999999999999, "$0"),
        (999.995, "$1,000"),
        (1234567.8, "$1,234,567.8"),
        (1.01, "$1.01"),
        (0.105, "$0.11"),
        (10.0, "$10"),
        (2_f64.powi(89), "$618,970,019,642,690,200,000,000,000"),
        (1e21, "$1,000,000,000,000,000,000,000"),
        (100_000_000_000_000.0 + 0.125, "$100,000,000,000,000.12"),
        (1000000000000000100.0, "$1,000,000,000,000,000,100"),
    ] {
        assert_eq!(card(props("USD", value)).amount.content, expected);
    }
    assert_eq!(card(props("EUR", -1234.125)).amount.content, "-€1,234.13");
}

#[test]
fn intl_keeps_negative_zero_and_nonfinite_spellings() {
    for (value, expected) in [
        (-0.0, "-€0"),
        (-0.001, "-€0"),
        (0.0, "€0"),
        (-f64::from_bits(1), "-€0"),
        (f64::INFINITY, "€∞"),
        (f64::NEG_INFINITY, "-€∞"),
        (-f64::NAN, "€NaN"),
    ] {
        assert_eq!(card(props("EUR", value)).amount.content, expected);
    }
}

#[test]
fn unrecognized_and_mixed_codes_bypass_locale_and_custom_symbol() {
    for (code, expected) in [
        ("eur", "€-1235"),
        ("EuR", "€-1235"),
        ("usd", "$-1235"),
        ("EUR ", "$-1235"),
        ("", "$-1235"),
        ("GBP", "$-1235"),
        ("€", "$-1235"),
    ] {
        let p = Props {
            currency_symbol: Some("*"),
            ..props(code, -1234.5)
        };
        assert_eq!(render(p, None).ok().unwrap().amount.content, expected);
    }
}

#[test]
fn fixed_zero_uses_binary_value_and_exponential_cutover() {
    for (value, expected) in [
        (-0.0, "$0"),
        (-0.01, "$-0"),
        (0.49999999999999994, "$0"),
        (0.5, "$1"),
        (1000000000000000100.0, "$1000000000000000128"),
        (1e21, "$1e+21"),
        (-1.234e22, "$-1.234e+22"),
        (f64::NAN, "$NaN"),
        (f64::INFINITY, "$Infinity"),
        (f64::NEG_INFINITY, "$-Infinity"),
    ] {
        assert_eq!(card(props("X", value)).amount.content, expected);
    }
}

#[derive(Default)]
struct Fixture {
    calls: Vec<Request>,
    fixed: Vec<f64>,
    value: Option<&'static str>,
    reject_fixed: bool,
}
impl NativeFormatter for Fixture {
    fn currency(&mut self, r: Request) -> Result<String, FormatFailure> {
        self.calls.push(r);
        self.value.map(str::to_owned).ok_or(FormatFailure)
    }
    fn fixed_zero(&mut self, n: f64) -> Result<String, FormatFailure> {
        self.fixed.push(n);
        if self.reject_fixed {
            Err(FormatFailure)
        } else {
            EnUsCard.fixed_zero(n)
        }
    }
}

#[test]
fn missing_locale_provider_is_an_explicit_gate() {
    assert!(render(Props::default(), None).is_err());
    assert!(render(props("EUR", 0.0), None).is_err());
    assert!(render(props("eur", 0.0), None).is_ok());
}

#[test]
fn formatter_contract_preserves_bits_and_normalizes_only_amount_nbsp() {
    let mut host = Fixture {
        value: Some("A\u{a0}B\u{202f}C\u{a0}D"),
        ..Fixture::default()
    };
    let c = render(
        Props {
            label: Some("L\u{a0} "),
            ..props("EUR", -0.0)
        },
        Some(&mut host),
    )
    .ok()
    .unwrap();
    assert_eq!(
        (
            Request::LOCALE,
            Request::STYLE,
            Request::MINIMUM_FRACTION_DIGITS
        ),
        ("en-US", "currency", 0)
    );
    assert_eq!(host.calls.len(), 1);
    assert!(host.calls[0].currency == Currency::Eur && host.fixed.is_empty());
    assert_eq!(host.calls[0].amount.to_bits(), (-0.0f64).to_bits());
    assert_eq!(c.amount.content, "A B\u{202f}C D");
    assert_eq!(c.accessibility_label, "L\u{a0} , A B\u{202f}C D");
}

#[test]
fn intl_failure_uses_utility_fallback_before_card_catch() {
    let mut host = Fixture::default();
    let p = Props {
        currency_symbol: Some("Z"),
        ..props("EUR", -12.5)
    };
    let c = render(p, Some(&mut host)).ok().unwrap();
    assert_eq!(c.amount.content, "€-13");
    assert_eq!((host.calls.len(), host.fixed.len()), (1, 1));
    assert_eq!(host.fixed[0], -12.5);
    let c = render(props("uSD", 12.5), Some(&mut host)).ok().unwrap();
    assert_eq!(c.amount.content, "$13");
    assert_eq!((host.calls.len(), host.fixed.len()), (1, 2));
}

#[test]
fn outer_failure_distinguishes_omitted_empty_and_custom_symbols() {
    let mut host = Fixture {
        reject_fixed: true,
        ..Fixture::default()
    };
    for (symbol, value, expected) in [
        (None, -0.0, "$ 0"),
        (Some(""), -1.25, "€ -1.25"),
        (Some("S"), 0.000001, "S 0.000001"),
        (Some("S"), 1e-7, "S 1e-7"),
        (Some("S"), 1e20, "S 100000000000000000000"),
        (Some("A\u{a0}B"), 1.2e21, "A B 1.2e+21"),
        (Some(""), 1.0, "€ 1"),
        (None, 0.125, "$ 0.125"),
        (None, f64::NAN, "$ NaN"),
    ] {
        let p = Props {
            currency_symbol: symbol,
            ..props("EUR", value)
        };
        let c = render(p, Some(&mut host)).ok().unwrap();
        assert_eq!(c.amount.content, expected);
    }
}
