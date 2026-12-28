use serde_json::{Value, json};
use yc_mobile::task_list::{self, Id, Snapshot};
use yc_mobile::task_record::{Host, map};
use yc_shared::companion::Date;

struct Calendar;

impl Host for Calendar {
    fn now(&self) -> Date {
        "2026-03-08T01:45:59.124Z".parse().unwrap()
    }
    fn local_clock(&self, instant: &Date) -> Date {
        let offset = if instant.as_iso() < "2026-03-08T07:00:00.000Z" {
            5
        } else {
            4
        };
        Date::from_unix_ms(instant.unix_ms() - offset * 3_600_000).unwrap()
    }
    fn local_instant(&self, time: &str) -> Option<Date> {
        let offset = if time < "2026-03-08T03:00:00" { 5 } else { 4 };
        let naive = time.parse::<Date>().ok()?;
        Date::from_unix_ms(naive.unix_ms() + offset * 3_600_000)
    }
    fn observation_id(&self, id: &str) -> Option<String> {
        match id {
            "alias" => Some("resolved".into()),
            "unresolved" => None,
            _ => Some(id.into()),
        }
    }
    fn attachment_base(&self) -> &str {
        "assets/"
    }
}

impl task_list::Host for Calendar {
    fn midnight_key(&self, d: task_list::Date) -> String {
        self.local_instant(&format!("{}T00:00:00", d.key()))
            .unwrap()
            .as_iso()
            .to_owned()
    }
}

#[test]
fn missing_and_invalid_instants_use_the_local_day_without_a_time() {
    for input in [
        Value::Null,
        json!({"dueAt":"bad"}),
        json!({"dueAt":null}),
        json!({}),
    ] {
        let mapped = map(&input, &Calendar);
        let fields = mapped.fields();
        assert_eq!(fields["id"], "task-1772934359124");
        assert_eq!(fields["createdAt"], "2026-03-08T01:45:59.124Z");
        assert_eq!(fields["updatedAt"], fields["createdAt"]);
        assert_eq!(fields["date"], "2026-03-07");
        assert!(!fields.contains_key("time"));
        assert!(!fields.contains_key("additionalNote"));
        assert_eq!(fields["title"], "Task");
        assert_eq!(fields["category"], "custom");
        assert_eq!(fields["status"], "PENDING");
        assert_eq!(fields["details"], json!({}));
        assert_eq!(fields["reminderOptions"], Value::Null);
        assert_eq!(fields["attachments"], json!([]));
        assert_eq!(fields["attachDocuments"], false);
        assert_eq!(fields["appointmentId"], Value::Null);
        assert!(mapped.item(1).unwrap().task.time.is_none());
    }
}

#[test]
fn identities_aliases_and_explicit_nulls_survive_the_category_filter() {
    let a = map(
        &json!({"_id":"a","id":"other","companionId":"dog","patientId":"cat","name":"Walk","title":"alternate","due_at":"2026-01-02T01:30:10Z","category":"HYGIENE","assignedTo":null,"assigned_to":null,"updatedAt":null,"createdAt":"original","description":null}),
        &Calendar,
    );
    let b = map(
        &json!({"patientId":"cat","category":"HYGIENE","assigned_to":"vet"}),
        &Calendar,
    );
    let c = map(
        &json!({"companion_id":"dog","category":"DIET","assignedTo":"lead","assigned_to":"other"}),
        &Calendar,
    );
    let picked = a.item(18).unwrap();
    assert!(picked.nulls.assigned_to);
    assert_eq!(picked.task.date, "2026-01-01");
    assert_eq!(picked.task.time, Some("20:30:10"));
    assert_eq!(picked.task.details.unwrap().handle, 18);
    assert_eq!(a.fields()["createdAt"], "original");
    assert_eq!(a.fields()["statusUpdatedAt"], Value::Null);
    assert_eq!(a.fields()["details"]["description"], Value::Null);
    assert_eq!(b.item(19).unwrap().task.assigned_to.unwrap().0, "vet");
    assert_eq!(c.item(20).unwrap().task.assigned_to.unwrap().0, "lead");
    let rows = [
        picked.task,
        b.item(19).unwrap().task,
        c.item(20).unwrap().task,
    ];
    let input = Snapshot {
        category: "hygiene",
        tasks: &rows,
        companions: &[task_list::Companion {
            id: Id("dog"),
            name: "Dog",
            avatar: None,
        }],
        viewer: None,
        selected: Some(Id("dog")),
        parent_available: true,
    };
    let shown = task_list::by_category(&input, &Calendar);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].id.0, "a");
    assert_eq!(shown[0].title, "Walk");
    assert_eq!(rows[1].companion_id.0, "cat");
    assert_eq!(rows[2].companion_id.0, "dog");
    assert_eq!(rows[2].category, "dietary");
    let local = task_list::Date::new(2026, 1, 1).unwrap();
    let selection = task_list::Selection::new(None, local);
    let list = task_list::render(&input, selection, local, &Calendar);
    assert_eq!(list.dates_with_tasks, ["2026-01-01"]);
    assert_eq!(list.rows.len(), 1);
    assert!(matches!(
        list.rows[0].card.as_ref().unwrap().on_view,
        task_list::Navigation::TaskView(Id("a"))
    ));
}

