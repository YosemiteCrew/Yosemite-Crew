//! The desktop mutation endpoint accepts uploads only.
use reqwest::{Url, blocking::Client, header::CONTENT_TYPE, redirect};
use std::time::Duration;
use yc_shared::sync::{Acknowledgement, ChangeBatch, Row, Transport};

const INVALID_ADDRESS: &str = "Invalid sync endpoint.";
const NO_ENDPOINT: &str = "no sync endpoint configured";

pub struct MutationUpload {
    endpoint: Option<Url>,
    client: Client,
}

fn address(base: &str) -> Result<Url, &'static str> {
    let mut url = Url::parse(base).map_err(|_| INVALID_ADDRESS)?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if !(url.scheme() == "https" || (url.scheme() == "http" && local))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(INVALID_ADDRESS);
    }
    url.path_segments_mut()
        .map_err(|_| INVALID_ADDRESS)?
        .pop_if_empty()
        .push("mutations");
    Ok(url)
}

impl MutationUpload {
    /// Create on the worker that owns the blocking sync engine.
    pub fn new(base: Option<&str>) -> Result<Self, &'static str> {
        let endpoint = base.filter(|s| !s.is_empty()).map(address).transpose()?;
        let mut builder = Client::builder();
        if endpoint.as_ref().is_some_and(|url| url.scheme() == "http") {
            builder = builder.no_proxy();
        }
        let client = builder
            .redirect(redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| "Unable to initialize sync.")?;
        Ok(Self { endpoint, client })
    }
}

impl Transport for MutationUpload {
    fn upsert_rows(&mut self, table: &str, rows: Vec<Row>) -> Result<Acknowledgement, String> {
        if table != "mutations" {
            return Err("Unregistered offline table".into());
        }
        let url = self.endpoint.as_ref().ok_or(NO_ENDPOINT)?;
        let payload = serde_json::to_vec(&rows).map_err(|e| e.to_string())?;
        let response = self
            .client
            .post(url.clone())
            .header(CONTENT_TYPE, "application/json")
            .body(payload)
            .send()
            .map_err(|error| error.without_url().to_string())?;
        Ok(Acknowledgement {
            success: response.status().is_success(),
            errors: None,
        })
    }

    fn fetch_changes(&mut self, _: &str, since: i64) -> Result<ChangeBatch, String> {
        Ok(ChangeBatch {
            rows: Vec::new(),
            through: since,
        })
    }
}
