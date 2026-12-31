//! Discovery, availability and photo state for one account.
use super::{
    Error, Host, Nearby, Session, V, Visits, array, coalesce, json, space, state::Access, truthy,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Weak};

#[derive(Default)]
pub struct Search {
    pub nearby: Nearby,
    pub service_name: Option<String>,
    pub skip_location_lookup: bool,
}

#[derive(Default)]
pub struct Details {
    pub place_id: String,
    pub photo: Option<String>,
    pub phone: Option<String>,
    pub website: Option<String>,
}

/// Keep one account binding throughout a request. Validate cancellation and
/// optional session headers at dispatch. Never log inputs or follow redirects.
pub trait BusinessHost: Host {
    fn fresh_access(&self) -> Access;
    fn cancelled(&self) -> bool;
    /// Return latitude and longitude only if already authorized.
    fn position(&self) -> Option<(f64, f64)>;
    fn display_error(&self, error: Error) -> Option<String>;
    /// Use the same Date.UTC rollover and ISO fallback as Calendar::utc_slot.
    fn slot_iso(&self, date: &str, time: &str) -> Option<String>;
    /// Local WHATWG URL parsing only. Return hostname and pathname + search + hash.
    fn url_parts(&self, value: &str) -> Option<(String, String)>;
    /// Resolve opaque place IDs only. Return approved display references only.
    fn details(&self, place: &str) -> Result<Details, Error>;
    fn image(&self, place: &str) -> Result<Option<String>, Error>;
}

pub fn dummy_photo(host: &impl BusinessHost, value: &str) -> bool {
    let value = value.trim_matches(space);
    if value.is_empty() {
        return false;
    }
    let prefixed = format!("https://{value}");
    let direct = host.url_parts(value);
    let alternative = host.url_parts(&prefixed);
    if let Some((name, _)) = direct.as_ref().or(alternative.as_ref()) {
        let name = name.to_ascii_lowercase();
        if ["example.com", "placeholder.com"]
            .iter()
            .any(|base| name == *base || name.ends_with(&format!(".{base}")))
        {
            return true;
        }
    }
    let parsed = if value.starts_with("http") {
        direct
    } else {
        alternative
    };
    parsed
        .as_ref()
        .map_or(value, |(_, path)| path.as_str())
        .to_ascii_lowercase()
        .contains("placeholder")
}

pub fn needs_photo(host: &impl BusinessHost, photo: &str, fallback: &str, place: &str) -> bool {
    (photo.is_empty() || dummy_photo(host, photo)) && fallback.is_empty() && !place.is_empty()
}

fn string(v: &V) -> &str {
    v.as_str().unwrap_or_default()
}
fn merge(row: &mut V, update: &V) {
    if let (Some(row), Some(fields)) = (row.as_object_mut(), update.as_object()) {
        row.extend(fields.clone());
    }
}

fn dedupe(rows: &[V]) -> Vec<V> {
    let mut positions = BTreeMap::new();
    let mut out = vec![];
    for row in rows {
        let index = *positions.entry(string(&row["id"])).or_insert(out.len());
        if index == out.len() {
            out.push(row.clone());
        } else {
            merge(&mut out[index], row);
        }
    }
    out
}

/// Map iteration follows first insertion order. Duplicate keys select the last row.
pub struct Index<'a> {
    positions: BTreeMap<&'a str, usize>,
    values: Vec<&'a V>,
}
impl<'a> Index<'a> {
    fn new(rows: &'a [V]) -> Self {
        let mut positions = BTreeMap::new();
        let mut values = vec![];
        for row in rows {
            let i = *positions.entry(string(&row["id"])).or_insert(values.len());
            if i == values.len() {
                values.push(row)
            } else {
                values[i] = row
            }
        }
        Self { positions, values }
    }
    pub fn values(&self) -> &[&'a V] {
        &self.values
    }
    pub fn get(&self, id: &str) -> Option<&'a V> {
        self.positions.get(id).map(|i| self.values[*i])
    }
}
pub struct DataMaps<'a> {
    pub businesses: Index<'a>,
    pub employees: Index<'a>,
    pub services: Index<'a>,
}

