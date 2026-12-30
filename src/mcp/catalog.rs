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
        description: "Find matching records across permitted spaces. Returns ranked hits and search mode. Use memory_recall for past decisions and preferences.",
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
fn branch(profile: ToolProfile, remote: bool, tool: &Value, op: &str) -> Value {
    let mut input = tool["inputSchema"].clone();
    let name = tool["name"].as_str().unwrap_or_default();
    input["additionalProperties"] = false.into();
    if let Some(props) = input["properties"].as_object_mut() {
        props.retain(|key, _| fields(profile, remote, name, op, key));
        for (key, v) in props.iter_mut() {
            if let Some(map) = v.as_object_mut() {
                if matches!(
                    key.as_str(),
                    "title"
                        | "body"
                        | "owner"
                        | "id"
                        | "task_id"
                        | "note_id"
                        | "memory_id"
                        | "project_id"
                        | "asset_id"
                        | "priority"
                        | "limit"
                        | "query"
                        | "depth"
                        | "direction"
                        | "kind"
                        | "section"
                        | "since"
                        | "type_filter"
                        | "agent"
                        | "seed_id"
                        | "project"
                        | "engine"
                        | "spaces"
                        | "new_title"
                        | "new_type"
                        | "note_type"
                        | "status"
                        | "full"
                        | "meta_only"
                        | "mine"
                        | "scope"
                        | "harness"
                        | "label"
                        | "session"
                ) {
                    map.remove("description");
                }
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
    GROUPS.iter().filter_map(|g|{
 let mut schemas=Vec::new();
 let mut ops=Vec::new();
 let mut read=true;
 let mut repeat=true;
 let mut destructive=false;

 for &(op,n) in g.branches{
 if !allowed(profile,g,op,n){continue}
 let Some(t)=tools.iter().find(|t|t["name"]==n) else{continue};
 if op=="claim_next" && t["inputSchema"]["properties"].get("claim").is_none(){continue}
 read &= op=="next"||t["annotations"]["readOnlyHint"]==true;
 repeat &= t["annotations"]["idempotentHint"]==true;
 destructive |= t["annotations"]["destructiveHint"]==true;

 if !op.is_empty(){ops.push(op)}
 schemas.push(branch(profile,remote,t,op));
 }
 if schemas.is_empty(){return None}
 let input=if ops.is_empty(){schemas.pop()?}else{
 json!({"type":"object","properties":{"op":{"type":"string","enum":ops,"description":"Operation to perform."}},"required":["op"],"oneOf":schemas})
 };
 let description=match g.name{
 "shards_task_query" if !ops.contains(&"next")=>"Get one task by ID or list matching tasks.",
 "shards_task_query" if profile==ToolProfile::Readonly=>"Get, list or preview ready tasks without claiming.",
 "shards_memory_write" if profile==ToolProfile::Agent=>"Save a new memory or append to an existing one. Returns the saved memory.",
 "shards_context" if !ops.contains(&"guide")=>"Read available activity, graph or related records. Choose an advertised op.",
 _=>g.description,
 };
 Some(json!({"name":g.name,"description":description,"inputSchema":input,"annotations":{"readOnlyHint":read,"idempotentHint":repeat,"destructiveHint":destructive}}))
 }).collect()
}
/// Resolve one canonical operation before any write.
pub fn resolve(
    profile: ToolProfile,
    tools: &[Value],
    remote: bool,
    name: &str,
    args: &Value,
) -> Result<(&'static str, Value)> {
    let obj = args
        .as_object()
        .ok_or_else(|| errors::wrong_type("arguments", "object"))?;
    let (op, canonical) = if profile.compact() {
        let g = GROUPS
            .iter()
            .find(|g| g.name == name)
            .ok_or_else(|| errors::unknown_tool(name))?;
        let op = match obj.get("op") {
            None => "",
            Some(v) => v
                .as_str()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| errors::wrong_type("op", "operation name"))?,
        };
        *g.branches
            .iter()
            .find(|&&(k, n)| k == op && allowed(profile, g, k, n))
            .ok_or_else(|| ShardsError::validation("choose an available op from tools/list"))?
    } else {
        (
            "",
            schema::find(name)
                .filter(|_| profile.mounts(name))
                .ok_or_else(|| errors::unknown_tool(name))?
                .name,
        )
    };
    let tool = tools
        .iter()
        .find(|t| t["name"] == canonical)
        .ok_or_else(|| errors::unknown_tool(name))?;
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
        if props.get("claim").is_none() {
            return Err(errors::unknown_tool(name));
        }
        input.insert("claim".into(), true.into());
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
