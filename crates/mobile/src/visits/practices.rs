//! Practice discovery and authenticated appointment changes.
use super::{
    Error, Host, Media, Method, Origin, V, Visits, address, array, coalesce, json, truthy,
};
use std::fmt::Write;

#[derive(Default)]
pub struct Nearby {
    pub page: Option<f64>,
    pub lat: Option<f64>,
    pub lng: Option<f64>,
    pub limit: Option<f64>,
}

pub struct Reschedule<'a> {
    pub start_time: &'a str,
    pub end_time: &'a str,
    pub is_emergency: bool,
    pub concern: &'a str,
}

/// Constructed only by authenticated appointment operations.
pub struct AppointmentPatch<'a> {
    pub origin: Origin,
    segment: String,
    change: Option<Reschedule<'a>>,
}

impl AppointmentPatch<'_> {
    pub fn path(&self) -> String {
        let action = if self.change.is_some() {
            "reschedule"
        } else {
            "cancel"
        };
        format!("/fhir/v1/appointment/mobile/{}/{action}", self.segment)
    }

    /// Cancellation sends no body, including no JSON null.
    pub fn body(&self) -> Option<V> {
        self.change.as_ref().map(|change| {
            json!({
                "startTime": change.start_time,
                "endTime": change.end_time,
                "isEmergency": change.is_emergency,
                "concern": change.concern,
            })
        })
    }
}

/// A separate capability from read access. Only the trusted host can bind a session.
pub trait ChangeHost: Host {
    /// None selects the configured main API origin.
    fn pms_origin(&self) -> Option<Origin>;
    /// Require a current session, issue a single PATCH and return its decoded body.
    /// Never follow redirects, retry, or log request or response data.
    fn patch_once(&self, request: AppointmentPatch<'_>) -> Result<V, Error>;
}

impl<H: ChangeHost> Visits<'_, H> {
    fn change(&self, id: &str, change: Option<Reschedule<'_>>) -> Result<V, Error> {
        let segment = self.authenticated_segment(id)?;
        let origin = self.resolve_origin(self.host.pms_origin().unwrap_or(self.origin));
        let body = self.host.patch_once(AppointmentPatch {
            origin,
            segment,
            change,
        })?;
        self.appointment_response(&body)
    }

    pub fn reschedule_appointment(&self, id: &str, change: Reschedule<'_>) -> Result<V, Error> {
        self.change(id, Some(change))
    }

    pub fn cancel_appointment(&self, id: &str) -> Result<V, Error> {
        self.change(id, None)
    }
}

// URLSearchParams uses form encoding, including '+' for spaces and '%7E' for '~'.
fn parameter(path: &mut String, key: &str, value: &str) {
    path.push(if path.contains('?') { '&' } else { '?' });
    path.push_str(key);
    path.push('=');
    for b in value.bytes() {
        match b {
            b' ' => path.push('+'),
            b'*' | b'-' | b'.' | b'_' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' => {
                path.push(b as char)
            }
            _ => write!(path, "%{b:02X}").unwrap(),
        }
    }
}

fn numeric(path: &mut String, key: &str, value: Option<f64>) {
    let Some(n) = value else { return };
    let text = if n == 0.0 {
        "0".into()
    } else if n.is_infinite() {
        if n.is_sign_negative() {
            "-Infinity".into()
        } else {
            "Infinity".into()
        }
    } else if n.abs() >= 1e21 {
        format!("{n:e}").replace('e', "e+")
    } else if n.abs() < 1e-6 {
        format!("{n:e}")
    } else {
        n.to_string()
    };
    parameter(path, key, &text);
}

impl<H: Host> Visits<'_, H> {
    pub fn fetch_nearby_businesses(&self, q: Nearby) -> Result<V, Error> {
        let mut path = "/fhir/v1/organization/mobile/getNearby".to_owned();
        for (k, v) in [
            ("page", q.page),
            ("lat", q.lat),
            ("lng", q.lng),
            ("limit", q.limit),
        ] {
            numeric(&mut path, k, v)
        }
        self.discover(path, true)
    }

    pub fn search_businesses_by_service(
        &self,
        name: &str,
        lat: Option<f64>,
        lng: Option<f64>,
    ) -> Result<V, Error> {
        let mut path = "/fhir/v1/service/organisation/search".to_owned();
        parameter(&mut path, "serviceName", name);
        numeric(&mut path, "lat", lat);
        numeric(&mut path, "lng", lng);
        self.discover(path, false)
    }

    fn discover(&self, path: String, include_meta: bool) -> Result<V, Error> {
        let data = self.send(path, Method::Get)?;
        let rows = if data["data"].is_array() {
            &data["data"]
        } else {
            &data
        };
        let mut directory = Directory::default();
        for row in array(rows) {
            directory.add(self.host, row)?;
        }
        let mut result = json!({
            "businesses":directory.businesses,
            "services":directory.services,
            "packages":directory.packages,
        });
        if include_meta && let Some(meta) = data.get("meta") {
            result["meta"] = meta.clone();
        }
        Ok(result)
    }
}

#[derive(Default)]
struct Directory {
    businesses: Vec<V>,
    services: Vec<V>,
    packages: Vec<V>,
}

