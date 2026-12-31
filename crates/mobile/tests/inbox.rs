use Category::*;
use yc_mobile::inbox::*;

struct Time;
impl Clock for Time {
    fn now(&self) -> Instant {
        Instant {
            ms: 1000,
            iso: "1970-01-01T00:00:01.000Z".into(),
        }
    }
    fn parse(&self, s: &str) -> Option<Instant> {
        Some(Instant {
            ms: s.parse().ok()?,
            iso: s.into(),
        })
    }
    fn local_midnight_ms(&self) -> i64 {
        0
    }
}
#[derive(Default)]
struct Capture(Vec<(Session, String)>);
impl Transport for Capture {
    fn send(&mut self, s: Session, m: Method, path: &str) {
        assert!(s.live());
        let verb = match m {
            Method::Get => "GET",
            Method::Post => "POST",
        };
        self.0.push((s, format!("{verb} {path}")));
    }
}
fn record(fields: &[(&str, &str)]) -> Record {
    Record {
        fields: fields
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        ..Record::default()
    }
}
fn payload(rows: Vec<Record>) -> Payload {
    Payload {
        array: Some(rows),
        ..Payload::default()
    }
}
fn ready(rows: Vec<Record>) -> (Inbox, Capture) {
    let mut i = Inbox::default();
    let mut h = Capture::default();
    i.reset(true);
    let req = i.fetch(DEFAULT, &mut h).unwrap();
    i.fetched(req, Ok(payload(rows)), &Time);
    (i, h)
}

#[test]
fn wire() {
    let mut r = record(&[
        ("notificationId", "n"),
        ("_id", "unused"),
        ("ownerId", "o"),
        ("type", "INVOICE"),
        ("heading", "h"),
        ("message", "m"),
        ("state", "seen"),
        ("sentAt", "bad"),
        ("imageUrl", "img"),
        ("entityId", "e"),
        ("link", "l"),
    ]);
    r.data = Some("{}".into());
    let rows = Payload {
        notifications: Some(vec![r]),
        items: Some(vec![]),
        ..Payload::default()
    }
    .normalize(&Time);
    let n = &rows[0];
    assert_eq!(
        (
            &n.id[..],
            &n.companion_id[..],
            &n.title[..],
            &n.description[..]
        ),
        ("n", "o", "h", "m")
    );
    assert_eq!(
        (n.category, n.priority, n.status, n.related_type),
        (
            Payment,
            Priority::Medium,
            Status::Read,
            Some(Related::Payment)
        )
    );
    assert_eq!(
        (
            n.avatar_url.as_deref(),
            n.deep_link.as_deref(),
            n.related_id.as_deref(),
            n.metadata.as_deref()
        ),
        (Some("img"), Some("l"), Some("e"), Some("{}"))
    );
    assert_eq!(n.timestamp.ms, 1000);
    let cases = [
        ("APPTS", "calendarIcon"),
        ("payments", "walletIcon"),
        ("expense", "walletIcon"),
        ("billing", "walletIcon"),
        ("care", "healthIcon"),
        ("otp", "chatIcon"),
        ("tasks", "checkIcon"),
        ("documents", "documentIcon"),
        ("dietary", "dietryIcon"),
        ("hygiene", "hygeineIcon"),
        ("task", "notificationIcon"),
    ];
    let rows = Payload {
        data: Some(
            cases
                .iter()
                .map(|(c, _)| record(&[("category", c)]))
                .collect(),
        ),
        ..Payload::default()
    }
    .normalize(&Time);
    for (n, (_, icon)) in rows.iter().zip(cases) {
        assert_eq!(n.icon, icon);
    }
    assert_eq!(rows[0].id, "notif_1000_0");
    assert_eq!(rows[0].title, "Notification");
    assert_eq!(rows[0].companion_id, DEFAULT);
    assert!(Payload::default().normalize(&Time).is_empty());
}

