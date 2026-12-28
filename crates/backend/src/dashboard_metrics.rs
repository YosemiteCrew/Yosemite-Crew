use serde::{Serialize, Serializer};
use serde_json::{Value, value::RawValue};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, PartialEq, Eq)]
pub struct Staff {
    pub actor: String,
    pub organisation_id: String,
    pub active: bool,
    pub analytics_view_any: bool,
    pub revision: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    AppointmentsTrend,
    AppointmentLeaders,
    InventoryTurnover,
    ProductTurnover,
}

impl Metric {
    pub(crate) fn route(path: &str) -> Option<(&str, Self)> {
        let path = path.strip_prefix("/v1/dashboard/")?;
        let path = path.strip_suffix('/').unwrap_or(path);
        let (area, rest) = path.split_once('/')?;
        let (org, suffix) = rest.split_once('/').unwrap_or((rest, ""));
        let metric = match (area, suffix) {
            ("appointments", "trend") => Self::AppointmentsTrend,
            ("appointment-leaders", "") if rest == org => Self::AppointmentLeaders,
            ("inventory", "turnover") => Self::InventoryTurnover,
            ("inventory", "products") => Self::ProductTurnover,
            _ => return None,
        };
        (!org.is_empty()).then_some((org, metric))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AppointmentQuery {
    Trend,
    CompletedLeads,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StockQuery {
    Inventory,
    Products,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub from_ms: i64,
    pub to_ms: i64,
}

impl Window {
    fn contains(self, ms: i64) -> bool {
        (self.from_ms..=self.to_ms).contains(&ms)
    }
}

#[derive(Clone)]
pub struct Appointment {
    pub organisation_id: String,
    pub start_ms: i64,
    pub status: String,
    pub lead: Value,
}

#[derive(Clone)]
pub struct Item {
    pub organisation_id: String,
    pub id: String,
    pub name: Option<String>,
    pub on_hand: Option<i32>,
}

#[derive(Clone)]
pub struct Movement {
    pub item_id: Option<String>,
    pub change: Option<i32>,
    pub created_ms: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct Unavailable;
pub type Read<T> = Result<T, Unavailable>;

/// Each read must use the same verified staff access and practice.
/// Returned rows retain their scope and timestamps so they can be checked before counting.
pub trait Store {
    fn staff(&self) -> Option<&Staff>;
    fn appointments(
        &mut self,
        staff: &Staff,
        period: Window,
        query: AppointmentQuery,
    ) -> Read<Vec<Appointment>>;
    fn items(&mut self, staff: &Staff, query: StockQuery) -> Read<Vec<Item>>;
    fn negative_movements(
        &mut self,
        staff: &Staff,
        period: Window,
        item_ids: &[&str],
        query: StockQuery,
    ) -> Read<Vec<Movement>>;
}

/// Local milliseconds use the same epoch as UTC, shifted by the offset at the given instant.
/// Resolve repeated times to the earlier occurrence and advance skipped times by the gap.
pub trait Zone {
    fn local_ms(&self, utc_ms: i64) -> Option<i64>;
    fn utc_ms(&self, local_ms: i64) -> Option<i64>;
}

pub struct Clock<'a> {
    pub now_ms: i64,
    pub zone: &'a dyn Zone,
}

pub struct Response {
    pub status: u16,
    pub body: String,
}

const DAY: i64 = 86_400_000;
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Date {
    year: i32,
    month: u8,
    day: u8,
}

fn january(year: i32) -> i64 {
    let y = i64::from(year) - 1;
    365 * y + y / 4 - y / 100 + y / 400 - 719_162
}

fn month_days(year: i32, month: u8) -> u8 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl Date {
    fn from_day(day: i64) -> Read<Self> {
        if !(january(1)..january(10_000)).contains(&day) {
            return Err(Unavailable);
        }
        let (mut year, mut stop) = (1, 10_000);
        while year + 1 < stop {
            let mid = (year + stop) / 2;
            if january(mid) <= day {
                year = mid;
            } else {
                stop = mid;
            }
        }
        let mut left = day - january(year);
        let mut month = 1;
        while left >= i64::from(month_days(year, month)) {
            left -= i64::from(month_days(year, month));
            month += 1;
        }
        Ok(Self {
            year,
            month,
            day: left as u8 + 1,
        })
    }

    fn serial(self) -> i64 {
        january(self.year)
            + (1..self.month)
                .map(|m| i64::from(month_days(self.year, m)))
                .sum::<i64>()
            + i64::from(self.day)
            - 1
    }

    fn shift_month(self, months: i32) -> Read<Self> {
        let index = i32::from(self.month) - 1 + months;
        let year = self.year + index.div_euclid(12);
        if !(1..=9999).contains(&year) {
            return Err(Unavailable);
        }
        let month = index.rem_euclid(12) as u8 + 1;
        Ok(Self {
            year,
            month,
            day: self.day.min(month_days(year, month)),
        })
    }

    fn bucket(self, daily: bool) -> Self {
        if daily { self } else { Self { day: 1, ..self } }
    }

    fn label(self) -> &'static str {
        MONTHS[usize::from(self.month) - 1]
    }
}

impl Clock<'_> {
    fn date(&self, instant: i64) -> Read<Date> {
        Date::from_day(
            self.zone
                .local_ms(instant)
                .ok_or(Unavailable)?
                .div_euclid(DAY),
        )
    }

    fn bounds(&self, first: i64, last: i64) -> Read<Window> {
        let from_ms = self.zone.utc_ms(first * DAY).ok_or(Unavailable)?;
        let to_ms = self.zone.utc_ms((last + 1) * DAY - 1).ok_or(Unavailable)?;
        if from_ms > to_ms {
            return Err(Unavailable);
        }
        Ok(Window { from_ms, to_ms })
    }
}

fn range(today: Date, key: Option<&str>, stock: bool) -> Read<(Date, Date)> {
    let day = today.serial();
    let first = match key {
        Some("today") => today,
        Some("yesterday") => {
            let previous = Date::from_day(day - 1)?;
            return Ok((previous, previous));
        }
        Some("this_month") => today.bucket(false),
        Some("this_week") => Date::from_day(day - (day + 4).rem_euclid(7))?,
        Some("last_30_days") => Date::from_day(day - 30)?,
        Some("last_month") => today.shift_month(-1)?,
        Some("last_6_months") => today.shift_month(-6)?,
        Some("last_1_year") => today.shift_month(-12)?,
        Some("last_week" | "last_7_days") => Date::from_day(day - 7)?,
        _ if stock => Date::from_day(day - 7)?,
        _ => today.shift_month(-1)?,
    };
    Ok((first, today))
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
        _ => true,
    }
}

