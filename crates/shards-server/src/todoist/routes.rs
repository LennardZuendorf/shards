//! `PUT /sync/todoist` and `POST /sync/todoist/run`, for a linked laptop.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{post, put};
use axum::{Json, Router};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, value::RawValue, Number};

use super::{cause, enabled, record};
use crate::http::json_object;
use crate::hub::{refused, Grant, Hub, Slot, TodoistSettings, Vault, WriteError};

/// The largest integer a JSON number holds exactly.
const MAX_INTERVAL_SECS: f64 = 9_007_199_254_740_991.0;

pub(crate) fn routes() -> Router<Arc<Hub>> {
    let missing = || async { refused(StatusCode::NOT_FOUND, "not found") };
    Router::new()
        .route("/sync/todoist", put(set).fallback(missing))
        .route("/sync/todoist/run", post(run_now).fallback(missing))
}

fn failed(error: WriteError) -> Response {
    if let WriteError::Core(error) = &error {
        return refused(StatusCode::BAD_REQUEST, &error.to_string());
    }
    let status = match error {
        WriteError::Full | WriteError::DiskFull => StatusCode::INSUFFICIENT_STORAGE,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    eprintln!("shards-server: a Todoist call failed: {}", error.kind());
    refused(status, cause(&error))
}

struct Wanted {
    enabled: bool,
    projects: Vec<String>,
    interval_secs: u64,
}

fn parse(raw: &[u8]) -> Result<Wanted, &'static str> {
    // Keep the existing field errors and ignore extensions from newer clients.
    #[derive(Deserialize)]
    struct SettingsBody<'a> {
        #[serde(borrow)]
        enabled: &'a RawValue,
        #[serde(borrow)]
        projects: &'a RawValue,
        #[serde(borrow)]
        interval_secs: &'a RawValue,
    }

    let body: SettingsBody =
        json_object(raw).ok_or("the body must be {enabled, projects, interval_secs}")?;
    let enabled = serde_json::from_str::<bool>(body.enabled.get())
        .map_err(|_| "enabled must be true or false")?;
    let projects = serde_json::from_str::<Vec<String>>(body.projects.get())
        .map_err(|_| "projects must be a list of names")?;
    let interval = serde_json::from_str::<Number>(body.interval_secs.get())
        .ok()
        .and_then(|number| number.as_f64())
        .filter(|n| n.fract() == 0.0 && (0.0..=MAX_INTERVAL_SECS).contains(n))
        .ok_or("interval_secs must be 0 or more")?;
    Ok(Wanted {
        enabled,
        projects,
        interval_secs: interval as u64,
    })
}

/// Store the settings for `device`, or say why not.
fn store(
    vault: &mut Vault,
    wanted: Wanted,
    device: String,
) -> Result<Option<Response>, WriteError> {
    if let Some(now) = vault.todoist_settings()? {
        let owner = now.device.filter(|owner| now.enabled && *owner != device);
        if owner.map_or(Ok(false), |owner| vault.device_connected(&owner))? {
            let message = "another device turned Todoist on; only it can change it";
            return Ok(Some(refused(StatusCode::CONFLICT, message)));
        }
    }
    let settings = TodoistSettings {
        enabled: wanted.enabled,
        projects: wanted.projects,
        interval_secs: wanted.interval_secs,
        device: Some(device),
    };
    vault.check_todoist(&settings)?;
    vault.store_todoist(&settings, Utc::now().timestamp_millis())?;
    Ok(None)
}

async fn set(
    State(hub): State<Arc<Hub>>,
    Extension(grant): Extension<Grant>,
    Extension(slot): Extension<Slot>,
    raw: Bytes,
) -> Response {
    let wanted = match parse(&raw) {
        Ok(wanted) => wanted,
        Err(message) => return refused(StatusCode::BAD_REQUEST, message),
    };
    let enabled = wanted.enabled;
    let reply = json!({
        "enabled": enabled,
        "projects": wanted.projects,
        "interval_secs": wanted.interval_secs,
    });
    let stored = hub.call(slot, move |vault| store(vault, wanted, grant.name));
    match stored.await {
        Ok(Ok(None)) => {}
        Ok(Ok(Some(refusal))) => return refusal,
        Ok(Err(error)) => return failed(error),
        Err(_) => return refused(StatusCode::INTERNAL_SERVER_ERROR, "the hub failed"),
    }
    hub.todoist_wake().notify_one();
    // The laptop takes over next, so nothing may still be running here. A task of its own,
    // so that a caller that goes away does not leave the status behind.
    if !enabled && tokio::spawn(switched_off(hub)).await.is_err() {
        return refused(StatusCode::INTERNAL_SERVER_ERROR, "the hub failed");
    }
    Json(reply).into_response()
}

/// Wait for the run, then record that Todoist is off, unless it was switched on again.
async fn switched_off(hub: Arc<Hub>) {
    let _after = hub.todoist_turn().lock().await;
    let mut vault = hub.vault().lock_owned().await;
    let recorded = tokio::task::spawn_blocking(move || {
        if matches!(enabled(&vault), Ok(false)) {
            record(&mut vault, None, None);
        }
    });
    if recorded.await.is_err() {
        eprintln!("shards-server: cannot record that Todoist is off");
    }
}

async fn run_now(State(hub): State<Arc<Hub>>, Extension(slot): Extension<Slot>) -> Response {
    let asked = hub.call(slot, |vault| {
        if !enabled(vault)? {
            return Ok(false);
        }
        vault.ask_todoist(Utc::now().timestamp_millis())?;
        Ok::<_, WriteError>(true)
    });
    match asked.await {
        Ok(Ok(true)) => {
            hub.todoist_wake().notify_one();
            StatusCode::ACCEPTED.into_response()
        }
        Ok(Ok(false)) => refused(StatusCode::CONFLICT, "Todoist is off"),
        Ok(Err(error)) => failed(error),
        Err(_) => refused(StatusCode::INTERNAL_SERVER_ERROR, "the hub failed"),
    }
}
