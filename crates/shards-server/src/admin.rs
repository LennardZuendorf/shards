//! `/admin/*`: owner, time zone, members and keys. The outer layer has already checked the
//! admin secret. Nothing here is logged but database errors.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use rusqlite::params;
use serde_json::{json, Map, Value};
use shards::ShardsError;

use crate::http::{not_found, problem};
use crate::hub::{Hub, Kind, Slot};
use crate::keys::{self, Settings};
use crate::vault::{now_ms, Vault, WriteError, SET_SETTING};

pub(crate) async fn serve(
    State(hub): State<Arc<Hub>>,
    Extension(slot): Extension<Slot>,
    method: Method,
    uri: Uri,
    body: Bytes,
) -> Response {
    let path = uri.path().to_string();
    if path == "/admin/todoist/credential" {
        return crate::todoist::credential(hub, slot, method, body).await;
    }
    // A body that is not JSON is refused by the route, as a missing one is.
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let streams = hub.clone();
    let answered = hub
        .call(slot, move |vault| {
            let response = route(vault, &method, &path, &body).unwrap_or_else(refusal);
            // The one DELETE revokes a key. Said here, it is said also when the caller left.
            if method == Method::DELETE && response.status() == StatusCode::NO_CONTENT {
                if let Some(id) = path.strip_prefix("/admin/tokens/") {
                    streams.bridge.revoke(id);
                    streams.revoked();
                }
            }
            response
        })
        .await;
    answered.unwrap_or_else(|_| failed())
}

enum Refusal {
    Answer(StatusCode, String),
    Database(String),
}

impl From<rusqlite::Error> for Refusal {
    fn from(error: rusqlite::Error) -> Self {
        Refusal::Database(error.to_string())
    }
}

impl From<WriteError> for Refusal {
    fn from(error: WriteError) -> Self {
        Refusal::Database(format!("{error:?}"))
    }
}

/// What the core says about settings or a name.
impl From<ShardsError> for Refusal {
    fn from(error: ShardsError) -> Self {
        invalid(error.to_string())
    }
}

fn answer(status: StatusCode, message: impl Into<String>) -> Refusal {
    Refusal::Answer(status, message.into())
}

fn invalid(message: impl Into<String>) -> Refusal {
    answer(StatusCode::BAD_REQUEST, message)
}

fn refusal(refusal: Refusal) -> Response {
    match refusal {
        Refusal::Answer(status, message) => problem(status, &message),
        Refusal::Database(error) => {
            eprintln!("shards-server: an admin call failed: {error}");
            failed()
        }
    }
}

fn failed() -> Response {
    problem(StatusCode::INTERNAL_SERVER_ERROR, "the hub failed")
}

fn route(
    vault: &mut Vault,
    method: &Method,
    path: &str,
    body: &Value,
) -> Result<Response, Refusal> {
    match (method.as_str(), path) {
        ("GET", "/admin/vault") => {
            let settings = keys::settings(vault.conn()?)?;
            Ok(Json(settings.as_ref().map(settings_json)).into_response())
        }
        ("PUT", "/admin/vault") => configure(vault, body),
        ("GET", "/admin/tokens") => list(vault),
        ("POST", "/admin/tokens") => issue(vault, body),
        ("DELETE", _) => match path.strip_prefix("/admin/tokens/") {
            Some(id) if is_id(id) => revoke(vault, id),
            _ => Ok(not_found()),
        },
        _ => Ok(not_found()),
    }
}

fn is_id(id: &str) -> bool {
    let part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    !id.is_empty() && id.chars().all(part)
}

fn settings_json(settings: &Settings) -> Value {
    json!({
        "owner": settings.owner,
        "timezone": settings.timezone,
        "members": settings.members,
    })
}

/// A list of at most 100 names of at most 64 characters.
fn names(value: &Value) -> Option<Vec<String>> {
    let list = value.as_array().filter(|list| list.len() <= 100)?;
    list.iter()
        .map(|id| {
            let id = id.as_str()?;
            (id.encode_utf16().count() <= 64).then(|| id.to_string())
        })
        .collect()
}

