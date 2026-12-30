//! Poll the opted-in device channel for canonical calls to this daemon's live spaces.

use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use shards::config::Config;
use shards::domain::{assets, notes};
use shards::ids::sha256_hex;
use shards::mcp::errors;
use shards::mcp::remote::{graph, Principal};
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
    #[serde(default)]
    operation_id: String,
    #[serde(default)]
    reconcile: bool,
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
    let reply = link.client.forward(
        &json!({ "op": "poll", "lease": link.lease, "receipts": true, "note_finalize": true }),
    )?;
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
        graph::SNAPSHOT_TOOL => args.as_object().is_some_and(serde_json::Map::is_empty),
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
            if ticket.tool == graph::SNAPSHOT_TOOL {
                return Ok(
                    graph::linked_snapshot(&config, &principal).unwrap_or_else(|_| unavailable())
                );
            }
            if ticket.tool == "shards_note_adopt" {
                return adopt(host, link, ticket, config, principal);
            }
            if ticket.tool == "shards_asset_attach" {
                if ack["note_finalize"] != true || !valid_operation_id(&ticket.operation_id) {
                    return Ok(unavailable());
                }
                return Ok(
                    match note_attachment(host, link, &config, &principal, ticket) {
                        Ok(value) => errors::success(&value, false),
                        Err(ShardsError::Partial { .. }) => errors::failure(&ShardsError::kinded(
                            "partial_attachment",
                            "The note was saved. Check the asset sidecar and reconcile using the same request ID.",
                        )),
                        Err(_) => errors::failure(&asset_unavailable()),
                    },
                );
            }
            if matches!(ticket.tool.as_str(), ASSET_RESERVE | ASSET_FINALIZE) {
                return Ok(
                    match asset_operation(&config, &principal, &ticket.tool, &ticket.arguments) {
                        Ok(value) => errors::success(&value, false),
                        Err(error) => errors::failure(&error),
                    },
                );
            }
            Ok(call_reply(host.call_principal(
                config,
                &ticket.tool,
                &ticket.arguments,
                principal,
            )))
        })?,
        None => unavailable(),
    };
    host.observe_created_roots();
    complete(link, &ticket.id, reply)
}

fn call_reply(result: std::result::Result<Json, CallError>) -> Json {
    match result {
        Ok(value) => errors::success(
            value.get("value").unwrap_or(&Json::Null),
            value.get("list").and_then(Json::as_bool) == Some(true),
        ),
        Err(CallError::Domain { message }) => match serde_json::from_str(&message) {
            Ok(envelope) => errors::failure_envelope(&envelope),
            Err(_) => errors::failure(&ShardsError::validation("forwarded operation failed")),
        },
        Err(_) => errors::failure(&ShardsError::validation("forwarded operation failed")),
    }
}

#[derive(Deserialize, Serialize)]
struct AdoptionReceipt {
    operation_id: String,
    actor: String,
    arguments: String,
    committed: Vec<String>,
    pending: Option<String>,
}

impl AdoptionReceipt {
    fn new(ticket: &Ticket, principal: &Principal) -> Self {
        Self {
            operation_id: ticket.operation_id.clone(),
            actor: principal.actor().into(),
            arguments: sha256_hex(ticket.arguments.to_string().as_bytes()),
            committed: Vec::new(),
            pending: None,
        }
    }

    fn confirms(&self, expected: &Self) -> bool {
        self.operation_id == expected.operation_id
            && self.actor == expected.actor
            && self.arguments == expected.arguments
    }

    fn save(&self, path: &Path) -> Result<()> {
        state_path(path)?;
        let text = serde_json::to_string(self).map_err(|_| adoption_unavailable())?;
        atomic_write(path, &text)
    }
}

fn adoption_unavailable() -> ShardsError {
    ShardsError::validation("linked adoption progress is unavailable")
}

fn verified_adoptions(
    config: &Config,
    principal: &Principal,
    paths: &[&str],
    receipt: &AdoptionReceipt,
) -> Vec<Json> {
    let ids = receipt.committed.iter().chain(receipt.pending.iter());
    paths
        .iter()
        .zip(ids)
        .take_while(|(path, id)| {
            notes::observe_linked_adoption(config, principal, Path::new(path), id).is_ok()
        })
        .map(|(path, id)| json!({"id": id, "path": path}))
        .collect()
}

