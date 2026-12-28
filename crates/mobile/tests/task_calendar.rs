use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::task::{Context, Poll, Waker};
use yc_mobile::task_record::{
    Host,
    calendar::{self, Access, Device, Event, Failed, Notice, Platform, Removal},
};
use yc_shared::companion::Date;

struct Calendar {
    active: Cell<bool>,
    simulate: &'static str,
    trail: RefCell<Vec<String>>,
    writes: RefCell<Vec<(String, Value)>>,
}

impl Calendar {
    fn new(simulate: &'static str) -> Self {
        Self {
            active: Cell::new(true),
            simulate,
            trail: RefCell::default(),
            writes: RefCell::default(),
        }
    }
    fn mark(&self, label: &str) {
        self.trail.borrow_mut().push(label.into());
        if self.simulate.strip_prefix("leave ") == Some(label) {
            self.active.set(false)
        }
    }
    fn log(&self) -> String {
        self.trail.borrow().join(" ")
    }
    fn add(&self, data: Value) -> Option<String> {
        let event = Event {
            task: data.as_object().unwrap(),
            companion: Some("Pet"),
            assigned_to: Some("Carer"),
            provider: data["calendarProvider"].as_str(),
        };
        run(event.create(self))
    }
    fn visit(&self, fallback: Option<&str>, platform: Platform) {
        run(calendar::open(self, "event", fallback, platform));
    }
}
fn run<F: Future>(action: F) -> F::Output {
    let mut pinned = std::pin::pin!(action);
    let mut context = Context::from_waker(Waker::noop());
    for _ in 0..4 {
        if let Poll::Ready(value) = pinned.as_mut().poll(&mut context) {
            return value;
        }
    }
    panic!("calendar action did not finish")
}
impl Host for Calendar {
    fn now(&self) -> Date {
        "2026-03-08T02:00:00.001Z".parse().unwrap()
    }
    fn local_clock(&self, instant: &Date) -> Date {
        Date::from_unix_ms(instant.unix_ms() - 18_000_000).unwrap()
    }
    fn local_instant(&self, wall: &str) -> Option<Date> {
        if wall.starts_with("2026-03-08T02:30") {
            return "2026-03-08T07:30:00Z".parse().ok();
        }
        format!("{wall}-05:00").parse().ok()
    }
    fn observation_id(&self, _: &str) -> Option<String> {
        unreachable!()
    }
    fn attachment_base(&self) -> &str {
        unreachable!()
    }
}
impl Device for Calendar {
    fn active(&self) -> bool {
        self.active.get()
    }
    async fn check(&self) -> Access {
        self.mark("check");
        match self.simulate {
            "blocked" => Access::Unavailable,
            "write only" => Access::AddOnly,
            "grant write only" => Access::Request,
            "permission" | "denied" | "leave check" | "leave request" => Access::Request,
            "partial denied" if !self.writes.borrow().is_empty() => Access::Request,
            _ => Access::Authorized,
        }
    }
    async fn request(&self) -> Access {
        self.mark("request");
        match self.simulate {
            "permission" => Access::Authorized,
            "grant write only" => Access::AddOnly,
            _ => Access::Unavailable,
        }
    }
    fn notice(&self, n: Notice) {
        self.mark(&format!("{n:?}"))
    }
    async fn save(&self, title: String, options: Value) -> Result<Option<String>, Failed> {
        self.writes.borrow_mut().push((title, options));
        let n = self.writes.borrow().len();
        self.mark(&format!("save{n}"));
        if self.simulate == "slow" && n == 1 {
            let mut waiting = true;
            std::future::poll_fn(|cx| {
                if std::mem::take(&mut waiting) {
                    cx.waker().wake_by_ref();
                    Poll::Pending
                } else {
                    Poll::Ready(())
                }
            })
            .await;
            self.mark("complete1");
        }
        match (self.simulate, n) {
            ("error", _) | ("partial" | "partial denied", 2) => Err(Failed),
            ("missing", 1) => Ok(None),
            ("missing", 2) => Ok(Some(String::new())),
            _ => Ok(Some(format!("event-{n}"))),
        }
    }
    async fn remove(&self, id: &str) -> Result<Removal, Failed> {
        self.mark(&format!("remove-{id}"));
        if self.simulate == "remove error" && id == "two" {
            return Err(Failed);
        }
        if self.simulate == "absent" && id == "two" {
            return Ok(Removal::AlreadyAbsent);
        }
        Removal::try_from(self.simulate != "unchanged" || id != "two")
    }
    async fn find_start(&self, id: &str) -> Result<Option<String>, Failed> {
        assert_eq!(id, "event");
        self.mark("find");
        match self.simulate {
            "not found" => Ok(None),
            "lookup error" => Err(Failed),
            _ => Ok(Some("1969-12-31T23:59:59.999Z".into())),
        }
    }
    async fn supports(&self, url: &str) -> bool {
        self.mark(&format!("support-{url}"));
        self.simulate != "unsupported"
    }
    async fn open(&self, url: &str) -> bool {
        self.mark(&format!("open-{url}"));
        self.simulate != "open error"
    }
}