fn first<const N: usize>(values: [&V; N]) -> &V {
    values
        .into_iter()
        .find(|v| !v.is_null())
        .unwrap_or(&V::Null)
}

fn optional(object: &mut V, key: &str, value: &V) {
    if !value.is_null() {
        object[key] = value.clone()
    }
}

fn fields(out: &mut V, source: &V, keys: &[&str]) {
    for key in keys {
        if let Some(value) = source.get(*key) {
            out[*key] = value.clone()
        }
    }
}

fn category(org: &V) -> &'static str {
    let code = &org["type"][0]["coding"][0];
    let kind = first([
        &code["code"],
        &code["display"],
        &org["type"],
        &org["organisationType"],
        &org["typeCode"],
    ]);
    match kind.as_str().unwrap_or_default().to_uppercase().as_str() {
        "GROOMER" => "groomer",
        "BREEDER" => "breeder",
        "BOARDER" | "BOARDING" => "boarder",
        _ => "hospital",
    }
}

fn primary_address(org: &V) -> &V {
    if org["address"].is_array() {
        &org["address"][0]
    } else {
        &org["address"]
    }
}

fn coordinate<'a>(address: &'a V, key: &str, index: usize) -> Option<&'a V> {
    address
        .get(key)
        .filter(|v| !v.is_null())
        .or_else(|| address["location"]["coordinates"].get(index))
}

fn whole_number(value: &V) -> Option<V> {
    let number = if let Some(number) = value.as_f64() {
        number
    } else {
        let raw = super::text(value)?;
        let radix = match raw.as_bytes() {
            [b'0', b'x' | b'X', ..] => 16,
            [b'0', b'o' | b'O', ..] => 8,
            [b'0', b'b' | b'B', ..] => 2,
            _ => 0,
        };
        if radix == 0 {
            raw.parse::<f64>().ok()?
        } else {
            let digits = &raw[2..];
            if digits.is_empty() {
                return None;
            }
            digits.chars().try_fold(0.0, |acc, digit| {
                Some(acc * f64::from(radix) + f64::from(digit.to_digit(radix)?))
            })?
        }
    };
    if number < 0.0 || number.fract() != 0.0 {
        return None;
    }
    Some(if number < u64::MAX as f64 {
        V::from(number as u64)
    } else {
        V::from(number)
    })
}

fn arrival_settings(target: &mut V, org: &V) {
    const BASE: &str = "https://yosemitecrew.com/fhir/StructureDefinition/appointment-";
    let extensions = array(&org["extension"]);
    for (field, suffix) in [
        ("appointmentCheckInBufferMinutes", "buffer-minutes"),
        ("appointmentCheckInRadiusMeters", "radius-meters"),
    ] {
        let from_extension = || {
            ["checkin", "check-in"].into_iter().find_map(|prefix| {
                let url = format!("{BASE}{prefix}-{suffix}");
                let ext = extensions.iter().rfind(|item| item["url"] == url)?;
                whole_number(first([
                    &ext["valueInteger"],
                    &ext["valueDecimal"],
                    &ext["valueString"],
                ]))
            })
        };
        if let Some(number) = whole_number(&org[field]).or_else(from_extension) {
            target[field] = number;
        }
    }
}

pub(super) fn visit_details(row: &mut V, resource: &V, org: &V) {
    let address = coalesce(primary_address(org), &resource["location"]["address"]);
    row["businessLat"] = coordinate(address, "latitude", 1)
        .cloned()
        .unwrap_or_default();
    row["businessLng"] = coordinate(address, "longitude", 0)
        .cloned()
        .unwrap_or_default();
    row["businessGooglePlacesId"] = coalesce(&org["googlePlacesId"], &org["placeId"]).clone();
    row["invoiceId"] = resource["invoiceId"].clone();
    arrival_settings(row, org);
}

fn business(host: &impl Host, row: &V, org: &V, id: &V) -> V {
    let address_obj = primary_address(org);
    let distance = first([
        &row["distanceInMeters"],
        &row["distance"],
        &org["distanceInMeters"],
        &json!(0),
    ])
    .clone();
    let mut result = json!({
        "id":id, "name":coalesce(&org["name"],&json!("Business")),
        "category":category(org), "address":address(address_obj), "distanceMeters":distance,
        "googlePlacesId":first([&org["googlePlacesId"],&org["placeId"],&org["googlePlaceId"]])
    });
    if truthy(&distance) {
        let metres = distance
            .as_f64()
            .or_else(|| distance.as_str()?.trim().parse().ok());
        result["distanceMi"] = json!(metres.map(|n| n / 1609.344));
    }
    let rating = coalesce(&org["rating"], &row["rating"]);
    if rating.is_null() && distance.is_number() {
        result["rating"] = json!(0)
    } else {
        optional(&mut result, "rating", rating)
    }
    fields(&mut result, org, &["openHours", "email"]);
    let telecom = |system: &str| {
        array(&org["telecom"])
            .iter()
            .find(|t| t["system"] == system)
            .and_then(|t| t.get("value"))
    };
    optional(
        &mut result,
        "website",
        coalesce(telecom("url").unwrap_or(&V::Null), &org["website"]),
    );
    optional(&mut result, "description", &org["description"]);
    let phone = coalesce(&org["phoneNo"], &org["phone"]);
    if let Some(value) = (!phone.is_null())
        .then_some(phone)
        .or_else(|| telecom("phone"))
    {
        result["phone"] = value.clone()
    }
    for (field, key, i) in [("lat", "latitude", 1), ("lng", "longitude", 0)] {
        if let Some(value) = coordinate(address_obj, key, i) {
            result[field] = value.clone();
        }
    }
    arrival_settings(&mut result, org);
    let extension = array(&org["extension"])
        .iter()
        .find(|e| e["url"] == "https://example.org/fhir/StructureDefinition/organisation-image");
    let photo = first([
        &org["imageURL"],
        &org["imageUrl"],
        &org["logoUrl"],
        &org["photo"],
    ]);
    if let Some(url) = photo.as_str().or_else(|| extension?["valueUrl"].as_str())
        && let Some(value) = host.media(Media::Candidate(url))
    {
        result["photo"] = json!(value);
    }
    result
}

