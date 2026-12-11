//! A job is scoped to the authenticated caller on this daemon launch. Completed replies are
//! cheap to poll again if a response was lost. Running work is never evicted.
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use shards::core_client::MAX_REPLY_BYTES;

const RETENTION: Duration = Duration::from_secs(300);
const MAX_JOBS: usize = 32;
const MAX_RETAINED_BYTES: usize = 64 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Jobs(Mutex<BTreeMap<String, Job>>);

struct Job {
    scope: [u8; 32],
    reply: Option<(Instant, StatusCode, Bytes)>,
}

pub(super) fn scope(tool: &str, headers: &HeaderMap) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(tool.as_bytes());
    for name in [
        "x-shards-surface",
        "x-shards-mcp-profile",
        "x-shards-actor",
        "x-shards-mcp-client",
        "x-shards-ui-session",
    ] {
        hash.update([0]);
        if let Some(value) = headers.get(name) {
            hash.update(value.as_bytes());
        }
    }
    hash.finalize().into()
}

impl Jobs {
    pub(super) fn reserve(&self, id: &str, scope: [u8; 32]) -> bool {
        let mut jobs = self.0.lock().unwrap_or_else(|p| p.into_inner());
        jobs.retain(|_, job| {
            job.reply
                .as_ref()
                .is_none_or(|(time, _, _)| time.elapsed() < RETENTION)
        });
        if jobs.contains_key(id) {
            return false;
        }
        while jobs.len() >= MAX_JOBS {
            if !evict_oldest(&mut jobs) {
                return false;
            }
        }
        jobs.insert(id.to_owned(), Job { scope, reply: None });
        true
    }

    pub(super) fn complete(&self, id: &str, status: StatusCode, value: &Value, mutation: bool) {
        let encoded = serde_json::to_vec(value);
        let (status, bytes) = match encoded {
            Ok(bytes) if bytes.len() <= MAX_REPLY_BYTES => (status, Bytes::from(bytes)),
            _ if mutation => (
                StatusCode::GATEWAY_TIMEOUT,
                Bytes::from_static(br#"{"kind":"outcome_unknown","code":1,"message":"job result exceeded its retention limit; reconcile before retrying"}"#),
            ),
            _ => (
                StatusCode::BAD_GATEWAY,
                Bytes::from_static(br#"{"kind":"result_too_large","code":1,"message":"read result exceeded the daemon reply limit"}"#),
            ),
        };
        let mut jobs = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let mut retained = jobs
            .values()
            .filter_map(|j| j.reply.as_ref())
            .map(|r| r.2.len())
            .sum::<usize>();
        while retained.saturating_add(bytes.len()) > MAX_RETAINED_BYTES {
            let Some(released) = oldest(&jobs)
                .and_then(|k| jobs.remove(&k))
                .and_then(|j| j.reply)
            else {
                break;
            };
            retained = retained.saturating_sub(released.2.len());
        }
        if let Some(job) = jobs.get_mut(id) {
            job.reply = Some((Instant::now(), status, bytes));
        }
    }

    pub(super) fn poll(&self, id: &str, scope: [u8; 32]) -> Response {
        let mut jobs = self.0.lock().unwrap_or_else(|p| p.into_inner());
        jobs.retain(|_, job| {
            job.reply
                .as_ref()
                .is_none_or(|(time, _, _)| time.elapsed() < RETENTION)
        });
        match jobs.get(id).filter(|j| j.scope == scope) {
            Some(Job {
                reply: Some((_, status, bytes)),
                ..
            }) => (
                *status,
                [("content-type", "application/json")],
                bytes.clone(),
            )
                .into_response(),
            Some(_) => (StatusCode::ACCEPTED, Json(json!({"job":id}))).into_response(),
            None => super::envelope(
                StatusCode::NOT_FOUND,
                "job_unavailable",
                1,
                "unknown or expired job".into(),
            ),
        }
    }
}

fn oldest(jobs: &BTreeMap<String, Job>) -> Option<String> {
    jobs.iter()
        .filter_map(|(id, job)| job.reply.as_ref().map(|r| (r.0, id)))
        .min()
        .map(|(_, id)| id.clone())
}

fn evict_oldest(jobs: &mut BTreeMap<String, Job>) -> bool {
    oldest(jobs).is_some_and(|id| jobs.remove(&id).is_some())
}
