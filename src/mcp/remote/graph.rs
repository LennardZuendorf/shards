//! Object-authorized graph snapshots for the unified hub's internal device link.

use std::cell::OnceCell;

use serde_json::{json, Value as Json};

use crate::config::Config;
use crate::domain::{self, FromMeta};
use crate::fm::Row;
use crate::model::{memory::Memory, note::Note, task::Task};
use crate::model::{memory::MEMORY_FIELDS, note::NOTE_FIELDS, task::TASK_FIELDS};
use crate::spaces::Space;
use crate::{render, Result, ShardsError};

use super::{redact_entry, Principal};

pub const SNAPSHOT_TOOL: &str = "shards_internal_graph_snapshot";

/// A metadata snapshot authorized by the authority that owns each row. Relationship
/// targets are resolved by the hub after the two sources are joined. Other generated
/// fields receive the usual remote redaction at the data source.
pub fn snapshot(cfg: &Config, principal: &Principal, spaces: &[Space]) -> Result<Vec<Json>> {
    principal.validate_config(cfg)?;
    let mut cfg = cfg.clone();
    cfg.spaces.set_principal(Some(principal.clone()));
    let known = OnceCell::new();
    let mut entries = Vec::new();
    for &space in spaces {
        if !principal.allows(space, false) {
            return Err(ShardsError::validation("remote access denied"));
        }
        cfg.root(space)?;
        let rows = match space {
            Space::Notes => domain::notes::rows(&cfg),
            Space::Tasks => domain::tasks::rows(&cfg),
            Space::Memories => domain::memories::rows(&cfg),
            _ => return Err(ShardsError::validation("remote access denied")),
        };
        for row in rows {
            let Some(mut entry) = graph_entry(space, row) else {
                continue;
            };
            redact_entry(&cfg, &known, &mut entry, true, true);
            if entry["space"] == space.name() {
                entries.push(entry);
            }
        }
    }
    Ok(entries)
}

fn graph_entry(space: Space, row: Row) -> Option<Json> {
    let stem = row.path.file_stem().and_then(|stem| stem.to_str());
    let order = match space {
        Space::Notes if Note::from_meta(&row.meta).is_some() => NOTE_FIELDS.fields(),
        Space::Tasks if stem == Some(Task::from_meta(&row.meta)?.id.as_str()) => {
            TASK_FIELDS.fields()
        }
        Space::Memories if stem == Some(Memory::from_meta(&row.meta)?.id.as_str()) => {
            MEMORY_FIELDS.fields()
        }
        _ => return None,
    };
    Some(render::entry(&row.meta, order, None, Some(&row.path)))
}

/// The device completion body is limited to 4 MiB and 100,000 JSON tokens by the hub.
/// Leave space for the transport envelope and report a failed source explicitly if it
/// cannot be sent in one ticket.
pub fn linked_snapshot(cfg: &Config, principal: &Principal) -> Result<Json> {
    let entries = snapshot(cfg, principal, &[Space::Notes])?;
    let value = json!({"content": [], "structuredContent": {"nodes": entries}});
    let bytes = serde_json::to_vec(&value)
        .map_err(|_| ShardsError::validation("cannot encode the linked graph"))?;
    if bytes.len() > 3 * 1024 * 1024 || json_tokens(&value) > 90_000 {
        return Err(ShardsError::kinded(
            "vault_unavailable",
            "The linked graph exceeds the device response limit.",
        ));
    }
    Ok(value)
}

fn json_tokens(value: &Json) -> usize {
    match value {
        Json::Array(values) => values.iter().map(json_tokens).sum::<usize>() + values.len() + 1,
        Json::Object(values) => {
            values.values().map(json_tokens).sum::<usize>() + 2 * values.len() + 1
        }
        _ => 0,
    }
}
