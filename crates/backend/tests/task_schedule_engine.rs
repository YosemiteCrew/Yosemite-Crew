use serde_json::{Value as V, json};
use yc_backend::task_schedule::{engine::*, *};
use yc_shared::{companion::Date, task_schedule::Schedule};

fn clock() -> Date {
    "2027".parse().unwrap()
}
#[derive(Default)]
struct Host {
    rows: Vec<Schedule>,
    trace: Vec<V>,
    tasks: Vec<String>,
    fail: String,
}
impl Transaction for Host {
    fn run(&mut self, f: impl FnOnce(&mut dyn Store) -> Result<V>) -> Result<V> {
        let before = self.rows.clone();
        let result = f(self);
        if result.is_err() {
            self.rows = before
        }
        result
    }
}
impl Store for Host {
    fn load(&mut self, id: &str) -> Result<Option<Instance>> {
        Ok(Some(Instance {
            id: id.into(),
            org: "o".into(),
            author: Some("u".into()),
            signer: None,
            template: "t".into(),
            version: 1,
            kind: "TASK_TEMPLATE".into(),
            ownership: "USER_TEMPLATE".into(),
            input: json!({"name":"sort","category":"ADMIN","defaultRole":"EMPLOYEE"}),
            appointment: self.rows.first().map(|_| "a".into()),
            encounter: None,
            case_id: None,
            signed: None,
            created: "2026".parse().unwrap(),
            schedule: self.rows.first().cloned(),
        }))
    }
    fn persist(&mut self, _: &Instance, _: Option<&str>, s: &Schedule) -> Result<String> {
        let mut r = s.clone();
        r.id = "new".into();
        self.rows = vec![r];
        Ok("new".into())
    }
    fn list(&mut self, _: &str, _: &str, _: Option<&str>) -> Result<Vec<Listed>> {
        unreachable!()
    }
    fn appointment(&mut self, org: &str, id: &str) -> Result<Option<Appointment>> {
        assert_eq!((org, id), ("o", "a"));
        Ok(Some(Appointment {
            id: id.into(),
            org: org.into(),
            encounter: None,
            inpatient: true,
            start: Some("2024-02-28T23:30:00.123Z".parse().unwrap()),
            patient: json!({"id":" p ","parent":{"id":" par "}}),
            lead: V::Null,
            support: json!([{"id":" "},{"id":" team "}]),
        }))
    }
    fn admission(&mut self, _: &str, _: &str) -> Result<Option<Date>> {
        unreachable!()
    }
    fn cancel(&mut self, org: &str, schedule: &str, task: &str, user: &str) -> Result<()> {
        self.trace
            .push(json!(["cancel", org, schedule, task, user]));
        Ok(())
    }
    fn create(
        &mut self,
        row: &Schedule,
        seed: &Seed,
        notify: Option<bool>,
    ) -> Result<Option<String>> {
        assert_eq!(row.id, "new");
        self.trace.push(json!(["create", seed.data, notify]));
        self.tasks.push("id-sort".into());
        Ok(Some("id-sort".into()))
    }
    fn update(&mut self, row: &Schedule) -> Result<()> {
        self.rows[0] = row.clone();
        Ok(())
    }
}
fn seed(name: &str) -> V {
    json!({"organisationId":"o","createdBy":"u","assignedTo":"u","category":"ADMIN","name":name,"dueAt":"2026-01-02T03:00:00+03:00"})
}
fn row(id: &str) -> Schedule {
    serde_json::from_value(json!({"id":id,"templateInstanceId":"i","templateId":"t","templateVersion":1,"templateKind":"CARE_PATHWAY","organisationId":"o","createdBy":"u","status":"ACTIVE","activatedAt":"2026","scheduleInput":null,"materializedSeeds":[seed(id)],"generatedTaskIds":null,"metadata":{"tag":5}})).unwrap()
}
fn fault(s: &str) -> Error {
    Error(500, s.into())
}
struct Pending<'a> {
    host: &'a mut Host,
    pos: usize,
}
impl Progress for Pending<'_> {
    fn create(&mut self, v: &V, notify: bool) -> Result<Option<String>> {
        assert_eq!(v["organisationId"], "o");
        self.host.trace.push(json!(["create", v, notify]));
        let name = v["name"].as_str().unwrap();
        if self.host.fail == name {
            return Err(fault(name));
        }
        if name == "skip" {
            return Ok(None);
        }
        let id = format!("id-{name}");
        self.host.tasks.push(id.clone());
        Ok(Some(id))
    }
    fn checkpoint(&mut self, ids: &[String], meta: Option<&V>) -> Result<()> {
        let row = &mut self.host.rows[self.pos];
        self.host.trace.push(json!(["save", row.id, ids, meta]));
        row.generated_task_ids = json!(ids);
        if let Some(m) = meta {
            row.metadata = m.clone()
        }
        if self.host.fail == "save" {
            return Err(fault("save"));
        }
        Ok(())
    }
}
impl Host {
    fn position(&self, c: &Candidate) -> usize {
        assert_eq!(c.generation, "g");
        assert_eq!(c.row.organisation_id, "o");
        self.rows
            .iter()
            .position(|s| json!(s) == json!(c.row))
            .unwrap()
    }
    fn tick(&mut self) -> Vec<String> {
        let errors = run(self, "o", &clock()).unwrap();
        let report = errors
            .into_iter()
            .map(|(id, e)| format!("{id}:{}", e.1))
            .collect::<Vec<_>>();
        self.trace.push(json!(["errors", report]));
        report
    }
    fn compare(&mut self, fail: &str) -> Vec<String> {
        self.fail = fail.into();
        self.trace.clear();
        let before = self.rows.clone();
        let result = self.tick();
        println!(
            "CASE {}",
            json!({"rows":before,"fail":fail,"trace":self.trace,"after":self.rows})
        );
        result
    }
}
impl Adapter for Host {
    fn candidates(&mut self, org: &str, now: &Date) -> Result<Vec<Candidate>> {
        assert_eq!(org, "o");
        assert_eq!(now, &clock());
        if self.fail == "scan" {
            return Err(fault("scan"));
        }
        Ok(self
            .rows
            .iter()
            .map(|row| Candidate {
                row: row.clone(),
                generation: "g".into(),
                updated: if row.id == "first" { "2024" } else { "2025" }
                    .parse()
                    .unwrap(),
            })
            .collect())
    }
    fn atomic(
        &mut self,
        step: Step<'_>,
        op: impl FnOnce(&mut dyn Progress) -> Result<()>,
    ) -> Result<()> {
        let pos = self.position(step.expected);
        let before = self.rows[pos].clone();
        let n = self.tasks.len();
        let result = op(&mut Pending { host: self, pos });
        if result.is_err() {
            self.tasks.truncate(n);
            self.rows[pos] = before
        } else {
            let s = &self.rows[pos];
            assert_eq!(
                step.index + 1,
                s.generated_task_ids.as_array().unwrap().len()
                    + s.metadata["skippedSeeds"].as_u64().unwrap_or(0) as usize
            )
        }
        result
    }
    fn finish(
        &mut self,
        c: &Candidate,
        status: &str,
        done: Option<&Date>,
        now: &Date,
    ) -> Result<()> {
        let pos = self.position(c);
        self.trace.push(json!([
            "finish",
            c.row.id,
            c.row.generated_task_ids,
            status,
            done,
            now
        ]));
        if self.fail == "finish" {
            return Err(fault("finish"));
        }
        let r = &mut self.rows[pos];
        r.status = status.into();
        r.completed_at = done.cloned();
        r.last_materialized_at = Some(now.clone());
        Ok(())
    }
}
#[test]
fn deferred() {
    let mut h = Host::default();
    assert_eq!(handle(&mut h,Some(&Session{user:"u",active_org:Some("o"),permissions:&["tasks:edit:own"]}),"POST","/fhir/v1/task-schedule/organisation/o/template-instance/i/$apply",&json!({"resourceType":"Parameters","parameter":[{"name":"deferUntil","valueDateTime":"2027"}]}),&"2026".parse().unwrap()).0,200);
    assert_eq!(h.rows[0].status, "DRAFT");
    assert!(h.compare("").is_empty());
    assert_eq!(h.rows[0].status, "COMPLETED");
    assert_eq!(h.rows[0].completed_at, Some(clock()));
    assert_eq!(h.tasks.len(), 1);
    assert_eq!(
        (
            RUN.queue,
            RUN.repeat,
            RUN.job,
            RUN.every_ms,
            RUN.remove_on_complete,
            RUN.retain_failures
        ),
        (
            "task-schedule",
            "task-schedule-repeat",
            "run",
            60000,
            true,
            50
        )
    );
}
#[test]
fn order() {
    let mut h = Host::default();
    for name in [
        "late", "second", "first", "future", "paused", "none", "empty", "missing", "done",
    ] {
        let mut r = row(name);
        match name {
            "late" => r.activated_at = Some(clock()),
            "future" => r.activated_at = Some("2028".parse().unwrap()),
            "paused" => r.status = "PAUSED".into(),
            "none" => r.activated_at = None,
            "empty" => r.materialized_seeds = json!([]),
            "missing" => r.materialized_seeds = V::Null,
            "done" => {
                r.materialized_seeds = json!([null]);
                r.generated_task_ids = json!(["old"])
            }
            _ => (),
        }
        h.rows.push(r)
    }
    assert!(h.compare("").is_empty());
    assert_eq!(h.tasks, ["id-first", "id-second", "id-late"]);
    assert_eq!(h.rows[0].status, "ACTIVE");
    assert_eq!(h.rows[0].completed_at, None);
}
#[test]
fn normalize() {
    let mut h = Host::default();
    let mut r = row("a");
    let mut v = seed("sort");
    for(k,val)in json!({"source":"CUSTOM","audience":"PARENT_TASK","assignedBy":"z","description":4,"medication":{},"syncWithCalendar":false,"attachments":[],"other":1,"recurrence":{"type":"DAILY","isMaster":"yes","endDate":"2028","cronExpression":"x"},"reminder":{"enabled":1,"offsetMinutes":3,"scheduledNotificationId":"n"}}).as_object().unwrap(){v[k]=val.clone()}
    let mut b = seed("file");
    b["source"] = json!("YC_LIBRARY");
    b["recurrence"] = json!({"type":"bad","isMaster":false});
    b["reminder"] = json!({"enabled":[]});
    r.materialized_seeds = json!([v, b]);
    r.generated_task_ids = json!([" "]);
    h.rows.push(r);
    assert!(h.compare("").is_empty());
    let a = &h.trace[0][1];
    assert_eq!(a["dueAt"], "2026-01-02T00:00:00.000Z");
    assert_eq!(a["recurrence"]["isMaster"], true);
    assert_eq!(a["recurrence"]["endDate"], "2028-01-01T00:00:00.000Z");
    assert_eq!(h.trace[2][1]["recurrence"]["type"], "ONCE");
    assert_eq!(h.trace[2][1]["reminder"]["offsetMinutes"], 0);
    assert_eq!(h.trace[0][2], false);
}
#[test]
fn resume() {
    let mut h = Host::default();
    let mut r = row("a");
    r.materialized_seeds = json!([seed("a"), seed("skip"), seed("fail"), seed("b")]);
    h.rows = vec![r, row("other")];
    assert_eq!(h.compare("fail"), ["a:fail"]);
    assert_eq!(h.rows[0].metadata, json!({"tag":5,"skippedSeeds":1}));
    assert_eq!(h.tasks, ["id-a", "id-other"]);
    assert!(h.compare("").is_empty());
    assert_eq!(h.tasks, ["id-a", "id-other", "id-fail", "id-b"]);
    assert_eq!(
        h.rows[0].generated_task_ids,
        json!(["id-a", "id-fail", "id-b"])
    );
}
#[test]
fn rollback() {
    let mut h = Host::default();
    h.rows.push(row("a"));
    assert_eq!(h.compare("save"), ["a:save"]);
    assert!(h.tasks.is_empty());
    assert!(h.rows[0].generated_task_ids.is_null());
    h.rows[0].template_kind = "TASK_TEMPLATE".into();
    h.rows[0].status = "DRAFT".into();
    assert_eq!(h.compare("finish"), ["a:finish"]);
    assert!(h.compare("").is_empty());
    assert_eq!(h.trace.len(), 1);
    assert_eq!(h.tasks, ["id-a"]);
    assert_eq!(h.rows[0].status, "DRAFT");
}
#[test]
fn guards() {
    let mut h = Host::default();
    let mut r = row("bad");
    r.materialized_seeds = json!([seed("a"), null]);
    h.rows.push(r);
    assert_eq!(h.compare(""), ["bad:Invalid schedule seed payload"]);
    assert!(h.tasks.is_empty());
    h.rows.clear();
    let mut foreign = row("foreign");
    foreign.organisation_id = "else".into();
    h.rows.push(foreign);
    for (name, key, value) in [
        ("org", "organisationId", json!("other")),
        ("date", "dueAt", json!("bad")),
        ("who", "assignedTo", V::Null),
    ] {
        let mut r = row(name);
        r.materialized_seeds[0][key] = value;
        h.rows.push(r)
    }
    let mut r = row("fraction");
    r.metadata["skippedSeeds"] = json!(0.5);
    h.rows.push(r);
    let mut r = row("skip");
    r.metadata = json!("bad");
    h.rows.push(r);
    let mut r = row("dup");
    r.materialized_seeds = json!([seed("dup"), seed("dup")]);
    h.rows.push(r);
    h.rows.push(row(" "));
    assert_eq!(h.tick().len(), 7);
    assert_eq!(h.tasks, ["id-dup"]);
    assert!(run(&mut h, " ", &clock()).is_err());
    h.fail = "scan".into();
    assert!(run(&mut h, "o", &clock()).is_err());
}

