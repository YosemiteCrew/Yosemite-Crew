use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::task::{Context, Poll, Waker};
use yc_mobile::task_record::{
    Host,
    collection::{
        Action, Collection, Outcome,
        preview::{
            self, Source,
            assessment::{Assessment, Directory, Error, Exit, Submit, discard},
        },
    },
};
use yc_shared::companion::Date;

const TOOL: &str = "abcdef001122334455667788";
const CAT: &str = "feline-grimace-scale";

fn ready<F: Future>(action: F) -> F::Output {
    match std::pin::pin!(action)
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("expected a completed request"),
    }
}

fn service(id: &str, business: &str, name: &str) -> Value {
    json!({"id":id,"businessId":business,"name":name,"specialty":"Observations","specialityId":"sp","basePrice":0})
}
fn daily() -> Value {
    json!({"id":TOOL,"name":"Daily","fields":[{"key":"present","type":"BOOLEAN","label":"Today?","required":true}]})
}

#[derive(Default)]
enum Response {
    #[default]
    Saved,
    Body(Value),
    Rejected,
    Interrupted,
    Switched,
    Waiting,
    Expired,
}
struct App {
    visits: appointment::Fixture,
    tasks: RefCell<Collection>,
    clinics: Vec<Value>,
    services: Vec<Value>,
    photos: Value,
    list: RefCell<Vec<Value>>,
    detail: Option<Value>,
    sign_out: bool,
    offered: Cell<bool>,
    response: Cell<Response>,
    writes: RefCell<Vec<(String, Value)>>,
}

impl Host for App {
    fn now(&self) -> Date {
        "2026-03-08T12:15:00Z".parse().unwrap()
    }
    fn local_instant(&self, wall: &str) -> Option<Date> {
        wall.parse().ok()
    }
    fn local_clock(&self, v: &Date) -> Date {
        v.clone()
    }
    fn observation_id(&self, id: &str) -> Option<String> {
        Some(id.into())
    }
    fn attachment_base(&self) -> &str {
        ""
    }
}
impl Source for App {
    async fn get(&self, path: &str, active: bool) -> Option<String> {
        assert_eq!(path.ends_with("/tools"), active);
        if self.sign_out {
            self.tasks.borrow_mut().reset();
        }
        if active {
            Some(json!(*self.list.borrow()).to_string())
        } else {
            self.detail.as_ref().map(Value::to_string)
        }
    }
}
impl Submit for App {
    fn offers(&self, practice: &str, id: &str) -> bool {
        self.offered.get()
            && self
                .services
                .iter()
                .any(|svc| svc["businessId"] == practice && svc["id"] == id)
    }
    async fn post(&self, path: &str, body: Value) -> Result<Value, Error> {
        self.writes.borrow_mut().push((path.into(), body));
        let result = json!({"id":"saved","patientId":"pet","taskId":"item","toolId":TOOL});
        match self.response.take() {
            Response::Saved => Ok(result),
            Response::Body(reply) => Ok(reply),
            Response::Rejected => Err(Error::Rejected("Already answered".into())),
            Response::Interrupted => Err(Error::Unconfirmed),
            Response::Switched => {
                self.tasks.borrow_mut().reset();
                self.seed(TOOL, "me");
                Ok(result)
            }
            Response::Waiting => std::future::pending().await,
            Response::Expired => {
                self.offered.set(false);
                Ok(result)
            }
        }
    }
}

impl App {
    fn new() -> Self {
        let app = Self {
            visits: appointment::Fixture::default(),
            tasks: RefCell::default(),
            clinics: vec![
                json!({"id":"one","name":"Oak","openHours":" Open ","description":" ","address":"Town"}),
                json!({"id":"two","name":"Elm","photo":2,"description":" Here "}),
            ],
            services: vec![service("visit", "one", "Daily")],
            photos: json!({"one":{"photo":"tree"}}),
            detail: Some(daily()),
            list: RefCell::default(),
            offered: Cell::new(true),
            sign_out: false,
            response: Cell::default(),
            writes: RefCell::default(),
        };
        app.seed(TOOL, "me");
        app
    }
    fn seed(&self, tool: &str, creator: &str) {
        let data = json!([{"id":"item","patientId":"pet","category":"OBSERVATION_TOOL","observationToolId":tool,"createdBy":creator,"name":"Entry","dueAt":"2026-03-08T12:15:00Z"}]);
        let mut store = self.tasks.borrow_mut();
        let req = store
            .start(Action::Fetch {
                companion: "pet".into(),
            })
            .unwrap();
        assert!(matches!(
            store.settle(req, Ok(&data), self, &mut |_| {}),
            Outcome::Fetched
        ));
    }
    fn directory(&self) -> Directory<'_> {
        Directory {
            practices: &self.clinics,
            services: &self.services,
            photos: &self.photos,
            user: "me",
        }
    }
    fn open(&self, animal: &str) -> Result<Assessment<'_>, Error> {
        ready(Assessment::load(
            &self.tasks,
            "item",
            "pet",
            animal,
            &self.directory(),
            self,
        ))
    }
    fn answered(&self) -> Assessment<'_> {
        let mut form = self.open("rabbit").unwrap();
        form.advance().unwrap();
        form.answer("present", 0).unwrap();
        form
    }
}

