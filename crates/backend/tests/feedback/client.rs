use super::{host, registration, request, setup, total};
use crate::fixture::Cluster;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::cell::Cell;
use yc_backend::availability_api::transport::session::SessionRequests;
use yc_mobile::visits::{
    Calendar, Error, FeedbackHost, FeedbackMethod, Host, LocalTime, Media, Origin, Platform,
    Request, Session, Visits,
    state::{Access, FeedbackSession, FeedbackState},
};

struct App {
    cluster: Cluster,
    runtime: tokio::runtime::Runtime,
    service: SessionRequests,
    calls: Cell<u32>,
}

impl App {
    fn visits(&self, session: Session) -> Visits<'_, Self> {
        Visits {
            host: self,
            session,
            origin: Origin::Configured,
            platform: Platform::Other,
        }
    }
}

impl Calendar for App {
    fn in_device_time(&self, _: &str) -> Option<LocalTime> {
        panic!("unexpected local clock conversion")
    }
    fn utc_slot(&self, _: &str, _: &str) -> Option<String> {
        panic!("unexpected booking slot")
    }
    fn now_iso(&self) -> String {
        panic!("unexpected clock read")
    }
}

impl Host for App {
    fn read(&self, _: Request<'_>) -> Result<Value, Error> {
        panic!("unexpected appointment read")
    }
    fn media(&self, _: Media<'_>) -> Option<String> {
        panic!("unexpected media")
    }
}

impl FeedbackSession for App {
    fn fresh_access(&self) -> Access {
        Access::Active
    }
    fn cancelled(&self) -> bool {
        false
    }
}

impl FeedbackHost for App {
    fn authenticated_feedback_once(
        &self,
        origin: Origin,
        path: &str,
        method: FeedbackMethod,
    ) -> Result<Option<Value>, Error> {
        assert!(origin == Origin::Configured);
        let suffix = path.strip_prefix("/v1/organisation-rating/").unwrap();
        let req = match method {
            FeedbackMethod::Get => request("GET", suffix, Value::Null),
            FeedbackMethod::Post(body) => request("POST", suffix, body),
            FeedbackMethod::Put(body) => request("PUT", suffix, body),
        };
        let db = Box::new(self.cluster.session(false));
        self.calls.set(self.calls.get() + 1);
        self.runtime.block_on(async {
            let response = self
                .service
                .serve_feedback(req, registration, move || Ok(db))
                .await
                .ok()
                .unwrap();
            let code = response.status();
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            if !code.is_success() {
                return Err(Error::Http(code.as_u16()));
            }
            Ok(Some(serde_json::from_slice(&bytes).unwrap()))
        })
    }
}

#[test]
fn family_edits_reach_the_visit_list_and_practice_summary_once() {
    let (cluster, mut db) = setup("");
    let app = App {
        cluster,
        runtime: tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
        service: host("pet_parent_mobile"),
        calls: Cell::new(0),
    };
    assert_eq!(
        app.visits(Session::Absent)
            .rate_organisation("alias", 4.0, ""),
        Err(Error::SessionRequired)
    );
    assert_eq!(app.calls.get(), 0);

    let visit = app.visits(Session::Present);
    let initial = visit.get_organisation_rating_status("alias").unwrap();
    assert_eq!(initial, json!({"isRated":true,"rating":null,"review":null}));
    visit.rate_organisation("alias", 5.0, "  exact  ").unwrap();
    let mut list = FeedbackState::new(app.visits(Session::Present));
    let practice = list.organisation(Some("alias")).unwrap();
    list.finish(practice.read());
    assert_eq!(
        list.organisations()["alias"],
        json!({"isRated":true,"rating":5,"review":"  exact  ","loading":false})
    );
    let before = visit.get_practitioner_feedback("visit").unwrap();
    assert_eq!(before["isRated"], false);
    visit
        .save_practitioner_feedback("visit", 4.0, "  kind  ")
        .unwrap();
    let ids = [Some("visit"), Some("visit")];
    let load = list.appointments(&ids, false).unwrap();
    assert!(list.appointments(&ids, true).is_none());
    list.finish(load.read());
    assert_eq!(
        list.practitioners()["visit"],
        json!({
            "isRated":true,"rating":4,"review":"kind","practitionerName":"Clinician",
            "loading":false,"loadError":false
        })
    );
    assert_eq!(
        visit.save_practitioner_feedback("future", 3.0, ""),
        Err(Error::Http(409))
    );
    assert_eq!(total(&mut db), (4, 1));

    visit
        .save_practitioner_feedback("visit", 5.0, "  ")
        .unwrap();
    let refresh = list.appointments(&ids, true).unwrap();
    list.finish(refresh.read());
    assert_eq!(list.practitioners()["visit"]["rating"], 5);
    assert_eq!(list.practitioners()["visit"]["review"], Value::Null);
    assert_eq!(total(&mut db), (4, 2));
    assert_eq!(app.calls.get(), 9);
}
