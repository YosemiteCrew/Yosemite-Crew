use serde_json::{Value, json};
use yc_mobile::task_record::{
    Host,
    collection::{Action, Collection, Scope},
    draft::{Dose, DraftError, Form, validation::Mode},
    map,
};
use yc_shared::companion::Date;

struct Device;
impl Host for Device {
    fn now(&self) -> Date {
        "2026-03-08T05:30:10.123Z".parse().unwrap()
    }
    fn local_clock(&self, v: &Date) -> Date {
        let offset = if v.as_iso() < "2026-03-08T07:00:00.000Z" {
            5
        } else {
            4
        };
        Date::from_unix_ms(v.unix_ms() - offset * 3600000).unwrap()
    }
    fn local_instant(&self, wall: &str) -> Option<Date> {
        if wall.starts_with("2026-03-08T02:") || wall == "2026-03-10T23:59:59" {
            return None;
        }
        let offset = if wall < "2026-03-08T03:00:00" {
            "-05:00"
        } else {
            "-04:00"
        };
        format!("{wall}{offset}").parse().ok()
    }
    fn observation_id(&self, name: &str) -> Option<String> {
        assert!(!name.is_empty());
        Some(format!("resolved-{name}"))
    }
    fn attachment_base(&self) -> &str {
        "asset:/"
    }
}

fn value(form: &Form) -> Value {
    form.draft("pet", None, Some("America/New_York"), &Device)
        .unwrap()
}

#[test]
fn create_uses_local_midnight_with_a_minimal_parent_request() {
    let draft = Form::default().draft("pet", None, None, &Device).unwrap();
    let req = Collection::default().start(Action::Add { draft }).unwrap();
    assert_eq!(
        (req.method(), req.path()),
        ("POST", "/v1/task/mobile/".to_owned())
    );
    assert_eq!(
        req.body(),
        Some(&json!({
            "companionId":"pet","patientId":"pet","category":"CUSTOM","name":"Task",
            "dueAt":"2026-03-08T05:00:00.000Z","timezone":null,"audience":"PARENT_TASK",
            "recurrence":{"type":"ONCE"},"reminder":null,"syncWithCalendar":false,
            "attachments":[],"medication":null,"observationToolId":null
        }))
    );
}

#[test]
fn date_and_time_are_selected_locally_and_end_of_day_uses_its_own_offset() {
    let form = Form {
        date: Some(Device.now()),
        start_date: Some("2026-03-20T05:00:00Z".parse().unwrap()),
        time: Some("2026-03-01T06:02:03.987Z".parse().unwrap()),
        end_date: Some("2026-03-09T01:00:00Z".parse().unwrap()),
        frequency: Some("monthly".into()),
        ..Form::default()
    };
    let draft = value(&form);
    assert_eq!(draft["dueAt"], "2026-03-08T06:02:03.000Z");
    assert_eq!(draft["timezone"], "America/New_York");
    assert_eq!(
        draft["recurrence"],
        json!({"type":"MONTHLY","endDate":"2026-03-09T03:59:59.000Z"})
    );
}

#[test]
fn a_missing_companion_or_unresolved_clock_cannot_start_a_write() {
    let mut form = Form::default();
    assert_eq!(
        form.draft("", None, None, &Device),
        Err(DraftError::MissingCompanion)
    );
    form.time = Some("2026-03-01T07:13:46Z".parse().unwrap());
    assert_eq!(
        form.draft("pet", None, None, &Device),
        Err(DraftError::InvalidDueTime)
    );
    form.time = None;
    form.end_date = Some("2026-03-10T13:00:00Z".parse().unwrap());
    assert_eq!(
        form.draft("pet", None, None, &Device),
        Err(DraftError::InvalidEndTime)
    );
}

#[test]
fn edits_keep_the_selected_companion_and_omit_empty_optional_fields() {
    let form = Form {
        category: Some("hygiene".into()),
        subcategory: Some("parasite-prevention".into()),
        description: "Grooming".into(),
        assigned_to: Some("".into()),
        calendar_provider: Some("".into()),
        start_date: Some("2026-03-20T03:59:00Z".parse().unwrap()),
        ..Form::default()
    };
    let req = Collection::default()
        .start(Action::Edit {
            task: "item".into(),
            updates: value(&form),
            scope: Scope::All,
            companion: Some("pet".into()),
        })
        .unwrap();
    assert_eq!(req.method(), "PATCH");
    assert!(matches!(req.scope(), Some(Scope::All)));
    let input = req.body().unwrap();
    assert_eq!(input["patientId"], "pet");
    assert_eq!(input["name"], "Grooming");
    assert_eq!(input["description"], "Grooming");
    assert_eq!(input["subcategory"], "parasite-prevention");
    assert_eq!(input["category"], "HYGIENE");
    assert_eq!(input["dueAt"], "2026-03-19T04:00:00.000Z");
    for key in ["assignedTo", "calendarProvider", "calendarEventId"] {
        assert!(!input.as_object().unwrap().contains_key(key))
    }
}