#[test]
fn booking_handoff_preserves_the_provider_submission_and_companion() {
    let app = App::new();
    let mut form = app.open("rabbit").unwrap();
    let page = form.content().unwrap();
    assert_eq!(page.title, "Daily");
    assert!(page.paragraphs[0].starts_with("Answer a quick checklist"));
    assert_eq!(page.providers[0].label(), "Oak, Daily");
    assert_eq!(page.providers[0].fields()["fallbackImage"], "tree");
    assert_eq!(page.providers[0].fields()["description"], "Open");
    assert_eq!(form.selected(), Some(0));
    form.advance().unwrap();
    assert_eq!(ready(form.submit(&app)).err(), Some(Error::Incomplete));
    assert!(app.writes.borrow().is_empty());
    form.answer("present", 1).unwrap();
    let booking = ready(form.submit(&app)).unwrap();
    let context = &booking.params()["otContext"];
    assert_eq!(booking.companion(), "pet");
    assert_eq!(context["toolId"], TOOL);
    assert_eq!(context["submissionId"], "saved");
    assert_eq!(context["responses"], json!({"present":["No"]}));
    assert_eq!(booking.params()["serviceId"], "visit");
    assert_eq!(booking.params()["businessId"], "one");
    assert_eq!(booking.params()["serviceSpecialtyId"], "sp");
    assert_eq!(booking.params()["appointmentType"], "Observational Tool");
    assert_eq!(context["provider"]["appointmentFee"], 0);
    assert_eq!(ready(form.submit(&app)).err(), Some(Error::Unconfirmed));
    assert_eq!(
        *app.writes.borrow(),
        [(
            format!("/v1/observation-tools/mobile/tools/{TOOL}/submissions"),
            json!({"companionId":"pet","taskId":"item","answers":{"present":"No"}})
        )]
    );
}

#[test]
fn required_answers_block_advancing_and_carry_over_on_back() {
    let mut app = App::new();
    let detail = app.detail.as_mut().unwrap();
    detail["description"] = json!("Two questions");
    detail["fields"]
        .as_array_mut()
        .unwrap()
        .push(json!({"key":"extra","options":["A","B"]}));
    let mut form = app.open("rabbit").unwrap();
    assert_eq!(form.content().unwrap().instructions, "Two questions");
    assert_eq!(form.answer("present", 0), Err(Error::Incomplete));
    assert_eq!(form.back(), Err(Error::Incomplete));
    form.advance().unwrap();
    assert!(!form.complete());
    assert_eq!(form.advance(), Err(Error::Incomplete));
    assert_eq!(ready(form.submit(&app)).err(), Some(Error::Incomplete));
    assert_eq!(form.answer("present", 2), Err(Error::Incomplete));
    form.answer("present", 1).unwrap();
    form.advance().unwrap();
    assert_eq!(form.answer("present", 0), Err(Error::Incomplete));
    assert_eq!(
        form.choose_provider("one", "visit"),
        Err(Error::SelectProvider)
    );
    assert_eq!(form.choice(), None);
    assert!(form.complete());
    form.back().unwrap();
    assert_eq!(form.choice(), Some(1));
    form.answer("present", 0).unwrap();
    form.advance().unwrap();
    assert_eq!(form.advance(), Err(Error::Incomplete));
    let booking = ready(form.submit(&app)).unwrap();
    assert_eq!(
        booking.params()["otContext"]["responses"],
        json!({"present":["Yes"]})
    );
    assert_eq!(
        app.writes.borrow()[0].1["answers"],
        json!({"present":"Yes"})
    );
}

