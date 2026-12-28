use super::*;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Visits {
    pub appointment_ids: Vec<String>,
    pub encounter_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VitalRecord {
    pub id: String,
    pub status: String,
    pub appointment_id: Option<String>,
    pub encounter_id: Option<String>,
    pub measured_at: Date,
    pub recorded_by: Option<String>,
    pub recorded_by_display: Option<String>,
    /// Object.entries order. A non-object or array has no readings.
    pub vitals: Vec<(String, Value)>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Monitoring {
    pub id: String,
    pub admission_id: Option<String>,
    pub encounter_id: Option<String>,
    pub observed_at: Date,
    pub observed_by: Option<String>,
    pub temperature: Option<f64>,
    pub temperature_unit: Option<String>,
    pub heart_rate: Option<f64>,
    pub respiratory_rate: Option<f64>,
    pub spo2: Option<f64>,
    pub blood_pressure_systolic: Option<f64>,
    pub blood_pressure_diastolic: Option<f64>,
    pub etco2: Option<f64>,
    pub pain_score: Option<f64>,
    pub crt_secs: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct Vitals {
    pub entries: Vec<Reading>,
    pub truncated: bool,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    pub measured_at: Date,
    pub recorded_by: Option<String>,
    pub recorded_by_display: Option<String>,
    pub source: VitalSource,
    pub measurements: Vec<Measurement>,
}
#[derive(Debug, Serialize)]
#[serde(
    tag = "type",
    rename_all = "SCREAMING_SNAKE_CASE",
    rename_all_fields = "camelCase"
)]
pub enum VitalSource {
    VitalRecord {
        id: String,
        appointment_id: Option<String>,
        encounter_id: Option<String>,
        status: String,
    },
    InpatientMonitoring {
        id: String,
        admission_id: Option<String>,
        encounter_id: Option<String>,
    },
}
#[derive(Debug, Serialize)]
pub struct Measurement {
    pub code: String,
    pub value: Value,
    pub unit: Option<&'static str>,
}

fn unit(key: &str) -> Option<&'static str> {
    Some(match key {
        "tempC" => "°C",
        "tempF" => "°F",
        "weightKg" => "kg",
        "weightLbs" => "lb",
        "heartRateBpm" => "beats/min",
        "respRateBpm" => "breaths/min",
        "crtSec" => "s",
        "bcs" | "painScore" => "score",
        _ => return None,
    })
}

impl VitalRecord {
    fn eligible(&self, v: &Visits) -> bool {
        (self.appointment_id.is_some() || self.encounter_id.is_some())
            && self
                .appointment_id
                .as_ref()
                .is_none_or(|id| !id.is_empty() && v.appointment_ids.contains(id))
            && self
                .encounter_id
                .as_ref()
                .is_none_or(|id| !id.is_empty() && v.encounter_ids.contains(id))
    }
    fn reading(self) -> Reading {
        let measurements = self
            .vitals
            .into_iter()
            .filter_map(|(code, raw)| {
                let value = match raw {
                    Value::Number(_) => raw,
                    Value::String(s) if !trim(&s).is_empty() => Value::from(trim(&s)),
                    _ => return None,
                };
                Some(Measurement {
                    unit: unit(&code),
                    code,
                    value,
                })
            })
            .collect();
        Reading {
            measured_at: self.measured_at,
            recorded_by: self.recorded_by,
            recorded_by_display: self.recorded_by_display,
            source: VitalSource::VitalRecord {
                id: self.id,
                appointment_id: self.appointment_id,
                encounter_id: self.encounter_id,
                status: self.status,
            },
            measurements,
        }
    }
}
impl Monitoring {
    fn reading(self) -> Reading {
        let temp = match self.temperature_unit.as_deref() {
            Some("C") => "tempC",
            Some("F") => "tempF",
            _ => "temp",
        };
        let measurements = [
            (temp, self.temperature, unit(temp)),
            ("heartRateBpm", self.heart_rate, Some("beats/min")),
            ("respRateBpm", self.respiratory_rate, Some("breaths/min")),
            ("crtSec", self.crt_secs, Some("s")),
            ("painScore", self.pain_score, Some("score")),
            ("spo2", self.spo2, Some("%")),
            (
                "bloodPressureSystolic",
                self.blood_pressure_systolic,
                Some("mmHg"),
            ),
            (
                "bloodPressureDiastolic",
                self.blood_pressure_diastolic,
                Some("mmHg"),
            ),
            ("etco2", self.etco2, Some("mmHg")),
        ]
        .into_iter()
        .filter_map(|(code, n, unit)| {
            let n = n.filter(|v| v.is_finite())?;
            Some(Measurement {
                code: code.into(),
                value: if n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0 {
                    Value::from(n as i64)
                } else {
                    Value::from(n)
                },
                unit,
            })
        })
        .collect();
        Reading {
            measured_at: self.observed_at,
            recorded_by: self.observed_by,
            recorded_by_display: None,
            source: VitalSource::InpatientMonitoring {
                id: self.id,
                admission_id: self.admission_id,
                encounter_id: self.encounter_id,
            },
            measurements,
        }
    }
}

pub(super) fn list(h: &mut impl Host, s: Scope<'_>, limit: usize, inpatient: bool) -> Read<Vitals> {
    let take = limit + 1;
    let visits = Visits {
        appointment_ids: s.select(h.appointment_ids(s)?),
        encounter_ids: s.select(h.encounter_ids(s)?),
    };
    let records = s.select(h.vital_records(s, &visits, take)?);
    let monitor = if inpatient {
        s.select(h.monitoring(s, take)?)
    } else {
        Vec::new()
    };
    let eligible: Vec<_> = records
        .into_iter()
        .filter(|r| r.eligible(&visits))
        .take(take)
        .collect();
    let filled = eligible.len() == take || monitor.len() >= take;
    let mut entries: Vec<_> = eligible
        .into_iter()
        .map(VitalRecord::reading)
        .chain(monitor.into_iter().take(take).map(Monitoring::reading))
        .filter(|r| !r.measurements.is_empty())
        .collect();
    entries.sort_by(|a, b| h.collate(b.measured_at.as_iso(), a.measured_at.as_iso()));
    let truncated = filled || entries.len() > limit;
    entries.truncate(limit);
    Ok(Vitals { entries, truncated })
}
