use yc_mobile::home_startup::{self as home, Action::*, Effect::*, Id::*, *};

fn sample() -> Input {
    Input {
        user: Some(Session {
            reference: 1,
            id: Key(2),
            parent: Key(3),
        }),
        auth_parent: Key(4),
        companions: vec![Key(5)],
        selected: Key(5),
        currency: Key(6),
        appointments_visible: true,
        expenses_visible: true,
        ..Input::default()
    }
}

fn arm(f: &Frame) -> Ticket {
    f.effects
        .iter()
        .find_map(|e| match e {
            Arm(t, 12_000) => Some(t.clone()),
            _ => None,
        })
        .expect("missing loader deadline")
}

fn load(f: &Frame) -> Ticket {
    f.effects
        .iter()
        .find_map(|e| match e {
            Dispatch(_, Companions(_, Some(t))) => Some(t.clone()),
            _ => None,
        })
        .expect("missing continuation")
}

#[test]
fn fallback_order_and_three_selections() {
    let mut h = Home::default();
    let mut i = sample();
    i.focused = true;
    i.companions = vec![Null, Key(8)];
    i.first_legacy_id = Key(9);
    i.first_identifier = Key(7);
    i.selected = Undefined;
    let f = h.commit(i.clone());
    assert!(
        f.effects
            == [
                Dispatch(0, Select(9)),
                ResetQuery(0),
                ClearResults(0),
                Dispatch(0, Tasks(9)),
                Dispatch(0, Companions(3, Some(load(&f)))),
                Dispatch(0, ParentAccess(4, vec![Null, Key(8)])),
                Dispatch(0, Select(9)),
                Dispatch(0, Select(9)),
                Dispatch(0, Appointments(9)),
                Dispatch(0, DefaultNotifications),
                Dispatch(0, DefaultNotifications),
                Show(0),
                Arm(arm(&f), 12_000)
            ]
    );
    assert!(h.commit(i.clone()).effects.is_empty());
    i.list_reference += 1;
    assert!(h.commit(i.clone()).effects == [Dispatch(0, Select(9)), Dispatch(0, Select(9))]);
    i.first_legacy_id = Undefined;
    i.list_reference += 1;
    assert!(i.target() == Key(7));
    assert!(h.commit(i).effects.contains(&Dispatch(0, Appointments(7))));
}

#[test]
fn empty_values_stop_nullish_fallback_but_are_falsy() {
    let mut h = Home::default();
    let mut i = Input {
        companions: vec![Key(8)],
        selected: Empty,
        ..Input::default()
    };
    assert!(i.target() == Empty);
    assert!(
        h.commit(i.clone()).effects == [Dispatch(0, Select(8)), Dispatch(0, Select(8)), Hide(0)]
    );
    i.selected = Null;
    i.list_reference += 1;
    i.companions = vec![Empty];
    i.first_legacy_id = Key(9);
    assert!(i.target() == Empty);
    assert!(h.commit(i.clone()).effects.is_empty());
    i.user = Some(Session {
        reference: 1,
        id: Key(1),
        parent: Empty,
    });
    i.notifications.hydrated = true;
    let f = h.commit(i);
    assert!(f.started && f.complete && !f.ready && h.loading());
}

#[test]
fn selected_mount_order_and_next_render_marks() {
    let mut h = Home::default();
    let mut i = sample();
    i.focused = true;
    let f = h.commit(i.clone());
    assert!(
        f.effects
            == [
                Dispatch(0, ExpenseSummary(5)),
                ResetQuery(0),
                ClearResults(0),
                Dispatch(0, Tasks(5)),
                Dispatch(0, Companions(3, Some(load(&f)))),
                Dispatch(0, ParentAccess(4, vec![Key(5)])),
                Dispatch(0, Appointments(5)),
                Dispatch(0, Hospitals(5)),
                Dispatch(0, DefaultNotifications),
                Dispatch(0, DefaultNotifications),
                Dispatch(0, ExpenseSummary(5)),
                Show(0),
                Arm(arm(&f), 12_000)
            ]
    );
    assert!(f.marks == Marks::default() && !f.started && f.complete && !f.ready);
    let after_effects = h.marks();
    assert!(after_effects != f.marks);
    let next = h.commit(i);
    assert!(next.marks == after_effects);
    assert!(
        next.marks
            == Marks {
                companions: true,
                appointments: true,
                expenses: true,
                access: true,
                hospitals: true,
                notifications: true
            }
    );
    assert!(next.started && !next.complete && !next.ready && next.effects.is_empty());
}

