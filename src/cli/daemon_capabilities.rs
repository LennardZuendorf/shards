//! Stable discovery identifiers for local CLI requests. The parsed command and its Clap
//! argument IDs define the wire inventory; presentation and transport context live outside it.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use clap::{Command, CommandFactory};
use serde_json::Value;

use super::{daemon_request::CAPABILITY, Cli};
use crate::spaces::Space;
use crate::{Result, ShardsError};

const OPERATIONS: &str = "cli.v1.operations";
const PRESENTATION: &str = "cli.v1.output.presentation";
pub const TEXT_FRAME: &str = "cli.v1.text-frame";

struct Registry {
    ids: BTreeSet<String>,
    defaults: BTreeMap<String, Vec<String>>,
}

fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut cli = Cli::command();
        cli.build();
        let mut registry = Registry {
            ids: BTreeSet::from([
                CAPABILITY.to_owned(),
                TEXT_FRAME.to_owned(),
                OPERATIONS.to_owned(),
                PRESENTATION.to_owned(),
                crate::core_client::input_capability(CAPABILITY, "config_revision"),
                crate::core_client::input_capability(CAPABILITY, "trash_policy"),
            ]),
            defaults: BTreeMap::new(),
        };
        for sub in cli.get_subcommands() {
            collect(sub, CAPABILITY, &mut registry);
        }
        // Filled by the client, so clap has no argument for it.
        for path in ["setup", "token.create", "token.list", "token.revoke"] {
            registry
                .ids
                .insert(format!("{CAPABILITY}.sync.{path}.input.admin_secret"));
        }
        registry
    })
}

fn collect(command: &Command, parent: &str, registry: &mut Registry) {
    let path = format!("{parent}.{}", command.get_name().replace('_', "-"));
    if matches!(
        path.as_str(),
        "cli.v1.help"
            | "cli.v1.daemon"
            | "cli.v1.completions"
            | "cli.v1.init"
            | "cli.v1.install"
            | "cli.v1.mcp"
            | "cli.v1.todoist.token"
            | "cli.v1.config.show"
            | "cli.v1.config.path"
            | "cli.v1.config.get"
    ) {
        return;
    }
    if command.get_name() == "help" {
        return;
    }
    if command.has_subcommands() {
        for sub in command.get_subcommands() {
            collect(sub, &path, registry);
        }
        // `sync --once` is an operation of the group itself.
        let own = |a: &clap::Arg| !a.is_global_set() && a.get_id() != "help";
        let takes_flags = command.get_arguments().any(own);
        if !takes_flags {
            return;
        }
    }
    registry.ids.insert(path.clone());
    for arg in command
        .get_arguments()
        .filter(|a| a.get_id().as_str() != "help")
    {
        let id = format!("{path}.input.{}", arg.get_id());
        registry.defaults.insert(
            id.clone(),
            arg.get_default_values()
                .iter()
                .filter_map(|s| s.to_str().map(str::to_owned))
                .collect(),
        );
        registry.ids.insert(id);
    }
}

fn owning_space(id: &str) -> Option<Space> {
    match id.strip_prefix("cli.v1.")?.split('.').next()? {
        "note" => Some(Space::Notes),
        "task" => Some(Space::Tasks),
        "memory" => Some(Space::Memories),
        "scratch" => Some(Space::Scratch),
        "asset" => Some(Space::Assets),
        _ => None,
    }
}

/// A missing space marker on a daemon that reports spaces lets the CLI preserve its
/// established disabled-space diagnostic without reading vault data or attempting a call.
pub fn ids(spaces: &[Space]) -> Vec<String> {
    let mut ids = registry()
        .ids
        .iter()
        .filter(|id| owning_space(id).is_none_or(|s| spaces.contains(&s)))
        .cloned()
        .collect::<Vec<_>>();
    ids.push("cli.v1.spaces".into());
    ids.extend(spaces.iter().map(|s| format!("cli.v1.space.{}", s.name())));
    ids
}

fn require_operation(path: &str, offered: &BTreeSet<String>) -> Result<()> {
    if offered.contains(path) {
        return Ok(());
    }
    if offered.contains("cli.v1.spaces") {
        if let Some(space) = owning_space(path) {
            if !offered.contains(&format!("cli.v1.space.{}", space.name())) {
                return Err(space.disabled_error());
            }
        }
    }
    Err(missing(path))
}

// The first cli.v1 daemon advertised its entire fixed contract with one ID. Freeze the
// inventory at that release so new client-side commands never inherit implicit support.
fn baseline() -> &'static BTreeSet<String> {
    static IDS: OnceLock<BTreeSet<String>> = OnceLock::new();
    IDS.get_or_init(|| {
        let mut ids = BTreeSet::new();
        for row in include_str!("daemon_v1_capabilities.txt").lines() {
            let mut fields = row.split_ascii_whitespace();
            if let Some(operation) = fields.next() {
                ids.insert(operation.to_owned());
                ids.extend(fields.map(|name| format!("{operation}.input.{name}")));
            }
        }
        ids
    })
}

