use std::cell::Cell;
use yc_mobile::expense_home::*;
use yc_mobile::expense_list::{
    self as list, Code, Companion, Currency, Date, Expense, ExpenseId, Formatter, Marker, Mode,
    Refresh, State, Summary, Trigger,
};

const A: Companion<'static> = Companion("a");
const B: Companion<'static> = Companion("b");
const ROW: Expense<'static> = Expense {
    id: ExpenseId("x"),
    companion: A,
    title: "Tile",
    category: Some("health"),
    visit_type: Some("shop"),
    date: None,
    amount: 2.675,
    currency: Code::Value("USD"),
    source: Some("inApp"),
    status: Some("UNPAID"),
    has_invoice: true,
};
const EXTERNAL: Expense<'static> = Expense {
    id: ExpenseId("y"),
    source: Some("external"),
    ..ROW
};
const FAILURE: Load<'static> = Load {
    companion: A,
    failure: Some("x"),
    last_loaded_at: Some(0.),
};

#[derive(Default)]
struct Host(Cell<usize>);
impl Formatter for Host {
    fn currency(&self, _: f64, _: Currency) -> Option<String> {
        self.0.set(self.0.get() + 1);
        Some("formatted".into())
    }
}
fn input<'a>(items: &'a [Expense<'a>]) -> Input<'a> {
    Input {
        state: State {
            selected: Some(A),
            companions: &[A, B],
            items,
            user_currency: Some("EUR"),
            ..State::default()
        },
        focused: true,
        ..Input::default()
    }
}

fn commit<'a>(owner: &mut Dashboard, data: Input<'a>) -> Commit<'a> {
    owner.commit(data, &Host::default())
}

fn content<'v, 'a>(view: &'v View<'a>) -> &'v Content<'a> {
    let Body::Content(c) = &view.body else {
        panic!("expected expense sections")
    };
    c
}

#[test]
fn no_companions_renders_null_but_keeps_effects_live() {
    let mut owner = Dashboard::default();
    let mut s = input(&[ROW]);
    s.state.companions = &[];
    let host = Host::default();
    let c = owner.commit(s, &host);
    assert!(c.view.is_none() && c.phase == Phase::Ready);
    assert!(matches!(
        c.effect,
        Some(Effect::Refresh(Refresh {
            companion: A,
            trigger: Trigger::Focus
        }))
    ));
    assert_eq!(host.0.get(), 0);
    s.state.selected = None;
    let c = owner.commit(s, &host);
    assert!(c.view.is_none() && c.effect.is_none());
}

#[test]
fn default_selection_follows_array_identity_before_host_feedback() {
    let mut d = Dashboard::default();
    let mut s = input(&[ROW]);
    s.state.selected = None;
    s.state.companions = &[B, A];
    let c = commit(&mut d, s);
    assert!(matches!(c.effect, Some(Effect::SelectFirst(B))));
    assert!(matches!(c.view.unwrap().body, Body::Loading { .. }));
    assert!(commit(&mut d, s).effect.is_none());
    s.companions_identity = 1;
    assert!(matches!(
        commit(&mut d, s).effect,
        Some(Effect::SelectFirst(B))
    ));
    s.dispatch = 7;
    assert!(matches!(
        commit(&mut d, s).effect,
        Some(Effect::SelectFirst(B))
    ));
    s.state.selected = Some(Companion(""));
    assert!(matches!(
        commit(&mut d, s).effect,
        Some(Effect::SelectFirst(B))
    ));
    s.state.selected = Some(B);
    assert!(matches!(
        commit(&mut d, s).effect,
        Some(Effect::Refresh(Refresh { companion: B, .. }))
    ));
}

#[test]
fn refresh_tracks_focus_hydration_currency_and_hook_identity() {
    let mut d = Dashboard::default();
    let mut s = input(&[]);
    let mut apply = |s| {
        commit(&mut d, s).effect.map(|e| match e {
            Effect::Refresh(r) => r.trigger,
            Effect::SelectFirst(_) => panic!(),
        })
    };
    s.focused = false;
    assert!(apply(s).is_none());
    s.focused = true;
    assert!(apply(s) == Some(Trigger::Focus));
    s.state.user_currency = Some("USD");
    assert!(apply(s).is_none());
    s.navigation = 7;
    assert!(apply(s) == Some(Trigger::Focus));
    s.state.hydrated = &[A];
    assert!(apply(s) == Some(Trigger::HydratedEffect));
    s.focused = false;
    s.loading = true;
    assert!(apply(s).is_none());
    s.state.user_currency = Some("");
    assert!(apply(s) == Some(Trigger::HydratedEffect));
    s.focused = true;
    s.navigation += 1;
    assert!(apply(s).is_none());
    s.dispatch += 1;
    assert!(apply(s) == Some(Trigger::HydratedEffect));
}