fn part(value: &V) -> String {
    match value {
        V::Null => "undefined".into(),
        V::String(s) => s.clone(),
        _ => value.to_string(),
    }
}

fn package_items(svc: &V) -> Vec<V> {
    let mut items = Vec::new();
    for item in array(&svc["packageItems"]) {
        let mut id = coalesce(&item["id"], &item["childProductItemId"]).clone();
        if id.is_null() {
            // Generated item IDs use the public package ID, even when only _id exists.
            let parent = match svc.get("id") {
                Some(V::Null) => "null".into(),
                value => part(value.unwrap_or(&V::Null)),
            };
            let order = part(coalesce(&item["sortOrder"], &json!(0)));
            id = json!(format!("{parent}-item-{order}"));
        }
        let mut result = json!({
            "id": id,
            "name": first([&item["childProductName"], &item["name"], &json!("Item")]),
            "price": first([&item["finalAmount"], &item["grossAmount"], &item["overridePrice"], &json!(0)])
        });
        optional(
            &mut result,
            "currency",
            coalesce(&item["currency"], &svc["currency"]),
        );
        items.push(result);
    }
    items
}

impl Directory {
    fn add(&mut self, host: &impl Host, row: &V) -> Result<(), Error> {
        let org = coalesce(&row["org"], row);
        let id = coalesce(&org["id"], &org["_id"]);
        let empty = json!("");
        let id = coalesce(id, &empty);
        let specs = first([
            &row["specialitiesWithServices"],
            &org["specialitiesWithServices"],
            &org["specialities"],
            &org["specialties"],
            &org["specialty"],
        ]);
        if !specs.is_null() && !specs.is_array() {
            return Err(Error::Malformed);
        }
        let mut names = Vec::new();
        for spec in array(specs) {
            let coding = &spec["coding"][0];
            let name = first([&spec["name"], &spec["text"], &coding["display"]]);
            let spec_id = first([&spec["_id"], &spec["id"], &coding["code"]]);
            if truthy(name) {
                names.push(name)
            }
            for svc in array(&spec["services"]) {
                self.offer(svc, id, spec_id, name)?;
            }
        }
        let mut entry = business(host, row, org, id);
        entry["specialties"] = json!(names);
        self.businesses.push(entry);
        Ok(())
    }

    fn offer(&mut self, svc: &V, business: &V, spec: &V, name: &V) -> Result<(), Error> {
        let package = svc["kind"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("package"));
        let (suffix, default_name) = if package {
            ("pkg", "Package")
        } else {
            ("service", "Service")
        };
        let mut id = coalesce(&svc["_id"], &svc["id"]).clone();
        if id.is_null() {
            let label = part(coalesce(&svc["name"], &json!(suffix)));
            id = json!(format!("{}-{}-{label}", part(business), part(spec)));
        }
        let mut entry = json!({
            "id":id,"businessId":business,"specialty":coalesce(name,&json!("")),
            "name":first([&svc["name"],&svc["display"],&json!(default_name)])
        });
        fields(&mut entry, svc, &["description", "currency"]);
        if svc["appointmentKinds"].is_array() {
            entry["appointmentKinds"] = svc["appointmentKinds"].clone();
        }
        if package {
            optional(&mut entry, "specialityId", spec);
            let items = package_items(svc);
            entry["totalPrice"] = if svc["cost"].is_null() {
                let sum = items
                    .iter()
                    .try_fold(0.0, |sum, item| item["price"].as_f64().map(|v| sum + v))
                    .ok_or(Error::Malformed)?;
                json!(sum)
            } else {
                svc["cost"].clone()
            };
            entry["items"] = V::Array(items);
            self.packages.push(entry);
        } else {
            entry["specialityId"] = spec.clone();
            entry["productItemId"] = svc["productItemId"].clone();
            optional(
                &mut entry,
                "basePrice",
                first([&svc["finalAmount"], &svc["cost"], &svc["price"]]),
            );
            self.services.push(entry);
        }
        Ok(())
    }
}