fn number(mut value: &Value, default: f64) -> f64 {
    if !truthy(value) {
        return default;
    }
    if value.is_boolean() {
        return 1.0;
    }
    while let Value::Array(values) = value {
        match values.as_slice() {
            [] | [Value::Null] => return 0.0,
            [one] => value = one,
            _ => return f64::NAN,
        }
    }
    match value {
        Value::String(s) => yc_shared::ecma_number(s).unwrap_or(f64::NAN),
        _ => value.as_f64().unwrap_or(f64::NAN),
    }
}

struct Numeric(f64);

impl Serialize for Numeric {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::Error;
        let n = self.0;
        if !n.is_finite() {
            return serializer.serialize_none();
        }
        if n == 0.0 {
            return serializer.serialize_u8(0);
        }
        let text = if (1e-6..1e21).contains(&n.abs()) {
            n.to_string()
        } else {
            let mut s = format!("{n:e}");
            if let Some(i) = s.find('e')
                && n.abs() >= 1e21
            {
                s.insert(i + 1, '+');
            }
            s
        };
        RawValue::from_string(text)
            .map_err(S::Error::custom)?
            .serialize(serializer)
    }
}

#[derive(Serialize)]
struct Point {
    label: String,
    year: i32,
    month: u8,
    day: Option<u8>,
    completed: usize,
    cancelled: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Leader<'a> {
    staff_id: &'a str,
    completed_appointments: usize,
}

