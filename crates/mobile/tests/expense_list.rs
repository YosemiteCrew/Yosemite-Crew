use yc_mobile::expense_list::*;

const A: Companion<'static> = Companion("a");
const B: Companion<'static> = Companion("b");
const LIST: Context = Context {
    mode: Mode::InApp,
    focused: true,
    busy: false,
    dispatch: 1,
    navigation: 2,
};
const BASE: Expense<'static> = Expense {
    id: ExpenseId("x"),
    companion: A,
    title: "Tile",
    category: Some("health"),
    visit_type: Some("hospital"),
    date: None,
    amount: 2.675,
    currency: Code::Value("USD"),
    source: Some("inApp"),
    status: Some("UNPAID"),
    has_invoice: true,
};

struct Unavailable;
impl Formatter for Unavailable {
    fn currency(&self, _: f64, _: Currency) -> Option<String> {
        None
    }
}

fn date(n: i64) -> Option<Date> {
    Some(Date {
        millis: n,
        day: 7,
        month: 3,
    })
}

// The original selector fixtures use the desktop test engine. Mobile cases
// below use the default ordering and independent on-device-engine sequences.
fn state<'a>(items: &'a [Expense<'a>]) -> State<'a> {
    State {
        items,
        date_order: DateOrder::StableRuns,
        selected: Some(A),
        companions: &[A, B],
        user_currency: Some("EUR"),
        ..State::default()
    }
}

fn props() -> CardProps<'static, u8> {
    CardProps {
        title: "Tile",
        category_label: None,
        visit_label: None,
        date: None,
        amount: 2.675,
        currency: Code::Value("USD"),
        view: Some(3),
        edit: Some(4),
        hide_edit: false,
        hide_swipe: false,
        payment: Some(Payment::Unpaid {
            cta: Some((7, None)),
        }),
    }
}

fn ids(rows: Vec<&Expense<'_>>) -> String {
    rows.into_iter().map(|e| e.id.0).collect()
}

#[test]
fn companion_order_is_stable_and_lookup_uses_input_order() {
    let rows = [
        Expense {
            date: date(0),
            ..BASE
        },
        Expense {
            id: ExpenseId("y"),
            date: date(2),
            ..BASE
        },
        Expense {
            id: ExpenseId("z"),
            date: date(2),
            ..BASE
        },
        Expense {
            id: ExpenseId("w"),
            source: Some("external"),
            date: date(4),
            ..BASE
        },
        Expense {
            id: ExpenseId("x"),
            source: None,
            date: date(1),
            ..BASE
        },
        Expense {
            companion: B,
            date: date(9),
            ..BASE
        },
    ];
    let s = state(&rows);
    assert_eq!(ids(s.expenses()), "wyzxx");
    assert_eq!(ids(s.by_source(Mode::InApp)), "yzx");
    assert_eq!(ids(s.by_source(Mode::External)), "w");
    assert!(std::ptr::eq(s.by_id(BASE.id).unwrap(), &rows[0]));
    assert!(s.by_id(ExpenseId("")).is_none());
    assert_eq!(
        ids(State {
            selected: Some(B),
            ..s
        }
        .expenses()),
        "x"
    );
}

#[test]
fn recent_uses_js_slice_after_filtering() {
    for (mode, source) in [(Mode::InApp, "inApp"), (Mode::External, "external")] {
        let items = ["r", "s", "t", "u"].map(|id| Expense {
            id: ExpenseId(id),
            source: Some(source),
            date: date(1),
            ..BASE
        });
        for (limit, out) in [
            (None, "rs"),
            (Some(-1.9), "rst"),
            (Some(-9.), ""),
            (Some(0.), ""),
            (Some(1.7), "r"),
            (Some(f64::NAN), ""),
            (Some(f64::INFINITY), "rstu"),
        ] {
            assert_eq!(ids(state(&items).recent(mode, limit)), out);
        }
    }
}

#[test]
fn malformed_dates_do_not_partition_the_companion() {
    let rows = [
        Expense {
            date: date(1),
            ..BASE
        },
        Expense {
            id: ExpenseId("y"),
            date: date(3),
            ..BASE
        },
        Expense {
            id: ExpenseId("z"),
            ..BASE
        },
        Expense {
            id: ExpenseId("w"),
            date: date(2),
            ..BASE
        },
    ];
    assert_eq!(ids(state(&rows).expenses()), "ywxz");
    assert_eq!(ids(state(&[BASE]).expenses()), "x");
    let mut many = [BASE; 64];
    many[..4].copy_from_slice(&rows);
    assert!(ids(state(&many).expenses()).starts_with("ywxz"));
}

