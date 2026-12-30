//! Poll the opted-in device channel for canonical calls to this daemon's live spaces.

use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use shards::config::Config;
use shards::domain::assets;
use shards::ids::sha256_hex;
use shards::mcp::errors;
use shards::mcp::remote::Principal;
use shards::spaces::Space;
use shards::storage::{atomic_write, hold, realpath};
use shards::sync::client::{Client, DEFAULT_TIMEOUT};
use shards::sync::link;
use shards::{Result, ShardsError};

use crate::{ui_session, CallError, Host};

const POLL_INTERVAL: Duration = Duration::from_secs(1);
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(1);
const START_WINDOW: Duration = Duration::from_secs(3);
const MAX_ARGUMENT_BYTES: usize = 2 * 1024 * 1024;
const ASSET_RESERVE: &str = "shards_internal_asset_reserve";
const ASSET_FINALIZE: &str = "shards_internal_asset_finalize";

#[derive(Clone, PartialEq, Eq)]
struct Authority {
    hub: String,
    binding: String,
    device: Option<String>,
    credential: String,
}

struct Link {
    authority: Authority,
    client: Client,
    lease: String,
}

#[derive(Deserialize)]
struct Ticket {
    id: String,
    tool: String,
    arguments: Json,
    principal: String,
    #[serde(default)]
    adopt: bool,
}

