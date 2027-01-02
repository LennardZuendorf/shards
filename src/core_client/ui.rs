//! Local desktop admission and its streaming lease.
use super::{refusal, CoreClient, CoreClientError, Secret, PROTOCOL, VERSION};
use serde_json::{json, Value};
use std::fs::OpenOptions;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

impl CoreClient {
    pub fn admit_ui(&self, bootstrap_file: &Path) -> Result<Self, CoreClientError> {
        let secret = self.read_ui_bootstrap(bootstrap_file)?;
        let issued = self.ui_json(
            "POST",
            "/api/ui/session",
            &format!("x-shards-ui-bootstrap: {}\r\n", secret.0),
            &json!({}),
        )?;
        let session = issued["session"]
            .as_str()
            .filter(|s| valid_secret(s))
            .ok_or(CoreClientError::TokenRejected)?;
        Ok(self.clone().with_ui_session(session))
    }

    fn read_ui_bootstrap(&self, bootstrap_file: &Path) -> Result<Secret, CoreClientError> {
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
            )
            .open(bootstrap_file)
            .map_err(|_| CoreClientError::TokenMissing {
                path: bootstrap_file.into(),
            })?;
        let meta = file
            .metadata()
            .map_err(|e| self.io_failure("bootstrap", e))?;
        if !meta.is_file()
            || meta.uid() != self.peer_uid
            || meta.mode() & 0o777 != 0o600
            || meta.len() != 64
        {
            return Err(CoreClientError::Protocol(
                "invalid protected UI bootstrap file".into(),
            ));
        }
        let mut secret = String::new();
        Read::by_ref(&mut file)
            .take(65)
            .read_to_string(&mut secret)
            .map_err(|e| self.io_failure("bootstrap", e))?;
        if !valid_secret(&secret) {
            return Err(CoreClientError::TokenRejected);
        }
        Ok(Secret(secret))
    }

    /// Negotiate native control after the Unix desktop event lease is open.
    pub fn native_agent(
        &self,
        bootstrap_file: &Path,
    ) -> Result<NativeAgentClient, CoreClientError> {
        if self.tcp.is_some()
            || self.ui_session.is_none()
            || self.binding.get().is_none()
            || self.instance.get().is_none()
        {
            return Err(CoreClientError::TokenRejected);
        }
        let native = NativeAgentClient {
            client: self.clone(),
            secret: self.read_ui_bootstrap(bootstrap_file)?,
        };
        if !native
            .client
            .discover(&native.header())?
            .contains(NATIVE_AGENT_CAPABILITY)
        {
            return Err(CoreClientError::Protocol(
                "native agent control is unavailable".into(),
            ));
        }
        Ok(native)
    }

    pub fn release_ui(&self) -> Result<(), CoreClientError> {
        self.ui_json("DELETE", "/api/ui/session", "", &Value::Null)
            .map(|_| ())
    }

    pub fn ui_open_path(&self, path: &str) -> Result<std::path::PathBuf, CoreClientError> {
        let reply = self.ui_json("POST", "/api/ui/open-path", "", &json!({"path":path}))?;
        reply["path"]
            .as_str()
            .map(Into::into)
            .ok_or_else(|| CoreClientError::Protocol("missing open path".into()))
    }

    fn ui_json(
        &self,
        method: &str,
        path: &str,
        headers: &str,
        value: &Value,
    ) -> Result<Value, CoreClientError> {
        if self.tcp.is_none() {
            self.check_socket_owner()?;
        }
        let token = self.read_token()?;
        let (status, body) = self.send(
            method,
            path,
            &token,
            &format!("{headers}content-type: application/json\r\n"),
            value.to_string().as_bytes(),
        )?;
        if status != 200 {
            return Err(refusal(status, &body));
        }
        serde_json::from_slice(&body).map_err(|e| CoreClientError::Protocol(e.to_string()))
    }

    /// The daemon serves close-delimited HTTP/1.0 here; no chunk framing enters the SSE parser.
    pub fn ui_events(&self) -> Result<(EventReader, StopEvents), CoreClientError> {
        let session = self
            .ui_session
            .as_ref()
            .ok_or(CoreClientError::TokenRejected)?;
        self.event_stream(
            "GET",
            "/api/events",
            &format!("x-shards-ui-session: {}\r\n", session.0),
            "",
        )
    }

    pub fn watch_events(
        &self,
        args: &crate::cli::WatchArgs,
        quiet: bool,
    ) -> Result<(EventReader, StopEvents), CoreClientError> {
        self.event_stream(
            "POST",
            "/api/watch",
            "x-shards-surface: cli\r\n",
            &json!({"args":args,"quiet":quiet}).to_string(),
        )
    }

    fn event_stream(
        &self,
        method: &str,
        path: &str,
        headers: &str,
        body: &str,
    ) -> Result<(EventReader, StopEvents), CoreClientError> {
        if self.tcp.is_none() {
            self.check_socket_owner()?;
        }
        let token = self.read_token()?;
        let binding_header = self.binding_header();
        let request = format!("{method} {path} HTTP/1.0\r\nHost: localhost\r\nx-shards-client: 1\r\nx-shards-version: {VERSION}\r\nx-shards-protocol: {PROTOCOL}\r\nx-shards-vault: {}\r\nx-shards-token: {token}\r\n{binding_header}{headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",self.vault,body.len());
        let subscription = match &self.tcp {
            Some((host, port)) => {
                TcpStream::connect((host.as_str(), *port)).and_then(|mut stream| {
                    stream.set_read_timeout(Some(self.deadline))?;
                    stream.set_write_timeout(Some(self.deadline))?;
                    stream.write_all(request.as_bytes())?;
                    let socket = stream.try_clone()?;
                    EventReader::admit(stream, StopEvents::Tcp(socket))
                })
            }
            None => UnixStream::connect(&self.socket).and_then(|mut stream| {
                stream.set_read_timeout(Some(self.deadline))?;
                stream.set_write_timeout(Some(self.deadline))?;
                stream.write_all(request.as_bytes())?;
                let socket = stream.try_clone()?;
                EventReader::admit(stream, StopEvents::Unix(socket))
            }),
        };
        subscription.map_err(|error| {
            error
                .downcast::<CoreClientError>()
                .unwrap_or_else(|io_error| self.io_failure("event subscription", io_error))
        })
    }
}