#[test]
fn selection_is_never_inferred_and_empty_headers_remain_visible() {
    let empty = Companion("");
    let rows = [Expense {
        companion: empty,
        ..BASE
    }];
    let summaries = [Summary {
        companion: empty,
        total: Some(12.),
        currency: Some("USD"),
    }];
    for selected in [None, Some(empty)] {
        let s = State {
            selected,
            summaries: &summaries,
            hydrated: &[Companion("")],
            ..state(&rows)
        };
        let list = Screen::default().commit(s, LIST, &Unavailable);
        assert!(list.refresh.is_none() && list.rows.is_empty() && !s.has_hydrated());
        assert_eq!(list.empty, Some("No expenses to show yet."));
        let h = list.header;
        assert!(h.companions == [A, B] && h.selected == selected);
        assert_eq!((h.title, h.heading), ("Expenses", "In-app expenses"));
        assert!(!h.glass && h.show_back && !h.show_add && !list.show_vertical_indicator);
        assert_eq!(
            (h.permission_label, h.required_permission),
            ("expenses", "expenses")
        );
        assert_eq!(
            (h.summary.amount, h.summary.currency, h.summary.symbol),
            (0., Some("EUR"), "€")
        );
    }
}

#[test]
fn summary_preserves_empty_currency_and_switches_without_bleed() {
    let summaries = [
        Summary {
            companion: B,
            total: Some(7.),
            currency: None,
        },
        Summary {
            companion: A,
            total: Some(-4.),
            currency: Some(""),
        },
    ];
    let s = State {
        summaries: &summaries,
        ..state(&[])
    };
    let mut screen = Screen::default();
    for (c, total, code, symbol) in [
        (A, -4., "", "$"),
        (B, 7., "EUR", "€"),
        (Companion("c"), 0., "EUR", "€"),
    ] {
        let p = screen
            .commit(
                State {
                    selected: Some(c),
                    ..s
                },
                LIST,
                &Unavailable,
            )
            .header
            .summary;
        assert_eq!(
            (p.amount, p.currency, p.symbol, p.label),
            (total, Some(code), symbol, "Yearly spend summary")
        );
    }
}

#[test]
fn cold_focus_is_edge_triggered_and_currency_independent() {
    let mut owner = Screen::default();
    let mut s = state(&[]);
    let mut cx = Context {
        focused: false,
        ..LIST
    };
    let mut event = |s, cx| owner.commit(s, cx, &Unavailable).refresh;
    assert!(event(s, cx).is_none());
    cx.focused = true;
    assert!(matches!(
        event(s, cx),
        Some(Refresh {
            trigger: Trigger::Focus,
            companion: A
        })
    ));
    s.user_currency = Some("USD");
    assert!(event(s, cx).is_none());
    cx.busy = true;
    cx.mode = Mode::External;
    assert!(event(s, cx).is_none());
    cx.focused = false;
    assert!(event(s, cx).is_none());
    cx.focused = true;
    assert!(event(s, cx).is_some());
    cx.navigation += 1;
    assert!(event(s, cx).is_some());
    cx.dispatch += 1;
    assert!(event(s, cx).is_some());
    s.selected = Some(B);
    assert!(matches!(event(s, cx), Some(Refresh { companion: B, .. })));
}

#[test]
fn hydrated_effect_follows_currency_even_off_focus() {
    let mut screen = Screen::default();
    let mut cx = Context {
        focused: false,
        ..LIST
    };
    let mut s = state(&[]);
    assert!(screen.commit(s, cx, &Unavailable).refresh.is_none());
    s.hydrated = &[A, B];
    assert!(matches!(
        screen.commit(s, cx, &Unavailable).refresh,
        Some(Refresh {
            trigger: Trigger::HydratedEffect,
            companion: A
        })
    ));
    s.user_currency = Some("");
    assert!(screen.commit(s, cx, &Unavailable).refresh.is_some());
    cx.focused = true;
    cx.navigation += 1;
    assert!(screen.commit(s, cx, &Unavailable).refresh.is_none());
    s.selected = Some(B);
    assert!(screen.commit(s, cx, &Unavailable).refresh.is_some());
    cx.dispatch += 1;
    assert!(screen.commit(s, cx, &Unavailable).refresh.is_some());
    screen.unmount();
    assert!(screen.commit(s, cx, &Unavailable).refresh.is_some());
    s.hydrated = &[A];
    assert!(matches!(
        screen.commit(s, cx, &Unavailable).refresh,
        Some(Refresh {
            trigger: Trigger::Focus,
            ..
        })
    ));
}

