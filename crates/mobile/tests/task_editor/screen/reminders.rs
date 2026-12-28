use super::{ADD, Action, Phone, Screen, Stop, profile};
use serde_json::{Value, json};
use yc_mobile::task_record::{
    calendar::{Access, Failed, Platform},
    collection::editor::{
        Editor,
        screen::reminders::{Action as Tap, Calendar, Effect},
    },
    draft::Form,
};

fn mounted<'a, 'store>(
    editor: &'a Editor<'store, Phone>,
    platform: Platform,
) -> Screen<'a, 'store, Phone> {
    let (mut form, _) = Screen::mount(editor, profile(), ADD).unwrap();
    assert_eq!(form.reminder(Tap::Mount(platform)), Ok(Some(Effect::Check)));
    form
}

fn calendar(id: &str, title: &str, source: &str) -> Calendar {
    Calendar {
        id: id.into(),
        title: title.into(),
        source: source.into(),
        writable: true,
    }
}

fn calendars() -> Vec<Calendar> {
    let mut readonly = calendar("r", "Read only", "Local");
    readonly.writable = false;
    vec![
        calendar("a", "Home", "Apple"),
        calendar("g", "Visits", "GOOGLE account"),
        calendar("x", "Events", "iCloud"),
        calendar("s", "Shared", "Local"),
        calendar("w", "Google work", "Local"),
        calendar("t", "iCloud shared", ""),
        readonly,
    ]
}

fn load(s: &mut Screen<'_, '_, Phone>, rows: Vec<Calendar>) {
    assert_eq!(
        s.reminder(Tap::Checked(Access::Authorized)),
        Ok(Some(Effect::List))
    );
    assert_eq!(s.reminder(Tap::Listed(Ok(rows))), Ok(None));
}

#[test]
fn permission_and_calendar_results_are_consumed_in_order_once() {
    let phone = Phone::default();
    let editor = phone.editor();
    let (mut form, _) = Screen::mount(&editor, profile(), ADD).unwrap();
    assert_eq!(form.reminder_view(), Err(Stop::Unavailable));
    assert_eq!(
        form.reminder(Tap::Requested(Access::Authorized)),
        Err(Stop::Unavailable)
    );
    assert_eq!(
        form.reminder(Tap::Mount(Platform::Ios)),
        Ok(Some(Effect::Check))
    );
    assert_eq!(
        form.reminder(Tap::Mount(Platform::Ios)),
        Err(Stop::InvalidChoice)
    );
    assert_eq!(
        form.reminder(Tap::Listed(Ok(calendars()))),
        Err(Stop::InvalidChoice)
    );
    assert_eq!(
        form.reminder(Tap::Checked(Access::Request)),
        Ok(Some(Effect::Request))
    );
    assert_eq!(
        form.reminder(Tap::Requested(Access::Authorized)),
        Ok(Some(Effect::List))
    );
    let waiting = form.reminder_view().unwrap();
    assert_eq!(
        waiting["menu"]["items"],
        json!([{"id":"loading","label":"Loading calendars...","icon":"calendar","status":"connecting"}])
    );
    assert_eq!(form.reminder(Tap::Choose(Some("loading"))), Ok(None));
    assert_eq!(form.reminder(Tap::Choose(None)), Ok(None));
    assert_eq!(form.reminder(Tap::Listed(Ok(calendars()))), Ok(None));
    let loaded = form.reminder_view().unwrap();
    assert_eq!(
        form.reminder(Tap::Checked(Access::Request)),
        Err(Stop::InvalidChoice)
    );
    assert_eq!(
        form.reminder(Tap::Listed(Ok(vec![]))),
        Err(Stop::InvalidChoice)
    );
    assert_eq!(form.reminder_view().unwrap(), loaded);
    assert!(phone.log().is_empty());
}

#[test]
fn denied_and_empty_devices_explain_distinct_next_steps() {
    let phone = Phone::default();
    let editor = phone.editor();
    for n in 0..4 {
        let mut s = mounted(&editor, Platform::Android);
        match n {
            0 => {
                assert_eq!(s.reminder(Tap::Checked(Access::Unavailable)), Ok(None));
            }
            1 => {
                s.reminder(Tap::Checked(Access::Request)).unwrap();
                assert_eq!(s.reminder(Tap::Requested(Access::Unavailable)), Ok(None));
            }
            2 => {
                s.reminder(Tap::Checked(Access::Authorized)).unwrap();
                s.reminder(Tap::Listed(Err(Failed))).unwrap();
            }
            _ => load(&mut s, vec![]),
        }
        let v = s.reminder_view().unwrap();
        assert_eq!(
            v["menu"]["emptyMessage"],
            if n < 2 {
                "Enable calendar permission to pick a calendar"
            } else {
                "No writable calendars found"
            }
        );
        assert_eq!(v["menu"]["items"], json!([]));
        assert!(v["display"].is_null());
        s.reminder(Tap::Sync(true)).unwrap();
        assert_eq!(s.reminder(Tap::Choose(Some("s"))), Err(Stop::InvalidChoice));
        assert_eq!(
            s.reminder_view().unwrap()["display"]["placeholder"],
            "Google Calendar"
        );
    }
}

