use yc_mobile::home_actions::{
    Access, Companion, Effect, Frame, Home, Host,
    Id::{Alias, Empty},
    Link, Params,
    Permission::*,
    Presentation,
    Press::{self, *},
    Props, Quick as TileId, Skipped, Tile,
};
use yc_mobile::tabs::{Platform, Tab};

const ONE: Companion = Companion {
    id: Some(Alias(1)),
    legacy_id: Some(Alias(2)),
    first_identifier: Some(Alias(3)),
};
const LINK: Link = Link {
    companion: Some(Alias(1)),
    hospital: true,
    active: true,
    accepted: false,
    business: Some(Alias(8)),
};
const BASE: Props<'static> = Props {
    platform: Platform::Ios,
    has_parent: true,
    unread: false,
    companions: &[ONE],
    selected: Some(Alias(1)),
    links: &[LINK],
    scoped: &[],
    default_access: NONE,
    global: NONE,
};
const NONE: Access<'static> = Access {
    role: None,
    permissions: None,
};
const BLOCK: Access<'static> = Access {
    role: Some("CO-PARENT"),
    permissions: None,
};

#[derive(Default)]
struct Log {
    checks: usize,
    effects: Vec<Effect>,
    stop_at: Option<usize>,
    release: Option<Home>,
    release_after_record: bool,
}

impl Host for Log {
    fn recheck(&mut self, _: &Effect) -> bool {
        self.checks += 1;
        if !self.release_after_record {
            self.release.take();
        }
        self.stop_at != Some(self.checks)
    }
    fn record(&mut self, effect: Effect) {
        self.effects.push(effect);
        if self.release_after_record {
            self.release.take();
        }
    }
}

fn run(f: &Frame<'_>, action: Press) -> Vec<Effect> {
    let mut log = Log::default();
    assert!(f.press(action, &mut log).is_ok());
    assert_eq!(log.checks, log.effects.len());
    log.effects
}

fn skipped(f: &Frame<'_>, action: Press, reason: Skipped) {
    let mut log = Log::default();
    assert!(f.press(action, &mut log) == Err(reason));
    assert!(log.effects.is_empty() && log.checks == 0);
}

fn route(effect: &Effect, tab: Option<Tab>, name: &str, component: &str, expected: Params) {
    let Effect::Navigate {
        parent,
        screen,
        params,
    } = effect
    else {
        panic!("expected navigation")
    };
    assert!(*parent == tab && *params == expected);
    assert_eq!(screen.name, name);
    assert_eq!(screen.destination.component(), component);
    let descriptor = tab.unwrap_or(Tab::HomeStack);
    assert_eq!(descriptor.stack().resolve(name), Some(*screen));
    assert!(yc_mobile::tabs::SCREENS.contains(&descriptor.screen()));
}

#[test]
fn header_buttons_and_direct_home_routes() {
    let mut home = Home::default();
    let f = home.commit(Props {
        has_parent: false,
        global: BLOCK,
        ..BASE
    });
    let [profile, sos, notifications] = f.view.header;
    assert_eq!(Presentation::PROFILE_ROLE, "button");
    assert_eq!(Presentation::PROFILE_ACTIVE_OPACITY, 0.85);
    assert_eq!(Presentation::HEADER_ACTIONS_ID, "header-actions");
    assert!(profile.label == "Your profile" && profile.press == Account && profile.icon.is_none());
    assert!(
        sos.press == Emergency
            && sos.label == "Emergency"
            && sos.white_tint
            && sos.icon == Some("emergencyIcon")
    );
    assert!(
        notifications.press == Notifications
            && notifications.label == "Notifications"
            && !notifications.dot
    );
    assert!(notifications.icon == Some("notificationIcon") && !notifications.white_tint);
    for (action, name, component) in [
        (profile.press, "Account", "AccountScreen"),
        (notifications.press, "Notifications", "NotificationsScreen"),
        (AddCompanion, "AddCompanion", "AddCompanionScreen"),
        (RiskCard, "ParasiteRisk", "ParasiteRiskScreen"),
    ] {
        let out = run(&f, action);
        assert_eq!(out.len(), 1);
        route(&out[0], None, name, component, Params::NoParams);
    }
    let next = home.commit(Props {
        unread: true,
        ..BASE
    });
    assert!(next.view.header[2].dot && next.view.header[2].label == "Notifications, unread");
    assert!(!f.view.header[2].dot);
}

