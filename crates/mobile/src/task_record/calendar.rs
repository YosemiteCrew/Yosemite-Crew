//! Calendar actions for a saved task. The device owns permission prompts,
//! platform links and the lifetime of the account that requested the change.

use super::{Date, Fields, Host, Value, json, parse, truthy};
use std::future::poll_fn;
use std::task::Poll;
use yc_shared::ecma_whitespace;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Authorized,
    AddOnly,
    Request,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    Settings,
    SaveGroup,
    Save,
    Open,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failed;

/// Report an absent event only after a successful lookup in the original calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removal {
    Deleted,
    AlreadyAbsent,
}

impl TryFrom<bool> for Removal {
    type Error = Failed;

    fn try_from(deleted: bool) -> Result<Self, Failed> {
        deleted.then_some(Self::Deleted).ok_or(Failed)
    }
}

/// The settings prompt opens settings only if the user chooses that action.
/// All events and requests stay bound to the calendar of the original account.
pub trait Device: Host {
    fn active(&self) -> bool;
    fn check(&self) -> impl Future<Output = Access>;
    fn request(&self) -> impl Future<Output = Access>;
    fn notice(&self, notice: Notice);
    fn save(
        &self,
        title: String,
        event: Value,
    ) -> impl Future<Output = Result<Option<String>, Failed>>;
    fn remove(&self, id: &str) -> impl Future<Output = Result<Removal, Failed>>;
    fn find_start(&self, id: &str) -> impl Future<Output = Result<Option<String>, Failed>>;
    fn supports(&self, url: &str) -> impl Future<Output = bool>;
    fn open(&self, url: &str) -> impl Future<Output = bool>;
}

async fn permitted(device: &impl Device) -> bool {
    if !device.active() {
        return false;
    }
    let granted = match device.check().await {
        Access::Authorized => true,
        Access::Request if device.active() => device.request().await == Access::Authorized,
        _ => false,
    };
    if !device.active() {
        return false;
    }
    if !granted {
        device.notice(Notice::Settings);
    }
    granted
}

// Start all operations before waiting for a slow response. Keep input order
// when collecting event IDs, including when some operations fail.
async fn settle<F: Future>(calls: impl Iterator<Item = F>) -> Vec<F::Output> {
    let mut tasks: Vec<_> = calls.map(|f| (Box::pin(f), None)).collect();
    poll_fn(|cx| {
        let mut complete = true;
        for (future, output) in &mut tasks {
            if output.is_none() {
                match future.as_mut().poll(cx) {
                    Poll::Ready(value) => *output = Some(value),
                    Poll::Pending => complete = false,
                }
            }
        }
        if complete {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    tasks
        .into_iter()
        .map(|(_, value)| value.expect("completed device action"))
        .collect()
}

/// Report whether all linked events were removed, including when a device
/// declines access or an account changes while the request is in flight.
pub async fn remove(device: &impl Device, ids: Option<&str>) -> bool {
    let Some(ids) = ids.filter(|s| !s.is_empty()) else {
        return true;
    };
    if !permitted(device).await {
        return false;
    }
    let targets = ids
        .split(',')
        .map(|s| s.trim_matches(ecma_whitespace))
        .filter(|s| !s.is_empty());
    let results = settle(targets.map(|id| async move {
        if device.active() {
            device.remove(id).await
        } else {
            Err(Failed)
        }
    }))
    .await;
    device.active() && !results.is_empty() && results.iter().all(Result::is_ok)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Ios,
    Android,
}

pub async fn open(device: &impl Device, id: &str, fallback: Option<&str>, platform: Platform) {
    if !permitted(device).await {
        return;
    }
    let found = device.find_start(id).await;
    if !device.active() {
        return;
    }
    if let Ok(date) = found {
        let value = date
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(fallback.filter(|s| !s.is_empty()));
        let date = value.map_or_else(|| Some(device.now()), |s| parse(device, s));
        if let Some(date) = date {
            let time = date.unix_ms();
            let url = match platform {
                Platform::Ios => format!("calshow:{}", time.div_euclid(1000)),
                Platform::Android => format!("content://com.android.calendar/time/{time}"),
            };
            if device.supports(&url).await && device.active() && device.open(&url).await {
                return;
            }
        }
    }
    if device.active() {
        device.notice(Notice::Open);
    }
}

pub struct Event<'a> {
    pub task: &'a Fields,
    pub companion: Option<&'a str>,
    pub assigned_to: Option<&'a str>,
    pub provider: Option<&'a str>,
}

fn text<'a>(fields: &'a Fields, key: &str) -> Option<&'a str> {
    fields.get(key)?.as_str().filter(|s| !s.is_empty())
}