fn adoption_receipt(
    cfg: &Config,
    ticket: &Ticket,
    principal: &Principal,
) -> Result<(std::path::PathBuf, AdoptionReceipt)> {
    if !valid_operation_id(&ticket.operation_id) || !principal.permitted("shards_note_adopt") {
        return Err(adoption_unavailable());
    }
    let dir = cfg.vault().join(".shards").join("forward-adoptions");
    state_path(&dir)?;
    if !ticket.reconcile {
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&dir)?;
    }
    if fs::metadata(&dir)?.permissions().mode() & 0o077 != 0 {
        return Err(adoption_unavailable());
    }
    let path = dir.join(format!(
        "{}.json",
        sha256_hex(ticket.operation_id.as_bytes())
    ));
    state_path(&path)?;
    Ok((path, AdoptionReceipt::new(ticket, principal)))
}

fn adopt(
    host: &Host,
    link: &Link,
    ticket: &Ticket,
    config: Config,
    principal: Principal,
) -> Result<Json> {
    let paths = ticket.arguments["paths"]
        .as_array()
        .and_then(|values| values.iter().map(Json::as_str).collect::<Option<Vec<_>>>());
    let owner = ticket.arguments["owner"].as_str();
    let Some(paths) = paths.filter(|paths| {
        !paths.is_empty() && (owner.is_some() || ticket.arguments["owner"].is_null())
    }) else {
        if ticket.reconcile {
            return Ok(errors::failure(&adoption_unavailable()));
        }
        // The canonical dispatcher rejects the invalid field before it can touch a note.
        return Ok(call_reply(host.call_principal(
            config,
            &ticket.tool,
            &ticket.arguments,
            principal,
        )));
    };
    let (path, mut receipt) = match adoption_receipt(&config, ticket, &principal) {
        Ok(receipt) => receipt,
        Err(_) => return Ok(errors::failure(&adoption_unavailable())),
    };
    if ticket.reconcile {
        let saved: Option<AdoptionReceipt> = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        let Some(saved) = saved.filter(|saved| saved.confirms(&receipt)) else {
            return Ok(errors::failure(&adoption_unavailable()));
        };
        let committed = verified_adoptions(&config, &principal, &paths, &saved);
        return Ok(errors::success(
            &json!({
                "committed_count": committed.len(), "partial": committed.len() != paths.len(), "committed": committed
            }),
            false,
        ));
    }
    let lock = path.with_extension("lock");
    state_path(&lock)?;
    let _guard = hold(&lock)?;
    if path.try_exists()? {
        return Ok(errors::failure(&adoption_unavailable()));
    }
    receipt.save(&path)?;

    let mut committed = Vec::new();
    for (offset, target) in paths.into_iter().enumerate() {
        let config = admit(host, link, &principal).ok_or_else(adoption_unavailable)?;
        let ack = link.client.forward(&json!({
            "op": "admit_item", "lease": link.lease, "id": ticket.id, "index": offset + 1
        }))?;
        if ack["ok"] != true {
            return Err(adoption_unavailable());
        }
        let target_path = Path::new(target);
        let adopted = notes::adopt_linked(&config, &principal, target_path, owner, |id| {
            receipt.pending = Some(id.to_owned());
            receipt.save(&path)
        });
        let adopted = match adopted {
            Ok(adopted) => adopted,
            Err(error) if receipt.pending.is_some() => return Err(error),
            Err(error) if committed.is_empty() => return Ok(errors::failure(&error)),
            Err(_) => {
                return Ok(errors::success(
                    &json!({
                        "partial": true, "failed_index": committed.len(), "committed": committed
                    }),
                    false,
                ));
            }
        };
        notes::observe_linked_adoption(&config, &principal, target_path, &adopted.id)
            .map_err(|_| adoption_unavailable())?;
        receipt.pending = None;
        receipt.committed.push(adopted.id.clone());
        receipt.save(&path)?;
        committed.push(json!({"id": adopted.id, "path": target}));
        let ack = link.client.forward(&json!({
            "op": "adopted", "lease": link.lease, "id": ticket.id, "committed_count": committed.len()
        }))?;
        if ack["ok"] != true {
            return Err(adoption_unavailable());
        }
    }
    Ok(errors::success(&json!(committed), true))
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
        .filter(|id| valid_operation_id(id))
}

fn valid_operation_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit())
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

