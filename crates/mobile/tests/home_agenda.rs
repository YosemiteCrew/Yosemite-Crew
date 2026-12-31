use std::ptr;
use yc_mobile::home_agenda::{
    Appointment, Avatar, Callback, Card, Companion, Details, Display, EmptyTile,
    Id::{Alias, Empty, Missing, Null},
    LocalDay, Task, TaskSelection, Upcoming, User, build_upcoming_tasks, next_upcoming_appointment,
    resolve_category_label, select_next_upcoming_task, select_upcoming_tasks,
};

const DAY: LocalDay<'static> = LocalDay("2028-02-29");

fn task(id: u32) -> Task<'static> {
    Task {
        id: Alias(id),
        companion_id: Alias(0),
        assigned_to: Missing,
        status: "pending",
        date: DAY.0,
        time: None,
        title: "T",
        category: "custom",
        subcategory: None,
        details: None,
    }
}

fn display() -> Display<'static> {
    Display {
        has_companions: true,
        task_access: true,
        ..Default::default()
    }
}

fn card<'a>(d: Display<'a>, t: &'a Task<'a>) -> Card<'a> {
    let Upcoming::Card(c) = build_upcoming_tasks(d, Some(t)) else {
        panic!("expected card")
    };
    c
}

fn tile<'a>(d: Display<'a>, t: Option<&'a Task<'a>>) -> EmptyTile {
    let Upcoming::Empty(e) = build_upcoming_tasks(d, t) else {
        panic!("expected empty tile")
    };
    e
}

#[test]
fn companion_target_is_required_and_filters_before_ordering() {
    let items = [
        Task {
            companion_id: Empty,
            ..task(1)
        },
        Task {
            companion_id: Alias(1),
            time: Some("00:00"),
            ..task(2)
        },
        task(3),
    ];
    for target in [Empty, Missing, Null, Alias(9)] {
        assert!(select_upcoming_tasks(&items, target, DAY, str::cmp).is_empty());
        assert!(select_next_upcoming_task(&items, target, DAY, str::cmp).is_none());
    }
    for (target, index) in [(Alias(0), 2), (Alias(1), 1)] {
        let rows = select_upcoming_tasks(&items, target, DAY, str::cmp);
        assert!(rows.len() == 1 && ptr::eq(rows[0], &items[index]));
        assert!(ptr::eq(
            rows[0],
            select_next_upcoming_task(&items, target, DAY, str::cmp).unwrap()
        ));
    }
}

#[test]
fn local_day_includes_earlier_times_and_pending_is_case_insensitive() {
    let items = [
        Task {
            date: "2028-02-28",
            time: Some("23:59"),
            ..task(1)
        },
        Task {
            status: "PENDING",
            time: Some("00:00"),
            ..task(2)
        },
        Task {
            date: "2028-03-01",
            status: "peNdiNg",
            ..task(3)
        },
        Task {
            status: "PENDING ",
            ..task(4)
        },
        Task {
            status: "in_progress",
            ..task(5)
        },
        Task {
            status: "COMPLETED",
            ..task(6)
        },
        Task {
            status: "overdue",
            ..task(7)
        },
    ];
    let rows = select_upcoming_tasks(&items, Alias(0), DAY, str::cmp);
    assert!(rows.iter().map(|t| t.id).eq([Alias(2), Alias(3)]));
    let tomorrow = LocalDay("2028-03-01");
    assert!(
        select_next_upcoming_task(&items, Alias(0), tomorrow, str::cmp)
            .unwrap()
            .id
            == Alias(3)
    );
}

#[test]
fn chronological_order_keeps_collisions_and_untimed_input_order() {
    let rows = [
        task(5),
        Task {
            time: Some(""),
            ..task(5)
        },
        Task {
            time: Some("10:00"),
            ..task(5)
        },
        Task {
            time: Some("09:00"),
            ..task(5)
        },
        Task {
            time: Some("09:00"),
            ..task(5)
        },
        Task {
            date: "2028-03-01",
            time: Some("00:00"),
            ..task(5)
        },
        Task {
            time: Some("09:00:00"),
            ..task(5)
        },
    ];
    let sorted = select_upcoming_tasks(&rows, Alias(0), DAY, str::cmp);
    assert_eq!(sorted.len(), 7);
    for (row, i) in sorted.into_iter().zip([3, 4, 6, 2, 0, 1, 5]) {
        assert!(ptr::eq(row, &rows[i]));
    }
    assert!(ptr::eq(
        select_next_upcoming_task(&rows, Alias(0), DAY, str::cmp).unwrap(),
        &rows[3]
    ));
    assert_eq!(rows[1].time, Some(""));
}

