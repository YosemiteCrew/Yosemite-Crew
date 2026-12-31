use super::{
    ADD, Action, Companion, EDIT, PET, Phone, Profile, Screen, Stop, choose, profile, row,
};
use serde_json::{Value, json};
use yc_mobile::task_record::collection::editor::screen::assignment::{
    Action as Tap, CoParent, Effect, Person,
};

fn contact(id: &str) -> CoParent<'_> {
    CoParent {
        companion: "pet",
        status: "Accepted",
        role: "CO-PARENT",
        tasks: Some(true),
        parent: Some(id),
        id: None,
        user: None,
        person: Person::default(),
    }
}

fn people<'a>(contacts: &'a [CoParent<'a>]) -> Tap<'a> {
    Tap::Loaded {
        companion: "pet",
        me: Person {
            first_name: Some("Sam"),
            last_name: Some("Hill"),
            avatar: Some("asset:/me"),
            ..Person::default()
        },
        contacts,
    }
}

#[test]
fn the_current_parent_comes_first_and_duplicates_keep_the_first_matching_photo() {
    let phone = Phone::default();
    let editor = phone.editor();
    let (mut ui, _) = Screen::mount(&editor, profile(), ADD).unwrap();
    let mut alex = contact("other");
    alex.person = Person {
        first_name: Some("\u{feff}  Alex"),
        last_name: Some("West\u{a0}"),
        avatar: Some("asset:/other"),
        email: None,
    };
    ui.assignment(people(&[contact("guardian"), alex, contact("other")]))
        .unwrap();
    let view = ui.assignment_view().unwrap();
    let me = json!({"id":"guardian","label":"Sam","avatar":"asset:/me"});
    assert_eq!(
        view["menu"],
        json!({"title":"Assign task to","items":[me,{"id":"other","label":"Alex West","avatar":"asset:/other"}],"selectedItem":me,"emptyMessage":"No users available"})
    );
    assert_eq!(
        view["display"],
        json!({"label":"Assign to","value":"Sam","placeholder":"Assign to","initial":"S","error":null})
    );
    assert_eq!(ui.assignment(Tap::Open), Ok(Some(Effect::Open)));
    assert_eq!(ui.assignment(Tap::Choose(None)), Ok(None));
    assert_eq!(ui.assignment_view().unwrap(), view);
}

#[test]
fn assignment_follows_the_edited_pet_even_with_a_different_pet_selected() {
    let phone = Phone::seeded(false, false);
    let editor = phone.editor();
    let mut input = profile();
    input.selected = Some("elsewhere");
    let (mut ui, _) = Screen::mount(&editor, input, EDIT).unwrap();
    let other = CoParent {
        companion: "elsewhere",
        ..contact("elsewhere-parent")
    };
    ui.assignment(people(&[other, contact("same-pet")]))
        .unwrap();
    assert_eq!(
        ui.assignment(Tap::Loaded {
            companion: "elsewhere",
            me: Person::default(),
            contacts: &[]
        }),
        Err(Stop::Unavailable)
    );
    assert_eq!(
        ui.assignment(Tap::Choose(Some("elsewhere-parent"))),
        Err(Stop::InvalidChoice)
    );
    assert_eq!(
        ui.assignment(Tap::Choose(Some("same-pet"))),
        Ok(Some(Effect::Close))
    );
    assert_eq!(ui.view().unwrap()["fields"]["assignedTo"], "same-pet");
}

#[test]
fn pending_primary_and_disallowed_contacts_are_not_choices() {
    let phone = Phone::default();
    let editor = phone.editor();
    let (mut ui, _) = Screen::mount(&editor, profile(), ADD).unwrap();
    ui.assignment(people(&[
        CoParent {
            role: "PRIMARY",
            ..contact("primary")
        },
        CoParent {
            status: "pending",
            ..contact("pending")
        },
        CoParent {
            tasks: Some(false),
            ..contact("restricted")
        },
        contact(""),
    ]))
    .unwrap();
    assert_eq!(
        ui.assignment_view().unwrap()["menu"]["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    for id in ["primary", "pending", "restricted", "", "unknown"] {
        assert_eq!(
            ui.assignment(Tap::Choose(Some(id))),
            Err(Stop::InvalidChoice)
        );
        assert_eq!(
            ui.apply(Action::Field("assignedTo", json!(id))),
            Err(Stop::InvalidChoice)
        );
    }
    assert_eq!(ui.view().unwrap()["fields"]["assignedTo"], "guardian");
}

#[test]
fn an_assignment_must_still_be_available_when_the_user_saves() {
    let phone = Phone::default();
    let editor = phone.editor();
    let (mut ui, _) = Screen::mount(&editor, profile(), ADD).unwrap();
    ui.apply(choose("hygiene", "give-bath")).unwrap();
    ui.apply(Action::Field("frequency", json!("once"))).unwrap();
    ui.assignment(people(&[contact("carer")])).unwrap();
    ui.assignment(Tap::Choose(Some("carer"))).unwrap();
    ui.assignment(people(&[])).unwrap();
    assert_eq!(
        ui.assignment_view().unwrap()["menu"]["selectedItem"],
        json!({"id":"carer","label":"Unknown"})
    );
    assert!(matches!(ui.prepare(false), Err(Stop::InvalidChoice)));
    assert_eq!(phone.log(), "");
    ui.assignment(Tap::Choose(Some("guardian"))).unwrap();
    assert!(ui.prepare(false).is_ok());
}

#[test]
fn changing_pet_discards_the_old_list_and_blocks_late_choices() {
    let phone = Phone::default();
    let editor = phone.editor();
    let pets = [PET, Companion { id: "two", ..PET }];
    let (mut ui, _) = Screen::mount(
        &editor,
        Profile {
            companions: &pets,
            ..profile()
        },
        ADD,
    )
    .unwrap();
    ui.assignment(people(&[contact("carer")])).unwrap();
    ui.assignment(Tap::Choose(Some("carer"))).unwrap();
    ui.apply(Action::Select(Some("two"))).unwrap();
    assert_eq!(ui.assignment_view().unwrap()["menu"]["items"], json!([]));
    assert_eq!(
        ui.assignment(Tap::Choose(Some("carer"))),
        Err(Stop::InvalidChoice)
    );
    assert_eq!(
        ui.assignment(people(&[contact("carer")])),
        Err(Stop::Unavailable)
    );
    assert!(matches!(ui.prepare(false), Err(Stop::InvalidChoice)));
}

#[test]
fn saved_aliases_keep_the_display_name_without_changing_the_selection() {
    for id in ["alias", "code"] {
        let phone = Phone::default();
        let mut task = row();
        task["assignedTo"] = json!(id);
        phone.fetch(json!([task]));
        let editor = phone.editor();
        let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
        let user = CoParent {
            id: Some("alias"),
            user: Some("code"),
            person: Person {
                first_name: Some("ßeta"),
                ..Person::default()
            },
            ..contact("canonical")
        };
        ui.assignment(people(&[user])).unwrap();
        let view = ui.assignment_view().unwrap();
        assert_eq!(view["display"]["value"], "ßeta");
        assert_eq!(view["display"]["initial"], "SS");
        assert_eq!(
            view["menu"]["selectedItem"],
            json!({"id":id,"label":"Unknown"})
        );
        assert_eq!(
            ui.assignment(Tap::Choose(Some(id))),
            Err(Stop::InvalidChoice)
        );
        assert_eq!(ui.view().unwrap()["dirty"], false);
    }
}

#[test]
fn a_person_without_a_parent_id_can_be_selected_by_an_available_identifier() {
    let phone = Phone::default();
    let editor = phone.editor();
    let (mut ui, _) = Screen::mount(
        &editor,
        Profile {
            parent: None,
            user: None,
            ..profile()
        },
        ADD,
    )
    .unwrap();
    ui.assignment(people(&[
        CoParent {
            id: Some("alias"),
            tasks: None,
            person: Person {
                email: Some("example@example.invalid"),
                ..Person::default()
            },
            ..contact("")
        },
        CoParent {
            user: Some("user"),
            ..contact("")
        },
    ]))
    .unwrap();
    ui.apply(Action::Validate).unwrap();
    let v = ui.assignment_view().unwrap();
    assert!(v["display"]["label"].is_null());
    assert_eq!(v["display"]["value"], "");
    assert_eq!(v["display"]["error"], "Assigned to is required");
    assert_eq!(
        v["menu"]["items"],
        json!([{"id":"alias","label":"example@example.invalid"},{"id":"user","label":"Co-parent"}])
    );
    ui.assignment(Tap::Choose(Some("user"))).unwrap();
    assert!(ui.assignment_view().unwrap()["display"]["error"].is_null());
}

#[test]
fn the_note_preserves_whitespace_and_invalid_values_leave_the_text_in_place() {
    let phone = Phone::seeded(false, false);
    let editor = phone.editor();
    let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    assert!(
        ui.assignment(Tap::Note("  First line\n🍃  "))
            .unwrap()
            .is_none()
    );
    let v = ui.assignment_view().unwrap();
    assert_eq!(
        v["note"],
        json!({"label":"Additional note","value":"  First line\n🍃  ","multiline":true,"numberOfLines":3})
    );
    assert_eq!(
        ui.apply(Action::Field("additionalNote", Value::Null)),
        Err(Stop::InvalidChoice)
    );
    assert_eq!(ui.assignment_view().unwrap(), v);
    ui.assignment(Tap::Note("")).unwrap();
    assert_eq!(ui.view().unwrap()["fields"]["additionalNote"], "");
}

#[test]
fn the_owner_must_still_be_present_before_applying_a_choice() {
    let phone = Phone::default();
    let editor = phone.editor();
    let (mut ui, _) = Screen::mount(&editor, profile(), ADD).unwrap();
    ui.assignment(Tap::Loaded {
        companion: "pet",
        me: Person::default(),
        contacts: &[],
    })
    .unwrap();
    assert_eq!(ui.assignment_view().unwrap()["display"]["value"], "You");
    phone.store.borrow_mut().reset();
    assert_eq!(
        ui.assignment(Tap::Choose(Some("guardian"))),
        Err(Stop::Unavailable)
    );
    assert_eq!(ui.assignment_view(), Err(Stop::Unavailable));
}
