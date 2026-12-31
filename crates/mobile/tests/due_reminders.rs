use serde_json::{Value, json};
use std::collections::VecDeque;
use yc_mobile::due_reminders::*;

struct Client {
    available: Result<bool, &'static str>,
    pages: VecDeque<Result<Vec<u8>, &'static str>>,
    cursors: Vec<Option<String>>,
    sessions: usize,
}

impl Client {
    fn new(pages: Vec<Value>) -> Self {
        Self {
            available: Ok(true),
            pages: pages
                .into_iter()
                .map(|p| Ok(p.to_string().into_bytes()))
                .collect(),
            cursors: vec![],
            sessions: 0,
        }
    }
}
impl Transport for Client {
    type Error = &'static str;
    fn signed_in(&mut self) -> Result<bool, Self::Error> {
        self.sessions += 1;
        self.available
    }
    fn get(
        &mut self,
        path: &str,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<Vec<u8>, Self::Error> {
        assert_eq!(path, "/v1/care-reminders/mobile/due");
        assert_eq!(limit, 100);
        self.cursors.push(cursor.map(String::from));
        self.pages.pop_front().expect("unexpected page")
    }
}

fn item(id: &str, patient: &str) -> Value {
    json!({"id":id,"patientId":patient,"patientName":"A","organisationId":"o","reminderType":"CUSTOM",
        "message":id,"dueDate":"2000-02-29T00:00:00.123Z","overdue":false,"status":"PENDING"})
}
fn page(items: Vec<Value>, cursor: Option<&str>) -> Value {
    json!({"reminders":items,"nextCursor":cursor,"hasMore":cursor.is_some(),"limit":100})
}
fn body(screen: &Screen) -> Body<'_> {
    screen.body(str::to_string)
}

#[test]
fn follows_opaque_cursors_through_empty_and_missing_pages() {
    let mut c = Client::new(vec![
        page(vec![item("first", "a")], Some(" ")),
        json!({"hasMore":true,"nextCursor":"k2"}),
        json!({"hasMore":true,"nextCursor":"k3","reminders":null}),
        page(vec![], Some("k4")),
        page(vec![item("last", "b")], None),
    ]);
    let items = list(&mut c).unwrap();
    assert_eq!(c.sessions, 1);
    assert_eq!(
        c.cursors,
        [
            None,
            Some(" ".into()),
            Some("k2".into()),
            Some("k3".into()),
            Some("k4".into())
        ]
    );
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].id, "first");
    assert_eq!(items[1].id, "last");
    assert_eq!(items[1].patient_name, "A");
    assert_eq!(items[1].organisation_id, "o");
    assert!(items[1].sent_at.is_none());
}

#[test]
fn page_fifty_may_finish_a_full_list() {
    let mut pages = Vec::new();
    for i in 0..50 {
        let items = (0..100).map(|j| item(&format!("{i}-{j}"), "a")).collect();
        let mut p = page(items, Some(&format!("p{i}")));
        if i == 49 {
            p["hasMore"] = json!(false);
        }
        pages.push(p);
    }
    let mut c = Client::new(pages);
    let list = list(&mut c).unwrap();
    assert_eq!(list.len(), 5000);
    assert_eq!(list[4999].id, "49-99");
    assert_eq!(c.cursors.len(), 50);
    assert_eq!(c.cursors[49].as_deref(), Some("p48"));
}

#[test]
fn page_limit_and_nonconsecutive_cycles_never_return_partial_data() {
    for cycle in [false, true] {
        let mut c = Client::new(
            (0..50)
                .map(|i| {
                    let next = if cycle { i % 2 } else { i };
                    page(vec![item("r", "a")], Some(&format!("p{next}")))
                })
                .collect(),
        );
        assert_eq!(
            list(&mut c).err(),
            Some(ListError::Pagination(
                "Care reminder pagination exceeded the page limit"
            ))
        );
        assert_eq!(c.cursors.len(), 50);
    }
}