fn missing(id: &str) -> ShardsError {
    ShardsError::CoreUnavailable(format!(
        "the running daemon does not support {id}; upgrade or restart it"
    ))
}

/// Remove an additive option only if its requested meaning equals its original default.
/// Refuse every unsupported non-default and unknown command before a mutation is submitted.
pub fn prepare(request: &mut Value, available: &BTreeSet<String>) -> Result<()> {
    if !available.contains(CAPABILITY) {
        return Err(missing(CAPABILITY));
    }
    if !available.contains(PRESENTATION) {
        if let Some(fields) = request.as_object_mut() {
            fields.remove("structured");
        }
    }
    for field in ["trash_policy", "config_revision"] {
        let id = crate::core_client::input_capability(CAPABILITY, field);
        if request.get(field).is_some_and(|v| !v.is_null()) && !available.contains(&id) {
            return Err(missing(&id));
        }
    }
    let available = if available.contains(OPERATIONS) {
        available
    } else {
        baseline()
    };
    let mut command = request
        .get_mut("command")
        .ok_or_else(|| ShardsError::validation("CLI invocation missing command"))?;
    let mut path = CAPABILITY.to_owned();
    loop {
        let map = command
            .as_object_mut()
            .filter(|m| m.len() == 1)
            .ok_or_else(|| ShardsError::validation("invalid CLI command"))?;
        let (name, fields) = map
            .iter_mut()
            .next()
            .ok_or_else(|| ShardsError::validation("empty CLI command"))?;
        path.push('.');
        path.push_str(&name.replace('_', "-"));
        if fields.get("sub").is_some_and(|s| !s.is_null()) {
            command = &mut fields["sub"];
            // A unit subcommand is serialized as its name alone.
            if let Some(unit) = command.as_str() {
                path.push('.');
                path.push_str(&unit.replace('_', "-"));
                return require_operation(&path, available);
            }
        } else {
            require_operation(&path, available)?;
            return prepare_fields(fields, &path, available);
        }
    }
}

fn prepare_fields(fields: &mut Value, path: &str, available: &BTreeSet<String>) -> Result<()> {
    let Some(map) = fields.as_object_mut() else {
        return Ok(());
    };
    let mut omit = Vec::new();
    for (name, value) in map.iter_mut() {
        if name == "out" {
            prepare_fields(value, path, available)?;
            continue;
        }
        let id = format!("{path}.input.{name}");
        if available.contains(&id) {
            continue;
        }
        let defaults = registry().defaults.get(&id);
        let matches_default = value.is_null()
            || matches!(value, Value::Array(values) if values.is_empty())
            || defaults.is_some_and(|defaults| match value {
                Value::String(s) => defaults.contains(s),
                Value::Number(_) | Value::Bool(_) => defaults.contains(&value.to_string()),
                _ => false,
            });
        if !matches_default {
            return Err(missing(&id));
        }
        omit.push(name.clone());
    }
    for key in omit {
        map.remove(&key);
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bootstrap_contract_uses_legacy_presentation_and_refuses_new_work() {
        let bootstrap = BTreeSet::from([CAPABILITY.to_owned()]);
        let mut existing = json!({"command":{"task":{"sub":{"new":{"title":"t","due":"tomorrow"}}}},
                                  "structured":true});
        prepare(&mut existing, &bootstrap).unwrap();
        assert!(existing.get("structured").is_none());
        let mut new_flag = json!({"command":{"task":{"sub":{"new":{"future_flag":true}}}}});
        assert!(prepare(&mut new_flag, &bootstrap).is_err());
        let mut dashboard = json!({"command":{"dashboard":{}}});
        assert!(prepare(&mut dashboard, &bootstrap).is_err());
        let mut revision = json!({"command":{"status":{}},"config_revision":"a"});
        assert!(prepare(&mut revision, &bootstrap).is_err());
    }

    #[test]
    fn disabled_space_is_absent_and_preserves_its_exit_two_diagnostic() {
        let available: BTreeSet<_> = ids(&[Space::Notes]).into_iter().collect();
        assert!(!available.contains("cli.v1.task.list"));
        let mut tasks = json!({"command":{"task":{"sub":{"list":{}}}}});
        let err = prepare(&mut tasks, &available).unwrap_err();
        assert_eq!(err.code(), 2);
        assert_eq!(err.to_string(), "space 'tasks' is disabled in [spaces]");
        assert!(available.contains("cli.v1.note.list"));
    }

    #[test]
    fn operation_discovery_respects_a_restricted_inventory() {
        let mut request = json!({"command":{"task":{"sub":{"new":{"title":"t","due":null}}}}});
        let mut offered = BTreeSet::from([CAPABILITY.to_owned(), OPERATIONS.to_owned()]);
        assert!(prepare(&mut request, &offered).is_err());
        offered.insert("cli.v1.task.new".into());
        offered.insert("cli.v1.task.new.input.title".into());
        prepare(&mut request, &offered).unwrap();
        assert!(request.pointer("/command/task/sub/new/due").is_none());
        request["command"]["task"]["sub"]["new"]["due"] = json!("tomorrow");
        assert!(prepare(&mut request, &offered).is_err());
    }
}