#[test]
fn quick_action_metadata_and_mount_local_logo_fallback() {
    let mut h = Home::default();
    let f = h.commit(BASE);
    assert_eq!(Presentation::TITLE, "Quick actions");
    assert_eq!((Tile::ROLE, Tile::ACTIVE_OPACITY), ("button", 0.88));
    assert_eq!(
        f.view
            .tiles
            .map(|t| (t.action.id(), t.label, t.icon, t.brand)),
        [
            ("health", "Manage health", "healthIcon", false),
            ("hygiene", "Hygiene maintenance", "hygeineIcon", false),
            ("dietary", "Dietary plans", "dietryIcon", false),
            (
                "merck_manuals",
                "MSD Veterinary Manual",
                "msdQuickActionLogo",
                true
            ),
        ]
    );
    assert!(!f.image_error(TileId::Health));
    assert!(f.image_error(TileId::Manuals) && !f.image_error(TileId::Manuals));
    let g = h.commit(Props {
        selected: None,
        ..BASE
    });
    assert_eq!(f.view.tiles[3].icon, "msdQuickActionLogo");
    assert_eq!(g.view.tiles[3].icon, "merckLogo");
    assert!(g.view.tiles[3].brand);
    drop(h);
    let fresh = Home::default().commit(BASE);
    assert_eq!(fresh.view.tiles[3].icon, "msdQuickActionLogo");
}

#[test]
fn permission_sources_are_independent_and_objects_do_not_merge() {
    let scoped = [
        (
            1,
            Access {
                role: Some(""),
                permissions: Some(&[Tasks]),
            },
        ),
        (2, BLOCK),
    ];
    let p = Props {
        scoped: &scoped,
        default_access: Access {
            role: Some("PRIMARY_PARENT"),
            permissions: Some(&[Appointments]),
        },
        global: Access {
            role: Some("PRIMARY"),
            permissions: Some(&[CompanionProfile]),
        },
        ..BASE
    };
    assert!(p.can_display(Tasks, None) && !p.can_display(Appointments, None));
    assert!(!p.can_display(CompanionProfile, Some(Empty)));
    assert!(p.can_display(Appointments, Some(Alias(2))));
    assert!(!p.can_display(Tasks, Some(Alias(2))));
    assert!(p.can_display(Tasks, Some(Alias(9))));
    let p = Props {
        default_access: NONE,
        ..p
    };
    assert!(p.can_display(CompanionProfile, Some(Alias(2))));
    assert!(!p.can_display(Appointments, Some(Alias(2))));
    let p = Props {
        scoped: &[(
            1,
            Access {
                role: None,
                permissions: Some(&[]),
            },
        )],
        ..p
    };
    assert!(p.can_display(Tasks, None));
}

#[test]
fn missing_role_rules_and_primary_substring() {
    for (role, permissions, want) in [
        (None, None, true),
        (Some(""), None, true),
        (Some(" "), None, false),
        (Some("CO-PARENT"), None, false),
        (Some("x-Primary-y"), Some(&[][..]), true),
        (None, Some(&[][..]), false),
        (None, Some(&[EmergencyBasedPermissions][..]), true),
    ] {
        let p = Props {
            global: Access { role, permissions },
            ..BASE
        };
        assert_eq!(p.can_display(EmergencyBasedPermissions, None), want);
        let mut h = Home::default();
        assert_eq!(
            run(&h.commit(p), Emergency) == [Effect::OpenEmergencySheet],
            want
        );
    }
}

#[test]
fn empty_household_skips_the_guard_and_hides_view_more() {
    let mut h = Home::default();
    let f = h.commit(Props {
        companions: &[],
        selected: None,
        global: BLOCK,
        ..BASE
    });
    assert!(f.view.view_more.is_none());
    skipped(&f, ViewMore, Skipped::Hidden);
    assert!(run(&f, Emergency) == [Effect::OpenEmergencySheet]);
    route(
        &run(&f, OpenTasks)[0],
        Some(Tab::Tasks),
        "TasksMain",
        "TasksMainScreen",
        Params::NoParams,
    );
    assert!(matches!(
        run(&f, Quick(TileId::Manuals))[0],
        Effect::ManualUnavailable { .. }
    ));
}