#[test]
fn reminder_options_preserve_minutes_and_only_default_when_enabled() {
    for (choice, minutes) in [
        (Some("5-mins-prior"), 5),
        (Some("30-mins-prior"), 30),
        (Some("1-hour-prior"), 60),
        (Some("12-hours-prior"), 720),
        (Some("1-day-prior"), 1440),
        (Some("3-days-prior"), 4320),
        (Some("custom"), 30),
        (None, 30),
    ] {
        let mut form = Form {
            reminder_options: choice.map(String::from),
            ..Form::default()
        };
        assert_eq!(value(&form)["reminder"], Value::Null);
        form.reminder_enabled = true;
        assert_eq!(
            value(&form)["reminder"],
            json!({"enabled":true,"offsetMinutes":minutes})
        );
    }
}

#[test]
fn medication_uses_its_own_cadence_and_local_dose_labels() {
    let form = Form {
        category: Some("dietary".into()),
        health_task_type: Some("give-medication".into()),
        medicine_name: "Example".into(),
        medicine_type: Some("tablet".into()),
        medication_frequency: Some("monthly".into()),
        frequency: Some("daily".into()),
        dosages: vec![
            Dose {
                label: "".into(),
                time: "7:3:15".into(),
            },
            Dose {
                label: "Evening".into(),
                time: "2026-03-09T02:51:34.120Z".into(),
            },
            Dose {
                label: "".into(),
                time: "".into(),
            },
        ],
        ..Form::default()
    };
    let draft = value(&form);
    assert_eq!(draft["category"], "MEDICATION");
    assert_eq!(draft["recurrence"]["type"], "MONTHLY");
    assert_eq!(
        draft["medication"],
        json!({"name":"Example","type":"tablet","frequency":"MONTHLY","doses":[{"dosage":"Dose 1","time":"07:03"},{"dosage":"Evening","time":"22:51"},{"dosage":"Dose 3"}]})
    );
    assert!(draft["observationToolId"].is_null());
}

#[test]
fn no_doses_omits_the_list_and_uses_the_general_recurrence() {
    for (key, expected) in [
        ("daily", "DAILY"),
        ("every-day", "DAILY"),
        ("Weekly", "WEEKLY"),
        ("once", "ONCE"),
        ("other", "ONCE"),
    ] {
        let form = Form {
            health_task_type: Some("give-medication".into()),
            frequency: Some(key.into()),
            ..Form::default()
        };
        let draft = value(&form);
        assert_eq!(draft["medication"], json!({"name":"","frequency":expected}));
        assert_eq!(draft["recurrence"]["type"], expected);
    }
}

#[test]
fn observation_selection_precedes_the_cached_form_value() {
    let form = Form {
        category: Some("hygiene".into()),
        health_task_type: Some("take-observational-tool".into()),
        observational_tool: Some("prior".into()),
        ..Form::default()
    };
    let selected = |name| form.draft("pet", name, None, &Device).unwrap();
    let draft = selected(Some("current"));
    assert_eq!(draft["category"], "OBSERVATION_TOOL");
    assert_eq!(draft["observationToolId"], "resolved-current");
    assert_eq!(selected(None)["observationToolId"], "resolved-prior");
    assert_eq!(selected(Some(""))["observationToolId"], Value::Null);
    assert_eq!(draft["medication"], Value::Null);
}

#[test]
fn dietary_calendar_preferences_and_document_order_survive_serialization() {
    let form = Form {
        category: Some("dietary".into()),
        title: "Breakfast".into(),
        description: "Morning".into(),
        sync_with_calendar: true,
        calendar_provider: Some("local".into()),
        assigned_to: Some("parent".into()),
        attachments: vec![
            json!({"key":"docs/plan.PDF","size":31}),
            json!({"fileName":"photo.jpg","uri":"local:/photo"}),
        ],
        ..Form::default()
    };
    let v = value(&form);
    assert_eq!(v["name"], "Breakfast");
    assert_eq!(v["description"], "Morning");
    assert_eq!(v["category"], "DIET");
    assert_eq!(v["syncWithCalendar"], true);
    assert_eq!(v["calendarProvider"], "local");
    assert_eq!(v["assignedTo"], "parent");
    assert_eq!(v["attachments"][0]["uri"], "asset:/docs/plan.PDF");
    assert_eq!(v["attachments"][0]["type"], "application/pdf");
    assert_eq!(v["attachments"][1]["downloadUrl"], "local:/photo");
}

#[test]
fn submitted_task_maps_back_to_the_same_local_schedule() {
    let form = Form {
        title: "Morning".into(),
        frequency: Some("monthly".into()),
        reminder_options: Some("1-hour-prior".into()),
        reminder_enabled: true,
        ..Form::default()
    };
    let mut v = value(&form);
    v["id"] = json!("new");
    let row = map(&v, &Device);
    let fields = row.fields();
    assert_eq!(fields["frequency"], "monthly");
    assert_eq!(fields["date"], "2026-03-08");
    assert_eq!(fields["time"], "00:00:00");
    assert_eq!(fields["reminderOptions"], "1-hour-prior");
}