pub(super) async fn run(host: Host) {
    let mut link = None;
    loop {
        let host = host.clone();
        let active = link.take();
        match tokio::task::spawn_blocking(move || poll(&host, active)).await {
            Ok(Ok(next)) => link = next,
            // A failed exchange never resumes a started call. A new lease fences the old one.
            Ok(Err(_)) | Err(_) => link = None,
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

fn current_authority(host: &Host, cfg: &Config) -> Option<(Authority, String)> {
    if !cfg.sync.forwarding {
        return None;
    }
    let hub = cfg.sync.hub.as_deref()?;
    let token = link::token_store(hub).get()?;
    Some((
        Authority {
            hub: hub.to_string(),
            binding: cfg.binding_id(&host.config_path()),
            device: cfg.sync.device.clone(),
            credential: sha256_hex(token.as_bytes()),
        },
        token,
    ))
}

fn poll(host: &Host, active: Option<Link>) -> Result<Option<Link>> {
    let cfg = host.admitted_config()?;
    let Some((authority, token)) = current_authority(host, &cfg) else {
        return Ok(None);
    };
    let link = match active {
        Some(link) if link.authority == authority => link,
        _ => Link {
            client: Client::new(&authority.hub, &token, DEFAULT_TIMEOUT),
            authority,
            lease: ui_session::secret()?.chars().take(32).collect(),
        },
    };
    let reply = link
        .client
        .forward(&json!({ "op": "poll", "lease": link.lease }))?;
    if reply.as_object().is_some_and(serde_json::Map::is_empty) {
        return Ok(Some(link));
    }
    let ticket: Ticket = serde_json::from_value(reply)
        .map_err(|_| ShardsError::validation("forwarding: invalid ticket"))?;
    if ticket.id.is_empty()
        || ticket.id.len() > 128
        || !ticket
            .id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    {
        return Err(ShardsError::validation("forwarding: invalid ticket id"));
    }
    execute(host, &link, &ticket)?;
    Ok(Some(link))
}

fn permit(tool: &str, args: &Json, adopt: bool) -> bool {
    match tool {
        ASSET_RESERVE | ASSET_FINALIZE => asset_operation_id(args).is_some(),
        "shards_note_adopt" => adopt,
        "shards_note_get"
        | "shards_note_list"
        | "shards_note_new"
        | "shards_note_append"
        | "shards_note_update"
        | "shards_note_claim"
        | "shards_note_release"
        | "shards_project"
        | "shards_scratch_get"
        | "shards_scratch_list"
        | "shards_scratch_set"
        | "shards_scratch_append"
        | "shards_asset_get"
        | "shards_asset_list"
        | "shards_search"
        | "shards_recent_activity"
        | "shards_session_start"
        | "shards_graph"
        | "shards_build_context" => true,
        "shards_asset_attach" => args
            .get("target")
            .and_then(Json::as_str)
            .is_some_and(|target| target.starts_with("n-")),
        _ => false,
    }
}

fn admit(host: &Host, link: &Link, principal: &Principal) -> Option<Config> {
    let cfg = host.admit_principal(principal).ok()?;
    let (authority, _) = current_authority(host, &cfg)?;
    (authority == link.authority).then_some(cfg)
}

fn unavailable() -> Json {
    errors::failure_envelope(&json!({
        "kind": "vault_unavailable",
        "message": "The linked vault did not start this operation.",
        "outcome": "not_started",
        "code": 2
    }))
}

fn execute(host: &Host, link: &Link, ticket: &Ticket) -> Result<()> {
    let principal = if ticket.arguments.is_object()
        && ticket.principal.len() <= MAX_ARGUMENT_BYTES
        && serde_json::to_vec(&ticket.arguments).is_ok_and(|args| args.len() <= MAX_ARGUMENT_BYTES)
        && permit(&ticket.tool, &ticket.arguments, ticket.adopt)
    {
        Principal::from_link(&ticket.principal, ticket.adopt)
            .ok()
            .filter(|principal| {
                // Search and links use the same local-only corpus, even for a mixed-space actor.
                !principal.allows(Space::Tasks, false) && !principal.allows(Space::Memories, false)
            })
    } else {
        None
    };
    let Some(principal) = principal.filter(|principal| admit(host, link, principal).is_some())
    else {
        // A pre-admission refusal has no possible mutation. Keep the lease even if the
        // hub only accepts completion after a start acknowledgement.
        let _ = complete(link, &ticket.id, unavailable());
        return Ok(());
    };
    let started = Instant::now();
    let ack = link
        .client
        .forward(&json!({ "op": "start", "lease": link.lease, "id": ticket.id }))?;
    if ack.get("ok").and_then(Json::as_bool) != Some(true) {
        return Ok(());
    }

    // Only the hub can admit this request on the current lease. Re-read the local authority
    // after that acknowledgement as well, because the binding or opt-in may have just changed.
    let reply = match admit(host, link, &principal).filter(|_| started.elapsed() < START_WINDOW) {
        Some(config) => with_heartbeat(host, link, || {
            if matches!(ticket.tool.as_str(), ASSET_RESERVE | ASSET_FINALIZE) {
                return match asset_operation(&config, &principal, &ticket.tool, &ticket.arguments) {
                    Ok(value) => errors::success(&value, false),
                    Err(error) => errors::failure(&error),
                };
            }
            match host.call_principal(config, &ticket.tool, &ticket.arguments, principal) {
                Ok(value) => errors::success(
                    value.get("value").unwrap_or(&Json::Null),
                    value.get("list").and_then(Json::as_bool) == Some(true),
                ),
                Err(CallError::Domain { message }) => match serde_json::from_str(&message) {
                    Ok(envelope) => errors::failure_envelope(&envelope),
                    Err(_) => {
                        errors::failure(&ShardsError::validation("forwarded operation failed"))
                    }
                },
                Err(_) => errors::failure(&ShardsError::validation("forwarded operation failed")),
            }
        }),
        None => unavailable(),
    };
    host.observe_created_roots();
    complete(link, &ticket.id, reply)
}

#[derive(Serialize, Deserialize)]
struct AssetPhase {
    operation_id: String,
    actor: String,
    asset_id: String,
    reservation: Json,
    finalize_request: Option<Json>,
    finalized: Option<Json>,
}

fn asset_operation_id(args: &Json) -> Option<&str> {
    args.get("operation_id")
        .and_then(Json::as_str)
        .filter(|id| id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()))
}

fn asset_unavailable() -> ShardsError {
    ShardsError::validation("linked asset operation unavailable")
}

fn state_path(path: &Path) -> Result<()> {
    if realpath(path) != path || fs::symlink_metadata(path).is_ok_and(|meta| meta.is_symlink()) {
        return Err(asset_unavailable());
    }
    Ok(())
}

fn save_phase(path: &Path, phase: &AssetPhase) -> Result<()> {
    state_path(path)?;
    let text = serde_json::to_string(phase).map_err(|_| asset_unavailable())?;
    atomic_write(path, &text)
}

fn asset_operation(cfg: &Config, principal: &Principal, tool: &str, args: &Json) -> Result<Json> {
    if !principal.allows(Space::Assets, true) {
        return Err(asset_unavailable());
    }
    let id = asset_operation_id(args).ok_or_else(asset_unavailable)?;
    let asset_id = args
        .get("asset_id")
        .and_then(Json::as_str)
        .ok_or_else(asset_unavailable)?;
    let dir = cfg.vault().join(".shards").join("forward-assets");
    state_path(&dir)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&dir)?;
    let filename = sha256_hex(id.as_bytes());
    let receipt = dir.join(format!("{filename}.json"));
    let lock = dir.join(format!("{filename}.lock"));
    state_path(&lock)?;
    let _guard = hold(&lock)?;
    state_path(&receipt)?;
    let saved: Option<AssetPhase> = match fs::read_to_string(&receipt) {
        Ok(text) => Some(serde_json::from_str(&text).map_err(|_| asset_unavailable())?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    if saved.as_ref().is_some_and(|phase| {
        phase.operation_id != id || phase.actor != principal.actor() || phase.asset_id != asset_id
    }) {
        return Err(asset_unavailable());
    }
    if tool == ASSET_RESERVE {
        let reservation = assets::reserve_link(cfg, principal, args)?;
        if let Some(phase) = saved {
            return Ok(phase.reservation);
        }
        let phase = AssetPhase {
            operation_id: id.to_string(),
            actor: principal.actor().to_string(),
            asset_id: asset_id.to_string(),
            reservation: reservation.clone(),
            finalize_request: None,
            finalized: None,
        };
        save_phase(&receipt, &phase)?;
        return Ok(reservation);
    }
    let mut phase = saved.ok_or_else(asset_unavailable)?;
    for field in ["revision", "blob"] {
        let sent = args
            .get(field)
            .filter(|value| !value.is_null())
            .ok_or_else(asset_unavailable)?;
        if phase.reservation.get(field) != Some(sent) {
            return Err(asset_unavailable());
        }
    }
    if let Some(previous) = &phase.finalize_request {
        if previous != args {
            return Err(asset_unavailable());
        }
    } else {
        phase.finalize_request = Some(args.clone());
        save_phase(&receipt, &phase)?;
    }
    if let Some(result) = phase.finalized {
        assets::reserve_link(cfg, principal, args)?;
        return Ok(result);
    }
    let result = assets::finalize_link(cfg, principal, args)?;
    phase.finalized = Some(result.clone());
    save_phase(&receipt, &phase).map_err(|_| {
        ShardsError::kinded(
            "outcome_unknown",
            "the asset sidecar may be linked; read it before reconciling",
        )
    })?;
    Ok(result)
}

/// Keep the same lease while an admitted local call is in flight.
fn with_heartbeat<T>(host: &Host, link: &Link, work: impl FnOnce() -> T) -> T {
    std::thread::scope(|scope| {
        let (stop, heartbeat) = std::sync::mpsc::channel::<()>();
        scope.spawn(move || {
            while heartbeat.recv_timeout(POLL_INTERVAL)
                == Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            {
                let Some((authority, token)) = host
                    .admitted_config()
                    .ok()
                    .and_then(|cfg| current_authority(host, &cfg))
                else {
                    break;
                };
                if authority != link.authority {
                    break;
                }
                let client = Client::new(&authority.hub, &token, HEARTBEAT_TIMEOUT);
                // Ignore tickets here. The regular poller is the only one that executes them.
                let _ = client.forward(&json!({ "op": "poll", "lease": link.lease }));
            }
        });
        let result = work();
        drop(stop);
        result
    })
}

fn complete(link: &Link, id: &str, result: Json) -> Result<()> {
    link.client.forward(&json!({
        "op": "complete",
        "lease": link.lease,
        "id": id,
        "result": result,
    }))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_canonical_operations_are_forwardable() {
        let args = json!({});
        for tool in [
            "shards_note_get",
            "shards_scratch_set",
            "shards_asset_get",
            "shards_project",
            "shards_search",
            "shards_recent_activity",
            "shards_session_start",
            "shards_graph",
            "shards_build_context",
        ] {
            assert!(permit(tool, &args, false));
        }
        for tool in [
            "host_call",
            "shards_note_write",
            "shards_task_update",
            "shards_memory_get",
        ] {
            assert!(!permit(tool, &args, true));
        }
        assert!(!permit("shards_note_adopt", &args, false));
        assert!(permit("shards_note_adopt", &args, true));
        assert!(!permit(ASSET_RESERVE, &args, false));
        assert!(permit(
            ASSET_FINALIZE,
            &json!({ "operation_id": "a".repeat(32) }),
            false
        ));
        assert!(permit(
            "shards_asset_attach",
            &json!({ "target": "n-1234" }),
            true
        ));
        assert!(!permit(
            "shards_asset_attach",
            &json!({ "target": "t-1234" }),
            true
        ));
        assert!(!permit(
            "shards_asset_attach",
            &json!({ "target": "m-1234" }),
            true
        ));
    }
}
