use std::collections::HashSet;
use yc_mobile::task_list::*;

struct Utc;
impl Host for Utc {
    fn midnight_key(&self, date: Date) -> String {
        format!("{}T00:00:00.000Z", date.key())
    }
}
fn day(y: i32, m: u8, d: u8) -> Date {
    Date::new(y, m, d).unwrap()
}
fn today() -> Date {
    day(2024, 2, 14)
}
fn month(d: Date) -> Month {
    Month::new(
        Selection::new(Some(d), today()),
        today(),
        &HashSet::new(),
        &Utc,
    )
}
const COMPANIONS: &[Companion<'static>] = &[
    Companion {
        id: Id("b"),
        name: "B",
        avatar: None,
    },
    Companion {
        id: Id("a"),
        name: "A",
        avatar: Some(Avatar::Empty),
    },
    Companion {
        id: Id("a"),
        name: "A2",
        avatar: Some(Avatar::Image(2)),
    },
];
fn task(id: &'static str, status: &'static str, time: Option<&'static str>) -> Task<'static> {
    Task {
        id: Id(id),
        companion_id: Id("a"),
        category: "health",
        subcategory: None,
        title: "T",
        date: "2024-02-14",
        time,
        status,
        assigned_to: None,
        details: None,
    }
}
fn input<'a>(tasks: &'a [Task<'a>]) -> Snapshot<'a> {
    Snapshot {
        category: "health",
        companions: COMPANIONS,
        selected: Some(Id("a")),
        viewer: None,
        tasks,
        parent_available: true,
    }
}
fn list<'a>(s: &Snapshot<'a>) -> List<'a> {
    render(s, Selection::new(None, today()), today(), &Utc)
}
fn row<'s, 'a>(v: &'s List<'a>, n: usize) -> &'s Card<'a> {
    v.rows[n].card.as_ref().unwrap()
}

#[test]
fn civil_date_validates_leap_centuries_and_month_lengths() {
    for (y, m, d) in [
        (1900, 2, 29),
        (2100, 2, 29),
        (2025, 2, 29),
        (2024, 4, 31),
        (2001, 0, 1),
        (2002, 13, 1),
        (2020, 7, 0),
        (99, 1, 1),
        (10000, 1, 1),
    ] {
        assert!(Date::new(y, m, d).is_none());
    }
    assert!(day(2000, 2, 29).parts() == (2000, 2, 29));
    assert!(day(2025, 1, 3).key() == "2025-01-03");
    assert!(
        month(day(100, 1, 1)).previous.target.is_none()
            && month(day(9999, 12, 31)).next.target.is_none()
    );
}

#[test]
fn seed_day_and_month_updates_have_different_targets() {
    let mut s = Selection::new(None, today());
    assert!(s.selected == today() && s.current_month == today());
    let last = day(2024, 1, 31);
    s.select(last);
    assert!(s.current_month == today() && s.selected == last);
    s.change_month(last);
    assert!(s.current_month == last && s.selected == day(2024, 1, 1));
    let m = month(last);
    assert!(m.previous.target == Some(day(2023, 12, 1)) && m.next.target == Some(day(2024, 2, 1)));
    assert!(month(day(2024, 3, 31)).previous.target == m.next.target);
    assert!(month(day(2023, 12, 31)).next.target == Some(s.selected));
}

#[test]
fn grid_pads_sunday_through_saturday_and_keeps_native_keys() {
    let m = month(day(2024, 2, 29));
    assert!(m.title == "February 2024" && m.days.len() == 35 && m.initial_scroll_index == Some(32));
    let a = &m.days[0];
    let b = &m.days[34];
    assert!(
        a.key == "2024-01-28T00:00:00.000Z" && a.month_name == "January" && a.day_name == "Sun"
    );
    assert!(b.day_name == "Sat" && b.key == "2024-03-02T00:00:00.000Z" && b.day_number == "02");
    assert!(a.disabled && a.press().is_none() && b.press().is_none());
    assert!(m.days[17].today && m.days[17].press() == Some(today()));
    assert!(m.days[32].selected && !m.days[32].today);
    assert!(month(day(2015, 2, 1)).days.len() == 28);
    assert!(month(day(2020, 8, 1)).days.len() == 42);
    assert!(Month::layout(3) == (70.5, 235.5));
}

