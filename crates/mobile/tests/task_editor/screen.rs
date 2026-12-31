use super::{Back, Phone, Prompt, Scope, Stop, ready, row};
use serde_json::{Value, json};
use yc_mobile::task_record::collection::{
    Action as Store, Outcome,
    editor::screen::{Action, Companion, Effect, Profile, Route, Screen},
};

const PET: Companion = Companion {
    id: "pet",
    name: "Pip",
    category: "cat",
    image: Some("asset:/cat"),
};
const EDIT: Route = Route::Edit {
    task: "item",
    home: true,
};

fn profile() -> Profile<'static> {
    Profile {
        companions: &[PET],
        selected: None,
        user: Some("user"),
        parent: Some("guardian"),
    }
}

fn other(phone: &Phone) {
    let mut task = row();
    task["patientId"] = json!("second");
    let mut store = phone.store.borrow_mut();
    let req = store
        .start(Store::Fetch {
            companion: "second".into(),
        })
        .unwrap();
    assert!(matches!(
        store.settle(req, Ok(&json!([task])), phone, &mut |_| {}),
        Outcome::Fetched
    ));
}

#[test]
fn a_missing_task_cannot_reappear_under_a_different_companion() {
    let phone = Phone::default();
    let editor = phone.editor();
    let (mut screen, events) = Screen::mount(&editor, profile(), EDIT).unwrap();
    assert!(events.is_empty());
    assert_eq!(screen.view().unwrap()["visible"], false);
    assert_eq!(screen.apply(Action::Reset), Err(Stop::Unavailable));
    phone.fetch(json!([row()]));
    assert_eq!(
        screen.refresh().unwrap(),
        [Effect::People {
            id: "pet".into(),
            name: Some("Pip".into()),
            image: Some("asset:/cat".into())
        }]
    );
    assert_eq!(screen.view().unwrap()["fields"]["title"], "Entry");
    phone.fetch(json!([]));
    assert!(screen.refresh().unwrap().is_empty());
    assert!(screen.view().unwrap().get("fields").is_none());
    other(&phone);
    assert_eq!(screen.refresh(), Err(Stop::Unavailable));
    assert!(matches!(screen.prepare(true), Err(Stop::Unavailable)));
    assert_eq!(phone.log(), "");
}