#[test]
fn choosing_between_services_survives_sorting_but_never_switches_automatically() {
    let mut app = App::new();
    app.services.push(service("second", "one", "Rabbit check"));
    let mut form = app.open("rabbit").unwrap();
    assert!(!form.prompt());
    assert_eq!(form.advance(), Err(Error::SelectProvider));
    assert!(form.prompt());
    assert_eq!(
        form.choose_provider("two", "second"),
        Err(Error::SelectProvider)
    );
    form.choose_provider("one", "second").unwrap();
    assert_eq!(form.selected(), Some(1));
    form.choose_provider("one", "second").unwrap();
    assert!(form.prompt());
    form.choose_provider("one", "second").unwrap();
    form.advance().unwrap();
    form.answer("present", 0).unwrap();
    let mut rows = app.services.clone();
    rows.reverse();
    form.refresh(&Directory {
        services: &rows,
        ..app.directory()
    })
    .unwrap();
    assert_eq!(form.selected(), Some(0));
    assert_eq!(form.choice(), Some(0));
    form.refresh(&Directory {
        services: &rows[1..],
        ..app.directory()
    })
    .unwrap();
    assert!(form.prompt());
    assert_eq!(form.step(), None);
    assert_eq!(
        form.choose_provider("one", "second"),
        Err(Error::SelectProvider)
    );
    assert_eq!(form.advance(), Err(Error::SelectProvider));
    form.choose_provider("one", "visit").unwrap();
    form.advance().unwrap();
    let booking = ready(form.submit(&app)).unwrap();
    assert_eq!(booking.params()["serviceId"], "visit");
}

#[test]
fn the_creators_offerings_take_priority_and_keep_their_own_labels() {
    let mut app = App::new();
    app.seed(TOOL, "two");
    app.services.push(service("visit", "two", "RABBIT consult"));
    let form = app.open("rabbit").unwrap();
    let providers = &form.content().unwrap().providers;
    assert_eq!(providers.len(), 1);
    assert_eq!(providers[0].label(), "Elm, RABBIT consult");
    assert_eq!(providers[0].fields()["description"], "Here");
    assert_eq!(providers[0].fields()["image"], 2);
    assert!(providers[0].fields().get("subtitle").is_none());
}

#[test]
fn no_service_is_selected_from_ambiguous_or_unrelated_rows() {
    let mut app = App::new();
    let mut wrong = service("two", "one", "Daily");
    wrong["specialty"] = json!("Other");
    app.services.extend([
        app.services[0].clone(),
        wrong,
        service("x", "one", "Weekly"),
        service("", "one", "Daily"),
        service("z", "lost", "Daily"),
        service("q", " ", "Daily"),
        Value::Null,
    ]);
    let mut screen = app.open("rabbit").unwrap();
    assert!(screen.content().unwrap().providers.is_empty());
    assert_eq!(
        screen.content().unwrap().empty_title,
        "No providers found nearby"
    );
    assert_eq!(screen.advance(), Err(Error::SelectProvider));
    assert!(!app.directory().needs_refresh());
    let dir = Directory {
        services: &[],
        ..app.directory()
    };
    assert!(dir.needs_refresh());
    screen.refresh(&dir).unwrap();
    let duplicates = [app.clinics[0].clone(), app.clinics[0].clone()];
    screen
        .refresh(&Directory {
            practices: &duplicates,
            services: &app.services[..1],
            ..app.directory()
        })
        .unwrap();
    assert!(screen.content().unwrap().providers.is_empty());
}

#[test]
fn the_three_bundled_forms_keep_their_own_images_and_credit() {
    for (name, animal, count, first, picture) in [
        (
            "Feline Grimace Scale",
            "rabbit",
            5,
            "fgs-ear-position",
            Some("felineEarForward"),
        ),
        (
            "Canine acute pain scale",
            "cat",
            5,
            "caps-behaviour-rest",
            None,
        ),
        (
            "Equine Grimace Scale",
            "dog",
            6,
            "egs-ear-position",
            Some("equineEarNotPresent"),
        ),
        ("Unknown", "dog", 5, "caps-behaviour-rest", None),
    ] {
        let mut app = App::new();
        app.detail = Some(json!({"id":TOOL,"name":name,"fields":[]}));
        app.services.clear();
        let form = app.open(animal).unwrap();
        let page = form.content().unwrap();
        assert!(!page.footer.is_empty());
        assert_eq!(page.header, name);
        assert_eq!(page.empty_title, "Not just yet!");
        assert_eq!(page.steps.len(), count);
        let step = &page.steps[0];
        assert_eq!(step.id, first);
        assert_eq!(step.choices[0].image, picture);
        assert_eq!(step.image_layout(), picture.is_some());
    }
}