#[test]
fn unexpected_identity_or_display_shapes_do_not_create_navigable_rows() {
    for field in ["id", "companionId", "title", "status"] {
        let record = map(&json!({(field):{"unknown":true}}), &Calendar);
        assert!(record.item(1).is_none());
    }
}

#[test]
fn subcategory_is_an_exact_known_value_even_on_custom_tasks() {
    for (raw, want) in [
        ("vaccination", "vaccination"),
        ("chronic-conditions", "chronic-conditions"),
        ("parasite-prevention", "parasite-prevention"),
        ("Vaccination", "none"),
        ("other", "none"),
        ("", "none"),
    ] {
        let r = map(
            &json!({"subcategory":raw,"category":"CUSTOM","title":""}),
            &Calendar,
        );
        let item = r.item(1).unwrap();
        assert_eq!(item.task.subcategory, Some(want));
        assert_eq!(item.task.title, "");
    }
}

#[test]
fn child_dates_do_not_expand_when_the_series_is_recurring() {
    for (kind, cadence) in [
        ("DAILY", "daily"),
        ("WEEKLY", "weekly"),
        ("MONTHLY", "monthly"),
        ("CUSTOM", "daily"),
        ("ONCE", "once"),
        ("other", "once"),
    ] {
        for master in [Some(false), Some(true), None] {
            let mut raw = json!({"category":"MEDICATION","recurrence":{"type":kind,"endDate":"2026-05-01T10:00:00Z"},"dueAt":"2026-03-08T06:59:59Z"});
            if let Some(flag) = master {
                raw["recurrence"]["isMaster"] = json!(flag);
            }
            let r = map(&raw, &Calendar);
            let item = r.item(5).unwrap();
            let frequency = if master == Some(false) {
                "once"
            } else {
                cadence
            };
            assert_eq!(r.fields()["seriesFrequency"], cadence);
            assert_eq!(item.frequency, Some(frequency));
            assert_eq!(r.fields()["details"]["frequency"], frequency);
            assert_eq!(item.end, Some("2026-05-01"));
            assert!(item.occurs_on(task_list::Date::new(2026, 3, 8).unwrap()));
            assert_eq!(
                item.occurs_on(task_list::Date::new(2026, 3, 15).unwrap()),
                matches!(frequency, "weekly" | "daily")
            );
            assert!(!item.occurs_on(task_list::Date::new(2026, 6, 8).unwrap()));
        }
    }
}

#[test]
fn medication_uses_local_midnight_and_the_end_of_the_same_civil_day() {
    for (end, day, wire) in [
        (
            "2026-03-08T05:00:59.100Z",
            "2026-03-08",
            Some("2026-03-09T03:59:59.999Z"),
        ),
        (
            "2026-03-08T05:01:00Z",
            "2026-03-08",
            Some("2026-03-08T05:01:00.000Z"),
        ),
        ("2026-03-08", "2026-03-07", Some("2026-03-08T00:00:00.000Z")),
        (
            "2026-03-08T00:00:00",
            "2026-03-08",
            Some("2026-03-09T03:59:59.999Z"),
        ),
        ("bad", "NaN-NaN-NaN", None),
    ] {
        let record = map(
            &json!({"category":"MEDICATION","recurrence":{"endDate":end},"dueAt":"2026-03-08T07:00:00Z"}),
            &Calendar,
        );
        let f = record.fields();
        assert_eq!(f["recurrenceEndDate"], day);
        assert_eq!(f["details"].get("endDate").and_then(Value::as_str), wire);
        assert_eq!(
            f["details"]["dosages"],
            json!([{"id":"dose-1","label":"Dose","time":"03:00"}])
        );
    }
    let empty = map(
        &json!({"category":"MEDICATION","recurrence":{"endDate":""}}),
        &Calendar,
    );
    assert!(!empty.fields().contains_key("recurrenceEndDate"));
    assert_eq!(empty.fields()["details"]["dosages"], json!([]));
}

#[test]
fn doses_keep_source_order_local_offsets_and_short_clock_spellings() {
    let m = map(
        &json!({"category":"CUSTOM","description":"schedule","medication":{
        "name":"Name","type":"tablet","frequency":"WEEKLY","doses":[
            {"id":"a","dosage":"First","label":"secondary","time":"2026-03-08T08:00:00Z"},
            {"label":"Second","time":"7:3"},
            {"time":"8:09:10"},{"time":":15"},{"time":"8:"},{"time":"bad"},
            {"time":"Tbad:00"},null
        ]},"dueAt":"2026-03-08T06:59:59Z"}),
        &Calendar,
    );
    assert_eq!(
        m.fields()["details"],
        json!({
            "taskType":"give-medication","medicineName":"Name","medicineType":"tablet","description":"schedule","frequency":"WEEKLY","startDate":"2026-03-08",
            "dosages":[{"id":"a","label":"First","time":"04:00"},{"id":"dose-2","label":"Second","time":"07:03"},
            {"id":"dose-3","label":"Dose 3","time":"08:09"},{"id":"dose-4","label":"Dose 4"},{"id":"dose-5","label":"Dose 5"},
            {"id":"dose-6","label":"Dose 6"},{"id":"dose-7","label":"Dose 7","time":"Tbad:00"},{"id":"dose-8","label":"Dose 8","time":"01:59"}]
        })
    );
    assert_eq!(
        map(
            &json!({"medication":{"dosage":"label","doses":[{}]}}),
            &Calendar
        )
        .fields()["details"]["dosages"],
        json!([{"id":"dose-1","label":"label"}])
    );
}

