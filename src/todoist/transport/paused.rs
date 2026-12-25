//! The hosted hub: the request goes into the special file `/run/http`, and the host pauses this
//! instance at the read while it fetches. The host adds the address and the token, waits out
//! rate limits, and ends the run instead of answering when it cannot fetch.

use std::io::{Read, Write};

use serde::Deserialize;
use serde_json::json;

const HTTP_FILE: &str = "/run/http";

/// Holds nothing: the address and the token never enter the module.
pub(crate) struct Transport;

#[derive(Deserialize)]
pub(crate) struct Reply {
    status: u16,
    body: String,
}

impl Transport {
    /// The host has already retried a 429.
    pub(crate) const RETRIES: u32 = 0;

    pub(crate) fn new(_base_url: &str, _token: String) -> Transport {
        Transport
    }

    /// One open per request. A payload makes it a POST.
    pub(crate) fn exchange(
        &self,
        path: &str,
        payload: Option<&str>,
    ) -> std::result::Result<Reply, String> {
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
        serde_json::from_str(&text).map_err(|_| "the host sent an unreadable reply".to_string())
    }
}

impl Reply {
    pub(crate) fn status(&self) -> u16 {
        self.status
    }

    pub(crate) fn retry_after_secs(&self) -> Option<u64> {
        None
    }

    pub(crate) fn text(self) -> Option<String> {
        Some(self.body)
    }
}
