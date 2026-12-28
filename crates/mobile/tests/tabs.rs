use std::collections::BTreeMap;
use yc_mobile::tabs::{
    Companion::*,
    Effect::{Alert, Navigate, PopToTop, PreventDefault, ToastShort},
    *,
};

const ROUTES: [Route; 4] = [
    route("HomeStack", "h"),
    route("Appointments", "a"),
    route("Documents", "d"),
    route("Tasks", "t"),
];

const fn route(name: &'static str, key: &'static str) -> Route<'static> {
    Route {
        name,
        key,
        focused_name: None,
        params_screen: None,
        nested: Nested {
            key: None,
            index: None,
            routes: None,
            route_names: &[],
        },
    }
}

fn props(index: usize) -> Props<'static> {
    Props {
        state: Navigation {
            routes: &ROUTES,
            index,
        },
        companions: Companions {
            stored_selection: Some(Alias(9)),
            ..Default::default()
        },
        ..Default::default()
    }
}

#[derive(Debug, PartialEq)]
enum Call<'a> {
    Emit(&'a str),
    State,
    Send(Effect<'a>),
}

use Call::*;

#[derive(Default)]
struct Recorder<'a> {
    live: Navigation<'a>,
    cancelled: bool,
    calls: Vec<Call<'a>>,
}

impl<'a> Host<'a> for Recorder<'a> {
    fn emit(&mut self, e: TabPress<'a>) -> bool {
        assert!(e.can_prevent_default);
        self.calls.push(Emit(e.target));
        self.cancelled
    }
    fn get_state(&mut self) -> Navigation<'a> {
        self.calls.push(State);
        self.live
    }
    fn send(&mut self, e: Effect<'a>) {
        self.calls.push(Send(e));
    }
}

fn press<'a>(p: &Props<'a>, index: usize, cancelled: bool) -> Vec<Call<'a>> {
    let mut host = Recorder {
        live: p.state,
        cancelled,
        ..Default::default()
    };
    Tabs::default().press(p, index, &mut host);
    host.calls
}

#[test]
fn exact_stack_registration_and_legacy_lookup() {
    assert_eq!(
        SCREENS.map(|s| (s.name, s.component, s.root, s.pop_to_top_on_blur)),
        [
            ("HomeStack", "HomeStackNavigator", "Home", Some(true)),
            (
                "Appointments",
                "AppointmentStackNavigator",
                "MyAppointments",
                None
            ),
            ("Documents", "DocumentStackNavigator", "DocumentsMain", None),
            ("Tasks", "TaskStackNavigator", "TasksMain", Some(true)),
        ]
    );
    assert_eq!(
        (
            Screen::HEADER_SHOWN,
            Screen::HEADER_SHADOW_VISIBLE,
            Screen::HEADER_BACKGROUND,
            Screen::HEADER_TINT,
            Screen::HEADER_TITLE,
            Screen::TAB_BAR
        ),
        (
            false,
            false,
            "background",
            "secondary",
            "screenTitle",
            "FloatingTabBar"
        )
    );
    assert_eq!(root("AdverseEvent"), Some("Landing"));
    assert_eq!(root(""), None);
}

#[test]
fn each_tab_switch_lands_on_its_registered_child() {
    use yc_mobile::stacks::Destination::{AppointmentsEntry, Host};

    let labels = [
        ("Home", "home"),
        ("Bookings", "appointments"),
        ("Docs", "documents"),
        ("Tasks", "tasks"),
    ];
    let destinations = [
        Host("HomeScreen"),
        AppointmentsEntry,
        Host("DocumentsScreen"),
        Host("TasksMainScreen"),
    ];
    for (index, screen) in SCREENS.iter().enumerate() {
        assert_eq!((screen.label, screen.icon), labels[index]);
        assert_eq!(screen.tab.screen(), *screen);
        let stack = screen.tab.stack();
        let calls = press(&props((index + 1) % SCREENS.len()), index, false);
        let Some(Send(Navigate {
            tab,
            screen: Some(name),
        })) = calls.last()
        else {
            panic!("missing navigation for {}", screen.name);
        };
        assert_eq!(*tab, screen.name);
        assert_eq!(screen.component, stack.component());
        let target = stack.resolve(name).unwrap();
        assert_eq!(target, stack.start());
        assert_eq!(target.destination, destinations[index]);
    }
}