#[derive(Default)]
pub struct Page {
    details_applied: BTreeSet<String>,
    pub businesses: Vec<V>,
    pub employees: Vec<V>,
    pub services: Vec<V>,
    pub packages: Vec<V>,
    pub availability: Vec<V>,
    pub loading: bool,
    pub error: Option<String>,
}
/// JSON cannot represent an own property whose value is undefined.
/// A JS host should define these additional keys when materializing each object.
pub enum ObjectRef<'a> {
    Discovery(&'a V),
    Window(&'a V),
    Business(&'a Page, &'a V),
}

impl ObjectRef<'_> {
    pub fn undefined_keys(self) -> Vec<&'static str> {
        let (object, keys): (_, &[&'static str]) = match self {
            Self::Discovery(value) => (value, &["meta"]),
            Self::Window(value) => (
                value,
                &[
                    "startTimeLocal",
                    "endTimeLocal",
                    "startTimeUtc",
                    "endTimeUtc",
                ],
            ),
            Self::Business(page, row) => {
                if !page.details_applied.contains(string(&row["id"])) {
                    return vec![];
                }
                (row, &["phone", "website"])
            }
        };
        keys.iter()
            .copied()
            .filter(|key| object.get(*key).is_none())
            .collect()
    }
}

impl Page {
    pub fn maps(&self) -> DataMaps<'_> {
        DataMaps {
            businesses: Index::new(&self.businesses),
            employees: Index::new(&self.employees),
            services: Index::new(&self.services),
        }
    }
    pub fn upsert(&mut self, row: V) {
        if let Some(old) = self.businesses.iter_mut().find(|r| r["id"] == row["id"]) {
            merge(old, &row)
        } else {
            self.businesses.push(row)
        }
    }
    pub fn category(&self, category: &str) -> impl Iterator<Item = &V> {
        self.businesses
            .iter()
            .filter(move |r| category.is_empty() || r["category"] == category)
    }
    pub fn service(&self, id: &str) -> Option<&V> {
        self.services
            .iter()
            .find(|r| !id.is_empty() && r["id"] == id)
    }
    pub fn availability_for(&self, business: &str, service: &str, employee: &str) -> Option<&V> {
        let rows = || {
            self.availability
                .iter()
                .filter(|r| r["businessId"] == business)
        };
        rows()
            .find(|r| !service.is_empty() && r["serviceId"] == service)
            .or_else(|| rows().find(|r| !employee.is_empty() && r["employeeId"] == employee))
            .or_else(|| rows().next())
    }
    fn slots(&mut self, host: &impl BusinessHost, payload: &V) {
        let business = &payload["businessId"];
        let service = &payload["serviceId"];
        let date = string(&payload["date"]);
        let windows: Vec<_> = array(&payload["windows"])
            .iter()
            .map(|w| normalize(host, date, w))
            .collect();
        let index = self
            .availability
            .iter()
            .position(|v| v["businessId"] == *business && v["serviceId"] == *service)
            .unwrap_or_else(|| {
                self.availability
                    .push(json!({"businessId":business,"serviceId":service,"slotsByDate":{}}));
                self.availability.len() - 1
            });
        self.availability[index]["slotsByDate"][date] = V::Array(windows);
    }
}

pub fn for_business<'a>(rows: &'a [V], id: &'a str) -> impl Iterator<Item = &'a V> {
    rows.iter().filter(move |r| r["businessId"] == id)
}

fn normalize(host: &impl BusinessHost, date: &str, w: &V) -> V {
    let mut out = w.as_object().cloned().unwrap_or_default();
    let start = &w["startTime"];
    let end = coalesce(&w["endTime"], start);
    for (key, source, base) in [
        ("startTime", coalesce(start, &w["start"]), start),
        (
            "endTime",
            coalesce(&w["endTime"], coalesce(&w["end"], start)),
            end,
        ),
    ] {
        let time = source.as_str().filter(|s| !s.is_empty());
        let local = time
            .and_then(|t| host.utc_slot(date, t))
            .or_else(|| base.as_str().map(str::to_owned));
        out.insert(key.into(), json!(local.as_deref().unwrap_or_default()));
        for (suffix, value) in [
            ("Local", local),
            ("Utc", time.and_then(|t| host.slot_iso(date, t))),
        ] {
            let field = format!("{key}{suffix}");
            if let Some(s) = value {
                out.insert(field, V::String(s));
            } else {
                out.remove(&field);
            }
        }
    }
    V::Object(out)
}

enum Query {
    Discover(Search),
    Slots {
        business: String,
        service: String,
        date: String,
    },
}
pub struct Pending<'a, H> {
    visits: Visits<'a, H>,
    epoch: Weak<()>,
    query: Query,
}
pub struct Completion {
    epoch: Weak<()>,
    discovery: bool,
    result: Result<V, String>,
}

