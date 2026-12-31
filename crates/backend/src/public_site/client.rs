//! Transport for the requests built inside the public site routes.
use super::{Reply, Site};
use http::{Request, Response};
use reqwest::{Client, ClientBuilder, redirect, retry};
use std::time::Duration;

const MAX_BYTES: usize = 2 * 1024 * 1024;

/// Construct once per host. Clones share connections, never response bodies.
#[derive(Clone)]
pub struct SiteClient {
    http: Client,
    #[cfg(test)]
    fixture: Option<std::sync::Arc<tests::Fixture>>,
}

fn builder() -> ClientBuilder {
    Client::builder()
        .no_proxy()
        .redirect(redirect::Policy::none())
        .retry(retry::never())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(6))
        .pool_idle_timeout(Duration::from_secs(30))
        .pool_max_idle_per_host(4)
}

impl SiteClient {
    pub fn new() -> Result<Self, reqwest::Error> {
        Ok(Self {
            http: builder().https_only(true).build()?,
            #[cfg(test)]
            fixture: None,
        })
    }

    /// Dispatch an incoming request. Only Site constructs upstream URLs and headers.
    /// Requires a Tokio runtime with I/O and time enabled.
    pub async fn read<B>(
        &self,
        site: &Site<'_>,
        request: &Request<B>,
        now_ms: i64,
    ) -> Option<Reply> {
        site.read(request, now_ms, |upstream| self.fetch(upstream))
            .await
    }

    async fn fetch(&self, upstream: Request<()>) -> Result<Reply, ()> {
        let (parts, ()) = upstream.into_parts();
        let url = parts.uri.to_string();
        #[cfg(test)]
        let url = tests::local(self.fixture.as_deref(), &url);

        let mut response = self
            .http
            .get(url)
            .headers(parts.headers)
            .send()
            .await
            .map_err(|_| ())?;
        let status = response.status();
        if !status.is_success() {
            return Err(());
        }
        // Count decoded bytes, including when a compressed or chunked response
        // has no useful Content-Length. Never return a truncated JSON prefix.
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| ())? {
            if chunk.len() > MAX_BYTES - body.len() {
                return Err(());
            }
            body.extend_from_slice(&chunk);
        }
        let mut reply = Response::new(body);
        *reply.status_mut() = status;
        Ok(reply)
    }
}

#[cfg(test)]
mod tests;
