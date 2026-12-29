use super::{App, Failure, json, ready};
use yc_mobile::{
    task_record::collection::preview::assessment::appointment::form::*, visits::businesses::Page,
};

const TODAY: &str = "2026-03-08";
const DAY: &str = "2026-03-10";
const SLOT: &str = "8:15 AM - 8:45 AM";

impl FormHost for App {
    fn page(&self) -> &Page {
        &self.visits.page
    }
}
fn example() -> App {
    let mut app = App::new();
    let page = &mut app.visits.page;
    page.businesses = app.clinics.clone();
    page.services = app.services.clone();
    page.availability.push(json!({"businessId":"one","serviceId":"visit","slotsByDate":{
        "2026-03-07":app.visits.slots,"2026-03-08":[{"isAvailable":false}],"2026-03-09":[],
        "2026-03-10":app.visits.slots,"2026-03-11":app.visits.slots,"2026-99-99":app.visits.slots}}));
    app
}
fn mount(app: &App) -> Form<'_> {
    Form::open(app.booking(), app, TODAY).unwrap()
}

#[test]
fn initial_day_and_markers_only_cover_bookable_dates() {
    let app = example();
    let form = mount(&app);
    let view = form.view(&app, false).unwrap();
    assert_eq!(view.date, DAY);
    assert_eq!(view.dates, [DAY, "2026-03-11"]);
    assert_eq!(view.slots, [SLOT]);
    assert!(view.selected.is_none());
    assert_eq!(view.appointment_type, "Observations");
    assert_eq!(view.companion, "pet");
    assert_eq!(view.business["title"], "Oak");
    assert_eq!(
        form.query(),
        json!({"serviceId":"visit","businessId":"one","date":DAY})
    );
    assert_eq!(
        view.agreements,
        [
            ("emergency-optional", false),
            ("business-terms", false),
            ("app-terms", false)
        ]
    );
    assert_eq!(
        form.validation(&view).as_deref(),
        Some("Please select time slot, agreements to continue.")
    );
}
#[test]
fn changing_dates_clears_the_time_and_preserves_the_agreements() {
    let app = example();
    let mut form = mount(&app);
    form.choose_slot(&app, SLOT).unwrap();
    form.business_terms = true;
    form.app_terms = true;
    assert!(form.validation(&form.view(&app, false).unwrap()).is_none());
    assert_eq!(form.choose_date("2026-03-07"), Err(Failure::Slot));
    assert_eq!(form.choose_date("2026-02-31"), Err(Failure::Slot));
    assert_eq!(
        form.view(&app, false).unwrap().selected.as_deref(),
        Some(SLOT)
    );
    form.choose_date("2026-03-11").unwrap();
    let new = form.view(&app, false).unwrap();
    assert!(new.selected.is_none());
    assert_eq!(form.query()["date"], "2026-03-11");
    assert_eq!(
        form.validation(&new).as_deref(),
        Some("Please select time slot to continue.")
    );
    assert_eq!(
        ready(form.book(&mut app.visits(), "pet", &[])).err(),
        Some(Failure::Slot)
    );
    assert!(app.visits.wire.borrow().is_empty());
}
#[test]
fn ambiguous_windows_do_not_silently_choose_a_practitioner() {
    let mut app = example();
    let window = app.visits.slots[0].clone();
    let mut another = window.clone();
    another["vetIds"] = json!(["another"]);
    app.visits.page.availability[0]["slotsByDate"][DAY] = json!([window, another]);
    let mut form = mount(&app);
    assert_eq!(form.choose_slot(&app, SLOT), Err(Failure::Slot));
    assert_eq!(form.choose_slot(&app, "missing"), Err(Failure::Slot));
    assert!(form.view(&app, false).unwrap().selected.is_none());
}
#[test]
fn fee_badges_and_locked_service_details_follow_the_catalogue() {
    for (currency, value, badge) in [
        ("eur", 17.5, json!("€17.5")),
        ("USD", 10.0, json!("$10")),
        ("other", 1.25, json!("$1.25")),
        ("EUR", 0.0, json!(null)),
    ] {
        let mut app = example();
        let data = &mut app.visits.page.services[0];
        data["basePrice"] = json!(value);
        data["currency"] = json!(currency);
        data["description"] = json!("At the clinic");
        let view = mount(&app).view(&app, false).unwrap();
        assert_eq!(
            view.service,
            json!({"title":"Daily","subtitlePrimary":"At the clinic","badgeText":badge,"showAvatar":false,"interactive":false})
        );
    }
}
#[test]
fn missing_details_keep_the_confirmed_service_but_foreign_slots_are_hidden() {
    let mut app = example();
    app.visits.page.services.clear();
    app.visits.page.availability[0]["serviceId"] = json!("unrelated");
    let mut form = mount(&app);
    let view = form.view(&app, false).unwrap();
    assert_eq!(view.service["title"], "Daily");
    assert_eq!(
        view.service["subtitlePrimary"],
        "Observational tool assessment"
    );
    assert_eq!(view.date, TODAY);
    assert!(view.slots.is_empty() && view.dates.is_empty());
    assert_eq!(form.choose_slot(&app, SLOT), Err(Failure::Slot));
}
#[test]
fn stale_and_unavailable_forms_do_not_expose_another_practice() {
    let app = example();
    assert_eq!(
        Form::open(app.booking(), &app, "not a day").err(),
        Some(Failure::Slot)
    );
    let mut app = example();
    app.visits.page.services[0]["businessId"] = json!("elsewhere");
    assert_eq!(
        Form::open(app.booking(), &app, TODAY).err(),
        Some(Failure::Unavailable)
    );
    let app = example();
    let form = mount(&app);
    app.offered.set(false);
    assert_eq!(form.view(&app, false).err(), Some(Failure::Unavailable));
    app.offered.set(true);
    app.tasks.borrow_mut().reset();
    assert_eq!(form.view(&app, false).err(), Some(Failure::Unavailable));
}
#[test]
fn an_empty_service_name_keeps_the_form_from_sending() {
    let mut app = example();
    app.visits.page.services[0]["name"] = json!("   ");
    let mut form = mount(&app);
    form.choose_slot(&app, SLOT).unwrap();
    form.app_terms = true;
    form.business_terms = true;
    let view = form.view(&app, false).unwrap();
    assert_eq!(
        form.validation(&view).as_deref(),
        Some("Please select service to continue.")
    );
    assert_eq!(
        ready(form.book(&mut app.visits(), "pet", &[])).err(),
        Some(Failure::Unavailable)
    );
    assert!(app.visits.wire.borrow().is_empty());
}
#[test]
fn booking_waits_for_loading_and_preserves_the_visit_on_completion() {
    let app = example();
    let mut list = app.visits();
    let mut form = mount(&app);
    form.choose_slot(&app, SLOT).unwrap();
    form.app_terms = true;
    form.business_terms = true;
    form.emergency_confirmed = true;
    form.concern = "Blue note".into();
    list.loading = true;
    assert!(form.view(&app, list.loading).unwrap().disabled);
    assert_eq!(
        ready(form.book(&mut list, "pet", &[])).err(),
        Some(Failure::Unavailable)
    );
    list.loading = false;
    assert_eq!(
        ready(form.book(&mut list, "other", &[])).err(),
        Some(Failure::Unavailable)
    );
    assert!(app.visits.wire.borrow().is_empty());
    let receipt = ready(form.book(&mut list, "pet", &[])).unwrap();
    assert!(receipt.linked);
    assert_eq!(receipt.visit.appointment["id"], "appt");
    assert!(
        app.visits.wire.borrow()[0]
            .to_string()
            .contains("Blue note")
    );
    assert!(form.view(&app, false).unwrap().disabled);
    assert_eq!(app.visits.wire.borrow().len(), 1);
}