#[test]
fn only_the_focused_button_has_selected_state_and_active_ink() {
    let bar = Tabs::default().render(&props(1)).bar.unwrap();
    assert_eq!(
        bar.buttons
            .iter()
            .map(|b| (b.key, b.label, b.icon, b.selected))
            .collect::<Vec<_>>(),
        [
            ("h", "Home", "home", None),
            ("a", "Bookings", "appointments", Some(true)),
            ("d", "Docs", "documents", None),
            ("t", "Tasks", "tasks", None),
        ]
    );
    for (i, b) in bar.buttons.iter().enumerate() {
        assert_eq!(
            (b.variant, b.icon_tint, b.label_color, b.typography),
            if i == 1 {
                ("focused", "navActive", "navActive", "tabLabelFocused")
            } else {
                ("light", "inkFaint", "inkMuted", "tabLabel")
            }
        );
    }
    assert_eq!(
        (
            Button::ROLE,
            Button::ACTIVE_OPACITY,
            Button::RESIZE_MODE,
            Button::LINES,
            Button::ELLIPSIZE_MODE
        ),
        ("button", 0.7, "contain", 1, "tail")
    );
}

#[test]
fn focused_helper_then_indexed_names_then_parameter_preserves_empty_strings() {
    let mut r = ROUTES[3];
    r.params_screen = Some("detail");
    let hidden = |r| {
        Navigation {
            routes: &[r],
            index: 0,
        }
        .hidden()
    };
    assert!(hidden(r));
    r.nested.route_names = &[Some("detail"), Some("TasksMain")];
    r.nested.index = Some(1);
    assert!(!hidden(r));
    r.focused_name = Some("detail");
    assert!(hidden(r));
    r.focused_name = Some("");
    assert!(!hidden(r));
    r.focused_name = None;
    r.nested.index = Some(7);
    assert!(hidden(r));
    r.nested.index = None;
    r.params_screen = Some("TasksMain");
    assert!(hidden(r));
    r.nested.route_names = &[None];
    assert!(!hidden(r));
    r.name = "AdverseEvent";
    assert!(hidden(r));
    assert!(!Navigation::default().hidden());
}

#[test]
fn unmapped_host_name_preserves_plain_navigation_and_icon_fallback() {
    let routes = [
        ROUTES[0],
        Route {
            name: "unmapped",
            key: "x",
            focused_name: Some("detail"),
            ..Default::default()
        },
    ];
    let mut p = Props {
        state: Navigation {
            routes: &routes,
            index: 0,
        },
        ..Default::default()
    };
    assert_eq!(
        press(&p, 1, false),
        [
            Emit("x"),
            Send(Navigate {
                tab: "unmapped",
                screen: None
            })
        ]
    );
    p.state.index = 1;
    let b = Tabs::default().render(&p).bar.unwrap().buttons[1];
    assert_eq!((b.label, b.icon), ("unmapped", "home"));
    assert!(press(&p, 2, false).is_empty());
}