#[test]
fn platform_feedback_precedes_lookups_and_parent_checks() {
    for platform in [Platform::Android, Platform::Ios, Platform::Other] {
        let mut h = Home::default();
        let f = h.commit(Props {
            platform,
            global: BLOCK,
            has_parent: false,
            links: &[],
            ..BASE
        });
        for (press, label) in [
            (Emergency, "emergency actions"),
            (ViewMore, "companion profile"),
            (Quick(TileId::Manuals), "appointments"),
            (Quick(TileId::Hygiene), "tasks"),
            (OpenTasks, "tasks"),
            (CompleteTask(Alias(4)), "tasks"),
            (ViewTask(Alias(4)), "tasks"),
            (EditTask(Alias(4)), "tasks"),
        ] {
            let message =
                format!("You don't have access to {label}. Ask the primary parent to enable it.");
            let expected = if platform == Platform::Android {
                Effect::ToastShort(message)
            } else {
                Effect::Alert {
                    title_key: "alerts.shared.permissionNeeded",
                    message,
                }
            };
            assert!(run(&f, press) == [expected]);
        }
    }
}

#[test]
fn profile_dispatches_before_navigation_even_on_reselection() {
    let mut h = Home::default();
    for (selected, first, alias) in [
        (Some(Alias(6)), ONE, 6),
        (BASE.selected, ONE, 1),
        (None, ONE, 1),
        (None, Companion { id: None, ..ONE }, 2),
        (
            None,
            Companion {
                id: None,
                legacy_id: None,
                ..ONE
            },
            3,
        ),
    ] {
        let companions = [first];
        let f = h.commit(Props {
            selected,
            companions: &companions,
            ..BASE
        });
        assert_eq!(f.view.view_more, Some("View more"));
        let effects = run(&f, ViewMore);
        assert!(effects.len() == 2 && effects[0] == Effect::Select(Alias(alias)));
        route(
            &effects[1],
            None,
            "ProfileOverview",
            "ProfileOverviewScreen",
            Params::Profile {
                companion_id: Alias(alias),
            },
        );
    }
    for (selected, first) in [
        (Some(Empty), ONE),
        (
            None,
            Companion {
                id: Some(Empty),
                ..ONE
            },
        ),
        (None, Companion::default()),
    ] {
        let companions = [first, ONE];
        let f = h.commit(Props {
            selected,
            companions: &companions,
            ..BASE
        });
        skipped(&f, ViewMore, Skipped::MissingCompanion);
    }
}

#[test]
fn switch_rebinds_access_and_manual_without_mutating_previous_snapshot() {
    let mut h = Home::default();
    let scoped = [
        (1, BLOCK),
        (
            2,
            Access {
                permissions: Some(&[Appointments]),
                ..NONE
            },
        ),
    ];
    let links = [
        LINK,
        Link {
            companion: Some(Alias(2)),
            business: Some(Alias(9)),
            ..LINK
        },
    ];
    let props = Props {
        selected: None,
        scoped: &scoped,
        links: &links,
        ..BASE
    };
    let a = h.commit(props);
    assert!(run(&a, Emergency) == [Effect::OpenEmergencySheet]);
    assert!(run(&a, Select(Alias(1))) == [Effect::Select(Alias(1))]);
    assert!(run(&a, Emergency) == [Effect::OpenEmergencySheet]);
    let b = h.commit(Props {
        selected: Some(Alias(1)),
        ..props
    });
    assert!(matches!(
        run(&b, Quick(TileId::Manuals))[0],
        Effect::Alert { .. }
    ));
    assert!(run(&b, Select(Empty)) == [Effect::Select(Empty)]);
    let c = h.commit(Props {
        selected: Some(Alias(2)),
        ..props
    });
    skipped(&b, Emergency, Skipped::Stale);
    assert!(!a.image_error(TileId::Manuals));
    route(
        &run(&c, Quick(TileId::Manuals))[0],
        Some(Tab::Appointments),
        "MerckManuals",
        "MerckManualSearchScreen",
        Params::Manual {
            organisation_id: Alias(9),
            context: "home",
        },
    );
}

#[test]
fn first_eligible_hospital_wins_even_with_no_business_id() {
    let mut home = Home::default();
    for business in [None, Some(Empty), Some(Alias(7))] {
        let links = [
            Link {
                companion: Some(Alias(2)),
                ..LINK
            },
            Link {
                hospital: false,
                ..LINK
            },
            Link {
                active: false,
                ..LINK
            },
            Link {
                active: false,
                accepted: true,
                business,
                ..LINK
            },
            LINK,
        ];
        let f = home.commit(Props {
            links: &links,
            selected: None,
            ..BASE
        });
        let out = run(&f, Quick(TileId::Manuals));
        if business == Some(Alias(7)) {
            route(
                &out[0],
                Some(Tab::Appointments),
                "MerckManuals",
                "MerckManualSearchScreen",
                Params::Manual {
                    organisation_id: Alias(7),
                    context: "home",
                },
            );
        } else {
            assert!(
                out == [Effect::ManualUnavailable {
                    title_key: "alerts.home.msdVeterinaryManualsUnavailable",
                    body_key: "alerts.home.msdVeterinaryManualsUnavailableBody"
                }]
            );
        }
    }
}

