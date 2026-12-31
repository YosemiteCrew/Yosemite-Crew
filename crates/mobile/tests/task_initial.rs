use serde_json::{Value, json};
use yc_mobile::task_record::{
    Host,
    draft::{Form, initial::InvalidTime, validation::Mode},
    map,
};
use yc_shared::companion::Date;

struct Clock;

impl Host for Clock {
    fn now(&self) -> Date {
        "2026-03-08T01:45:59.124Z".parse().unwrap()
    }
    fn local_clock(&self, instant: &Date) -> Date {
        let hours = if instant.as_iso() < "2026-03-08T07:00:00.000Z" {
            5
        } else {
            4
        };
        Date::from_unix_ms(instant.unix_ms() - hours * 3600000).unwrap()
    }
    fn local_instant(&self, wall: &str) -> Option<Date> {
        assert_eq!(wall.matches('T').count(), 1, "{wall}");
        let offset = if wall < "2026-03-08T03:00:00" {
            "-05:00"
        } else {
            "-04:00"
        };
        format!("{wall}{offset}").parse().ok()
    }
    fn observation_id(&self, id: &str) -> Option<String> {
        match id {
            "Check" | "check-1" => Some("check-1".into()),
            _ => None,
        }
    }
    fn attachment_base(&self) -> &str {
        "asset:/"
    }
}

fn fields(raw: Value) -> Value {
    map(&raw, &Clock).edit_fields(&Clock).unwrap()
}

fn resave(fields: Value) -> Value {
    let form: Form = serde_json::from_value(fields).unwrap();
    assert!(form.validate(Mode::Edit, &Clock).is_empty());
    form.draft("pet", None, Some("America/New_York"), &Clock)
        .unwrap()
}

#[test]
fn edit_keeps_the_due_day_but_shows_its_time_on_the_current_local_day() {
    let edit =
        fields(json!({"name":"Walk","dueAt":"2026-03-09T05:30:27.321Z","assignedTo":"carer"}));
    assert_eq!(edit["date"], "2026-03-09T04:00:00.000Z");
    assert_eq!(edit["time"], "2026-03-07T06:30:27.000Z");
    let payload = resave(edit);
    assert_eq!(payload["dueAt"], "2026-03-09T05:30:27.000Z");
    assert_eq!(payload["assignedTo"], "carer");
    assert_eq!(payload["name"], "Walk");
}

#[test]
fn absent_due_time_uses_the_current_local_day_without_a_time_choice() {
    for due in [Value::Null, json!("unavailable")] {
        let edit = fields(json!({"dueAt":due,"assignedTo":""}));
        assert_eq!(edit["date"], "2026-03-07T05:00:00.000Z");
        assert_eq!(edit["time"], Value::Null);
        assert_eq!(edit["assignedTo"], Value::Null);
        assert_eq!(edit["additionalNote"], "");
        assert_eq!(edit["dosages"], json!([]));
        assert_eq!(resave(edit)["dueAt"], "2026-03-07T05:00:00.000Z");
    }
}

#[test]
fn short_calendar_years_use_the_same_century_as_the_date_picker() {
    let edit = fields(json!({"dueAt":"0096-02-29T12:00:00Z"}));
    assert_eq!(edit["date"], "1996-02-29T05:00:00.000Z");
    assert_eq!(edit["time"], "2026-03-07T12:00:00.000Z");
}

#[test]
fn keeps_calendar_choice_and_names_only_the_two_legacy_providers() {
    for (provider, label) in [
        ("google", json!("Google Calendar")),
        ("icloud", json!("iCloud Calendar")),
        ("device-7", Value::Null),
    ] {
        let edit = fields(json!({"syncWithCalendar":true,"calendar_provider":provider}));
        assert_eq!(edit["calendarProviderName"], label);
        assert_eq!(edit["calendarProvider"], provider);
        assert_eq!(edit["syncWithCalendar"], true);
        assert_eq!(resave(edit)["calendarProvider"], provider);
    }
    let missing = fields(json!({"syncWithCalendar":true,"calendarProvider":""}));
    assert_eq!(missing["calendarProvider"], Value::Null);
    let form: Form = serde_json::from_value(missing).unwrap();
    assert_eq!(
        form.validate(Mode::Edit, &Clock)["calendarProvider"],
        "Please select a calendar provider"
    );
}

#[test]
fn category_selectors_distinguish_an_unset_option_from_an_unrelated_group() {
    for (category, absent, empty) in [
        ("HYGIENE", "hygieneTaskType", "dietaryTaskType"),
        ("DIET", "dietaryTaskType", "hygieneTaskType"),
    ] {
        let edit = fields(
            json!({"category":category,"description":"Evening","recurrence":{"type":"MONTHLY"}}),
        );
        assert_eq!(edit.get(absent), None);
        assert_eq!(edit.get(empty), Some(&Value::Null));
        assert_eq!(edit["healthTaskType"], Value::Null);
        assert_eq!(edit["description"], "Evening");
        assert_eq!(edit["frequency"], "monthly");
        assert_eq!(resave(edit)["category"], category);
    }
}

#[test]
fn observation_edit_uses_the_saved_tool_and_condition_without_medication_fields() {
    let edit = fields(
        json!({"category":"OBSERVATION_TOOL","observationToolId":"Check",
        "subcategory":"chronic-conditions","chronicConditionType":"tracking"}),
    );
    assert_eq!(edit["healthTaskType"], "take-observational-tool");
    assert_eq!(edit["subcategory"], "chronic-conditions");
    assert_eq!(edit["chronicConditionType"], "tracking");
    assert_eq!(edit["observationalTool"], "check-1");
    assert_eq!(edit["medicineName"], "");
    assert_eq!(edit["startDate"], Value::Null);
    let payload = resave(edit);
    assert_eq!(payload["observationToolId"], "check-1");
    assert_eq!(payload["medication"], Value::Null);
}

