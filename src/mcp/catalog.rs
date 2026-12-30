//! One mapping for discovery and dispatch on every compact transport.
use super::{errors, schema, ToolProfile};
use crate::error::{Result, ShardsError};
use serde_json::{json, Value};

struct Group {
    name: &'static str,
    description: &'static str,
    branches: &'static [(&'static str, &'static str)],
}

const GROUPS: &[Group] = &[
    Group {
        name: "shards_task_query",
        description: "Read one task by ID, list matching tasks, or preview the next ready task. Returns details for get and matching records for list. Use task_assignment to reserve work.",
        branches: &[("get", "shards_task_get"), ("list", "shards_task_list"), ("next", "shards_task_next")],
    },
    Group {
        name: "shards_task_create",
        description: "Create a task and return its ID. Set owner for accountability. Claim separately to start work.",
        branches: &[("", "shards_task_new")],
    },
    Group {
        name: "shards_task_append",
        description: "Add progress or evidence to a task and return the updated record. Check for an existing entry before retrying.",
        branches: &[("", "shards_task_append")],
    },
    Group {
        name: "shards_task_update",
        description: "Patch fields, reopen a task or finish an occurrence. Finishing a recurring task advances its due date. Read the current task before retrying an uncertain finish.",
        branches: &[("patch", "shards_task_update"), ("finish", "shards_task_finish")],
    },
    Group {
        name: "shards_task_assignment",
        description: "Claim or release a task, or select and claim the next ready task in one call. Verify the returned holder before working. Use task_update to change the accountable owner.",
        branches: &[("claim", "shards_task_claim"), ("release", "shards_task_release"), ("claim_next", "shards_task_next")],
    },
    Group {
        name: "shards_task_dependency",
        description: "Block a task on another task or remove that dependency. Returns the changed task.",
        branches: &[("block", "shards_task_block"), ("unblock", "shards_task_unblock")],
    },
    Group {
        name: "shards_task_cancel",
        description: "Cancel a task that will no longer be done. Use finish for completed work.",
        branches: &[("", "shards_task_cancel")],
    },
    Group {
        name: "shards_note_query",
        description: "Get one note by ID or list notes matching filters.",
        branches: &[("get", "shards_note_get"), ("list", "shards_note_list")],
    },
    Group {
        name: "shards_note_write",
        description: "Create a note, append text or edit fields. Returns the saved note.",
        branches: &[("create", "shards_note_new"), ("append", "shards_note_append"), ("update", "shards_note_update")],
    },
    Group {
        name: "shards_note_lock",
        description: "Claim or release editing rights on a note. Check the returned holder before editing.",
        branches: &[("claim", "shards_note_claim"), ("release", "shards_note_release")],
    },
    Group {
        name: "shards_note_adopt",
        description: "Assign note IDs to existing Markdown files under the notes root. Check returned IDs before retrying.",
        branches: &[("", "shards_note_adopt")],
    },
    Group {
        name: "shards_memory_query",
        description: "Get a complete memory by ID or list matching memories.",
        branches: &[("get", "shards_memory_get"), ("list", "shards_memory_list")],
    },
    Group {
        name: "shards_memory_recall",
        description: "Retrieve relevant memories by meaning and importance. Check for an existing match before saving a new lesson.",
        branches: &[("", "shards_memory_recall")],
    },
    Group {
        name: "shards_memory_write",
        description: "Save a new memory, append evidence or update fields. Returns the saved memory.",
        branches: &[("create", "shards_memory_new"), ("append", "shards_memory_append"), ("update", "shards_memory_update")],
    },
    Group {
        name: "shards_memory_supersede",
        description: "Mark an old memory as replaced by another. Verify both IDs before linking.",
        branches: &[("", "shards_memory_supersede")],
    },
    Group {
        name: "shards_memory_forget",
        description: "Delete a memory by ID. Verify its contents first.",
        branches: &[("", "shards_memory_forget")],
    },
    Group {
        name: "shards_scratch_query",
        description: "Read scratch entries in your permitted namespace.",
        branches: &[("get", "shards_scratch_get"), ("list", "shards_scratch_list")],
    },
    Group {
        name: "shards_scratch_write",
        description: "Write to your scratch space and return the saved entry.",
        branches: &[("set", "shards_scratch_set"), ("append", "shards_scratch_append")],
    },
    Group {
        name: "shards_asset_query",
        description: "Get a local asset by ID or list matching asset records.",
        branches: &[("get", "shards_asset_get"), ("list", "shards_asset_list")],
    },
    Group {
        name: "shards_asset_attach",
        description: "Embed an asset by ID and return its updated metadata. Check existing links before retrying.",
        branches: &[("", "shards_asset_attach")],
    },
    Group {
        name: "shards_context",
        description: "Read a guide topic, recent activity, graph or related context for a record. Choose session_start to resume your own work.",
        branches: &[("recent_activity", "shards_recent_activity"), ("build_context", "shards_build_context"), ("graph", "shards_graph"), ("guide", "shards_guide")],
    },
    Group {
        name: "shards_session_start",
        description: "Resume work with your tasks, mentions, memories and recent activity where permitted.",
        branches: &[("", "shards_session_start")],
    },
    Group {
        name: "shards_search",
        description: "Find matching records across permitted spaces. A text query returns ranked hits with search mode.",
        branches: &[("", "shards_search")],
    },
    Group {
        name: "shards_health",
        description: "Check search health and index availability.",
        branches: &[("", "shards_health")],
    },
    Group {
        name: "shards_project",
        description: "Read the project summary and visible related records by project ID.",
        branches: &[("", "shards_project")],
    },
];
fn allowed(profile: ToolProfile, group: &Group, op: &str, canonical: &str) -> bool {
    use ToolProfile::*;
    let name = group.name;
    match profile {
        All => true,
        Memory => super::MEMORY_TOOLS.contains(&canonical),
        Compact => true,
        Agent => match name {
            "shards_memory_write" => matches!(op, "create" | "append"),
            "shards_scratch_query" => op == "get",
            "shards_scratch_write" => op == "set",
            "shards_search"
            | "shards_context"
            | "shards_session_start"
            | "shards_memory_recall" => true,
            _ => name.starts_with("shards_task_") && name != "shards_task_cancel",
        },
        Tasks => {
            name.starts_with("shards_task_")
                || matches!(
                    name,
                    "shards_search" | "shards_context" | "shards_session_start"
                )
        }
        Knowledge => {
            name.starts_with("shards_note_")
                || name.starts_with("shards_asset_")
                || matches!(name, "shards_search" | "shards_context" | "shards_project")
        }
        Readonly => {
            op == "next" || schema::find(canonical).is_some_and(|t| t.ann == schema::Ann::ReadOnly)
        }
        MemoryCompact => name.starts_with("shards_memory_"),
    }
}

