//! Linking a vault to its hub and back, and the commands a person runs against kept versions.
//!
//! Setup is safe to run again: every step either finds its work done or does it again. During
//! the Todoist handover the laptop stops syncing before the hub starts, so a crash in between
//! leaves neither side running, never both.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{json, Value as Json};

use super::client::{unknown_token_outcome, Client, SyncRequest, DEFAULT_TIMEOUT};
use super::pass::{self, not_linked, Options, Report};
use super::record::{self, Key};
use super::state;
use crate::cli::admin::{config_edit_conflict, edit_config, update_roster};
use crate::config::{hub_url, Config, SyncConfig};
use crate::domain::{tasks, FromMeta};
use crate::error::{Result, ShardsError};
use crate::model::common::meta_str;
use crate::model::task::{is_terminal, Task};
use crate::storage::walk::iter_md;
use crate::storage::{atomic_write, safe_resolve};
use crate::text::slugify;
use crate::timefmt::{now_utc, Zone};
use crate::todoist::secret::SecretStore;
use crate::todoist::status::{self as todoist_status, SyncLock};

/// Overrides the stored device token.
pub const TOKEN_ENV: &str = "SHARDS_SYNC_TOKEN";
/// The most passes setup runs to upload a vault.
const MAX_SETUP_PASSES: usize = 5;

/// The device token for one hub. Named after the hub, so two vaults on one laptop keep theirs.
pub fn token_store(hub: &str) -> SecretStore {
    let hash: String = crate::ids::sha256_hex(hub.as_bytes())
        .chars()
        .take(8)
        .collect();
    SecretStore::named(
        TOKEN_ENV,
        &format!("shards-sync-{hash}"),
        &format!("secrets/sync-{hash}"),
        Vec::new(),
    )
}

/// The client for a linked vault's `/sync` routes.
pub fn client(cfg: &Config) -> Result<Client> {
    let hub = cfg.sync.hub.as_deref().ok_or_else(not_linked)?;
    let token = token_store(hub).get().ok_or_else(|| {
        ShardsError::validation(
            "sync: no device token is stored (run `shards sync setup --hub URL` again)",
        )
    })?;
    Ok(Client::new(hub, &token, DEFAULT_TIMEOUT).with_memories(cfg.sync.memories))
}

/// The client for the admin routes. The secret is never stored.
pub fn admin_client(cfg: &Config, secret: &str) -> Result<Client> {
    let hub = cfg.sync.hub.as_deref().ok_or_else(not_linked)?;
    Ok(Client::new(hub, secret, DEFAULT_TIMEOUT))
}

/// Tie a local config write to the vault and settings that authorized remote work.
pub struct ConfigEdit<'a> {
    path: &'a Path,
    revision: String,
}

impl<'a> ConfigEdit<'a> {
    pub fn capture(path: &'a Path, cfg: &Config, vault_override: Option<&Path>) -> Result<Self> {
        let text = std::fs::read_to_string(path)?;
        let table = text
            .parse::<toml::Table>()
            .map_err(|_| ShardsError::validation("The configuration file is invalid"))?;
        let current = crate::config::from_table(&table, vault_override)?;
        if current.vault() != cfg.vault()
            || current.sync != cfg.sync
            || current.todoist != cfg.todoist
            || current.core.me != cfg.core.me
        {
            return Err(config_edit_conflict());
        }
        Ok(Self {
            path,
            revision: crate::ids::sha256_hex(text.as_bytes()),
        })
    }

    fn apply(&self, edit: impl FnOnce(&mut toml_edit::DocumentMut) -> Result<()>) -> Result<()> {
        edit_config(self.path, &self.revision, edit)
    }
}

/// The issued token must still be shown if the local roster update fails.
pub struct IssuedAgentToken {
    pub metadata: Json,
    pub token: String,
    pub roster: Result<(bool, bool)>,
}

