//! The routes a linked laptop calls: `/sync`, restore and the Todoist file upload.

mod body;
mod stream;

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Extension, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde_json::json;
use shards::sync::{hub::apply, record::Key, Change, Outcome, Verdict};
use tower_http::compression::CompressionLayer;

use crate::http::bearer;
use crate::hub::{refused, Grant, Hub, Kind, Slot, Vault, WriteError};

const MAX_SYNC_BYTES: usize = 2 * 1024 * 1024;
const MAX_RESTORE_BYTES: usize = 64 * 1024;

/// `silence` is how long a stream's client may send nothing before it is dropped.
pub(crate) fn routes(silence: Duration) -> Router<Arc<Hub>> {
    let missing = || async { refused(StatusCode::NOT_FOUND, "not found") };
    Router::new()
        .route(
            "/sync",
            post(sync)
                .layer(Extension(Stream::Tasks))
                .fallback(missing)
                .layer(CompressionLayer::new()),
        )
        .route(
            "/sync/memories",
            get(capabilities)
                .post(sync)
                .layer(Extension(Stream::Memories))
                .fallback(missing)
                .layer(CompressionLayer::new()),
        )
        .route(
            "/sync/stream",
            get(stream::open)
                .fallback(missing)
                .layer(Extension(stream::Silence(silence))),
        )
        .route(
            "/sync/forward",
            get(crate::hub::bridge::capabilities)
                .post(crate::hub::bridge::exchange)
                .fallback(missing),
        )
        .route("/sync/restore", post(restore).fallback(missing))
        .route("/sync/todoist/files", put(upload).fallback(missing))
}

fn of_kind(status: StatusCode, message: &str, kind: &str) -> Response {
    (status, Json(json!({"error": message, "kind": kind}))).into_response()
}

/// The kind alone: an error's text can quote a task or a path.
fn log(what: &str, error: &WriteError) {
    eprintln!("shards-server: {what}: {}", error.kind());
}

/// A failed read says nothing about what an earlier request stored, so this never sends a 507
/// or `nothing_stored`, which a laptop takes to mean that nothing was.
fn unread(error: WriteError) -> Response {
    log("a sync call failed", &error);
    refused(StatusCode::INTERNAL_SERVER_ERROR, "the hub failed")
}

/// A failed write. It stored nothing, unless its commit cannot be read back.
fn not_written(vault: &Vault, error: WriteError, max_bytes: u64) -> Response {
    if vault.unknown() {
        return unread(error);
    }
    log("a sync write failed", &error);
    let message = error.stored_nothing(max_bytes);
    let status = match error {
        WriteError::Full | WriteError::DiskFull => {
            return refused(StatusCode::INSUFFICIENT_STORAGE, &message);
        }
        WriteError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        WriteError::Core(_) | WriteError::Storage => StatusCode::INTERNAL_SERVER_ERROR,
    };
    of_kind(status, &message, "nothing_stored")
}

/// Run `work` in the queue's turn.
async fn run(
    hub: &Hub,
    slot: Slot,
    work: impl FnOnce(&mut Vault) -> Response + Send + 'static,
) -> Response {
    let done = hub.call(slot, work).await;
    // A panic can come after the commit, so this claims nothing about what was stored.
    done.unwrap_or_else(|_| refused(StatusCode::INTERNAL_SERVER_ERROR, "the hub failed"))
}

