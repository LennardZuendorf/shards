//! Per-launch capabilities for the native shell and the guarded browser-development proxy.
use std::collections::BTreeMap;
use std::io::{self, Read};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use axum::http::HeaderMap;
use tokio::sync::watch;

pub const BOOTSTRAP_FILE: &str = "core.ui-bootstrap";
pub const BOOTSTRAP_HEADER: &str = "x-shards-ui-bootstrap";
pub const SESSION_HEADER: &str = "x-shards-ui-session";

pub fn secret() -> io::Result<String> {
    let mut bytes = [0; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub struct UiSessions {
    bootstrap: String,
    sessions: Mutex<BTreeMap<String, Session>>,
}

struct Session {
    used: Instant,
    live: watch::Sender<()>,
    unix_events: Weak<()>,
}

/// A native grant observes an event-stream generation without keeping it alive.
#[derive(Clone)]
pub struct EventAuthority {
    streams: Weak<()>,
    revoked: watch::Receiver<()>,
}

impl EventAuthority {
    pub fn is_live(&self) -> bool {
        self.streams.strong_count() > 0 && self.revoked.has_changed().is_ok()
    }
}

impl UiSessions {
    pub fn new(bootstrap: String) -> Self {
        Self {
            bootstrap,
            sessions: Mutex::default(),
        }
    }

    pub fn issue(&self, headers: &HeaderMap) -> io::Result<Option<String>> {
        let presented = headers
            .get(BOOTSTRAP_HEADER)
            .map(|h| h.as_bytes())
            .unwrap_or_default();
        if self.bootstrap.len() != presented.len()
            || self
                .bootstrap
                .as_bytes()
                .iter()
                .zip(presented)
                .fold(0u8, |diff, (a, b)| diff | (a ^ b))
                != 0
        {
            return Ok(None);
        }
        let session = secret()?;
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| io::Error::other("session table unavailable"))?;
        // A dead client cannot consume a slot forever. Live event streams retain their slot.
        sessions.retain(|_, entry| {
            entry.live.receiver_count() > 0 || entry.used.elapsed() < Duration::from_secs(300)
        });
        if sessions.len() >= 256 {
            return Err(io::Error::other("too many live UI sessions"));
        }
        sessions.insert(
            session.clone(),
            Session {
                used: Instant::now(),
                live: watch::channel(()).0,
                unix_events: Weak::new(),
            },
        );
        Ok(Some(session))
    }

    pub fn subscribe(&self, headers: &HeaderMap) -> Option<watch::Receiver<()>> {
        let key = headers.get(SESSION_HEADER)?.to_str().ok()?;
        let mut sessions = self.sessions.lock().ok()?;
        let session = sessions.get_mut(key)?;
        session.used = Instant::now();
        Some(session.live.subscribe())
    }

    pub fn admits(&self, headers: &HeaderMap) -> bool {
        self.subscribe(headers).is_some()
    }

    /// Keep a generation alive only while at least one qualifying SSE body exists.
    pub fn subscribe_events(
        &self,
        headers: &HeaderMap,
        unix: bool,
    ) -> Option<(watch::Receiver<()>, Option<Arc<()>>)> {
        let key = headers.get(SESSION_HEADER)?.to_str().ok()?;
        let mut sessions = self.sessions.lock().ok()?;
        let session = sessions.get_mut(key)?;
        session.used = Instant::now();
        let stream = unix.then(|| {
            session.unix_events.upgrade().unwrap_or_else(|| {
                let stream = Arc::new(());
                session.unix_events = Arc::downgrade(&stream);
                stream
            })
        });
        Some((session.live.subscribe(), stream))
    }

    pub fn event_authority(&self, headers: &HeaderMap) -> Option<(String, EventAuthority)> {
        let key = headers.get(SESSION_HEADER)?.to_str().ok()?;
        let sessions = self.sessions.lock().ok()?;
        let session = sessions.get(key)?;
        let authority = EventAuthority {
            streams: session.unix_events.clone(),
            revoked: session.live.subscribe(),
        };
        authority.is_live().then(|| (key.to_owned(), authority))
    }

    pub fn revoke(&self, headers: &HeaderMap) -> bool {
        headers
            .get(SESSION_HEADER)
            .and_then(|h| h.to_str().ok())
            .and_then(|key| self.sessions.lock().ok()?.remove(key))
            .is_some()
    }

    pub fn close_all(&self) {
        self.sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn native_event_authority_expires_on_disconnect_and_revoke() {
        let sessions = UiSessions::new("bootstrap".to_owned());
        let mut headers = HeaderMap::new();
        headers.insert(BOOTSTRAP_HEADER, "bootstrap".parse().unwrap());
        let session = sessions.issue(&headers).unwrap().unwrap();
        headers.insert(SESSION_HEADER, session.parse().unwrap());

        let _loopback = sessions.subscribe_events(&headers, false).unwrap();
        assert!(sessions.event_authority(&headers).is_none());
        let first = sessions.subscribe_events(&headers, true).unwrap();
        let (_, authority) = sessions.event_authority(&headers).unwrap();
        let second = sessions.subscribe_events(&headers, true).unwrap();
        drop(first);
        assert!(authority.is_live());
        drop(second);
        assert!(!authority.is_live());

        let _new_generation = sessions.subscribe_events(&headers, true).unwrap();
        assert!(!authority.is_live());
        let (_, new_authority) = sessions.event_authority(&headers).unwrap();
        assert!(sessions.revoke(&headers));
        assert!(!new_authority.is_live());
    }
}