#[test]
fn local_question_order_uses_remote_answer_keys_even_when_they_move() {
    let mut app = App::new();
    app.seed(CAT, "me");
    let keys = ["one", "two", "three", "four", "five"];
    let mut fields: Vec<_> = keys.map(|key| json!({"key":key})).into();
    fields[0] = json!({"key":"heading","label":"Head position","options":["A"]});
    fields[1] = json!({"key":"first","label":"Ear Position","options":["X","Y","Z","Other"],"required":true});
    fields[2] = json!({"key":"mid","label":"Muzzle tension check"});
    fields[4] = json!({"key":"second","label":"Orbital Tightening"});
    app.detail = Some(json!({"id":TOOL,"name":"Feline Grimace Scale","fields":fields}));
    app.list.replace(vec![app.detail.clone().unwrap()]);
    app.services = vec![service("visit", "one", "Cat check")];
    let mut screen = app.open("cat").unwrap();
    let first = &screen.content().unwrap().steps[0];
    assert_eq!(first.title, "Ear Position");
    assert_eq!(first.choices[0].image, Some("felineEarForward"));
    assert_eq!(first.choices[3].image, None);
    screen.advance().unwrap();
    screen.answer("fgs-ear-position", 1).unwrap();
    for _ in 1..5 {
        screen.advance().unwrap();
        if screen.step() == Some(2) {
            assert_eq!(screen.content().unwrap().steps[2].title, "Muzzle Tension");
        }
    }
    screen.answer("fgs-head-position", 0).unwrap();
    let booking = ready(screen.submit(&app)).unwrap();
    assert_eq!(
        booking.params()["otContext"]["responses"],
        json!({"fgs-ear-position":["Y"],"fgs-head-position":["A"]})
    );
    assert_eq!(
        app.writes.borrow()[0].1["answers"],
        json!({"first":"Y","heading":"A"})
    );
}

#[test]
fn unavailable_local_forms_and_conflicting_links_do_not_send_answers() {
    let mut app = App::new();
    app.detail = None;
    assert_eq!(app.open("rabbit").err(), Some(Error::NoSteps(TOOL.into())));
    app.seed(CAT, "me");
    app.services = vec![service("visit", "one", "Cat check")];
    let mut form = app.open("cat").unwrap();
    assert_eq!(form.content().unwrap().header, "Feline Grimace Scale");
    for _ in 0..5 {
        form.advance().unwrap();
    }
    app.list.replace(vec![
        json!({"id":TOOL,"name":"Feline Grimace Scale","fields":[]}),
    ]);
    assert_eq!(ready(form.submit(&app)).err(), Some(Error::Unavailable));
    assert!(app.writes.borrow().is_empty());
}

#[test]
fn disabled_or_invalid_fields_never_start_a_form() {
    for definition in [
        json!({"id":TOOL,"name":"Daily","fields":[]}),
        json!({"id":TOOL,"name":"Daily","fields":[{}]}),
        json!({"id":TOOL,"name":"Daily","fields":[{"key":"valid","options":[1]}]}),
        json!({"id":TOOL,"name":"Daily","fields":[{"key":"valid","type":"BOOLEAN"}],"isActive":false}),
    ] {
        let mut app = App::new();
        app.detail = Some(definition);
        assert!(matches!(app.open("rabbit"),Err(Error::NoSteps(name)) if name=="Daily"));
        assert!(app.writes.borrow().is_empty());
    }
}

#[test]
fn repeated_keys_or_blank_required_values_cannot_overwrite_an_answer() {
    let mut blank = App::new();
    blank.detail = Some(
        json!({"id":TOOL,"name":"Daily","fields":[{"key":"value","options":[""],"required":true}]}),
    );
    let mut form = blank.open("rabbit").unwrap();
    form.advance().unwrap();
    form.answer("value", 0).unwrap();
    assert_eq!(ready(form.submit(&blank)).err(), Some(Error::Incomplete));
    assert!(blank.writes.borrow().is_empty());

    for value in ["", "answer"] {
        let mut app = App::new();
        app.detail = Some(
            json!({"id":TOOL,"name":"Daily","fields":[{"key":"value","options":[value],"required":true},{"key":"value","type":"BOOLEAN"}]}),
        );
        let mut form = app.open("rabbit").unwrap();
        form.advance().unwrap();
        form.answer("value", 0).unwrap();
        form.advance().unwrap();
        form.answer("value", 1).unwrap();
        assert_eq!(ready(form.submit(&app)).err(), Some(Error::Incomplete));
        assert!(app.writes.borrow().is_empty());
    }
}

