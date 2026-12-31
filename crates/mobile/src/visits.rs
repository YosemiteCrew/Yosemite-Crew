//! Appointment discovery and changes. The host binds the API origin and session, never a response URL.
use serde_json::{Value as V, json};
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Android,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Configured,
    Localhost,
    Loopback,
    AnyLocal,
    /// Android emulator alias for the development host.
    Emulator,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Session {
    Present,
    Absent,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    SessionRequired,
    InvalidId,
    Cancelled,
    Network,
    Http(u16),
    Malformed,
}

pub enum Method<'a> {
    Get,
    PostSlots {
        service_id: &'a str,
        organisation_id: &'a str,
        date: &'a str,
    },
}

pub struct Request<'a> {
    pub origin: Origin,
    pub path: String,
    pub session: Session,
    pub method: Method<'a>,
}

impl Request<'_> {
    pub fn body(&self) -> Option<V> {
        match self.method {
            Method::Get => None,
            Method::PostSlots {
                service_id,
                organisation_id,
                date,
            } => Some(json!({
                "serviceId":service_id, "organisationId":organisation_id, "date":date
            })),
        }
    }
}

/// Selected fields from a successful shared appointment conversion.
#[derive(Default)]
pub struct Converted {
    pub companion_id: Option<String>,
    pub species: Option<String>,
    pub breed: Option<String>,
    pub encounter_id: Option<String>,
    pub service_id: Option<String>,
    pub service_name: Option<String>,
    pub speciality_id: Option<String>,
    pub lead_id: Option<String>,
    pub lead_name: Option<String>,
    pub profile_url: Option<String>,
    pub concern: Option<String>,
    pub emergency: Option<bool>,
    pub attachments: Vec<Attachment>,
}

#[derive(Default)]
pub struct Attachment {
    pub key: Option<String>,
    pub name: Option<String>,
    pub content_type: Option<String>,
}

pub struct FhirAppointment<'a>(pub &'a V);
pub enum ConversionError {
    Unavailable,
    Cancelled,
}
pub enum Media<'a> {
    Key(&'a str),
    Candidate(&'a str),
}

pub struct LocalTime {
    pub date: String,
    pub hhmm: String,
}

/// Device calendar in the active time zone. Invalid inputs return None.
/// UTC slot clocks follow Date.UTC component defaults and rollover rules.
pub trait Calendar {
    fn in_device_time(&self, instant: &str) -> Option<LocalTime>;
    fn utc_slot(&self, date: &str, time: &str) -> Option<String>;
    fn now_iso(&self) -> String;
}

pub trait Host: Calendar {
    /// Return the decoded response body. Check cancellation during transport.
    /// Attach the current session only for Present, and never follow redirects.
    fn read(&self, request: Request<'_>) -> Result<V, Error>;
    /// Local conversion only. A failed conversion falls back to the resource.
    fn convert(&self, resource: FhirAppointment<'_>) -> Result<Converted, ConversionError> {
        fhir::read(resource, &self.now_iso())
    }
    /// Resolve approved display references locally. Reject untrusted locations.
    fn media(&self, source: Media<'_>) -> Option<String>;
}

pub struct Visits<'a, H> {
    pub host: &'a H,
    pub platform: Platform,
    pub origin: Origin,
    pub session: Session,
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char)
        } else {
            write!(out, "%{b:02X}").unwrap();
        }
    }
    out
}

