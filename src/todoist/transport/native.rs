//! Blocking HTTPS with `ureq`.

use std::time::Duration;

use super::{Exchange, ExchangeReply};

/// Holds the token, which only ever becomes the `Authorization` header.
pub(crate) struct Transport {
    agent: ureq::Agent,
    base: String,
    token: String,
}

impl Transport {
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
}

impl Exchange for Transport {
    /// The error names the cause, never the token. Only a success body is read.
    fn exchange(
        &self,
        path: &str,
        payload: Option<&str>,
    ) -> std::result::Result<ExchangeReply, String> {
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
        let mut response = response.map_err(|error| error.to_string())?;
        let status = response.status().as_u16();
        let retry_after_secs = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse().ok());
        let body = if response.status().is_success() {
            response.body_mut().read_to_string().ok()
        } else {
            None
        };
        Ok(ExchangeReply {
            status,
            retry_after_secs,
            body,
        })
    }

    fn retries(&self) -> u32 {
        super::super::client::MAX_RETRIES
    }
}
