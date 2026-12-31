use serde_json::json;
use std::cell::{Cell, RefCell};
use std::task::{Context, Poll, Waker};
use yc_mobile::task_record::{
    Host,
    collection::{
        Action, Collection, Outcome,
        preview::{self, Preview, Source, State},
    },
};
use yc_shared::companion::Date;

const TOOL: &str = "abcdef001122334455667788";
const TASK: &str = "/v1/observation-tools/mobile/tasks/item/preview";
const LIST: &str = "/v1/observation-tools/mobile/tools";

#[derive(Default)]
struct Phone {
    tasks: RefCell<Collection>,
    calls: RefCell<Vec<String>>,
    body: Option<String>,
    list: Option<String>,
    detail: Option<String>,
    reset: usize,
    pause: usize,
    shift: i64,
    tick: Cell<usize>,
}
impl Phone {
    fn with(body: &str) -> Self {
        let phone = Self {
            body: Some(body.into()),
            ..Self::default()
        };
        phone.seed();
        phone
    }
    fn seed(&self) {
        let data = json!([{"id":"item","patientId":"pet","category":"OBSERVATION_TOOL","observationToolId":TOOL,"name":"Entry","dueAt":"2026-03-08T12:15:00Z"}]);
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
    fn screen(&self, tool: Option<&str>) -> Preview<'_> {
        Preview::open(&self.tasks, "item", "pet", tool).unwrap()
    }
    fn loaded(&self, tool: Option<&str>) -> Preview<'_> {
        let mut screen = self.screen(tool);
        assert!(matches!(screen.state(), Some(State::Loading)));
        ready(screen.load(self));
        screen
    }
}
impl Host for Phone {
    fn now(&self) -> Date {
        "2026-03-08T12:15:00Z".parse().unwrap()
    }
    fn local_instant(&self, wall: &str) -> Option<Date> {
        wall.parse().ok()
    }
    fn local_clock(&self, v: &Date) -> Date {
        Date::from_unix_ms(v.unix_ms() + self.shift).unwrap()
    }
    fn observation_id(&self, id: &str) -> Option<String> {
        Some(id.into())
    }
    fn attachment_base(&self) -> &str {
        ""
    }
}
impl Source for Phone {
    async fn get(&self, path: &str, active: bool) -> Option<String> {
        assert_eq!(path == LIST, active);
        self.calls.borrow_mut().push(path.into());
        let index = self.tick.get() + 1;
        self.tick.set(index);
        if index == self.reset {
            self.tasks.borrow_mut().reset();
            self.seed()
        }
        if index == self.pause {
            std::future::pending::<()>().await;
        }
        match path {
            TASK => self.body.clone(),
            LIST => self.list.clone(),
            _ => self.detail.clone(),
        }
    }
}

fn ready<F: Future>(f: F) -> F::Output {
    let mut cx = Context::from_waker(Waker::noop());
    match std::pin::pin!(f).as_mut().poll(&mut cx) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("expected completion"),
    }
}

fn render(screen: &Preview<'_>) -> Vec<String> {
    let record = match screen.state().unwrap() {
        State::Loading => return vec![preview::LOADING.into()],
        State::Failed => return vec![preview::FAILURE.into()],
        State::Ready(row) => row,
    };
    let mut out = vec![record.title.clone(), record.subtitle.clone()];
    out.extend(record.summary.clone());
    if let Some(info) = record.overview {
        out.extend([
            info.title.into(),
            info.paragraph.into(),
            info.instructions.into(),
        ]);
    }
    out.push(preview::SECTION.into());
    if record.rows.is_empty() {
        out.push(preview::EMPTY.into())
    }
    for (i, row) in record.rows.iter().enumerate() {
        out.extend([(i + 1).to_string(), row.label.clone(), row.value.clone()]);
    }
    if let Some(info) = record.overview {
        out.push(info.attribution.into())
    }
    out
}