impl<H: Host> Visits<'_, H> {
    fn resolve_origin(&self, origin: Origin) -> Origin {
        match (self.platform, origin) {
            (Platform::Android, Origin::Localhost | Origin::Loopback | Origin::AnyLocal) => {
                Origin::Emulator
            }
            _ => origin,
        }
    }

    fn send(&self, path: String, method: Method<'_>) -> Result<V, Error> {
        self.host.read(Request {
            origin: self.resolve_origin(self.origin),
            path,
            session: self.session,
            method,
        })
    }

    fn authenticated_segment(&self, id: &str) -> Result<String, Error> {
        if self.session == Session::Absent {
            return Err(Error::SessionRequired);
        }
        if matches!(id, "." | "..") {
            return Err(Error::InvalidId);
        }
        Ok(encode(id))
    }

    fn get(&self, prefix: &str, id: &str) -> Result<V, Error> {
        let segment = self.authenticated_segment(id)?;
        self.send(
            format!("/fhir/v1/appointment/mobile/{prefix}{segment}"),
            Method::Get,
        )
    }

    /// Only the data array is a collection, even for an otherwise valid bare array.
    pub fn list_appointments(&self, companion_id: &str) -> Result<Vec<V>, Error> {
        let body = self.get("companion/", companion_id)?;
        array(&body["data"])
            .iter()
            .map(|item| map_appointment(self.host, item))
            .collect()
    }

    pub fn get_appointment(&self, id: &str) -> Result<V, Error> {
        let body = self.get("", id)?;
        self.appointment_response(&body)
    }

    fn appointment_response(&self, body: &V) -> Result<V, Error> {
        let mut item = coalesce(&body["data"], body);
        while item["resourceType"] != "Appointment" && !truthy(&item["id"]) && !truthy(&item["_id"])
        {
            let Some(inner) = ["appointment", "data"]
                .iter()
                .map(|k| &item[*k])
                .find(|v| truthy(v))
            else {
                break;
            };
            item = inner;
        }
        map_appointment(self.host, item)
    }

    /// Keep window metadata and order intact until the caller selects a date.
    pub fn fetch_bookable_slots(
        &self,
        service_id: &str,
        organisation_id: &str,
        date: &str,
    ) -> Result<V, Error> {
        let body = self.send(
            "/fhir/v1/service/bookable-slots".into(),
            Method::PostSlots {
                service_id,
                organisation_id,
                date,
            },
        )?;
        let data = coalesce(&body["data"], &body);
        Ok(json!({"date":coalesce(&data["date"],&json!(date)), "windows":array(&data["windows"])}))
    }
}

fn coalesce<'a>(a: &'a V, b: &'a V) -> &'a V {
    if a.is_null() { b } else { a }
}
fn truthy(v: &V) -> bool {
    !v.is_null() && v != false && v != "" && v.as_f64() != Some(0.0)
}
fn array(v: &V) -> &[V] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}
fn text(v: &V) -> Option<&str> {
    v.as_str()
        .map(|s| s.trim_matches(space))
        .filter(|s| !s.is_empty())
}
fn valid(s: &str) -> bool {
    !s.is_empty() && !s.eq_ignore_ascii_case("undefined") && !s.eq_ignore_ascii_case("null")
}
fn actor_id(p: &V) -> Option<&str> {
    p["actor"]["reference"]
        .as_str()?
        .split('/')
        .nth(1)
        .map(|s| s.trim_matches(space))
        .filter(|s| valid(s))
}
fn actor_name(p: &V) -> Option<&str> {
    text(&p["actor"]["display"])
}
fn extension<'a>(v: &'a V, key: &str) -> &'a V {
    let url = format!("https://yosemitecrew.com/fhir/StructureDefinition/{key}");
    array(&v["extension"])
        .iter()
        .find(|e| e["url"] == url)
        .unwrap_or(&V::Null)
}
fn practitioner(people: &[V]) -> &V {
    let mut candidates = people.iter().filter(|p| {
        p["actor"]["reference"]
            .as_str()
            .is_some_and(|r| r.starts_with("Practitioner/"))
    });
    let best = candidates
        .clone()
        .find(|p| {
            array(&p["type"]).iter().any(|t| {
                array(&t["coding"]).iter().any(|c| {
                    c["code"]
                        .as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case("PPRF"))
                })
            })
        })
        .or_else(|| candidates.clone().next())
        .unwrap_or(&V::Null);
    let usable = |p: &V| actor_id(p).is_some() || actor_name(p).is_some();
    if usable(best) {
        best
    } else {
        candidates.find(|p| usable(p)).unwrap_or(best)
    }
}

