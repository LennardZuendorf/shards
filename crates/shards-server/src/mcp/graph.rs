//! Traverse a graph once over the merged, authorized hub and device snapshots.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use serde_json::{json, Value};
use shards::domain::context;
use shards::mcp::errors;
use shards::mcp::remote::{graph, Principal};
use shards::mcp::tools::GraphQuery;
use shards::spaces::Space;
use shards::text::slugify;
use shards::ShardsError;

use crate::hub::{bridge::Ticket, Grant, Hub, Kind, Vault};

pub(super) fn seed_space(seed: &str) -> Space {
    match seed.split_once('-').map(|(prefix, _)| prefix) {
        Some("t") => Space::Tasks,
        Some("m") => Space::Memories,
        Some("a") => Space::Assets,
        _ => Space::Notes,
    }
}

pub(super) fn refused() -> ShardsError {
    ShardsError::validation("remote operation refused; check authorized inputs")
}

pub(super) struct Pending {
    auth: (Grant, String),
    query: GraphQuery,
    list: bool,
    synced: Vec<Space>,
    hub_nodes: Option<Vec<Value>>,
    live: Result<Ticket, Value>,
}

impl Pending {
    pub(super) fn start(
        vault: &mut Vault,
        hub: &Hub,
        auth: (Grant, String),
        principal: &Principal,
        query: GraphQuery,
        list: bool,
        synced: Vec<Space>,
    ) -> Self {
        let live = hub.bridge.enqueue(
            auth.0.clone(),
            auth.1.clone(),
            principal,
            graph::SNAPSHOT_TOOL,
            &json!({}),
        );
        let hub_principal = principal.hub_only();
        let hub_nodes = vault
            .write(
                |config| graph::snapshot(config, &hub_principal, &synced),
                None,
            )
            .ok();
        Self {
            auth,
            query,
            list,
            synced,
            hub_nodes,
            live,
        }
    }

    pub(super) async fn answer(self, hub: &Hub) -> Value {
        let linked = match self.live {
            Ok(ticket) => hub.bridge.wait(ticket).await,
            Err(error) => error,
        };
        // The device checks the same grant on completion. Recheck here before returning
        // any hub data if the link failed while the caller's grant changed.
        if !hub
            .lookup(Kind::Agent, &self.auth.1)
            .await
            .is_ok_and(|grant| grant.as_ref() == Some(&self.auth.0))
        {
            return errors::failure(&ShardsError::kinded(
                "grant_changed",
                "the key changed while this call was running",
            ));
        }
        let local_nodes = linked
            .get("structuredContent")
            .and_then(|value| value.get("nodes"))
            .and_then(Value::as_array);
        let seed_space = seed_space(&self.query.seed_id);
        if (seed_space == Space::Notes && local_nodes.is_none())
            || (seed_space != Space::Notes && self.hub_nodes.is_none())
        {
            return errors::failure_envelope(&json!({
                "kind": "vault_unavailable",
                "message": "The graph seed's vault is unavailable.",
                "outcome": "not_started"
            }));
        }
        let missing: Vec<_> = (local_nodes.is_none())
            .then_some(Space::Notes)
            .into_iter()
            .chain(
                self.synced
                    .iter()
                    .copied()
                    .filter(|_| self.hub_nodes.is_none()),
            )
            .map(Space::name)
            .collect();
        let mut nodes = Nodes::default();
        nodes.extend(self.hub_nodes.into_iter().flatten(), &self.synced);
        nodes.extend(local_nodes.into_iter().flatten().cloned(), &[Space::Notes]);
        let Some(result) = nodes.walk(&self.query) else {
            return errors::failure(&refused());
        };
        if missing.is_empty() {
            return if self.list {
                errors::success(&json!(result.entries), true)
            } else {
                errors::success(&result.to_json(), false)
            };
        }
        let mut value = if self.list {
            json!({"result":result.entries})
        } else {
            result.to_json()
        };
        value["partial"] = true.into();
        value["missing_spaces"] = json!(missing);
        errors::success(&value, false)
    }
}

#[derive(Default)]
struct Nodes {
    by_id: BTreeMap<String, Value>,
    duplicate_ids: HashSet<String>,
}

impl Nodes {
    fn extend(&mut self, entries: impl IntoIterator<Item = Value>, spaces: &[Space]) {
        for entry in entries {
            let Some(id) = entry.get("id").and_then(Value::as_str) else {
                continue;
            };
            let space = seed_space(id);
            if !spaces.contains(&space)
                || !space
                    .id_prefix()
                    .is_some_and(|prefix| id.starts_with(prefix))
                || entry["space"] != space.name()
                || self.duplicate_ids.contains(id)
            {
                continue;
            }
            let id = id.to_owned();
            if self.by_id.insert(id.clone(), entry).is_some() {
                self.by_id.remove(&id);
                self.duplicate_ids.insert(id);
            }
        }
    }

    fn aliases<'a>(&'a self) -> impl Fn(&str) -> Option<&'a Value> + 'a {
        let mut stems = HashMap::new();
        let mut slugs = HashMap::new();
        for entry in self
            .by_id
            .values()
            .filter(|entry| entry["space"] == "notes")
        {
            if let Some(stem) = entry["path"]
                .as_str()
                .and_then(|path| Path::new(path).file_stem())
                .and_then(|stem| stem.to_str())
            {
                stems
                    .entry(stem)
                    .and_modify(|value| *value = None)
                    .or_insert(Some(entry));
            }
            if let Some(title) = entry["title"].as_str() {
                slugs
                    .entry(slugify(title))
                    .and_modify(|value| *value = None)
                    .or_insert(Some(entry));
            }
        }
        move |key: &str| -> Option<&'a Value> {
            let is_note = seed_space(key) == Space::Notes;
            if is_note {
                if key.trim().is_empty() {
                    return None;
                }
                if let Some(entry) = stems.get(key) {
                    return *entry;
                }
            }
            self.by_id.get(key).or_else(|| {
                if is_note {
                    slugs.get(&slugify(key)).copied().flatten()
                } else {
                    None
                }
            })
        }
    }

    fn walk(&self, query: &GraphQuery) -> Option<context::GraphResult> {
        let resolve = self.aliases();
        let seed = resolve(&query.seed_id)?.clone();
        let inbound = (query.direction != "out").then(|| {
            let mut index: HashMap<String, Vec<String>> = HashMap::new();
            for (id, entry) in &self.by_id {
                for target in entry["related"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    if self.by_id.contains_key(target) {
                        index.entry(target.to_owned()).or_default().push(id.clone());
                    }
                }
            }
            index
        });
        let mut result = context::walk(
            seed,
            &query.seed_id,
            query.depth,
            &query.direction,
            inbound.as_ref(),
            |key| resolve(key).cloned(),
        );
        for entry in &mut result.entries {
            if let Some(related) = entry.get_mut("related").and_then(Value::as_array_mut) {
                related.retain(|id| id.as_str().is_some_and(|id| self.by_id.contains_key(id)));
            }
        }
        Some(result)
    }
}