#[test]
fn missing_empty_or_repeated_cursor_stops_even_on_last_page() {
    for cursor in [Value::Null, json!(""), json!("same")] {
        for depth in [2, 50] {
            let mut pages: Vec<_> = (0..depth - 2)
                .map(|i| page(vec![], Some(&i.to_string())))
                .collect();
            pages.push(page(vec![item("first", "a")], Some("same")));
            pages.push(json!({"hasMore":true,"nextCursor":cursor}));
            let mut c = Client::new(pages);
            assert_eq!(
                list(&mut c).err(),
                Some(ListError::Pagination(
                    "Care reminder pagination did not advance"
                ))
            );
            assert_eq!(c.cursors.len(), depth);
        }
    }
}

#[test]
fn transport_and_invalid_responses_discard_collected_rows() {
    let mut c = Client::new(vec![page(vec![item("r", "a")], Some("more"))]);
    c.pages.push_back(Err("unavailable"));
    assert_eq!(list(&mut c).err(), Some(ListError::Request("unavailable")));
    for bad in [
        b"{".to_vec(),
        br#"{"hasMore":false,"reminders":[{}]}"#.to_vec(),
    ] {
        let mut c = Client::new(vec![page(vec![item("r", "a")], Some("more"))]);
        c.pages.push_back(Ok(bad));
        assert_eq!(list(&mut c).err(), Some(ListError::InvalidPage));
    }
}

#[test]
fn selected_companion_can_first_appear_after_a_hundred_rows() {
    let mut s = Screen::default();
    assert_eq!(TITLE, "careReminders.title");
    let ticket = s.select("b").unwrap();
    assert!(s.select("b").is_none());
    assert!(matches!(body(&s), Body::Loading));
    let mut c = Client::new(vec![
        page(
            (0..100).map(|i| item(&i.to_string(), "a")).collect(),
            Some("next"),
        ),
        page(vec![item("x", "b"), item("y", "a"), item("z", "b")], None),
    ]);
    s.finish(ticket.run(&mut c));
    let Body::List {
        intro,
        empty,
        cards,
    } = body(&s)
    else {
        panic!()
    };
    assert_eq!(intro, "careReminders.intro");
    assert_eq!(empty, None);
    assert_eq!(
        cards.iter().map(|card| card.id).collect::<Vec<_>>(),
        ["x", "z"]
    );
    assert!(s.retry().is_none());
}

#[test]
fn due_labels_keep_local_date_message_and_delivery_separate() {
    let mut s = Screen::default();
    let mut r = item("x", "a");
    r["overdue"] = json!(true);
    r["message"] = json!("");
    let mut second = item("y", "a");
    second["status"] = json!("SENT");
    second["sentAt"] = json!("1999-12-31T23:59:59.999Z");
    let mut c = Client::new(vec![page(vec![r, second], None)]);
    let request = s.select("a").unwrap();
    s.finish(request.run(&mut c));
    let Body::List { cards, .. } = s.body(|date| {
        assert_eq!(date, "2000-02-29T00:00:00.123Z");
        "local day".into()
    }) else {
        panic!()
    };
    assert_eq!(cards[0].date, "local day");
    assert_eq!(cards[0].message, "");
    assert_eq!(cards[0].due_key, "careReminders.overdue");
    assert_eq!(cards[0].status_key, "careReminders.scheduled");
    assert_eq!(cards[1].message, "y");
    assert_eq!(cards[1].due_key, "careReminders.due");
    assert_eq!(cards[1].status_key, "careReminders.sent");
}

#[test]
fn type_labels_fall_back_to_custom_for_unknown_kinds() {
    let kinds = [
        "VACCINATION_BOOSTER",
        "ANNUAL_CHECKUP",
        "PARASITE_TREATMENT",
        "DENTAL_CLEANING",
        "FOLLOW_UP",
        "CUSTOM",
        "UNKNOWN",
    ];
    let rows = kinds
        .iter()
        .map(|k| {
            let mut r = item(k, "a");
            r["reminderType"] = json!(k);
            r
        })
        .collect();
    let mut s = Screen::default();
    let request = s.select("a").unwrap();
    s.finish(request.run(&mut Client::new(vec![page(rows, None)])));
    let Body::List { cards, .. } = body(&s) else {
        panic!()
    };
    assert_eq!(cards.len(), kinds.len());
    for (card, kind) in cards.iter().zip(kinds) {
        let key = if kind == "UNKNOWN" { "CUSTOM" } else { kind };
        assert_eq!(card.type_key, format!("careReminders.types.{key}"));
    }
}