#[test]
fn task_preview_keeps_the_order_and_text_of_every_answer() {
    let mut phone = Phone::with(
        r#"{
        "taskId":"item","companionId":"pet","toolId":"abcdef001122334455667788",
        "summary":"Observation","name":"Earlier","submittedAt":"2026-03-29T22:35:10Z","createdAt":"2024-01-01",
        "answers":{"other":true},
        "answersPreview":{"z":"yes","c":0,"a":false,"word":null,"free_entry":" abc ",
        "arr":[1,true,null,"A",{},["a","b"]],"obj":{"z":"fox","a":1,"items":[true,null,{"x":2}]},"3":"third","1":"first"}
    }"#,
    );
    phone.shift = 7200000;
    phone.detail=Some(json!({"_id":TOOL,"name":"Survey","fields":[{"key":"z","label":"Z"},{"key":"c","label":"C"},{"key":"word"},{"key":"a","label":"A"}]}).to_string());
    let mut screen = phone.screen(None);
    assert_eq!(preview::HEADER, "Observational tool");
    assert_eq!(render(&screen), ["Loading submission..."]);
    ready(screen.load(&phone));
    assert_eq!(
        render(&screen),
        [
            "Survey",
            "Submitted on 30-MAR-2026",
            "Observation",
            "Responses",
            "1",
            "1",
            "first",
            "2",
            "3",
            "third",
            "3",
            "Z",
            "yes",
            "4",
            "C",
            "0",
            "5",
            "A",
            "false",
            "6",
            "word",
            "",
            "7",
            "free entry",
            " abc ",
            "8",
            "arr",
            "1, true, , A, [object Object], a,b",
            "9",
            "obj",
            r#"{"z":"fox","a":1,"items":[true,null,{"x":2}]}"#
        ]
    );
    let Some(State::Ready(r)) = screen.state() else {
        panic!("submission")
    };
    assert_eq!(r.rows[6].key, "free_entry");
    ready(screen.load(&phone));
    assert_eq!(*phone.calls.borrow(), [TASK, &format!("{LIST}/{TOOL}")]);
    assert_eq!(render(&phone.loaded(None)), render(&screen));
    assert_eq!(phone.tick.get(), 3);
}

