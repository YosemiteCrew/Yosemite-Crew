//! Open and refresh the document for the selected appointment form.
use super::{Account, Forms, Host, Query, V, entry, json, submission::Next, submission_id};

const STALE: &str = "Form is no longer current";
const FAILED: &str = "Unable to start signing";
type Result<T> = std::result::Result<T, &'static str>;

pub struct Scope<'a> {
    pub account: &'a Account,
    pub appointment: &'a str,
    pub submission: &'a str,
    pub pending: bool,
    pub row: &'a V,
}
/// Keep review tied to the selected form. Opening a document does not
/// complete it. Refresh the appointment to learn the result.
pub trait ReviewHost: Host {
    fn current(&self, s: Scope<'_>) -> bool;
    fn post(&self, s: Scope<'_>, path: &str, body: V) -> std::result::Result<V, &'static str>;
    fn trusted(&self, s: Scope<'_>, destination: &str) -> bool;
    fn launch_intent(&self, s: Scope<'_>, destination: &str) -> bool;
}
pub enum Start<'a> {
    After(Next),
    Selected {
        submission: &'a str,
        allow_sign: bool,
    },
}
pub enum Effect {
    Back,
    Review,
    Alert {
        title: &'static str,
        message: &'static str,
        back: bool,
    },
    Stay,
}
pub enum Action {
    Mount,
    Focus,
    Refresh,
    Reopen,
    Back,
}
#[derive(PartialEq)]
enum Phase {
    Closed,
    Ready,
    Failed,
    Opened,
}
/// Holds exclusive access until the route is dismissed. Dropping it discards
/// the destination. A new start requires another explicit user action.
pub struct Review<'a, H> {
    forms: &'a mut Forms,
    host: &'a H,
    query: Query,
    id: String,
    index: usize,
    destination: String,
    phase: Phase,
}
impl<H: ReviewHost> Review<'_, H> {
    fn scope(&self) -> Scope<'_> {
        Scope {
            account: &self.forms.account,
            appointment: &self.query.appointment_id,
            submission: &self.id,
            pending: self.forms.state.signing_status(&self.id),
            row: &self
                .forms
                .state
                .forms_for_appointment(&self.query.appointment_id)[self.index],
        }
    }
    fn guard(&mut self) -> Result<()> {
        if self.phase == Phase::Closed {
            return Err(STALE);
        }
        self.forms
            .validate(self.host)
            .inspect_err(|_| self.phase = Phase::Closed)?;
        let ok = self.host.current(self.scope());
        self.forms
            .validate(self.host)
            .inspect_err(|_| self.phase = Phase::Closed)?;
        if !ok {
            self.phase = Phase::Closed;
            return Err(STALE);
        }
        Ok(())
    }
}
impl Forms {
    pub fn start_review<'a, H: ReviewHost>(
        &'a mut self,
        h: &'a H,
        query: Query,
        start: Start<'_>,
    ) -> Result<(Effect, Option<Review<'a, H>>)> {
        self.validate(h)?;
        let (id, after) = match start {
            Start::After(Next::Back) => return Ok((Effect::Back, None)),
            Start::After(Next::RequestSigning { submission_id }) => (submission_id, true),
            Start::Selected {
                submission,
                allow_sign: true,
            } => (submission.to_owned(), false),
            _ => return Err(STALE),
        };
        let rows = self.state.forms_for_appointment(&query.appointment_id);
        let mut matches = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| submission_id(r) == Some(&id));
        let (index, row) = matches.next().ok_or(STALE)?;
        if matches.next().is_some()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            || row["canSign"] != true
            || row["signingRequired"] != true
            || row["status"] == "signed"
            || self.state.signing_status(&id)
        {
            return Err(STALE);
        }
        let mut r = Review {
            forms: self,
            host: h,
            query,
            id,
            index,
            destination: String::new(),
            phase: Phase::Ready,
        };
        r.guard()?;
        r.forms.state.error = None;
        r.busy(true);
        let response = h.post(
            r.scope(),
            &format!("/fhir/v1/form/mobile/form-submissions/{}/sign", r.id),
            json!({}),
        );
        r.busy(false);
        r.guard()?;
        let result = response.and_then(|v| r.accept(v));
        if result.is_err() {
            r.guard()?;
        }
        let (title, message) = match result {
            Ok(()) if !r.destination.is_empty() => return Ok((Effect::Review, Some(r))),
            Ok(()) if after => (
                "alerts.forms.signingNotStarted",
                "alerts.forms.signingNotStartedBody",
            ),
            Ok(()) => (
                "alerts.forms.signingStarted",
                "alerts.forms.signingStartedBody",
            ),
            Err(e) => {
                r.forms.state.error = Some(e);
                (
                    if after {
                        "alerts.forms.signingNotStarted"
                    } else {
                        "alerts.forms.signingFailed"
                    },
                    e,
                )
            }
        };
        Ok((
            Effect::Alert {
                title,
                message,
                back: after,
            },
            None,
        ))
    }
}
impl<H: ReviewHost> Review<'_, H> {
    fn busy(&mut self, value: bool) {
        self.forms
            .state
            .signing_by_submission
            .insert(self.id.clone(), value);
    }
    fn accept(&mut self, v: V) -> Result<()> {
        if !v.is_object() {
            return Err(FAILED);
        }
        let dest = match &v["signingUrl"] {
            V::Null => "",
            V::String(s) => s,
            _ => return Err(FAILED),
        };
        let mut row = self.scope().row.clone();
        let info = &mut row["submission"]["signing"];
        if info.is_null() {
            *info = json!({"required":true,"provider":"DOCUMENSO"})
        }
        if !info.is_object() {
            return Err(FAILED);
        }
        info["status"] = json!("IN_PROGRESS");
        match &v["documentId"] {
            V::String(s) if !s.is_empty() => info["documentId"] = json!(s),
            V::Number(n) => {
                let x = n.as_f64().ok_or(FAILED)?;
                info["documentId"] = json!(yc_shared::form_response::number(x));
            }
            V::Null | V::String(_) => (),
            _ => return Err(FAILED),
        }
        if !dest.is_empty() && !self.host.trusted(self.scope(), dest) {
            return Err(FAILED);
        }
        self.guard()?;
        self.destination = dest.into();
        self.replace(entry(row));
        Ok(())
    }
    fn replace(&mut self, row: V) {
        let key = &self.query.appointment_id;
        self.forms.state.loading.remove(key);
        self.forms.state.by_appointment.get_mut(key).unwrap()[self.index] = row;
    }
    fn refresh(&mut self) -> Result<bool> {
        let a = &self.forms.account;
        let mut staged = Forms::new(Account {
            id: a.id.clone(),
            epoch: a.epoch,
        });
        let pending = staged.begin(
            self.host,
            Query {
                appointment_id: self.query.appointment_id.clone(),
                service_id: self.query.service_id.clone(),
                species: self.query.species.clone(),
            },
        )?;
        let result = staged.fetch_appointment_forms(self.host, pending);
        self.guard()?;
        let rows = result?;
        let empty = rows.is_empty();
        let mut found = rows
            .into_iter()
            .filter(|r| submission_id(r) == Some(&self.id));
        if let Some(row) = found.next() {
            let prior = self.scope().row;
            if found.next().is_some()
                || row["form"]["_id"] != prior["form"]["_id"]
                || row["formVersion"] != prior["formVersion"]
            {
                self.phase = Phase::Closed;
                return Err(STALE);
            }
            let done = matches!(row["status"].as_str(), Some("signed" | "completed"));
            if !done && row["canSign"] != true {
                self.phase = Phase::Closed;
                return Err(STALE);
            }
            self.replace(row);
            return Ok(done);
        }
        if !empty {
            self.phase = Phase::Closed;
            return Err(STALE);
        }
        Ok(false)
    }
    pub fn act(&mut self, action: Action) -> Result<Effect> {
        self.guard()?;
        let done = match action {
            Action::Back => true,
            Action::Focus => {
                self.refresh()? || {
                    self.guard()?;
                    self.refresh()?
                }
            }
            Action::Refresh if self.phase == Phase::Opened => self.refresh()?,
            Action::Mount if self.phase == Phase::Ready => return self.open(),
            Action::Reopen if self.phase != Phase::Ready => return self.open(),
            _ => false,
        };
        if done {
            self.phase = Phase::Closed;
            Ok(Effect::Back)
        } else {
            Ok(Effect::Stay)
        }
    }
    fn open(&mut self) -> Result<Effect> {
        let trusted = self.host.trusted(self.scope(), &self.destination);
        self.guard()?;
        if !trusted {
            self.phase = Phase::Closed;
            return Err(STALE);
        }
        let opened = self.host.launch_intent(self.scope(), &self.destination);
        self.guard()?;
        self.phase = if opened { Phase::Opened } else { Phase::Failed };
        Ok(Effect::Stay)
    }
    pub fn view(&mut self) -> Result<V> {
        self.guard()?;
        let form = &self.scope().row["form"];
        let mut view = review_content(
            true,
            self.phase == Phase::Failed,
            self.phase == Phase::Opened,
            false,
        );
        view["name"] = json!(form["name"].as_str().unwrap_or("Sign form"));
        view["description"] = form["description"].clone();
        Ok(view)
    }
}
/// Presentation while a manual read is in flight or a destination is missing.
pub fn review_content(available: bool, failed: bool, opened: bool, refreshing: bool) -> V {
    let mut v = json!({"header":"Review & sign","back":true,"buttons":[]});
    if !available {
        v["message"] =
            json!("Signing link is not available yet. Please try again from the appointment.")
    } else if failed {
        v["message"] = json!(
            "We couldn't open the signing link automatically. Tap below to open it in your browser."
        );
        v["buttons"] = json!(["Open signing link"])
    } else if !opened && !refreshing {
        v["spinner"] = json!(true);
        v["message"] = json!(
            "We opened the signing link in your browser. Complete signing, then return here to refresh the status."
        )
    } else {
        v["message"] = json!(
            "Complete signing in your browser. When you come back, tap Refresh status to update this screen."
        );
        v["buttons"] = json!(["Refresh status", "Open signing link again"]);
        v["refreshDisabled"] = json!(refreshing);
        v["refreshLoading"] = json!(refreshing);
        v["footnote"] =
            json!("Once signed, a copy is saved to your Documents and shared with the clinic.")
    }
    v
}
