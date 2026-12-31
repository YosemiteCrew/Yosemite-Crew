//! Single-attempt changes for the current account.
use super::super::{
    ChangeHost, Origin, Reschedule, array, coalesce, json, map_appointment, space, truthy,
};
use super::{Access, Collection, CollectionHost, Error, Session, V, Visits, field};
use std::sync::{Arc, Weak};
use yc_shared::companion::Date;

/// Current account's display fields only. Never include authentication data.
pub struct Directory<'a> {
    pub companions: &'a [V],
    pub employees: &'a [V],
    pub user: &'a V,
}

/// Date objects are serialized as canonical UTC timestamps.
pub struct AppointmentModel(pub V);
pub struct Fhir(pub V);
pub struct BookingPost {
    pub origin: Origin,
    body: V,
}
impl BookingPost {
    pub const PATH: &'static str = "/fhir/v1/appointment/mobile";
    pub fn body(&self) -> &V {
        &self.body
    }
}

/// Inert display data only. The host must strip secrets and actionable links
/// from the decoded response before handing it to the collection.
#[derive(Default)]
pub struct DisplayMetadata {
    pub invoice: V,
    pub intent: V,
}

pub trait BookingHost: CollectionHost + ChangeHost {
    /// False permanently once this account binding is revoked or replaced.
    /// Report token expiry separately through fresh_access.
    fn current(&self) -> bool;
    fn directory(&self) -> Directory<'_>;
    /// Resolve a zone-free clock reading using the device calendar and its
    /// rules for skipped or repeated local times. No device means no instant.
    fn resolve_local(&self, _wall_time: &str) -> Option<Date> {
        None
    }
    fn parse_ms(&self, instant: &str) -> Option<i64> {
        Date::parse_with_local(instant, &|wall| self.resolve_local(wall)).map(|d| d.unix_ms())
    }
    fn iso(&self, ms: i64) -> Option<String> {
        Date::from_unix_ms(ms).map(|d| d.as_iso().to_owned())
    }
    /// Booking dates have already been normalized to UTC by the host calendar.
    fn to_fhir(&self, model: AppointmentModel) -> Result<Fhir, Error> {
        let now: Date = self.now_iso().parse().map_err(|_| Error::Malformed)?;
        let current = || now.clone();
        let clock = yc_shared::appointment::AppointmentClock::utc(&current);
        super::super::fhir::booking(model.0, &clock).map(Fhir)
    }
    /// For both POST and PATCH atomically check cancellation and the bound
    /// session before sending. Use trusted authenticated origins only.
    /// No redirects, retries or logging. Return sanitized decoded JSON.
    fn post_once(&self, request: BookingPost) -> Result<V, Error>;
    /// Pure projection of sanitized response metadata for display.
    fn invoice_display(&self, value: &V) -> Result<DisplayMetadata, Error>;
}

/// Create takes the mobile booking fields only. Pass no session data.
pub enum Change<'a> {
    Create(&'a V),
    Reschedule(&'a str, Reschedule<'a>),
    Cancel(&'a str),
}

enum Target {
    Companion(String),
    Appointment(String),
}
pub struct PendingChange<'a> {
    epoch: Weak<()>,
    change: Change<'a>,
}
pub struct Changed {
    pub appointment: V,
    pub display: DisplayMetadata,
}
pub struct ChangeResult {
    epoch: Weak<()>,
    target: Target,
    result: Result<Changed, String>,
}

fn model(p: &V, d: Directory<'_>, start: String, end: String, minutes: i64) -> V {
    let c = d
        .companions
        .iter()
        .find(|c| c["id"] == p["companionId"])
        .unwrap_or(&V::Null);
    let id = field(p, "employeeId").trim_matches(space);
    let u = d.user;
    let parent = coalesce(&u["parentId"], &u["id"]);
    let name = ["firstName", "lastName"]
        .iter()
        .map(|k| field(u, k))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut name = name.trim_matches(space);
    if name.is_empty() {
        name = field(u, "email");
    }
    let mut letters = field(c, "category").chars();
    let mut species = String::new();
    if let Some(first) = letters.next() {
        species.extend(first.to_uppercase());
        species.push_str(letters.as_str());
    }
    let mut patient = json!({
        "id":p["companionId"],"name":field(c,"name"),"species":species,
        "parent":{"id":parent.as_str().unwrap_or_default(),"name":name}
    });
    if let Some(b) = c["breed"].get("breedName") {
        patient["breed"] = b.clone();
    }
    let mut m = json!({
        "organisationId":p["businessId"],"patient":patient,"companion":patient,
        "appointmentType":{
            "id":coalesce(&p["productItemId"],&p["serviceId"]),
            "name":p["serviceName"],
            "speciality":{
                "id":coalesce(&p["specialityId"],&p["specialityName"]).as_str().unwrap_or_default(),
                "name":coalesce(&p["specialityName"],&p["specialityId"]).as_str().unwrap_or_default()
            }
        },
        "appointmentDate":start,"startTime":start,"timeSlot":p["startTime"],
        "durationMinutes":minutes,"endTime":end,
        "status":"REQUESTED","isEmergency":p["emergency"].as_bool().unwrap_or_default(),"concern":field(p,"concern")
    });
    if !id.is_empty() {
        let mut lead = field(p, "employeeName").trim_matches(space);
        if lead.is_empty()
            && let Some(emp) = d.employees.iter().find(|e| e["id"] == id)
        {
            lead = field(emp, "name").trim_matches(space);
        }
        m["lead"] = json!({"id":id,"name":lead});
    }
    if !p["appointmentKinds"][0].is_null() {
        m["appointmentKind"] = p["appointmentKinds"][0].clone();
    }
    if let Some(files) = p["attachments"].as_array() {
        m["attachments"] = V::Array(
            files
                .iter()
                .filter(|a| truthy(&a["key"]))
                .map(|a| {
                    let mut file = json!({"key":a["key"],"name":coalesce(&a["name"],&a["key"])});
                    if !a["contentType"].is_null() {
                        file["contentType"] = a["contentType"].clone();
                    }
                    file
                })
                .collect(),
        );
    }
    m
}