pub(super) fn mounts(profile: ToolProfile, name: &str) -> bool {
    GROUPS.iter().any(|g| {
        g.branches
            .iter()
            .any(|&(op, n)| n == name && allowed(profile, g, op, n))
    })
}

fn available_branches<'a>(
    profile: ToolProfile,
    group: &'static Group,
    tools: &'a [Value],
) -> impl Iterator<Item = (&'static str, &'static str, &'a Value)> {
    group.branches.iter().filter_map(move |&(op, name)| {
        if !allowed(profile, group, op, name) {
            return None;
        }
        let tool = tools.iter().find(|tool| tool["name"] == name)?;
        (op != "claim_next" || tool["inputSchema"]["properties"].get("claim").is_some())
            .then_some((op, name, tool))
    })
}

fn fields(profile: ToolProfile, remote: bool, canonical: &str, op: &str, key: &str) -> bool {
    if remote
        && matches!(
            canonical,
            "shards_task_next" | "shards_task_claim" | "shards_task_release"
        )
        && matches!(key, "session" | "label" | "harness")
    {
        return false;
    }
    if canonical == "shards_search"
        && (profile == ToolProfile::Tasks && matches!(key, "kind" | "project" | "spaces")
            || profile == ToolProfile::Knowledge && matches!(key, "kind" | "status"))
    {
        return false;
    }
    if canonical == "shards_task_next" {
        if key == "claim" {
            return false;
        }
        if op == "next" {
            return matches!(key, "mine" | "project" | "tags");
        }
    }
    key != "supersedes" || profile.mounts("shards_memory_supersede")
}