#[test]
fn cold_shell_keeps_selector_header_and_no_summary() {
    let mut d = Dashboard::default();
    let v = commit(&mut d, input(&[])).view.unwrap();
    assert!(matches!(
        v.body,
        Body::Loading {
            test_id: "expenses-loading"
        }
    ));
    assert!(!v.overlay && !v.glass && !v.show_vertical_indicator && v.show_back);
    assert_eq!((v.title, v.right_icon), ("Expenses", "addIconDark"));
    let picker = v.selector.as_ref().unwrap();
    assert!(picker.selected == Some(A) && picker.companions == [A, B] && !picker.show_add);
    assert_eq!(
        (picker.required_permission, picker.permission_label),
        ("expenses", "expenses")
    );
    assert!(matches!(
        v.press(&d, Control::Select(B)),
        Some(Intent::Shared(list::Intent::Select(B)))
    ));
    assert!(v.press(&d, Control::Back { can_go_back: false }).is_none());
    assert!(matches!(
        v.press(&d, Control::Back { can_go_back: true }),
        Some(Intent::Shared(list::Intent::Back))
    ));
    assert!(matches!(
        v.press(&d, Control::HeaderAdd),
        Some(Intent::AddExpense)
    ));
    for control in [
        Control::Yearly,
        Control::ViewMore(Mode::External),
        Control::Retry,
        Control::AddFirst,
    ] {
        assert!(v.press(&d, control).is_none());
    }
}

#[test]
fn failure_outranks_loading_and_retry_stays_with_selected_companion() {
    let mut d = Dashboard::default();
    let mut s = input(&[]);
    s.state.hydrated = &[A];
    s.loading = true;
    s.loads = &[FAILURE];
    let c = commit(&mut d, s);
    assert!(c.phase == Phase::Error && c.needs_render);
    let v = c.view.unwrap();
    assert!(
        v.overlay
            && matches!(
                v.body,
                Body::Error {
                    test_id: "expenses-load-error"
                }
            )
    );
    assert!(matches!(
        v.press(&d, Control::Select(B)),
        Some(Intent::Shared(list::Intent::Select(B)))
    ));
    assert!(matches!(
        v.press(&d, Control::Retry),
        Some(Intent::Retry(A))
    ));
    let c = commit(&mut d, s);
    assert!(c.effect.is_none() && matches!(c.view.unwrap().body, Body::Error { .. }));
    s.state.selected = Some(B);
    let v2 = commit(&mut d, s).view.unwrap();
    assert!(matches!(v2.body, Body::Loading { .. }) && v2.overlay);
    assert!(v.press(&d, Control::Retry).is_none() && v2.press(&d, Control::Retry).is_none());
}

#[test]
fn empty_state_is_post_commit_and_has_only_its_own_actions() {
    let mut d = Dashboard::default();
    let mut s = input(&[]);
    s.state.hydrated = &[A];
    let one = commit(&mut d, s);
    assert!(one.phase == Phase::Empty && one.empty_update == Some(true) && one.needs_render);
    let first = one.view.unwrap();
    assert!(first.selector.is_some());
    let sections = &content(&first).sections;
    assert_eq!(sections[0].empty, Some("No in-app expenses yet"));
    assert_eq!(sections[1].empty, Some("No external expenses yet"));
    let two = commit(&mut d, s);
    assert!(!two.needs_render && two.empty_update.is_none() && two.effect.is_none());
    let v = two.view.unwrap();
    let Body::Empty(e) = &v.body else { panic!() };
    assert_eq!(
        (e.test_id, e.title, e.action_label),
        ("expenses-empty", "No expenses yet", "Add first expense")
    );
    assert_eq!(
        e.description,
        "Vet bills, food and insurance will add up here, so the year's spend is a number, not a shoebox."
    );
    assert_eq!(
        (e.icon.name, e.icon.size, e.icon.color),
        ("wallet-outline", 42, "blueText")
    );
    assert_eq!(
        (e.action_icon.name, e.action_icon.size, e.action_icon.color),
        ("add", 18, "ctaText")
    );
    assert!(v.selector.is_none() && v.press(&d, Control::Select(A)).is_none());
    assert!(matches!(
        v.press(&d, Control::AddFirst),
        Some(Intent::AddExpense)
    ));
    assert!(matches!(
        v.press(&d, Control::HeaderAdd),
        Some(Intent::AddExpense)
    ));
    assert!(v.press(&d, Control::Yearly).is_none());
    s.state.items = &[ROW];
    let next = commit(&mut d, s);
    assert!(next.phase == Phase::Ready && next.needs_render && next.empty_update == Some(false));
    assert!(matches!(next.view.unwrap().body, Body::Empty(_)));
    assert!(matches!(
        commit(&mut d, s).view.unwrap().body,
        Body::Content(_)
    ));
}