#[test]
fn six_marked_requests_wait_individually_then_settle_without_tasks() {
    for k in 0..6 {
        let mut h = Home::default();
        let mut i = sample();
        i.notifications.failed = true;
        i.appointments.hydrated = true;
        i.expenses.failed = true;
        i.companions_loading = k == 0;
        i.access_loading = k == 1;
        i.notifications.loading = k == 2;
        i.appointments.loading = k == 3;
        i.expenses.loading = k == 4;
        i.hospitals_loading = k == 5;
        let timer = arm(&h.commit(i.clone()));
        let f = h.commit(i.clone());
        assert!(f.started && !f.complete && !f.ready && h.loading());
        i.companions_loading = false;
        i.access_loading = false;
        i.notifications.loading = false;
        i.appointments.loading = false;
        i.expenses.loading = false;
        i.hospitals_loading = false;
        let f = h.commit(i.clone());
        assert!(f.ready && !h.loading() && !i.tasks_hydrated);
        assert!(f.effects == [Cancel(timer), Hide(0)]);
        i.access_loading = true;
        assert!(h.commit(i).effects == [Hide(0)]);
    }
}

#[test]
fn unmarked_cache_and_lost_target() {
    let mut h = Home::default();
    let mut i = sample();
    i.notifications.hydrated = true;
    i.notifications.loading = true;
    i.expenses.hydrated = true;
    i.expenses.loading = true;
    i.summary_reference = Key(7);
    h.commit(i.clone());
    let f = h.commit(i.clone());
    assert!(f.started && !f.complete && !f.marks.expenses && !f.marks.notifications);
    i.selected = Null;
    i.companions.clear();
    i.list_reference += 1;
    let f = h.commit(i);
    assert!(f.marks.appointments && f.ready);
}

#[test]
fn access_ref_survives_empty_and_ignores_equal_counts() {
    let mut h = Home::default();
    let mut i = sample();
    h.commit(i.clone());
    for ids in [vec![], vec![Key(8)]] {
        i.list_reference += 1;
        i.companions = ids;
        assert!(
            !h.commit(i.clone())
                .effects
                .iter()
                .any(|e| matches!(e, Dispatch(_, ParentAccess(..))))
        );
    }
    i.companions.push(Undefined);
    i.list_reference += 1;
    assert!(h.commit(i.clone()).effects == [Dispatch(0, ParentAccess(4, i.companions.clone()))]);
    i.auth_parent = Key(9);
    assert!(h.commit(i.clone()).effects == [Dispatch(0, ParentAccess(9, i.companions))]);
}

#[test]
fn currency_defers_until_hydration_and_summary_identity_matters() {
    let mut h = Home::default();
    let mut i = sample();
    h.commit(i.clone());
    i.currency = Key(8);
    assert!(h.commit(i.clone()).effects.is_empty());
    i.expenses.hydrated = true;
    let fetch = || Dispatch(0, ExpenseSummary(5));
    assert!(h.commit(i.clone()).effects == [fetch(), fetch()]);
    assert!(h.commit(i.clone()).effects.is_empty());
    i.summary_reference = Null;
    assert!(h.commit(i.clone()).effects == [fetch()]);
    i.summary_reference = Key(9);
    assert!(h.commit(i.clone()).effects.is_empty());
    i.currency = Key(10);
    assert!(h.commit(i.clone()).effects == [fetch()]);
    assert!(h.commit(i.clone()).effects.is_empty());
    i.expenses.hydrated = false;
    assert!(h.commit(i.clone()).effects == [fetch()]);
    i.summary_reference = Key(10);
    assert!(h.commit(i.clone()).effects == [fetch()]);
    // Hydration re-evaluates the currency effect. The previous refresh
    // already recorded this currency, so there is no second request.
    i.expenses.hydrated = true;
    assert!(h.commit(i).effects.is_empty());
}