#[test]
fn no_companions_and_restricted_override_content_and_have_no_button() {
    let t = task(1);
    for next in [Some(&t), None] {
        let missing = tile(Display::default(), next);
        assert_eq!(
            (missing.key, missing.title, missing.subtitle),
            (
                "tasks",
                "No companions yet",
                "Add a companion to see upcoming tasks here."
            )
        );
        assert!(missing.button.is_none());
        let restricted = tile(
            Display {
                task_access: false,
                ..display()
            },
            next,
        );
        assert_eq!(
            (restricted.key, restricted.title, restricted.subtitle),
            (
                "tasks",
                "Tasks restricted",
                "Ask the primary parent to enable tasks access for you."
            )
        );
        assert!(restricted.button.is_none());
    }
}

#[test]
fn empty_schedule_exposes_the_open_tasks_button() {
    let e = tile(display(), None);
    assert_eq!(
        (e.key, e.title, e.subtitle),
        (
            "tasks",
            "No upcoming tasks",
            "Create a task to stay on track."
        )
    );
    let b = e.button.unwrap();
    assert!(b.on_press == Callback::OpenTasks);
    assert_eq!(
        (b.test_id, b.label, b.role, b.active_opacity),
        ("tasks-empty-tile", e.title, "button", 0.85)
    );
    assert_eq!(
        serde_json::to_value(b.active_opacity).unwrap(),
        serde_json::json!(0.85)
    );
    assert_eq!(EmptyTile::GLASS_EFFECT, "clear");
}

#[test]
fn category_labels_preserve_unrecognized_input() {
    for (key, label) in [
        ("health", "Health"),
        ("hygiene", "Hygiene"),
        ("dietary", "Dietary"),
        ("custom", "Custom"),
        ("HEALTH", "HEALTH"),
        ("other", "other"),
        ("", ""),
    ] {
        assert_eq!(resolve_category_label(key), label);
        assert_eq!(
            card(
                display(),
                &Task {
                    category: key,
                    ..task(1)
                }
            )
            .category_label,
            label
        );
    }
}

#[test]
fn first_matching_companion_keeps_empty_name_and_opaque_avatar() {
    let t = task(1);
    let list = [
        Companion {
            id: Alias(2),
            name: Some("X"),
            avatar: Avatar::Reference(4),
        },
        Companion {
            id: Alias(0),
            name: Some(""),
            avatar: Avatar::Reference(0),
        },
        Companion {
            id: Alias(0),
            name: Some("Z"),
            avatar: Avatar::Null,
        },
    ];
    let c = card(
        Display {
            companions: &list,
            ..display()
        },
        &t,
    );
    assert_eq!(c.companion_name, "");
    assert!(c.companion_avatar == Avatar::Reference(0));
    let c = card(
        Display {
            companions: &list[2..],
            ..display()
        },
        &t,
    );
    assert_eq!(c.companion_name, "Z");
    assert!(c.companion_avatar == Avatar::Missing);
    let c = card(display(), &t);
    assert_eq!(c.companion_name, "Companion");
    assert!(c.companion_avatar == Avatar::Missing);
}

#[test]
fn self_assignment_distinguishes_undefined_null_and_empty() {
    let t = task(1);
    let anonymous = card(display(), &t).assigned_to.unwrap();
    assert_eq!(anonymous.name, "User");
    assert!(anonymous.avatar == Avatar::Missing);
    for (parent_id, id, assigned_to, expected) in [
        (Null, Missing, Null, false),
        (Missing, Null, Null, true),
        (Empty, Alias(2), Alias(2), false),
        (Empty, Alias(2), Empty, true),
        (Alias(1), Alias(2), Alias(2), false),
        (Alias(1), Alias(2), Alias(1), true),
        (Null, Alias(2), Alias(2), true),
    ] {
        let user = User {
            parent_id,
            id,
            first_name: Some(""),
            avatar: Avatar::Null,
        };
        let d = Display {
            auth_user: Some(user),
            ..display()
        };
        let t = Task {
            assigned_to,
            ..task(1)
        };
        let c = card(d, &t);
        assert_eq!(c.assigned_to.is_some(), expected);
        if let Some(a) = c.assigned_to {
            assert_eq!(a.name, "User");
            assert!(a.avatar == Avatar::Null);
        }
    }
}

