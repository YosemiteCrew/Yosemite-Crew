use super::*;
use serde_json::json;
use std::collections::{BTreeMap, HashSet};

const TYPES: [&str; 6] = [
    "APPOINTMENT",
    "TASK",
    "FORM_SUBMISSION",
    "DOCUMENT",
    "LAB_RESULT",
    "INVOICE",
];
pub(super) struct Filter {
    include: [bool; 6],
    cursor: Option<cursor::Cursor>,
}
impl Filter {
    pub(super) fn parse(q: &Map<String, Value>, labs: bool) -> Result<Self, Error> {
        let string = |key: &str| match q.get(key) {
            None => Ok(""),
            Some(v) => v.as_str().ok_or(BAD),
        };
        let raw = string("cursor")?;
        let types: HashSet<_> = string("types")?
            .split(',')
            .map(trim)
            .filter(|s| !s.is_empty())
            .collect();
        if !labs && types.contains("LAB_RESULT") {
            return Err(FORBIDDEN);
        }
        let cursor = if raw.is_empty() {
            None
        } else {
            Some(cursor::decode(raw)?)
        };
        if !types.is_subset(&HashSet::from(TYPES)) {
            return Err((400, "Invalid types filter"));
        }
        Ok(Self {
            include: TYPES.map(|t| {
                if types.is_empty() {
                    t != "LAB_RESULT" || labs
                } else {
                    types.contains(t)
                }
            }),
            cursor,
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Coding {
    pub code: Option<String>,
    pub display: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Concept {
    pub coding: Option<Vec<Coding>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Actor {
    pub reference: Option<String>,
    pub display: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Participant {
    pub r#type: Option<Vec<Concept>>,
    pub actor: Option<Actor>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Extension {
    pub url: String,
    pub value_string: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Appointment {
    pub id: Option<String>,
    pub start: Option<String>,
    pub status: String,
    pub description: Option<String>,
    pub participant: Option<Vec<Participant>>,
    pub service_type: Option<Vec<Concept>>,
    pub specialty: Option<Vec<Concept>>,
    pub extension: Option<Vec<Extension>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub status: String,
    pub name: String,
    pub assigned_to: Option<String>,
    pub appointment_id: Option<String>,
    pub completed_at: Option<Date>,
    pub due_at: Option<Date>,
    pub created_at: Option<Date>,
    pub description: Option<String>,
    pub additional_notes: Option<String>,
    pub medication: Option<Value>,
    #[serde(default)]
    pub category: Field,
    #[serde(default)]
    pub audience: Field,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Submission {
    pub id: String,
    pub appointment_id: Option<String>,
    pub submitted_at: Option<Date>,
    pub submitted_by: Option<String>,
    pub form_name: Option<String>,
    pub form_category: Option<String>,
    pub signing: Option<Value>,
    /// Answer pairs in Object.entries order.
    pub answers: Option<Vec<(String, Value)>>,
    #[serde(default)]
    pub form_id: Field,
    #[serde(default)]
    pub form_version: Field,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub id: String,
    pub title: String,
    pub appointment_id: Option<String>,
    pub issue_date: Option<String>,
    pub created_at: Option<String>,
    pub subcategory: Option<String>,
    pub issuing_business_name: Option<String>,
    pub attachment_count: usize,
    #[serde(default)]
    pub category: Field,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabResult {
    pub result_id: String,
    pub order_id: Option<String>,
    pub provider: Option<String>,
    pub status: Option<String>,
    pub patient_name: Option<String>,
    pub accession_id: Option<String>,
    pub updated_at: Option<Date>,
    pub created_at: Option<Date>,
    /// Truthiness of the raw payload. Do not send its contents.
    pub raw_available: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabOrder {
    pub idexx_order_id: Option<String>,
    pub appointment_id: Option<String>,
    pub pdf_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Invoice {
    pub id: Option<String>,
    pub status: String,
    pub appointment_id: Option<String>,
    pub paid_at: Option<Date>,
    pub created_at: Option<Date>,
    pub total_amount: serde_json::Number,
    pub currency: String,
    #[serde(default)]
    pub payment_collection_method: Field,
}

/// Preserve explicit null separately from an absent payload property.
#[derive(Default)]
pub struct Field(pub Option<Value>);
impl<'de> Deserialize<'de> for Field {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self(Some(Value::deserialize(d)?)))
    }
}
impl Field {
    fn text(&self) -> Option<&str> {
        self.0.as_ref()?.as_str()
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub entries: Vec<Entry>,
    pub next_cursor: Option<String>,
    pub summary: Summary,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub total_returned: usize,
    pub counts_by_type: BTreeMap<&'static str, usize>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub r#type: &'static str,
    pub occurred_at: String,
    pub title: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    pub link: Value,
    pub source: &'static str,
    pub payload: Value,
    #[serde(skip)]
    time: String,
}

fn compact(mut v: Value) -> Value {
    if let Value::Object(m) = &mut v {
        m.retain(|_, v| !v.is_null());
    }
    v
}
fn join(a: Option<&str>, b: Option<&str>) -> String {
    [a, b]
        .into_iter()
        .flatten()
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>()
        .join(" • ")
}
fn stamp(h: &impl Host, d: Option<&Date>) -> String {
    match d {
        Some(d) => d.as_iso().into(),
        None => h.now().as_iso().into(),
    }
}
impl Entry {
    fn new(
        s: Scope<'_>,
        kind: &'static str,
        id: &str,
        appt: Option<&str>,
        occurred_at: String,
        status: &str,
        title: &str,
    ) -> Self {
        let time = occurred_at
            .parse::<Date>()
            .map(|d| d.as_iso().to_owned())
            .unwrap_or_default();
        Self {
            id: format!("{kind}:{id}"),
            r#type: kind,
            occurred_at,
            time,
            status: status.into(),
            title: title.into(),
            subtitle: None,
            summary: None,
            actor: None,
            tags: None,
            link: compact(json!({
                "kind": kind.to_ascii_lowercase(),
                "id": id,
                "patientId": s.patient_id,
                "appointmentId": appt
            })),
            source: match kind {
                "FORM_SUBMISSION" => "FORM",
                "LAB_RESULT" => "LAB",
                _ => kind,
            },
            payload: Value::Null,
        }
    }
    fn payload(&mut self, v: Value, fields: impl IntoIterator<Item = (&'static str, Field)>) {
        self.payload = compact(v);
        for (k, Field(value)) in fields {
            if let Some(v) = value {
                self.payload[k] = v;
            }
        }
    }
    fn actor(&mut self, id: Option<String>, role: &str) {
        if let Some(id) = id
            && !id.is_empty()
        {
            self.actor = Some(json!({"id":id,"role":role}));
        }
    }
}
fn display(c: &Option<Vec<Concept>>) -> Option<&str> {
    c.as_ref()?
        .first()?
        .coding
        .as_ref()?
        .first()?
        .display
        .as_deref()
}
impl Participant {
    fn has(&self, code: &str) -> bool {
        self.r#type
            .iter()
            .flatten()
            .flat_map(|t| t.coding.iter().flatten())
            .any(|c| c.code.as_deref() == Some(code))
    }
    fn name(&self) -> Option<&str> {
        self.actor.as_ref()?.display.as_deref()
    }
}
impl Appointment {
    fn entry(self, h: &impl Host, s: Scope<'_>) -> Entry {
        let people = self.participant.unwrap_or_default();
        let lead = people
            .iter()
            .find(|p| p.has("PPRF"))
            .and_then(|p| p.actor.as_ref());
        let room = people
            .iter()
            .find(|p| p.has("LOC"))
            .and_then(Participant::name);
        let staff: Vec<_> = people
            .iter()
            .filter(|p| p.has("SPRF"))
            .filter_map(Participant::name)
            .filter(|n| !n.is_empty())
            .collect();
        const PAYMENT: &str =
            "https://yosemitecrew.com/fhir/StructureDefinition/appointment-payment-status";
        let payment = self
            .extension
            .into_iter()
            .flatten()
            .find(|x| x.url == PAYMENT)
            .and_then(|x| x.value_string);
        let service = display(&self.service_type);
        let id = self.id.unwrap_or_default();
        let at = self.start.unwrap_or_else(|| stamp(h, None));
        let mut e = Entry::new(
            s,
            "APPOINTMENT",
            &id,
            None,
            at,
            &self.status,
            service.unwrap_or("Appointment"),
        );
        let label = e
            .occurred_at
            .parse::<Date>()
            .map(|d| h.date_label(&d))
            .unwrap_or_else(|_| e.occurred_at.clone());
        e.subtitle = if label.is_empty() {
            room.map(String::from)
        } else {
            Some(join(Some(&label), room))
        };
        let name = lead.and_then(|a| a.display.as_ref());
        if let Some(r) = lead.and_then(|a| a.reference.as_ref())
            && !r.is_empty()
        {
            e.actor = Some(compact(
                json!({"id":r.split('/').nth(1),"name":name,"role":"VET"}),
            ));
        }
        e.payload = compact(json!({
            "appointmentId": id,
            "serviceName": service,
            "specialityName": display(&self.specialty),
            "reason": self.description,
            "roomName": room,
            "leadName": name,
            "supportStaffNames": staff,
            "paymentStatus": payment
        }));
        e.summary = self.description;
        e
    }
}
fn medication(m: &Value) -> Option<String> {
    let name = m["name"].as_str()?;
    if name.is_empty() {
        return None;
    }
    let d = &m["doses"][0];
    Some(
        [
            Some(name),
            d["dosage"].as_str(),
            d["frequency"].as_str(),
            d["time"].as_str(),
        ]
        .into_iter()
        .flatten()
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>()
        .join(" "),
    )
}
impl Task {
    fn entry(self, h: &impl Host, s: Scope<'_>) -> Entry {
        let at = stamp(
            h,
            self.completed_at
                .as_ref()
                .or(self.due_at.as_ref())
                .or(self.created_at.as_ref()),
        );
        let mut e = Entry::new(
            s,
            "TASK",
            &self.id,
            self.appointment_id.as_deref(),
            at,
            &self.status,
            &self.name,
        );
        e.subtitle = Some(join(self.category.text(), self.audience.text()));
        e.summary = self
            .medication
            .as_ref()
            .and_then(medication)
            .or(self.description)
            .or(self.additional_notes);
        e.actor(self.assigned_to, "STAFF");
        e.payload(
            json!({
                "taskId": self.id,
                "appointmentId": self.appointment_id,
                "dueAt": self.due_at,
                "completedAt": self.completed_at,
                "medication": self.medication
            }),
            [("audience", self.audience), ("category", self.category)],
        );
        e
    }
}
impl Submission {
    fn entry(self, h: &impl Host, s: Scope<'_>) -> Entry {
        let status = if self
            .signing
            .as_ref()
            .is_some_and(|v| v["status"] == "SIGNED")
        {
            "SIGNED"
        } else {
            "COMPLETED"
        };
        let mut e = Entry::new(
            s,
            "FORM_SUBMISSION",
            &self.id,
            self.appointment_id.as_deref(),
            stamp(h, self.submitted_at.as_ref()),
            status,
            self.form_name.as_deref().unwrap_or("Form submission"),
        );
        if let Some(
            cat @ ("SOAP-Subjective" | "SOAP-Objective" | "SOAP-Assessment" | "SOAP-Plan"
            | "Discharge"),
        ) = self.form_category.as_deref()
        {
            e.tags = Some(vec!["SOAP".into(), cat.into()]);
        }
        let preview = self
            .answers
            .iter()
            .flatten()
            .map(|(_, v)| match v {
                Value::String(s) => trim(s).to_owned(),
                _ => v.to_string(),
            })
            .filter(|v| !v.is_empty())
            .take(3)
            .collect::<Vec<_>>()
            .join(" • ");
        e.summary = Some(if preview.is_empty() {
            "Submitted".into()
        } else {
            preview
        });
        let answers = self.answers.map(Map::from_iter);
        e.actor(self.submitted_by, "PARENT");
        e.payload(
            json!({
                "submissionId": self.id,
                "appointmentId": self.appointment_id,
                "formName": self.form_name,
                "formCategory": self.form_category,
                "signing": self.signing,
                "answers": answers
            }),
            [("formId", self.form_id), ("formVersion", self.form_version)],
        );
        e.subtitle = self.form_category;
        e
    }
}
impl Document {
    fn entry(self, h: &impl Host, s: Scope<'_>) -> Entry {
        let at = self
            .issue_date
            .clone()
            .or(self.created_at)
            .unwrap_or_else(|| stamp(h, None));
        let mut e = Entry::new(
            s,
            "DOCUMENT",
            &self.id,
            self.appointment_id.as_deref(),
            at,
            "COMPLETED",
            &self.title,
        );
        e.subtitle = Some(join(self.category.text(), self.subcategory.as_deref()));
        let count = self.attachment_count;
        let label = match count {
            0 => None,
            1 => Some("1 attachment".into()),
            _ => Some(format!("{count} attachments")),
        };
        let summary = join(self.issuing_business_name.as_deref(), label.as_deref());
        e.summary = (!summary.is_empty()).then_some(summary);
        e.payload(
            json!({
                "documentId": self.id,
                "appointmentId": self.appointment_id,
                "subcategory": self.subcategory,
                "issueDate": self.issue_date,
                "issuingBusinessName": self.issuing_business_name,
                "attachmentCount": count,
                "openable": count>0
            }),
            [("category", self.category)],
        );
        e
    }
}
impl LabResult {
    fn entry(self, h: &impl Host, s: Scope<'_>, orders: &BTreeMap<String, LabOrder>) -> Entry {
        let order = self.order_id.as_ref().and_then(|id| orders.get(id));
        let pdf = order.and_then(|o| o.pdf_url.as_ref());
        let status = self.status.as_deref().filter(|v| !v.is_empty());
        let mut e = Entry::new(
            s,
            "LAB_RESULT",
            &self.result_id,
            order.and_then(|o| o.appointment_id.as_deref()),
            stamp(h, self.updated_at.as_ref().or(self.created_at.as_ref())),
            if status.is_some() {
                "COMPLETED"
            } else {
                "PENDING"
            },
            &format!("{} Result", self.provider.as_deref().unwrap_or("Lab")),
        );
        e.summary = Some(status.unwrap_or("Result available").into());
        e.payload = compact(json!({
            "resultId": self.result_id,
            "orderId": self.order_id,
            "patientName": self.patient_name,
            "status": self.status,
            "accessionId": self.accession_id,
            "pdfUrl": pdf,
            "pdfAvailable": pdf.map_or(self.raw_available,|p|!p.is_empty())
        }));
        e.subtitle = self.status;
        e
    }
}
impl Invoice {
    fn entry(self, h: &impl Host, s: Scope<'_>) -> Entry {
        let mut e = Entry::new(
            s,
            "INVOICE",
            self.id.as_deref().unwrap_or(""),
            self.appointment_id.as_deref(),
            stamp(h, self.paid_at.as_ref().or(self.created_at.as_ref())),
            &self.status,
            "Invoice",
        );
        let amount = self.total_amount.to_string();
        e.summary = Some(format!(
            "{} {}",
            amount.strip_suffix(".0").unwrap_or(&amount),
            self.currency
        ));
        e.payload(
            json!({
                "invoiceId": self.id,
                "appointmentId": self.appointment_id,
                "status": self.status,
                "totalAmount": self.total_amount,
                "currency": self.currency,
                "paidAt": self.paid_at
            }),
            [("paymentCollectionMethod", self.payment_collection_method)],
        );
        e.subtitle = Some(self.status);
        e
    }
}

fn ids(h: &mut impl Host, s: Scope<'_>) -> Read<HashSet<String>> {
    Ok(s.select(h.appointments(s)?)
        .into_iter()
        .filter_map(|a| a.id)
        .collect())
}
pub(super) fn list(h: &mut impl Host, s: Scope<'_>, filter: Filter, limit: usize) -> Page {
    let [appointments, tasks, forms, docs, labs, invoices] = filter.include;
    let mut entries = Vec::new();
    // The appointment list and the link lookup fail independently. A failed
    // lookup leaves previously appended entries intact and can be retried.
    let mut linked = None;
    if appointments && let Ok(rows) = h.appointments(s) {
        entries.extend(s.select(rows).into_iter().map(|a| a.entry(h, s)));
        linked = ids(h, s).ok();
    }
    if tasks && let Ok(rows) = h.tasks(s) {
        entries.extend(s.select(rows).into_iter().map(|a| a.entry(h, s)));
    }
    if forms && let Ok(rows) = h.submissions(s) {
        entries.extend(s.select(rows).into_iter().map(|a| a.entry(h, s)));
    }
    if docs && let Ok(rows) = h.documents(s) {
        let docs = s.select(rows);
        let needs = docs
            .iter()
            .any(|d| d.appointment_id.as_ref().is_some_and(|id| !id.is_empty()));
        if needs && linked.is_none() {
            linked = ids(h, s).ok();
        }
        if !needs || linked.is_some() {
            for d in docs {
                if let Some(id) = &d.appointment_id
                    && !id.is_empty()
                    && !linked.as_ref().is_some_and(|set| set.contains(id))
                {
                    continue;
                }
                entries.push(d.entry(h, s));
            }
        }
    }
    if labs
        && let Ok(results) = h.idexx_results(s)
        && let Ok(orders) = h.idexx_orders(s)
    {
        let mut by_id = BTreeMap::new();
        for mut o in s.select(orders) {
            if let Some(id) = o.idexx_order_id.take()
                && !id.is_empty()
            {
                by_id.insert(id, o);
            }
        }
        entries.extend(s.select(results).into_iter().map(|a| a.entry(h, s, &by_id)));
    }
    if invoices && let Ok(rows) = h.invoices(s) {
        entries.extend(s.select(rows).into_iter().map(|a| a.entry(h, s)));
    }
    entries.sort_by(|a, b| {
        b.time
            .cmp(&a.time)
            .then_with(|| b.id.encode_utf16().cmp(a.id.encode_utf16()))
    });
    if let Some(c) = filter.cursor {
        entries.retain(|e| {
            e.time < c.time || (e.time == c.time && e.id.encode_utf16().lt(c.id.encode_utf16()))
        });
    }
    let next_cursor = (entries.len() > limit).then(|| cursor::encode(&entries[limit - 1]));
    entries.truncate(limit);
    let mut counts_by_type = BTreeMap::from(TYPES.map(|t| (t, 0)));
    for e in &entries {
        *counts_by_type.entry(e.r#type).or_default() += 1;
    }
    Page {
        summary: Summary {
            total_returned: entries.len(),
            counts_by_type,
        },
        entries,
        next_cursor,
    }
}
