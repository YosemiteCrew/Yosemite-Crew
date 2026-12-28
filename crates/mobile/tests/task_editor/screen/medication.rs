use super::{ADD, Action, EDIT, Phone, Screen, Stop, choose, profile, row};
use serde_json::{Value, json};
use yc_mobile::task_record::collection::editor::{
    Editor,
    screen::medication::{Action as Tap, Effect, Menu, Platform},
};

fn medication<'a, 'store>(editor: &'a Editor<'store, Phone>) -> Screen<'a, 'store, Phone> {
    let (mut screen, _) = Screen::mount(editor, profile(), ADD).unwrap();
    screen.apply(choose("health", "give-medication")).unwrap();
    screen
}

const NOW: &str = "2026-03-08T01:45:59.124Z";
const LATER: &str = "2026-11-01T14:35:12.250Z";
const FIRST: &str = "dosage_1772934359124";

#[test]
fn the_form_keeps_saved_doses_until_the_next_confirmed_edit() {
    let phone = Phone::default();
    let editor = phone.editor();
    let mut form = medication(&editor);
    form.apply(Action::Validate).unwrap();
    assert!(form.view().unwrap()["errors"]["dosages"].is_string());
    {
        let mut controls = form.medication(Platform::Ios).unwrap();
        assert_eq!(controls.apply(Tap::Open), Ok(Some(Effect::OpenDosage)));
        controls.apply(Tap::Add).unwrap();
        controls.apply(Tap::Rename(FIRST, "First 🐕")).unwrap();
        let pending = controls.view().unwrap();
        assert!(pending["count"].is_null());
        assert_eq!(
            pending["draft"],
            json!([{"id":FIRST,"label":"First 🐕","time":NOW}])
        );
        assert_eq!(controls.apply(Tap::Save), Ok(Some(Effect::SavedDosage)));
        assert_eq!(controls.apply(Tap::Save), Err(Stop::InvalidChoice));
        controls.apply(Tap::Open).unwrap();
        controls.apply(Tap::Remove(FIRST)).unwrap();
        assert_eq!(controls.apply(Tap::Dismiss), Ok(Some(Effect::CloseSheet)));
        controls.apply(Tap::Open).unwrap();
        let v = controls.view().unwrap();
        assert_eq!(v["draft"], pending["draft"]);
        assert_eq!(v["count"], "1 dosage");
    }
    let v = form.view().unwrap();
    assert_eq!(v["fields"]["dosages"][0]["label"], "First 🐕");
    assert!(v["errors"].get("dosages").is_none());
    assert!(phone.log().is_empty());
}

#[test]
fn same_clock_additions_keep_distinct_rows_and_stable_names() {
    let phone = Phone::default();
    let editor = phone.editor();
    let mut form = medication(&editor);
    let mut s = form.medication(Platform::Android).unwrap();
    s.apply(Tap::Open).unwrap();
    for _ in 0..3 {
        s.apply(Tap::Add).unwrap();
    }
    let v = s.view().unwrap();
    assert_eq!(v["draft"][0]["id"], FIRST);
    assert_eq!(v["draft"][2]["label"], "Dose 3");
    let second = v["draft"][1]["id"].as_str().unwrap();
    let third = v["draft"][2]["id"].as_str().unwrap();
    assert_ne!(second, FIRST);
    assert_ne!(second, third);
    s.apply(Tap::Remove(second)).unwrap();
    s.apply(Tap::Rename(third, "Evening")).unwrap();
    assert_eq!(s.apply(Tap::Remove(second)), Err(Stop::InvalidChoice));
    s.apply(Tap::Save).unwrap();
    let v = s.view().unwrap();
    assert_eq!(v["count"], "2 dosages");
    assert_eq!(v["cards"][0]["label"], "Dose 1");
    assert_eq!(v["cards"][1]["label"], "Evening");
}