pub fn issue_agent_token(
    config: &ConfigEdit<'_>,
    admin: &Client,
    agent: &str,
    request: &Json,
) -> Result<IssuedAgentToken> {
    let mut metadata = admin.create_token(request)?;
    let token = metadata
        .as_object_mut()
        .and_then(|object| object.remove("token"))
        .and_then(|secret| secret.as_str().map(str::to_owned))
        .filter(|secret| !secret.is_empty())
        .ok_or_else(unknown_token_outcome)?;
    let mut changed = false;
    let roster = config
        .apply(|doc| {
            changed = !update_roster(doc, &[agent]).is_empty();
            Ok(())
        })
        .map(|()| (changed, changed));
    Ok(IssuedAgentToken {
        metadata,
        token,
        roster,
    })
}

/// `[core].timezone`, else the system's IANA zone. The hub has no local time of its own.
fn timezone(cfg: &Config) -> Result<String> {
    if let Zone::Named(zone) = cfg.zone() {
        return Ok(zone.name().to_string());
    }
    let from_link = || {
        let target = std::fs::read_link("/etc/localtime").ok()?;
        let name = target.to_str()?.split_once("zoneinfo/")?.1;
        Some(name.to_string())
    };
    std::env::var("TZ")
        .ok()
        .map(|tz| tz.trim_start_matches(':').to_string())
        .into_iter()
        .chain(from_link())
        .chain(std::fs::read_to_string("/etc/timezone").ok())
        .find_map(|name| match Zone::parse(&name) {
            Ok(Zone::Named(zone)) => Some(zone.name().to_string()),
            _ => None,
        })
        .ok_or_else(|| {
            ShardsError::validation(
                "sync setup: the system time zone is unknown; set [core].timezone to an IANA name \
                 such as Europe/Berlin",
            )
        })
}

/// This laptop's name: what was configured, else the host name.
pub fn default_device(cfg: &Config) -> String {
    cfg.sync.device.clone().unwrap_or_else(|| {
        rustix::system::uname()
            .nodename()
            .to_string_lossy()
            .into_owned()
    })
}

/// The Todoist bases and deletion marks to hand over, by file stem. The status file is the
/// laptop's own.
fn todoist_files(vault: &Path) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for prefix in ["", "deleted/"] {
        let dir = vault.join(".shards").join("todoist").join(prefix);
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(name) = name.strip_suffix(".json") else {
                continue;
            };
            let stem = format!("{prefix}{name}");
            if stem == "status"
                || !entry.file_type()?.is_file()
                || Key::parse(&format!("todoist/{stem}")).is_none()
            {
                continue;
            }
            out.insert(stem, std::fs::read_to_string(entry.path())?);
        }
    }
    Ok(out)
}

/// The task id and Todoist id of an imported task.
fn import_of(text: &str) -> Option<(String, String)> {
    let task = Task::from_meta(&record::parse(text)?.meta)?;
    Some((task.id, task.todoist_id?))
}

/// The same Todoist item under two ids would become two tasks that both sync with it, so a laptop
/// that imported on its own is not linked. Reads the hub before anything is uploaded.
fn refuse_double_import(cfg: &Config, hub: &Client) -> Result<()> {
    let mine: Vec<(String, String)> = tasks::task_files(cfg)
        .iter()
        .filter_map(|path| import_of(&std::fs::read_to_string(path).ok()?))
        .collect();
    if mine.is_empty() {
        return Ok(());
    }
    let mut theirs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut since = 0;
    loop {
        let reply = hub.sync(&SyncRequest {
            since,
            ..SyncRequest::default()
        })?;
        for record in &reply.records {
            if let Some((id, todoist_id)) = record.text.as_deref().and_then(import_of) {
                theirs.entry(todoist_id).or_default().insert(id);
            }
        }
        match reply.records.last() {
            Some(last) if reply.more && last.rev > since => since = last.rev,
            _ => break,
        }
    }
    let twice: Vec<&str> = mine
        .iter()
        .filter(|(id, todoist_id)| theirs.get(todoist_id).is_some_and(|ids| !ids.contains(id)))
        .map(|(id, _)| id.as_str())
        .collect();
    if twice.is_empty() {
        return Ok(());
    }
    let named: Vec<&str> = twice.iter().take(5).copied().collect();
    Err(ShardsError::Validation(format!(
        "sync setup: {} tasks here are Todoist items that the hub already holds under other ids \
         ({}{}); nothing was uploaded. Delete them here, or unlink their `todoist_id`, and run \
         setup again",
        twice.len(),
        named.join(", "),
        if twice.len() > named.len() {
            ", ..."
        } else {
            ""
        },
    )))
}