fn linked() -> Host {
    let mut old = row("new");
    old.template_kind = "TASK_TEMPLATE".into();
    old.status = "COMPLETED".into();
    old.generated_task_ids = json!(["prior"]);
    Host {
        rows: vec![old],
        ..Host::default()
    }
}

fn request(h: &mut Host, action: &str, body: &V) -> (u16, V) {
    handle(
        h,
        Some(&Session {
            user: "u",
            active_org: Some("o"),
            permissions: &["tasks:edit:own"],
        }),
        "POST",
        &format!("/fhir/v1/task-schedule/organisation/o/template-instance/i/${action}"),
        body,
        &"2026".parse().unwrap(),
    )
}

#[test]
fn linked_generation_survives_retry() {
    for action in ["apply", "regenerate"] {
        let mut h = linked();
        let body = json!({"resourceType":"Parameters","parameter":[{"name":"force","valueBoolean":action=="apply"},{"name":"notify","valueBoolean":true},{"name":"deferUntil","valueDateTime":"Fri, 01 Jan 2027 00:00:00 GMT"}]});
        let (status, response) = request(&mut h, action, &body);
        assert_eq!(status, 200);
        assert_eq!(response["status"], "draft");
        assert_eq!(h.trace, [json!(["cancel", "o", "new", "prior", "u"])]);
        assert_eq!(h.rows[0].activated_at, Some(clock()));
        let seed = h.rows[0].materialized_seeds[0].clone();
        assert_eq!(seed["appointmentId"], "a");
        assert_eq!(seed["patientId"], "p");
        assert_eq!(seed["assignedTo"], "team");
        assert_eq!(seed["dueAt"], "2024-02-28T23:30:00.123Z");
        let draft = json!(h.rows);
        h.fail = "save".into();
        assert_eq!(h.tick(), ["new:save"]);
        assert!(h.tasks.is_empty());
        assert_eq!(json!(h.rows), draft);
        h.fail.clear();
        h.trace.clear();
        assert!(h.tick().is_empty());
        assert_eq!(h.trace[0], json!(["create", seed, false]));
        assert_eq!(h.rows[0].generated_task_ids, json!(["id-sort"]));
        assert_eq!(h.rows[0].status, "COMPLETED");
        assert!(h.tick().is_empty());
        assert_eq!(h.tasks, ["id-sort"]);
    }
}

#[test]
fn immediate_apply_respects_existing_generation() {
    for force in [false, true] {
        let mut h = linked();
        let body = json!({"resourceType":"Parameters","parameter":[{"name":"force","valueBoolean":force},{"name":"notify","valueBoolean":true}]});
        let (status, response) = request(&mut h, "apply", &body);
        assert_eq!(status, 200);
        if force {
            assert_eq!(
                h.trace[1],
                json!(["create", h.rows[0].materialized_seeds[0], true])
            );
            assert_eq!(
                response["output"][0]["valueReference"]["reference"],
                "Task/id-sort"
            );
        } else {
            assert!(h.trace.is_empty());
            assert_eq!(
                response["output"][0]["valueReference"]["reference"],
                "Task/prior"
            );
        }
        assert!(h.tick().is_empty());
        assert_eq!(h.tasks.len(), usize::from(force));
    }
}