#[test]
fn a_confirmed_deletion_closes_even_if_the_list_refreshes() {
    let phone = Phone::seeded(true, true);
    let editor = phone.editor();
    let (mut screen, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    let job = screen.prepare(true).unwrap();
    assert_eq!(job.prompt(), Prompt::DeleteSeries);
    assert_eq!(screen.apply(Action::Reset), Err(Stop::Busy));
    assert_eq!(screen.view().unwrap()["disabled"], true);
    ready(job.confirm(Scope::All, None, Back::Home)).unwrap();
    assert_eq!(phone.log(), "DELETE refresh remove Return(Home)");
    assert_eq!(screen.refresh(), Err(Stop::Unavailable));
    assert_eq!(screen.view(), Err(Stop::Unavailable));
    assert!(matches!(screen.prepare(true), Err(Stop::Unavailable)));
}

#[test]
fn valid_edits_clear_previous_errors_and_preserve_explicit_back_destinations() {
    let phone = Phone::seeded(false, false);
    let editor = phone.editor();
    let (mut screen, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    screen.apply(Action::Field("title", json!("  "))).unwrap();
    assert!(matches!(screen.prepare(false), Err(Stop::Fields(_))));
    assert_eq!(
        screen.view().unwrap()["errors"]["title"],
        "Task name is required"
    );
    screen
        .apply(Action::Field("title", json!("After care")))
        .unwrap();
    assert_eq!(
        screen.apply(Action::Back { can_pop: false }).unwrap(),
        [Effect::Return(Back::Home)]
    );
    assert_eq!(
        screen.apply(Action::Back { can_pop: true }).unwrap(),
        [Effect::Return(Back::Pop)]
    );
    assert_eq!(screen.apply(Action::Select(None)), Err(Stop::InvalidChoice));
    let job = screen.prepare(false).unwrap();
    assert_eq!(job.prompt(), Prompt::None);
    ready(job.confirm(Scope::This, None, Back::Home)).unwrap();
    assert_eq!(phone.log(), "PATCH Return(Home)");
    let (mut tasks, _) = Screen::mount(
        &editor,
        profile(),
        Route::Edit {
            task: "item",
            home: false,
        },
    )
    .unwrap();
    assert_eq!(
        tasks.apply(Action::Back { can_pop: false }).unwrap(),
        [Effect::Return(Back::Tasks)]
    );
    assert_eq!(tasks.view().unwrap()["errors"], json!({}));
}

const ADD: Route = Route::Add { date: None };

fn choose(category: &str, task: &str) -> Action<'static> {
    Action::Choose(json!({"label":"New","category":category,"taskType":task}))
}

#[test]
fn the_selected_companion_and_assignee_reach_one_validated_save() {
    let phone = Phone::default();
    let editor = phone.editor();
    let (mut screen, effects) = Screen::mount(&editor, profile(), ADD).unwrap();
    assert_eq!(
        effects,
        [
            Effect::Select("pet".into()),
            Effect::People {
                id: "pet".into(),
                name: Some("Pip".into()),
                image: Some("asset:/cat".into())
            }
        ]
    );
    let v = screen.view().unwrap();
    assert_eq!(v["companionType"], "cat");
    assert_eq!(v["selected"], "pet");
    assert_eq!(v["fields"]["assignedTo"], "guardian");
    assert_eq!(v["disabled"], true);
    assert_eq!(v["dirty"], true);
    assert_eq!(
        screen.apply(Action::Back { can_pop: true }).unwrap(),
        [Effect::Discard]
    );
    assert!(matches!(screen.prepare(true), Err(Stop::InvalidChoice)));
    assert!(matches!(screen.prepare(false), Err(Stop::Fields(_))));
    assert_eq!(
        screen.view().unwrap()["errors"]["category"],
        "Please select a task type"
    );
    screen.apply(choose("hygiene", "give-bath")).unwrap();
    let v = screen.view().unwrap();
    assert_eq!(v["fields"]["hygieneTaskType"], "give-bath");
    assert_eq!(v["breadcrumb"], "Hygiene - Give bath");
    assert_eq!(v["disabled"], false);
    assert_eq!(
        v["errors"],
        json!({"frequency":"Task frequency is required"})
    );
    screen
        .apply(Action::Field("frequency", json!("once")))
        .unwrap();
    screen
        .apply(Action::Field("assignedTo", Value::Null))
        .unwrap();
    assert_eq!(screen.view().unwrap()["fields"]["assignedTo"], "guardian");
    let pending = screen.prepare(false).unwrap();
    assert_eq!(pending.prompt(), Prompt::None);
    ready(pending.confirm(Scope::This, None, Back::Tasks)).unwrap();
    assert_eq!(phone.log(), "POST Created(\"2026-03-08\")");
}

#[test]
fn a_new_pet_loads_people_once_and_empty_choices_do_nothing() {
    let phone = Phone::default();
    let editor = phone.editor();
    let pets = [
        PET,
        Companion {
            id: "two",
            name: "Sky",
            image: None,
            category: "",
        },
    ];
    let input = Profile {
        parent: None,
        companions: &pets,
        selected: Some("two"),
        ..profile()
    };
    let (mut screen, events) = Screen::mount(&editor, input, ADD).unwrap();
    assert_eq!(
        events,
        [Effect::People {
            id: "two".into(),
            name: Some("Sky".into()),
            image: None
        }]
    );
    assert_eq!(screen.view().unwrap()["fields"]["assignedTo"], "user");
    assert_eq!(screen.view().unwrap()["companionType"], "dog");
    assert!(screen.apply(Action::Select(None)).unwrap().is_empty());
    assert!(screen.apply(Action::Select(Some(""))).unwrap().is_empty());
    assert_eq!(
        screen.apply(Action::Select(Some("missing"))),
        Err(Stop::MissingCompanion)
    );
    assert_eq!(
        screen.apply(Action::Select(Some("two"))).unwrap(),
        [Effect::Select("two".into())]
    );
    let effects = screen.apply(Action::Select(Some("pet"))).unwrap();
    assert_eq!(
        effects,
        [
            Effect::Select("pet".into()),
            Effect::People {
                id: "pet".into(),
                name: Some("Pip".into()),
                image: Some("asset:/cat".into())
            }
        ]
    );
    assert_eq!(screen.view().unwrap()["companionType"], "cat");
}

#[test]
fn reset_closes_all_pickers_and_keeps_the_type_choice_separate() {
    let phone = Phone::default();
    let editor = phone.editor();
    let input = Profile {
        parent: Some(""),
        companions: &[],
        ..profile()
    };
    let (mut screen, events) =
        Screen::mount(&editor, input, Route::Add { date: Some("bad") }).unwrap();
    assert!(events.is_empty());
    assert_eq!(
        screen.apply(Action::Back { can_pop: false }).unwrap(),
        [Effect::Return(Back::Pop)]
    );
    assert_eq!(screen.view().unwrap()["fields"]["assignedTo"], Value::Null);
    screen.apply(choose("health", "give-medication")).unwrap();
    assert_eq!(
        screen.apply(Action::Picker("dose", true)),
        Err(Stop::InvalidChoice)
    );
    for key in ["date", "time", "endDate", "startDate"] {
        screen.apply(Action::Picker(key, true)).unwrap();
    }
    screen.apply(Action::Picker("time", false)).unwrap();
    screen.apply(Action::Validate).unwrap();
    let view = screen.view().unwrap();
    assert_eq!(view["pickers"], json!(["date", "startDate", "endDate"]));
    assert_eq!(view["errors"]["assignedTo"], "Assigned to is required");
    assert_eq!(
        view["errors"]["medicineType"],
        "Medication type is required"
    );
    screen.apply(Action::Reset).unwrap();
    let view = screen.view().unwrap();
    assert_eq!(view["mode"], "simple");
    assert_eq!(view["breadcrumb"], "Health");
    assert_eq!(view["errors"], json!({}));
    assert_eq!(view["dirty"], false);
    assert_eq!(view["pickers"], json!([]));
}

#[test]
fn reselecting_medication_keeps_doses_and_switching_to_observation_clears_them() {
    let phone = Phone::default();
    let editor = phone.editor();
    let (mut screen, _) = Screen::mount(&editor, profile(), ADD).unwrap();
    screen.apply(choose("health", "give-medication")).unwrap();
    screen.apply(Action::Validate).unwrap();
    assert_eq!(
        screen.view().unwrap()["errors"]["dosages"],
        "At least one dosage is required"
    );
    screen.apply(choose("health", "give-medication")).unwrap();
    assert_eq!(screen.view().unwrap()["errors"], json!({}));
    let doses = json!([{"id":"d","label":"Example","time":"11:20"}]);
    screen
        .apply(Action::Field("dosages", doses.clone()))
        .unwrap();
    screen
        .apply(Action::Field("medicineName", json!("Example")))
        .unwrap();
    screen.apply(choose("health", "give-medication")).unwrap();
    let v = screen.view().unwrap();
    assert_eq!(v["mode"], "medication");
    assert_eq!(v["fields"]["dosages"], doses);
    assert_eq!(v["fields"]["medicineName"], "Example");
    screen
        .apply(choose("health", "take-observational-tool"))
        .unwrap();
    let v = screen.view().unwrap();
    assert_eq!(v["fields"]["dosages"], json!([]));
    assert_eq!(v["fields"]["medicineName"], "");
    assert_eq!(v["mode"], "observationalTool");
    screen.apply(Action::Validate).unwrap();
    assert_eq!(
        screen.view().unwrap()["errors"]["observationalTool"],
        "Please select an observational tool"
    );
    screen
        .apply(Action::Field("observationalTool", json!("tool")))
        .unwrap();
    screen
        .apply(choose("health", "take-observational-tool"))
        .unwrap();
    assert_eq!(
        screen.view().unwrap()["fields"]["observationalTool"],
        "tool"
    );
    screen.apply(choose("dietary", "meals")).unwrap();
    let v = screen.view().unwrap();
    assert_eq!(v["fields"]["observationalTool"], Value::Null);
    assert_eq!(v["fields"]["dietaryTaskType"], "meals");
    assert_eq!(v["mode"], "simple");
}

#[test]
fn invalid_inputs_leave_fields_errors_and_dirty_state_intact() {
    let phone = Phone::default();
    let editor = phone.editor();
    let (mut screen, _) = Screen::mount(&editor, profile(), ADD).unwrap();
    screen.apply(Action::Validate).unwrap();
    let original = screen.view().unwrap();
    for action in [
        Action::Field("notAField", json!(true)),
        Action::Field("title", json!(32)),
        Action::Field("date", json!("not a date")),
        Action::Choose(json!({"category":"health"})),
        choose("unknown", "work"),
    ] {
        assert_eq!(screen.apply(action), Err(Stop::InvalidChoice));
        assert_eq!(screen.view().unwrap(), original);
    }
}

#[test]
fn a_delayed_reuse_copies_medication_once_without_restoring_the_old_schedule() {
    let phone = Phone::default();
    let editor = phone.editor();
    let (mut screen, _) = Screen::mount(
        &editor,
        profile(),
        Route::Reuse {
            task: "item",
            date: Some("2026-03-16"),
        },
    )
    .unwrap();
    assert_eq!(
        screen.view().unwrap()["fields"]["date"],
        "2026-03-08T01:45:59.124Z"
    );
    let mut task = row();
    task["category"] = json!("MEDICATION");
    task["recurrence"] = json!({"type":"WEEKLY"});
    task["assignedTo"] = json!("other");
    task["description"] = json!("Sample");
    task["reminder"] = json!({"enabled":true,"offsetMinutes":60});
    task["syncWithCalendar"] = json!(true);
    task["calendarEventId"] = json!("old");
    task["attachments"] = json!([{"key":"file.pdf"}]);
    task["medication"] = json!({"name":"Example","type":"capsule","frequency":"DAILY","doses":[{"id":"a","label":"Test","time":"12:30"}]});
    phone.fetch(json!([task]));
    assert_eq!(screen.refresh().unwrap(), [Effect::Select("pet".into())]);
    let view = screen.view().unwrap();
    let form = &view["fields"];
    assert_eq!(view["mode"], "medication");
    assert_eq!(form["medicineName"], "Example");
    assert_eq!(form["medicineType"], "capsule");
    assert_eq!(
        form["dosages"],
        json!([{"id":"a","label":"Test","time":"12:30"}])
    );
    assert_eq!(form["medicationFrequency"], "weekly");
    assert_eq!(form["date"], "2026-03-16T00:00:00.000Z");
    assert_eq!(form["startDate"], form["date"]);
    assert_eq!(form["time"], "2026-03-08T12:15:00.124Z");
    assert_eq!(form["assignedTo"], "other");
    assert_eq!(form["description"], "Sample");
    assert_eq!(form["attachDocuments"], true);
    assert_eq!(form["attachments"][0]["key"], "file.pdf");
    assert_eq!(form["reminderEnabled"], false);
    assert_eq!(form["syncWithCalendar"], false);
    assert!(form.get("calendarEventId").is_none());
    screen
        .apply(Action::Field("title", json!("Draft")))
        .unwrap();
    phone.fetch(json!([row()]));
    assert!(screen.refresh().unwrap().is_empty());
    assert_eq!(screen.view().unwrap()["fields"]["title"], "Draft");
}

#[test]
fn reuse_without_a_date_preserves_the_observation_tool_and_uses_tomorrow() {
    let phone = Phone::default();
    let mut task = row();
    task["category"] = json!("OBSERVATION_TOOL");
    task["observationToolId"] = json!("tool");
    task["subcategory"] = json!("chronic-conditions");
    task["chronicConditionType"] = json!("pain");
    task["dueAt"] = Value::Null;
    phone.fetch(json!([task]));
    let editor = phone.editor();
    let (mut screen, effects) = Screen::mount(
        &editor,
        Profile {
            companions: &[],
            ..profile()
        },
        Route::Reuse {
            task: "item",
            date: None,
        },
    )
    .unwrap();
    assert_eq!(
        effects,
        [
            Effect::Select("pet".into()),
            Effect::People {
                id: "pet".into(),
                name: None,
                image: None
            }
        ]
    );
    let v = screen.view().unwrap();
    assert_eq!(v["breadcrumb"], "Health - Chronic Conditions, Pain");
    assert_eq!(v["fields"]["observationalTool"], "tool");
    assert_eq!(v["fields"]["date"], "2026-03-09T01:45:59.124Z");
    assert_eq!(v["fields"]["time"], Value::Null);
    let pending = screen.prepare(false).unwrap();
    ready(pending.confirm(Scope::This, None, Back::Tasks)).unwrap();
    assert_eq!(phone.log(), "POST Created(\"2026-03-08\")");
}

#[test]
fn prefilled_dates_distinguish_local_days_from_instants_and_roll_invalid_days() {
    let phone = Phone::default();
    let editor = phone.editor();
    for (date, expected) in [
        ("2026-02-29", "2026-03-01T00:00:00.000Z"),
        ("2026-00-15", "2025-12-15T00:00:00.000Z"),
        ("2026-03-09T12:25:00.003+04:30", "2026-03-09T07:55:00.003Z"),
        ("0005-01-03", "1905-01-03T00:00:00.000Z"),
        ("nonsense", "2026-03-08T01:45:59.124Z"),
    ] {
        let (screen, _) =
            Screen::mount(&editor, profile(), Route::Add { date: Some(date) }).unwrap();
        let v = screen.view().unwrap();
        assert_eq!(v["fields"]["date"], expected);
        assert_eq!(v["fields"]["startDate"], expected);
    }
    phone.fetch(json!([row()]));
    phone.fault.set("date");
    assert!(matches!(
        Screen::mount(
            &editor,
            profile(),
            Route::Reuse {
                task: "item",
                date: None
            }
        ),
        Err(Stop::InvalidChoice)
    ));
}

#[test]
fn refreshing_an_edit_clears_errors_without_forging_a_clean_state() {
    let phone = Phone::default();
    phone.fetch(json!([row()]));
    let editor = phone.editor();
    let (mut screen, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    assert_eq!(screen.view().unwrap()["dirty"], false);
    screen.apply(Action::Field("title", json!(""))).unwrap();
    screen.apply(Action::Validate).unwrap();
    let mut task = row();
    task["name"] = json!("Latest");
    phone.fetch(json!([task]));
    assert!(screen.refresh().unwrap().is_empty());
    let v = screen.view().unwrap();
    assert_eq!(v["fields"]["title"], "Latest");
    assert_eq!(v["errors"], json!({}));
    assert_eq!(v["dirty"], true);
    phone.store.borrow_mut().reset();
    assert_eq!(screen.view(), Err(Stop::Unavailable));
    assert_eq!(screen.apply(Action::Reset), Err(Stop::Unavailable));
    assert_eq!(screen.refresh(), Err(Stop::Unavailable));
    assert!(matches!(screen.prepare(false), Err(Stop::Unavailable)));
}

#[test]
fn invalid_or_ambiguous_routes_cannot_open_an_edit_form() {
    let phone = Phone::default();
    let editor = phone.editor();
    assert!(matches!(
        Screen::mount(
            &editor,
            profile(),
            Route::Edit {
                task: "",
                home: true
            }
        ),
        Err(Stop::Unavailable)
    ));
    let invalid = Profile {
        selected: Some("prototype"),
        ..profile()
    };
    assert!(matches!(
        Screen::mount(&editor, invalid, ADD),
        Err(Stop::MissingCompanion)
    ));
    let invalid = [Companion { id: "", ..PET }];
    let input = Profile {
        companions: &invalid,
        ..profile()
    };
    assert!(matches!(
        Screen::mount(&editor, input, ADD),
        Err(Stop::MissingCompanion)
    ));
    phone.fetch(json!([row(), row()]));
    assert!(matches!(
        Screen::mount(&editor, profile(), EDIT),
        Err(Stop::Unavailable)
    ));
}

#[test]
fn the_type_selector_displays_existing_category_and_detail_labels() {
    let phone = Phone::default();
    let editor = phone.editor();
    let (mut screen, _) = Screen::mount(&editor, profile(), ADD).unwrap();
    for (family, key, expected) in [
        ("custom", "", "Custom"),
        ("health", "vaccination", "Health"),
        ("hygiene", "brushing-hair", "Hygiene - Brushing hair"),
        ("hygiene", "dental-care", "Hygiene - Take dental care"),
        ("hygiene", "nail-trimming", "Hygiene - Nail trimming"),
        ("hygiene", "take-exercise", "Hygiene - Take for excercise"),
        ("hygiene", "give-training", "Hygiene - Give training"),
        ("hygiene", "other", "Hygiene - other"),
        ("dietary", "meals", "Dietary - Meals"),
        ("dietary", "freshwater", "Dietary - Freshwater"),
    ] {
        screen.apply(choose(family, key)).unwrap();
        assert_eq!(screen.view().unwrap()["breadcrumb"], expected);
    }
    for (subcategory, risk, condition, label) in [
        ("vaccination", "", "", "Vaccination"),
        (
            "parasite-prevention",
            "deworming",
            "pain",
            "Parasite Prevention, Deworming",
        ),
        (
            "parasite-prevention",
            "flea-tick-prevention",
            "",
            "Parasite Prevention, Flea and tick risk prevention",
        ),
        (
            "chronic-conditions",
            "",
            "diabetes",
            "Chronic Conditions, Diabetes",
        ),
        (
            "chronic-conditions",
            "",
            "epilepsy",
            "Chronic Conditions, Epilepsy",
        ),
    ] {
        screen
            .apply(Action::Choose(
                json!({"category":"health","subcategory":subcategory,
       "parasitePreventionType":risk,"chronicConditionType":condition,"label":"Health"}),
            ))
            .unwrap();
        assert_eq!(
            screen.view().unwrap()["breadcrumb"],
            format!("Health - {label}")
        );
    }
}
#[test]
fn signed_or_malformed_calendar_parts_do_not_mark_a_prefill_dirty() {
    let phone = Phone::default();
    let editor = phone.editor();
    for day in [
        "2026--1-02",
        "2026-+1-22",
        "2026-09-+1",
        "2026-03--1",
        "xxxx-03-08",
        "2026-zz-01",
        "2026-03-xx",
        "2026-03-X7",
        " 2026-01-05 ",
        "999999-01-01",
        "2026-01-999999999",
    ] {
        let (screen, _) = Screen::mount(
            &editor,
            Profile {
                parent: None,
                user: None,
                ..profile()
            },
            Route::Add { date: Some(day) },
        )
        .unwrap();
        let v = screen.view().unwrap();
        assert_eq!(v["dirty"], false, "{day}");
        assert_eq!(v["fields"]["date"], "2026-03-08T01:45:59.124Z");
    }
}
#[test]
fn short_dates_and_extended_years_roll_using_the_existing_clock_rules() {
    let phone = Phone::default();
    let editor = phone.editor();
    for (day, value) in [
        ("2026-3-7", "2026-03-07T00:00:00.000Z"),
        ("2026-3", "2026-03-01T00:00:00.000Z"),
        ("2026-2-2T05:23:00Z", "2026-02-02T05:23:00.000Z"),
        ("0001-1-1", "0001-01-01T00:00:00.000Z"),
        ("9999-13-02", "+010000-01-02T00:00:00.000Z"),
        ("2026-123-123", "2036-07-01T00:00:00.000Z"),
        ("+10000-1-1", "+010000-01-01T00:00:00.000Z"),
    ] {
        let (screen, _) =
            Screen::mount(&editor, profile(), Route::Add { date: Some(day) }).unwrap();
        assert_eq!(screen.view().unwrap()["fields"]["date"], value, "{day}");
    }
}

#[path = "screen/medication.rs"]
mod medication;
#[path = "screen/reminders.rs"]
mod reminders;

#[path = "screen/assignment.rs"]
mod assignment;

#[path = "screen/attachments.rs"]
mod attachments;