#[test]
fn only_a_confirmed_rejection_allows_a_second_submission() {
    let app = App::new();
    let mut form = app.answered();
    app.response.set(Response::Rejected);
    assert_eq!(
        ready(form.submit(&app)).err(),
        Some(Error::Rejected("Already answered".into()))
    );
    form.answer("present", 1).unwrap();
    app.response.set(Response::Body(
        json!({"_id":"written","companionId":"pet","taskId":"item","toolId":TOOL}),
    ));
    let booking = ready(form.submit(&app)).unwrap();
    assert_eq!(booking.params()["otContext"]["submissionId"], "written");
    assert_eq!(app.writes.borrow().len(), 2);
    assert_eq!(app.writes.borrow()[1].1["answers"]["present"], "No");
}

#[test]
fn incomplete_or_misdirected_receipts_never_open_booking() {
    let app = App::new();
    for (field, other) in [
        ("id", ""),
        ("id", "../path"),
        ("taskId", "other"),
        ("toolId", "other"),
        ("patientId", "other"),
        ("companionId", "other"),
        ("_id", "different"),
    ] {
        let mut result = json!({"id":"saved","patientId":"pet","taskId":"item","toolId":TOOL});
        result[field] = json!(other);
        app.response.set(Response::Body(result));
        let mut form = app.answered();
        assert_eq!(
            ready(form.submit(&app)).err(),
            Some(Error::Unconfirmed),
            "{field}"
        );
        assert_eq!(form.back(), Err(Error::Unconfirmed));
    }
    app.response.set(Response::Body(
        json!({"taskId":"item","toolId":TOOL,"id":"saved"}),
    ));
    assert_eq!(
        ready(app.answered().submit(&app)).err(),
        Some(Error::Unconfirmed)
    );
    assert_eq!(app.writes.borrow().len(), 8);
}