pub const NATIVE_AGENT_CAPABILITY: &str = "native.agent.v1";
pub const NATIVE_BOOTSTRAP_FILE: &str = "core.native-bootstrap";

/// A Unix-only desktop client. The private credential is sent on native discovery and control.
pub struct NativeAgentClient {
    client: CoreClient,
    secret: Secret,
}

impl NativeAgentClient {
    fn header(&self) -> String {
        format!("x-shards-native: {}\r\n", self.secret.0)
    }

    pub fn request(&self, request: &Value) -> Result<Value, CoreClientError> {
        self.client
            .ui_json("POST", "/api/native/agent", &self.header(), request)
    }
}

fn valid_secret(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub enum StopEvents {
    Unix(UnixStream),
    Tcp(TcpStream),
}

impl StopEvents {
    fn set_read_timeout(&self, timeout: Duration) -> io::Result<()> {
        match self {
            Self::Unix(s) => s.set_read_timeout(Some(timeout)),
            Self::Tcp(s) => s.set_read_timeout(Some(timeout)),
        }
    }
}

impl Drop for StopEvents {
    fn drop(&mut self) {
        let _ = match self {
            Self::Unix(s) => s.shutdown(Shutdown::Both),
            Self::Tcp(s) => s.shutdown(Shutdown::Both),
        };
    }
}

pub struct EventReader {
    input: Box<dyn BufRead + Send>,
}

impl EventReader {
    fn admit(
        stream: impl Read + Send + 'static,
        stop: StopEvents,
    ) -> io::Result<(Self, StopEvents)> {
        let mut reader = Self {
            input: Box::new(BufReader::new(stream)),
        };
        let line = reader.line(8192)?;
        let status = line
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse::<u16>().ok())
            .ok_or_else(|| io::Error::other("invalid event subscription status"))?;
        let mut content_length = None;
        let mut sse = false;
        for _ in 0..64 {
            let header = reader.line(8192)?;
            if header.trim().is_empty() {
                if status != 200 {
                    let mut body = Vec::new();
                    if let Some(size) = content_length.filter(|n| *n <= 8192) {
                        body.resize(size, 0);
                        reader.input.read_exact(&mut body)?;
                    }
                    return Err(io::Error::other(refusal(status, &body)));
                }
                if !sse {
                    return Err(io::Error::other("expected an event stream"));
                }
                // The server sends a heartbeat every 15 s.
                stop.set_read_timeout(Duration::from_secs(40))?;
                return Ok((reader, stop));
            }
            if let Some((key, value)) = header.split_once(':') {
                if key.eq_ignore_ascii_case("content-length") {
                    content_length = value.trim().parse::<usize>().ok();
                }
                if key.eq_ignore_ascii_case("content-type")
                    && value.trim().starts_with("text/event-stream")
                {
                    sse = true;
                }
            }
        }
        Err(io::Error::other("too many event stream headers"))
    }

    pub fn next_change(&mut self) -> io::Result<Value> {
        loop {
            let line = self.line(4 * 1024 * 1024)?;
            if let Some(data) = line.strip_prefix("data:") {
                return serde_json::from_str(data.trim()).map_err(io::Error::other);
            }
        }
    }

    fn line(&mut self, max: u64) -> io::Result<String> {
        let mut line = String::new();
        let size = self.input.by_ref().take(max + 1).read_line(&mut line)?;
        if size == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "event stream closed",
            ));
        }
        if size as u64 > max {
            return Err(io::Error::other("oversized event stream line"));
        }
        Ok(line)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn event_stream_reports_the_daemons_observer_error() {
        let body = r#"{"kind":"observer_unavailable","message":"watch limit exhausted"}"#;
        let response = format!(
            "HTTP/1.0 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()
        );
        let (socket, _peer) = UnixStream::pair().unwrap();
        let result = EventReader::admit(std::io::Cursor::new(response), StopEvents::Unix(socket));
        assert!(result
            .err()
            .unwrap()
            .to_string()
            .contains("watch limit exhausted"));
    }
}