fn avatar(host: &impl Host, p: &V, c: &Converted, lead: &V, name: Option<&str>) -> Option<String> {
    let field = &extension(p, "lead-profile-url")["valueString"];
    let keys = [
        "profileUrl",
        "profileImageUrl",
        "profileImage",
        "profilePictureUrl",
        "profilePicture",
        "avatar",
        "imageUrl",
        "imageURL",
        "photo",
    ];
    let values = [
        (field.as_str(), actor_name(p)),
        (c.profile_url.as_deref(), name),
    ];
    for (candidate, display) in values
        .into_iter()
        .chain(keys.map(|k| (lead[k].as_str(), name)))
    {
        let Some(url) = candidate
            .map(|s| s.trim_matches(space))
            .filter(|s| valid(s))
        else {
            continue;
        };
        let suffix = if url.contains("ui-avatars.com/api/?name=") && url.ends_with('=') {
            encode(display.unwrap_or_default().trim_matches(space))
        } else {
            String::new()
        };
        if let Some(value) = host.media(Media::Candidate(&format!("{url}{suffix}"))) {
            return Some(value);
        }
    }
    None
}

fn files(host: &impl Host, r: &V, c: &Converted) -> Vec<V> {
    let mut groups = Vec::<V>::new();
    let mut counts = std::collections::HashMap::new();
    for e in array(&extension(r, "appointment-attachments")["extension"]) {
        let key = e["url"].as_str().unwrap_or_default();
        let index = counts.entry(key).or_insert(0usize);
        if *index == groups.len() {
            groups.push(json!({}));
        }
        let value = coalesce(&e["valueString"], coalesce(&e["valueUrl"], &e["value"]));
        groups[*index][key] = coalesce(value, &json!("")).clone();
        *index += 1;
    }
    if groups.is_empty() {
        for file in &c.attachments {
            groups.push(json!({"key":file.key,"name":file.name,"contentType":file.content_type}));
        }
    }
    groups.iter().enumerate().map(|(i,f)|{
        let key=f["key"].as_str();
        let url=["url","valueUrl"].iter().filter_map(|k|f[*k].as_str().filter(|s|!s.is_empty()))
            .find_map(|s|host.media(Media::Candidate(s)))
            .or_else(||key.filter(|s|!s.is_empty()).and_then(|k|host.media(Media::Key(k))));
        let mut item=json!({
            "id":key.filter(|s|!s.is_empty()).map_or_else(||format!("attachment-{i}"),String::from),
            "name":f["name"].as_str().filter(|s|!s.is_empty()).map_or_else(||format!("Attachment {}",i+1),String::from),
            "url":url,"type":f["contentType"]
        });
        if key.is_some(){item["key"]=f["key"].clone();}
        item
    }).collect()
}