#[test]
fn radio_labels_distinguish_selected_indicators_and_padding() {
    let marks = HashSet::from(["2024-01-31", "2024-02-01", "2024-02-14"]);
    let mut s = Selection::new(None, today());
    let m = Month::new(s, today(), &marks, &Utc);
    assert!(m.previous.label == "Previous month" && m.previous.image == "leftArrowIcon");
    assert!(m.next.label == "Next month" && m.next.image == "rightArrowIcon");
    assert!(
        Month::DAY_ROLE == "radio" && Month::ARROW_ROLE == "button" && Month::ACTIVE_OPACITY == 0.7
    );
    assert!(m.days[3].disabled && m.days[3].indicator);
    assert!(m.days[4].accessibility_label == "Thu 1, has tasks" && m.days[4].indicator);
    assert!(m.days[5].accessibility_label == "Fri 2" && !m.days[5].has_task);
    assert!(m.days[17].accessibility_label == "Wed 14, has tasks" && !m.days[17].indicator);
    s.select(day(2024, 1, 31));
    let m = Month::new(s, today(), &marks, &Utc);
    assert!(m.initial_scroll_index == Some(3) && m.days[3].selected && !m.days[3].indicator);
}

fn timer(e: &TimerIntent, delay: u32) -> Timer {
    let TimerIntent::Schedule { timer, after_ms } = e else {
        panic!("expected a timer")
    };
    assert_eq!(*after_ms, delay);
    timer.clone()
}
fn cleared(e: &TimerIntent, expected: &Timer) -> bool {
    matches!(e,TimerIntent::Clear(t) if t==expected)
}

#[test]
fn scroll_fires_both_independent_handles_once() {
    let mut scroll = Scroll::default();
    let m = month(today());
    let effects = scroll.sync(&m, true, true);
    assert_eq!(effects.len(), 2);
    let first = timer(&effects[0], 100);
    let second = timer(&effects[1], 400);
    assert!(first != second);
    for token in [&first, &second] {
        let v = scroll.fire(token, true).unwrap();
        assert!(v.index == 17 && v.view_position == 0.5 && v.animated);
        assert!(scroll.fire(token, true).is_none());
    }
    assert!(Scroll::failed(4) == ("ScrollToIndex failed:", 4));
    assert!(scroll.sync(&m, true, true).is_empty());
    let clear = scroll.unmount();
    assert!(cleared(&clear[0], &first) && cleared(&clear[1], &second));
}

#[test]
fn cleanup_precedes_replacement_and_rejects_late_or_foreign_ticks() {
    let mut scroll = Scroll::default();
    let m = month(today());
    let start = scroll.sync(&m, true, true);
    let old = timer(&start[0], 100);
    let old2 = timer(&start[1], 400);
    let next = scroll.sync(&month(day(2024, 2, 15)), true, true);
    assert!(next.len() == 4 && cleared(&next[0], &old) && cleared(&next[1], &old2));
    assert!(scroll.fire(&old, true).is_none() && scroll.fire(&old2, true).is_none());
    let a = timer(&next[2], 100);
    let b = timer(&next[3], 400);
    let mut other = Scroll::default();
    other.sync(&m, true, true);
    assert!(other.fire(&a, true).is_none() && scroll.fire(&a, true).unwrap().index == 18);
    let clear = scroll.unmount();
    assert!(
        cleared(&clear[1], &b) && scroll.fire(&b, true).is_none() && scroll.unmount().is_empty()
    );
}

#[test]
fn scroll_effect_tracks_auto_length_and_index_only() {
    let mut s = Scroll::default();
    let m = month(today());
    assert!(s.sync(&m, false, true).is_empty());
    assert!(s.sync(&m, true, false).is_empty());
    assert!(s.sync(&m, true, true).is_empty());
    let mut selection = Selection::new(None, today());
    selection.select(day(2024, 4, 1));
    let outside = Month::new(selection, today(), &HashSet::new(), &Utc);
    assert!(outside.initial_scroll_index.is_none() && s.sync(&outside, true, true).is_empty());
    let e = s.sync(&m, true, true);
    let a = timer(&e[0], 100);
    assert!(s.fire(&a, false).is_none() && s.fire(&a, true).is_none());
    let same = month(day(2024, 3, 13));
    assert!(same.initial_scroll_index == Some(17) && same.days.len() == 42);
    let effects = s.sync(&same, true, true);
    assert!(effects.len() == 4);
    let marked = Month::new(
        Selection::new(Some(day(2024, 3, 13)), today()),
        today(),
        &HashSet::from(["2024-03-13"]),
        &Utc,
    );
    assert!(s.sync(&marked, true, true).is_empty());
    assert!(s.sync(&marked, false, true).len() == 2);
}