fn prepare(host: &impl BookingHost, p: &V) -> Option<V> {
    let parse = |key: &str| host.parse_ms(&format!("{}T{}:00Z", field(p, "date"), field(p, key)));
    let start = match p["startTimeUtc"].as_str() {
        Some(s) => host.parse_ms(s)?,
        None => parse("startTime")?,
    };
    let end = if truthy(&p["endTimeUtc"]) {
        host.parse_ms(field(p, "endTimeUtc"))?
    } else if truthy(&p["endTime"]) {
        parse("endTime")?
    } else {
        start.checked_add(900_000)?
    };
    // A span across the full Date range can exceed exact integer precision
    // in JavaScript. Match its subtraction and division before rounding.
    let minutes = ((end as f64 - start as f64) / 60_000.0).round().max(1.0) as i64;
    Some(model(
        p,
        host.directory(),
        host.iso(start)?,
        host.iso(end)?,
        minutes,
    ))
}

impl DisplayMetadata {
    fn resolve(&mut self, raw: &V) {
        if self.intent.is_null() && truthy(raw) {
            let currency = coalesce(&raw["currency"], &self.invoice["currency"]);
            self.intent = json!({"currency":currency.as_str().unwrap_or("USD")});
            if let Some(id) = raw
                .get("paymentIntentId")
                .filter(|v| !v.is_null())
                .or_else(|| raw.get("id"))
            {
                self.intent["paymentIntentId"] = id.clone();
            }
            if let Some(amount) = raw.get("amount") {
                self.intent["amount"] = amount.clone();
            }
        }
        if self.intent.is_null() {
            self.intent = self.invoice["paymentIntent"].clone();
        }
    }
    fn store(&self, rows: &mut Vec<V>, id: &str) {
        let key = &self.intent["paymentIntentId"];
        let mut row = self.invoice.clone();
        if row.is_null() {
            if !truthy(&self.intent) {
                return;
            }
            let amount = coalesce(&self.intent["amount"], &V::from(0)).clone();
            row = json!({"id":key.as_str().map_or_else(||format!("pending-{id}"),str::to_owned),
                "appointmentId":id,"items":[],"subtotal":amount,"total":amount,
                "currency":self.intent["currency"].as_str().unwrap_or("USD"),"status":"AWAITING_PAYMENT"});
        }
        if row["invoiceNumber"].is_null() {
            row["invoiceNumber"] = coalesce(&row["id"], key).clone();
        }
        row["paymentIntent"] = self.intent.clone();
        if let Some(old) = rows
            .iter_mut()
            .find(|r| r["id"] == row["id"] || (truthy(key) && r["id"] == *key))
        {
            *old = row;
        } else {
            rows.push(row);
        }
    }
}

fn live(h: &impl BookingHost) -> bool {
    h.current() && !h.cancelled()
}

impl<H: BookingHost> Visits<'_, H> {
    fn book_appointment(&self, m: V, p: &V) -> Result<Changed, Error> {
        let parent = truthy(&m["patient"]["parent"]["id"]);
        let Fhir(mut body) = self.host.to_fhir(AppointmentModel(m))?;
        if !body.is_object() {
            return Err(Error::Malformed);
        }
        for (k, v) in [("start", "startTimeUtc"), ("end", "endTimeUtc")] {
            if truthy(&p[v]) {
                body[k] = p[v].clone();
            }
        }
        if !parent {
            let mut participants = array(&body["participant"]).to_vec();
            participants.retain(|v| !field(&v["actor"], "reference").starts_with("RelatedPerson/"));
            body["participant"] = V::Array(participants);
        }
        let origin = self.resolve_origin(self.host.pms_origin().unwrap_or(self.origin));
        if !live(self.host) {
            return Err(Error::Cancelled);
        }
        let data = self.host.post_once(BookingPost { origin, body })?;
        if !live(self.host) {
            return Err(Error::Cancelled);
        }
        let resp = coalesce(&data["data"], &data);
        let appointment = map_appointment(self.host, coalesce(&resp["appointment"], resp))?;
        let mut display = self.host.invoice_display(&resp["invoice"])?;
        if !display.invoice.is_null() && !display.invoice.is_object() {
            return Err(Error::Malformed);
        }
        display.resolve(&resp["paymentIntent"]);
        Ok(Changed {
            appointment,
            display,
        })
    }
}