#[derive(Debug, Serialize)]
pub struct Setup {
    pub hub: String,
    pub device: String,
    pub token_created: bool,
    /// Whether the hub now syncs with Todoist.
    pub todoist: bool,
    /// Whether it does so on a timer, by this laptop's settings.
    pub todoist_repeats: bool,
    pub pass: Report,
}

/// A hub tells laptops apart by device name alone, for Todoist and for stored verdicts, so a second
/// live token under one name would make two laptops one.
fn refuse_taken_name(cfg: &Config, hub: &str, admin: &Client, device: &str) -> Result<()> {
    let now = now_utc().timestamp_millis();
    let live = admin.list_tokens()?.into_iter().find(|token| {
        token["device"] == device
            && token["revoked"].is_null()
            && token["expires"].as_i64().is_none_or(|at| at > now)
    });
    let Some(token) = live else {
        return Ok(());
    };
    let id = token["id"].as_str().unwrap_or("ID");
    let revoke = if cfg.sync.hub.is_some() {
        format!("`shards sync token revoke {id}`")
    } else {
        format!("`DELETE {hub}/admin/tokens/{id}` with the admin secret")
    };
    Err(ShardsError::Validation(format!(
        "sync setup: the hub already has a working token for a device named {device}, and this \
         laptop has none; nothing was changed. Run setup with another name (`--device NAME`), or, \
         if it is this laptop's old token, remove it first: {revoke}"
    )))
}

/// The hub takes a Todoist base without its task for a deleted task and closes the item, so
/// Todoist is handed over only once the hub holds every task.
fn all_on_the_hub(report: &Report) -> Result<()> {
    let problems: Vec<String> = report
        .skipped
        .iter()
        .chain(&report.refused)
        .map(|skip| format!("{}: {}", skip.what, skip.reason))
        .collect();
    if report.unsynced == 0 && problems.is_empty() {
        return Ok(());
    }
    let mut message = format!(
        "sync setup: this vault is linked, but the hub does not have every task yet (unsynced: {}), \
         so its Todoist sync was not turned on. Neither side syncs with Todoist until you run \
         setup again",
        report.unsynced
    );
    if !problems.is_empty() {
        let named: Vec<&str> = problems.iter().take(5).map(String::as_str).collect();
        message.push_str(&format!(
            ". Fix these files first ({}): {}",
            problems.len(),
            named.join("; ")
        ));
    }
    Err(ShardsError::Validation(message))
}