fn group() -> Value {
    json!({"title":"Schedule","date":"2026-03-08","calendarProvider":"selected","description":"Entry","additionalNote":"Context","reminderOffsetMinutes":30,
  "frequency":"EVERY-DAY","details":{"medicineName":"Example","medicineType":"Sample","endDate":"2026-03-31",
  "dosages":[{"label":"A","time":"02:30:35"},{"label":"B","time":"2026-10-25T18:02:33Z"},{"label":"C","time":"23:50"}]}})
}

#[test]
fn granted_access_saves_the_local_default_and_an_elapsed_half_hour() {
    let phone = Calendar::new("permission");
    let saved=phone.add(json!({"date":"2026-03-08","calendarProvider":"device","reminderOptions":"earlier","frequency":"WEEKLY","details":{"toolType":"Weight"}}));
    assert_eq!(saved.as_deref(), Some("event-1"));
    assert_eq!(phone.log(), "check request save1");
    assert_eq!(
        phone.writes.borrow()[0],
        (
            "Yosemite Crew Task".into(),
            json!({
             "startDate":"2026-03-08T14:00:00.000Z","endDate":"2026-03-08T14:30:00.000Z",
             "allDay":false,"recurrence":"weekly","alarms":[{"date":-15}],"calendarId":"device",
             "notes":"📋 Observational Tool: Weight\n\n\n👤 Companion: Pet\n👥 Assigned to: Carer\n\n\nCreated with Yosemite Crew"
            })
        )
    );
}

#[test]
fn a_due_instant_precedes_wall_time_and_legacy_providers_use_the_default_calendar() {
    for provider in [None, Some(""), Some("icloud"), Some("google")] {
        let phone = Calendar::new("");
        assert!(phone.add(json!({"title":"Evening","date":"2026-11-01","time":"19:30","dueAt":"2026-11-01T01:45:00-04:00","calendarProvider":provider,"frequency":"monthly","reminderOffsetMinutes":-120})).is_some());
        let writes = phone.writes.borrow();
        let event = &writes[0].1;
        assert_eq!(writes[0].0, "Evening");
        assert_eq!(event["startDate"], "2026-11-01T05:45:00.000Z");
        assert_eq!(event["recurrence"], "monthly");
        assert!(event.get("calendarId").is_none() && event.get("recurrenceRule").is_none());
        assert_eq!(event["alarms"], json!([{"date":-120}]));
    }
}

#[test]
fn a_missing_date_uses_now_without_an_implied_alarm_or_annual_repeat() {
    let phone = Calendar::new("");
    phone
        .add(json!({"time":"12:00","frequency":"yearly","details":{"medicineName":"Demo"}}))
        .unwrap();
    let writes = phone.writes.borrow();
    let event = &writes[0].1;
    assert_eq!(event["startDate"], "2026-03-08T02:00:00.001Z");
    assert_eq!(event["endDate"], "2026-03-08T02:30:00.001Z");
    assert!(event.get("alarms").is_none() && event.get("recurrence").is_none());
    assert!(!event["notes"].as_str().unwrap().contains("Dosage:"));
}

#[test]
fn grouped_events_keep_their_order_across_slow_writes_and_offset_changes() {
    let phone = Calendar::new("slow");
    assert_eq!(
        phone.add(group()).as_deref(),
        Some("event-1,event-2,event-3")
    );
    assert_eq!(phone.log(), "check save1 save2 save3 complete1");
    let writes = phone.writes.borrow();
    assert_eq!(writes[0].0, "Schedule - A");
    let first = &writes[0].1;
    assert_eq!(first["startDate"], "2026-03-08T07:30:00.000Z");
    assert_eq!(first["endDate"], "2026-03-08T08:00:00.000Z");
    assert_eq!(
        first["recurrenceRule"],
        json!({"frequency":"daily","interval":1,"endDate":"2026-03-31"})
    );
    assert_eq!(
        first["notes"],
        "📝 Entry\n\n💡 Note: Context\n\n💊 MEDICATION\n   Medicine: Example\n   Type: Sample\n   Dosage: A\n\n\n👤 Companion: Pet\n👥 Assigned to: Carer\n\n\nCreated with Yosemite Crew"
    );
    assert_eq!(first["alarms"], json!([{"date":-30}]));
    assert_eq!(first["calendarId"], "selected");
    assert_eq!(writes[1].1["startDate"], "2026-03-08T18:02:00.000Z");
    assert_eq!(writes[2].1["endDate"], "2026-03-09T05:20:00.000Z");
}