// A repair on another device, or after the user removed the embed, must not
// recreate a note edit. The normal attach path checks ownership again under lock.
fn note_attachment(
    host: &Host,
    link: &Link,
    cfg: &Config,
    principal: &Principal,
    ticket: &Ticket,
) -> Result<Json> {
    let dir = cfg.vault().join(".shards").join("forward-note-assets");
    state_path(&dir)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&dir)?;
    let key = sha256_hex(ticket.operation_id.as_bytes());
    let path = dir.join(format!("{key}.json"));
    state_path(&path)?;
    let reservation = assets::reserve_link(cfg, principal, &ticket.arguments)?;
    let blob = reservation["blob"].as_str().ok_or_else(asset_unavailable)?;
    let binding = sha256_hex(
        json!([principal.actor(), ticket.arguments, blob])
            .to_string()
            .as_bytes(),
    );
    if !ticket.reconcile {
        atomic_write(&path, &json!({"binding":binding}).to_string())?;
    } else {
        let saved: Json =
            serde_json::from_str(&fs::read_to_string(path).map_err(|_| asset_unavailable())?)
                .map_err(|_| asset_unavailable())?;
        if saved["binding"] != binding {
            return Err(asset_unavailable());
        }
    }
    assets::attach_linked_note(
        cfg,
        principal,
        &ticket.arguments,
        &reservation,
        ticket.reconcile,
        || {
            let ack = link
                .client
                .forward(&json!({"op":"note_finalize","lease":link.lease,"id":ticket.id}))?;
            if ack["ok"] != true || admit(host, link, principal).is_none() {
                return Err(asset_unavailable());
            }
            Ok(())
        },
    )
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
            if phase.finalize_request.is_none() && phase.reservation != reservation {
                return Err(asset_unavailable());
            }
            return Ok(phase.reservation);
        }
        // An explicit repair must find the original device's receipt. Another device can
        // hold the same content-addressed asset without being the writer for this operation.
        if args["reconcile"] == true {
            return Err(asset_unavailable());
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
    if phase.finalized.is_some() {
        let mut verify = args.clone();
        verify["verify_only"] = true.into();
        return assets::finalize_link(cfg, principal, &verify);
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
                let _ =
                    client.forward(&json!({ "op": "poll", "lease": link.lease, "receipts": true, "note_finalize": true }));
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
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use shards::mcp::remote::RemoteMember;

    fn asset_config(path: &Path) -> Config {
        let table = toml::from_str("[tasks]\ncollections = ['me', 'bot']\n").unwrap();
        shards::config::from_table(&table, Some(path)).unwrap()
    }

    fn asset_actor() -> Principal {
        Principal::new(
            "bot",
            &["assets:write".into()],
            &[RemoteMember {
                id: "bot".into(),
                kind: "agent".into(),
                sponsor: None,
            }],
        )
        .unwrap()
    }

    fn adoption_actor(actor: &str) -> Principal {
        let members = ["me", "bot"].map(|id| RemoteMember {
            id: id.into(),
            kind: "agent".into(),
            sponsor: None,
        });
        Principal::new_hub(
            actor,
            &["notes:write".into(), "notes:adopt".into()],
            &members,
        )
        .unwrap()
    }

    #[test]
    fn adoption_receipt_recovers_only_a_verified_prefix() {
        let vault = tempfile::tempdir().unwrap();
        let cfg = asset_config(vault.path());
        let notes_root = cfg.root(Space::Notes).unwrap();
        fs::create_dir_all(notes_root).unwrap();
        let first = notes_root.join("first.md");
        let second = notes_root.join("second.md");
        fs::write(&first, "# First\n").unwrap();
        fs::write(&second, "# Second\n").unwrap();
        let p = adoption_actor("bot");
        let mut ticket = Ticket {
            id: "ticket".into(),
            tool: "shards_note_adopt".into(),
            arguments: json!({"paths":["first.md","second.md"], "owner":"bot"}),
            principal: p.to_wire(),
            adopt: true,
            operation_id: "a".repeat(32),
            reconcile: true,
        };
        assert!(adoption_receipt(&cfg, &ticket, &p).is_err());
        ticket.reconcile = false;
        let (receipt_path, mut receipt) = adoption_receipt(&cfg, &ticket, &p).unwrap();
        notes::adopt_linked(&cfg, &p, Path::new("first.md"), Some("bot"), |id| {
            let original = fs::read_to_string(&first).unwrap();
            assert_eq!(original, "# First\n");
            receipt.pending = Some(id.to_owned());
            receipt.save(&receipt_path)
        })
        .unwrap();
        // The note committed, but the daemon has not promoted its durable intent to a receipt.
        let saved: AdoptionReceipt =
            serde_json::from_slice(&fs::read(&receipt_path).unwrap()).unwrap();
        assert!(saved.confirms(&AdoptionReceipt::new(&ticket, &p)));
        assert!(!saved.confirms(&AdoptionReceipt::new(&ticket, &adoption_actor("me"))));
        ticket.arguments["owner"] = "me".into();
        assert!(!saved.confirms(&AdoptionReceipt::new(&ticket, &p)));
        let paths = ["first.md", "second.md"];
        let first_bytes = fs::read(&first).unwrap();
        let rows = verified_adoptions(&cfg, &p, &paths, &saved);
        assert_eq!(rows, [json!({"id": saved.pending, "path":"first.md"})]);
        assert_eq!(fs::read(&first).unwrap(), first_bytes);
        assert_eq!(fs::read_to_string(&second).unwrap(), "# Second\n");
        assert!(verified_adoptions(&cfg, &adoption_actor("me"), &paths, &saved).is_empty());
        let changed = String::from_utf8(first_bytes)
            .unwrap()
            .replace(saved.pending.as_deref().unwrap(), "n-replacement");
        fs::write(first, changed).unwrap();
        assert!(verified_adoptions(&cfg, &p, &paths, &saved).is_empty());
    }

    #[test]
    fn asset_receipt_recovers_local_commit_and_fences_another_vault() {
        let local = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let cfg = asset_config(local.path());
        let other_cfg = asset_config(other.path());
        let source = local.path().join("evidence.txt");
        fs::write(&source, "evidence").unwrap();
        let asset = assets::add(&cfg, &source, assets::NewAsset::default())
            .unwrap()
            .asset;
        let copy = assets::add(&other_cfg, &source, assets::NewAsset::default())
            .unwrap()
            .asset;
        assert_eq!(copy.id, asset.id);

        let p = asset_actor();
        let operation = "a".repeat(32);
        let mut reserve = json!({"operation_id": operation, "asset_id": asset.id});
        let reservation = asset_operation(&cfg, &p, ASSET_RESERVE, &reserve).unwrap();
        let receipt = cfg
            .vault()
            .join(".shards/forward-assets")
            .join(format!("{}.json", sha256_hex(operation.as_bytes())));
        let mut phase: AssetPhase = serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();

        // The hub reconnects after the local reservation was saved.
        reserve["reconcile"] = true.into();
        assert_eq!(
            asset_operation(&asset_config(local.path()), &p, ASSET_RESERVE, &reserve).unwrap(),
            reservation
        );
        assert!(asset_operation(&other_cfg, &p, ASSET_RESERVE, &reserve).is_err());
        assert!(assets::get(&other_cfg, &asset.id)
            .unwrap()
            .item
            .related
            .is_empty());

        let sidecar = assets::resolve(&cfg, &asset.id).unwrap();
        let reserved = fs::read_to_string(&sidecar).unwrap();
        fs::write(&sidecar, format!("{reserved}\nLocal edit\n")).unwrap();
        assert!(asset_operation(&cfg, &p, ASSET_RESERVE, &reserve).is_err());
        fs::write(&sidecar, reserved).unwrap();

        // The daemon dies after replacing the sidecar and before saving the completion receipt.
        let target = "t-parent";
        let finalize = json!({
            "operation_id": operation,
            "asset_id": asset.id,
            "target": target,
            "revision": reservation["revision"],
            "blob": reservation["blob"],
        });
        phase.finalize_request = Some(finalize.clone());
        save_phase(&receipt, &phase).unwrap();
        assets::finalize_link(&cfg, &p, &finalize).unwrap();
        let before = fs::read_to_string(&sidecar).unwrap();

        let restarted = asset_config(local.path());
        assert_eq!(
            asset_operation(&restarted, &p, ASSET_RESERVE, &reserve).unwrap(),
            reservation
        );
        let result = asset_operation(&restarted, &p, ASSET_FINALIZE, &finalize).unwrap();
        assert_eq!(result, json!({"asset_id": asset.id, "linked": true}));
        assert_eq!(fs::read_to_string(&sidecar).unwrap(), before);
        assert_eq!(
            assets::get(&restarted, &asset.id).unwrap().item.related,
            [target]
        );
        let phase: AssetPhase = serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();
        assert_eq!(phase.finalized, Some(result.clone()));

        let mut changed_args = finalize.clone();
        changed_args["target"] = "t-changed".into();
        assert!(asset_operation(&restarted, &p, ASSET_FINALIZE, &changed_args).is_err());
        assert_eq!(
            asset_operation(&restarted, &p, ASSET_FINALIZE, &finalize).unwrap(),
            result
        );
        let edited = before.replace(target, "t-changed");
        fs::write(&sidecar, &edited).unwrap();
        assert!(asset_operation(&restarted, &p, ASSET_FINALIZE, &finalize).is_err());
        assert_eq!(fs::read_to_string(&sidecar).unwrap(), edited);
    }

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