#[test]
fn task_payloads_and_categories_resolve_in_the_parent_stack() {
    let mut h = Home::default();
    let f = h.commit(BASE);
    for id in [Alias(0), Alias(55), Empty] {
        for (press, name, component) in [
            (ViewTask(id), "TaskView", "TaskViewScreen"),
            (EditTask(id), "EditTask", "EditTaskScreen"),
        ] {
            route(
                &run(&f, press)[0],
                Some(Tab::Tasks),
                name,
                component,
                Params::Task {
                    task_id: id,
                    source: "home",
                },
            );
        }
        assert!(
            run(&f, CompleteTask(id))
                == [Effect::MarkTaskInBackground {
                    task_id: id,
                    status: "completed"
                }]
        );
    }
    for (tile, category) in f.view.tiles.iter().zip(["health", "hygiene", "dietary"]) {
        route(
            &run(&f, Quick(tile.action))[0],
            Some(Tab::Tasks),
            "TasksList",
            "TasksListScreen",
            Params::Category { category },
        );
    }
}

#[test]
fn absent_parent_only_suppresses_nested_navigation() {
    let mut h = Home::default();
    let f = h.commit(Props {
        has_parent: false,
        ..BASE
    });
    for press in [
        ViewTask(Empty),
        EditTask(Empty),
        OpenTasks,
        Quick(TileId::Health),
        Quick(TileId::Manuals),
    ] {
        skipped(&f, press, Skipped::MissingParent);
    }
    assert!(
        run(&f, CompleteTask(Alias(4)))
            == [Effect::MarkTaskInBackground {
                task_id: Alias(4),
                status: "completed"
            }]
    );
}

#[test]
fn independent_host_checks_can_stop_either_profile_step() {
    let mut h = Home::default();
    let f = h.commit(BASE);
    for index in 1..=2 {
        let mut log = Log {
            stop_at: Some(index),
            ..Log::default()
        };
        assert!(f.press(ViewMore, &mut log) == Err(Skipped::HostDeclined));
        assert_eq!(log.checks, index);
        assert_eq!(log.effects.len(), index - 1);
        if index == 2 {
            assert!(log.effects[0] == Effect::Select(Alias(1)));
        }
    }
}

#[test]
fn disposal_revokes_frames_even_during_recheck_or_selection() {
    for release_after_record in [false, true] {
        let mut h = Home::default();
        let f = h.commit(BASE);
        let mut log = Log {
            release: Some(h),
            release_after_record,
            ..Log::default()
        };
        assert!(f.press(ViewMore, &mut log) == Err(Skipped::Stale));
        assert_eq!(log.checks, 1);
        assert_eq!(log.effects.len(), usize::from(release_after_record));
        skipped(&f, CompleteTask(Alias(6)), Skipped::Stale);
        assert!(!f.image_error(TileId::Manuals));
    }
}

// Exercise the actual registered destinations, including how a host would
// present the parent bar at the nested destination and return to the root.
mod destinations {
    use super::*;
    use yc_mobile::{stacks as s, tabs as t};