#[test]
fn no_session_requests_sign_in_without_retry_or_transport() {
    let mut s = Screen::default();
    let mut c = Client::new(vec![]);
    c.available = Ok(false);
    let request = s.select("a").unwrap();
    s.finish(request.run(&mut c));
    assert!(matches!(
        body(&s),
        Body::Alert {
            message: "careReminders.signInAgain",
            retry: None
        }
    ));
    assert!(s.retry().is_none());
    assert!(c.cursors.is_empty());
}

#[test]
fn failure_offers_retry_and_a_fresh_empty_state() {
    let mut s = Screen::default();
    let mut c = Client::new(vec![page(vec![item("other", "b")], None)]);
    c.available = Err("lookup");
    let request = s.select("a").unwrap();
    s.finish(request.run(&mut c));
    assert!(matches!(
        body(&s),
        Body::Alert {
            message: "careReminders.loadFailed",
            retry: Some("careReminders.retry")
        }
    ));
    let retry = s.retry().unwrap();
    assert!(matches!(body(&s), Body::Loading));
    assert!(s.retry().is_none());
    c.available = Ok(true);
    s.finish(retry.run(&mut c));
    assert_eq!(c.sessions, 2);
    let Body::List { cards, empty, .. } = body(&s) else {
        panic!()
    };
    assert!(cards.is_empty());
    assert_eq!(empty, Some("careReminders.empty"));
}

#[test]
fn switching_selection_hides_old_cards_and_ignores_old_completions() {
    let mut s = Screen::default();
    let mut c = Client::new(vec![
        page(vec![item("old", "a")], None),
        page(vec![item("new", "a")], None),
    ]);
    let late = s.select("a").unwrap().run(&mut c);
    let mut bad = Client::new(vec![]);
    bad.pages.push_back(Err("offline"));
    let failure = s.select("b").unwrap().run(&mut bad);
    let current = s.select("a").unwrap();
    s.finish(late);
    assert!(matches!(body(&s), Body::Loading));
    s.finish(current.run(&mut c));
    s.finish(failure);
    let Body::List { cards, .. } = body(&s) else {
        panic!()
    };
    assert_eq!(cards[0].id, "new");
    assert!(s.select("b").is_some());
    assert!(matches!(body(&s), Body::Loading));
}

#[test]
fn leaving_discards_success_failure_and_sign_in_completions() {
    let mut s = Screen::default();
    for result in [Ok(true), Ok(false), Err("session")] {
        let mut c = Client::new(vec![page(vec![item("old", "a")], None)]);
        c.available = result;
        let done = s.select("a").unwrap().run(&mut c);
        s.leave();
        s.finish(done);
        assert!(matches!(body(&s), Body::Loading));
        assert!(s.retry().is_none());
    }
}

struct Bound<'a> {
    session: &'a Session,
    on_check: Option<&'a Session>,
    on_page: Option<&'a Session>,
    client: Client,
}

impl<'a> Bound<'a> {
    fn new(session: &'a Session, pages: Vec<Value>) -> Self {
        Self {
            session,
            on_check: None,
            on_page: None,
            client: Client::new(pages),
        }
    }
}

impl Transport for Bound<'_> {
    type Error = &'static str;

    fn session(&self) -> Option<&Session> {
        Some(self.session)
    }

    fn signed_in(&mut self) -> Result<bool, Self::Error> {
        if let Some(next) = self.on_check.take() {
            self.session = next;
        }
        self.client.signed_in()
    }

    fn get(
        &mut self,
        path: &str,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<Vec<u8>, Self::Error> {
        let response = self.client.get(path, limit, cursor);
        if let Some(next) = self.on_page.take() {
            self.session = next;
        }
        response
    }
}

fn success(request: Request, session: &Session, id: &str) -> Completion {
    request.run(&mut Bound::new(
        session,
        vec![page(vec![item(id, "a"), item("other", "b")], None)],
    ))
}

fn failure(
    request: Request,
    session: &Session,
    available: Result<bool, &'static str>,
) -> Completion {
    let mut c = Bound::new(session, vec![]);
    c.client.available = available;
    let done = request.run(&mut c);
    assert!(c.client.cursors.is_empty());
    done
}

fn assert_card(screen: &Screen, id: &str) {
    let Body::List { cards, .. } = body(screen) else {
        panic!()
    };
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].id, id);
}