#[test]
fn focus_listeners_rebind_only_their_dependencies() {
    let mut h = Home::default();
    let mut i = sample();
    let f = h.commit(i.clone());
    assert!(
        h.focus(&f, true)
            == [
                ResetQuery(0),
                ClearResults(0),
                Dispatch(0, Tasks(5)),
                Dispatch(0, DefaultNotifications),
                Dispatch(0, ExpenseSummary(5))
            ]
    );
    assert!(h.focus(&f, true).is_empty());
    i.focused = true;
    assert!(h.commit(i.clone()).effects.is_empty());
    i.tasks_hydrated = true;
    let f = h.commit(i.clone());
    assert!(f.effects == [ResetQuery(0), ClearResults(0)]);
    assert!(h.focus(&f, false).is_empty());
    assert!(
        h.focus(&f, true)
            == [
                Dispatch(0, DefaultNotifications),
                Dispatch(0, ExpenseSummary(5)),
                ResetQuery(0),
                ClearResults(0)
            ]
    );
    i.bindings.clear_results = 9;
    assert!(h.commit(i.clone()).effects == [ResetQuery(0), ClearResults(9)]);
    i.user.as_mut().unwrap().reference += 1;
    assert!(
        h.commit(i).effects
            == [
                Dispatch(0, DefaultNotifications),
                Dispatch(0, DefaultNotifications)
            ]
    );
}

#[test]
fn session_presence_is_distinct_from_activation_and_both_parents() {
    let mut h = Home::default();
    let mut i = sample();
    i.user = None;
    i.selected = Null;
    i.companions[0] = Null;
    assert!(h.commit(i.clone()).effects == [Dispatch(0, ParentAccess(4, vec![Null])), Hide(0)]);
    i.user = Some(Session {
        reference: 1,
        id: Empty,
        parent: Key(2),
    });
    let f = h.commit(i.clone());
    assert!(!f.started && !h.loading());
    assert!(
        f.effects
            == [
                Dispatch(0, Companions(2, Some(load(&f)))),
                Dispatch(0, DefaultNotifications)
            ]
    );
    i.user = Some(Session {
        reference: 2,
        id: Key(1),
        parent: Key(2),
    });
    let f = h.commit(i);
    assert!(
        f.effects
            == [
                Dispatch(0, DefaultNotifications),
                Show(0),
                Arm(arm(&f), 12_000)
            ]
    );
}

#[test]
fn dispatch_continuations_are_independent_and_one_shot() {
    let mut h = Home::default();
    let mut i = sample();
    let a = load(&h.commit(i.clone()));
    i.bindings.dispatch = 8;
    let b = load(&h.commit(i.clone()));
    i.user = Some(Session {
        reference: 8,
        id: Key(2),
        parent: Key(7),
    });
    let c = load(&h.commit(i));
    assert!(h.dispatched(&b, true) == Some(Dispatch(8, InitializeMockData)));
    assert!(h.dispatched(&c, false).is_none());
    assert!(h.dispatched(&c, true).is_none());
    assert!(h.dispatched(&a, true) == Some(Dispatch(0, InitializeMockData)));
    assert!(h.dispatched(&a, true).is_none());
}

#[test]
fn deadline_is_inclusive_and_never_automatically_retries() {
    let mut h = Home::default();
    let mut i = sample();
    let t = arm(&h.commit(i.clone()));
    assert!(h.timeout(&t, 11_999).is_none() && h.loading());
    assert!(h.commit(i.clone()).effects.is_empty());
    assert!(h.timeout(&t, 12_000) == Some(Hide(0)) && !h.loading());
    assert!(h.timeout(&t, 12_001).is_none());
    i.bindings.show = 4;
    assert!(h.commit(i).effects == [Cancel(t), Hide(0)]);
    assert!(h.unmount() == [Hide(0)] && h.unmount().is_empty());
}

#[test]
fn loader_cleanup_precedes_new_bindings_and_deactivation() {
    let mut h = Home::default();
    let mut i = sample();
    let t = arm(&h.commit(i.clone()));
    i.bindings.hide = 7;
    i.bindings.show = 6;
    i.selected = Key(8);
    let f = h.commit(i.clone());
    assert!(
        f.effects
            == [
                Cancel(t.clone()),
                Hide(0),
                Dispatch(0, ExpenseSummary(8)),
                Dispatch(0, Appointments(8)),
                Dispatch(0, Hospitals(8)),
                Show(6),
                Arm(arm(&f), 12_000)
            ]
    );
    assert!(h.timeout(&t, 12_000).is_none());
    i.user = None;
    assert!(h.commit(i.clone()).effects == [Cancel(arm(&f)), Hide(7)]);
    i.user = sample().user;
    assert!(h.commit(i).effects.contains(&Show(6)));
}

