//! Opt-in client for a resident core: `SHARDS_HOST_URL`.
//!
//! Spike contract, documented in `docs/spec/tech/architecture/tech-core-service-decision.md`:
//! when `SHARDS_HOST_URL` names a running `shards-host`, one machine-readable read verb is
//! answered by that process over `POST /api/call/{tool}` instead of reading the vault here.
//! Unset (or a verb this module does not cover) keeps the linked-core path byte-identical.
//!
//! Deliberately narrow:
//!
//! - loopback over plain HTTP only, because the token is a bearer secret;
//! - the same 0600 token file the host writes, read from `$SHARDS_HOST_TOKEN_FILE` or
//!   `~/.shards/run/host-<port>.token`; a CLI never talks to a core it cannot authenticate to;
//! - a 5 s wall clock, so a wedged core fails the client instead of hanging it;
//! - no fallback when the core is down. A read-only verb could fall back, but one path is easier
//!   to reason about, and a fallback for a write verb would be the split brain a resident core
//!   exists to prevent.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value as Json;

use crate::error::{Result, ShardsError};

/// The env var naming the resident core, e.g. `http://127.0.0.1:7878`.
pub const ENV_URL: &str = "SHARDS_HOST_URL";
/// The env var overriding where the host token is read from.
pub const ENV_TOKEN_FILE: &str = "SHARDS_HOST_TOKEN_FILE";

/// A wedged core must not hang a client forever.
const TIMEOUT: Duration = Duration::from_secs(5);