fn address(v: &V) -> String {
    let lines = v["line"]
        .as_array()
        .map_or_else(|| std::slice::from_ref(&v["addressLine"]), Vec::as_slice);
    lines
        .iter()
        .chain(["city", "state", "postalCode", "country"].map(|k| &v[k]))
        .filter_map(V::as_str)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

fn map_appointment(host: &impl Host, incoming: &V) -> Result<V, Error> {
    let r = coalesce(&incoming["appointment"], incoming);
    let org = coalesce(&incoming["organisation"], &incoming["organization"]);
    let lead = coalesce(&r["lead"], &incoming["lead"]);
    let c = match host.convert(FhirAppointment(r)) {
        Ok(c) => c,
        Err(ConversionError::Unavailable) => Converted::default(),
        Err(ConversionError::Cancelled) => return Err(Error::Cancelled),
    };
    let people = array(&r["participant"]);
    let actor = |prefix: &str| {
        people
            .iter()
            .find(|p| {
                p["actor"]["reference"]
                    .as_str()
                    .is_some_and(|s| s.starts_with(prefix))
            })
            .unwrap_or(&V::Null)
    };
    let patient = actor("Patient/");
    let business = actor("Organization/");
    let p = practitioner(people);
    let role = &p["type"][0];
    let name = c
        .lead_name
        .as_deref()
        .or_else(|| actor_name(p))
        .or_else(|| text(&lead["name"]));
    let service = &r["serviceType"][0];
    let coding = &service["coding"][0];
    let spec = &r["speciality"][0];
    let specialty = &spec["coding"][0];
    let animal = |key: &str| {
        let url = format!("https://hl7.org/fhir/animal-{key}");
        array(&r["extension"])
            .iter()
            .find(|e| e["id"] == key || e["url"] == url)
            .and_then(|e| e["valueString"].as_str())
    };
    let payment = |key: &str| {
        let value = &extension(r, key)["valueString"];
        (!value.is_null()).then(|| {
            value
                .as_str()
                .map_or_else(|| value.to_string(), String::from)
                .to_uppercase()
        })
    };
    let local = |v: &V| {
        v.as_str()
            .filter(|s| !s.is_empty())
            .and_then(|s| host.in_device_time(s))
    };
    let start = local(&r["start"]);
    let stamp = |key: &str| {
        [&r[key], &r["meta"]["lastUpdated"], &r["start"]]
            .into_iter()
            .find(|v| !v.is_null())
            .cloned()
            .unwrap_or_else(|| json!(host.now_iso()))
    };
    let location = address(&r["location"]["address"]);
    let photo = coalesce(
        &org["imageURL"],
        coalesce(&org["imageUrl"], &org["logoUrl"]),
    );
    let status = match &r["status"] {
        V::Null => "",
        V::String(s) => s,
        _ => return Err(Error::Malformed),
    };
    let mut row = json!({
        "id":coalesce(&r["id"],coalesce(&r["_id"],&json!(""))),
        "companionId":c.companion_id.as_deref().or_else(||actor_id(patient)).unwrap_or_default(),
        "businessId":actor_id(business).unwrap_or_default(),
        "encounterId":coalesce(&json!(c.encounter_id),coalesce(&r["encounterId"],&incoming["encounterId"])),
        "serviceId":coalesce(&json!(c.service_id),&coding["code"]),
        "serviceName":coalesce(&json!(c.service_name),coalesce(&coding["display"],&service["text"])),
        "serviceCode":coding["code"],
        "specialityId":coalesce(&json!(c.speciality_id),&specialty["code"]),
        "employeeId":c.lead_id.as_deref().or_else(||actor_id(p)),
        "employeeName":name,"employeeAvatar":avatar(host,p,&c,lead,name),
        "employeeTitle":coalesce(&role["coding"][0]["display"],&role["text"]),
        "date":start.as_ref().map_or("",|t|&t.date),
        "time":start.as_ref().map_or("",|t|&t.hhmm),
        "endTime":local(&r["end"]).map(|t|t.hhmm),
        "start":r["start"],"end":r["end"],
        "type":coalesce(&specialty["display"],coalesce(&spec["text"],coalesce(&service["text"],&json!("General")))),
        "concern":r["description"].as_str().or(c.concern.as_deref()).unwrap_or_default(),
        "emergency":c.emergency.or_else(||extension(r,"appointment-is-emergency")["valueBoolean"].as_bool()).unwrap_or(false),
        "species":c.species.as_deref().or_else(||animal("species")),
        "breed":c.breed.as_deref().or_else(||animal("breed")),
        "uploadedFiles":files(host,r,&c),
        "status":resource_status(status),
        "paymentStatus":payment("appointment-payment-status"),
        "bookingPaymentStatus":payment("appointment-booking-payment-status"),
        "organisationName":actor_name(business).or(org["name"].as_str()),
        "organisationAddress":if location.trim_matches(space).is_empty(){address(&org["address"])}else{location},
        "businessPhoto":photo.as_str().and_then(|s|host.media(Media::Candidate(s))),
        "createdAt":stamp("createdAt"),"updatedAt":stamp("updatedAt")
    });
    practices::visit_details(&mut row, r, org);
    Ok(row)
}

fn normalize(s: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in s.to_uppercase().chars() {
        if !space(c) {
            out.push(c)
        } else if !gap {
            out.push('_')
        }
        gap = space(c);
    }
    out
}

fn resource_status(raw: &str) -> String {
    let status = normalize(raw);
    match status.as_str() {
        "AWAITING_PAYMENT" | "NO_PAYMENT" | "PAID" | "UPCOMING" | "CHECKED_IN" | "IN_PROGRESS"
        | "CONFIRMED" | "COMPLETED" | "NO_SHOW" | "RESCHEDULED" | "SCHEDULED"
        | "PAYMENT_FAILED" => status,
        "ARRIVED" => "CHECKED_IN".into(),
        "CANCELED" | "CANCELLED" => "CANCELLED".into(),
        _ => "REQUESTED".into(),
    }
}

pub fn normalize_appointment_status_for_ui(status: &str) -> String {
    let value = normalize(status.trim_matches(space));
    if value.is_empty() {
        "REQUESTED".into()
    } else {
        value
    }
}

/// Theme keys are resolved by the caller.
pub struct DisplayStatus {
    pub label: &'static str,
    pub text_color: &'static str,
    pub background_color: &'static str,
    pub pending: bool,
    pub failed: bool,
    pub terminal: bool,
    pub actionable: bool,
}

pub fn display_status(status: &str, payment: &str, booking: &str) -> DisplayStatus {
    let norm = |s: &str| normalize(s.trim_matches(space));
    let s = norm(status);
    let s = s.as_str();
    let payment = norm(payment);
    let suppressed = matches!(s, "CANCELLED" | "REJECTED" | "DECLINED" | "NO_SHOW");
    let pending = !suppressed
        && (matches!(
            payment.as_str(),
            "UNPAID" | "PAYMENT_PENDING" | "AWAITING_PAYMENT"
        ) || matches!(s, "NO_PAYMENT" | "AWAITING_PAYMENT"));
    let failed = !suppressed
        && (s == "PAYMENT_FAILED"
            || matches!(
                payment.as_str(),
                "PAYMENT_FAILED" | "FAILED" | "FAILURE" | "DECLINED"
            ));
    let success = ("success", "successSurface");
    let error = ("dangerText", "errorSurface");
    let warning = ("warning", "warningSurface");
    let neutral = ("secondary", "primaryTint");
    let (label, (text_color, background_color)) = if failed {
        ("Payment failed", error)
    } else if pending {
        ("Payment pending", warning)
    } else if norm(booking) == "PAID" {
        ("Booking paid", success)
    } else {
        match s {
            "UPCOMING" => ("Upcoming", neutral),
            "CHECKED_IN" => ("Checked in", success),
            "IN_PROGRESS" => ("In progress", success),
            "REQUESTED" => ("Requested", ("blueText", "primaryTint")),
            "PAID" => ("Paid", success),
            "CONFIRMED" | "SCHEDULED" => ("Scheduled", success),
            "RESCHEDULED" => ("Rescheduled", warning),
            "COMPLETED" => ("Completed", success),
            "CANCELLED" => ("Cancelled", error),
            "NO_SHOW" => ("No show", error),
            _ if suppressed => ("Unknown", error),
            _ => ("Unknown", neutral),
        }
    };
    DisplayStatus {
        label,
        text_color,
        background_color,
        pending,
        failed,
        terminal: suppressed || s == "COMPLETED",
        actionable: matches!(
            s,
            "UPCOMING" | "CONFIRMED" | "SCHEDULED" | "RESCHEDULED" | "CHECKED_IN" | "IN_PROGRESS"
        ),
    }
}

fn clock(calendar: &impl Calendar, value: &str) -> Option<String> {
    if value.is_empty() {
        return None;
    }
    let s = value.trim_matches(space);
    let local = s
        .contains('T')
        .then(|| calendar.in_device_time(s))
        .flatten();
    let s = local.as_ref().map_or(s, |t| t.hhmm.as_str());
    if let Some((h, rest)) = s.split_once(':')
        && (1..=2).contains(&h.len())
        && h.bytes().all(|b| b.is_ascii_digit())
        && let Some(m) = rest.get(..2)
        && m.bytes().all(|b| b.is_ascii_digit())
    {
        let hour = h.parse::<u8>().ok()?;
        let suffix = rest[2..].trim_start_matches(space);
        let pm =
            suffix.eq_ignore_ascii_case("pm") || (!suffix.eq_ignore_ascii_case("am") && hour >= 12);
        return Some(format!(
            "{}:{m} {}",
            (hour + 11) % 12 + 1,
            if pm { "PM" } else { "AM" }
        ));
    }
    Some(s.to_owned())
}

pub fn format_slot_label(calendar: &impl Calendar, slot: &V, date: &str) -> String {
    let raw = slot["startTime"].as_str();
    let derive = |local: &str, utc: &str, base: Option<&str>| {
        if let Some(time) = slot[local].as_str() {
            return Some(time.to_owned());
        }
        slot[utc]
            .as_str()
            .or(base)
            .filter(|v| !v.is_empty() && !date.is_empty())
            .and_then(|time| calendar.utc_slot(date, time))
            .or_else(|| base.and_then(|s| clock(calendar, s)))
    };
    let start = derive("startTimeLocal", "startTimeUtc", raw);
    let end = derive(
        "endTimeLocal",
        "endTimeUtc",
        slot["endTime"].as_str().or(raw),
    );
    let Some(start) = start
        .as_deref()
        .and_then(|v| clock(calendar, v))
        .filter(|s| !s.is_empty())
    else {
        return String::new();
    };
    let end = end
        .as_deref()
        .and_then(|v| clock(calendar, v))
        .unwrap_or_else(|| start.clone());
    if end.is_empty() {
        start
    } else {
        format!("{start} - {end}")
    }
}

/// Ordered (ISO date, windows) entries for a single availability calendar.
pub type Schedule<'a> = &'a [(&'a str, &'a [V])];

fn available(slot: &V) -> bool {
    slot["isAvailable"] != false
}

pub fn future_availability_markers<'a>(days: Schedule<'a>, today: &str) -> Vec<&'a str> {
    days.iter()
        .filter_map(|&(date, slots)| (date >= today && slots.iter().any(available)).then_some(date))
        .collect()
}