#[test]
fn ios_previews_dates_and_dismisses_without_changing_saved_fields() {
    let phone = Phone::default();
    let editor = phone.editor();
    let mut form = medication(&editor);
    let mut s = form.medication(Platform::Ios).unwrap();
    let before = s.view().unwrap();
    s.apply(Tap::End).unwrap();
    assert_eq!(
        s.view().unwrap()["picker"],
        json!({"value":NOW,"mode":"date","locale":null,"display":"spinner"})
    );
    s.apply(Tap::Roll(LATER.parse().unwrap())).unwrap();
    assert_eq!(s.view().unwrap()["picker"]["value"], LATER);
    assert_eq!(s.view().unwrap()["fields"], before["fields"]);
    s.apply(Tap::Cancel).unwrap();
    assert_eq!(s.view().unwrap(), before);
    s.apply(Tap::Start).unwrap();
    s.apply(Tap::Roll(LATER.parse().unwrap())).unwrap();
    s.apply(Tap::Done).unwrap();
    let v = s.view().unwrap();
    assert_eq!(v["start"], "01-NOV-2026");
    assert_eq!(v["fields"]["startDate"], LATER);
    assert!(v["picker"].is_null());
    assert_eq!(s.apply(Tap::Done), Err(Stop::InvalidChoice));
}

#[test]
fn android_picks_end_date_once_and_hides_it_only_for_once() {
    let phone = Phone::default();
    let editor = phone.editor();
    let mut form = medication(&editor);
    let mut s = form.medication(Platform::Android).unwrap();
    s.apply(Tap::End).unwrap();
    assert_eq!(s.view().unwrap()["picker"]["display"], "default");
    assert_eq!(s.apply(Tap::Done), Err(Stop::InvalidChoice));
    s.apply(Tap::Roll(LATER.parse().unwrap())).unwrap();
    let before = s.view().unwrap();
    assert_eq!(before["end"], "01-NOV-2026");
    assert_eq!(before["start"], "08-MAR-2026");
    assert!(before["picker"].is_null());
    s.apply(Tap::Select(Menu::Frequency, Some("once"))).unwrap();
    let v = s.view().unwrap();
    assert_eq!(v["showEnd"], false);
    assert!(v["end"].is_null());
    assert_eq!(s.apply(Tap::End), Err(Stop::InvalidChoice));
    s.apply(Tap::Select(Menu::Frequency, Some("daily")))
        .unwrap();
    assert_eq!(s.view().unwrap()["end"], before["end"]);
}

#[test]
fn both_menus_preserve_option_order_display_labels_and_cancellation() {
    let phone = Phone::default();
    let editor = phone.editor();
    let mut form = medication(&editor);
    let mut s = form.medication(Platform::Ios).unwrap();
    let start = s.view().unwrap();
    assert_eq!(start["menus"][0]["hasSearch"], true);
    assert_eq!(
        start["menus"][0]["items"][0],
        json!({"id":"tablets-pills","label":"Tablets/Pills"})
    );
    assert_eq!(start["menus"][0]["items"].as_array().unwrap().len(), 9);
    assert_eq!(start["menus"][1]["hasSearch"], false);
    assert_eq!(start["menus"][1]["items"][3]["label"], "Monthly");
    assert_eq!(s.apply(Tap::Select(Menu::Type, None)), Ok(None));
    assert_eq!(
        s.apply(Tap::Select(Menu::Type, Some("weekly"))),
        Err(Stop::InvalidChoice)
    );
    assert_eq!(s.view().unwrap(), start);
    for (index, menu) in [Menu::Type, Menu::Frequency].into_iter().enumerate() {
        for item in start["menus"][index]["items"].as_array().unwrap() {
            assert_eq!(
                s.apply(Tap::Select(menu, item["id"].as_str())),
                Ok(Some(Effect::CloseSheet))
            );
            assert_eq!(&s.view().unwrap()["menus"][index]["selectedItem"], item);
        }
    }
}