/// Short versions of common or verbose descriptions. Other fields use the
/// canonical description from the supplied schema, including transport overrides.
fn concise_description(name: &str, field: &str) -> Option<&'static str> {
    Some(match (name, field) {
        ("shards_task_get", "id") | (_, "task_id") => "Task ID.",
        ("shards_note_get", "id") => "Note ID (n-...) or unique title slug.",
        (_, "project_id") => "Project note ID (n-...) or unique title slug.",
        (_, "asset_id") => "Content-addressed asset ID (a-...).",
        (_, "seed_id") => "Starting record ID.",
        (_, "depth") => "Link depth. 0 = seed only.",
        (_, "direction") => "out follows links, in finds backlinks, both searches both ways.",

        ("shards_task_new" | "shards_note_new" | "shards_memory_new", "title") => {
            "Title. Duplicate slugs warn."
        }
        ("shards_task_update" | "shards_memory_update", "title") => {
            "Rename without changing ID."
        }
        ("shards_scratch_set", "body") => "Replacement Markdown body.",
        (_, "body") => "Markdown with [[wikilinks]].",
        ("shards_task_new", "owner") => {
            "Accountable roster member. Default you."
        }
        ("shards_task_update", "owner") => {
            "New accountable owner. Preserves claim."
        }
        ("shards_note_new" | "shards_memory_new", "owner") => {
            "Roster owner. Default you."
        }
        ("shards_memory_update", "owner") => "New owner from the roster if set. Omit to keep it.",
        ("shards_note_adopt", "owner") => "Owner to add when absent. Use the roster if set.",
        ("shards_task_release" | "shards_note_release", "owner") => {
            "Agent releasing the claim. Defaults to you."
        }
        ("shards_session_start", "owner") => "Agent whose work to show. Defaults to you.",
        ("shards_task_list", "owner") => "Exact accountable-agent filter.",
        (_, "owner") => "Exact owner.",
        ("shards_memory_list" | "shards_memory_recall" | "shards_asset_list", "mine") => {
            "Only your records."
        }
        (_, "mine") => "Owned or claimed by you.",
        (_, "agent") => "Scratch owner. Default you.",

        ("shards_task_list", "status") => "Comma-separated open, claimed, done or cancelled.",
        ("shards_task_update", "status") => {
            "open reopens and clears the claim."
        }
        ("shards_search", "status") => "Exact task status. Excludes records without it.",
        ("shards_note_new", "note_type") => "Note type. Also selects its folder.",
        ("shards_note_list", "note_type") => "Exact note type. Omit for all types.",
        (_, "new_type") => "New type moves the note to its folder. Omit to keep its type.",
        ("shards_search", "kind") => "Exact memory kind. Excludes other records.",
        ("shards_memory_update", "kind") => "New memory kind. Omit to keep it.",
        ("shards_memory_new", "kind") => "Memory kind used as a recall filter.",
        (_, "kind") => "Memory kind.",
        ("shards_memory_new", "scope") => {
            "shared with agents or private to owner."
        }
        ("shards_memory_list", "scope") => "Exact scope. Private records are owner-only.",
        ("shards_memory_update", "scope") => "New visibility. Omit to keep it.",
        ("shards_memory_supersede", "by") => "Replacement memory ID (m-...).",
        ("shards_memory_forget", "target") => "Memory ID (m-...) or title slug to delete.",

        ("shards_search", "query") => "Text to rank. Omit for an unscored tag pull.",
        ("shards_memory_recall", "query") => "Text to match against memories.",
        (_, "full") => "Full body unless meta_only.",
        ("shards_session_start", "meta_only") => {
            "Set false for task bodies."
        }
        (_, "meta_only") => "Omit snippets.",
        (_, "spaces") => {
            "Search permitted notes, tasks, memories, scratch or assets. Omit for defaults."
        }
        ("shards_recent_activity", "since") => {
            "Earliest activity. Use 7d, 12h, 2w or an ISO-8601 date or datetime."
        }
        (_, "since") => "Updated since 7d, 12h, 2w or ISO date/time.",
        ("shards_search", "project") => {
            "Existing project note ID or slug."
        }
        ("shards_memory_recall", "project") => {
            "Existing project note ID or slug."
        }
        ("shards_task_list" | "shards_task_next", "project") => {
            "Exact project note ID."
        }
        ("shards_task_new" | "shards_memory_new", "project") => {
            "Project note ID."
        }
        ("shards_task_update" | "shards_memory_update", "project") => {
            "Project ID. Empty clears, omit keeps."
        }
        ("shards_task_list", "section") => {
            "Exact section name. Use none for tasks without a section."
        }
        ("shards_task_new", "section") => "Section name within the project.",
        ("shards_task_update", "section") => {
            "Section. Empty clears, omit keeps."
        }
        (_, "section") => "Create heading if missing. Omit for end.",
        ("shards_task_list", "sort") => "updated, created, title, priority, due or order. Defaults to priority for available/ready, updated otherwise.",
        ("shards_task_list", "ready") => "Unclaimed open tasks with blockers satisfied and recurrence due. Sorts by priority.",
        ("shards_task_list", "overdue") => "Unfinished tasks whose due date or local due time passed.",
        ("shards_task_list", "stale") => "Updated before this cutoff. Same formats as since.",
        ("shards_task_list", "parent") => "Direct subtasks of this t-... ID. none selects root tasks.",
        ("shards_task_new", "recur") => "RRULE FREQ=DAILY/WEEKLY/MONTHLY/YEARLY. Optional INTERVAL, weekly BYDAY, monthly BYMONTHDAY, yearly BYMONTH and BYMONTHDAY.",
        ("shards_task_update", "recur") => "Repeat rule in RRULE format. Empty string clears it.",
        ("shards_task_new", "recur_from") => "Advance from due (default) or completion.",
        (_, "priority") => "urgent > high > normal > low > unset.",
        ("shards_task_finish", "final") => "End the recurring series. Omit to advance its due date.",
        ("shards_task_finish", "expected_due") => "Due you read (YYYY-MM-DD or YYYY-MM-DDTHH:MM, empty for none). A recurring mismatch skips the write.",
        ("shards_task_finish", "outcome") => "Text for ## Outcome. Skipped on a recurring advance.",
        (_, "claimer") => "Claimant. Default you.",
        (_, "takeover") => "Take over after 2 idle days.",
        (_, "timestamp") => "Prefix ISO time and actor.",
        ("shards_session_start", "team") => "Include team activity. Tasks and mentions stay agent-scoped.",
        ("shards_session_start", "budget") => "Character budget. Trims bodies, then rows. 0 is unbounded.",
        ("shards_search", "threshold") => "Minimum score (0-1). Omit for the configured or engine floor.",
        ("shards_memory_recall", "threshold") => "Minimum weighted score after ranking (0-1).",
        ("shards_task_update" | "shards_note_update" | "shards_memory_update", "tags") =>
            "x,y adds tags, +x,-y adds/removes, =x,y replaces all.",
        ("shards_task_new" | "shards_note_new" | "shards_memory_new", "tags") => "Initial tags.",
        (_, "tags") => "Match all tags.",
        (_, "any_tag") => "Match any listed tag.",
        _ => return None,
    })
}