fn time_of_day(host: &impl Host, value: &str) -> Option<(i64, i64)> {
    if value.contains('T') {
        let wall = host.local_clock(&parse(host, value)?);
        let minute = wall.unix_ms().div_euclid(60000).rem_euclid(1440);
        return Some((minute / 60, minute % 60));
    }
    let mut parts = value.split(':');
    let unit = |s: &str| {
        let trimmed = s.trim_matches(ecma_whitespace);
        if trimmed.is_empty() {
            Some(0)
        } else {
            trimmed.parse::<i64>().ok()
        }
    };
    Some((unit(parts.next()?)?, unit(parts.next()?)?))
}

impl Event<'_> {
    fn notes(&self, dose: Option<&str>) -> String {
        let mut lines = Vec::new();
        if let Some(s) = text(self.task, "description") {
            lines.extend([format!("📝 {s}"), String::new()])
        }
        if let Some(s) = text(self.task, "additionalNote") {
            lines.extend([format!("💡 Note: {s}"), String::new()])
        }
        if let Some(details) = self.task.get("details").and_then(Value::as_object) {
            if let Some(name) = text(details, "medicineName") {
                lines.extend(["💊 MEDICATION".into(), format!("   Medicine: {name}")]);
                if let Some(kind) = text(details, "medicineType") {
                    lines.push(format!("   Type: {kind}"))
                }
                if let Some(label) = dose {
                    lines.push(format!("   Dosage: {label}"))
                }
                lines.push(String::new());
            }
            if dose.is_none()
                && let Some(tool) = text(details, "toolType")
            {
                lines.extend([format!("📋 Observational Tool: {tool}"), String::new()]);
            }
        }
        if let Some(name) = self.companion.filter(|s| !s.is_empty()) {
            lines.push(format!("\n👤 Companion: {name}"))
        }
        if let Some(name) = self.assigned_to.filter(|s| !s.is_empty()) {
            lines.push(format!("👥 Assigned to: {name}"))
        }
        lines.push("\n\nCreated with Yosemite Crew".into());
        lines.join("\n")
    }

    fn options(&self, start: Date, label: Option<&str>) -> Result<Value, Failed> {
        let end = Date::from_unix_ms(start.unix_ms() + 1_800_000).ok_or(Failed)?;
        let mut out =
            json!({"startDate":start,"endDate":end,"notes":self.notes(label),"allDay":false});
        let alarm = self
            .task
            .get("reminderOffsetMinutes")
            .and_then(Value::as_i64)
            .or_else(|| {
                self.task
                    .get("reminderOptions")
                    .is_some_and(truthy)
                    .then_some(15)
            });
        if let Some(minutes) = alarm {
            out["alarms"] = json!([{"date":minutes.min(minutes.saturating_neg())}]);
        }
        let frequency = text(self.task, "frequency")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let recurrence = match frequency.as_str() {
            "daily" | "every-day" => Some("daily"),
            "weekly" | "monthly" => Some(frequency.as_str()),
            _ => None,
        };
        if let Some(freq) = recurrence {
            out["recurrence"] = json!(freq);
            if let Some(end) = self
                .task
                .get("details")
                .and_then(|v| v.get("endDate"))
                .filter(|v| truthy(v))
            {
                out["recurrenceRule"] = json!({"frequency":freq,"interval":1,"endDate":end});
            }
        }
        if let Some(provider) = self
            .provider
            .filter(|s| !matches!(*s, "" | "google" | "icloud"))
        {
            out["calendarId"] = json!(provider);
        }
        Ok(out)
    }

    fn start(&self, host: &impl Host) -> Option<Date> {
        if let Some(due) = self.task.get("dueAt").filter(|s| !s.is_null()) {
            return parse(host, due.as_str()?);
        }
        let Some(day) = text(self.task, "date") else {
            return Some(host.now());
        };
        let clock = text(self.task, "time").unwrap_or("09:00:00");
        parse(host, &format!("{day}T{clock}"))
    }

    fn dose_start(&self, host: &impl Host, dose: &Value) -> Result<Option<Date>, Failed> {
        let Some((hours, minutes)) = dose
            .get("time")
            .and_then(Value::as_str)
            .and_then(|s| time_of_day(host, s))
        else {
            return Ok(None);
        };
        let day = if let Some(date) = text(self.task, "date") {
            if date.len() != 10
                || !date.bytes().enumerate().all(|(i, b)| {
                    if matches!(i, 4 | 7) {
                        b == b'-'
                    } else {
                        b.is_ascii_digit()
                    }
                })
            {
                return Ok(None);
            }
            format!("{date}T00:00:00Z")
                .parse::<Date>()
                .map_err(|_| Failed)?
        } else {
            let now = host.local_clock(&host.now());
            Date::from_unix_ms(now.unix_ms().div_euclid(86_400_000) * 86_400_000).ok_or(Failed)?
        };
        let offset = hours
            .checked_mul(60)
            .and_then(|v| v.checked_add(minutes))
            .and_then(|v| v.checked_mul(60000))
            .ok_or(Failed)?;
        let wall = day
            .unix_ms()
            .checked_add(offset)
            .and_then(Date::from_unix_ms)
            .ok_or(Failed)?;
        host.local_instant(wall.as_iso().trim_end_matches('Z'))
            .map(Some)
            .ok_or(Failed)
    }

    async fn save(
        &self,
        device: &impl Device,
        dose: Option<&Value>,
    ) -> Result<Option<String>, Failed> {
        let (title, start, label) = if let Some(dose) = dose {
            let Some(start) = self.dose_start(device, dose)? else {
                return Ok(None);
            };
            let label = dose["label"].as_str().unwrap_or_default();
            let task = text(self.task, "title").unwrap_or_default();
            (format!("{task} - {label}"), start, Some(label))
        } else {
            (
                text(self.task, "title")
                    .unwrap_or("Yosemite Crew Task")
                    .into(),
                self.start(device).ok_or(Failed)?,
                None,
            )
        };
        let options = self.options(start, label)?;
        if !device.active() {
            return Ok(None);
        }
        device.save(title, options).await
    }

    pub async fn create(&self, device: &impl Device) -> Option<String> {
        if !permitted(device).await {
            return None;
        }
        let doses = self
            .task
            .get("details")
            .filter(|d| d.get("medicineName").is_some())
            .and_then(|d| d["dosages"].as_array())
            .filter(|d| !d.is_empty());
        let Some(doses) = doses else {
            let saved = self.save(device, None).await;
            if !device.active() {
                return None;
            }
            return saved.unwrap_or_else(|_| {
                device.notice(Notice::Save);
                None
            });
        };
        let results = settle(doses.iter().map(|d| self.save(device, Some(d)))).await;
        if !device.active() {
            return None;
        }
        let failed = results.iter().any(Result::is_err);
        let ids = results
            .into_iter()
            .flatten()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(",");
        if failed {
            remove(device, Some(&ids)).await;
            if device.active() {
                device.notice(Notice::SaveGroup);
            }
            return None;
        }
        (!ids.is_empty()).then_some(ids)
    }
}