#[test]
fn external_actions_bind_the_row_and_can_go_back_is_live() {
    let rows = [Expense {
        source: Some("external"),
        ..BASE
    }];
    let mut owner = Screen::default();
    let view = owner.commit(
        state(&rows),
        Context {
            mode: Mode::External,
            ..LIST
        },
        &Unavailable,
    );
    assert_eq!(view.header.heading, "External expenses");
    assert!(view.empty.is_none() && view.back(&owner, false).is_none());
    assert!(matches!(view.back(&owner, true), Some(Intent::Back)));
    assert!(matches!(view.select(&owner, B), Some(Intent::Select(B))));
    let card = &view.rows[0].card;
    assert!(card.marker.is_none() && card.show_edit_action && !card.hide_swipe_actions);
    assert!(matches!(
        card.edit.as_ref().unwrap().press(&owner),
        Some(Intent::EditExpense(ExpenseId("x")))
    ));
    assert!(matches!(
        card.view.as_ref().unwrap().press(&owner),
        Some(Intent::ExpensePreview(ExpenseId("x")))
    ));
}

#[test]
fn callbacks_expire_on_owner_change_rerender_and_release() {
    let mut first = Screen::default();
    let mut other = Screen::default();
    let rows = [BASE];
    let list = first.commit(state(&rows), LIST, &Unavailable);
    let next = other.commit(state(&rows), LIST, &Unavailable);
    let view = list.rows[0].card.view.as_ref().unwrap();
    assert!(view.press(&other).is_none());
    assert!(next.select(&first, A).is_none());
    first.commit(
        State {
            selected: Some(B),
            ..state(&rows)
        },
        LIST,
        &Unavailable,
    );
    assert!(view.press(&first).is_none() && list.back(&first, true).is_none());
    other.unmount();
    assert!(next.select(&other, B).is_none());
    other.commit(state(&rows), LIST, &Unavailable);
    assert!(next.back(&other, true).is_none());
}

#[test]
fn payment_button_stays_present_but_silent_when_busy() {
    let rows = [BASE];
    let mut owner = Screen::default();
    for busy in [false, true] {
        let list = owner.commit(state(&rows), Context { busy, ..LIST }, &Unavailable);
        let card = &list.rows[0].card;
        assert!(!card.show_edit_action && card.edit.is_none() && !card.hide_swipe_actions);
        let Some(Marker::Button {
            label,
            icon,
            variant,
            press,
        }) = &card.marker
        else {
            panic!()
        };
        assert_eq!(
            (label.as_str(), *icon, *variant),
            ("Pay $2.67", "currencyIcon", "primary")
        );
        assert_eq!(press.guarded(), busy);
        for _ in 0..2 {
            match press.press(&owner) {
                Some(Intent::OpenPaymentScreen(item)) => {
                    assert!(!busy && std::ptr::eq(item, &rows[0]))
                }
                None => assert!(busy),
                _ => panic!(),
            }
        }
        owner.unmount();
        assert!(press.press(&owner).is_none());
    }
}

#[test]
fn status_is_uppercased_without_trimming_and_paid_wins() {
    for (mode, source) in [(Mode::InApp, "inApp"), (Mode::External, "external")] {
        for has_invoice in [false, true] {
            for status in [
                None,
                Some(""),
                Some(" paid "),
                Some("pAiD"),
                Some("CANCELLED"),
                Some("refunded"),
                Some("NO_PAYMENT"),
                Some("?"),
            ] {
                let items = [Expense {
                    source: Some(source),
                    status,
                    has_invoice,
                    ..BASE
                }];
                let v =
                    Screen::default().commit(state(&items), Context { mode, ..LIST }, &Unavailable);
                let m = &v.rows[0].card.marker;
                match status {
                    Some("pAiD") => assert!(matches!(
                        m,
                        Some(Marker::Paid {
                            text: "Paid",
                            checkbox: None
                        })
                    )),
                    Some("CANCELLED" | "refunded") => assert!(m.is_none()),
                    _ => assert_eq!(
                        matches!(m, Some(Marker::Button { .. })),
                        has_invoice && mode == Mode::InApp
                    ),
                }
            }
        }
    }
}

