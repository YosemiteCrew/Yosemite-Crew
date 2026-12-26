//! Open the scheduled call from a visit or an explicit call link.
use super::{Navigation, ecma_whitespace};
use reqwest::Url;
use serde_json::Value;

pub struct Intent {
    appointment: Option<String>,
    call: Option<String>,
    companion: Option<String>,
}

fn read(value: &Value, key: &str, error: &'static str) -> Result<Option<String>, &'static str> {
    let Some(raw) = value.get(key) else {
        return Ok(None);
    };
    let id = raw.as_str().ok_or(error)?.trim_matches(ecma_whitespace);
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
    {
        return Err(error);
    }
    Ok(Some(id.into()))
}

impl Intent {
    pub fn parse(raw: &Value) -> Result<Self, &'static str> {
        if !raw.is_null() && !raw.is_object() {
            return Err("invalid-telehealth-intent");
        }
        let appointment = read(raw, "appointmentId", "invalid-appointment-id")?;
        let call = read(raw, "callId", "invalid-call-id")?
            .or_else(|| appointment.as_ref().map(|id| format!("yc-appt-{id}")));
        let companion = read(raw, "companionId", "invalid-companion-id")?;
        Ok(Self {
            appointment,
            call,
            companion,
        })
    }
    pub fn destination(&self, config: &Navigation) -> Url {
        let mut url = config.start.join("/appointments").expect("web start page");
        {
            let mut params = url.query_pairs_mut();
            params
                .append_pair("action", "telehealth")
                .append_pair("provider", "getstream");
            for (key, value) in [
                ("callId", &self.call),
                ("appointmentId", &self.appointment),
                ("companionId", &self.companion),
            ] {
                if let Some(value) = value {
                    params.append_pair(key, value);
                }
            }
        }
        url
    }
    pub fn link(&self, config: &Navigation) -> String {
        let url = self.destination(config);
        format!(
            "yosemitecrew://appointments?{}",
            url.query().expect("call parameters")
        )
    }
}