#[test]
fn selected_card_borrows_original_details_and_user_values() {
    let items = [Task {
        assigned_to: Alias(7),
        title: "T2",
        time: Some(""),
        subcategory: Some(""),
        details: Some(Details {
            reference: 55,
            task_type: None,
        }),
        ..task(1)
    }];
    let user = User {
        id: Alias(7),
        first_name: Some(" Y "),
        avatar: Avatar::Reference(12),
        ..Default::default()
    };
    let selected = select_next_upcoming_task(&items, Alias(0), DAY, str::cmp);
    let Upcoming::Card(c) = build_upcoming_tasks(
        Display {
            auth_user: Some(user),
            ..display()
        },
        selected,
    ) else {
        panic!("expected card")
    };
    assert!(ptr::eq(c.task, &items[0]));
    assert!(ptr::eq(
        c.task.details.as_ref().unwrap(),
        items[0].details.as_ref().unwrap()
    ));
    assert_eq!(
        (c.task.title, c.task.time, c.task.subcategory),
        ("T2", Some(""), Some(""))
    );
    let a = c.assigned_to.unwrap();
    assert_eq!(a.name, " Y ");
    assert!(a.avatar == Avatar::Reference(12));
}

#[test]
fn observational_callback_reuses_view_only_for_exact_health_discriminator() {
    for (category, tag, present) in [
        ("health", Some("take-observational-tool"), true),
        ("hygiene", Some("take-observational-tool"), false),
        ("health", Some("TAKE-OBSERVATIONAL-TOOL"), false),
        ("health", None, false),
    ] {
        let t = Task {
            category,
            details: Some(Details {
                reference: 1,
                task_type: tag,
            }),
            ..task(9)
        };
        let c = card(display(), &t);
        assert!(c.on_view == Callback::View(Alias(9)));
        assert!(c.on_observational_tool == present.then_some(c.on_view));
    }
}

#[test]
fn completion_callback_remains_bound_when_button_is_hidden() {
    for (status, show) in [
        ("pEnDiNg", true),
        ("completed", false),
        ("CANCELLED", false),
    ] {
        let t = Task {
            status,
            category: "health",
            ..task(7)
        };
        let c = card(display(), &t);
        assert!(c.show_edit_action && c.on_edit == Callback::Edit(Alias(7)));
        assert!(c.on_complete == Callback::Complete(Alias(7)));
        assert_eq!(c.show_complete_button, show);
        assert!(c.on_observational_tool.is_none());
    }
}

fn ap<'a>(
    reference: u32,
    status: &'a str,
    date: &'a str,
    time: Option<&'a str>,
) -> Appointment<'a> {
    Appointment {
        reference,
        status,
        date,
        time,
    }
}

#[test]
fn appointment_priorities_dominate_dates_in_both_input_orders() {
    assert!(next_upcoming_appointment(&[]).is_none());
    let statuses = [
        "UPCOMING",
        "IN_PROGRESS",
        "CHECKED_IN",
        "PAID",
        "CONFIRMED",
        "RESCHEDULED",
        "REQUESTED",
        "upcoming",
    ];
    for pair in statuses.windows(2) {
        let mut items = [
            ap(1, pair[1], "2027-01-01", None),
            ap(2, pair[0], "2028-01-01", None),
        ];
        for _ in 0..2 {
            assert_eq!(next_upcoming_appointment(&items).unwrap().reference, 2);
            items.reverse();
        }
    }
}

#[test]
fn equal_status_ranks_use_utc_then_original_order() {
    for (a, b) in [
        ("SCHEDULED", "CONFIRMED"),
        ("CONFIRMED", "SCHEDULED"),
        ("UNKNOWN", "OTHER"),
    ] {
        let items = [
            ap(0, a, "2028-03-01", None),
            ap(1, b, "2028-02-29", Some("00:00:00.001")),
            ap(2, a, "2028-02-29", None),
            ap(3, b, "2028-02-29", Some("00:00:00")),
        ];
        assert!(ptr::eq(
            next_upcoming_appointment(&items).unwrap(),
            &items[2]
        ));
        assert!(ptr::eq(
            next_upcoming_appointment(&items[..2]).unwrap(),
            &items[1]
        ));
        assert_eq!(items[0].reference, 0);
    }
}