#[test]
fn scoped_role_and_whole_view_object_fall_back_independently() {
    let scoped = BTreeMap::from([
        (
            4,
            Access {
                role: Some(""),
                views: Some(Views {
                    documents: true,
                    ..Default::default()
                }),
            },
        ),
        (
            5,
            Access {
                role: Some("other"),
                views: None,
            },
        ),
        (
            6,
            Access {
                role: None,
                views: Some(Views::default()),
            },
        ),
    ]);
    let mut c = Companions {
        items: &[Some(Alias(4))],
        selected: Some(Alias(4)),
        scoped: Some(&scoped),
        default_access: Access {
            role: Some("Primary"),
            views: Some(Views {
                tasks: true,
                ..Default::default()
            }),
        },
        global: Access {
            role: Some("other"),
            views: Some(Views {
                appointments: true,
                ..Default::default()
            }),
        },
        ..Default::default()
    };
    let flags = |c: Companions| SCREENS.map(|s| c.can_view(s.tab));
    assert_eq!(flags(c), [true, false, true, false]);
    c.selected = Some(Alias(5));
    assert_eq!(flags(c), [true, false, false, true]);
    c.selected = Some(Alias(6));
    assert_eq!(flags(c), [true; 4]);
    c.default_access = Access::default();
    assert_eq!(flags(c), [true, false, false, false]);
    c.selected = None;
    assert_eq!(flags(c), [true, true, false, false]);
    c.selected = Some(Empty);
    assert_eq!(flags(c), [true, true, false, false]);
}

#[test]
fn trusted_role_matches_substring_and_no_companions_bypass_view_guards() {
    let mut c = Companions::default();
    assert!(c.can_view(Tab::Tasks));
    c.items = &[None];
    assert!(!c.can_view(Tab::Tasks));
    c.global.role = Some("non_PrImArY_member");
    assert!(c.can_view(Tab::Tasks));
    c.global.role = Some("SECONDARY");
    assert!(!c.can_view(Tab::Tasks));
}

#[test]
fn blocked_press_reports_platform_feedback_before_prevention_without_state_read() {
    let mut p = props(0);
    p.companions.items = &[Some(Alias(1))];
    for platform in [Platform::Ios, Platform::Android, Platform::Other] {
        p.platform = platform;
        for (i, label) in [(1, "appointments"), (2, "documents"), (3, "tasks")] {
            let message =
                format!("You don't have access to {label}. Ask the primary parent to enable it.");
            let feedback = if platform == Platform::Android {
                ToastShort(message)
            } else {
                Alert {
                    title_key: "alerts.shared.permissionNeeded",
                    message,
                }
            };
            assert_eq!(
                press(&p, i, false),
                [Emit(ROUTES[i].key), Send(feedback), Send(PreventDefault)]
            );
        }
        assert_eq!(press(&p, 0, false), [Emit("h"), State]);
    }
}

#[test]
fn switch_orders_refresh_before_root_navigation_then_focus_refreshes_again() {
    let mut p = props(0);
    let mut tabs = Tabs::default();
    assert!(tabs.render(&p).effects.is_empty());
    assert_eq!(
        press(&p, 1, false),
        [
            Emit("a"),
            State,
            Send(Navigate {
                tab: "Appointments",
                screen: Some("MyAppointments")
            })
        ]
    );
    assert_eq!(
        press(&p, 2, false),
        [
            Emit("d"),
            State,
            Send(Effect::Refresh(Refresh::Documents(9))),
            Send(Navigate {
                tab: "Documents",
                screen: Some("DocumentsMain")
            })
        ]
    );
    p.state.index = 2;
    assert_eq!(
        tabs.render(&p).effects,
        [Effect::Refresh(Refresh::Documents(9))]
    );
    assert_eq!(
        press(&p, 3, false),
        [
            Emit("t"),
            State,
            Send(Effect::Refresh(Refresh::Tasks(9))),
            Send(Navigate {
                tab: "Tasks",
                screen: Some("TasksMain")
            })
        ]
    );
}

#[test]
fn cancellation_and_reselection_suppress_bar_navigation_and_refresh() {
    let p = props(2);
    assert_eq!(press(&p, 3, true), [Emit("t"), State]);
    assert_eq!(press(&p, 2, false), [Emit("d"), State]);
    let mut host = Recorder::default();
    Tabs::default().press(&p, 2, &mut host);
    assert_eq!(host.calls, [Emit("d"), State]);
}