#[test]
fn numerical_answers_follow_display_thresholds_and_integer_key_order() {
    let phone = Phone::with(
        r#"{"answers":{"a":1e-8,"b":1e-6,"c":1e20,"d":1e21,"e":-0,"01":null,"4294967295":[],"0":true}}"#,
    );
    assert_eq!(
        render(&phone.loaded(None)),
        [
            "",
            "Assessment record",
            "Responses",
            "1",
            "0",
            "true",
            "2",
            "a",
            "1e-8",
            "3",
            "b",
            "0.000001",
            "4",
            "c",
            "100000000000000000000",
            "5",
            "d",
            "1e+21",
            "6",
            "e",
            "0",
            "7",
            "01",
            "",
            "8",
            "4294967295",
            ""
        ]
    );
    let phone = Phone::with(r#"{"name":"Note","createdAt":"2024-02-29","answers":["one","two"]}"#);
    assert_eq!(
        render(&phone.loaded(None)),
        [
            "Note",
            "Submitted on 29-FEB-2024",
            "Responses",
            "1",
            "0",
            "one",
            "2",
            "1",
            "two"
        ]
    );
}

#[test]
fn cached_definitions_are_per_account_and_follow_field_updates() {
    let mut phone = Phone::with(r#"{"toolId":"Feline-Grimace Scale","answers":{"a":3}}"#);
    let initial = json!({"id":TOOL,"name":"Feline Grimace Scale"});
    let updated = json!({"toolId":TOOL,"name":"Feline Grimace Scale","fields":[{},{"key":"a","label":"Ear"}]});
    phone.list = Some(json!([initial, updated]).to_string());
    ready(preview::load_active(&phone.tasks, &phone));
    assert_eq!(*phone.calls.borrow(), [LIST]);
    phone.calls.borrow_mut().clear();
    phone.list = None;
    let first = phone.loaded(None);
    let rendered = render(&first);
    assert_eq!(rendered[0], "Feline Grimace Scale");
    assert_eq!(rendered[2], "What is Feline Grimace Scale?");
    assert_eq!(rendered[3], "Improving feline health and welfare");
    assert!(rendered[4].contains("30 seconds"));
    assert_eq!(
        &rendered[5..],
        [
            "Responses",
            "1",
            "Ear",
            "3",
            "Feline Grimace Scale © Université de Montréal"
        ]
    );
    assert_eq!(*phone.calls.borrow(), [TASK]);
    phone.tasks.borrow_mut().reset();
    assert!(first.state().is_none());
    phone.seed();
    assert!(first.state().is_none());
    let next = phone.loaded(None);
    assert_eq!(render(&next)[0], "Feline-Grimace Scale");
    assert_eq!(*phone.calls.borrow(), [TASK, TASK, LIST]);
}

#[test]
fn fetches_active_tools_before_resolving_a_name_and_keeps_the_attribution() {
    let mut phone =
        Phone::with(r#"{"toolId":"canine-acute-pain-scale","answers":{},"summary":""}"#);
    phone.list = Some(
        json!([{"id":"other","name":"Other"},{"key":"dog","name":"Canine Acute Pain Scale"}])
            .to_string(),
    );
    phone.detail = Some(json!({"id":"dog","name":"Updated name","fields":[]}).to_string());
    let card = render(&phone.loaded(None));
    assert_eq!(*phone.calls.borrow(), [TASK, LIST, &format!("{LIST}/dog")]);
    assert_eq!(card[0], "Updated name");
    assert_eq!(card[2], "What is Canine acute pain scale?");
    assert!(!card[3].is_empty());
    assert_eq!(&card[5..7], ["Responses", "No responses available."]);
    assert!(!card[7].is_empty());
}

#[test]
fn answers_are_available_when_the_definition_is_unavailable() {
    for detail in [
        None,
        Some("not json"),
        Some(r#"{"id":"another","name":"Do not display"}"#),
    ] {
        let mut phone = Phone::with(
            r#"{"toolId":"equine-grimace-scale","submittedAt":"invalid","answers":{"first_answer":42}}"#,
        );
        phone.detail = detail.map(String::from);
        let card = render(&phone.loaded(None));
        assert_eq!(&card[..2], ["Equine Grimace Scale", "Assessment record"]);
        assert_eq!(&card[5..9], ["Responses", "1", "first answer", "42"]);
        assert_eq!(
            *phone.calls.borrow(),
            [TASK, LIST, &format!("{LIST}/equine-grimace-scale")]
        );
    }
    let phone = Phone::with(r#"{"answersPreview":{},"answers":{"extra":true}}"#);
    let card = render(&phone.loaded(Some("feline-grimace-scale")));
    assert_eq!(
        card,
        [
            "Feline grimace scale",
            "Assessment record",
            "Responses",
            "No responses available."
        ]
    );
    let phone = Phone::with("null");
    assert_eq!(
        render(&phone.loaded(None)),
        [
            "",
            "Assessment record",
            "Responses",
            "No responses available."
        ]
    );
}

#[test]
fn a_mismatched_response_cannot_show_another_record() {
    let phone = Phone::with("{}");
    for (task, pet) in [
        ("../", "pet"),
        ("other", "pet"),
        ("item", ""),
        ("item", "other"),
    ] {
        assert!(Preview::open(&phone.tasks, task, pet, None).is_none());
    }
    assert!(phone.calls.borrow().is_empty());
    for body in [
        None,
        Some("incomplete"),
        Some(r#"{"taskId":"other","answers":{"a":1}}"#),
        Some(r#"{"companionId":"other","answers":{"a":1}}"#),
    ] {
        let mut phone = Phone::with("{}");
        phone.body = body.map(String::from);
        let mut screen = phone.loaded(Some(TOOL));
        assert_eq!(
            render(&screen),
            ["Unable to load submission. Please try again."]
        );
        ready(screen.load(&phone));
        assert_eq!(*phone.calls.borrow(), [TASK]);
    }
}

#[test]
fn changing_accounts_stops_each_stage_and_never_populates_the_next_cache() {
    for index in 1..=3 {
        let mut phone = Phone::with(r#"{"toolId":"form","name":"Draft"}"#);
        phone.list = Some(r#"[{"name":"Form","id":"resolved"}]"#.into());
        phone.detail = Some(r#"{"id":"resolved","name":"Fetched"}"#.into());
        phone.reset = index;
        assert!(phone.loaded(None).state().is_none());
        assert_eq!(phone.tick.get(), index);
        let fresh = render(&phone.loaded(None));
        assert_eq!(fresh[0], "Fetched");
        assert_eq!(
            &phone.calls.borrow()[index..],
            [TASK, LIST, &format!("{LIST}/resolved")]
        );
    }
}

#[test]
fn leaving_a_screen_drops_the_outstanding_read() {
    for index in 1..=3 {
        let mut phone = Phone::with(r#"{"toolId":"form","name":"Draft"}"#);
        phone.pause = index;
        let mut screen = phone.screen(None);
        let mut cx = Context::from_waker(Waker::noop());
        assert!(
            std::pin::pin!(screen.load(&phone))
                .as_mut()
                .poll(&mut cx)
                .is_pending()
        );
        assert_eq!(render(&screen), ["Loading submission..."]);
        drop(screen);
        assert_eq!(phone.tick.get(), index);
    }
}

#[test]
fn incomplete_data_cannot_be_mistaken_for_an_empty_assessment() {
    for raw in [
        r#"{"answers":true}"#,
        r#"{"answersPreview":7,"answers":{"a":1}}"#,
        r#"{"answersPreview":"broken"}"#,
    ] {
        let phone = Phone::with(raw);
        let screen = phone.loaded(None);
        assert!(matches!(screen.state(), Some(State::Failed)));
        assert_eq!(*phone.calls.borrow(), [TASK]);
    }
    let mut phone = Phone::with(r#"{"toolId":"abcd","answers":{"note":0}}"#);
    phone.list = Some(json!([{"_id":TOOL,"name":"Known"}]).to_string());
    ready(preview::load_active(&phone.tasks, &phone));
    let screen = phone.loaded(Some(TOOL));
    assert_eq!(
        render(&screen),
        ["Known", "Assessment record", "Responses", "1", "note", "0"]
    );
}