fn assert_retry(screen: &Screen) {
    assert!(matches!(
        body(screen),
        Body::Alert {
            message: "careReminders.loadFailed",
            retry: Some("careReminders.retry")
        }
    ));
}

fn assert_sign_in(screen: &Screen) {
    assert!(matches!(
        body(screen),
        Body::Alert {
            message: "careReminders.signInAgain",
            retry: None
        }
    ));
}

#[test]
fn revisit_while_pending_preserves_only_the_matching_list() {
    let session = Session::default();
    let mut s = Screen::for_session(&session);
    let first = s.select("a").unwrap();
    s.finish(success(first, &session, "old"));
    let pending = s.select("b").unwrap();
    assert!(matches!(body(&s), Body::Loading));
    let now = s.select("a").unwrap();
    assert_card(&s, "old");
    assert!(s.select("a").is_none() && s.retry().is_none());
    s.finish(success(pending, &session, "late"));
    assert_card(&s, "old");
    s.finish(success(now, &session, "new"));
    assert_card(&s, "new");
}

#[test]
fn completed_switch_replaces_the_only_loaded_key() {
    let auth = Session::default();
    let mut s = Screen::for_session(&auth);
    for companion in ["a", "b"] {
        let request = s.select(companion).unwrap();
        s.finish(success(request, &auth, "first"));
    }
    assert_card(&s, "other");
    let refresh = s.select("a").unwrap();
    assert!(matches!(s.body(|_| panic!()), Body::Loading));
    s.finish(refresh.run(&mut Bound::new(&auth, vec![page(vec![], None)])));
    assert!(matches!(
        body(&s),
        Body::List {
            empty: Some("careReminders.empty"),
            ..
        }
    ));
}

#[test]
fn error_survives_success_but_stays_hidden_until_the_matching_load() {
    let auth = Session::default();
    let mut s = Screen::for_session(&auth);
    let first = s.select("a").unwrap();
    s.finish(failure(first, &auth, Err("lookup")));
    let next = s.select("b").unwrap();
    s.finish(success(next, &auth, "second"));
    assert_card(&s, "other");
    let back = s.select("a").unwrap();
    assert!(matches!(body(&s), Body::Loading));
    assert!(s.retry().is_none());
    s.finish(success(back, &auth, "hidden"));
    assert_retry(&s);
    let retry = s.retry().unwrap();
    s.finish(success(retry, &auth, "new"));
    assert_card(&s, "new");
}

#[test]
fn subsequent_error_replaces_the_previous_companion_error() {
    let auth = Session::default();
    let mut s = Screen::for_session(&auth);
    let a = s.select("a").unwrap();
    s.finish(failure(a, &auth, Ok(false)));
    assert_sign_in(&s);
    assert!(s.retry().is_none());
    let b = s.select("b").unwrap();
    s.finish(failure(b, &auth, Err("lookup")));
    assert_retry(&s);
    let back = s.select("a").unwrap();
    assert!(matches!(body(&s), Body::Loading));
    s.finish(success(back, &auth, "current"));
    assert_card(&s, "current");
}

#[test]
fn retry_during_revisit_invalidates_both_keys_and_the_pending_visit() {
    let auth = Session::default();
    let mut s = Screen::for_session(&auth);
    let a = s.select("a").unwrap();
    s.finish(failure(a, &auth, Err("first")));
    let b = s.select("b").unwrap();
    let back = s.select("a").unwrap();
    assert_retry(&s);
    let retry = s.retry().unwrap();
    assert!(matches!(body(&s), Body::Loading));
    assert!(s.retry().is_none());
    s.finish(success(back, &auth, "discard"));
    s.finish(failure(b, &auth, Ok(false)));
    assert!(matches!(body(&s), Body::Loading));
    s.finish(failure(retry, &auth, Err("second")));
    assert_retry(&s);
    let again = s.retry().unwrap();
    s.finish(success(again, &auth, "last"));
    assert_card(&s, "last");
}

#[test]
fn old_same_companion_completions_cannot_replace_the_active_visit() {
    let auth = Session::default();
    let mut s = Screen::for_session(&auth);
    let first = s.select("a").unwrap();
    let b = s.select("b").unwrap();
    let current = s.select("a").unwrap();
    s.finish(success(current, &auth, "current"));
    s.finish(failure(b, &auth, Err("old")));
    s.finish(success(first, &auth, "stale"));
    assert_card(&s, "current");
}