fn branch(profile: ToolProfile, remote: bool, tool: &Value, op: &str) -> Value {
    let mut input = tool["inputSchema"].clone();
    let name = tool["name"].as_str().unwrap_or_default();
    input["additionalProperties"] = false.into();
    if let Some(props) = input["properties"].as_object_mut() {
        props.retain(|key, _| fields(profile, remote, name, op, key));
        for (key, v) in props.iter_mut() {
            if let Some(description) = concise_description(name, key) {
                v["description"] = description.into();
            }
            if v["type"]
                .as_array()
                .is_some_and(|types| types.iter().any(|t| t == "null"))
            {
                if let Some(values) = v.get_mut("enum").and_then(Value::as_array_mut) {
                    if !values.contains(&Value::Null) {
                        values.push(Value::Null)
                    }
                }
            }
        }
        if name == "shards_session_start" {
            for (key, default) in [("budget", json!(6000)), ("meta_only", json!(true))] {
                if let Some(property) = props.get_mut(key) {
                    property["default"] = default;
                }
            }
        }
        if !op.is_empty() {
            props.insert("op".into(), json!({"const":op}));
        }
    }
    if !op.is_empty() {
        let mut required = input["required"].as_array().cloned().unwrap_or_default();
        required.push("op".into());
        input["required"] = required.into();
    }
    match name {
        "shards_task_block" => {
            if let Some(on) = input["properties"].get_mut("on") {
                on["minItems"] = 1.into();
            }
        }
        "shards_task_unblock" => {
            input["anyOf"] = json!([
                {"required": ["on"], "properties": {"on": {"type": "array", "minItems": 1}}},
                {"required": ["all"], "properties": {"all": {"const": true}}},
            ]);
        }
        _ => {}
    }
    input
}