/// Canonical YYYY-MM-DD keys sort in calendar order.
pub fn first_available_date<'a>(
    days: Schedule<'a>,
    today: &'a str,
    fallback: Option<&'a str>,
) -> &'a str {
    future_availability_markers(days, today)
        .into_iter()
        .min()
        .or(fallback)
        .unwrap_or(today)
}

fn windows<'a>(days: Schedule<'a>, date: &str) -> &'a [V] {
    days.iter()
        .find(|(d, _)| *d == date)
        .map_or(&[], |(_, slots)| *slots)
}

pub fn slots_for_date(
    calendar: &impl Calendar,
    days: Schedule<'_>,
    date: &str,
    today: &str,
) -> Vec<String> {
    if date < today {
        return vec![];
    }
    windows(days, date)
        .iter()
        .filter(|s| available(s))
        .map(|s| format_slot_label(calendar, s, date))
        .filter(|s| !s.trim_matches(space).is_empty())
        .collect()
}

pub fn parse_slot_label(label: &str) -> (Option<&str>, Option<&str>) {
    let mut parts = label.split('-').map(|s| s.trim_matches(space));
    let mut part = || parts.next().filter(|s| !s.is_empty());
    (part(), part())
}

pub fn find_slot_by_label<'a>(
    calendar: &impl Calendar,
    days: Schedule<'a>,
    date: &str,
    label: &str,
) -> Option<&'a V> {
    if label.is_empty() {
        return None;
    }
    let key = |s: &str| s.replace(space, "").to_lowercase();
    let target = key(label);
    windows(days, date)
        .iter()
        .find(|s| key(&format_slot_label(calendar, s, date)) == target)
}

mod practices;
pub use practices::*;

mod feedback;
pub use feedback::*;
pub mod fhir;

pub mod collection;

pub mod businesses;