#[test]
fn invalid_times_and_non_calendar_dates_do_not_become_midnight_entries() {
    for date in [
        "2026-03-08",
        "2026-03-08T00:00:00Z",
        "2026-3-8",
        "2026/03/08",
    ] {
        let phone = Calendar::new("");
        let mut task = group();
        task["date"] = json!(date);
        if date == "2026-03-08" {
            task["details"]["dosages"] = json!([{},{"time":"no time"},{"time":"bad:00"},{"time":"Tbad:00"},{"time":"12:no"}]);
        }
        assert_eq!(phone.add(task), None);
        assert_eq!(phone.log(), "check");
    }
}

#[test]
fn incomplete_device_identifiers_leave_only_the_usable_links() {
    let phone = Calendar::new("missing");
    assert_eq!(phone.add(group()).as_deref(), Some("event-3"));
    assert_eq!(phone.log(), "check save1 save2 save3");
}

#[test]
fn missing_group_day_uses_the_current_local_day_and_accepts_zero_offset() {
    let phone = Calendar::new("");
    let mut task = group();
    task["date"] = Value::Null;
    task["details"]["dosages"] = json!([{"time":" :05"}]);
    task["reminderOffsetMinutes"] = json!(0);
    assert_eq!(phone.add(task).as_deref(), Some("event-1"));
    let writes = phone.writes.borrow();
    assert_eq!(writes[0].1["startDate"], "2026-03-07T05:05:00.000Z");
    assert_eq!(writes[0].1["alarms"], json!([{"date":0}]));
}

#[test]
fn any_rejected_write_rolls_back_only_the_events_that_were_saved() {
    for (simulate, log) in [
        (
            "partial",
            "check save1 save2 save3 check remove-event-1 remove-event-3 SaveGroup",
        ),
        (
            "partial denied",
            "check save1 save2 save3 check request Settings SaveGroup",
        ),
        ("error", "check save1 save2 save3 SaveGroup"),
    ] {
        let phone = Calendar::new(simulate);
        assert_eq!(phone.add(group()), None);
        assert_eq!(phone.log(), log);
    }
}

#[test]
fn a_calendar_failure_distinguishes_one_event_from_a_group() {
    let device = Calendar::new("error");
    assert_eq!(
        device.add(json!({"date":"2026-03-08","time":"02:30"})),
        None
    );
    assert_eq!(device.log(), "check save1 Save");
    for task in [
        json!({"dueAt":"bad"}),
        json!({"date":"invalid"}),
        json!({"dueAt":"+275760-09-13T00:00:00.000Z"}),
    ] {
        let phone = Calendar::new("");
        assert_eq!(phone.add(task), None);
        assert_eq!(phone.log(), "check Save");
    }
}

#[test]
fn an_unrepresentable_group_time_does_not_wrap_or_keep_partial_results() {
    let mut task = group();
    task["details"]["dosages"] =
        json!([{"label":"A","time":"9223372036854775807:00"},{"label":"B","time":"09:00"}]);
    let phone = Calendar::new("");
    assert_eq!(phone.add(task.clone()), None);
    assert_eq!(phone.log(), "check save1 check remove-event-1 SaveGroup");
    let bad = Calendar::new("");
    task["date"] = json!("2026-13-40");
    assert_eq!(bad.add(task), None);
    assert_eq!(bad.log(), "check SaveGroup");
}

#[test]
fn no_permission_shows_settings_without_trying_to_save_or_delete() {
    for (state, expected) in [
        ("blocked", "check Settings"),
        ("denied", "check request Settings"),
    ] {
        let phone = Calendar::new(state);
        assert_eq!(phone.add(group()), None);
        assert_eq!(phone.log(), expected);
        let other = Calendar::new(state);
        assert!(!run(calendar::remove(&other, Some("existing"))));
        assert_eq!(other.log(), expected);
    }
}

#[test]
fn deleting_calendar_links_ignores_empty_segments_and_keeps_input_order() {
    let phone = Calendar::new("");
    assert!(run(calendar::remove(&phone, None)));
    assert!(run(calendar::remove(&phone, Some(""))));
    assert!(phone.log().is_empty());
    assert!(run(calendar::remove(
        &phone,
        Some("\u{feff}one\u{2029}, ,two,one, "),
    )));
    assert_eq!(phone.log(), "check remove-one remove-two remove-one");
}