/// The resident core this process was told to use, if any.
pub fn url() -> Option<String> {
    std::env::var(ENV_URL)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// `POST /api/call/{tool}` and return the `value` half of the host envelope.
pub fn call(url: &str, tool: &str, args: &Json) -> Result<Json> {
    let (host, port) = parse_url(url).ok_or_else(|| {
        ShardsError::Validation(format!(
            "invalid {ENV_URL}: '{url}' (expected http://127.0.0.1:<port>)"
        ))
    })?;
    let token = token(port)?;
    let base = if host == "::1" {
        format!("http://[::1]:{port}")
    } else {
        format!("http://{host}:{port}")
    };
    post(&base, &token, tool, args)
}

/// Parse `http://<loopback>:<port>`, rejecting anything that would leak the token off-box.
fn parse_url(url: &str) -> Option<(String, u16)> {
    let rest = url.trim().trim_end_matches('/').strip_prefix("http://")?;
    let (host, port) = rest.rsplit_once(':')?;
    let port = port.parse::<u16>().ok()?;
    if port == 0 {
        return None;
    }
    let host = host.trim_start_matches('[').trim_end_matches(']');
    match host {
        "localhost" | "127.0.0.1" | "::1" => Some((host.to_string(), port)),
        _ => None,
    }
}

/// The host token: `$SHARDS_HOST_TOKEN_FILE`, else `~/.shards/run/host-<port>.token`.
fn token(port: u16) -> Result<String> {
    let path = token_path(port);
    let text = std::fs::read_to_string(&path).map_err(|e| {
        ShardsError::Io(std::io::Error::new(
            e.kind(),
            format!(
                "no resident core token at {} ({e}); is `shards-host` running on port {port}?",
                path.display()
            ),
        ))
    })?;
    Ok(text.trim().to_string())
}

fn token_path(port: u16) -> PathBuf {
    if let Ok(path) = std::env::var(ENV_TOKEN_FILE) {
        if !path.is_empty() {
            return PathBuf::from(path);
        }
    }
    let home = dirs::home_dir().unwrap_or_default();
    home.join(".shards")
        .join("run")
        .join(format!("host-{port}.token"))
}

/// One bounded JSON request against the core.
fn post(base: &str, token: &str, tool: &str, args: &Json) -> Result<Json> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(false)
        .build()
        .into();
    let target = format!("{base}/api/call/{tool}");
    let payload = serde_json::to_string(args).unwrap_or_else(|_| "{}".to_string());
    let response = agent
        .post(&target)
        .header("x-shards-client", "1")
        .header("x-shards-token", token)
        .header("content-type", "application/json")
        .send(payload.as_str());
    let mut response = response.map_err(|e| {
        ShardsError::Io(std::io::Error::other(format!(
            "resident core at {base} is unreachable ({e}); start `shards-host` or unset {ENV_URL}"
        )))
    })?;
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().map_err(|e| {
        ShardsError::Io(std::io::Error::other(format!(
            "resident core at {base} sent no readable body ({e})"
        )))
    })?;
    let body: Json = serde_json::from_str(&text).map_err(|e| {
        ShardsError::Validation(format!("resident core at {base} sent invalid JSON: {e}"))
    })?;
    match status {
        200 => body.get("value").cloned().ok_or_else(|| {
            ShardsError::Validation("resident core response has no 'value'".to_string())
        }),
        401 | 403 => Err(ShardsError::Validation(format!(
            "resident core refused the CLI token (HTTP {status}); restart shards-host"
        ))),
        422 => {
            let message = body
                .get("message")
                .and_then(Json::as_str)
                .unwrap_or("the resident core rejected the call");
            // The host wraps the CLI error envelope in `message`; surface its inner text.
            let inner = serde_json::from_str::<Json>(message).ok();
            let text = inner
                .as_ref()
                .and_then(|value| value.get("message"))
                .and_then(Json::as_str)
                .unwrap_or(message);
            Err(ShardsError::Validation(text.to_string()))
        }
        other => Err(ShardsError::Validation(format!(
            "resident core returned HTTP {other}"
        ))),
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice
)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    /// Serve exactly one request and return the request head to the test.
    fn serve_once(status: &str, body: &str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let status = status.to_string();
        let body = body.to_string();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                head.push_str(&line);
            }
            let len = head
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|value| value.trim().to_string())
                })
                .map(|value| value.parse::<usize>().unwrap())
                .unwrap_or(0);
            let mut sent = vec![0u8; len];
            reader.read_exact(&mut sent).unwrap();
            let response = format!(
                "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            head
        });
        (base, handle)
    }

    #[test]
    fn the_client_posts_the_tool_with_its_token_and_unwraps_value() {
        let (base, request) = serve_once("200 OK", r#"{"value":[{"id":"n-a"}],"list":true}"#);
        let value = post(&base, "tok-123", "shards_recent_activity", &Json::Null)
            .expect("the call succeeds");
        assert_eq!(value, serde_json::json!([{"id": "n-a"}]));
        let head = request.join().unwrap().to_ascii_lowercase();
        assert!(
            head.starts_with("post /api/call/shards_recent_activity "),
            "{head}"
        );
        assert!(head.contains("x-shards-client: 1"), "{head}");
        assert!(head.contains("x-shards-token: tok-123"), "{head}");
    }

    #[test]
    fn a_422_is_the_core_message_and_not_a_hang() {
        let (base, _request) = serve_once(
            "422 Unprocessable Entity",
            r#"{"kind":"domain","message":"no such task: t-x"}"#,
        );
        let err = post(&base, "tok", "shards_task_get", &Json::Null).unwrap_err();
        assert_eq!(err.to_string(), "no such task: t-x");
        assert_eq!(err.code(), 2);
    }

    #[test]
    fn a_nested_error_envelope_keeps_its_inner_message() {
        let (base, _request) = serve_once(
            "422 Unprocessable Entity",
            r#"{"kind":"domain","message":"{\"kind\":\"validation\",\"message\":\"unknown tool: 'x'\",\"next_action\":\"fix the input and retry\"}"}"#,
        );
        let err = post(&base, "tok", "shards_nope", &Json::Null).unwrap_err();
        assert_eq!(err.to_string(), "unknown tool: 'x'");
    }

    #[test]
    fn only_loopback_plain_http_is_accepted() {
        assert_eq!(
            parse_url("http://127.0.0.1:7878/"),
            Some(("127.0.0.1".to_string(), 7878))
        );
        assert_eq!(
            parse_url("http://localhost:9000"),
            Some(("localhost".to_string(), 9000))
        );
        assert_eq!(
            parse_url("http://[::1]:7878"),
            Some(("::1".to_string(), 7878))
        );
        assert_eq!(parse_url("https://127.0.0.1:7878"), None);
        assert_eq!(parse_url("http://10.0.0.5:7878"), None);
        assert_eq!(parse_url("http://127.0.0.1"), None);
    }

    #[test]
    fn a_missing_token_names_the_fix() {
        std::env::set_var(ENV_TOKEN_FILE, "/nonexistent/shards/host.token");
        let err = token(7878).unwrap_err();
        std::env::remove_var(ENV_TOKEN_FILE);
        assert_eq!(err.code(), 1);
        assert!(
            err.to_string()
                .contains("is `shards-host` running on port 7878?"),
            "{err}"
        );
    }
}