#[derive(Serialize)]
struct Monthly {
    month: &'static str,
    year: i32,
    turnover: Numeric,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Inventory {
    year: Numeric,
    turns_per_year: Numeric,
    restock_cycle_days: Option<Numeric>,
    target_turns_per_year: Numeric,
    trend: Vec<Monthly>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Product<'a> {
    item_id: &'a str,
    name: &'a str,
    turnover: Numeric,
}

fn encode(value: impl Serialize) -> Read<String> {
    serde_json::to_string(&value).map_err(|_| Unavailable)
}

/// Equal totals keep the order of the first matching records.
fn ranked<'a>(entries: impl Iterator<Item = (&'a str, f64)>, limit: f64) -> Vec<(&'a str, f64)> {
    let mut totals: Vec<(&str, f64)> = Vec::new();
    let mut indices = HashMap::new();
    for (id, amount) in entries {
        let index = *indices.entry(id).or_insert_with(|| {
            totals.push((id, 0.0));
            totals.len() - 1
        });
        totals[index].1 += amount;
    }
    totals.sort_by(|a, b| b.1.total_cmp(&a.1));
    let end = limit.trunc();
    totals.truncate(if end < 0.0 {
        totals.len().saturating_sub((-end) as usize)
    } else {
        end as usize
    });
    totals
}

fn appointments(
    store: &mut impl Store,
    staff: &Staff,
    clock: &Clock<'_>,
    today: Date,
    query: &Value,
    kind: AppointmentQuery,
) -> Read<String> {
    let (first, last) = range(today, query["range"].as_str(), false)?;
    let period = clock.bounds(first.serial(), last.serial())?;
    let rows = store.appointments(staff, period, kind)?;
    let matching = rows.iter().filter(|row| {
        row.organisation_id == staff.organisation_id && period.contains(row.start_ms)
    });
    if kind == AppointmentQuery::CompletedLeads {
        let leads = matching
            .filter(|row| row.status == "COMPLETED")
            .filter_map(|row| row.lead.get("id")?.as_str().filter(|id| !id.is_empty()))
            .map(|id| (id, 1.0));
        let ordered = ranked(leads, number(&query["limit"], 5.0));
        return encode(
            ordered
                .into_iter()
                .map(|(staff_id, count)| Leader {
                    staff_id,
                    completed_appointments: count as usize,
                })
                .collect::<Vec<_>>(),
        );
    }
    let daily = query["bucket"] == "day";
    let mut counts = HashMap::new();
    for row in matching {
        let date = clock.date(row.start_ms)?.bucket(daily);
        let entry = counts.entry(date).or_insert((0usize, 0usize));
        match row.status.as_str() {
            "COMPLETED" => entry.0 += 1,
            "CANCELLED" => entry.1 += 1,
            _ => {}
        }
    }
    let mut cursor = first.bucket(daily);
    let mut points = Vec::new();
    loop {
        let (completed, cancelled) = counts.get(&cursor).copied().unwrap_or_default();
        let label = if daily {
            format!("{} {}", cursor.label(), cursor.day)
        } else {
            cursor.label().to_owned()
        };
        points.push(Point {
            label,
            year: cursor.year,
            month: cursor.month,
            day: daily.then_some(cursor.day),
            completed,
            cancelled,
        });
        if cursor == last.bucket(daily) {
            break;
        }
        cursor = if daily {
            Date::from_day(cursor.serial() + 1)?
        } else {
            cursor.shift_month(1)?
        };
    }
    encode(points)
}

fn stock_window(clock: &Clock<'_>, today: Date, key: &Value, year: f64) -> Read<Window> {
    if truthy(key) {
        let (first, last) = range(today, key.as_str(), true)?;
        return clock.bounds(first.serial(), last.serial());
    }
    let mut y = year.trunc() as i32;
    if !year.is_finite() || !(0..=9999).contains(&y) {
        return Err(Unavailable);
    }
    if y < 100 {
        y += 1900;
    }
    clock.bounds(january(y), january(y + 1) - 1)
}

fn denominator(stock: f64) -> f64 {
    if stock == 0.0 { 1.0 } else { stock }
}

/// Returns the nearest whole number of days, with half days rounded up.
/// Zero or negative turnover has no cycle. Invalid or unrepresentable intervals are errors.
pub fn restock_cycle_days(turns: f64) -> Read<Option<f64>> {
    if !turns.is_finite() {
        return Err(Unavailable);
    }
    (turns > 0.0)
        .then(|| {
            let days = (365.0 / turns).round();
            days.is_finite().then_some(days).ok_or(Unavailable)
        })
        .transpose()
}