/// A device can be revoked while the middleware reads the body or the call waits its turn.
async fn run_granted(
    hub: &Arc<Hub>,
    slot: Slot,
    grant: Grant,
    headers: &HeaderMap,
    work: impl FnOnce(&mut Vault, Grant) -> Response + Send + 'static,
) -> Response {
    let token = bearer(headers).map(str::to_owned);
    let authority = hub.clone();
    run(hub, slot, move |vault| {
        let current = token.as_deref().map_or(Ok(false), |token| {
            authority.confirms(vault, Kind::Device, token, &grant)
        });
        match current {
            Ok(true) => work(vault, grant),
            Ok(false) => (
                StatusCode::UNAUTHORIZED,
                [(header::WWW_AUTHENTICATE, r#"Bearer realm="shards""#)],
                "Unauthorized",
            )
                .into_response(),
            Err(error) => {
                log("cannot confirm a sync grant", &error.into());
                refused(StatusCode::SERVICE_UNAVAILABLE, "unavailable")
            }
        }
    })
    .await
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stream {
    Tasks,
    Memories,
}

fn memory_key(key: &str) -> bool {
    matches!(
        Key::parse(key),
        Some(Key::Memory(_) | Key::MemoryConflict(_))
    )
}

fn trusted(grant: &Grant) -> bool {
    grant.scopes.iter().any(|scope| scope == "replica:memories")
}

async fn capabilities(Extension(grant): Extension<Grant>) -> Response {
    if !trusted(&grant) {
        return refused(StatusCode::FORBIDDEN, "memory replication is disabled");
    }
    Json(json!({"memory_sync":1})).into_response()
}

async fn sync(
    Extension(stream): Extension<Stream>,
    State(hub): State<Arc<Hub>>,
    Extension(grant): Extension<Grant>,
    Extension(slot): Extension<Slot>,
    headers: HeaderMap,
    raw: Bytes,
) -> Response {
    if stream == Stream::Memories && !trusted(&grant) {
        return refused(StatusCode::FORBIDDEN, "memory replication is disabled");
    }
    if raw.len() > MAX_SYNC_BYTES {
        let message = "a sync request is at most 2 MiB";
        return refused(StatusCode::PAYLOAD_TOO_LARGE, message);
    }
    let request = match body::request(&raw) {
        Ok(request) => request,
        Err(message) => return refused(StatusCode::BAD_REQUEST, message),
    };
    let memories = stream == Stream::Memories;
    if request
        .changes
        .iter()
        .any(|c| memory_key(&c.key) != memories)
    {
        return refused(
            StatusCode::BAD_REQUEST,
            "record belongs to another sync stream",
        );
    }
    let max = hub.env().max_vault_bytes;
    run_granted(&hub, slot, grant, &headers, move |vault, grant| {
        let device = if memories {
            format!("memories:{}", grant.name)
        } else {
            grant.name
        };
        exchange(vault, &device, request, max, memories)
    })
    .await
}

fn exchange(
    vault: &mut Vault,
    device: &str,
    request: body::Request,
    max: u64,
    memories: bool,
) -> Response {
    // A request answered from stored verdicts writes nothing, and `page` refuses a working copy
    // that was left unrestored. A failure here shows in the calls below.
    if !vault.healthy() {
        let _ = vault.commit();
    }
    let epoch = match vault.epoch() {
        Ok(epoch) => epoch,
        Err(error) => return unread(error),
    };
    if request.epoch.is_some_and(|theirs| theirs != epoch) {
        let message = "this is not the hub this laptop synced with";
        return of_kind(StatusCode::CONFLICT, message, "other_hub");
    }
    let head = match if memories {
        vault.stored_memory_head()
    } else {
        vault.stored_head()
    } {
        Ok(head) => head,
        Err(error) => return unread(error),
    };
    if request.since > head {
        let message = "the hub is behind this cursor, so it has lost data";
        return of_kind(StatusCode::CONFLICT, message, "cursor_ahead");
    }
    let mut results = Vec::new();
    if let Some(id) = request.request {
        results = match vault.verdicts(device, &id) {
            Ok(Some(stored)) => stored,
            Ok(None) => {
                if memories
                    && request
                        .changes
                        .iter()
                        .any(|change| vault.memory_quarantined(&change.key))
                {
                    return refused(StatusCode::BAD_REQUEST, "a memory requires manual review");
                }
                match merge(vault, device.to_string(), id, request.changes, memories) {
                    Ok(results) => results,
                    Err(error) => return not_written(vault, error, max),
                }
            }
            Err(error) => return unread(error),
        };
    }
    match if memories {
        vault.memory_page(request.since)
    } else {
        vault.page(request.since)
    } {
        Ok(page) => Json(json!({
            "rev": page.rev,
            "epoch": epoch,
            "results": results,
            "records": page.records,
            "more": page.more,
        }))
        .into_response(),
        Err(error) => unread(error),
    }
}

/// Apply the changes. Their verdicts and the revisions they call for commit with them.
fn merge(
    vault: &mut Vault,
    device: String,
    id: String,
    mut changes: Vec<Change>,
    memories: bool,
) -> Result<Vec<Outcome>, WriteError> {
    for change in &mut changes {
        let kept = vault.tombstone(&change.key)?;
        if memories && kept.is_none() && vault.memory_deleted(&change.key)? {
            change.deleted = Some(String::new());
            continue;
        }
        change.deleted = kept.and_then(|(_, last)| String::from_utf8(last).ok());
    }
    let sent: Vec<Option<String>> = changes.iter().map(|change| change.text.clone()).collect();
    vault.write(
        move |config| {
            if memories {
                shards::sync::memory::apply(config, &changes)
            } else {
                apply(config, &changes)
            }
        },
        Some(Box::new(move |records, results: &Vec<Outcome>| {
            // One outcome per change, in order.
            for (outcome, sent) in results.iter().zip(&sent) {
                let kept_nothing = matches!(
                    outcome.verdict,
                    Verdict::Invalid { .. } | Verdict::Renamed { .. }
                );
                if !kept_nothing {
                    records.restate(&outcome.key, sent.as_deref())?;
                }
            }
            records.store_verdicts(&device, &id, results)
        })),
    )
}

async fn restore(
    Extension(grant): Extension<Grant>,
    State(hub): State<Arc<Hub>>,
    Extension(slot): Extension<Slot>,
    headers: HeaderMap,
    raw: Bytes,
) -> Response {
    if raw.len() > MAX_RESTORE_BYTES {
        let message = "a restore request is at most 64 KiB";
        return refused(StatusCode::PAYLOAD_TOO_LARGE, message);
    }
    let Some(key) = body::key(&raw) else {
        return refused(StatusCode::BAD_REQUEST, "the body must be {key}");
    };
    if memory_key(&key) && !trusted(&grant) {
        return refused(StatusCode::FORBIDDEN, "memory replication is disabled");
    }
    let max = hub.env().max_vault_bytes;
    run_granted(&hub, slot, grant, &headers, move |vault, _| {
        let (path, last) = match vault.tombstone(&key) {
            Ok(Some(kept)) => kept,
            Ok(None) => {
                let message = "no deleted record with this key is kept";
                return refused(StatusCode::NOT_FOUND, message);
            }
            Err(error) => return not_written(vault, error, max),
        };
        let written = vault.write(
            move |config| {
                let target = config.vault().join(path);
                if let Some(folder) = target.parent() {
                    fs::create_dir_all(folder)?;
                }
                use std::io::Write;
                let mut file = fs::File::create_new(target)?;
                file.write_all(&last)?;
                Ok(())
            },
            None,
        );
        if memory_key(&key) && written.is_ok() {
            return match vault.stored_memory_head() {
                Ok(rev) => Json(json!({"rev":rev})).into_response(),
                Err(error) => unread(error),
            };
        }
        revision(vault, written, max)
    })
    .await
}

async fn upload(
    State(hub): State<Arc<Hub>>,
    Extension(slot): Extension<Slot>,
    raw: Bytes,
) -> Response {
    let files = match body::files(&raw) {
        Ok(files) => files,
        Err(message) => return refused(StatusCode::BAD_REQUEST, message),
    };
    let max = hub.env().max_vault_bytes;
    run(&hub, slot, move |vault| {
        match vault.todoist_settings() {
            Ok(Some(settings)) if settings.enabled => {
                let message = "disable Todoist on the hub before uploading its files";
                return refused(StatusCode::CONFLICT, message);
            }
            Ok(_) => {}
            Err(error) => return not_written(vault, error, max),
        }
        let written = vault.write(
            move |config| {
                let folder = config.vault().join(".shards/todoist");
                for (stem, text) in files {
                    let target = folder.join(format!("{stem}.json"));
                    if let Some(folder) = target.parent() {
                        fs::create_dir_all(folder)?;
                    }
                    fs::write(target, text)?;
                }
                Ok(())
            },
            None,
        );
        revision(vault, written, max)
    })
    .await
}

fn revision(vault: &Vault, written: Result<(), WriteError>, max: u64) -> Response {
    match written {
        Ok(()) => Json(json!({"rev": vault.head()})).into_response(),
        Err(error) => not_written(vault, error, max),
    }
}