#[test]
fn utc_midnight_rollover_and_fractional_precision() {
    for (date, left, next_date, right, expected) in [
        ("2000-02-29", "24:00", "2000-03-01", "00:00", 1),
        ("2100-02-28", "24:00:00", "2100-03-01", "00:00", 1),
        ("2027-12-31", "24:00", "2028-01-01", "00:00", 1),
        ("2028-02-29", "24:00", "2028-02-29", "23:59", 2),
        (
            "2028-03-01",
            "00:00:00.1099",
            "2028-03-01",
            "00:00:00.109",
            1,
        ),
        (
            "2028-03-01",
            "00:00:00.109",
            "2028-03-01",
            "00:00:00.108",
            2,
        ),
        ("2028-03-01", "00:00:00.123", "2028-03-01", "00:00:00.12", 2),
        ("2028-03-01", "00:00:00.2", "2028-03-01", "00:00:00.19", 2),
        ("2028-03-01", "09:01", "2028-03-01", "09:00:59", 2),
    ] {
        let items = [
            ap(1, "PAID", date, Some(left)),
            ap(2, "PAID", next_date, Some(right)),
        ];
        assert_eq!(
            next_upcoming_appointment(&items).unwrap().reference,
            expected
        );
    }
}

#[test]
fn mobile_times_preserve_invalid_entries_and_normalize_numeric_overflow() {
    // All pairs include a valid card at 22:30. An unparseable second
    // entry ties it, while a numeric overflow can still be earlier.
    for (date, time, expected) in [
        ("2028-02-29", "", 1),
        ("2028-02-29", "9:11", 2),
        ("2028-02-29", "12", 1),
        ("2028-02-29", "12:7", 2),
        ("2028-02-29", "03:40:1", 2),
        ("2028-02-2x", "01:00", 1),
        ("2028-0x-20", "01:00", 1),
        ("2028-02-29", "10:59:54.", 1),
        ("2028-02-29", "15:00:03.abc", 1),
        ("2028-02-29", "24:01", 1),
        ("2028-02-29", "17:60", 2),
        ("2028-02-29", "12:08:00:01", 1),
        ("2028-02-29", "25:30", 1),
        ("2028-02-29", "10:30:60", 2),
        ("2100-02-29", "00:00", 1),
        ("2028-13-20", "01:00", 1),
        ("2028-00-01", "01:00", 2),
        ("2028-01-00", "01:00", 2),
        ("x", "01:00", 1),
        ("x-1", "12:40", 1),
        ("202a-02-29", "00:00", 1),
    ] {
        let items = [
            ap(1, "PAID", "2028-02-29", Some("22:30")),
            ap(2, "PAID", date, Some(time)),
        ];
        assert_eq!(
            next_upcoming_appointment(&items).unwrap().reference,
            expected,
            "{date} {time}"
        );
    }
}

#[test]
fn utc_day_overflow_and_invalid_comparison_boundaries() {
    let items = [
        ap(1, "PAID", "2028-02-30", Some("11:45")),
        ap(2, "PAID", "2028-03-01", Some("10:45")),
        ap(3, "PAID", "2028-01-01", Some("")),
        ap(4, "PAID", "2028-01-01", None),
    ];
    assert_eq!(next_upcoming_appointment(&items[..2]).unwrap().reference, 2);
    assert_eq!(next_upcoming_appointment(&items[1..]).unwrap().reference, 2);
    assert_eq!(next_upcoming_appointment(&items[2..]).unwrap().reference, 3);
}

#[test]
fn the_mounted_home_resamples_today_only_for_a_new_list_or_target() {
    let mut next = task(2);
    next.date = "2028-03-01";
    let mut other = task(3);
    other.date = next.date;
    other.companion_id = Alias(1);
    let tomorrow = LocalDay(next.date);
    let items = [task(1), next, other];
    let mut home = TaskSelection::default();
    let mut selected = |generation, target, day| {
        home.select(&items, generation, target, day, str::cmp)
            .map(|row| row.id)
    };
    assert!(selected(1, Alias(0), DAY) == Some(Alias(1)));
    assert!(selected(1, Alias(0), tomorrow) == Some(Alias(1)));
    assert!(selected(2, Alias(0), tomorrow) == Some(Alias(2)));
    assert!(selected(2, Alias(1), tomorrow) == Some(Alias(3)));
    assert!(selected(2, Missing, tomorrow).is_none());
    assert!(selected(2, Alias(0), DAY) == Some(Alias(1)));
    let mut remounted = TaskSelection::default();
    let current = remounted.select(&items, 2, Alias(0), tomorrow, str::cmp);
    assert!(current.is_some_and(|row| row.id == Alias(2)));
}