/// Link this vault to `hub` and upload it.
pub fn setup(
    cfg: &Config,
    config: &ConfigEdit<'_>,
    hub: &str,
    admin_secret: &str,
    device: &str,
) -> Result<Setup> {
    let hub = hub_url(hub)?;
    if let Some(linked) = cfg.sync.hub.as_deref().filter(|linked| *linked != hub) {
        return Err(ShardsError::Validation(format!(
            "sync setup: this vault is linked to {linked}; run `shards sync unlink` first"
        )));
    }
    let owner = cfg.core.me.as_deref().ok_or_else(|| {
        ShardsError::validation("sync setup: set [core].me to your name first; the hub's owner")
    })?;
    let zone = timezone(cfg)?;
    let vault = cfg.vault();
    let admin = Client::new(&hub, admin_secret, DEFAULT_TIMEOUT);
    let store = token_store(&hub);
    let works = match store.get() {
        Some(token) => Client::new(&hub, &token, DEFAULT_TIMEOUT).token_works()?,
        None => false,
    };
    if !works {
        refuse_taken_name(cfg, &hub, &admin, device)?;
    }
    let stored = admin.get_vault()?;
    // The hub replaces its list, so another laptop's names are sent back with this one's. It
    // refuses two spellings of one name, so this laptop's spelling replaces a stored one.
    let mut members: Vec<String> = stored["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|name| name.as_str().map(str::to_string))
        .collect();
    // Agent folders own tasks, so the hub must know them too. It accepts slugs only.
    let folders = crate::domain::agents::names(cfg);
    let folders = folders.iter().filter(|n| slugify(n) == **n);
    for name in cfg
        .tasks
        .collections
        .iter()
        .chain(folders)
        .map(String::as_str)
    {
        match members.iter_mut().find(|m| slugify(m) == slugify(name)) {
            Some(stored) => *stored = name.to_string(),
            None => members.push(name.to_string()),
        }
    }
    members.retain(|m| m == owner || slugify(m) != slugify(owner));
    admin.put_vault(owner, &zone, &members)?;

    if !works {
        // No expiry: a laptop that stops syncing after some months would do so unnoticed.
        let mut grant = json!({ "device": device, "days": null });
        if cfg.sync.memories {
            grant["memories"] = true.into();
        }
        if cfg.sync.forwarding {
            grant["forwarding"] = true.into();
        }
        let reply = admin.create_token(&grant)?;
        let token = reply
            .get("token")
            .and_then(|t| t.as_str())
            .ok_or_else(|| ShardsError::validation("sync setup: the hub sent no device token"))?;
        store.set(token)?;
    }
    let token = store
        .get()
        .ok_or_else(|| ShardsError::validation("sync setup: the device token was not stored"))?;
    if cfg.sync.memories {
        Client::new(&hub, &token, DEFAULT_TIMEOUT)
            .with_memories(true)
            .check_memory_sync()?;
    }
    if cfg.sync.forwarding {
        Client::new(&hub, &token, DEFAULT_TIMEOUT).check_forwarding()?;
    }
    refuse_double_import(cfg, &Client::new(&hub, &token, DEFAULT_TIMEOUT))?;

    let mut linked = cfg.clone();
    linked.sync = SyncConfig {
        hub: Some(hub.clone()),
        device: Some(device.to_string()),
        memories: cfg.sync.memories,
        forwarding: cfg.sync.forwarding,
    };
    // Held until the bases are on the hub: a local Todoist sync in between would move them.
    let lock = match cfg.todoist {
        Some(_) => Some(SyncLock::acquire(vault)?.ok_or_else(|| {
            ShardsError::Lock("sync setup: a Todoist sync is running; try again".to_string())
        })?),
        None => None,
    };
    let new_link = cfg.sync.hub.is_none();
    let reset_lock = if stored.is_null() || new_link {
        Some(state::pass_lock(vault)?.ok_or_else(|| {
            ShardsError::Lock("sync setup: a task sync is running; try again".to_string())
        })?)
    } else {
        None
    };
    config.apply(|doc| {
        let target = doc
            .entry("sync")
            .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()))
            .as_table_like_mut()
            .ok_or_else(|| ShardsError::validation("[sync] must be a table"))?;
        target.insert("device", toml_edit::value(device));
        target.insert("hub", toml_edit::value(hub.as_str()));
        for (setting, enabled) in [
            ("memories", cfg.sync.memories),
            ("forwarding", cfg.sync.forwarding),
        ] {
            if enabled {
                target.insert(setting, toml_edit::value(true));
            }
        }
        Ok(())
    })?;
    // A hub that was never set up holds nothing, whatever the bases say.
    if stored.is_null() {
        state::reset(vault)?;
        state::reset_memories(vault)?;
    }
    if new_link {
        state::save_status(vault, &state::Status::default())?;
    }
    if stored.is_null() || (new_link && !state::cursor(vault).is_ok_and(|cursor| cursor.hub == hub))
    {
        todoist_status::clear_mirrored(vault)?;
    }
    drop(reset_lock);

    let client = client(&linked)?;
    let mut report = pass::run(&linked, &client, Options::default())?;
    for _ in 1..MAX_SETUP_PASSES {
        if report.unsynced == 0 {
            break;
        }
        let before = report.unsynced;
        if let Some(lock) = &lock {
            lock.refresh();
        }
        report = pass::run(&linked, &client, Options::default())?;
        if report.unsynced >= before {
            break;
        }
    }

    if let Some(todoist) = &cfg.todoist {
        all_on_the_hub(&report)?;
        let files = todoist_files(vault)?;
        let mut batch = BTreeMap::new();
        let mut bytes = 0;
        for (stem, text) in files {
            // Escaping can double a JSON text, so half of what a request may carry.
            if bytes + stem.len() + text.len() > pass::MAX_BATCH_BYTES / 2 && !batch.is_empty() {
                client.put_todoist_files(&std::mem::take(&mut batch))?;
                bytes = 0;
            }
            bytes += stem.len() + text.len() + 16;
            batch.insert(stem, text);
        }
        // A refusal means the hub is already on, from an earlier setup or another laptop.
        if !batch.is_empty() {
            client.put_todoist_files(&batch)?;
        }
        let interval = if todoist.background {
            todoist.interval_secs
        } else {
            0
        };
        // Refused when another laptop turned it on; its settings stay.
        client.put_todoist(true, &todoist.projects, interval)?;
    }
    drop(lock);
    Ok(Setup {
        hub,
        device: device.to_string(),
        token_created: !works,
        todoist: cfg.todoist.is_some(),
        todoist_repeats: cfg
            .todoist
            .as_ref()
            .is_some_and(|todoist| todoist.background && todoist.interval_secs > 0),
        pass: report,
    })
}