#[test]
fn time_picker_preserves_metadata_and_the_unedited_dose() {
    let phone = Phone::default();
    let editor = phone.editor();
    let mut form = medication(&editor);
    let entries = json!([{"id":"a","label":"Morning","time":"00:05:45","extra":3},{"id":"b","label":"Noon","time":"12:00"}]);
    form.apply(Action::Field("dosages", entries.clone()))
        .unwrap();
    let mut s = form.medication(Platform::Ios).unwrap();
    s.apply(Tap::Open).unwrap();
    let v = s.view().unwrap();
    assert_eq!(v["cards"][0]["accessibilityLabel"], "Morning, 12:05 AM");
    assert_eq!(v["cards"][1]["accessibilityLabel"], "Noon, 12:00 PM");
    assert_eq!(v["addLabel"], "Add dose");
    assert_eq!(
        v["rows"][0],
        json!({"id":"a","label":"Morning","time":"12:05 AM","accessibilityRole":"button","accessibilityLabel":"Time, 12:05 AM","removeLabel":"Remove dose"})
    );
    s.apply(Tap::EditTime("a")).unwrap();
    assert_eq!(
        s.view().unwrap()["picker"],
        json!({"mode":"time","value":"2026-03-08T00:05:45.000Z","display":"spinner","locale":"en-US"})
    );
    s.apply(Tap::Roll(LATER.parse().unwrap())).unwrap();
    assert_eq!(s.apply(Tap::Save), Err(Stop::InvalidChoice));
    s.apply(Tap::Done).unwrap();
    assert_eq!(s.view().unwrap()["fields"]["dosages"], entries);
    s.apply(Tap::Save).unwrap();
    let saved = s.view().unwrap();
    assert_eq!(saved["fields"]["dosages"][0]["time"], LATER);
    assert_eq!(saved["fields"]["dosages"][0]["extra"], 3);
    assert_eq!(saved["fields"]["dosages"][1], entries[1]);
    assert_eq!(saved["cards"][0]["time"], "2:35 PM");
}

#[test]
fn android_dose_dismissal_and_commit_are_separate_from_form_save() {
    let phone = Phone::default();
    let editor = phone.editor();
    let mut form = medication(&editor);
    let mut s = form.medication(Platform::Android).unwrap();
    s.apply(Tap::Open).unwrap();
    s.apply(Tap::Add).unwrap();
    s.apply(Tap::EditTime(FIRST)).unwrap();
    let picker = s.view().unwrap()["picker"].clone();
    assert!(picker["locale"].is_null());
    assert_eq!(picker["value"], NOW);
    s.apply(Tap::Cancel).unwrap();
    assert_eq!(s.view().unwrap()["draft"][0]["time"], NOW);
    s.apply(Tap::EditTime(FIRST)).unwrap();
    s.apply(Tap::Roll(LATER.parse().unwrap())).unwrap();
    assert_eq!(s.view().unwrap()["draft"][0]["time"], LATER);
    assert!(s.view().unwrap()["picker"].is_null());
    assert_eq!(s.view().unwrap()["fields"]["dosages"], json!([]));
    s.apply(Tap::Dismiss).unwrap();
    assert_eq!(s.view().unwrap()["fields"]["dosages"], json!([]));
}

#[test]
fn ambiguous_doses_and_bad_times_cannot_edit_the_wrong_entry() {
    let phone = Phone::default();
    let editor = phone.editor();
    let mut form = medication(&editor);
    let rows = json!([{"id":"a","label":"Morning","time":"07:00"},{"id":"a","label":"Noon","time":"12:00"},{"id":"b","label":"Bedtime","time":"bad"}]);
    form.apply(Action::Field("dosages", rows.clone())).unwrap();
    let mut s = form.medication(Platform::Ios).unwrap();
    s.apply(Tap::Open).unwrap();
    for action in [
        Tap::Rename("a", "Other"),
        Tap::Remove("a"),
        Tap::EditTime("missing"),
        Tap::EditTime("b"),
        Tap::Open,
        Tap::End,
    ] {
        assert_eq!(s.apply(action), Err(Stop::InvalidChoice));
    }
    let v = s.view().unwrap();
    assert_eq!(v["draft"], rows);
    assert_eq!(v["rows"][2]["time"], "Invalid time");
    assert_eq!(v["picker"], Value::Null);
}

