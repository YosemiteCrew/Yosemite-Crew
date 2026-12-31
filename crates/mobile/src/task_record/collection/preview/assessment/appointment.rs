//! Book a visit for a submitted observation, then attach the submission to it.
pub mod form;
use super::{Booking, Collection, Link, RefCell, Submit, Value, json, task_key};
use crate::visits::collection::{
    Collection as Visits,
    booking::{BookingHost, Change, Changed},
};
use std::{ptr, rc::Rc};

/// Live catalogue and availability for one practice, service and day.
pub struct Offer<'a> {
    /// Optional display details. The selected practice must still offer the
    /// exact service and slot independently of the display cache.
    pub service: Option<&'a Value>,
    pub windows: &'a [Value],
}

pub trait AppointmentHost: BookingHost + Submit {
    fn tasks(&self) -> &RefCell<Collection>;
    /// Only return current, bookable windows for the requested day.
    fn offer(&self, practice: &str, service: &str, date: &str) -> Option<Offer<'_>>;
    /// Return the confirmed upload for this account and companion.
    fn upload(&self, companion: &str, key: &str) -> Option<&Value>;
}

pub struct Selection<'a> {
    pub companion: &'a str,
    pub date: &'a str,
    pub window: &'a Value,
    pub business_terms: bool,
    pub app_terms: bool,
    pub emergency: bool,
    pub concern: &'a str,
    pub uploads: &'a [&'a str],
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Unavailable,
    Agreements,
    Slot,
    Attachment,
    Unconfirmed(String),
}

pub struct Receipt {
    pub visit: Changed,
    pub linked: bool,
}
impl Receipt {
    /// Display the appointment even when the observation link was not confirmed.
    pub fn invoice_params(&self) -> Value {
        let v = &self.visit;
        json!({"appointmentId":v.appointment["id"],"companionId":v.appointment["companionId"],
        "invoice":v.display.invoice,"paymentIntent":v.display.intent})
    }
}

fn attachment(host: &impl AppointmentHost, companion: &str, key: &str) -> Result<Value, Failure> {
    let file = host
        .upload(companion, key)
        .filter(|v| !key.is_empty() && v["key"] == key)
        .ok_or(Failure::Attachment)?;
    let name = file["name"]
        .as_str()
        .filter(|s| !s.is_empty() && !s.starts_with("rn_image_picker_lib_temp"))
        .unwrap_or_else(|| key.rsplit('/').next().unwrap_or_default());
    Ok(json!({"key":key,"name":name,"contentType":file["type"]}))
}