#[derive(Debug, Serialize)]
pub struct Unlinked {
    #[serde(flatten)]
    pub pass: Report,
    /// What the person must know about Todoist, when it was not handed back.
    pub notice: Option<String>,
}

/// Stop the hub's Todoist sync, take its last records, then remove `[sync]`. The laptop then
/// syncs with Todoist again from the mirrored bases. A hub whose Todoist another laptop turned
/// on keeps running it, so this laptop's background sync is switched off.
pub fn unlink(cfg: &Config, config: &ConfigEdit<'_>, force: bool) -> Result<Unlinked> {
    let hub = cfg.sync.hub.as_deref().ok_or_else(not_linked)?;
    if force {
        return forget(cfg, config, hub);
    }
    hand_back(cfg, config).map_err(|error| {
        error.partial("`shards sync unlink --force` removes the link without the hub")
    })
}

fn remove_link(config: &ConfigEdit<'_>, disable_todoist: bool) -> Result<()> {
    config.apply(|doc| {
        if disable_todoist {
            let todoist = doc
                .get_mut("todoist")
                .and_then(toml_edit::Item::as_table_like_mut)
                .ok_or_else(|| ShardsError::validation("[todoist] must be a table"))?;
            todoist.insert("background", toml_edit::value(false));
        }
        doc.remove("sync");
        Ok(())
    })
}

/// Remove `[sync]` without the hub: it is gone or cannot be reached. Local files stay as they are.
fn forget(cfg: &Config, config: &ConfigEdit<'_>, hub: &str) -> Result<Unlinked> {
    let unsynced = pass::unsynced(cfg)?;
    let mut notice = format!(
        "the hub at {hub} was not contacted. It keeps the tasks it has, and {unsynced} local \
         changes it never got stay here only. This laptop's device token stays valid until you \
         revoke it: find its id with `GET {hub}/admin/tokens` and the admin secret, then \
         `DELETE {hub}/admin/tokens/ID`"
    );
    if cfg.todoist.is_some() {
        notice.push_str(
            ". The hub may still sync with Todoist, so Todoist background sync is now off here. \
             Only once the hub no longer syncs with Todoist, set `background = true` under \
             [todoist]; two syncs would duplicate tasks",
        );
    }
    remove_link(config, cfg.todoist.is_some())?;
    Ok(Unlinked {
        pass: Report {
            unsynced,
            ..Report::default()
        },
        notice: Some(notice),
    })
}

fn hand_back(cfg: &Config, config: &ConfigEdit<'_>) -> Result<Unlinked> {
    let client = client(cfg)?;
    let handed_back = match &cfg.todoist {
        Some(todoist) => client.put_todoist(false, &todoist.projects, todoist.interval_secs)?,
        None => true,
    };
    let report = pass::run(cfg, &client, Options::default())?;
    let notice = if handed_back {
        None
    } else {
        Some(
            "the hub keeps syncing with Todoist, because another laptop turned it on. Todoist \
             background sync is now off here. Once that laptop has run `shards sync unlink`, set \
             `background = true` under [todoist] to turn it on"
                .to_string(),
        )
    };
    remove_link(config, !handed_back)?;
    Ok(Unlinked {
        pass: report,
        notice,
    })
}