#[test]
fn only_writable_calendars_for_this_platform_are_selectable() {
    let phone = Phone::default();
    let editor = phone.editor();
    for (platform, expected, hidden) in [
        (Platform::Ios, vec!["a", "x", "s", "w", "t"], vec!["r", "g"]),
        (
            Platform::Android,
            vec!["g", "s", "w", "t"],
            vec!["r", "a", "x"],
        ),
    ] {
        let mut form = mounted(&editor, platform);
        load(&mut form, calendars());
        let v = form.reminder_view().unwrap();
        let items = v["menu"]["items"].as_array().unwrap();
        assert_eq!(
            items
                .iter()
                .map(|e| e["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            expected
        );
        for item in items {
            let icon = match item["id"].as_str().unwrap() {
                "s" => "calendar",
                "g" | "w" => "google",
                _ => "icloud",
            };
            assert_eq!(item["icon"], icon);
            assert_eq!(item["status"], "available");
        }
        form.reminder(Tap::Sync(true)).unwrap();
        for id in hidden {
            assert_eq!(
                form.reminder(Tap::Choose(Some(id))),
                Err(Stop::InvalidChoice)
            );
        }
    }
}

#[test]
fn a_calendar_choice_clears_the_field_error_and_keeps_the_device_identifier() {
    let phone = Phone::default();
    let editor = phone.editor();
    let mut form = mounted(&editor, Platform::Ios);
    load(&mut form, calendars());
    form.reminder(Tap::Sync(true)).unwrap();
    form.apply(Action::Validate).unwrap();
    let missing = form.reminder_view().unwrap();
    assert_eq!(
        missing["display"]["error"],
        "Please select a calendar provider"
    );
    assert_eq!(missing["display"]["placeholder"], "iCloud Calendar");
    assert_eq!(
        form.reminder(Tap::Choose(Some("a"))),
        Ok(Some(Effect::Close))
    );
    let chosen = form.reminder_view().unwrap();
    assert_eq!(
        chosen["display"],
        json!({"label":"Calendar provider","value":"Home","placeholder":"iCloud Calendar","error":null})
    );
    assert_eq!(
        chosen["menu"]["selectedItem"],
        json!({"id":"a","label":"Home","icon":"icloud"})
    );
    form.reminder(Tap::Sync(false)).unwrap();
    assert_eq!(
        form.reminder(Tap::Choose(Some("s"))),
        Err(Stop::InvalidChoice)
    );
    assert!(form.reminder_view().unwrap()["display"].is_null());
    form.reminder(Tap::Sync(true)).unwrap();
    assert_eq!(form.reminder_view().unwrap(), chosen);
    let data: Form = serde_json::from_value(form.view().unwrap()["fields"].clone()).unwrap();
    let sent = data.draft("pet", None, None, &phone).unwrap();
    assert_eq!(sent["calendarProvider"], "a");
    assert_eq!(sent["syncWithCalendar"], true);
}

#[test]
fn a_missing_provider_stays_unknown_and_ambiguous_results_do_not_overwrite_it() {
    let phone = Phone::default();
    let editor = phone.editor();
    let mut form = mounted(&editor, Platform::Ios);
    form.apply(Action::Field("calendarProvider", json!("old")))
        .unwrap();
    form.reminder(Tap::Sync(true)).unwrap();
    load(
        &mut form,
        vec![calendar("two", "A", "Local"), calendar("two", "B", "Local")],
    );
    let before = form.view().unwrap();
    assert_eq!(
        form.reminder_view().unwrap()["menu"]["selectedItem"],
        json!({"id":"old","label":"Unknown"})
    );
    assert_eq!(
        form.reminder(Tap::Choose(Some("two"))),
        Err(Stop::InvalidChoice)
    );
    assert_eq!(
        form.reminder(Tap::Choose(Some(""))),
        Err(Stop::InvalidChoice)
    );
    assert_eq!(form.view().unwrap(), before);
}

#[test]
fn all_reminder_radios_toggle_and_reach_the_saved_offset() {
    let phone = Phone::default();
    let editor = phone.editor();
    let mut form = mounted(&editor, Platform::Ios);
    let sent = |s: &Screen<'_, '_, Phone>| {
        let data: Form = serde_json::from_value(s.view().unwrap()["fields"].clone()).unwrap();
        data.draft("pet", None, None, &phone).unwrap()["reminder"].clone()
    };
    assert_eq!(
        form.reminder(Tap::Press("1-hour-prior")),
        Err(Stop::InvalidChoice)
    );
    form.reminder(Tap::Reminder(true)).unwrap();
    assert_eq!(
        form.reminder(Tap::Press("made-up")),
        Err(Stop::InvalidChoice)
    );
    assert_eq!(
        form.reminder_view().unwrap()["reminder"]["accessibilityLabel"],
        "Reminder"
    );
    for (n, (label, minutes)) in [
        ("5-mins-prior", 5),
        ("30-mins-prior", 30),
        ("1-hour-prior", 60),
        ("12-hours-prior", 720),
        ("1-day-prior", 1440),
        ("3-days-prior", 4320),
    ]
    .into_iter()
    .enumerate()
    {
        form.reminder(Tap::Press(label)).unwrap();
        let v = form.reminder_view().unwrap();
        let pills = v["pills"].as_array().unwrap();
        assert_eq!(pills.len(), 6);
        assert_eq!(
            pills[n],
            json!({"accessibilityLabel":label,"accessibilityRole":"radio","accessibilityState":{"selected":true}})
        );
        assert_eq!(
            pills
                .iter()
                .filter(|item| item["accessibilityState"]["selected"] == true)
                .count(),
            1
        );
        assert_eq!(sent(&form), json!({"enabled":true,"offsetMinutes":minutes}));
        form.reminder(Tap::Press(label)).unwrap();
        assert_eq!(
            form.view().unwrap()["fields"]["reminderOptions"],
            Value::Null
        );
        assert_eq!(sent(&form)["offsetMinutes"], 30);
    }
}

#[test]
fn disabling_a_reminder_hides_the_options_but_keeps_the_choice() {
    let phone = Phone::default();
    let editor = phone.editor();
    let mut s = mounted(&editor, Platform::Android);
    s.reminder(Tap::Reminder(true)).unwrap();
    s.reminder(Tap::Press("5-mins-prior")).unwrap();
    let shown = s.reminder_view().unwrap();
    s.reminder(Tap::Reminder(false)).unwrap();
    assert_eq!(s.reminder_view().unwrap()["pills"], json!([]));
    let data: Form = serde_json::from_value(s.view().unwrap()["fields"].clone()).unwrap();
    assert!(data.draft("pet", None, None, &phone).unwrap()["reminder"].is_null());
    s.reminder(Tap::Reminder(true)).unwrap();
    assert_eq!(s.reminder_view().unwrap(), shown);
}

#[test]
fn a_late_calendar_list_cannot_cross_accounts() {
    let phone = Phone::default();
    let editor = phone.editor();
    let mut s = mounted(&editor, Platform::Ios);
    s.reminder(Tap::Checked(Access::Authorized)).unwrap();
    phone.store.borrow_mut().reset();
    assert_eq!(
        s.reminder(Tap::Listed(Ok(calendars()))),
        Err(Stop::Unavailable)
    );
    assert_eq!(s.reminder_view(), Err(Stop::Unavailable));
    assert!(phone.log().is_empty());
}

#[test]
fn an_add_only_grant_cannot_list_or_choose_calendars() {
    let phone = Phone::default();
    let editor = phone.editor();
    for platform in [Platform::Ios, Platform::Android] {
        for prompt in [false, true] {
            let mut s = mounted(&editor, platform);
            let result = if prompt {
                assert_eq!(
                    s.reminder(Tap::Checked(Access::Request)),
                    Ok(Some(Effect::Request))
                );
                s.reminder(Tap::Requested(Access::AddOnly))
            } else {
                s.reminder(Tap::Checked(Access::AddOnly))
            };
            assert_eq!(result, Ok(None));
            assert_eq!(
                s.reminder(Tap::Listed(Ok(calendars()))),
                Err(Stop::InvalidChoice)
            );
            let view = s.reminder_view().unwrap();
            assert_eq!(view["menu"]["items"], json!([]));
            assert_eq!(
                view["menu"]["emptyMessage"],
                "Enable calendar permission to pick a calendar"
            );
        }
    }
}