impl Booking<'_> {
    fn live(&self, h: &impl AppointmentHost) -> bool {
        ptr::eq(self.target.tasks, h.tasks())
            && Rc::ptr_eq(&self.target.owner, &h.tasks().borrow().owner)
            && h.current()
            && !h.cancelled()
    }

    fn current(&self, h: &impl AppointmentHost) -> bool {
        self.live(h) && Link::read(&self.target).as_ref() == Some(&self.link)
    }

    fn window<'b>(
        h: &impl AppointmentHost,
        s: &Selection,
        slots: &'b [Value],
    ) -> Result<&'b Value, Failure> {
        let mut matches = slots.iter().filter(|slot| {
            slot["startTimeUtc"] == s.window["startTimeUtc"]
                && slot["endTimeUtc"] == s.window["endTimeUtc"]
        });
        let slot = matches.next().ok_or(Failure::Slot)?;
        if matches.next().is_some() || slot != s.window || slot["isAvailable"] == false {
            return Err(Failure::Slot);
        }
        let instant = |key: &str| {
            slot[key]
                .as_str()
                .and_then(|v| h.parse_ms(v))
                .ok_or(Failure::Slot)
        };
        if instant("startTimeUtc")? >= instant("endTimeUtc")? {
            return Err(Failure::Slot);
        }
        Ok(slot)
    }

    fn request(&self, h: &impl AppointmentHost, s: &Selection) -> Result<Value, Failure> {
        if self.dispatched || self.companion() != s.companion || !self.current(h) {
            return Err(Failure::Unavailable);
        }
        if !s.business_terms || !s.app_terms {
            return Err(Failure::Agreements);
        }
        let p = &self.params;
        let business = p["businessId"].as_str().unwrap_or_default();
        let id = p["serviceId"].as_str().unwrap_or_default();
        let offer = h
            .offer(business, id, s.date)
            .filter(|offer| {
                h.offers(business, id)
                    && offer
                        .service
                        .is_none_or(|v| v["id"] == id && v["businessId"] == business)
            })
            .ok_or(Failure::Unavailable)?;
        let slot = Self::window(h, s, offer.windows)?;
        let service = offer.service.unwrap_or(&Value::Null);
        let vet = slot["vetIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find(|id| !id.is_empty())
            .or_else(|| service["defaultEmployeeId"].as_str());
        let name = vet
            .and_then(|id| h.directory().employees.iter().find(|e| e["id"] == id))
            .map(|e| &e["name"]);
        let files = s
            .uploads
            .iter()
            .map(|key| attachment(h, s.companion, key))
            .collect::<Result<Vec<_>, _>>()?;
        let specialty = service["specialityId"]
            .as_str()
            .or_else(|| p["serviceSpecialtyId"].as_str());
        let service_name = service["name"]
            .as_str()
            .or_else(|| p["serviceName"].as_str())
            .map(|name| name.trim_matches(yc_shared::ecma_whitespace))
            .filter(|name| !name.is_empty())
            .ok_or(Failure::Unavailable)?;
        let mut body = json!({
            "companionId":s.companion,"businessId":business,"serviceId":id,
            "productItemId":service["productItemId"],"serviceName":service_name,
            "specialityId":specialty,"specialityName":p["serviceSpecialty"],
            "date":s.date,"startTime":slot["startTimeLocal"],"endTime":slot["endTimeLocal"],
            "startTimeUtc":slot["startTimeUtc"],"endTimeUtc":slot["endTimeUtc"],
            "employeeId":vet,"employeeName":name,"concern":s.concern,"emergency":s.emergency,
            "attachments":files
        });
        if let Some(kinds) = service.get("appointmentKinds") {
            body["appointmentKinds"] = kinds.clone();
        }
        Ok(body)
    }

    async fn link(&self, h: &impl AppointmentHost, id: &Value) -> bool {
        let submission = &self.params["otContext"]["submissionId"];
        let key = submission.as_str().unwrap_or_default();
        let path = format!("/v1/observation-tools/mobile/submissions/{key}/link-appointment");
        h.post(&path, json!({"appointmentId":id}))
            .await
            .is_ok_and(|reply| {
                reply["id"] == *submission
                    && reply["taskId"] == self.target.task
                    && reply["evaluationAppointmentId"] == *id
            })
    }

    /// Only local validation errors can be edited and resubmitted. After
    /// dispatch, reconcile with the visit list before any further booking.
    pub async fn schedule<H: AppointmentHost>(
        &mut self,
        visits: &mut Visits<'_, H>,
        selection: &Selection<'_>,
    ) -> Result<Receipt, Failure> {
        let h = visits.booking_host();
        let body = self.request(h, selection)?;
        if !self.current(h) {
            return Err(Failure::Unavailable);
        }
        self.dispatched = true;
        let pending = visits.begin_change(Change::Create(&body));
        let result = visits.send_change(pending).checked(|row| {
            self.live(h)
                && row["id"].as_str().is_some_and(task_key)
                && row["companionId"] == self.companion()
                && row["businessId"] == body["businessId"]
                && (row["serviceId"] == body["serviceId"]
                    || (!body["productItemId"].is_null()
                        && row["serviceId"] == body["productItemId"]))
        });
        let visit = visits.finish_change(result).map_err(Failure::Unconfirmed)?;
        let linked = self.current(h) && self.link(h, &visit.appointment["id"]).await;
        if !self.live(h) {
            return Err(Failure::Unavailable);
        }
        Ok(Receipt { visit, linked })
    }
}
