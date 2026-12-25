//! Blocking HTTPS with `ureq`.

use std::time::Duration;

/// Holds the token, which only ever becomes the `Authorization` header.
pub(crate) struct Transport {
    agent: ureq::Agent,
    base: String,
    token: String,
}

/// A response whose body has not been read yet.
pub(crate) struct Reply(ureq::http::Response<ureq::Body>);

impl Transport {
    /// How many times `client.rs` retries a 429.
    pub(crate) const RETRIES: u32 = super::super::client::MAX_RETRIES;

    pub(crate) fn new(base_url: &str, token: String) -> Transport {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .build();
        Transport {
            agent: config.into(),
            base: base_url.trim_end_matches('/').to_string(),
            token,
        }
    }

    /// A payload makes it a POST. The error names the cause, never the token.
    pub(crate) fn exchange(
        &self,
        path: &str,
        payload: Option<&str>,
    ) -> std::result::Result<Reply, String> {
        let url = format!("{}{}", self.base, path);
        let auth = format!("Bearer {}", self.token);
        let response = match payload {
            Some(text) => self
                .agent
                .post(&url)
                .header("Authorization", &auth)
                .header("Accept", "application/json")
                .header("Content-Type", "application/json")
                .send(text),
            None => self
                .agent
                .get(&url)
                .header("Authorization", &auth)
                .header("Accept", "application/json")
                .call(),
        };
        response.map(Reply).map_err(|error| error.to_string())
    }
}

impl Reply {
    pub(crate) fn status(&self) -> u16 {
        self.0.status().as_u16()
    }

    /// `Retry-After` in seconds, when the server sent one.
    pub(crate) fn retry_after_secs(&self) -> Option<u64> {
        self.0
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse().ok())
    }

    pub(crate) fn text(mut self) -> Option<String> {
        self.0.body_mut().read_to_string().ok()
    }
}
