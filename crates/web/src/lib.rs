//! Browser-local developer playground. Mount after the portal guard resolves.
//! Keep the password node and focus across renders. Prevent form navigation,
//! forward field edits, and drop the page on access loss. Never persist state.
use serde_json::{Value, json};
use std::collections::BTreeMap;
use url::Url;
pub mod account;
pub mod billing;
mod display;
#[cfg(target_arch = "wasm32")]
mod docs;
pub mod guard;
pub mod home;
pub mod keys;
pub mod mcp;
#[cfg(target_arch = "wasm32")]
mod playground;

struct Field {
    name: &'static str,
    label: &'static str,
    hint: &'static str,
    required: bool,
}
struct Operation {
    id: &'static str,
    summary: &'static str,
    tool: &'static str,
    path: &'static str,
    scope: &'static str,
    permission: &'static str,
    fields: &'static [Field],
}
const STATUS: &[&str] = &[
    "REQUESTED",
    "UPCOMING",
    "CHECKED_IN",
    "IN_PROGRESS",
    "COMPLETED",
    "CANCELLED",
    "NO_SHOW",
];
const OPS: [Operation; 4] = [
    Operation {
        id: "listOrganizations",
        summary: "List practices",
        tool: "list_organizations",
        path: "/v1/developer/organizations",
        scope: "None required",
        permission: "None required",
        fields: &[],
    },
    Operation {
        id: "getUsage",
        summary: "Read usage and quota",
        tool: "get_usage",
        path: "/v1/developer/usage",
        scope: "None required",
        permission: "None required",
        fields: &[],
    },
    Operation {
        id: "listAppointments",
        summary: "List appointments",
        tool: "list_appointments",
        path: "/v1/developer/appointments",
        scope: "appointments:read",
        permission: "appointments:view:any",
        fields: &[
            Field {
                name: "x-org-id",
                label: "Practice (x-org-id)",
                hint: "One of the practice ids returned by List practices for this key.",
                required: true,
            },
            Field {
                name: "from",
                label: "From",
                hint: "ISO 8601 date-time lower bound on the appointment date.",
                required: false,
            },
            Field {
                name: "to",
                label: "To",
                hint: "ISO 8601 date-time upper bound on the appointment date.",
                required: false,
            },
            Field {
                name: "status",
                label: "Status",
                hint: "Only appointments in this status.",
                required: false,
            },
            Field {
                name: "limit",
                label: "Page size",
                hint: "Between 1 and 100. The server defaults to 50.",
                required: false,
            },
            Field {
                name: "cursor",
                label: "Cursor",
                hint: "pagination.nextCursor from the previous page.",
                required: false,
            },
        ],
    },
    Operation {
        id: "getAppointment",
        summary: "Get one appointment",
        tool: "get_appointment",
        path: "/v1/developer/appointments/{appointmentId}",
        scope: "appointments:read",
        permission: "appointments:view:any",
        fields: &[
            Field {
                name: "appointmentId",
                label: "Appointment id",
                hint: "An id from a List appointments result.",
                required: true,
            },
            Field {
                name: "x-org-id",
                label: "Practice (x-org-id)",
                hint: "One of the practice ids returned by List practices for this key.",
                required: true,
            },
        ],
    },
];