#[test]
fn observation_aliases_and_missing_tool_ids_keep_distinct_fallbacks() {
    for (raw, expected, tool) in [
        (json!("alias"), json!("resolved"), "resolved"),
        (json!("unresolved"), Value::Null, "unresolved"),
        (json!("tool"), json!("tool"), "tool"),
        (json!(""), Value::Null, ""),
        (Value::Null, Value::Null, "observational-tool"),
    ] {
        let r = map(
            &json!({"observationToolId":raw,"category":"OBSERVATION_TOOL","chronicConditionType":"sample","otSubmissionId":"answer","appointmentId":"visit"}),
            &Calendar,
        );
        let f = r.fields();
        assert_eq!(f["category"], "health");
        assert_eq!(
            f["details"],
            json!({"taskType":"take-observational-tool","toolType":tool,"chronicConditionType":"sample"})
        );
        assert_eq!(f["observationToolId"], expected);
        assert_eq!(f["otSubmissionId"], "answer");
        assert_eq!(f["appointmentId"], "visit");
        assert_eq!(
            r.item(7).unwrap().task.details.unwrap().task_type,
            Some("take-observational-tool")
        );
    }
}

#[test]
fn reminder_preferences_do_not_invent_an_option_for_unknown_offsets() {
    for (n, title) in [
        (5, "5-mins-prior"),
        (30, "30-mins-prior"),
        (60, "1-hour-prior"),
        (720, "12-hours-prior"),
        (1440, "1-day-prior"),
        (4320, "3-days-prior"),
    ] {
        let r = map(
            &json!({"reminder":{"offsetMinutes":n,"enabled":true},"calendar_provider":"preferred","calendar_event_id":"entry","syncWithCalendar":true}),
            &Calendar,
        );
        let f = r.fields();
        assert_eq!(f["reminderOffsetMinutes"], n);
        assert_eq!(f["reminderOptions"], title);
        assert_eq!(f["reminderEnabled"], true);
        assert_eq!(f["calendarProvider"], "preferred");
        assert_eq!(f["calendarEventId"], "entry");
        assert_eq!(f["syncWithCalendar"], true);
    }
    for value in [
        json!(false),
        json!(""),
        json!(0),
        json!(null),
        json!({}),
        json!([]),
        json!(2),
        json!("true"),
    ] {
        let f = map(
            &json!({"reminder":{"offsetMinutes":15,"enabled":value}}),
            &Calendar,
        );
        assert_eq!(f.fields()["reminderOptions"], Value::Null);
        assert_eq!(
            f.fields()["reminderEnabled"],
            value.is_object() || value.is_array() || value == 2 || value == "true"
        );
    }
}

#[test]
fn attachment_names_links_and_content_types_follow_the_response_precedence() {
    let r = map(
        &json!({"attachments":[
            {"id":"path/id","key":"//key/","fileName":"photo.PNG","size":8},
            {"url":"open","downloadUrl":"download","viewUrl":"view","uri":"shown","name":"file","type":"custom"},
            {"key":"","name":"empty"},
            {}
        ]}),
        &Calendar,
    );
    assert_eq!(r.fields()["attachDocuments"], true);
    assert_eq!(
        r.fields()["attachments"],
        json!([
            {"id":"//key/","key":"//key/","name":"photo.PNG","size":8,"uri":"assets/key","viewUrl":"assets/key","downloadUrl":"assets/key","type":"image/png"},
            {"id":"file","key":"file","name":"file","type":"custom","uri":"shown","viewUrl":"view","downloadUrl":"download"},
            {"id":"empty","name":"empty","viewUrl":null,"downloadUrl":null},
            {"id":"attachment","name":"attachment","viewUrl":null,"downloadUrl":null}
        ])
    );
    for (suffix, kind) in [
        ("JPG", "image/jpeg"),
        ("jpeg", "image/jpeg"),
        ("png", "image/png"),
        ("WEBP", "image/webp"),
        ("Pdf", "application/pdf"),
        ("doc", "application/msword"),
        (
            "DocX",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        ("text", ""),
    ] {
        let name = format!("path/item.{suffix}");
        let m = map(&json!({"attachments":[{"_id":name}]}), &Calendar);
        let entry = &m.fields()["attachments"][0];
        assert_eq!(entry["name"], name);
        assert_eq!(
            entry.get("type").and_then(Value::as_str),
            (!kind.is_empty()).then_some(kind)
        );
    }
}