#[test]
fn interrupted_writes_and_dropped_futures_stay_unconfirmed() {
    let app = App::new();
    let mut form = app.answered();
    app.response.set(Response::Interrupted);
    assert_eq!(ready(form.submit(&app)).err(), Some(Error::Unconfirmed));
    assert_eq!(ready(form.submit(&app)).err(), Some(Error::Unconfirmed));
    let mut next = app.answered();
    app.response.set(Response::Waiting);
    {
        let mut pending = std::pin::pin!(next.submit(&app));
        assert!(
            pending
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
    }
    assert_eq!(ready(next.submit(&app)).err(), Some(Error::Unconfirmed));
    assert_eq!(app.writes.borrow().len(), 2);
}

#[test]
fn withdrawn_service_stops_before_writing_or_opening_booking() {
    let app = App::new();
    let mut form = app.answered();
    app.offered.set(false);
    assert_eq!(ready(form.submit(&app)).err(), Some(Error::SelectProvider));
    assert!(app.writes.borrow().is_empty());
    app.offered.set(true);
    app.response.set(Response::Expired);
    assert_eq!(ready(form.submit(&app)).err(), Some(Error::Unconfirmed));
    assert_eq!(app.writes.borrow().len(), 1);
}

#[test]
fn a_new_definition_invalidates_old_answer_choices() {
    let app = App::new();
    let mut form = app.answered();
    app.list.replace(vec![daily()]);
    ready(preview::load_active(&app.tasks, &app));
    assert_eq!(form.choice(), Some(0));
    let mut new = daily();
    new["fields"][0]["label"] = json!("Yesterday?");
    app.list.replace(vec![new]);
    ready(preview::load_active(&app.tasks, &app));
    assert!(form.content().is_none());
    assert_eq!(form.choice(), None);
    assert_eq!(ready(form.submit(&app)).err(), Some(Error::Unavailable));
    assert!(app.writes.borrow().is_empty());
}

#[test]
fn account_changes_discard_late_reads_and_writes_even_for_identical_ids() {
    let mut app = App::new();
    app.sign_out = true;
    assert_eq!(app.open("rabbit").err(), Some(Error::Unavailable));
    app.sign_out = false;
    app.seed(TOOL, "me");
    let mut form = app.answered();
    app.response.set(Response::Switched);
    assert_eq!(ready(form.submit(&app)).err(), Some(Error::Unavailable));
    assert!(form.content().is_none());
    assert_eq!(form.selected(), None);
    assert_eq!(form.advance(), Err(Error::Unavailable));
    assert_eq!(form.answer("present", 0), Err(Error::Unavailable));
    assert_eq!(form.refresh(&app.directory()), Err(Error::Unavailable));
    assert_eq!(
        form.choose_provider("one", "visit"),
        Err(Error::Unavailable)
    );
    assert_eq!(app.writes.borrow().len(), 1);
}

#[test]
fn the_current_task_pet_and_creator_are_required() {
    let app = App::new();
    let mut form = app.answered();
    app.seed(TOOL, "other");
    assert_eq!(form.back(), Err(Error::Unavailable));
    for (key, pet) in [("missing", "pet"), ("item", "elsewhere")] {
        assert_eq!(
            ready(Assessment::load(
                &app.tasks,
                key,
                pet,
                "cat",
                &app.directory(),
                &app
            ))
            .err(),
            Some(Error::Missing)
        );
    }
    app.seed("", "me");
    assert_eq!(app.open("rabbit").err(), Some(Error::Missing));
    assert!(app.writes.borrow().is_empty());
}

#[test]
fn leaving_uses_the_return_stack_or_the_task_list() {
    assert!(matches!(discard(true, true), Exit::Home));
    assert!(matches!(discard(false, true), Exit::Back));
    assert!(matches!(discard(false, false), Exit::Tasks));
}

#[test]
fn an_exact_match_and_a_positional_match_cannot_share_a_submission_key() {
    let mut app = App::new();
    let fields = json!([{"key":"heading","label":"Head position","options":["A"]},
        {"key":"first","label":"Ear Position","options":["X","Y"],"required":true},
        {"key":"mid","label":"Muzzle tension check"},{"key":"four"},{"key":"five"}]);
    app.detail = Some(json!({"id":TOOL,"name":"Feline Grimace Scale","fields":fields}));
    app.services = vec![service("visit", "one", "Cat check")];
    let mut form = app.open("cat").unwrap();
    form.advance().unwrap();
    form.answer("fgs-ear-position", 1).unwrap();
    form.advance().unwrap();
    assert_eq!(form.advance(), Err(Error::Incomplete));
    form.answer("fgs-orbital-tightening", 0).unwrap();
    for _ in 2..5 {
        form.advance().unwrap();
    }
    form.answer("fgs-head-position", 0).unwrap();
    assert_eq!(ready(form.submit(&app)).err(), Some(Error::Incomplete));
    assert!(app.writes.borrow().is_empty());
}

#[test]
fn incomplete_directory_rows_cannot_replace_the_only_bookable_service() {
    let mut app = App::new();
    app.clinics.push(json!({"id":"three"}));
    app.services.extend([
        json!({"businessId":"one","id":"a","name":"Daily"}),
        json!({"businessId":"one","id":"b","specialty":"Observations"}),
        json!({"businessId":"one","name":"Daily","specialty":"Observations"}),
        service("c", "three", "Daily"),
        service("d", " one ", "Daily"),
    ]);
    let mut form = app.open("rabbit").unwrap();
    assert_eq!(form.content().unwrap().providers.len(), 1);
    assert_eq!(form.choose_provider("one", "a"), Err(Error::SelectProvider));
    assert_eq!(form.selected(), Some(0));
    form.advance().unwrap();
    form.answer("present", 1).unwrap();
    assert_eq!(
        ready(form.submit(&app)).unwrap().params()["serviceId"],
        "visit"
    );
}

#[test]
fn a_newly_resolved_alias_cannot_silently_change_the_answer_destination() {
    let mut app = App::new();
    app.seed("other-form", "me");
    app.detail = None;
    app.services = vec![service("visit", "one", "Cat check")];
    let mut form = app.open("cat").unwrap();
    for _ in 0..5 {
        form.advance().unwrap();
    }
    app.list
        .replace(vec![json!({"id":TOOL,"name":"Other form","fields":[]})]);
    assert_eq!(ready(form.submit(&app)).err(), Some(Error::Unavailable));
    assert!(app.writes.borrow().is_empty());
}

#[path = "task_assessment/appointment.rs"]
mod appointment;