/// Bring back a task the hub deleted, then fetch it.
pub fn restore(cfg: &Config, id: &str) -> Result<Report> {
    if !(matches!(Key::parse(id), Some(Key::Task(_)))
        || cfg.sync.memories && matches!(Key::parse(id), Some(Key::Memory(_))))
    {
        return Err(ShardsError::validation(
            "sync restore: expected a task or enabled memory id",
        ));
    }
    let client = client(cfg)?;
    if !client.restore(id)? {
        return Err(ShardsError::TaskNotFound(id.to_string()));
    }
    pass::run(cfg, &client, Options::default())
}

#[derive(Debug, Serialize)]
pub struct Kept {
    pub name: String,
    pub id: String,
    pub title: String,
}

/// Every kept version in `<tasks>/.conflicts/`.
pub fn conflicts(cfg: &Config) -> Result<Vec<Kept>> {
    let mut out = Vec::new();
    for path in iter_md(&tasks::conflicts_dir(cfg)?, false, &[]) {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let doc = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| record::parse(&text));
        let field = |key: &str| {
            doc.as_ref()
                .and_then(|doc| meta_str(&doc.meta, key))
                .unwrap_or_default()
                .to_string()
        };
        out.push(Kept {
            name: name.to_string(),
            id: field("id"),
            title: field("title"),
        });
    }
    Ok(out)
}

/// Drop a kept version (`keep_other == false`), or write it as the task first. Returns the id of
/// the task that was written.
pub fn resolve(cfg: &Config, name: &str, keep_other: bool) -> Result<Option<String>> {
    if Key::parse(&format!("conflict/{name}")).is_none() {
        return Err(ShardsError::validation(
            "sync resolve: not the name of a kept version",
        ));
    }
    let path = safe_resolve(&cfg.spaces, &tasks::conflicts_dir(cfg)?.join(name))?;
    let text = std::fs::read_to_string(&path).map_err(|_| {
        ShardsError::Validation(format!("sync resolve: no kept version named {name}"))
    })?;
    let written = if keep_other {
        Some(write_task(cfg, &text)?)
    } else {
        None
    };
    cfg.trash_file(&path)?;
    Ok(written)
}

fn write_task(cfg: &Config, text: &str) -> Result<String> {
    let invalid = || {
        ShardsError::validation(
            "sync resolve: this version is not a valid task; fix the file or use --keep current",
        )
    };
    let doc = record::parse(text).ok_or_else(invalid)?;
    let task = Task::from_meta(&doc.meta).ok_or_else(invalid)?;
    if !matches!(Key::parse(&task.id), Some(Key::Task(_))) {
        return Err(invalid());
    }
    let _guard = tasks::lock_entity(cfg, &task.id)?;
    let root = tasks::root(cfg)?;
    let folder = root.join(if is_terminal(&task.status) {
        "done"
    } else {
        "open"
    });
    let id_name = format!("{}.md", task.id);
    // A file renamed by hand keeps its name, as it does in a pass.
    let old = pass::task_file(cfg, &task.id)?;
    let name = old
        .as_deref()
        .and_then(Path::file_name)
        .map_or_else(|| PathBuf::from(&id_name), PathBuf::from);
    let taken = |dest: &Path| {
        old.as_deref().is_some_and(|at| at != dest) && std::fs::symlink_metadata(dest).is_ok()
    };
    let mut dest = safe_resolve(&cfg.spaces, &folder.join(name))?;
    if taken(&dest) {
        dest = safe_resolve(&cfg.spaces, &folder.join(&id_name))?;
        if taken(&dest) {
            return Err(ShardsError::validation(
                "sync resolve: cannot move the task: another file has its name",
            ));
        }
    }
    let at = old.unwrap_or_else(|| dest.clone());
    atomic_write(&at, text)?;
    if at != dest {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(&at, &dest)?;
    }
    Ok(task.id)
}