impl<H: BusinessHost> Pending<'_, H> {
    fn execute(&mut self) -> Result<V, Error> {
        let host = self.visits.host;
        let check = || {
            if self.epoch.strong_count() == 0 || host.cancelled() {
                Err(Error::Cancelled)
            } else {
                Ok(())
            }
        };
        check()?;
        if host.fresh_access() != Access::Active {
            self.visits.session = Session::Absent;
        }
        check()?;
        match &self.query {
            Query::Discover(search) => {
                let Nearby {
                    mut lat,
                    mut lng,
                    page,
                    limit,
                } = search.nearby;
                if !search.skip_location_lookup
                    && (lat.is_none() || lng.is_none())
                    && let Some((x, y)) = host.position()
                {
                    lat = Some(x);
                    lng = Some(y);
                }
                check()?;
                let missing = lat.is_none() || lng.is_none();
                let mut data = self.visits.fetch_nearby_businesses(Nearby {
                    lat,
                    lng,
                    page: Some(if missing { 1.0 } else { page.unwrap_or(1.0) }),
                    limit: if missing { Some(10.0) } else { limit },
                })?;
                if let Some(name) = search.service_name.as_deref().filter(|s| !s.is_empty()) {
                    check()?;
                    let extra = self.visits.search_businesses_by_service(name, lat, lng)?;
                    for key in ["businesses", "services", "packages"] {
                        if let Some(rows) = data[key].as_array_mut() {
                            rows.extend_from_slice(array(&extra[key]));
                        }
                    }
                }
                Ok(data)
            }
            Query::Slots {
                business,
                service,
                date,
            } => {
                let mut result = self.visits.fetch_bookable_slots(service, business, date)?;
                result["businessId"] = json!(business);
                result["serviceId"] = json!(service);
                Ok(result)
            }
        }
    }
    pub fn read(mut self) -> Completion {
        let discovery = matches!(self.query, Query::Discover(_));
        let result = self.execute().map_err(|error| match error {
            Error::Cancelled => "Aborted".into(),
            other => self
                .visits
                .host
                .display_error(other)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if discovery {
                        "Failed to fetch businesses".into()
                    } else {
                        "Failed to fetch availability".into()
                    }
                }),
        });
        Completion {
            epoch: self.epoch,
            discovery,
            result,
        }
    }
}

pub struct Businesses<'a, H> {
    visits: Visits<'a, H>,
    epoch: Arc<()>,
    pub page: Page,
    photos: Photos,
}
impl<'a, H: BusinessHost> Businesses<'a, H> {
    pub fn new(visits: Visits<'a, H>) -> Self {
        Self {
            visits,
            epoch: Arc::new(()),
            page: Page::default(),
            photos: Photos::default(),
        }
    }
    pub fn reset(&mut self) {
        self.epoch = Arc::new(());
        self.page = Page::default();
        self.dispose_photos();
    }
    fn pending(&self, query: Query) -> Pending<'a, H> {
        Pending {
            visits: Visits {
                host: self.visits.host,
                origin: self.visits.origin,
                platform: self.visits.platform,
                session: self.visits.session,
            },
            epoch: Arc::downgrade(&self.epoch),
            query,
        }
    }
    pub fn discover(&mut self, search: Search) -> Pending<'a, H> {
        self.page.loading = true;
        self.page.error = None;
        self.pending(Query::Discover(search))
    }
    pub fn slots(&self, business: &str, service: &str, date: &str) -> Pending<'a, H> {
        self.pending(Query::Slots {
            business: business.into(),
            service: service.into(),
            date: date.into(),
        })
    }
    /// Return the original thunk payload, including nearby metadata and duplicate rows.
    pub fn finish(&mut self, c: Completion) -> Result<V, String> {
        if !c.epoch.ptr_eq(&Arc::downgrade(&self.epoch)) {
            return Err("Aborted".into());
        }
        let result = if self.visits.host.cancelled() {
            Err("Aborted".into())
        } else {
            c.result
        };
        if c.discovery {
            self.page.loading = false;
            match &result {
                Ok(data) => {
                    self.page.details_applied.clear();
                    self.page.businesses = dedupe(array(&data["businesses"]));
                    self.page.services = dedupe(array(&data["services"]));
                    self.page.packages = dedupe(array(&data["packages"]));
                }
                Err(message) => self.page.error = Some(message.clone()),
            }
        } else if let Ok(data) = &result {
            self.page.slots(self.visits.host, data);
        }
        result
    }
}