const CREATE: Mode = Mode::Add { selected: true };

fn standard() -> Form {
    Form {
        title: "Weekly task".into(),
        assigned_to: Some("parent".into()),
        date: Some(Device.now()),
        frequency: Some("weekly".into()),
        ..Form::default()
    }
}

fn medication() -> Form {
    Form {
        health_task_type: Some("give-medication".into()),
        ..standard()
    }
}

fn errors(form: &Form, mode: Mode) -> Value {
    Value::Object(form.validate(mode, &Device))
}

#[test]
fn create_reports_the_first_missing_fields_in_screen_order() {
    let form = Form {
        sync_with_calendar: true,
        ..Form::default()
    };
    let result = form.validate(Mode::Add { selected: false }, &Device);
    let order: Vec<&str> = result.keys().map(String::as_str).collect();
    assert_eq!(
        order,
        [
            "category",
            "title",
            "assignedTo",
            "calendarProvider",
            "date",
            "frequency"
        ]
    );
    assert_eq!(
        Value::Object(result),
        json!({
            "category":"Please select a task type","title":"Task name is required",
            "assignedTo":"Assigned to is required","calendarProvider":"Please select a calendar provider",
            "date":"Date is required","frequency":"Task frequency is required"
        })
    );
}

#[test]
fn an_edit_can_retain_prior_dates_without_selecting_a_type_or_an_assignee() {
    let form = Form {
        date: Some("2026-03-08T04:59:59.999Z".parse().unwrap()),
        assigned_to: None,
        ..standard()
    };
    assert_eq!(
        errors(&form, CREATE),
        json!({"assignedTo":"Assigned to is required","date":"Date cannot be in the past"})
    );
    assert!(form.validate(Mode::Edit, &Device).is_empty());
}

#[test]
fn same_local_day_includes_midnight_and_times_before_the_current_minute() {
    for date in [
        "2026-03-08T05:00:00Z",
        "2026-03-08T05:30:10Z",
        "2026-03-09T03:59:59Z",
        "2026-03-09T04:00:00Z",
    ] {
        let form = Form {
            date: Some(date.parse().unwrap()),
            ..standard()
        };
        assert!(form.validate(CREATE, &Device).is_empty());
    }
}

#[test]
fn medication_uses_its_own_name_type_doses_frequency_and_start() {
    let mut form = medication();
    form.medicine_name = " \u{feff}\u{a0}".into();
    assert_eq!(
        errors(&form, Mode::Edit),
        json!({
            "medicineName":"Medicine name is required","medicineType":"Medication type is required",
            "dosages":"At least one dosage is required","medicationFrequency":"Medication frequency is required",
            "startDate":"Start date is required"
        })
    );
    form.medicine_name = "Example".into();
    form.medicine_type = Some("tablet".into());
    form.dosages.push(Dose {
        label: "First".into(),
        time: "09:00".into(),
    });
    form.medication_frequency = Some("monthly".into());
    form.start_date = Some("2026-03-08T04:58:00Z".parse().unwrap());
    assert_eq!(
        errors(&form, CREATE),
        json!({"startDate":"Start date cannot be in the past"})
    );
    assert!(form.validate(Mode::Edit, &Device).is_empty());
    form.start_date = Some(Device.now());
    form.date = None;
    form.frequency = None;
    assert!(form.validate(CREATE, &Device).is_empty());
}

#[test]
fn observation_requires_a_selection_and_preserves_standard_date_errors() {
    let mut form = Form {
        health_task_type: Some("take-observational-tool".into()),
        observational_tool: Some(String::new()),
        date: None,
        frequency: None,
        ..standard()
    };
    assert_eq!(
        errors(&form, Mode::Edit),
        json!({"observationalTool":"Please select an observational tool","date":"Date is required","frequency":"Task frequency is required"})
    );
    form.observational_tool = Some("selected".into());
    form.date = Some(Device.now());
    form.frequency = Some("once".into());
    assert!(form.validate(Mode::Edit, &Device).is_empty());
}

#[test]
fn a_calendar_choice_is_needed_only_when_enabled() {
    let mut form = standard();
    form.calendar_provider = Some(String::new());
    assert!(form.validate(CREATE, &Device).is_empty());
    form.sync_with_calendar = true;
    assert_eq!(
        errors(&form, Mode::Edit),
        json!({"calendarProvider":"Please select a calendar provider"})
    );
    form.calendar_provider = Some("local".into());
    assert!(form.validate(CREATE, &Device).is_empty());
}

#[test]
fn title_uses_the_same_whitespace_set_as_the_device() {
    let mut form = standard();
    form.title = "\u{feff}\u{2029}\u{2002}".into();
    assert_eq!(
        errors(&form, Mode::Edit),
        json!({"title":"Task name is required"})
    );
    form.title = "\u{85}".into();
    assert!(form.validate(Mode::Edit, &Device).is_empty());
}