#[test]
fn the_optional_acknowledgement_does_not_make_an_observation_visit_an_emergency() {
    for confirmed in [false, true] {
        let app = example();
        let mut form = agreed(&app);
        form.emergency_confirmed = confirmed;
        let view = form.view(&app, false).unwrap();
        assert_eq!(view.appointment_type, "Observations");
        assert_eq!(view.agreements[0], ("emergency-optional", confirmed));
        assert_eq!(form.validation(&view), None);

        let mut visits = app.visits();
        ready(form.book(&mut visits, "pet", &[])).unwrap();
        let sent = app.visits.wire.borrow();
        assert_eq!(sent.len(), 1);
        let flags: Vec<_> = sent[0]["extension"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| {
                item["url"]
                    == "https://yosemitecrew.com/fhir/StructureDefinition/appointment-is-emergency"
            })
            .map(|item| item["valueBoolean"].as_bool())
            .collect();
        assert_eq!(flags, [Some(false)]);
    }
}

#[test]
fn requested_visit_without_invoice_opens_the_confirmed_booking() {
    let mut app = example();
    app.visits.direct = true;
    let row = app.visits.reply.get_mut().as_mut().unwrap();
    row["resourceType"] = json!("Appointment");
    row["status"] = json!("REQUESTED");
    row["start"] = json!("2026-03-10T07:15:00Z");
    row["end"] = json!("2026-03-10T07:45:00Z");
    let mut form = agreed(&app);
    let mut visits = app.visits();
    let receipt = ready(form.book(&mut visits, "pet", &[])).unwrap();
    assert!(receipt.linked);
    assert_eq!(
        receipt.invoice_params(),
        json!({"appointmentId":"appt","companionId":"pet","invoice":null,"paymentIntent":null})
    );
    assert_eq!(visits.items()[0]["id"], "appt");
    assert_eq!(visits.items()[0]["status"], "REQUESTED");
    assert!(visits.display_rows().is_empty());
    assert_eq!(app.writes.borrow()[1].1, json!({"appointmentId":"appt"}));
}

fn agreed(app: &App) -> Form<'_> {
    let mut form = mount(app);
    form.choose_slot(app, SLOT).unwrap();
    form.business_terms = true;
    form.app_terms = true;
    form
}

#[test]
fn unsuccessful_confirmation_never_rebooks_or_links_an_unknown_visit() {
    for code in [409, 500] {
        let mut app = example();
        app.visits.post_failure = Some(code);
        let mut form = agreed(&app);
        let mut visits = app.visits();
        assert!(matches!(
            ready(form.book(&mut visits, "pet", &[])),
            Err(Failure::Unconfirmed(_))
        ));
        assert!(form.view(&app, false).unwrap().disabled);
        assert!(matches!(
            ready(form.book(&mut visits, "pet", &[])),
            Err(Failure::Unavailable)
        ));
        assert_eq!(app.visits.wire.borrow().len(), 1);
        assert_eq!(app.writes.borrow().len(), 1);
        assert!(visits.items().is_empty());
    }
}

#[test]
fn submitted_service_uses_the_trimmed_current_label() {
    let mut app = example();
    app.visits.page.services[0]["name"] = json!("\u{feff}Daily follow-up\u{a0}");
    let mut form = agreed(&app);
    ready(form.book(&mut app.visits(), "pet", &[])).unwrap();
    let wire = app.visits.wire.borrow();
    assert_eq!(wire[0]["serviceType"][0]["text"], "Daily follow-up");
    assert_eq!(
        wire[0]["serviceType"][0]["coding"][0]["display"],
        "Daily follow-up"
    );
}