#[test]
fn live_listener_targets_deep_stack_before_a_stale_bar_can_switch() {
    for key in [Some("nested"), Some(""), None] {
        let routes = [Route {
            nested: Nested {
                routes: Some(&[Some("one"), Some("two")]),
                key,
                ..Default::default()
            },
            ..ROUTES[3]
        }];
        let mut host = Recorder {
            live: Navigation {
                routes: &routes,
                index: 0,
            },
            ..Default::default()
        };
        Tabs::default().press(&props(0), 3, &mut host);
        assert_eq!(
            host.calls,
            [
                Emit("t"),
                State,
                Send(PreventDefault),
                Send(PopToTop {
                    target: key.filter(|k| !k.is_empty())
                })
            ]
        );
    }
}

#[test]
fn shallow_reselection_only_resets_bookings_and_tasks_with_a_real_wrong_name() {
    for s in SCREENS {
        for (name, index) in [
            (Some("other"), None),
            (Some(s.root), Some(0)),
            (Some(""), None),
            (None, None),
            (Some("other"), Some(9)),
        ] {
            let names = [name];
            let routes = [Route {
                name: s.name,
                nested: Nested {
                    index,
                    routes: Some(&names),
                    ..Default::default()
                },
                ..Default::default()
            }];
            let mut host = Recorder {
                live: Navigation {
                    routes: &routes,
                    index: 0,
                },
                ..Default::default()
            };
            let expected = matches!(s.tab, Tab::Tasks | Tab::Appointments)
                && name == Some("other")
                && index.is_none();
            assert_eq!(Tabs::intercept(s.tab, &props(0), &mut host), expected);
            if expected {
                assert_eq!(
                    host.calls,
                    [
                        State,
                        Send(PreventDefault),
                        Send(Navigate {
                            tab: s.name,
                            screen: Some(s.root)
                        })
                    ]
                );
            } else {
                assert_eq!(host.calls, [State]);
            }
        }
    }
}

#[test]
fn hidden_focus_tracks_effective_companion_dispatch_and_routes_references() {
    let mut routes = ROUTES;
    routes[3].focused_name = Some("detail");
    let mut p = Props {
        state: Navigation {
            routes: &routes,
            index: 3,
        },
        ..Default::default()
    };
    p.companions.items = &[Some(Alias(4)), Some(Alias(5))];
    let mut tabs = Tabs::default();
    let f = tabs.render(&p);
    assert!(f.bar.is_none());
    assert_eq!(f.effects, [Effect::Refresh(Refresh::Tasks(4))]);
    assert!(press(&p, 0, false).is_empty());
    p.companions.stored_selection = Some(Alias(4));
    p.companions.selected = Some(Alias(5));
    assert!(tabs.render(&p).effects.is_empty());
    p.companions.stored_selection = Some(Alias(5));
    assert_eq!(
        tabs.render(&p).effects,
        [Effect::Refresh(Refresh::Tasks(5))]
    );
    p.dispatch_revision += 1;
    assert_eq!(
        tabs.render(&p).effects,
        [Effect::Refresh(Refresh::Tasks(5))]
    );
    p.routes_revision += 1;
    assert_eq!(
        tabs.render(&p).effects,
        [Effect::Refresh(Refresh::Tasks(5))]
    );
    p.companions.stored_selection = Some(Empty);
    assert!(tabs.render(&p).effects.is_empty());
    p.companions.stored_selection = None;
    p.companions.items = &[None, Some(Alias(5))];
    assert!(tabs.render(&p).effects.is_empty());
}

fn layout(x: f64) -> Layout {
    Layout { x, width: 57.5 }
}