#[test]
fn stale_rows_survive_refresh_and_keep_exact_last_loaded_time() {
    let mut d = Dashboard::default();
    for time in [None, Some(0.), Some(45.75)] {
        let loads = [
            Load {
                companion: B,
                last_loaded_at: Some(7.),
                ..FAILURE
            },
            Load {
                last_loaded_at: time,
                ..FAILURE
            },
        ];
        let mut s = input(&[ROW]);
        s.loads = &loads;
        s.loading = true;
        let c = commit(&mut d, s);
        assert!(c.phase == Phase::Ready);
        let v = c.view.unwrap();
        let data = content(&v);
        let banner = data.stale.as_ref().unwrap();
        assert_eq!(
            (banner.test_id, banner.last_loaded_at),
            ("expenses-stale-banner", time)
        );
        assert!(v.overlay && data.sections[0].rows.len() == 1);
        assert!(matches!(
            v.press(&d, Control::Retry),
            Some(Intent::Retry(A))
        ));
    }
}

#[test]
fn collection_keys_and_failure_truthiness_match_selectors() {
    let mut d = Dashboard::default();
    for id in ["__proto__", "prototype", "constructor", "", "normal"] {
        let selected = Companion(id);
        for failure in [None, Some(""), Some(" ")] {
            let loads = [Load {
                companion: selected,
                failure,
                ..FAILURE
            }];
            let mut s = input(&[]);
            s.state.selected = Some(selected);
            s.loads = &loads;
            let c = commit(&mut d, s);
            assert_eq!(
                c.phase == Phase::Error,
                id == "normal" && failure == Some(" ")
            );
        }
    }
}

#[test]
fn summary_is_scoped_accessible_and_always_opens_in_app() {
    let mut d = Dashboard::default();
    let mut s = input(&[
        EXTERNAL,
        Expense {
            companion: B,
            ..ROW
        },
    ]);
    s.state.summaries = &[
        Summary {
            companion: A,
            total: Some(13.),
            currency: Some(""),
        },
        Summary {
            companion: B,
            total: None,
            currency: None,
        },
    ];
    for (id, total, code, symbol) in [(A, 13., "", "$"), (B, 0., "EUR", "€")] {
        s.state.selected = Some(id);
        let v = commit(&mut d, s).view.unwrap();
        let year = &content(&v).yearly;
        assert!(year.disable_swipe);
        assert_eq!(year.opacity.to_bits(), 0.85_f64.to_bits());
        assert_eq!(
            (year.role, year.accessibility_label, year.opacity),
            ("button", "View yearly spend summary", 0.85)
        );
        assert_eq!(
            (
                year.props.label,
                year.props.amount,
                year.props.currency,
                year.props.symbol
            ),
            ("Yearly spend summary", total, Some(code), symbol)
        );
        assert!(matches!(
            v.press(&d, Control::Yearly),
            Some(Intent::ExpensesList(Mode::InApp))
        ));
        assert!(v.press(&d, Control::Retry).is_none());
        for mode in [Mode::InApp, Mode::External] {
            let action = v.press(&d, Control::ViewMore(mode));
            if (id == A) == (mode == Mode::External) {
                assert!(matches!(action,Some(Intent::ExpensesList(m)) if m==mode));
            } else {
                assert!(action.is_none());
            }
        }
    }
}

#[test]
fn recent_sections_limit_after_scoping_and_keep_ties_in_order() {
    let rows = [
        ("a", 1, ROW),
        ("b", 3, EXTERNAL),
        ("c", 2, ROW),
        ("d", 2, ROW),
        ("e", 5, EXTERNAL),
        ("f", 2, EXTERNAL),
        (
            "g",
            7,
            Expense {
                companion: B,
                ..ROW
            },
        ),
        (
            "h",
            6,
            Expense {
                source: Some("?"),
                ..ROW
            },
        ),
    ]
    .map(|(id, millis, base)| Expense {
        id: ExpenseId(id),
        date: Some(Date {
            millis,
            day: 1,
            month: 7,
        }),
        ..base
    });
    let host = Host::default();
    let mut d = Dashboard::default();
    let v = d.commit(input(&rows), &host).view.unwrap();
    let [app, ext] = &content(&v).sections;
    assert_eq!(host.0.get(), 4);
    assert_eq!(
        (app.title, ext.title),
        ("Recent in-app expenses", "Recent external expenses")
    );
    for (sec, keys) in [(app, ["c", "d"]), (ext, ["e", "b"])] {
        assert!(sec.empty.is_none() && sec.show_view_more());
        assert_eq!(
            sec.rows.iter().map(|r| r.item.id.0).collect::<Vec<_>>(),
            keys
        );
    }
    let card = &app.rows[0].card;
    assert_eq!(card.meta.as_deref(), Some("Health  ·  Shop  ·  1 Jul"));
    assert_eq!(
        (card.amount.as_str(), card.accessibility_label.as_str()),
        ("formatted", "View expense: Tile")
    );
    assert!(!card.show_edit_action && card.edit.is_none());
}