/// Project an already permission-filtered list, preserving daemon field availability.
pub fn project(profile: ToolProfile, tools: &[Value], remote: bool) -> Vec<Value> {
    if !profile.compact() {
        return tools
            .iter()
            .filter(|t| t["name"].as_str().is_some_and(|n| profile.mounts(n)))
            .cloned()
            .collect();
    }
    let has_recall = profile.mounts("shards_memory_recall")
        && tools
            .iter()
            .any(|tool| tool["name"] == "shards_memory_recall");
    GROUPS
        .iter()
        .filter_map(|group| {
            let mut schemas = Vec::new();
            let mut ops = Vec::new();
            let mut read = true;
            let mut repeat = true;
            let mut destructive = false;

            for (op, _, tool) in available_branches(profile, group, tools) {
                read &= op == "next" || tool["annotations"]["readOnlyHint"] == true;
                repeat &= tool["annotations"]["idempotentHint"] == true;
                destructive |= tool["annotations"]["destructiveHint"] == true;

                if !op.is_empty() {
                    ops.push(op);
                }
                schemas.push(branch(profile, remote, tool, op));
            }
            if schemas.is_empty() {
                return None;
            }
            let input = if ops.is_empty() {
                schemas.pop()?
            } else {
                json!({
                    "type": "object",
                    "properties": {"op": {"type": "string", "enum": ops, "description": "Action."}},
                    "required": ["op"],
                    "oneOf": schemas,
                })
            };
            let description = match group.name {
                "shards_task_query" if !ops.contains(&"next") => {
                    "Get one task by ID or list matching tasks."
                }
                "shards_task_query" if profile == ToolProfile::Readonly => {
                    "Get, list or preview ready tasks without claiming."
                }
                "shards_memory_write" if profile == ToolProfile::Agent => {
                    "Save a new memory or append to an existing one. Returns the saved memory."
                }
                "shards_context" if !ops.contains(&"guide") => {
                    "Read available activity, graph or related records. Choose an advertised op."
                }
                _ => group.description,
            };
            let mut description = description.to_owned();
            if group.name == "shards_search" && has_recall {
                description
                    .push_str(" Use shards_memory_recall for past decisions and preferences.");
            }
            Some(json!({
                "name": group.name,
                "description": description,
                "inputSchema": input,
                "annotations": {
                    "readOnlyHint": read,
                    "idempotentHint": repeat,
                    "destructiveHint": destructive,
                },
            }))
        })
        .collect()
}
/// Resolve one canonical operation before any write.
pub fn resolve(
    profile: ToolProfile,
    tools: &[Value],
    remote: bool,
    name: &str,
    args: &Value,
) -> Result<(&'static str, Value)> {
    let branches = if profile.compact() {
        let unknown = || ShardsError::kinded("unknown_tool", format!("unknown tool: '{name}'"));
        let group = GROUPS.iter().find(|g| g.name == name).ok_or_else(unknown)?;
        let mut branches = available_branches(profile, group, tools).peekable();
        if branches.peek().is_none() {
            return Err(unknown());
        }
        Some(branches)
    } else {
        None
    };
    let obj = args
        .as_object()
        .ok_or_else(|| errors::wrong_type("arguments", "object"))?;
    let (op, canonical, tool) = if let Some(mut branches) = branches {
        let op = match obj.get("op") {
            None => "",
            Some(v) => v
                .as_str()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| errors::wrong_type("op", "operation name"))?,
        };
        branches
            .find(|&(key, _, _)| key == op)
            .ok_or_else(|| ShardsError::validation("choose an available op from tools/list"))?
    } else {
        let definition = schema::find(name)
            .filter(|_| profile.mounts(name))
            .ok_or_else(|| errors::unknown_tool(name))?;
        let tool = tools
            .iter()
            .find(|tool| tool["name"] == definition.name)
            .ok_or_else(|| errors::unknown_tool(name))?;
        ("", definition.name, tool)
    };
    let props = &tool["inputSchema"]["properties"];
    let mut input = obj.clone();
    if !op.is_empty() {
        input.remove("op");
    }
    for (key, value) in &input {
        if props.get(key).is_none()
            || (profile.compact() && !fields(profile, remote, canonical, op, key))
        {
            return Err(ShardsError::Validation(format!(
                "unsupported parameter '{key}' for '{name}'"
            )));
        }
        if profile.compact() && !valid(&props[key], value) {
            return Err(ShardsError::Validation(format!(
                "invalid value for '{key}'"
            )));
        }
    }
    for k in tool["inputSchema"]["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if input.get(k).is_none_or(Value::is_null) {
            return Err(errors::missing(k));
        }
    }
    if op == "claim_next" {
        input.insert("claim".into(), true.into());
    }
    if profile.compact()
        && matches!(canonical, "shards_task_block" | "shards_task_unblock")
        && input
            .get("on")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty)
        && (canonical == "shards_task_block" || input.get("all") != Some(&Value::Bool(true)))
    {
        let message = if canonical == "shards_task_block" {
            "pass on with at least one task ID"
        } else {
            "pass on with task IDs, or all=true"
        };
        return Err(ShardsError::validation(message));
    }
    if profile.compact() && canonical == "shards_session_start" {
        for (key, default) in [("budget", json!(6000)), ("meta_only", json!(true))] {
            if props.get(key).is_some() {
                input.entry(key).or_insert(default);
            }
        }
    }
    Ok((canonical, Value::Object(input)))
}

