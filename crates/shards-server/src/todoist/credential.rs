//! Admin-only credential metadata and replacement. The volume holds only authenticated ciphertext.

use std::sync::Arc;

use axum::body::Bytes;
use axum::http::{header, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305, NONCE_LEN};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use crate::hub::{refused as problem, Hub, Slot, Vault};

const AAD: &[u8] = b"shards-server/todoist-credential/v1";

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    None,
    Deployment,
    Managed,
}

#[derive(Serialize)]
struct Metadata {
    present: bool,
    source: Source,
    writable: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Replacement {
    token: String,
    #[serde(default)]
    override_deployment: bool,
}

fn stored(vault: &Vault) -> Result<Option<Vec<u8>>, ()> {
    vault
        .conn()
        .map_err(|_| ())?
        .query_row(
            "SELECT sealed FROM todoist_credential WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| ())
}

fn metadata(hub: &Hub, vault: &Vault) -> Result<Metadata, ()> {
    let env = hub.env();
    let source = if stored(vault)?.is_some() {
        Source::Managed
    } else if env.todoist_token.is_some() {
        Source::Deployment
    } else {
        Source::None
    };
    Ok(Metadata {
        present: source != Source::None,
        source,
        writable: env.todoist_credential_key.is_some(),
    })
}

fn cipher(key: &[u8; 32]) -> Result<LessSafeKey, ()> {
    let key = UnboundKey::new(&CHACHA20_POLY1305, key).map_err(|_| ())?;
    Ok(LessSafeKey::new(key))
}

fn seal(key: &[u8; 32], token: String) -> Result<Vec<u8>, ()> {
    let mut nonce = [0; NONCE_LEN];
    getrandom::fill(&mut nonce).map_err(|_| ())?;
    let mut sealed = token.into_bytes();
    cipher(key)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(AAD),
            &mut sealed,
        )
        .map_err(|_| ())?;
    let mut envelope = nonce.to_vec();
    envelope.extend(sealed);
    Ok(envelope)
}

pub(super) fn token(hub: &Hub, vault: &Vault) -> Result<Option<String>, ()> {
    let env = hub.env();
    let Some(mut envelope) = stored(vault)? else {
        return Ok(env.todoist_token.clone());
    };
    let (nonce, sealed) = envelope.split_at_mut_checked(NONCE_LEN).ok_or(())?;
    let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| ())?;
    let plain = cipher(env.todoist_credential_key.as_ref().ok_or(())?)?
        .open_in_place(nonce, Aad::from(AAD), sealed)
        .map_err(|_| ())?;
    Ok(Some(std::str::from_utf8(plain).map_err(|_| ())?.to_owned()))
}

fn answer(metadata: Metadata) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(metadata)).into_response()
}

fn failed() -> Response {
    problem(
        StatusCode::INTERNAL_SERVER_ERROR,
        "the hub could not access its Todoist credential",
    )
}

fn validate(base: &str, token: &str) -> Result<(), (StatusCode, &'static str)> {
    // The existing agent forbids redirects. The projects endpoint requires a valid token
    // and does not change anything. Never surface the upstream response or transport error.
    let response = super::agent()
        .get(format!("{base}/api/v1/projects"))
        .header("Authorization", format!("Bearer {token}"))
        .header("Accept", "application/json")
        .call();
    match response.as_ref().map(|reply| reply.status().as_u16()) {
        Ok(200) => Ok(()),
        Ok(401 | 403) => Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Todoist refused the API token",
        )),
        _ => Err((
            StatusCode::BAD_GATEWAY,
            "the hub could not validate the token with Todoist",
        )),
    }
}

pub(crate) async fn route(hub: Arc<Hub>, slot: Slot, method: Method, body: Bytes) -> Response {
    match method {
        Method::GET => {
            let current = hub.clone();
            match hub.call(slot, move |vault| metadata(&current, vault)).await {
                Ok(Ok(metadata)) => answer(metadata),
                _ => failed(),
            }
        }
        Method::PUT => replace(hub, slot, body).await,
        _ => problem(StatusCode::NOT_FOUND, "not found"),
    }
}

async fn replace(hub: Arc<Hub>, slot: Slot, body: Bytes) -> Response {
    let wanted = match serde_json::from_slice::<Replacement>(&body) {
        Ok(wanted)
            if (1..=512).contains(&wanted.token.len())
                && wanted.token.bytes().all(|byte| byte.is_ascii_graphic()) =>
        {
            wanted
        }
        _ => {
            return problem(
                StatusCode::BAD_REQUEST,
                "a Todoist API token without spaces is required",
            )
        }
    };
    drop(body);
    let Some(key) = hub.env().todoist_credential_key else {
        return problem(
            StatusCode::CONFLICT,
            "the hub has no Todoist credential encryption key",
        );
    };
    let checked = hub.clone();
    let current = hub
        .call(slot.clone(), move |vault| metadata(&checked, vault))
        .await;
    match current {
        Ok(Ok(metadata))
            if metadata.source == Source::Deployment && !wanted.override_deployment =>
        {
            return problem(
                StatusCode::CONFLICT,
                "explicitly confirm replacing the deployment credential",
            );
        }
        Ok(Ok(_)) => {}
        _ => return failed(),
    }

    let base = hub.env().todoist_url.clone();
    let checked = tokio::task::spawn_blocking(move || {
        validate(&base, &wanted.token)?;
        seal(&key, wanted.token).map_err(|()| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "the hub could not encrypt the Todoist credential",
            )
        })
    })
    .await;
    let sealed = match checked {
        Ok(Ok(sealed)) => sealed,
        Ok(Err((status, message))) => return problem(status, message),
        Err(_) => return failed(),
    };

    // Use the scheduling lock before the vault, just as a run does. Once the write is
    // acknowledged, no in-flight run can still use the replaced credential.
    let _turn = hub.todoist_turn().lock().await;
    let changed = hub.clone();
    let stored = hub
        .call(slot, move |vault| {
            if vault.store_todoist_credential(&sealed).map_err(|_| ())? {
                changed.todoist_wake().notify_one();
            }
            Ok::<_, ()>(Metadata {
                present: true,
                source: Source::Managed,
                writable: true,
            })
        })
        .await;
    match stored {
        Ok(Ok(metadata)) => answer(metadata),
        _ => failed(),
    }
}