#[test]
fn category_selector_status_date_time_and_stable_ties() {
    let ordered = [
        task("first", "pending", Some("00:01")),
        task("last", "pending", None),
    ];
    assert!(
        by_category(&input(&ordered), &Utc)
            .iter()
            .map(|t| t.id.0)
            .eq(["first", "last"])
    );
    let tasks = [
        task("z", "cancelled", Some("00:01")),
        task("x", "completed", None),
        task("q", "PENDING", None),
        task("r", "in_progress", Some("")),
        task("a", "OVERDUE", Some("09:00")),
        task("b", "pending", Some("09:00")),
        task("c", "pending", Some("08:59")),
        Task {
            date: "2024-02-15",
            ..task("d", "pending", None)
        },
        Task {
            date: "2023-02-15",
            ..task("e", "overdue", None)
        },
        task("f", "unknown", Some("12:00")),
        task("g", "completed", Some("12:00")),
        task("h", " pending", Some("01:00")),
        Task {
            category: "dietary",
            ..task("i", "pending", None)
        },
        Task {
            companion_id: Id("b"),
            ..task("j", "pending", None)
        },
    ];
    let s = input(&tasks);
    assert!(
        by_category(&s, &Utc)
            .iter()
            .map(|t| t.id.0)
            .eq(["d", "c", "a", "b", "q", "r", "e", "h", "f", "g", "x", "z"])
    );
    assert!(tasks[0].id == Id("z"));
    let v = list(&s);
    assert!(
        v.rows
            .iter()
            .map(|r| r.key.0)
            .eq(["c", "a", "b", "q", "r", "h", "f", "g", "x", "z"])
    );
    assert!(v.dates_with_tasks == ["2024-02-15", "2024-02-14", "2023-02-15"]);
    assert!(v.month.days[18].indicator && v.month.days[17].has_task);
    assert!(row(&v, 3).time.is_none() && row(&v, 4).time == Some(""));
}

#[test]
fn host_collation_and_literal_date_matching() {
    struct Locale;
    impl Host for Locale {
        fn compare(&self, x: &str, y: &str) -> std::cmp::Ordering {
            x.to_lowercase().cmp(&y.to_lowercase())
        }
        fn midnight_key(&self, date: Date) -> String {
            format!("K{}", date.key())
        }
    }
    let tasks = [
        task("p", "pending", Some("Z")),
        task("q", "pending", Some("a")),
        Task {
            date: "2024-2-14",
            ..task("r", "pending", None)
        },
    ];
    let v = render(
        &input(&tasks),
        Selection::new(None, today()),
        today(),
        &Locale,
    );
    assert!(v.rows.iter().map(|r| r.key.0).eq(["q", "p"]));
    assert!(v.month.days[17].key == "K2024-02-14" && v.dates_with_tasks.len() == 2);
}

#[test]
fn selection_is_explicit_and_never_inferred_from_membership() {
    let tasks = [
        task("a", "pending", None),
        Task {
            companion_id: Id("b"),
            ..task("b", "pending", None)
        },
        Task {
            companion_id: Id(""),
            ..task("c", "pending", None)
        },
    ];
    let mut s = input(&tasks);
    for (selected, key) in [(None, "none-2024-02-14"), (Some(Id("")), "-2024-02-14")] {
        s.selected = selected;
        let v = list(&s);
        assert!(v.extra_data == key && v.dates_with_tasks.is_empty() && v.rows.is_empty());
        let c = &v.companion_selector;
        assert!(c.selected == selected && c.companions.len() == 3 && !c.show_add_button);
        assert!(c.required_permission == "tasks" && c.permission_label == "tasks");
        assert!(c.select(None).is_none() && c.select(Some(Id(""))).is_none());
        assert!(c.select(Some(Id("b"))) == Some(SelectCompanion(Id("b"))));
    }
    s.selected = Some(Id("b"));
    let v = list(&s);
    assert!(
        v.extra_data == "b-2024-02-14" && v.rows.len() == 1 && row(&v, 0).companion_name == "B"
    );
    assert!(v.companion_selector.select(s.selected) == Some(SelectCompanion(Id("b"))));
}

#[test]
fn missing_companion_preserves_null_row_and_marks() {
    let tasks = [task("r", "completed", None)];
    for companions in [&COMPANIONS[..1], &[]] {
        let v = list(&Snapshot {
            companions,
            ..input(&tasks)
        });
        assert!(
            v.empty.is_none()
                && v.rows.len() == 1
                && v.rows[0].key == Id("r")
                && v.rows[0].card.is_none()
        );
        assert!(v.month.days[17].has_task && v.dates_with_tasks == ["2024-02-14"]);
    }
}

#[test]
fn add_companion_cta_needs_parent_but_keeps_its_label() {
    for parent_available in [true, false] {
        let v = list(&Snapshot {
            companions: &[],
            parent_available,
            ..input(&[])
        });
        let h = v.header;
        assert!(
            !h.glass
                && h.back == Navigation::GoBack
                && h.right_press.is_none()
                && h.right_icon.is_none()
        );
        assert!(h.right_accessibility_key == "tasks.addTaskAccessibilityLabel");
        let empty = v.empty.unwrap();
        assert!(
            empty.title_key == "tasks.emptyNoCompanionTitle" && empty.category_argument.is_none()
        );
        assert!(
            empty.description_key == "tasks.emptyNoCompanionDescription"
                && empty.action_key == "tasks.addCompanion"
        );
        assert!(empty.navigation == parent_available.then_some(Navigation::HomeStackAddCompanion));
    }
}

