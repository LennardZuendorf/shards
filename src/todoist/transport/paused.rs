//! The hosted hub: the request goes into the special file `/run/http`, and the host pauses this
//! instance at the read while it fetches. The host adds the address and the token, waits out
//! rate limits, and ends the run instead of answering when it cannot fetch.

use std::io::{Read, Write};

use serde::Deserialize;
use serde_json::json;

use super::{Exchange, ExchangeReply};

const HTTP_FILE: &str = "/run/http";

/// Holds nothing: the address and the token never enter the module.
pub(crate) struct Transport;

#[derive(Deserialize)]
pub(crate) struct Reply {
    status: u16,
    body: String,
}

impl Transport {
    pub(crate) fn new(_base_url: &str, _token: String) -> Transport {
        Transport
    }
}

/// The host has already retried a 429, so the default of no retries applies.
impl Exchange for Transport {
    /// One open per request. A payload makes it a POST.
    fn exchange(
        &self,
        path: &str,
        payload: Option<&str>,
    ) -> std::result::Result<ExchangeReply, String> {
        let method = if payload.is_some() { "POST" } else { "GET" };
        let request = json!({ "method": method, "path": path, "body": payload }).to_string();
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(HTTP_FILE)
            .map_err(|error| error.to_string())?;
        file.write_all(request.as_bytes())
            .map_err(|error| error.to_string())?;
        let mut text = String::new();
        file.read_to_string(&mut text)
            .map_err(|error| error.to_string())?;
        let reply: Reply = serde_json::from_str(&text)
            .map_err(|_| "the host sent an unreadable reply".to_string())?;
        Ok(ExchangeReply {
            status: reply.status,
            retry_after_secs: None,
            body: Some(reply.body),
        })
    }
}