    #[derive(Default)]
    struct Parent<'a> {
        state: t::Navigation<'a>,
        events: Vec<t::Effect<'a>>,
    }

    impl<'a> t::Host<'a> for Parent<'a> {
        fn emit(&mut self, press: t::TabPress<'a>) -> bool {
            assert!(press.can_prevent_default);
            false
        }
        fn get_state(&mut self) -> t::Navigation<'a> {
            self.state
        }
        fn send(&mut self, e: t::Effect<'a>) {
            self.events.push(e)
        }
    }

    fn destination(f: &Frame<'_>, press: Press) -> (Tab, &'static str) {
        let out = run(f, press);
        let Some(Effect::Navigate { parent, screen, .. }) = out.last() else {
            panic!("expected a route")
        };
        let tab = parent.unwrap_or(Tab::HomeStack);
        assert!(tab.stack().screens().any(|entry| &entry == screen));
        assert_eq!(tab.screen().component, tab.stack().component());
        // Check the whole namespace, including nested destinations, for
        // unintended aliases of these Home targets.
        for stack in s::Stack::ALL {
            if stack != tab.stack() {
                assert!(stack.resolve(screen.name).is_none());
                assert_ne!(stack.component(), tab.screen().component);
            }
        }
        for d in t::SCREENS {
            assert_eq!(d.tab.stack().resolve(screen.name).is_some(), d.tab == tab);
        }
        (tab, screen.name)
    }

    #[test]
    fn manual_target_and_return_use_the_appointment_stack() {
        let mut h = Home::default();
        let f = h.commit(BASE);
        let (tab, name) = destination(&f, Quick(TileId::Manuals));
        assert_eq!((tab.screen().name, name), ("Appointments", "MerckManuals"));
        assert_eq!(tab.stack().presentation().animation, None);
        assert!(Tab::HomeStack.stack().presentation().header.is_some());
        assert_eq!(
            tab.stack().start().destination.component(),
            "MyAppointmentsEntry"
        );
        let missing = h.commit(Props { links: &[], ..BASE });
        assert!(matches!(
            run(&missing, Quick(TileId::Manuals))[0],
            Effect::ManualUnavailable { .. }
        ));
        let mut entry = s::MyAppointmentsEntry::default();
        for (aliases, expected) in [
            (&[][..], "MyAppointmentsEmptyScreen"),
            (&[Some("a")][..], "MyAppointmentsScreen"),
        ] {
            let view = s::MyAppointmentsEntry::render(s::AppointmentSnapshot {
                companion_count: 1,
                selected: Some("a"),
                appointment_companions: aliases,
            });
            assert_eq!(view.component(), expected);
        }
        let nav = s::Navigation(7);
        assert_eq!(entry.commit(nav, None), s::Commit::NoReset);
        assert_eq!(entry.commit(nav, None), s::Commit::Unchanged);
        assert_eq!(
            entry.commit(nav, Some(s::ResetKey(1))),
            s::Commit::Reset {
                navigation: nav,
                index: 0,
                routes: [tab.screen().root]
            }
        );
    }

    #[test]
    fn nested_destinations_hide_the_bar_and_reselect_the_correct_root() {
        let mut h = Home::default();
        let f = h.commit(BASE);
        for press in [
            Account,
            Notifications,
            AddCompanion,
            RiskCard,
            ViewMore,
            Quick(TileId::Manuals),
            ViewTask(Alias(1)),
            EditTask(Alias(1)),
            Quick(TileId::Health),
            OpenTasks,
        ] {
            let (tab, name) = destination(&f, press);
            let d = tab.screen();
            assert_eq!(t::root(d.name), Some(d.root));
            assert_eq!(name == d.root, press == OpenTasks);
            for depth in [1, 2] {
                let paths = [Some(d.root), Some(name)];
                let routes = [t::Route {
                    name: d.name,
                    params_screen: Some(name),
                    nested: t::Nested {
                        key: Some("stack"),
                        routes: Some(&paths[2 - depth..]),
                        index: Some(depth - 1),
                        ..Default::default()
                    },
                    ..Default::default()
                }];
                let state = t::Navigation {
                    routes: &routes,
                    index: 0,
                };
                let p = t::Props {
                    state,
                    ..Default::default()
                };
                let mut host = Parent {
                    state,
                    ..Default::default()
                };
                let tabs = t::Tabs::default();
                if name != d.root {
                    assert!(state.hidden());
                    tabs.press(&p, 0, &mut host);
                    assert!(host.events.is_empty());
                }
                let reset = t::Tabs::intercept(tab, &p, &mut host);
                if depth == 2 {
                    assert!(
                        reset
                            && host.events
                                == [
                                    t::Effect::PreventDefault,
                                    t::Effect::PopToTop {
                                        target: Some("stack")
                                    }
                                ]
                    );
                } else if tab != Tab::HomeStack && name != d.root {
                    assert!(
                        reset
                            && host.events
                                == [
                                    t::Effect::PreventDefault,
                                    t::Effect::Navigate {
                                        tab: d.name,
                                        screen: Some(d.root)
                                    }
                                ]
                    );
                } else {
                    assert!(!reset && host.events.is_empty());
                }
            }
        }
    }

    #[test]
    fn task_entry_matches_tab_switch_and_active_screen() {
        let mut home = Home::default();
        let f = home.commit(BASE);
        let (tab, name) = destination(&f, OpenTasks);
        assert_eq!((tab.screen().name, name), ("Tasks", "TasksMain"));
        assert_eq!(
            tab.stack().presentation().animation,
            Some("slide_from_right")
        );
        let routes = t::SCREENS.map(|d| t::Route {
            key: d.name,
            name: d.name,
            ..Default::default()
        });
        let index = routes
            .iter()
            .position(|r| r.name == tab.screen().name)
            .unwrap();
        let mut p = t::Props {
            state: t::Navigation {
                routes: &routes,
                index: 0,
            },
            ..Default::default()
        };
        let mut tabs = t::Tabs::default();
        let mut host = Parent {
            state: p.state,
            ..Default::default()
        };
        assert!(tabs.render(&t::Props::default()).bar.is_some());
        // No companion yet. Both paths can reach the same root without
        // asking the task host for a companion refresh.
        let first = tabs.render(&p);
        tabs.press(&p, index, &mut host);
        assert_eq!(
            host.events,
            [t::Effect::Navigate {
                tab: "Tasks",
                screen: Some(name)
            }]
        );
        host.events.clear();
        assert!(!first.ready && matches!(first.bar.unwrap().surface, t::Surface::Blur { .. }));
        tabs.layout(routes.len(), t::Layout { x: 0., width: 1. });
        for i in 0..routes.len() {
            tabs.layout(
                i,
                t::Layout {
                    x: i as f64,
                    width: 1.0,
                },
            );
        }
        assert!(matches!(
            tabs.render(&p).effects[..],
            [t::Effect::Motion(t::Motion::Set { .. })]
        ));
        p.companions.items = &[Some(t::Companion::Alias(1))];
        p.companions.global.role = Some("PRIMARY");
        tabs.press(&p, index, &mut host);
        assert_eq!(
            host.events,
            [
                t::Effect::Refresh(t::Refresh::Tasks(1)),
                t::Effect::Navigate {
                    tab: "Tasks",
                    screen: Some(name)
                }
            ]
        );
        p.state.index = index;
        p.glass_supported = true;
        p.platform = Platform::Ios;
        let active = tabs.render(&p);
        let bar = active.bar.unwrap();
        assert_eq!(bar.buttons[index].selected, Some(true));
        assert!(matches!(bar.surface, t::Surface::Glass { .. }));
        assert!(matches!(
            active.effects[..],
            [
                t::Effect::Motion(t::Motion::Spring { .. }),
                t::Effect::Refresh(t::Refresh::Tasks(1))
            ]
        ));
        host.state = p.state;
        host.events.clear();
        tabs.press(&p, index, &mut host);
        assert!(host.events.is_empty());
        p.state.index = 0;
        assert!(tabs.render(&p).bar.is_some());
    }

    #[test]
    fn home_and_tab_guards_have_distinct_missing_rules() {
        let mut home = Home::default();
        let mut p = t::Props::default();
        p.companions.items = &[Some(t::Companion::Alias(1))];
        p.companions.selected = p.companions.items[0];
        let map = std::collections::BTreeMap::from([(1, t::Access::default())]);
        p.companions.scoped = Some(&map);
        assert!(p.companions.can_view(Tab::HomeStack));
        for press in [Quick(TileId::Manuals), OpenTasks] {
            let f = home.commit(BASE);
            let (tab, _) = destination(&f, press);
            assert!(!p.companions.can_view(tab));
            let mut visible = p;
            visible.companions.global.views = Some(t::Views {
                tasks: true,
                appointments: true,
                documents: false,
            });
            assert!(visible.companions.can_view(tab));
            let mut detached = Parent::default();
            assert!(!t::Tabs::intercept(tab, &visible, &mut detached));
            assert!(detached.events.is_empty());
            for platform in [Platform::Ios, Platform::Android] {
                p.platform = platform;
                let mut host = Parent::default();
                assert!(t::Tabs::intercept(tab, &p, &mut host));
                assert_eq!(host.events[1], t::Effect::PreventDefault);
                let home_blocked = home.commit(Props {
                    platform,
                    global: BLOCK,
                    ..BASE
                });
                let result = run(&home_blocked, press);
                match (&host.events[0], &result[0]) {
                    (t::Effect::ToastShort(a), Effect::ToastShort(b)) => assert_eq!(a, b),
                    (
                        t::Effect::Alert {
                            title_key: k,
                            message: a,
                        },
                        Effect::Alert {
                            title_key: j,
                            message: b,
                        },
                    ) => {
                        assert_eq!((k, a), (j, b));
                    }
                    _ => panic!("feedback mismatch"),
                }
            }
        }
    }
}