#[test]
fn label_maps_preserve_unknowns_and_visual_priority() {
    for (id, label, icon, bg, color) in [
        ("health", "Health", "medkit-outline", "blueSoft", "blueText"),
        (
            "admin",
            "Admin",
            "folder-open-outline",
            "avatarVioletBg",
            "avatarVioletInk",
        ),
        (
            "hygiene-maintenance",
            "Hygiene maintenance",
            "cut-outline",
            "pinkGlow",
            "pinkDeep",
        ),
        (
            "dietary-plans",
            "Dietary plans",
            "nutrition-outline",
            "avatarGreenBg",
            "avatarGreenInk",
        ),
        (
            "others",
            "Others",
            "pricetag-outline",
            "screen2",
            "inkMuted",
        ),
        (
            "food HEALTH",
            "food HEALTH",
            "medkit-outline",
            "blueSoft",
            "blueText",
        ),
        (
            "ADMIN food",
            "ADMIN food",
            "nutrition-outline",
            "avatarGreenBg",
            "avatarGreenInk",
        ),
        (
            "Nutrition",
            "Nutrition",
            "nutrition-outline",
            "avatarGreenBg",
            "avatarGreenInk",
        ),
    ] {
        let items = [Expense {
            category: Some(id),
            ..BASE
        }];
        let list = Screen::default().commit(state(&items), LIST, &Unavailable);
        let card = &list.rows[0].card;
        assert_eq!(
            card.meta.as_deref(),
            Some(format!("{label}  ·  Hospital").as_str())
        );
        assert_eq!(
            (
                card.visual.icon,
                card.visual.background,
                card.visual.color,
                card.icon_size
            ),
            (icon, bg, color, 18)
        );
    }
    for (id, label) in [
        ("hospital", "Hospital"),
        ("groomer", "Groomer"),
        ("boarder", "Boarder"),
        ("breeder", "Breeder"),
        ("shop", "Shop"),
        ("other", "Other"),
        ("odd", "odd"),
    ] {
        assert_eq!(visit_label(id), label);
    }
}

#[test]
fn metadata_trims_js_whitespace_and_omits_empty_segments() {
    for (category_label, visit_label, date, meta) in [
        (
            Some("\u{feff}  Label\u{a0}"),
            Some(" Visit "),
            date(1),
            Some("Label  ·  Visit  ·  7 Mar"),
        ),
        (Some("\u{85}"), Some(""), None, Some("\u{85}")),
        (None, None, None, None),
        (Some(" "), None, date(1), Some("7 Mar")),
        (
            None,
            Some("A"),
            Some(Date {
                day: 5,
                month: 0,
                millis: 0,
            }),
            Some("A"),
        ),
    ] {
        let card = CardProps {
            category_label,
            visit_label,
            date,
            ..props()
        }
        .render(&Unavailable);
        assert_eq!(card.meta.as_deref(), meta);
        assert_eq!(
            (card.title, card.lines, card.ellipsize),
            ("Tile", 1, "tail")
        );
    }
}

#[test]
fn interactive_paid_and_swipe_keep_individual_bindings() {
    let c = CardProps {
        hide_swipe: true,
        hide_edit: true,
        payment: Some(Payment::Paid { toggle: Some(9) }),
        ..props()
    }
    .render(&Unavailable);
    assert_eq!(
        (c.view, c.edit, c.opacity, c.role),
        (Some(3), Some(4), 0.85, "button")
    );
    assert_eq!(c.opacity.to_bits(), 0.85_f64.to_bits());
    assert_eq!(c.accessibility_label, "View expense: Tile");
    assert!(c.hide_swipe_actions && !c.show_edit_action);
    let Some(Marker::Paid {
        text,
        checkbox: Some(b),
    }) = c.marker
    else {
        panic!()
    };
    assert_eq!(
        (text, b.toggle, b.role, b.checked, b.opacity),
        ("Paid", 9, "checkbox", true, 0.8)
    );
    assert_eq!(b.opacity.to_bits(), 0.8_f64.to_bits());
    let c = CardProps {
        view: None,
        edit: None,
        payment: Some(Payment::Unpaid { cta: None }),
        ..props()
    }
    .render(&Unavailable);
    assert_eq!(c.opacity, 1.);
    assert!(c.show_edit_action && !c.hide_swipe_actions && c.marker.is_none());
}