impl ChangeResult {
    /// Check the submitted selection before a reply enters the visit list.
    pub(crate) fn checked(mut self, accepts: impl FnOnce(&V) -> bool) -> Self {
        if let Ok(value) = &self.result
            && !accepts(&value.appointment)
        {
            self.result = Err("Unable to confirm appointment".into());
        }
        self
    }
}

impl<'a, H: BookingHost> Collection<'a, H> {
    pub(crate) fn booking_host(&self) -> &'a H {
        self.visits.host
    }

    pub fn display_rows(&self) -> &[V] {
        &self.display
    }
    pub fn begin_change<'b>(&mut self, change: Change<'b>) -> PendingChange<'b> {
        if matches!(change, Change::Create(_)) {
            self.loading = true;
            self.error = None;
        }
        PendingChange {
            epoch: Arc::downgrade(&self.epoch),
            change,
        }
    }
    fn valid(&self, epoch: &Weak<()>, target: &Target) -> bool {
        epoch.ptr_eq(&Arc::downgrade(&self.epoch))
            && live(self.visits.host)
            && match target {
                Target::Companion(id) => !self.removed.contains(id),
                Target::Appointment(id) => !self.removed_ids.contains(id),
            }
    }
    /// Consume the ticket even when the outcome of the request is unknown.
    pub fn send_change(&self, ticket: PendingChange<'_>) -> ChangeResult {
        let PendingChange { epoch, change } = ticket;
        let (target, fallback) = match &change {
            Change::Create(p) => (
                Target::Companion(field(p, "companionId").into()),
                "Unable to create appointment",
            ),
            Change::Reschedule(id, _) => (
                Target::Appointment((*id).into()),
                "Unable to reschedule appointment",
            ),
            Change::Cancel(id) => (
                Target::Appointment((*id).into()),
                "Unable to cancel appointment",
            ),
        };
        let result = self.execute(&epoch, &target, change, fallback);
        ChangeResult {
            epoch,
            target,
            result,
        }
    }
    fn execute(
        &self,
        epoch: &Weak<()>,
        target: &Target,
        change: Change<'_>,
        fallback: &str,
    ) -> Result<Changed, String> {
        let h = self.visits.host;
        if !self.valid(epoch, target) {
            return Err("Aborted".into());
        }
        let access = if self.visits.session == Session::Absent {
            Access::Missing
        } else {
            h.fresh_access()
        };
        match access {
            _ if !self.valid(epoch, target) => return Err("Aborted".into()),
            Access::Missing => return Err("Missing access token. Please sign in again.".into()),
            Access::Expired => return Err("Your session expired. Please sign in again.".into()),
            Access::Unavailable => return Err(fallback.into()),
            Access::Active => {}
        }
        let changed = |appointment| Changed {
            appointment,
            display: DisplayMetadata::default(),
        };
        match change {
            Change::Create(p) => self
                .visits
                .book_appointment(prepare(h, p).ok_or("Invalid time value")?, p),
            Change::Reschedule(id, r) => self.visits.reschedule_appointment(id, r).map(changed),
            Change::Cancel(id) => self.visits.cancel_appointment(id).map(|mut row| {
                if row["status"].is_null() {
                    row["status"] = json!("CANCELLED");
                }
                changed(row)
            }),
        }
        .map_err(|e| match e {
            Error::Cancelled => "Aborted".into(),
            other => h
                .message(other)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| fallback.into()),
        })
    }
    pub fn finish_change(&mut self, done: ChangeResult) -> Result<Changed, String> {
        if !done.epoch.ptr_eq(&Arc::downgrade(&self.epoch)) {
            return Err("Aborted".into());
        }
        let create = matches!(done.target, Target::Companion(_));
        if create {
            self.loading = false;
        }
        if !self.valid(&done.epoch, &done.target) {
            return Err("Aborted".into());
        }
        let value = done.result.inspect_err(|e| {
            if create {
                self.error = Some(e.clone());
            }
        })?;
        let row = &value.appointment;
        if !self.allowed(row) {
            return Err("Aborted".into());
        }
        if create {
            let companion = field(row, "companionId");
            self.loads.entry(companion.into()).or_default().hydrated = true;
            value.display.store(&mut self.display, field(row, "id"));
        }
        self.merge(row.clone());
        Ok(value)
    }
}