fn stock(
    store: &mut impl Store,
    staff: &Staff,
    clock: &Clock<'_>,
    today: Date,
    query: &Value,
    kind: StockQuery,
) -> Read<String> {
    let year = number(&query["year"], f64::from(today.year));
    let period = stock_window(clock, today, &query["range"], year);
    let items = store.items(staff, kind)?;
    let mut by_id = HashMap::new();
    let mut ids = Vec::new();
    let mut on_hand = 0.0;
    for item in &items {
        if item.organisation_id != staff.organisation_id {
            continue;
        }
        let id = item.id.as_str();
        if id.is_empty() || by_id.insert(id, item).is_some() {
            return Err(Unavailable);
        }
        ids.push(id);
        on_hand += f64::from(item.on_hand.unwrap_or_default());
    }
    let rows = if ids.is_empty() {
        Vec::new()
    } else {
        if store.staff() != Some(staff) {
            return Err(Unavailable);
        }
        store.negative_movements(staff, period?, &ids, kind)?
    };
    let consumed = rows.iter().filter_map(|row| {
        let id = row.item_id.as_deref()?;
        let change = row.change?;
        (change < 0
            && by_id.contains_key(id)
            && period.as_ref().is_ok_and(|w| w.contains(row.created_ms)))
        .then_some((id, -f64::from(change), row.created_ms))
    });
    if kind == StockQuery::Products {
        let entries = consumed.map(|(id, amount, _)| (id, amount));
        let top = ranked(entries, number(&query["limit"], 10.0));
        let result = top
            .into_iter()
            .map(|(item_id, total)| {
                let item = by_id[item_id];
                Product {
                    item_id,
                    name: item.name.as_deref().unwrap_or("Unknown"),
                    turnover: Numeric(
                        total / denominator(f64::from(item.on_hand.unwrap_or_default())),
                    ),
                }
            })
            .collect::<Vec<_>>();
        return encode(result);
    }
    let mut monthly = BTreeMap::new();
    let mut total = 0.0;
    for (_, amount, ms) in consumed {
        let month = clock.date(ms)?.bucket(false);
        total += amount;
        *monthly.entry(month).or_insert(0.0) += amount;
    }
    let base = denominator(on_hand);
    let turns = total / base;
    let trend = monthly
        .into_iter()
        .map(|(date, amount)| Monthly {
            month: date.label(),
            year: date.year,
            turnover: Numeric(if base > 0.0 { amount / base } else { 0.0 }),
        })
        .collect();
    encode(Inventory {
        year: Numeric(year),
        turns_per_year: Numeric(turns),
        restock_cycle_days: restock_cycle_days(turns)?.map(Numeric),
        target_turns_per_year: Numeric(number(&query["targetTurns"], 8.0)),
        trend,
    })
}

fn message(status: u16, text: &str) -> Response {
    Response {
        status,
        body: serde_json::json!({"message":text}).to_string(),
    }
}

fn denied() -> Response {
    message(403, "You are not associated with this organisation")
}

pub fn handle(
    store: &mut impl Store,
    clock: &Clock<'_>,
    organisation_id: &str,
    metric: Metric,
    query: &Value,
) -> Response {
    if organisation_id.is_empty() {
        return message(400, "organisationId is required");
    }
    let Some(staff) = store.staff().cloned() else {
        return denied();
    };
    if staff.actor.trim().is_empty() {
        return message(400, "Missing userId or organisationId");
    }
    if !staff.active
        || organisation_id.trim().is_empty()
        || staff.organisation_id != organisation_id
    {
        return denied();
    }
    if !staff.analytics_view_any {
        return message(403, "Forbidden – insufficient permissions");
    }
    let result = clock.date(clock.now_ms).and_then(|today| match metric {
        Metric::AppointmentsTrend => {
            appointments(store, &staff, clock, today, query, AppointmentQuery::Trend)
        }
        Metric::AppointmentLeaders => appointments(
            store,
            &staff,
            clock,
            today,
            query,
            AppointmentQuery::CompletedLeads,
        ),
        Metric::InventoryTurnover => {
            stock(store, &staff, clock, today, query, StockQuery::Inventory)
        }
        Metric::ProductTurnover => stock(store, &staff, clock, today, query, StockQuery::Products),
    });
    if store.staff() != Some(&staff) {
        return denied();
    }
    match result {
        Ok(body) => Response { status: 200, body },
        Err(_) => message(500, "Internal Server Error"),
    }
}