#[test]
fn external_always_shows_a_static_paid_marker_and_edit() {
    let mut d = Dashboard::default();
    for status in [None, Some("UNPAID"), Some("REFUNDED"), Some("paid")] {
        let items = [Expense { status, ..EXTERNAL }];
        let v = commit(&mut d, input(&items)).view.unwrap();
        let card = &content(&v).sections[1].rows[0].card;
        assert!(matches!(
            card.marker,
            Some(Marker::Paid {
                text: "Paid",
                checkbox: None
            })
        ));
        assert!(card.show_edit_action && !card.hide_swipe_actions);
        assert!(matches!(
            d.press_row(card.edit.as_ref().unwrap()),
            Some(Intent::Shared(list::Intent::EditExpense(ExpenseId("y"))))
        ));
        assert!(matches!(
            d.press_row(card.view.as_ref().unwrap()),
            Some(Intent::Shared(list::Intent::ExpensePreview(ExpenseId("y"))))
        ));
    }
}

#[test]
fn guarded_payment_is_visible_and_overlay_is_independent_of_loading() {
    let mut d = Dashboard::default();
    let rows = [ROW];
    for busy in [false, true] {
        let mut s = input(&rows);
        s.processing_payment = busy;
        let v = commit(&mut d, s).view.unwrap();
        assert_eq!(v.overlay, busy);
        let card = &content(&v).sections[0].rows[0].card;
        let Some(Marker::Button { label, press, .. }) = &card.marker else {
            panic!()
        };
        assert_eq!(label, "Pay $2.67");
        assert_eq!(press.guarded(), busy);
        if busy {
            assert!(d.press_row(press).is_none());
        } else {
            assert!(
                matches!(d.press_row(press),Some(Intent::Shared(list::Intent::OpenPaymentScreen(item))) if std::ptr::eq(item,&rows[0]))
            );
        }
    }
    let s = input(&[
        Expense {
            has_invoice: false,
            ..ROW
        },
        Expense {
            status: Some("Paid"),
            ..ROW
        },
    ]);
    let v = commit(&mut d, s).view.unwrap();
    let rows = &content(&v).sections[0].rows;
    assert!(rows[0].card.marker.is_none());
    assert!(matches!(
        rows[1].card.marker,
        Some(Marker::Paid { checkbox: None, .. })
    ));
}

#[test]
fn stale_callbacks_are_inert_across_replacement_other_owners_and_unmount() {
    let mut d = Dashboard::default();
    let mut s = input(&[
        ROW,
        EXTERNAL,
        Expense {
            companion: B,
            ..ROW
        },
    ]);
    s.loads = &[FAILURE];
    let a = commit(&mut d, s).view.unwrap();
    let c = content(&a);
    let Some(Marker::Button { press, .. }) = &c.sections[0].rows[0].card.marker else {
        panic!()
    };
    let edit = c.sections[1].rows[0].card.edit.as_ref().unwrap();
    let mut other = Dashboard::default();
    let _ = commit(&mut other, s);
    assert!(a.press(&other, Control::HeaderAdd).is_none() && other.press_row(press).is_none());
    s.state.selected = Some(B);
    let b = commit(&mut d, s).view.unwrap();
    assert!(content(&b).stale.is_none());
    assert!(
        a.press(&d, Control::Retry).is_none()
            && d.press_row(press).is_none()
            && d.press_row(edit).is_none()
    );
    let latest = content(&b).sections[0].rows[0].card.view.as_ref().unwrap();
    assert!(d.press_row(latest).is_some());
    let redraw = commit(&mut d, s).view.unwrap();
    assert!(d.press_row(latest).is_none());
    assert!(b.press(&d, Control::HeaderAdd).is_none());
    let bound = content(&redraw).sections[0].rows[0]
        .card
        .view
        .as_ref()
        .unwrap();
    assert!(d.press_row(bound).is_some());
    d.unmount();
    assert!(redraw.press(&d, Control::HeaderAdd).is_none() && d.press_row(bound).is_none());
    let same = commit(&mut d, s);
    assert!(same.empty_update == Some(false) && same.effect.is_some());
    assert!(d.press_row(bound).is_none());
    s.state.selected = Some(A);
    let remount = commit(&mut d, s);
    assert!(remount.effect.is_some() && remount.empty_update == Some(false));
    assert!(d.press_row(press).is_none() && a.press(&d, Control::Yearly).is_none());
}