type Values = BTreeMap<&'static str, String>;
fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace() && c != '\u{85}')
}
fn number(s: &str) -> f64 {
    for (prefix, base) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        if let Some(d) = s.to_ascii_lowercase().strip_prefix(prefix) {
            return u64::from_str_radix(d, base).map_or(f64::NAN, |x| x as f64);
        }
    }
    s.parse().unwrap_or(f64::NAN)
}
fn digits(s: &str, n: usize, max: u32) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u32>().unwrap() <= max
}
fn iso(s: &str) -> bool {
    let Some((date, time)) = s.split_once('T') else {
        return false;
    };
    let d: Vec<_> = date.split('-').collect();
    if d.len() != 3
        || !digits(d[0], 4, 9999)
        || !digits(d[1], 2, 12)
        || d[1] == "00"
        || !digits(d[2], 2, 31)
        || d[2] == "00"
    {
        return false;
    }
    let clock = if let Some((clock, zone)) = time.split_once(['+', '-']) {
        if !zone.is_ascii() || zone.len() < 4 {
            return false;
        }
        let (h, m) = zone.split_at(2);
        if !digits(h, 2, 23) || !digits(m.strip_prefix(':').unwrap_or(m), 2, 59) {
            return false;
        }
        clock
    } else {
        time.strip_suffix(['Z', 'z']).unwrap_or(time)
    };
    let t: Vec<_> = clock.split(':').collect();
    if !(2..=3).contains(&t.len()) || !digits(t[0], 2, 24) || !digits(t[1], 2, 59) {
        return false;
    }
    let sec = t.get(2).copied().unwrap_or("00");
    let (ss, frac) = sec.split_once('.').unwrap_or((sec, "0"));
    digits(ss, 2, 59)
        && !frac.is_empty()
        && frac.bytes().all(|c| c.is_ascii_digit())
        && (t[0] != "24" || t[1] == "00" && ss == "00" && frac.trim_matches('0').is_empty())
}
fn validate(field: &Field, s: &str) -> Option<String> {
    if s.is_empty() {
        return field
            .required
            .then(|| format!("{} is required.", field.label));
    }
    Some(match field.name {
        "from" | "to" if !iso(s) => {
            "Use an ISO 8601 date-time, for example 2026-01-31T09:00:00Z.".into()
        }
        "status" if !STATUS.contains(&s) => format!("Choose one of: {}.", STATUS.join(", ")),
        "limit" if number(s).fract() != 0. || !(1.0..=100.).contains(&number(s)) => {
            "Use a whole number from 1 to 100.".into()
        }
        "appointmentId" if matches!(s, "." | "..") => "An appointment id is required.".into(),
        "x-org-id" if s.contains(['\r', '\n', '\0']) => "Invalid practice id.".into(),
        _ => return None,
    })
}
fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char)
        } else {
            out.push_str(&format!("%{b:02X}"))
        }
    }
    out
}
struct Built {
    url: String,
    headers: Value,
    args: Value,
}
/// Browser-only fetch options. Map organisation to x-org-id when present.
/// Pair the id with this mount and its own AbortController.
pub struct Request<'a> {
    pub id: u64,
    pub method: &'static str,
    pub url: &'a str,
    pub organisation: Option<&'a str>,
    pub authorization: &'a str,
    pub credentials: &'static str,
    pub redirect: &'static str,
    pub cache: &'static str,
    pub referrer_policy: &'static str,
}
pub struct Response<'a> {
    pub status: u16,
    pub headers: &'a [(&'a str, &'a str)],
    pub text: &'a str,
}
struct Pending {
    id: u64,
    op: usize,
    start: f64,
    key: String,
    abort: Box<dyn FnOnce()>,
}
enum Outcome {
    Cancelled,
    Missing,
    Done {
        op: usize,
        status: u16,
        elapsed: u64,
        body: String,
        total: usize,
        failure: Option<String>,
        correlation: String,
        cursor: Option<String>,
    },
}
pub struct Playground {
    base: Option<String>,
    op: usize,
    drafts: [Values; 4],
    errors: Values,
    key_error: bool,
    key: String,
    sequence: u64,
    pending: Option<Pending>,
    result: Option<Outcome>,
    practices: Vec<(String, String)>,
    tab: usize,
    copied_until: f64,
    copy_id: u64,
}
const TABS: [(&str, &str); 5] = [
    ("curl", "cURL"),
    ("typescript", "TypeScript"),
    ("python", "Python"),
    ("fixture", "Request fixture"),
    ("mcp", "MCP"),
];
impl Drop for Playground {
    fn drop(&mut self) {
        self.cancel()
    }
}
impl Playground {
    /// Both origin and endpoint come from portal configuration. Repeated query fields are ignored.
    pub fn mount(
        path: &str,
        guard: impl FnOnce() -> bool,
        origin: &str,
        endpoint: &str,
        operation: &[&str],
        export: &[&str],
    ) -> Option<Self> {
        if path != "/developers/playground" || !guard() {
            return None;
        }
        let base = Url::parse(endpoint)
            .ok()
            .filter(|u| {
                matches!(u.scheme(), "http" | "https")
                    && u.origin().ascii_serialization() == origin
                    && u.username().is_empty()
                    && u.password().is_none()
            })
            .map(|u| format!("{origin}{}", u.path().trim_end_matches('/')));
        let op = OPS
            .iter()
            .position(|o| operation == [o.id])
            .unwrap_or_default();
        Some(Self {
            base,
            op,
            drafts: Default::default(),
            errors: Values::new(),
            key_error: false,
            key: String::new(),
            sequence: 0,
            pending: None,
            result: None,
            practices: vec![],
            tab: if export == ["mcp"] { 4 } else { 0 },
            copied_until: 0.,
            copy_id: 0,
        })
    }
    fn scrub(&self, s: &str) -> String {
        if self.key.is_empty() {
            s.into()
        } else {
            s.replace(&self.key, "[redacted]")
        }
    }
    pub fn key_changed(&mut self, key: &str) {
        self.key = trim(key).into();
        self.key_error = false;
        if !self.key.is_empty() {
            for draft in &mut self.drafts {
                draft.retain(|_, v| !v.contains(&self.key))
            }
        }
    }
    pub fn select(&mut self, id: &str) {
        if let Some(i) = OPS.iter().position(|o| o.id == id) {
            self.op = i;
            self.errors.clear();
            self.reset_copy()
        }
    }
    pub fn edit(&mut self, name: &str, value: &str) {
        if let Some(f) = OPS[self.op].fields.iter().find(|f| f.name == name) {
            let mut clean = self.scrub(value);
            if let Some(p) = &self.pending {
                clean = clean.replace(&p.key, "[redacted]");
            }
            self.drafts[self.op].insert(f.name, clean);
            self.errors.remove(name);
            self.reset_copy()
        }
    }
    fn value(&self, name: &str) -> &str {
        self.drafts[self.op].get(name).map_or("", String::as_str)
    }
    fn build(&self) -> Option<Built> {
        let o = &OPS[self.op];
        let mut path = o.path.to_owned();
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        let mut headers = json!({});
        let mut args = json!({});
        for field in o.fields {
            let name = field.name;
            let v = trim(self.value(name));
            if name == "appointmentId" {
                path = path.replace("{appointmentId}", &encode(v))
            }
            if v.is_empty() {
                continue;
            }
            if name == "x-org-id" {
                headers[name] = json!(v);
                args["organisationId"] = json!(v)
            } else {
                if name != "appointmentId" {
                    query.append_pair(name, v);
                }
                args[name] = if name == "limit" {
                    let n = number(v);
                    if n.fract() == 0. && n.abs() < 9e15 {
                        json!(n as i64)
                    } else {
                        json!(n)
                    }
                } else {
                    json!(v)
                }
            }
        }
        let search = query.finish();
        if !search.is_empty() {
            path.push('?');
            path.push_str(&search)
        }
        let url = Url::parse(&format!("{}{path}", self.base.as_ref()?))
            .ok()?
            .to_string();
        Some(Built { url, headers, args })
    }
    pub fn cancel(&mut self) {
        if let Some(p) = self.pending.take() {
            self.result = Some(Outcome::Cancelled);
            (p.abort)()
        }
    }
    pub fn clear(&mut self) {
        if self.pending.is_none() {
            self.result = None
        }
    }
    fn cursor(&self) -> Option<&str> {
        match &self.result {
            Some(Outcome::Done { op, cursor, .. }) if *op == self.op => cursor.as_deref(),
            _ => None,
        }
    }
    /// Start a browser fetch and return its abort action. Deliver transport errors as None.
    pub fn run(
        &mut self,
        next: bool,
        now: f64,
        send: impl FnOnce(Request<'_>) -> Box<dyn FnOnce()>,
    ) {
        if self.pending.is_some() {
            return;
        }
        if next {
            let Some(c) = self.cursor().map(str::to_owned) else {
                return;
            };
            self.edit("cursor", &c)
        }
        self.errors = OPS[self.op]
            .fields
            .iter()
            .filter_map(|f| validate(f, trim(self.value(f.name))).map(|e| (f.name, e)))
            .collect();
        self.key_error = self.key.is_empty() || self.key.contains(['\r', '\n', '\0']);
        if self.key_error || !self.errors.is_empty() {
            return;
        }
        let Some(b) = self.build() else {
            self.result = Some(Outcome::Missing);
            return;
        };
        self.sequence += 1;
        let id = self.sequence;
        let abort = send(Request {
            id,
            method: "GET",
            url: &b.url,
            organisation: b.headers["x-org-id"].as_str(),
            authorization: &format!("Bearer {}", self.key),
            credentials: "omit",
            redirect: "error",
            cache: "no-store",
            referrer_policy: "no-referrer",
        });
        self.pending = Some(Pending {
            id,
            op: self.op,
            start: now,
            key: self.key.clone(),
            abort,
        })
    }
    /// Resolve a request only on its originating mount. Pass browser performance time.
    pub fn complete(&mut self, id: u64, now: f64, response: Option<Response<'_>>) {
        if self.pending.as_ref().map(|p| p.id) != Some(id) {
            return;
        }
        let p = self.pending.take().unwrap();
        let r = response.unwrap_or(Response {
            status: 0,
            headers: &[],
            text: "",
        });
        let clean = |s: &str| {
            let s = s.replace(&p.key, "[redacted]");
            if self.key.is_empty() {
                s
            } else {
                s.replace(&self.key, "[redacted]")
            }
        };
        let correlation = ["x-request-id", "x-correlation-id", "x-amzn-requestid"]
            .iter()
            .find_map(|k| {
                r.headers
                    .iter()
                    .find(|(n, v)| n.eq_ignore_ascii_case(k) && !v.is_empty())
                    .map(|(_, v)| clean(v))
            })
            .unwrap_or_else(|| "Not returned".into());
        let data = serde_json::from_str::<Value>(r.text).ok();
        let j = data.as_ref().unwrap_or(&Value::Null);
        let failure = display::failure(r.status, j["message"].as_str().map(clean));
        if p.op == 0 && failure.is_none() {
            self.practices = j["data"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| {
                    let id = item["id"].as_str()?;
                    Some((clean(id), clean(item["name"].as_str().unwrap_or(id))))
                })
                .collect()
        }
        let cursor = j["pagination"]["nextCursor"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(clean);
        let pretty = if data.is_some() && r.text.encode_utf16().count() <= 400_000 {
            serde_json::to_string_pretty(j).unwrap()
        } else {
            r.text.into()
        };
        let body = if exposed(j, &p.key) || !self.key.is_empty() && exposed(j, &self.key) {
            "[redacted]".into()
        } else {
            clean(&pretty)
        };
        let total = body.encode_utf16().count();
        let body = String::from_utf16_lossy(&body.encode_utf16().take(100_000).collect::<Vec<_>>());
        self.result = Some(Outcome::Done {
            op: p.op,
            status: r.status,
            elapsed: (now - p.start).round() as u64,
            body,
            total,
            failure,
            correlation,
            cursor,
        })
    }
}
fn exposed(v: &Value, key: &str) -> bool {
    match v {
        Value::String(s) => s.contains(key),
        Value::Object(m) => m.iter().any(|(k, v)| k.contains(key) || exposed(v, key)),
        Value::Array(a) => a.iter().any(|v| exposed(v, key)),
        _ => false,
    }
}
