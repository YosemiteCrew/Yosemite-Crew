use yc_mobile::task_home::*;
use yc_mobile::task_list::{Avatar, Companion, Date, Details, Host, Id, Navigation, Task, Viewer};

struct Local;
impl Host for Local {
    fn midnight_key(&self, date: Date) -> String {
        date.key()
    }
}
const A: Id<'static> = Id("a");
const B: Id<'static> = Id("b");
const TODAY: &str = "2024-02-14";
const COMPANIONS: &[Companion<'static>] = &[
    Companion {
        id: B,
        name: "B",
        avatar: None,
    },
    Companion {
        id: A,
        name: "A",
        avatar: Some(Avatar::Empty),
    },
];
fn d(month: u8, day: u8) -> Date {
    Date::new(2024, month, day).unwrap()
}
fn today() -> Date {
    d(2, 14)
}
fn owner() -> Dashboard {
    Dashboard::mount(today())
}
fn task<'a>(
    id: &'a str,
    category: &'static str,
    status: &'static str,
    time: Option<&'static str>,
) -> Item<'a> {
    Item {
        task: Task {
            id: Id(id),
            companion_id: A,
            category,
            subcategory: None,
            title: "T",
            date: TODAY,
            time,
            status,
            assigned_to: None,
            details: None,
        },
        frequency: None,
        end: None,
        nulls: Nulls::default(),
    }
}
fn series(
    id: &'static str,
    day: &'static str,
    freq: Option<&'static str>,
    end: Option<&'static str>,
) -> Item<'static> {
    let mut t = task(id, "health", "pending", None);
    t.task.date = day;
    t.frequency = freq;
    t.end = end;
    t
}
fn snapshot<'a>(items: &'a [Item<'a>]) -> Snapshot<'a> {
    Snapshot {
        selected: Field::Value(A),
        companions: COMPANIONS,
        items,
        ..Default::default()
    }
}
fn load<'a>(hydrated: bool, failure: Option<&'a str>) -> Load<'a> {
    Load {
        companion: A,
        hydrated,
        failure,
        loaded_at: None,
    }
}
fn main<'s, 'a>(f: &'s Frame<'a>) -> &'s Main<'a> {
    let View::Main(m) = f.view() else {
        panic!("expected dashboard")
    };
    m
}
fn ready<'s, 'a>(f: &'s Frame<'a>) -> &'s Ready<'a> {
    let Phase::Ready(r) = &main(f).phase else {
        panic!("expected sections")
    };
    r
}
fn frame<'a>(items: &'a [Item<'a>]) -> Frame<'a> {
    owner().commit(&snapshot(items), today(), &Local)
}

fn development_frame<'a>(items: &'a [Item<'a>]) -> Frame<'a> {
    let mut input = snapshot(items);
    input.recent_order = RecentOrder::StableRuns;
    owner().commit(&input, today(), &Local)
}

#[test]
fn first_render_gate_precedes_selection_and_focus() {
    let mut s = Snapshot {
        companions: COMPANIONS,
        focused: true,
        parent_available: true,
        ..Default::default()
    };
    let mut app = owner();
    let mut f = app.commit(&s, today(), &Local);
    let View::NoSelection(g) = f.view() else {
        panic!("expected gate")
    };
    assert!(
        g.title_key == "tasks.title"
            && g.test_id == "empty-tasks"
            && g.heading_key == "tasks.emptyNoCompanionTitle"
    );
    assert!(
        g.description_key == "tasks.emptyNoCompanionDescription"
            && g.action_key == "tasks.emptyNoCompanionAction"
    );
    assert!(
        g.icon == ("checkbox-outline", 42, "blueText") && g.action_icon == ("add", 18, "ctaText")
    );
    assert!(g.use_safe_area && !g.show_bottom_fade && g.content_padding == "0");
    assert!(app.press(&f, Press::AddTask).is_none());
    assert!(
        app.press(&f, Press::AddCompanion)
            == Some(Intent::Navigate(Navigation::HomeStackAddCompanion))
    );
    assert!(app.take_effects(&mut f) == [Intent::Select(B)] && app.take_effects(&mut f).is_empty());
    s.selected = Field::Value(B);
    let mut f = app.commit(&s, today(), &Local);
    assert!(matches!(
        main(&f).phase,
        Phase::Loading {
            test_id: "tasks-loading"
        }
    ));
    assert!(app.take_effects(&mut f) == [Intent::Refresh(B)]);
    assert!(app.press(&f, Press::AddCompanion).is_none());
}

#[test]
fn default_depends_on_raw_selection_and_array_identity() {
    let mut app = owner();
    let mut s = Snapshot::default();
    let mut f = app.commit(&s, today(), &Local);
    assert!(app.take_effects(&mut f).is_empty() && app.press(&f, Press::AddCompanion).is_none());
    s.companions = COMPANIONS;
    s.identity.companions = 1;
    for selected in [Field::Omitted, Field::Null, Field::Value(Id(""))] {
        s.selected = selected;
        let mut f = app.commit(&s, today(), &Local);
        assert!(app.take_effects(&mut f) == [Intent::Select(B)]);
        let mut again = app.commit(&s, today(), &Local);
        assert!(app.take_effects(&mut again).is_empty());
    }
    s.identity.dispatch = 1;
    let mut f = app.commit(&s, today(), &Local);
    assert!(app.take_effects(&mut f) == [Intent::Select(B)]);
    s.selected = Field::Value(Id("missing"));
    let mut f = app.commit(&s, today(), &Local);
    assert!(app.take_effects(&mut f).is_empty() && matches!(f.view(), View::Main(_)));
}

#[test]
fn focus_refresh_is_edge_triggered_and_hydration_specific() {
    let mut app = owner();
    let both = [
        load(true, None),
        Load {
            companion: B,
            ..load(false, Some("x"))
        },
    ];
    let mut s = snapshot(&[]);
    for (focus, id, loads, dispatch, want) in [
        (false, A, &[][..], 0, false),
        (true, A, &[], 0, true),
        (true, A, &[], 0, false),
        (true, A, &both, 0, false),
        (true, B, &both, 0, true),
        (true, B, &both, 0, false),
        (true, B, &both, 1, true),
        (false, B, &both, 1, false),
        (true, B, &both, 1, true),
        (true, A, &both, 1, false),
        (true, A, &[], 1, true),
    ] {
        s.selected = Field::Value(id);
        s.focused = focus;
        s.loads = loads;
        s.loading = !s.loading;
        s.identity.dispatch = dispatch;
        let mut f = app.commit(&s, today(), &Local);
        assert!(
            app.take_effects(&mut f)
                == if want {
                    vec![Intent::Refresh(id)]
                } else {
                    vec![]
                }
        );
    }
}

#[test]
fn route_is_post_commit_and_clears_after_selecting_the_month() {
    let mut app = owner();
    let mut s = Snapshot {
        focused: true,
        auto_select_date: Field::Value("2024-03-31"),
        native_route_date: Some(d(5, 1)),
        ..snapshot(&[])
    };
    let mut f = app.commit(&s, today(), &Local);
    assert!(f.selection().selected == today() && main(&f).month.title == "February 2024");
    assert!(
        app.take_effects(&mut f)
            == [
                Intent::Refresh(A),
                Intent::SelectDate(d(3, 31)),
                Intent::SetMonth(d(3, 1)),
                Intent::ClearAutoSelectDate
            ]
    );
    let mut next = app.commit(&s, today(), &Local);
    assert!(app.take_effects(&mut next).is_empty());
    assert!(next.selection().selected == d(3, 31) && next.selection().current_month == d(3, 1));
    assert!(
        app.press(&next, Press::AddTask)
            == Some(Intent::Navigate(Navigation::AddTask {
                prefill_date: "2024-03-31".into()
            }))
    );
    s.identity.navigation = 1;
    let mut f = app.commit(&s, today(), &Local);
    assert!(app.take_effects(&mut f).len() == 3);
}

#[test]
fn date_only_rollover_native_input_and_invalid_routes() {
    let mut app = owner();
    for (value, native, want) in [
        ("2024-02-31", None, Some(d(3, 2))),
        ("2024-03-00", None, Some(d(2, 29))),
        ("0004-01-02", None, Date::new(1904, 1, 2)),
        ("2024-04-01T00:01Z", Some(d(3, 31)), Some(d(3, 31))),
        ("2024/03/31", Some(d(3, 31)), Some(d(3, 31))),
        ("2024-03/31", None, None),
        ("2024-AA-14", None, None),
        ("2024-13-01", None, Date::new(2025, 1, 1)),
        ("invalid", None, None),
        ("", Some(today()), None),
    ] {
        let s = Snapshot {
            auto_select_date: Field::Value(value),
            native_route_date: native,
            ..Default::default()
        };
        let mut f = app.commit(&s, today(), &Local);
        let effects = app.take_effects(&mut f);
        if let Some(date) = want {
            assert!(
                effects.first() == Some(&Intent::SelectDate(date))
                    && effects.last() == Some(&Intent::ClearAutoSelectDate)
            );
        } else {
            assert!(effects.is_empty())
        }
    }
}

#[test]
fn errors_outrank_loading_but_empty_requires_success() {
    for (hydrated, loading, failure, expected) in [
        (false, true, Some("x"), "error"),
        (true, false, Some(" "), "error"),
        (false, false, None, "loading"),
        (true, true, None, "loading"),
        (true, false, Some(""), "empty"),
        (true, false, None, "empty"),
    ] {
        let loads = [load(hydrated, failure)];
        let s = Snapshot {
            loading,
            loads: &loads,
            ..snapshot(&[])
        };
        let mut app = owner();
        let f = app.commit(&s, today(), &Local);
        let got = match &main(&f).phase {
            Phase::Error {
                test_id: "tasks-load-error",
            } => "error",
            Phase::Loading {
                test_id: "tasks-loading",
            } => "loading",
            Phase::Empty {
                title: "No tasks yet",
                description,
            } if description == "Start by adding a task for A" => "empty",
            _ => panic!("unexpected phase"),
        };
        assert_eq!(got, expected);
        assert!(app.press(&f, Press::Retry) == (expected == "error").then_some(Intent::Refresh(A)));
        assert!(app.press(&f, Press::More(0)).is_none());
    }
}

#[test]
fn safe_load_keys_and_missing_display_name() {
    for id in ["constructor", "prototype", "__proto__", "missing"] {
        let loads = [
            load(false, Some("x")),
            Load {
                companion: Id(id),
                ..load(true, (id != "missing").then_some("x"))
            },
        ];
        let f = owner().commit(
            &Snapshot {
                selected: Field::Value(Id(id)),
                loads: &loads,
                ..snapshot(&[])
            },
            today(),
            &Local,
        );
        assert!(
            matches!(&main(&f).phase,Phase::Empty{description,..} if description=="Start by adding a task for your companion")
        );
    }
    let blank = [Companion {
        id: A,
        name: "",
        avatar: None,
    }];
    let hydrated = [load(true, None)];
    let f = owner().commit(
        &Snapshot {
            loads: &hydrated,
            companions: &blank,
            ..snapshot(&[])
        },
        today(),
        &Local,
    );
    assert!(
        matches!(&main(&f).phase,Phase::Empty{description,..} if description=="Start by adding a task for your companion")
    );
}

#[test]
fn cached_other_day_has_sections_and_stale_retry() {
    let items = [series("1", "2024-01-31", None, None)];
    for stamp in [None, Some(0.0), Some(17.25)] {
        let loads = [Load {
            loaded_at: stamp,
            ..load(false, Some("x"))
        }];
        let mut app = owner();
        let f = app.commit(
            &Snapshot {
                loads: &loads,
                loading: true,
                ..snapshot(&items)
            },
            today(),
            &Local,
        );
        let r = ready(&f);
        let b = r.stale.as_ref().unwrap();
        assert!(b.last_loaded_at == stamp && b.test_id == "tasks-stale-banner");
        assert!(r.progress.is_none() && r.sections.iter().all(|c| c.count == 0));
        assert!(app.press(&f, Press::Retry) == Some(Intent::Refresh(A)));
        assert!(app.press(&f, Press::More(0)).is_none());
        let next = app.commit(&snapshot(&items), today(), &Local);
        assert!(ready(&next).stale.is_none() && app.press(&next, Press::Retry).is_none());
    }
}

#[test]
fn inclusive_recurrence_bounds_and_calendar_positions() {
    let daily = series("d", "2024-02-12", Some("daily"), Some("2024-02-14"));
    assert!(
        !daily.occurs_on(d(2, 11))
            && daily.occurs_on(d(2, 12))
            && daily.occurs_on(today())
            && !daily.occurs_on(d(2, 15))
    );
    let weekly = series("w", "2024-01-31", Some("weekly"), Some(""));
    assert!(weekly.occurs_on(today()) && !weekly.occurs_on(d(2, 15)));
    let monthly = series("m", "2024-01-31", Some("monthly"), None);
    assert!(monthly.occurs_on(d(3, 31)) && !monthly.occurs_on(d(2, 29)));
    for bad in ["2024-00-12", "2024-02-00", "2024-01-32", "!"] {
        assert!(!series("x", bad, Some("weekly"), None).occurs_on(today()));
    }
    for freq in [None, Some(""), Some("once"), Some("Weekly")] {
        let t = series("o", TODAY, freq, Some("2024-01-01"));
        assert!(t.occurs_on(today()) && !t.occurs_on(d(2, 21)));
    }
}

#[test]
fn marks_preserve_one_off_padding_and_month_only_series() {
    let data = [
        series("a", "2024-01-31", Some("once"), None),
        series("b", "2024-02-12", Some("daily"), Some("2024-02-14")),
        series("c", "2024-03-01", Some("other"), None),
        series("d", "2024-02-14", Some("weekly"), None),
        series("e", "2024-03-02", Some(""), None),
        series("f", "2024-02-04", Some("other"), None),
        series("g", "2024-02-12", None, None),
    ];
    let f = frame(&data);
    assert!(
        main(&f).dates_with_tasks
            == [
                "2024-01-31",
                "2024-02-12",
                "2024-02-13",
                "2024-02-14",
                "2024-02-21",
                "2024-02-28",
                "2024-03-02",
                "2024-02-04"
            ]
    );
    assert!(main(&f).month.days[3].disabled && main(&f).month.days[3].indicator);
    assert!(ready(&f).sections[0].count == 2);
}

#[test]
fn progress_includes_unknown_categories_and_rounds_half_up() {
    let mut data: Vec<_> = (0..8)
        .map(|_| task("a", "other", "cancelled", None))
        .collect();
    data[0].task.status = "cOmPlEtEd";
    let mut foreign = task("b", "health", "completed", None);
    foreign.task.companion_id = B;
    data.push(foreign);
    let f = frame(&data);
    let r = ready(&f);
    let p = r.progress.as_ref().unwrap();
    assert!(p.total == 8 && p.done == 1 && p.percent == 13 && p.fill_width == "13%");
    assert!(p.headline == "Today, 1 of 8 done" && p.date_label == "Wed 14 Feb");
    assert!(r.sections.iter().all(|s| !s.view_more));
    let items = [series("w", "2024-01-01", Some("daily"), None)];
    let f = Dashboard::mount(d(3, 3)).commit(&snapshot(&items), today(), &Local);
    let p = ready(&f).progress.as_ref().unwrap();
    assert!(p.headline == "Sunday, 0 of 1 done" && p.date_label == "Sun 3 Mar");
}

#[test]
fn populated_categories_first_then_fixed_order_and_view_more() {
    let data = [
        task("1", "custom", "pending", None),
        task("2", "dietary", "completed", None),
        task("3", "custom", "pending", None),
        task("4", "custom", "pending", None),
    ];
    let mut app = owner();
    let f = app.commit(&snapshot(&data), today(), &Local);
    let sections = &ready(&f).sections;
    assert!(sections.iter().map(|s| (s.title, s.count)).eq([
        ("Dietary", 1),
        ("Custom", 3),
        ("Health", 0),
        ("Hygiene", 0)
    ]));
    assert!(
        sections[1].recent_id == Some(Id("1"))
            && matches!(&sections[2].tile,Tile::Empty(t) if t=="No health tasks")
    );
    assert!(
        app.press(&f, Press::More(0))
            == Some(Intent::TasksList {
                category: "dietary"
            })
    );
    assert!(app.press(&f, Press::More(2)).is_none() && app.press(&f, Press::More(4)).is_none());
    assert!(app.press(&f, Press::Row(2, RowAction::Edit)).is_none());
}

#[test]
fn recent_prefers_only_pending_then_time_with_stable_ambiguous_ties() {
    let cases = [
        (
            ["completed", "OVERDUE", "PENDING", "pending"],
            [Some("01"), Some("00"), Some("10"), Some("10")],
            "2",
        ),
        (
            ["overdue", "completed", "cancelled", "IN_PROGRESS"],
            [Some("11"), Some("07"), Some("06"), Some("09")],
            "2",
        ),
        (
            ["pending"; 4],
            [Some("12"), None, Some("01"), Some("02")],
            "0",
        ),
        (
            ["pending"; 4],
            [Some("12"), Some("08"), None, Some("02")],
            "3",
        ),
        (
            ["completed", "pending", "pending", "pending"],
            [None, Some("12"), Some("08"), Some("07")],
            "3",
        ),
        (
            ["pending"; 4],
            [Some("11"), Some("12"), Some("09"), Some("")],
            "2",
        ),
    ];
    for (statuses, times, expected) in cases {
        let items = std::array::from_fn::<_, 4, _>(|i| {
            task(["0", "1", "2", "3"][i], "health", statuses[i], times[i])
        });
        let f = development_frame(&items);
        assert!(ready(&f).sections[0].recent_id == Some(Id(expected)));
    }
}

#[test]
fn shared_card_preserves_start_date_and_inert_callback_identity() {
    let mut item = series("q", "2024-02-07", Some("weekly"), None);
    item.task.details = Some(Details {
        handle: 7,
        task_type: Some("take-observational-tool"),
    });
    item.task.status = "CANCELLED";
    item.task.assigned_to = Some(Id("p"));
    item.task.subcategory = Some("none");
    let items = [item];
    let viewer = Viewer {
        parent_id: Some(Id("p")),
        first_name: Some("V"),
        avatar: Some(Avatar::Image(2)),
        ..Default::default()
    };
    let mut app = owner();
    let f = app.commit(
        &Snapshot {
            viewer: Some(&viewer),
            ..snapshot(&items)
        },
        today(),
        &Local,
    );
    let Tile::Card { props, .. } = &ready(&f).sections[0].tile else {
        panic!("expected a card")
    };
    assert!(
        props.date == "2024-02-07"
            && props.subcategory_label == Some("none")
            && props.assigned_to_name == Some("V")
    );
    assert!(
        props.assigned_to_avatar == viewer.avatar && props.companion_avatar == Some(Avatar::Empty)
    );
    assert!(
        !props.show_edit_action && !props.show_complete_button && props.has_completion_callback
    );
    for (action, nav) in [
        (RowAction::View, Navigation::TaskView(Id("q"))),
        (RowAction::Edit, Navigation::EditTask(Id("q"))),
        (RowAction::Observe, Navigation::ObservationalTool(Id("q"))),
    ] {
        assert!(app.press(&f, Press::Row(0, action)) == Some(Intent::Navigate(nav)));
    }
}

#[test]
fn null_props_and_missing_companion_do_not_forge_an_assignee() {
    let mut item = task("q", "custom", "pending", None);
    item.nulls = Nulls {
        assigned_to: true,
        time: true,
        details: true,
    };
    let data = [item, task("r", "health", "pending", Some(""))];
    let mut app = owner();
    let f = app.commit(&snapshot(&data), today(), &Local);
    let tiles = &ready(&f).sections;
    assert!(
        matches!(&tiles[1].tile,Tile::Card{props,time_null:true,details_null:true} if props.assigned_to_name.is_none())
    );
    assert!(
        matches!(&tiles[0].tile,Tile::Card{props,time_null:false,details_null:false} if props.assigned_to_name==Some("User") && props.time==Some(""))
    );
    assert!(app.press(&f, Press::Row(0, RowAction::Observe)).is_none());
    let f = app.commit(
        &Snapshot {
            companions: &[],
            ..snapshot(&data)
        },
        today(),
        &Local,
    );
    assert!(matches!(&ready(&f).sections[1].tile,Tile::Empty(t) if t=="No custom tasks"));
    assert!(app.press(&f, Press::More(1)) == Some(Intent::TasksList { category: "custom" }));
}

#[test]
fn scoped_controls_reject_replacements_and_obsolete_refreshes() {
    let s = Snapshot {
        focused: true,
        ..snapshot(&[])
    };
    let mut app = owner();
    let mut f = app.commit(&s, today(), &Local);
    let m = main(&f);
    assert!(
        m.title == "Tasks"
            && m.right_icon == "addIconDark"
            && m.content_padding == "3"
            && !m.show_vertical_indicator
    );
    assert!(
        m.selector.selected == Some(A)
            && m.selector.required_permission == "tasks"
            && m.selector.permission_label == "tasks"
            && !m.selector.show_add_button
    );
    for id in [None, Some(Id(""))] {
        assert!(app.press(&f, Press::Select(id)).is_none())
    }
    assert!(app.press(&f, Press::Select(Some(B))) == Some(Intent::Select(B)));
    let mut other = owner();
    other.commit(&s, today(), &Local);
    assert!(other.press(&f, Press::AddTask).is_none());
    app.commit(&s, today(), &Local);
    assert!(app.press(&f, Press::Select(Some(A))).is_none() && app.take_effects(&mut f).is_empty());
}

#[test]
fn date_strip_controls_obey_padding_and_anchor_on_first() {
    let mut edge = Dashboard::mount(Date::new(100, 1, 1).unwrap());
    let first = edge.commit(&snapshot(&[]), today(), &Local);
    assert!(edge.press(&first, Press::Previous).is_none());

    let mut app = owner();
    let s = snapshot(&[]);
    let f = app.commit(&s, today(), &Local);
    assert!(
        main(&f).auto_scroll
            && app.press(&f, Press::Day(0)).is_none()
            && app.press(&f, Press::Day(99)).is_none()
    );
    assert!(app.press(&f, Press::Day(32)) == Some(Intent::SelectDate(d(2, 29))));
    let f = app.commit(&s, today(), &Local);
    assert!(f.selection().selected == d(2, 29) && f.selection().current_month == today());
    assert!(app.press(&f, Press::Next) == Some(Intent::SetMonth(d(3, 1))));
    let f = app.commit(&s, today(), &Local);
    assert!(f.selection().selected == d(3, 1));
    assert!(app.press(&f, Press::Previous) == Some(Intent::SetMonth(d(2, 1))));
}

#[test]
fn mixed_missing_times_across_runs_match_the_original_recent_selector() {
    // Deterministic fixtures. Each expected index was recorded by executing
    // selectRecentTasksByCategory on the corresponding synthetic array.
    for ((mut seed, count, kinds, winner), native_winner) in [
        (585638479_u32, 72, 14, 0),
        (1731491524, 93, 14, 0),
        (3519289459, 70, 7, 47),
        (1667398293, 94, 14, 65),
        (1086459501, 131, 14, 0),
        (539468821, 316, 7, 7),
        (1543292063, 906, 7, 5),
        (1356169315, 422, 14, 0),
        (1150278499, 834, 14, 1),
        (3577468003, 310, 14, 0),
        (1386559104, 877, 7, 1),
        (1023818486, 378, 7, 0),
    ]
    .into_iter()
    .zip([2, 4, 1, 3, 22, 7, 5, 0, 1, 0, 8, 0])
    {
        let ids: Vec<_> = (0..count).map(|i| i.to_string()).collect();
        let rows: Vec<_> = ids
            .iter()
            .map(|id| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let x = (seed >> 10) % kinds;
                let status = if x < 7 { "pending" } else { "completed" };
                let time = [
                    None,
                    Some(""),
                    Some("01"),
                    Some("02"),
                    Some("03"),
                    Some("04"),
                    Some("05"),
                ][x as usize % 7];
                task(id, "custom", status, time)
            })
            .collect();
        let f = development_frame(&rows);
        assert!(ready(&f).sections[0].recent_id == Some(Id(&ids[winner])));
        let native = frame(&rows);
        assert!(ready(&native).sections[0].recent_id == Some(Id(&ids[native_winner])));
    }

    // Uneven natural runs, including a final singleton.
    for (lengths, expected, native_expected) in [(&[64, 1][..], 64, 64), (&[60, 45, 70][..], 0, 2)]
    {
        let ids: Vec<_> = (0..lengths.iter().sum::<usize>())
            .map(|i| i.to_string())
            .collect();
        let mut rows = Vec::new();
        for (i, len) in lengths.iter().enumerate() {
            for j in 0..*len {
                let time = (j != 2).then_some(["3", "2", "1"][i]);
                rows.push(task(&ids[rows.len()], "custom", "pending", time));
            }
        }
        let f = development_frame(&rows);
        assert!(ready(&f).sections[0].recent_id == Some(Id(&ids[expected])));
        let native = frame(&rows);
        assert!(ready(&native).sections[0].recent_id == Some(Id(&ids[native_expected])));
    }
}

#[test]
fn untimed_row_keeps_the_native_first_task_across_a_partial_order() {
    let rows = [
        task("late", "health", "pending", Some("12")),
        task("middle", "health", "pending", Some("08")),
        task("untimed", "health", "pending", None),
        task("early", "health", "pending", Some("02")),
    ];
    let native = frame(&rows);
    assert!(ready(&native).sections[0].recent_id == Some(Id("middle")));
    let development = development_frame(&rows);
    assert!(ready(&development).sections[0].recent_id == Some(Id("early")));
}
