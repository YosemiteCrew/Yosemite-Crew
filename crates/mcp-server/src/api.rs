use crate::result;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::{Client, Url, header::HeaderValue, redirect};
use rmcp::model::JsonObject;
use std::{env, time::Duration};

const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');
const QUERY_VALUE: &AsciiSet = &COMPONENT.remove(b':').remove(b',').remove(b'$');
const BASE_ERROR: &str = "Check YC_API_BASE_URL and that the backend is running.";
const KEY_ERROR: &str = "YC_API_KEY environment variable is required. Create an API key in the Yosemite Crew developer portal (/developers/api-keys) and set YC_API_KEY in the MCP server configuration.";

pub struct Api {
    base: Url,
    client: Client,
    authorization: HeaderValue,
}

fn transport_error(error: reqwest::Error) -> String {
    let detail = if error.is_timeout() {
        "timeout of 30000ms exceeded".to_owned()
    } else {
        error.without_url().to_string()
    };
    format!("Could not reach the Yosemite Crew API: {detail}. {BASE_ERROR}")
}

fn field<'a>(args: &'a JsonObject, key: &str) -> Result<&'a str, &'static str> {
    args.get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or("Missing required identifier.")
}

fn filters(url: &mut Url, args: &JsonObject) {
    let mut pairs = Vec::new();
    for name in ["from", "to", "status", "limit", "cursor"] {
        if let Some(value) = args.get(name) {
            if let Some(s) = value.as_str() {
                let encoded = utf8_percent_encode(s, QUERY_VALUE)
                    .to_string()
                    .replace("%20", "+");
                pairs.push(format!("{name}={encoded}"));
            } else if let Some(n) = value.as_f64() {
                pairs.push(format!("{name}={n}"));
            }
        }
    }
    if !pairs.is_empty() {
        url.set_query(Some(&pairs.join("&")));
    }
}

impl Api {
    pub fn new() -> Result<Self, &'static str> {
        let key = env::var("YC_API_KEY").map_err(|_| KEY_ERROR)?;
        if key.is_empty() {
            return Err(KEY_ERROR);
        }
        let mut authorization =
            HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| KEY_ERROR)?;
        authorization.set_sensitive(true);
        let configured =
            env::var("YC_API_BASE_URL").unwrap_or_else(|_| "http://localhost:4000".into());
        let base = Url::parse(&configured).map_err(|_| BASE_ERROR)?;
        let local = matches!(base.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if base.scheme() == "http" && !local {
            return Err(
                "Use an HTTPS address for YC_API_BASE_URL when connecting to another computer.",
            );
        }
        if !matches!(base.scheme(), "https" | "http")
            || !base.username().is_empty()
            || base.password().is_some()
            || base.query().is_some()
            || base.fragment().is_some()
        {
            return Err(BASE_ERROR);
        }
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(redirect::Policy::none())
            .build()
            .map_err(|_| BASE_ERROR)?;
        Ok(Self {
            base,
            client,
            authorization,
        })
    }

    pub async fn read(&self, name: &str, args: &JsonObject) -> Result<String, String> {
        let (endpoint, practice) = match name {
            "list_organizations" => ("organizations", None),
            "get_usage" => ("usage", None),
            "list_appointments" | "get_appointment" => {
                ("appointments", Some(field(args, "organisationId")?))
            }
            _ => return Err(format!("MCP error -32602: Tool {name} not found")),
        };
        let mut url = self.base.clone();
        let mut path = format!(
            "{}/v1/developer/{endpoint}",
            url.path().trim_end_matches('/')
        );
        if name == "get_appointment" {
            let id = field(args, "appointmentId")?;
            if matches!(id, "." | "..") {
                return Err("Invalid appointment id.".into());
            }
            path.push('/');
            path.push_str(&utf8_percent_encode(id, COMPONENT).to_string());
        }
        url.set_path(&path);
        if name == "list_appointments" {
            filters(&mut url, args);
        }
        let mut request = self
            .client
            .get(url)
            .header("Authorization", self.authorization.clone())
            .header("Content-Type", "application/json");
        if let Some(id) = practice {
            request = request.header(
                "x-org-id",
                HeaderValue::from_str(id).map_err(|_| "Invalid organisation id.")?,
            );
        }
        let response = request.send().await.map_err(transport_error)?;
        let status = response.status();
        let bytes = response.bytes().await.map_err(transport_error)?;
        let body = String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes));
        let payload = serde_json::from_str(&body)
            .unwrap_or_else(|_| serde_json::Value::String(body.into_owned()));
        if !status.is_success() {
            return Err(result::failure(
                status.as_u16(),
                &payload,
                practice.is_some(),
            ));
        }
        Ok(result::pretty(&payload))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[tokio::test(flavor = "current_thread")]
    async fn stalled_practice_reports_the_client_timeout_without_request_details() {
        // Keep the connection open without sending a response.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = Url::parse(&format!(
            "http://{}/practice/",
            listener.local_addr().unwrap()
        ))
        .unwrap();
        let api = Api {
            base,
            client: Client::builder()
                .no_proxy()
                .timeout(Duration::from_millis(100))
                .build()
                .unwrap(),
            authorization: HeaderValue::from_static("Bearer synthetic"),
        };
        let mut args = JsonObject::new();
        args.insert("organisationId".into(), "clinic".into());
        args.insert("cursor".into(), "private-page".into());
        let error = api.read("list_appointments", &args).await.unwrap_err();
        assert_eq!(
            error,
            "Could not reach the Yosemite Crew API: timeout of 30000ms exceeded. Check YC_API_BASE_URL and that the backend is running."
        );
    }
}