#[test]
fn feed() {
    let mut a = record(&[
        ("id", "a"),
        ("petId", "p"),
        ("priority", "URGENT"),
        ("category", "tasks"),
        ("timestamp", "-1"),
    ]);
    a.metadata = Some("meta".into());
    let mut b = record(&[
        ("id", "b"),
        ("userId", "p"),
        ("priority", "low"),
        ("archivedAt", "yes"),
    ]);
    b.is_seen = true;
    let mut c = record(&[
        ("id", "c"),
        ("companionId", "q"),
        ("priority", "high"),
        ("type", "message"),
    ]);
    c.seen = true;
    let (mut i, h) = ready(vec![
        a,
        b,
        c,
        record(&[("status", "archived")]),
        record(&[("id", "z")]),
    ]);
    assert_eq!(i.high_priority().count(), 2);
    assert_eq!(i.urgent_unread().count(), 1);
    assert_eq!(i.by_status(Status::Archived).count(), 2);
    assert_eq!(i.by_id("a").unwrap().metadata.as_deref(), Some("meta"));
    assert_eq!(i.recent(1)[0].id, "b");
    assert_eq!(i.grouped()[&All].len(), 4);
    assert_eq!(i.grouped()[&Health].len(), 0);
    assert_eq!(i.matching(Some("p"), All).len(), 2);
    assert_eq!(i.visible(Some("p"))[0].id, "a");
    assert!(i.visible(Some("")).is_empty());
    assert_eq!(i.unread(All), 2);
    assert_eq!(i.badge(Tasks).as_deref(), Some("1"));
    assert_eq!(i.badge(Health), None);
    i.filter = Tasks;
    assert_eq!(i.visible(None).len(), 1);
    i.tab = Tab::Seen;
    assert!(i.visible(None).is_empty());
    i.filter = All;
    assert_eq!(i.visible(Some("q"))[0].id, "c");
    for row in payload((0..10).map(|_| record(&[("timestamp", "-9")])).collect()).normalize(&Time) {
        i.prepend(&h.0[0].0, row);
    }
    assert_eq!(i.badge(All).as_deref(), Some("9+"));
    i.tab = Tab::New;
    assert_eq!(i.visible(None)[0].id, "z");
}

#[test]
fn boundaries() {
    let (i, _) = ready(
        ["-86400001", "-86400000", "-1", "0", "1"]
            .map(|v| record(&[("timestamp", v)]))
            .into(),
    );
    let v = i.view(&Time, false);
    assert!(v.swipe_enabled && !v.refreshing);
    assert_eq!(
        v.sections
            .iter()
            .map(|(day, rows)| (*day, rows.len()))
            .collect::<Vec<_>>(),
        [(Day::Today, 2), (Day::Yesterday, 2), (Day::Earlier, 1)]
    );
    assert_eq!(v.sections[0].1[0].timestamp.ms, 1);
}

#[test]
fn hydration() {
    let mut i = Inbox::default();
    let mut h = Capture::default();
    assert!(i.fetch(DEFAULT, &mut h).is_none());
    i.reset(true);
    assert!(matches!(i.view(&Time, false).phase, Phase::Loading));
    let f = i.fetch(DEFAULT, &mut h).unwrap();
    assert_eq!(h.0[0].1, "GET /v1/notification/mobile");
    assert!(i.view(&Time, false).refreshing);
    assert!(matches!(i.view(&Time, false).phase, Phase::Loading));
    i.fetched(f, Err(Failure::Unknown), &Time);
    assert_eq!(i.error.as_deref(), Some("Failed to fetch notifications"));
    assert!(matches!(i.view(&Time, false).phase, Phase::Error));
    let f = i.fetch(DEFAULT, &mut h).unwrap();
    assert!(i.load(DEFAULT).unwrap().failure.is_none());
    i.fetched(f, Ok(Payload::default()), &Time);
    assert!(matches!(i.view(&Time, true).phase, Phase::Empty));
    let f = i.fetch("", &mut h).unwrap();
    i.fetched(f, Ok(payload(vec![record(&[])])), &Time);
    assert_eq!(i.last_fetch, Some(1000));
    let f = i.fetch(DEFAULT, &mut h).unwrap();
    i.fetched(f, Err(Failure::Message(String::new())), &Time);
    assert_eq!(
        i.load(DEFAULT).unwrap().failure.as_deref(),
        Some("Failed to load")
    );
    assert_eq!(i.load(DEFAULT).unwrap().loaded_at, Some(1000));
    assert!(i.view(&Time, false).stale);
    i.filter = Health;
    assert!(matches!(i.view(&Time, false).phase, Phase::Error));
    let f = i.fetch("__proto__", &mut h).unwrap();
    i.fetched(f, Ok(Payload::default()), &Time);
    assert!(i.load("__proto__").is_none());
}