#[test]
fn unbound_selection_cannot_reuse_a_previous_display() {
    let mut s = Screen::default();
    let first = s.select("a").unwrap();
    s.finish(first.run(&mut Client::new(vec![page(vec![item("old", "a")], None)])));
    assert_card(&s, "old");
    assert!(s.select("b").is_some());
    assert!(s.select("a").is_some());
    assert!(matches!(body(&s), Body::Loading));
}

#[test]
fn revocation_hides_cached_content_and_rejects_late_results_after_replacement() {
    let old = Session::default();
    let mut s = Screen::for_session(&old);
    let first = s.select("a").unwrap();
    s.finish(success(first, &old, "old"));
    let late = success(s.select("b").unwrap(), &old, "late");
    let same = success(s.select("a").unwrap(), &old, "stale");
    assert_card(&s, "old");
    drop(old);
    assert!(matches!(s.body(|_| panic!()), Body::Loading));
    assert!(s.select("b").is_none() && s.retry().is_none());
    s.finish(late);
    let replacement = Session::default();
    s = Screen::for_session(&replacement);
    let current = s.select("a").unwrap();
    s.finish(same);
    assert!(matches!(body(&s), Body::Loading));
    s.finish(success(current, &replacement, "current"));
    assert_card(&s, "current");
}

#[test]
fn different_or_absent_session_rejected_before_any_read() {
    let first = Session::default();
    let second = Session::default();
    let mut s = Screen::for_session(&first);
    let mut other = Bound::new(&second, vec![]);
    let req = s.select("a").unwrap();
    s.finish(req.run(&mut other));
    assert_eq!(other.client.sessions, 0);
    assert_sign_in(&s);
    let mut missing = Client::new(vec![]);
    let next = s.select("b").unwrap();
    s.finish(next.run(&mut missing));
    assert_eq!(missing.sessions, 0);
    assert_sign_in(&s);
    assert!(s.retry().is_none());
}

#[test]
fn replacement_during_sign_in_blocks_first_page() {
    let first = Session::default();
    let second = Session::default();
    let mut c = Bound::new(&first, vec![page(vec![], None)]);
    c.on_check = Some(&second);
    assert_eq!(list(&mut c).err(), Some(ListError::SignIn));
    assert_eq!(c.client.sessions, 1);
    assert!(c.client.cursors.is_empty());
}

#[test]
fn replacement_during_page_discards_rows_and_stops_paging() {
    let first = Session::default();
    let second = Session::default();
    for cursor in [None, Some("more")] {
        let mut c = Bound::new(&first, vec![page(vec![item("old", "a")], cursor)]);
        c.on_page = Some(&second);
        let mut s = Screen::for_session(&first);
        let req = s.select("a").unwrap();
        s.finish(req.run(&mut c));
        assert_eq!(c.client.cursors, [None]);
        assert_sign_in(&s);
    }
}

#[test]
fn leaving_a_bound_screen_is_terminal_even_in_the_same_session() {
    let auth = Session::default();
    let mut s = Screen::for_session(&auth);
    let late = success(s.select("a").unwrap(), &auth, "late");
    s.leave();
    assert!(s.select("a").is_none() && s.retry().is_none());
    let mut next = Screen::for_session(&auth);
    let current = next.select("a").unwrap();
    next.finish(late);
    assert!(matches!(body(&next), Body::Loading));
    next.finish(success(current, &auth, "current"));
    assert_card(&next, "current");
}

#[test]
fn revocation_while_formatting_drops_the_entire_display() {
    let session = Session::default();
    let mut s = Screen::for_session(&session);
    let req = s.select("a").unwrap();
    let mut c = Bound::new(
        &session,
        vec![page(vec![item("first", "a"), item("second", "a")], None)],
    );
    s.finish(req.run(&mut c));
    let mut auth = Some(session);
    let mut calls = 0;
    let result = s.body(|d| {
        calls += 1;
        drop(auth.take());
        d.to_string()
    });
    assert!(matches!(result, Body::Loading));
    assert_eq!(calls, 1);
}