#[derive(Default)]
struct Photos {
    epoch: Arc<()>,
    requested: BTreeSet<String>,
    fallbacks: BTreeMap<String, String>,
}

pub struct PhotoRead<'a, H> {
    host: &'a H,
    epoch: Weak<()>,
    place: String,
    business: String,
    image: bool,
}
pub struct PhotoResult<'a, H> {
    request: PhotoRead<'a, H>,
    result: Result<Details, Error>,
}
impl<'a, H: BusinessHost> PhotoRead<'a, H> {
    pub fn read(self) -> PhotoResult<'a, H> {
        let result = if self.epoch.strong_count() == 0 || self.host.cancelled() {
            Err(Error::Cancelled)
        } else if self.image {
            self.host.image(&self.place).map(|photo| Details {
                photo,
                ..Details::default()
            })
        } else {
            self.host.details(&self.place)
        };
        PhotoResult {
            request: self,
            result,
        }
    }
}

impl<'a, H: BusinessHost> Businesses<'a, H> {
    pub fn dispose_photos(&mut self) {
        self.photos = Photos::default();
    }
    pub fn fallbacks(&self) -> &BTreeMap<String, String> {
        &self.photos.fallbacks
    }
    /// Replace local display references with an approved host selection.
    pub fn set_fallbacks(&mut self, values: BTreeMap<String, String>) {
        self.photos.fallbacks = values;
    }

    /// Also used for avatar errors. A failed place remains requested until disposal.
    pub fn request_photo(&mut self, place: &str, business: &str) -> Option<PhotoRead<'a, H>> {
        if place.is_empty() || !self.photos.requested.insert(place.into()) {
            return None;
        }
        Some(PhotoRead {
            host: self.visits.host,
            epoch: Arc::downgrade(&self.photos.epoch),
            place: place.into(),
            business: business.into(),
            image: false,
        })
    }

    pub fn photo_reads(&mut self, appointments: &[V]) -> Vec<PhotoRead<'a, H>> {
        let map = Index::new(&self.page.businesses);
        let mut targets = vec![];
        for row in appointments {
            let business = string(&row["businessId"]);
            let entry = map.get(business).unwrap_or(&V::Null);
            let place = string(coalesce(
                &entry["googlePlacesId"],
                &row["businessGooglePlacesId"],
            ));
            let photo = string(coalesce(&entry["photo"], &row["businessPhoto"]));
            if needs_photo(self.visits.host, photo, "", place) {
                targets.push((place.to_owned(), business));
            }
        }
        targets
            .into_iter()
            .filter_map(|(place, id)| self.request_photo(&place, id))
            .collect()
    }

    /// Apply the reducer before returning an optional second-stage image request.
    pub fn finish_photo(&mut self, reply: PhotoResult<'a, H>) -> Option<PhotoRead<'a, H>> {
        let mut job = reply.request;
        if !job.epoch.ptr_eq(&Arc::downgrade(&self.photos.epoch))
            || job.host.cancelled()
            || matches!(reply.result, Err(Error::Cancelled))
        {
            return None;
        }
        let details = reply.result.unwrap_or_default();
        let photo = details.photo.filter(|s| !s.is_empty());
        let replace = |row: &mut V, url: &str| {
            if !truthy(&row["photo"]) || dummy_photo(job.host, string(&row["photo"])) {
                row["photo"] = json!(url);
            }
        };
        if job.image {
            // The image action updates every placeholder in the selected page.
            let url = photo.as_deref()?;
            for row in &mut self.page.businesses {
                replace(row, url);
            }
        } else if !details.place_id.is_empty()
            && let Some(row) = self
                .page
                .businesses
                .iter_mut()
                .find(|r| r["googlePlacesId"] == details.place_id)
        {
            self.page
                .details_applied
                .insert(string(&row["id"]).to_owned());
            if let Some(url) = &photo {
                replace(row, url);
            }
            for (key, value) in [("phone", details.phone), ("website", details.website)] {
                if !truthy(&row[key])
                    && let Some(text) = value.filter(|s| !s.is_empty())
                {
                    row[key] = V::String(text);
                }
            }
        }
        if let Some(url) = photo {
            self.photos.fallbacks.insert(job.business, url);
        } else if !job.image {
            job.image = true;
            return Some(job);
        }
        None
    }
}