#[test]
fn localized_empty_interpolation_and_header_share_selected_prefill() {
    for (category, label) in [
        ("health", "Health"),
        ("hygiene", "Hygiene"),
        ("dietary", "Dietary"),
        ("custom", "Custom"),
        ("Odd", "Odd"),
    ] {
        let mut selection = Selection::new(None, today());
        selection.change_month(day(2025, 1, 28));
        let v = render(
            &Snapshot {
                category,
                selected: None,
                ..input(&[])
            },
            selection,
            today(),
            &Utc,
        );
        let empty = v.empty.unwrap();
        assert!(
            v.header.title == format!("{label} tasks")
                && v.header.right_icon == Some("addIconDark")
        );
        assert!(
            empty.title_key == "tasks.emptyCategoryTitle"
                && empty.category_argument == Some(label.to_lowercase())
        );
        assert!(
            empty.description_key == "tasks.emptyCategoryDescription"
                && empty.action_key == "tasks.addTask"
        );
        assert!(
            v.header.right_press == empty.navigation
                && empty.navigation
                    == Some(Navigation::AddTask {
                        prefill_date: "2025-01-01".into()
                    })
        );
        assert!(v.auto_scroll && !v.show_vertical_indicator);
    }
}

#[test]
fn card_raw_props_and_actions_remain_independent_of_status() {
    for (status, edit, complete) in [
        ("pending", true, true),
        ("PENDING ", true, false),
        ("Completed", false, false),
        ("cancelled", false, false),
        ("OVERDUE", true, false),
        ("IN_PROGRESS", true, false),
    ] {
        let tasks = [Task {
            subcategory: Some("none"),
            details: Some(Details {
                handle: 8,
                task_type: Some("take-observational-tool"),
            }),
            ..task("r", status, Some("07:00"))
        }];
        let v = list(&input(&tasks));
        let c = row(&v, 0);
        assert!(
            c.title == "T"
                && c.status == status
                && c.category == "health"
                && c.category_label == "Health"
                && c.subcategory_label == Some("none")
        );
        assert!(
            c.date == "2024-02-14"
                && c.time == Some("07:00")
                && c.companion_name == "A"
                && c.companion_avatar == Some(Avatar::Empty)
        );
        assert!(
            c.details.unwrap().handle == 8
                && c.on_take == Some(Navigation::ObservationalTool(Id("r")))
        );
        assert!(
            c.on_edit == Navigation::EditTask(Id("r"))
                && c.on_view == Navigation::TaskView(Id("r"))
                && c.has_completion_callback
        );
        assert!(c.show_edit_action == edit && c.show_complete_button == complete);
    }
}

#[test]
fn observation_requires_both_the_category_and_discriminator() {
    for (category, kind) in [
        ("custom", Some("take-observational-tool")),
        ("health", None),
        ("health", Some("other")),
    ] {
        let tasks = [Task {
            category,
            subcategory: Some(""),
            details: Some(Details {
                handle: 1,
                task_type: kind,
            }),
            ..task("x", "pending", None)
        }];
        let v = list(&Snapshot {
            category,
            ..input(&tasks)
        });
        assert!(row(&v, 0).on_take.is_none() && row(&v, 0).subcategory_label.is_none());
    }
}

#[test]
fn assignment_prefers_parent_and_matches_absent_values() {
    let viewer = Viewer {
        parent_id: Some(Id("")),
        id: Some(Id("u")),
        first_name: Some("First"),
        avatar: Some(Avatar::Image(4)),
    };
    let tasks = [
        Task {
            assigned_to: Some(Id("")),
            ..task("1", "pending", None)
        },
        Task {
            assigned_to: viewer.id,
            ..task("2", "pending", None)
        },
        task("3", "pending", None),
    ];
    let v = list(&Snapshot {
        viewer: Some(&viewer),
        ..input(&tasks)
    });
    assert!(
        row(&v, 0).assigned_to_name == Some("First")
            && row(&v, 0).assigned_to_avatar == viewer.avatar
    );
    assert!(
        row(&v, 1).assigned_to_name.is_none()
            && row(&v, 1).assigned_to_avatar.is_none()
            && row(&v, 2).assigned_to_name.is_none()
    );
    let fallback = Viewer {
        parent_id: None,
        first_name: Some(""),
        ..viewer
    };
    let v = list(&Snapshot {
        viewer: Some(&fallback),
        ..input(&tasks)
    });
    assert!(
        row(&v, 1).assigned_to_name == Some("User")
            && row(&v, 1).assigned_to_avatar == fallback.avatar
    );
    let v = list(&input(&tasks));
    assert!(row(&v, 2).assigned_to_name == Some("User") && row(&v, 2).assigned_to_avatar.is_none());
}