#[test]
fn exact_currency_codes_use_intl_and_only_nbsp_is_replaced() {
    struct Host;
    impl Formatter for Host {
        fn currency(&self, n: f64, c: Currency) -> Option<String> {
            assert_eq!(n.to_bits(), (-0.0f64).to_bits());
            Some(
                match c {
                    Currency::Usd => "A\u{a0}B\u{a0}C",
                    Currency::Eur => "D\u{202f}E",
                }
                .into(),
            )
        }
    }
    for (currency, expected) in [
        (Code::Missing, "A B C"),
        (Code::Null, "$0"),
        (Code::Value("USD"), "A B C"),
        (Code::Value("EUR"), "D\u{202f}E"),
        (Code::Value("eur"), "€0"),
        (Code::Value(""), "$0"),
    ] {
        let c = CardProps {
            currency,
            amount: -0.,
            ..props()
        }
        .render(&Host);
        assert_eq!(c.amount, expected);
    }
}

#[test]
fn fixed_digits_follow_binary_midpoints_and_custom_cta_is_truthy() {
    for (amount, display, button) in [
        (2.675, "3", "2.67"),
        (-2.5, "-3", "-2.50"),
        (-0.125, "-0", "-0.13"),
        (0.005, "0", "0.01"),
        (-0.0, "0", "0.00"),
        (-0.0001, "-0", "-0.00"),
        (1e20, "100000000000000000000", "100000000000000000000.00"),
        (1e21, "1e+21", "1e+21"),
        (f64::NAN, "NaN", "NaN"),
        (f64::INFINITY, "Infinity", "Infinity"),
        (f64::NEG_INFINITY, "-Infinity", "-Infinity"),
    ] {
        let c = CardProps {
            amount,
            currency: Code::Value("EUR"),
            payment: Some(Payment::Unpaid {
                cta: Some((8, Some(""))),
            }),
            ..props()
        }
        .render(&Unavailable);
        assert_eq!(c.amount, format!("€{display}"));
        let Some(Marker::Button {
            label, press: 8, ..
        }) = c.marker
        else {
            panic!()
        };
        assert_eq!(label, format!("Pay €{button}"));
    }
    for text in [" ", "Custom"] {
        let c = CardProps {
            payment: Some(Payment::Unpaid {
                cta: Some((9, Some(text))),
            }),
            ..props()
        }
        .render(&Unavailable);
        let Some(Marker::Button {
            label, press: 9, ..
        }) = c.marker
        else {
            panic!()
        };
        assert_eq!(label, format!("Pay {text}"));
    }
}