fn valid(schema: &Value, value: &Value) -> bool {
    let matches = |ty: &Value| match ty.as_str() {
        Some("string") => value.is_string(),
        Some("integer") => value.is_i64(),
        Some("number") => value.is_number(),
        Some("boolean") => value.is_boolean(),
        Some("array") => value
            .as_array()
            .is_some_and(|a| a.iter().all(Value::is_string)),
        Some("null") => value.is_null(),
        _ => false,
    };
    let ty = &schema["type"];
    (ty.is_null() || matches(ty) || ty.as_array().is_some_and(|t| t.iter().any(matches)))
        && (value.is_null() || schema["enum"].as_array().is_none_or(|a| a.contains(value)))
}

/// Resolve a compact name for the enrolled host's pre/post call guard. The guard
/// still verifies the MCP namespace, actor, observed session and canonical result.
pub fn guard_verb(suffix: &str, args: &Value) -> Option<&'static str> {
    let group = GROUPS
        .iter()
        .find(|g| g.name.strip_prefix("shards_") == Some(suffix))?;
    let op = match args.get("op") {
        None => "",
        Some(value) => value.as_str()?,
    };
    let (_, name) = group.branches.iter().find(|(branch, _)| *branch == op)?;
    name.strip_prefix("shards_")
}

#[test]
fn compact_optional_fields_do_not_acquire_null_enum_constraints() {
    fn check(value: &Value) {
        if let Some(fields) = value.as_object() {
            if let Some(values) = fields.get("enum") {
                assert!(values.is_array(), "{value}");
            }
            for child in fields.values() {
                check(child)
            }
        }
        if let Some(items) = value.as_array() {
            for child in items {
                check(child)
            }
        }
    }
    check(&schema::tools_list(ToolProfile::Compact))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canonical() -> Vec<Value> {
        schema::TOOLS.iter().map(schema::ToolDef::json).collect()
    }

    #[test]
    fn compact_parameters_are_documented_within_the_catalog_budgets() {
        for profile in [
            ToolProfile::Compact,
            ToolProfile::Agent,
            ToolProfile::Tasks,
            ToolProfile::Knowledge,
            ToolProfile::Readonly,
            ToolProfile::MemoryCompact,
        ] {
            for remote in [false, true] {
                let tools = Value::Array(project(profile, &canonical(), remote));
                let limit = if profile == ToolProfile::Agent {
                    22_000
                } else {
                    44 * 1024
                };
                let bytes = tools.to_string().len();
                assert!(bytes <= limit, "{profile:?} remote={remote}: {bytes} bytes");
                for tool in tools.as_array().into_iter().flatten() {
                    let schema = &tool["inputSchema"];
                    let branches = schema["oneOf"].as_array().into_iter().flatten();
                    for branch in std::iter::once(schema).chain(branches) {
                        for (field, property) in
                            branch["properties"].as_object().into_iter().flatten()
                        {
                            let fixed_op = field == "op" && property.get("const").is_some();
                            assert!(
                                fixed_op
                                    || property["description"]
                                        .as_str()
                                        .is_some_and(|doc| !doc.trim().is_empty()),
                                "{profile:?} remote={remote}: {}.{field}",
                                tool["name"]
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn compact_search_mentions_recall_only_when_mounted_and_permitted() {
        for profile in [
            ToolProfile::Compact,
            ToolProfile::Tasks,
            ToolProfile::Knowledge,
        ] {
            for permitted in [false, true] {
                let mut tools = canonical();
                tools.retain(|tool| permitted || tool["name"] != "shards_memory_recall");
                let projected = project(profile, &tools, true);
                let search = projected
                    .iter()
                    .find(|tool| tool["name"] == "shards_search");
                let description = search
                    .and_then(|tool| tool["description"].as_str())
                    .unwrap_or_default();
                assert!(!description.is_empty(), "{profile:?} search missing");
                assert_eq!(
                    description.contains("shards_memory_recall"),
                    profile == ToolProfile::Compact && permitted
                );
            }
        }
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn compact_hidden_tool_names_are_unknown_but_hidden_operations_are_invalid() {
        let mut tools = canonical();
        let error = resolve(
            ToolProfile::Agent,
            &tools,
            false,
            "shards_task_cancel",
            &json!({"task_id":"t-1"}),
        )
        .expect_err("agent does not mount cancel");
        assert_eq!(error.kind(), "unknown_tool");
        tools.retain(|tool| {
            tool["name"] != "shards_task_cancel" && tool["name"] != "shards_task_finish"
        });
        let error = resolve(
            ToolProfile::Compact,
            &tools,
            true,
            "shards_task_cancel",
            &Value::Null,
        )
        .expect_err("the grant does not expose cancel");
        assert_eq!(error.kind(), "unknown_tool");
        let error = resolve(
            ToolProfile::Compact,
            &tools,
            true,
            "shards_task_update",
            &json!({"op":"finish","task_id":"t-1"}),
        )
        .expect_err("the grant permits patch but not finish");
        assert_eq!(error.kind(), "validation");
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn compact_dependency_requires_some_blockers_or_explicitly_removing_all() {
        let tools = canonical();
        let projected = project(ToolProfile::Compact, &tools, false);
        let tool = projected
            .iter()
            .find(|tool| tool["name"] == "shards_task_dependency")
            .expect("dependency tool");
        let branches = &tool["inputSchema"]["oneOf"];
        assert_eq!(branches[0]["properties"]["on"]["minItems"], 1);
        assert_eq!(
            branches[1]["anyOf"],
            json!([
                {"required":["on"], "properties":{"on":{"type":"array","minItems":1}}},
                {"required":["all"], "properties":{"all":{"const":true}}},
            ])
        );
        for (mut args, valid) in [
            (json!({}), false),
            (json!({"on":null,"all":false}), false),
            (json!({"on":[]}), false),
            (json!({"on":["t-2"],"all":false}), true),
            (json!({"all":true}), true),
            (json!({"on":[],"all":true}), true),
        ] {
            args["op"] = "unblock".into();
            args["task_id"] = "t-1".into();
            assert_eq!(
                resolve(
                    ToolProfile::Compact,
                    &tools,
                    false,
                    "shards_task_dependency",
                    &args
                )
                .is_ok(),
                valid,
                "{args}"
            );
        }
        let args = json!({"op":"block","task_id":"t-1","on":[]});
        assert!(resolve(
            ToolProfile::Compact,
            &tools,
            false,
            "shards_task_dependency",
            &args
        )
        .is_err());
    }
}