#[test]
fn stale_controls_hide_the_previous_account_and_block_commits() {
    let phone = Phone::default();
    let editor = phone.editor();
    let (mut screen, _) = Screen::mount(&editor, profile(), ADD).unwrap();
    assert!(matches!(
        screen.medication(Platform::Ios),
        Err(Stop::InvalidChoice)
    ));
    screen.apply(choose("health", "give-medication")).unwrap();
    let mut s = screen.medication(Platform::Ios).unwrap();
    s.apply(Tap::Open).unwrap();
    s.apply(Tap::Add).unwrap();
    phone.store.borrow_mut().reset();
    assert_eq!(s.view(), Err(Stop::Unavailable));
    assert_eq!(s.apply(Tap::Save), Err(Stop::Unavailable));
    assert!(phone.log().is_empty());
}

#[test]
fn closing_the_draft_leaves_the_original_edit_clean() {
    let phone = Phone::default();
    let mut task = row();
    task["category"] = json!("MEDICATION");
    task["medication"] = json!({"name":"Example","type":"capsule","frequency":"DAILY","doses":[{"id":"a","label":"First","time":"07:00"}]});
    phone.fetch(json!([task]));
    let editor = phone.editor();
    let (mut form, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    let initial = form.view().unwrap();
    {
        let mut s = form.medication(Platform::Ios).unwrap();
        s.apply(Tap::Open).unwrap();
        s.apply(Tap::Rename("a", "Discarded")).unwrap();
        s.apply(Tap::Dismiss).unwrap();
    }
    assert_eq!(form.view().unwrap(), initial);
    {
        let mut s = form.medication(Platform::Android).unwrap();
        s.apply(Tap::Open).unwrap();
        s.apply(Tap::Remove("a")).unwrap();
        s.apply(Tap::Save).unwrap();
    }
    assert_eq!(form.view().unwrap()["fields"]["dosages"], json!([]));
    assert_eq!(form.view().unwrap()["dirty"], true);
    assert!(phone.log().is_empty());
}

#[test]
fn the_selected_time_and_frequency_reach_the_task_payload_without_row_ids() {
    let phone = Phone::default();
    let editor = phone.editor();
    let mut form = medication(&editor);
    form.apply(Action::Field("medicineName", json!("Example")))
        .unwrap();
    {
        let mut s = form.medication(Platform::Android).unwrap();
        s.apply(Tap::Select(Menu::Frequency, Some("weekly")))
            .unwrap();
        s.apply(Tap::Select(Menu::Type, Some("tablets-pills")))
            .unwrap();
        s.apply(Tap::Open).unwrap();
        s.apply(Tap::Add).unwrap();
        s.apply(Tap::Rename(FIRST, "Later")).unwrap();
        s.apply(Tap::EditTime(FIRST)).unwrap();
        s.apply(Tap::Roll(LATER.parse().unwrap())).unwrap();
        s.apply(Tap::Save).unwrap();
    }
    let view = form.view().unwrap();
    let data: yc_mobile::task_record::draft::Form =
        serde_json::from_value(view["fields"].clone()).unwrap();
    let request = data.draft("pet", None, Some("UTC"), &phone).unwrap();
    assert_eq!(request["category"], "MEDICATION");
    assert_eq!(
        request["medication"],
        json!({
           "name":"Example","type":"tablets-pills","frequency":"WEEKLY",
           "doses":[{"dosage":"Later","time":"14:35"}]
        })
    );
    let pending = form.prepare(false).unwrap();
    super::ready(pending.confirm(super::Scope::This, Some("UTC"), super::Back::Tasks)).unwrap();
    assert_eq!(phone.log(), "POST Created(\"2026-03-08\")");
    assert_eq!(&*phone.bodies.borrow(), &[request]);
}