#[test]
fn mixed_date_runs_match_the_node_selector_and_preserve_every_row() {
    // Rank zero represents invalid dates. This 65-row fixture crosses a
    // merge boundary where the original selector moves row 44 ahead of 0.
    let ranks = b"21121111002111233100101101111130111211212201332100000121101221112";
    let items = ranks.map(|v| Expense {
        date: if v == b'0' { None } else { date(i64::from(v)) },
        ..BASE
    });
    let ordered = state(&items).expenses();
    for (i, index) in [15, 16, 30, 44, 0, 3, 10, 14].into_iter().enumerate() {
        assert!(std::ptr::eq(ordered[i], &items[index]));
    }

    // A streak across the merge boundary changes probe order. Check the
    // complete original index sequence, not just preservation of the rows.
    let streak = b"1121000311000211302232012011103111200300010330231020013130230021";
    let rows = streak.map(|v| Expense {
        date: if v == b'0' { None } else { date(i64::from(v)) },
        ..BASE
    });
    let expected = [
        7, 16, 20, 37, 2, 18, 24, 34, 0, 1, 3, 4, 5, 6, 8, 9, 10, 11, 12, 13, 19, 21, 14, 15, 17,
        22, 23, 25, 30, 26, 27, 28, 29, 31, 32, 33, 35, 36, 38, 39, 40, 44, 41, 42, 43, 45, 47, 54,
        56, 46, 50, 48, 49, 51, 52, 59, 58, 53, 55, 57, 60, 61, 62, 63,
    ];
    let sorted = state(&rows).expenses();
    assert_eq!(sorted.len(), expected.len());
    for (row, index) in sorted.into_iter().zip(expected) {
        assert!(std::ptr::eq(row, &rows[index]));
    }

    // Exercise both merge directions, ties, long streaks and uneven runs.
    let mut uneven: Vec<_> = [40, 32, 55]
        .into_iter()
        .flat_map(|len| (1..=len).rev())
        .map(|n| Expense {
            date: date(n),
            ..BASE
        })
        .collect();
    uneven.push(BASE);
    let joined = state(&uneven).expenses();
    assert_eq!(joined.len(), 128);
    assert!(std::ptr::eq(joined[0], &uneven[72]));
    assert!(joined[127].date.is_none());
    assert!(
        joined[..127]
            .windows(2)
            .all(|p| p[0].date.unwrap().millis >= p[1].date.unwrap().millis)
    );

    let mut seed = 31u32;
    for len in [63, 64, 65, 127, 128, 255, 512] {
        for spacing in [3, 7, 23] {
            for _ in 0..12 {
                let rows: Vec<_> = (0..len)
                    .map(|i| {
                        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                        Expense {
                            amount: i as f64,
                            date: if seed.is_multiple_of(spacing) {
                                None
                            } else {
                                date(i64::from(seed % 17))
                            },
                            ..BASE
                        }
                    })
                    .collect();
                let mut indices: Vec<_> = state(&rows)
                    .expenses()
                    .into_iter()
                    .map(|e| e.amount as usize)
                    .collect();
                indices.sort_unstable();
                assert!(indices.into_iter().eq(0..len));
            }
        }
    }
}

#[test]
fn mobile_missing_date_order_applies_before_filtering_the_recent_section() {
    let rows = [
        Expense {
            id: ExpenseId("a"),
            date: date(0),
            ..BASE
        },
        Expense {
            id: ExpenseId("b"),
            date: date(1),
            ..BASE
        },
        Expense {
            id: ExpenseId("c"),
            source: Some("external"),
            ..BASE
        },
        Expense {
            id: ExpenseId("d"),
            date: date(1),
            ..BASE
        },
    ];
    let mobile = State {
        items: &rows,
        selected: Some(A),
        ..State::default()
    };
    assert_eq!(ids(mobile.expenses()), "bacd");
    assert_eq!(ids(mobile.recent(Mode::InApp, None)), "ba");
    assert_eq!(ids(state(&rows).recent(Mode::InApp, None)), "bd");
    let list = Screen::default().commit(mobile, LIST, &Unavailable);
    assert!(list.rows.iter().map(|r| r.item.id.0).eq(["b", "a", "d"]));
}

#[test]
fn mobile_partitions_preserve_missing_dates_and_ties_in_both_halves() {
    let ranks = b"1121000311000211302232012011103111200300010330231020013130230021";
    let rows = ranks.map(|digit| Expense {
        date: if digit == b'0' {
            None
        } else {
            date(i64::from(digit))
        },
        ..BASE
    });
    let expected = [
        4, 5, 6, 7, 10, 11, 12, 16, 17, 20, 30, 37, 43, 44, 47, 54, 56, 59, 2, 13, 18, 19, 21, 24,
        34, 46, 50, 58, 62, 0, 1, 3, 8, 9, 14, 15, 22, 23, 25, 26, 27, 28, 29, 31, 32, 33, 35, 36,
        38, 39, 40, 41, 42, 45, 48, 49, 51, 52, 53, 55, 57, 60, 61, 63,
    ];
    let ordered = State {
        items: &rows,
        selected: Some(A),
        ..State::default()
    }
    .expenses();
    assert_eq!(ordered.len(), expected.len());
    for (row, index) in ordered.into_iter().zip(expected) {
        assert!(std::ptr::eq(row, &rows[index]));
    }
}