#[test]
fn locale_order_applies_to_timed_rows_without_changing_the_cutoff() {
    let mut rows = [task(1), task(2), task(3), task(4)];
    rows[0].time = Some("z");
    rows[1].time = Some("ä");
    rows[2].time = Some("a");
    rows[3].date = "2028-02-28";
    let by_base = |a: &str, b: &str| a.replace('ä', "a").cmp(&b.replace('ä', "a"));
    let ordered = select_upcoming_tasks(&rows, Alias(0), DAY, by_base);
    assert!(
        ordered
            .iter()
            .map(|t| t.id)
            .eq([Alias(2), Alias(3), Alias(1)])
    );
    let first = select_next_upcoming_task(&rows, Alias(0), DAY, by_base);
    assert!(ptr::eq(first.unwrap(), &rows[1]));
}

#[test]
fn missing_starts_preserve_the_mobile_choice_on_both_sides_of_six_rows() {
    let rows = [
        ap(0, "PAID", "2028-10-29", Some("02:30")),
        ap(1, "PAID", "2028-03-15", Some("17:30")),
        ap(2, "PAID", "", Some("")),
        ap(3, "PAID", "2028-01-01", Some("12:11")),
        ap(4, "PAID", "2028-03-15", Some("17:30")),
        ap(5, "PAID", "2028-03-15", Some("17:30")),
        ap(6, "PAID", "", Some("")),
    ];
    assert!(ptr::eq(
        next_upcoming_appointment(&rows[..6]).unwrap(),
        &rows[1]
    ));
    assert!(ptr::eq(next_upcoming_appointment(&rows).unwrap(), &rows[3]));
}

#[test]
fn a_long_series_of_unbalanced_partitions_keeps_the_earliest_card() {
    let minutes = [
        14, 13, 12, 11, 10, 9, 8, 7, 15, 17, 19, 21, 23, 25, 27, 29, 16, 6, 18, 5, 20, 4, 22, 3,
        24, 2, 26, 1, 28, 0, 30,
    ];
    let labels = minutes.map(|minute| format!("09:{minute:02}"));
    let rows: Vec<_> = labels
        .iter()
        .enumerate()
        .map(|(i, label)| {
            if i == 30 {
                ap(30, "PAID", "", Some(""))
            } else {
                ap(i as u32, "PAID", "2028-03-01", Some(label))
            }
        })
        .collect();
    assert!(ptr::eq(
        next_upcoming_appointment(&rows).unwrap(),
        &rows[29]
    ));
}

#[test]
fn mobile_clock_carry_preserves_ties_and_crosses_midnight() {
    for (date, time, normalized, clock) in [
        ("2028-02-29", "12:61", "2028-02-29", "13:01"),
        ("2028-02-29", "9:11", "2028-02-29", "09:11:00"),
        ("2028-02-29", "29:60:70.5678", "2028-03-01", "06:01:10.567"),
        ("2028-13-20", "0:0", "2029-01-20", "00:00"),
        ("2028-00-01", "0:0", "2027-12-01", "00:00"),
        ("2028-01-00", "0:0", "2027-12-31", "00:00"),
    ] {
        let mut pair = [
            ap(7, "PAID", date, Some(time)),
            ap(8, "PAID", normalized, Some(clock)),
        ];
        assert!(ptr::eq(next_upcoming_appointment(&pair).unwrap(), &pair[0]));
        pair.reverse();
        assert!(ptr::eq(next_upcoming_appointment(&pair).unwrap(), &pair[0]));
    }
    let items = [
        ap(1, "PAID", "2028-05-01", None),
        ap(2, "PAID", "2028-03-15", None),
        ap(3, "PAID", "2028-02-29", Some("12:61")),
        ap(4, "PAID", "2028-01-01", None),
    ];
    assert_eq!(next_upcoming_appointment(&items).unwrap().reference, 4);
}