#[test]
fn sparse_length_allows_zero_width_until_active_layout_initializes_once() {
    let mut tabs = Tabs::default();
    let p = props(1);
    assert_eq!(
        Tabs::INITIAL,
        Motion::Set {
            translate_x: 0.0,
            scale: 1.0
        }
    );
    assert!(!tabs.render(&p).ready);
    tabs.layout(0, layout(0.0));
    assert!(!tabs.render(&p).ready);
    tabs.layout(3, layout(200.0));
    let f = tabs.render(&p);
    assert!(f.ready && f.effects.is_empty());
    assert_eq!(f.pill_width, 0.0);
    assert_eq!(f.bar.unwrap().pill, Some(Surface::Solid("navActiveBg")));
    tabs.layout(1, layout(70.25));
    let f = tabs.render(&p);
    assert_eq!(f.pill_width, 57.5);
    assert_eq!(
        f.effects,
        [Effect::Motion(Motion::Set {
            translate_x: 70.25,
            scale: 1.0
        })]
    );
    assert!(tabs.render(&p).effects.is_empty());
}

#[test]
fn spring_precedes_focus_refresh_and_repeated_layout_reanimates() {
    let mut tabs = Tabs::default();
    let mut p = props(3);
    tabs.render(&p);
    tabs.layout(2, layout(-1.5));
    tabs.layout(3, layout(9.0));
    tabs.render(&p);
    p.state.index = 2;
    let motion = Effect::Motion(Motion::Spring {
        translate_x: Spring {
            to: -1.5,
            damping: 22,
            stiffness: 220,
        },
        scale: [
            Spring {
                to: 1.06,
                damping: 16,
                stiffness: 320,
            },
            Spring {
                to: 1.0,
                damping: 18,
                stiffness: 220,
            },
        ],
    });
    assert_eq!(
        tabs.render(&p).effects,
        [motion.clone(), Effect::Refresh(Refresh::Documents(9))]
    );
    tabs.layout(3, layout(9.0));
    assert_eq!(tabs.render(&p).effects, [motion]);
    p.state.routes = &ROUTES[..2];
    p.routes_revision += 1;
    let f = tabs.render(&p);
    assert!(!f.ready && f.effects.is_empty());
}

#[test]
fn malformed_layout_callbacks_cannot_corrupt_a_measured_pill() {
    let mut tabs = Tabs::default();
    let p = props(3);
    tabs.render(&p);
    tabs.layout(3, layout(12.0));
    tabs.render(&p);
    tabs.layout(4, layout(0.0));
    tabs.layout(3, layout(f64::NAN));
    tabs.layout(
        3,
        Layout {
            x: 0.0,
            width: f64::INFINITY,
        },
    );
    tabs.layout(
        3,
        Layout {
            x: 0.0,
            width: -3.0,
        },
    );
    let f = tabs.render(&p);
    assert!(f.ready && f.effects.is_empty());
    assert_eq!(f.pill_width, 57.5);
}

#[test]
fn glass_requires_ios_support_and_blur_uses_the_same_scheme() {
    for (platform, supported) in [
        (Platform::Ios, true),
        (Platform::Ios, false),
        (Platform::Android, true),
        (Platform::Other, false),
    ] {
        let mut p = props(0);
        p.platform = platform;
        p.glass_supported = supported;
        let mut tabs = Tabs::default();
        let initial = tabs.render(&p).bar.unwrap();
        assert_eq!(initial.scheme, "light");
        assert_eq!(initial.pill, None);
        p.dark = true;
        tabs.layout(3, layout(0.0));
        let bar = tabs.render(&p).bar.unwrap();
        assert_eq!(bar.scheme, "dark");
        if platform == Platform::Ios && supported {
            assert_eq!(
                bar.surface,
                Surface::Glass {
                    effect: "clear",
                    tint: "glassBarTint",
                    interactive: false
                }
            );
            assert_eq!(
                bar.pill,
                Some(Surface::Glass {
                    effect: "clear",
                    tint: "navActiveBg",
                    interactive: true
                })
            );
        } else {
            assert_eq!(
                bar.surface,
                Surface::Blur {
                    amount: 22,
                    fallback: "glassPill",
                    overlay: "glassSurfaceStrong",
                    border: "glassPillBorder"
                }
            );
            assert_eq!(bar.pill, Some(Surface::Solid("navActiveBg")));
        }
    }
}