fn configure(vault: &mut Vault, body: &Value) -> Result<Response, Refusal> {
    let now = keys::settings(vault.conn()?)?;
    let text = |key: &str| body.get(key).and_then(Value::as_str).map(String::from);
    let (Some(owner), Some(timezone)) = (text("owner"), text("timezone")) else {
        return Err(invalid("owner and timezone are required"));
    };
    let members = match body.get("members") {
        Some(value) => names(value),
        None => Some(now.as_ref().map(|s| s.members.clone()).unwrap_or_default()),
    };
    let members = members.ok_or_else(|| invalid("members must be a list of at most 100 names"))?;
    let agents = keys::agents(vault.conn()?)?;
    if now.is_some_and(|now| now.owner != owner) && !agents.is_empty() {
        return Err(answer(
            StatusCode::CONFLICT,
            "the owner cannot change once tokens exist",
        ));
    }
    let settings = Settings {
        owner,
        timezone,
        members,
    };
    // Ask the core before saving: every name as an agent the owner sponsors.
    let mut others = keys::unique(agents.iter().chain(&settings.members).cloned());
    others.retain(|id| *id != settings.owner);
    let principal = keys::declare(&settings.owner, &others, &settings.owner, &[])?;
    let config = vault.config_for(Some(&settings), agents, vault.todoist_settings()?)?;
    principal.validate_config(&config)?;

    let members = json!(settings.members).to_string();
    let tx = vault.conn()?.unchecked_transaction()?;
    for (name, value) in [
        ("owner", &settings.owner),
        ("timezone", &settings.timezone),
        ("members", &members),
    ] {
        tx.execute(SET_SETTING, [name, value])?;
    }
    tx.commit()?;
    Ok(Json(settings_json(&settings)).into_response())
}

fn list(vault: &mut Vault) -> Result<Response, Refusal> {
    let mut query = vault.conn()?.prepare(
        "SELECT id, kind, agent, scopes, created, expires, revoked, profile FROM tokens ORDER BY created",
    )?;
    let tokens = query
        .query_map([], |row| {
            let scopes: String = row.get(3)?;
            let mut token = Map::new();
            token.insert("id".into(), row.get::<_, String>(0)?.into());
            token.insert(row.get(1)?, row.get::<_, String>(2)?.into());
            let scopes = serde_json::from_str(&scopes).unwrap_or_else(|_| json!([]));
            token.insert("scopes".into(), scopes);
            token.insert("created".into(), row.get::<_, i64>(4)?.into());
            token.insert("expires".into(), row.get::<_, Option<i64>>(5)?.into());
            token.insert("revoked".into(), row.get::<_, Option<i64>>(6)?.into());
            if let Some(profile) = row.get::<_, Option<String>>(7)? {
                token.insert("profile".into(), profile.into());
            }
            Ok(Value::Object(token))
        })?
        .collect::<rusqlite::Result<Vec<Value>>>()?;
    Ok(Json(tokens).into_response())
}

fn issue(vault: &mut Vault, body: &Value) -> Result<Response, Refusal> {
    let settings = keys::settings(vault.conn()?)?.ok_or_else(|| {
        answer(
            StatusCode::CONFLICT,
            "set the owner and timezone with PUT /admin/vault first",
        )
    })?;
    let now = now_ms();
    let token = keys::parse_new_token(body, now).map_err(invalid)?;
    if token.kind == Kind::Agent {
        // A name may repeat one the laptop's tasks use, but not the owner or a look-alike.
        let others = settings.members.iter().filter(|id| **id != settings.owner);
        let agents = keys::agents(vault.conn()?)?;
        let identities = keys::unique(agents.iter().chain(others).chain([&token.name]).cloned());
        let todoist = vault.todoist_settings()?;
        let usable = keys::declare(&settings.owner, &identities, &token.name, &token.scopes)
            .and_then(|principal| {
                let config = vault.config_for(Some(&settings), identities.clone(), todoist)?;
                principal.validate_config(&config)
            });
        usable.map_err(|_| {
            invalid("this agent name is not usable: it matches the owner or another agent")
        })?;
    }
    let id = keys::hex(&keys::random::<16>());
    let secret = keys::new_secret();
    vault.conn()?.execute(
        "INSERT INTO tokens (id, hash, kind, agent, scopes, created, expires, profile) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            id,
            keys::hash(&secret),
            token.kind.name(),
            token.name,
            json!(token.scopes).to_string(),
            now,
            token.expires,
            token.profile.map(shards::mcp::ToolProfile::name),
        ],
    )?;
    let mut reply = Map::new();
    reply.insert("id".into(), id.into());
    reply.insert(token.kind.name().into(), token.name.into());
    reply.insert("scopes".into(), token.scopes.into());
    reply.insert("created".into(), now.into());
    reply.insert("expires".into(), token.expires.into());
    if let Some(profile) = token.profile {
        reply.insert("profile".into(), profile.name().into());
    }
    reply.insert("token".into(), secret.into());
    let no_store = [(header::CACHE_CONTROL, "no-store")];
    Ok((StatusCode::CREATED, no_store, Json(reply)).into_response())
}

fn revoke(vault: &mut Vault, id: &str) -> Result<Response, Refusal> {
    let revoked = vault.conn()?.execute(
        "UPDATE tokens SET revoked = ?1 WHERE id = ?2 AND revoked IS NULL",
        params![now_ms(), id],
    )?;
    if revoked == 0 {
        return Err(answer(StatusCode::NOT_FOUND, "no active token has this id"));
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}