#[test]
fn races() {
    let (mut i, mut h) = ready(vec![]);
    let a = i.fetch("p", &mut h).unwrap();
    let b = i.fetch("p", &mut h).unwrap();
    let c = i.fetch("q", &mut h).unwrap();
    i.fetched(a, Ok(Payload::default()), &Time);
    assert!(i.load("p").unwrap().active.is_some());
    i.fetched(b, Err(Failure::Message("retry".into())), &Time);
    i.fetched(c, Err(Failure::Cancelled), &Time);
    assert_eq!(i.load("p").unwrap().failure.as_deref(), Some("retry"));
    assert_eq!(i.load("q").unwrap().failure.as_deref(), Some("Aborted"));
    let old = i.fetch("p", &mut h).unwrap();
    let new = i.fetch("p", &mut h).unwrap();
    i.fetched(new, Ok(Payload::default()), &Time);
    i.fetched(old, Err(Failure::Unknown), &Time);
    assert!(i.load("p").unwrap().failure.is_none());
    assert!(i.error.is_some());
}

#[test]
fn isolation() {
    let (mut i, mut h) = ready(vec![record(&[("id", "x")])]);
    let f = i.fetch("old", &mut h).unwrap();
    let a = i.change("x", Action::Archive, &mut h).unwrap();
    i.reset(true);
    assert!(!h.0[0].0.live());
    assert!(i.items().is_empty() && i.load(DEFAULT).is_none());
    let g = i.fetch("new", &mut h).unwrap();
    i.fetched(g, Ok(payload(vec![record(&[("id", "x")])])), &Time);
    i.changed(a, Ok(()));
    assert_eq!(i.unread(All), 1);
    i.fetched(f, Ok(Payload::default()), &Time);
    assert_eq!(i.items().len(), 1);
    i.reset(false);
    assert!(i.change("x", Action::Seen, &mut h).is_none());
}

#[test]
fn actions() {
    let (mut i, mut h) = ready(vec![
        record(&[("id", "x")]),
        record(&[("id", "x")]),
        record(&[("id", "")]),
    ]);
    for (action, err) in [
        (Action::Seen, "Failed to mark notification as read"),
        (Action::Archive, "Failed to archive notification"),
    ] {
        let r = i.change("x", action, &mut h).unwrap();
        i.changed(r, Err(Failure::Unknown));
        assert_eq!(i.error.as_deref(), Some(err));
        assert_eq!(i.unread(All), 3);
    }
    assert_eq!(h.0[1].1, "POST /v1/notification/mobile/x/seen");
    assert_eq!(h.0[2].1, "POST /v1/notification/mobile/x/archive");
    for action in [Action::Seen, Action::Seen, Action::Archive, Action::Seen] {
        let r = i.change("x", action, &mut h).unwrap();
        i.changed(r, Ok(()));
        assert_eq!(i.unread(All), 2);
    }
    assert_eq!(i.items()[0].status, Status::Archived);
    assert!(i.change("", Action::Archive, &mut h).is_none());
    assert_eq!(i.unread(All), 1);
    for id in ["..", "x?y", "x\n"] {
        assert!(i.change(id, Action::Seen, &mut h).is_none());
    }
    assert_eq!(h.0.len(), 7);
}

#[test]
fn selection() {
    let cases = [
        ("/tasks/x", "appointment", Some(Destination::TaskView)),
        (
            "/appointments/x",
            "task",
            Some(Destination::ViewAppointment),
        ),
        (
            "/documents/x",
            "message",
            Some(Destination::DocumentPreview),
        ),
        ("", "document", Some(Destination::DocumentPreview)),
        ("", "appointment", Some(Destination::ViewAppointment)),
        ("", "task", Some(Destination::TaskView)),
        ("", "message", None),
    ];
    let (mut i, mut h) = ready(
        cases
            .iter()
            .map(|(link, kind, _)| {
                record(&[("deepLink", link), ("relatedType", kind), ("itemId", "r")])
            })
            .collect(),
    );
    for (_, _, dest) in cases {
        let tap = i.select(0, &mut h).unwrap();
        assert_eq!(tap.target, dest.map(|d| (d, "r".into())));
        i.changed(tap.seen.unwrap(), Ok(()));
    }
    assert!(i.select(0, &mut h).is_none());
    i.tab = Tab::Seen;
    assert!(i.select(0, &mut h).unwrap().seen.is_none());
    assert!(!i.view(&Time, false).swipe_enabled);
}