#[test]
fn empty_list_error_suppresses_sections_and_retries_only_the_list() {
    let mut h = Home::default();
    let mut i = Input::default();
    let f = h.commit(i.clone());
    assert!(f.sections == Sections::FirstCompanion && !h.loading());
    assert!(h.focus(&f, true) == [ResetQuery(0), ClearResults(0)]);
    assert!(h.focus(&f, false).is_empty());
    i.companions_failed = true;
    i.companions_loading = true;
    let f = h.commit(i.clone());
    assert!(f.sections == Sections::ListError && h.retry(&f, Retry::Companions).is_empty());
    i.user = sample().user;
    let f = h.commit(i.clone());
    assert!(h.retry(&f, Retry::Companions) == [Dispatch(0, Companions(3, None))]);
    assert!(h.retry(&f, Retry::Appointments).is_empty());
    i.companions.push(Key(5));
    i.list_reference += 1;
    assert!(matches!(h.commit(i).sections, Sections::Selector { .. }));
    assert!(h.retry(&f, Retry::Companions).is_empty());
}

#[test]
fn restrictions_and_cached_card_precede_failures() {
    use home::Appointments as A;
    use home::Expenses as E;
    let mut h = Home::default();
    let mut i = sample();
    i.appointments_visible = false;
    i.expenses_visible = false;
    i.upcoming = true;
    i.appointments.failed = true;
    i.expenses.failed = true;
    i.summary_reference = Key(1);
    i.summary_total = Some(2);
    i.summary_currency = Empty;
    let f = h.commit(i.clone());
    assert!(
        f.sections
            == Sections::Selector {
                appointments: A::Restricted,
                expenses: E::Restricted
            }
    );
    assert!(h.retry(&f, Retry::Expenses).is_empty());
    i.appointments_visible = true;
    i.expenses_visible = true;
    assert!(
        h.commit(i.clone()).sections
            == Sections::Selector {
                appointments: A::Card,
                expenses: E::Retry
            }
    );
    i.upcoming = false;
    i.appointments.failed = false;
    i.expenses.failed = false;
    assert!(
        h.commit(i.clone()).sections
            == Sections::Selector {
                appointments: A::Empty,
                expenses: E::Yearly {
                    total: Some(2),
                    currency: Empty
                }
            }
    );
    i.summary_reference = Null;
    assert!(
        h.commit(i).sections
            == Sections::Selector {
                appointments: A::Empty,
                expenses: E::Yearly {
                    total: None,
                    currency: Key(6)
                }
            }
    );
}

#[test]
fn retries_use_target_for_appointments_but_selection_for_summary() {
    let mut h = Home::default();
    let mut i = sample();
    i.selected = Null;
    i.appointments.failed = true;
    i.expenses.failed = true;
    let f = h.commit(i.clone());
    assert!(h.retry(&f, Retry::Appointments) == [Dispatch(0, Appointments(5))]);
    assert!(h.retry(&f, Retry::Expenses).is_empty());
    i.selected = Key(8);
    let f = h.commit(i.clone());
    assert!(h.retry(&f, Retry::Expenses) == [Dispatch(0, ExpenseSummary(8))]);
    assert!(h.retry(&f, Retry::Appointments) == [Dispatch(0, Appointments(8))]);
    i.selected = Empty;
    let f = h.commit(i);
    assert!(h.retry(&f, Retry::Appointments).is_empty());
    assert!(
        h.commit(sample())
            .effects
            .iter()
            .all(|e| !matches!(e, Dispatch(_, Companions(..))))
    );
}

#[test]
fn owner_change_and_unmount_revoke_old_work() {
    let mut h = Home::default();
    let mut i = sample();
    i.expenses.failed = true;
    let a = h.commit(i.clone());
    i.generation += 1;
    let b = h.commit(i);
    assert!(b.effects[..2] == [Cancel(arm(&a)), Hide(0)] && b.marks == Marks::default());
    assert!(h.timeout(&arm(&a), 12_000).is_none());
    assert!(h.dispatched(&load(&a), true).is_none());
    assert!(h.focus(&a, true).is_empty() && h.retry(&a, Retry::Expenses).is_empty());
    assert!(h.unmount() == [Cancel(arm(&b)), Hide(0)]);
    assert!(h.timeout(&arm(&b), 12_000).is_none());
    assert!(h.dispatched(&load(&b), true).is_none());
    assert!(h.focus(&b, true).is_empty() && h.retry(&b, Retry::Expenses).is_empty());
}
