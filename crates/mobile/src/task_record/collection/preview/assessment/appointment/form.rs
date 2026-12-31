//! Controls for the appointment form opened after an observation.
use super::{AppointmentHost, Booking, Failure, Receipt, Selection, Value, Visits, json};
use crate::visits::{
    businesses::Page, first_available_date, format_slot_label, future_availability_markers,
    slots_for_date,
};
use yc_shared::{companion::Date, ecma_whitespace};

pub trait FormHost: AppointmentHost {
    fn page(&self) -> &Page;
}

pub const TITLE: &str = "Book an appointment";
pub const EMPTY: &str =
    "No future slots available. Please pick another date or contact the clinic.";
pub const ACTION: &str = "Book appointment";

pub struct Form<'a> {
    booking: Booking<'a>,
    today: String,
    date: String,
    slot: Option<(String, Value)>,
    pub concern: String,
    pub emergency_confirmed: bool,
    pub business_terms: bool,
    pub app_terms: bool,
}

pub struct View {
    pub business: Value,
    pub service: Value,
    pub appointment_type: String,
    pub date: String,
    pub dates: Vec<String>,
    pub slots: Vec<String>,
    pub selected: Option<String>,
    pub companion: String,
    pub agreements: [(&'static str, bool); 3],
    pub disabled: bool,
}

struct Options<'a> {
    business: &'a Value,
    service: &'a Value,
    days: Vec<(&'a str, &'a [Value])>,
}

fn badge(service: &Value) -> Option<String> {
    let price = service["basePrice"].as_f64().filter(|v| *v != 0.0)?;
    let symbol = if service["currency"]
        .as_str()
        .is_some_and(|v| v.eq_ignore_ascii_case("EUR"))
    {
        "€"
    } else {
        "$"
    };
    Some(format!("{symbol}{price}"))
}

fn day(value: &str) -> bool {
    value.len() == 10
        && value
            .parse::<Date>()
            .is_ok_and(|d| d.as_iso().starts_with(value))
}

impl Booking<'_> {
    fn options<'p>(&self, h: &'p impl FormHost) -> Result<Options<'p>, Failure> {
        let id = self.params["serviceId"].as_str().unwrap_or_default();
        let office = self.params["businessId"].as_str().unwrap_or_default();
        if !self.current(h) || !h.offers(office, id) {
            return Err(Failure::Unavailable);
        }
        let page = h.page();
        let service = page.service(id).unwrap_or(&Value::Null);
        if !service.is_null() && service["businessId"] != office {
            return Err(Failure::Unavailable);
        }
        let business = page
            .businesses
            .iter()
            .find(|b| b["id"] == office)
            .unwrap_or(&Value::Null);
        let days = page
            .availability_for(office, id, "")
            .filter(|row| row["serviceId"] == id)
            .and_then(|row| row["slotsByDate"].as_object())
            .into_iter()
            .flatten()
            .filter(|(d, _)| day(d))
            .filter_map(|(date, windows)| Some((date.as_str(), windows.as_array()?.as_slice())))
            .collect();
        Ok(Options {
            business,
            service,
            days,
        })
    }
}

impl<'a> Form<'a> {
    /// Capture the device-local calendar day once when the screen mounts.
    pub fn open(booking: Booking<'a>, h: &impl FormHost, today: &str) -> Result<Self, Failure> {
        if !day(today) {
            return Err(Failure::Slot);
        }
        let options = booking.options(h)?;
        let date = first_available_date(&options.days, today, None).to_owned();
        Ok(Self {
            booking,
            today: today.into(),
            date,
            slot: None,
            concern: String::new(),
            emergency_confirmed: false,
            business_terms: false,
            app_terms: false,
        })
    }

    /// Request slots on mount and whenever the chosen date changes.
    pub fn query(&self) -> Value {
        let p = &self.booking.params;
        json!({"businessId":p["businessId"],"serviceId":p["serviceId"],"date":self.date})
    }
    pub fn choose_date(&mut self, date: &str) -> Result<(), Failure> {
        if !day(date) || date < self.today.as_str() {
            return Err(Failure::Slot);
        }
        self.date = date.into();
        self.slot = None;
        Ok(())
    }
    pub fn choose_slot(&mut self, h: &impl FormHost, label: &str) -> Result<(), Failure> {
        let options = self.booking.options(h)?;
        let mut matches = options
            .days
            .iter()
            .filter(|(day, _)| *day == self.date)
            .flat_map(|(_, windows)| windows.iter())
            .filter(|s| {
                s["isAvailable"] != false
                    && !label.is_empty()
                    && format_slot_label(h, s, &self.date) == label
            });
        let selected = matches.next().ok_or(Failure::Slot)?;
        if matches.next().is_some() {
            return Err(Failure::Slot);
        }
        self.slot = Some((label.into(), selected.clone()));
        Ok(())
    }

    pub fn view(&self, h: &impl FormHost, loading: bool) -> Result<View, Failure> {
        let options = self.booking.options(h)?;
        let p = &self.booking.params;
        let s = options.service;
        let title = s["name"]
            .as_str()
            .or_else(|| p["serviceName"].as_str())
            .unwrap_or("Observational Tool");
        let service = if title.trim_matches(ecma_whitespace).is_empty() {
            Value::Null
        } else {
            json!({"title":title,"subtitlePrimary":s["description"].as_str().unwrap_or("Observational tool assessment"),
                "badgeText":badge(s),"showAvatar":false,"interactive":false})
        };
        let clinic = options.business;
        let business = json!({"title":clinic["name"].as_str().unwrap_or_default(),"subtitlePrimary":clinic["address"],
        "subtitleSecondary":clinic["description"],"image":clinic["photo"]});
        let dates = future_availability_markers(&options.days, &self.today)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let slots = slots_for_date(h, &options.days, &self.date, &self.today);
        Ok(View {
            service,
            business,
            date: self.date.clone(),
            dates,
            slots,
            selected: self.slot.as_ref().map(|(name, _)| name.clone()),
            appointment_type: p["serviceSpecialty"]
                .as_str()
                .unwrap_or("Observational Tool")
                .into(),
            companion: self.booking.companion().into(),
            agreements: [
                ("emergency-optional", self.emergency_confirmed),
                ("business-terms", self.business_terms),
                ("app-terms", self.app_terms),
            ],
            disabled: loading || self.booking.dispatched,
        })
    }

    pub fn validation(&self, view: &View) -> Option<String> {
        let mut missing = Vec::new();
        if self.slot.is_none() {
            missing.push("time slot")
        }
        if view.service.is_null() {
            missing.push("service")
        }
        if !self.business_terms || !self.app_terms {
            missing.push("agreements")
        }
        (!missing.is_empty()).then(|| format!("Please select {} to continue.", missing.join(", ")))
    }

    /// Use the displayed window, including its staff and times, so a refresh
    /// cannot silently move an appointment to a different slot.
    pub async fn book<H: FormHost>(
        &mut self,
        visits: &mut Visits<'_, H>,
        selected_companion: &str,
        uploads: &[&str],
    ) -> Result<Receipt, Failure> {
        let view = self.view(visits.booking_host(), visits.loading)?;
        if view.disabled || view.service.is_null() {
            return Err(Failure::Unavailable);
        }
        let (_, window) = self.slot.as_ref().ok_or(Failure::Slot)?;
        self.booking
            .schedule(
                visits,
                &Selection {
                    companion: selected_companion,
                    date: &self.date,
                    window,
                    business_terms: self.business_terms,
                    app_terms: self.app_terms,
                    emergency: false,
                    concern: &self.concern,
                    uploads,
                },
            )
            .await
    }
}