#[test]
fn device_links_use_seconds_on_ios_and_milliseconds_on_android() {
    for platform in [Platform::Ios, Platform::Android] {
        let phone = Calendar::new("");
        phone.visit(Some("2026-03-08"), platform);
        let link = match platform {
            Platform::Ios => "calshow:-1",
            Platform::Android => "content://com.android.calendar/time/-1",
        };
        assert_eq!(
            phone.log(),
            format!("check find support-{link} open-{link}")
        );
    }
    let phone = Calendar::new("not found");
    phone.visit(Some("1969-12-31T23:59:58.900Z"), Platform::Ios);
    assert_eq!(phone.log(), "check find support-calshow:-2 open-calshow:-2");
}

#[test]
fn an_unavailable_date_uses_now_and_open_errors_surface_once() {
    let phone = Calendar::new("not found");
    phone.visit(None, Platform::Ios);
    let now = phone.now().unix_ms() / 1000;
    assert_eq!(
        phone.log(),
        format!("check find support-calshow:{now} open-calshow:{now}")
    );
    for (state, log) in [
        ("unsupported", "check find support-calshow:-1 Open"),
        (
            "open error",
            "check find support-calshow:-1 open-calshow:-1 Open",
        ),
        ("lookup error", "check find Open"),
        ("not found", "check find Open"),
        ("denied", "check request Settings"),
    ] {
        let other = Calendar::new(state);
        other.visit(Some("invalid"), Platform::Ios);
        assert_eq!(other.log(), log);
    }
}

#[test]
fn account_changes_suppress_late_effects_and_results() {
    let unavailable = Calendar::new("");
    unavailable.active.set(false);
    assert!(unavailable.add(group()).is_none());
    assert!(unavailable.log().is_empty());
    for (state, log) in [
        ("leave check", "check"),
        ("leave request", "check request"),
        ("leave save1", "check save1"),
    ] {
        let phone = Calendar::new(state);
        assert_eq!(phone.add(json!({})), None);
        assert_eq!(phone.log(), log);
    }
    let phone = Calendar::new("leave find");
    phone.visit(None, Platform::Android);
    assert_eq!(phone.log(), "check find");
    let phone = Calendar::new("leave support-calshow:-1");
    phone.visit(None, Platform::Ios);
    assert_eq!(phone.log(), "check find support-calshow:-1");
}

#[test]
fn changing_accounts_during_a_group_stops_remaining_calendar_writes() {
    let phone = Calendar::new("leave save1");
    assert_eq!(phone.add(group()), None);
    assert_eq!(phone.log(), "check save1");
}

#[test]
fn changing_accounts_during_removal_does_not_remove_later_links() {
    let phone = Calendar::new("leave remove-one");
    assert!(!run(calendar::remove(&phone, Some("one,two,three"))));
    assert_eq!(phone.log(), "check remove-one");
}

#[test]
fn one_failed_removal_is_reported_after_trying_every_link_once() {
    let phone = Calendar::new("remove error");
    assert!(!run(calendar::remove(&phone, Some("one,two,three"))));
    assert_eq!(phone.log(), "check remove-one remove-two remove-three");
}

#[test]
fn a_nonempty_group_without_an_event_id_cannot_confirm_cleanup() {
    let phone = Calendar::new("");
    assert!(!run(calendar::remove(&phone, Some(" ,\u{feff},  "))));
    assert_eq!(phone.log(), "check");
}

#[test]
fn a_fulfilled_negative_removal_is_not_confirmation_for_the_group() {
    let device = Calendar::new("unchanged");
    assert_eq!(Removal::try_from(true), Ok(Removal::Deleted));
    assert_eq!(Removal::try_from(false), Err(Failed));
    assert!(!run(calendar::remove(&device, Some("one,two,three"))));
    assert_eq!(device.log(), "check remove-one remove-two remove-three");
}
#[test]
fn a_known_absence_completes_an_interrupted_group() {
    let device = Calendar::new("absent");
    assert!(run(calendar::remove(&device, Some("one,two"))));
    assert_eq!(device.log(), "check remove-one remove-two");
}
#[test]
fn write_only_access_does_not_confirm_cleanup_or_expose_other_events() {
    for (mode, steps) in [
        ("write only", "check Settings"),
        ("grant write only", "check request Settings"),
    ] {
        let device = Calendar::new(mode);
        assert!(!run(calendar::remove(&device, Some("one,two"))));
        assert_eq!(device.log(), steps);
        let view = Calendar::new(mode);
        view.visit(None, Platform::Ios);
        assert_eq!(view.log(), steps);
    }
}