#[test]
fn medication_uses_local_start_and_keeps_dose_order_labels_and_identifiers() {
    let edit = fields(
        json!({"category":"MEDICATION","dueAt":"2026-03-09T03:00:00Z",
        "recurrence":{"type":"DAILY"},"description":"Example",
        "medication":{"name":"Sample","type":"tablet","frequency":"weekly","doses":[
            {"id":"first","label":"A","time":"8:5"},
            {"id":"second","dosage":"B","time":"2026-03-08T07:15:00Z"}
        ]}}),
    );
    assert_eq!(edit["healthTaskType"], "give-medication");
    assert_eq!(edit["medicineName"], "Sample");
    assert_eq!(edit["medicineType"], "tablet");
    assert_eq!(edit["description"], "Example");
    assert_eq!(edit["startDate"], "2026-03-08T05:00:00.000Z");
    assert_eq!(
        edit["dosages"],
        json!([
            {"id":"first","label":"A","time":"2026-03-07T13:05:00.000Z"},
            {"id":"second","label":"B","time":"2026-03-07T08:15:00.000Z"}
        ])
    );
    assert_eq!(edit["frequency"], "daily");
    assert_eq!(edit["medicationFrequency"], "weekly");
    let payload = resave(edit);
    assert_eq!(
        payload["medication"]["doses"],
        json!([
            {"dosage":"A","time":"08:05"},{"dosage":"B","time":"03:15"}
        ])
    );
    assert_eq!(payload["recurrence"]["type"], "WEEKLY");
}

#[test]
fn a_saved_recurrence_timestamp_is_not_a_date_only_entry() {
    let record = map(
        &json!({"category":"MEDICATION","recurrence":{"type":"DAILY",
        "endDate":"2026-03-11T04:00:00Z"}}),
        &Clock,
    );
    assert_eq!(
        record.fields()["details"]["endDate"],
        "2026-03-12T03:59:59.999Z"
    );
    let edit = record.edit_fields(&Clock).unwrap();
    assert_eq!(edit.get("endDate"), Some(&Value::Null));
    assert_eq!(edit["startDate"], "2026-03-07T05:00:00.000Z");
    assert_eq!(edit["medicationFrequency"], "daily");
}

#[test]
fn incomplete_doses_keep_existing_text_or_fall_back_to_the_instant_of_edit() {
    let edit = fields(
        json!({"medication":{"doses":[{},{"time":"xx:30"},{"time":"Tbad:00"},
        {"time":"99:ab"},{"time":"12:xx"},{"time":"\u{feff} :30"}]}}),
    );
    let times = edit["dosages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["time"].as_str().unwrap())
        .collect::<Vec<_>>();
    let now = Clock.now();
    assert_eq!(
        times,
        [
            now.as_iso(),
            now.as_iso(),
            "Tbad:00",
            now.as_iso(),
            now.as_iso(),
            "2026-03-07T05:30:00.000Z"
        ]
    );
    assert_eq!(edit["medicineType"], Value::Null);
}

#[test]
fn dose_times_can_roll_across_midnight_and_a_clock_change() {
    let edit = fields(
        json!({"medication":{"doses":[{"time":"-1:12"},{"time":"26:30"},{"time":"23:75"}]}}),
    );
    assert_eq!(edit["dosages"][0]["time"], "2026-03-07T04:12:00.000Z");
    assert_eq!(edit["dosages"][1]["time"], "2026-03-08T07:30:00.000Z");
    assert_eq!(edit["dosages"][2]["time"], "2026-03-08T05:15:00.000Z");
}

#[test]
fn keeps_document_links_and_reminder_choices_after_edit() {
    let edit = fields(
        json!({"attachments":[{"key":"guide","name":"Guide.pdf","size":12,"viewUrl":"asset:/preview"}],
        "reminder":{"enabled":true,"offsetMinutes":60}}),
    );
    assert_eq!(edit["attachDocuments"], true);
    assert_eq!(edit["attachments"][0]["viewUrl"], "asset:/preview");
    assert_eq!(edit["attachments"][0]["uri"], "asset:/guide");
    assert_eq!(edit["reminderEnabled"], true);
    assert_eq!(edit["reminderOptions"], "1-hour-prior");
    let payload = resave(edit);
    assert_eq!(payload["attachments"][0]["size"], 12);
    assert_eq!(
        payload["reminder"],
        json!({"enabled":true,"offsetMinutes":60})
    );
}

#[test]
fn out_of_range_dose_times_cannot_be_replaced_with_the_current_time() {
    for time in [
        "9223372036854775807:28",
        "0:9223372036854775807",
        "8e999:22",
        "-999999999999:50",
    ] {
        let task = map(
            &json!({"medication":{"doses":[{"time":"08:15"},{"time":time}]}}),
            &Clock,
        );
        assert_eq!(task.edit_fields(&Clock), Err(InvalidTime));
    }
}

#[test]
fn numeric_dose_components_are_truncated_individually_before_normalization() {
    for (time, expected) in [
        ("8.9:30", "13:30"),
        ("9:45.7", "14:45"),
        ("-0.8:32", "05:32"),
        ("1e1:30", "15:30"),
        ("0:3e1", "05:30"),
        ("0xF:0xA", "20:10"),
        ("0b101:10", "10:10"),
        ("0o12:23", "15:23"),
    ] {
        let edit = fields(json!({"medication":{"doses":[{"time":time}]}}));
        assert_eq!(
            edit["dosages"][0]["time"],
            format!("2026-03-07T{expected}:00.000Z"),
            "{time}"
        );
    }
}
