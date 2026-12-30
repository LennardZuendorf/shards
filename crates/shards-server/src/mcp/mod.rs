//! `/mcp`: the task tools over Streamable HTTP, stateless and answered with JSON. The core
//! decides what a key may see and do; this module carries the call there and back.

mod graph;
#[path = "surfaces.rs"]
mod hub_surfaces;
mod replacement;
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::{to_bytes, Body};
use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::Router;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, DiscoverResult, Implementation,
    InitializeRequestParams, InitializeResult, ListToolsResult, PaginatedRequestParams,
    ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use shards::ctx::CallCtx;
use shards::mcp::remote::Principal;
use shards::mcp::tools::{GraphQuery, Server};
use shards::mcp::{catalog, errors, surfaces, ToolProfile};
use shards::ShardsError;
use tower_http::compression::CompressionLayer;

use crate::hub::bearer;
use crate::hub::{principal, Grant, Hub, Kind, Record, Slot, Vault, WriteError};

/// How an agent works with tasks, for clients that have the connection but not the plugin.
const WORKFLOW: &str = "Shards is the shared task list for this person and all of their agents. \
Before substantive work, look for an existing task with shards_task_list or shards_search, or \
create one with shards_task_new. Claim it with shards_task_claim; claim_conflict means another \
agent has it, so pick different work. Record progress and decisions with shards_task_append. End \
with shards_task_finish, or shards_task_release if you stop early.";

/// The request's queue place. Every copy of the request's extensions shares this one cell, so
/// emptying it frees the place whoever still holds a copy.
#[derive(Clone)]
struct Place(Arc<Mutex<Option<Slot>>>);

impl Place {
    fn take(&self) -> Option<Slot> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

pub(crate) fn routes(hub: Arc<Hub>) -> Router<Arc<Hub>> {
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        // Agents reach the hub under whatever name its operator gave it; the key is the guard.
        .disable_allowed_hosts();
    let service = StreamableHttpService::new(
        move || Ok(Mcp { hub: hub.clone() }),
        Arc::new(NeverSessionManager::default()),
        config,
    );
    Router::new()
        .route_service("/mcp", service)
        .route_layer(middleware::from_fn(guard))
        .route_layer(CompressionLayer::new())
}

/// What happens to a request before `rmcp` sees it.
async fn guard(mut request: Request, next: Next) -> Response {
    let place = Place(Arc::new(Mutex::new(
        request.extensions_mut().remove::<Slot>(),
    )));
    let (mut parts, body) = request.into_parts();
    // The layer outside has read the body and bounded it.
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    // One batch would carry many calls past the limit for one.
    if parts.method == Method::POST && body.trim_ascii_start().starts_with(b"[") {
        let why = "send one message per request; batches are not accepted";
        return (StatusCode::BAD_REQUEST, axum::Json(json!({"error": why}))).into_response();
    }
    parts.extensions.insert(place.clone());
    let request = Request::from_parts(parts, Body::from(body));
    let response = next.run(request).await;
    // Not every request calls the vault, so some place is still here.
    drop(place.take());
    response
}

struct Mcp {
    hub: Arc<Hub>,
}

enum CallOutcome {
    Standard(
        Option<Value>,
        Option<Result<crate::hub::bridge::Ticket, Value>>,
        Vec<&'static str>,
        usize,
    ),
    Graph(Box<graph::Pending>),
}

impl Mcp {
    /// Run `work` on the vault for the key that sent this request.
    async fn run<T: Send + 'static>(
        &self,
        context: &RequestContext<RoleServer>,
        work: impl FnOnce(&mut Vault, Principal, ToolProfile) -> Result<T, WriteError> + Send + 'static,
    ) -> Result<Result<T, WriteError>, McpError> {
        let parts = context.extensions.get::<axum::http::request::Parts>();
        let extensions = parts.map(|parts| &parts.extensions);
        let grant = extensions.and_then(|e| e.get::<Grant>()).cloned();
        let token = parts
            .and_then(|parts| bearer(&parts.headers))
            .map(str::to_owned);
        let slot = extensions
            .and_then(|e| e.get::<Place>())
            .and_then(Place::take);
        let (Some(grant), Some(token), Some(slot)) = (grant, token, slot) else {
            return Err(internal("this request carries no key"));
        };
        let hub = self.hub.clone();
        let call = self.hub.call(slot, move |vault| {
            if !hub.confirms(vault, Kind::Agent, &token, &grant)? {
                return Err(ShardsError::kinded(
                    "grant_changed",
                    "the key changed while this call was queued",
                )
                .into());
            }
            let mut scopes = grant.scopes;
            match grant.profile {
                ToolProfile::Tasks => {
                    scopes.retain(|scope| scope.starts_with("tasks:") || scope == "guide:read")
                }
                ToolProfile::Memory | ToolProfile::MemoryCompact => {
                    scopes.retain(|scope| scope.starts_with("memories:"))
                }
                ToolProfile::Knowledge => {
                    scopes.retain(|scope| {
                        scope.starts_with("notes:")
                            || scope.starts_with("assets:")
                            || scope == "guide:read"
                    });
                }
                _ => {}
            }
            let principal = principal(vault.conn()?, &grant.name, &scopes)?;
            work(vault, principal, grant.profile)
        });
        call.await.map_err(|_| internal("the call failed"))
    }

    async fn instructions(
        &self,
        context: &RequestContext<RoleServer>,
    ) -> Result<(String, ServerCapabilities), McpError> {
        let instructions = self.run(context, |_, principal, profile| {
            use shards::spaces::Space;
            let mut lines = vec![principal.instructions()];
            if profile.compact() {
                let tools = catalog::project(profile, &hub_surfaces::tools(&principal), true);
                lines.insert(0,surfaces::instructions(&tools));
                return Ok((lines.join("\n\n"),hub_surfaces::capabilities(&tools)));
            }
            if profile != ToolProfile::Memory && principal.allows(Space::Tasks, true) {
                lines.insert(0, WORKFLOW.to_owned());
            }
            if principal.allows(Space::Memories, false) {
                lines.push("Use shards_memory_recall for past decisions and shards_memory_get for a complete memory. Private records belong to the authenticated actor.".into());
                if principal.allows(Space::Memories, true) {
                    lines.push("Append to an existing match with shards_memory_append or save a new lesson with shards_memory_new.".into());
                }
            }
            Ok((lines.join("\n\n"),ServerCapabilities::builder().enable_tools().build()))
        });
        instructions.await?.map_err(unreadable)
    }
}

fn internal(why: &'static str) -> McpError {
    McpError::internal_error(why, None)
}

/// The kind alone goes to the log: an error's text can quote a task or a path.
fn unreadable(error: WriteError) -> McpError {
    eprintln!(
        "shards-server: cannot answer an agent's client: {}",
        error.kind()
    );
    internal("the hub cannot read its database")
}

/// The core renders tools and results as JSON; this is that JSON as `rmcp`'s type.
fn typed<T: DeserializeOwned>(value: Value) -> Result<T, McpError> {
    serde_json::from_value(value).map_err(|_| internal("the hub cannot render its answer"))
}

/// A write the hub could not make, as the tool result the agent reads. `unknown` says that its
/// commit cannot be read back.
fn failure(error: WriteError, unknown: bool, max_bytes: u64) -> Value {
    if let WriteError::Core(error) = &error {
        return errors::failure(error);
    }
    eprintln!("shards-server: an agent's call failed: {}", error.kind());
    let message = if unknown {
        "The outcome is unknown; read the task before you try again.".to_string()
    } else {
        error.stored_nothing(max_bytes)
    };
    errors::failure_envelope(&json!({"kind": "hub_error", "message": message}))
}

impl ServerHandler for Mcp {
    hub_surfaces::methods!();
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("shards", env!("CARGO_PKG_VERSION")))
    }

    async fn initialize(
        &self,
        request: InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<InitializeResult, McpError> {
        context.peer.set_peer_info(request.clone());
        let result = self.negotiate_initialize(&request)?;
        let (instructions, caps) = self.instructions(&context).await?;
        let mut result = result.with_instructions(instructions);
        result.capabilities = caps;
        Ok(result)
    }

    async fn discover(
        &self,
        context: RequestContext<RoleServer>,
    ) -> Result<DiscoverResult, McpError> {
        let (instructions, caps) = self.instructions(&context).await?;
        let mut info = self.get_info().with_instructions(instructions);
        info.capabilities = caps;
        let versions = self.supported_protocol_versions().into_owned();
        Ok(DiscoverResult::from_server_info(versions, info))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let tools = self.run(&context, |_, principal, profile| {
            Ok(catalog::project(
                profile,
                &hub_surfaces::tools(&principal),
                true,
            ))
        });
        let tools = tools.await?.map_err(unreadable)?;
        typed(json!({"tools": tools}))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        // rmcp moves request metadata into the context before dispatch.
        let meta = json!(context.meta);
        let name = request.name.into_owned();
        let arguments = Value::Object(request.arguments.unwrap_or_default());

        let max_bytes = self.hub.env().max_vault_bytes;
        let parts = context
            .extensions
            .get::<axum::http::request::Parts>()
            .ok_or_else(|| internal("missing request"))?;
        let agent = parts
            .extensions
            .get::<Grant>()
            .cloned()
            .ok_or_else(|| internal("missing grant"))?;
        let token = bearer(&parts.headers)
            .ok_or_else(|| internal("missing key"))?
            .to_owned();
        let session_budget = (name == "shards_session_start").then(|| {
            arguments["budget"]
                .as_u64()
                .unwrap_or(if agent.profile.compact() { 6000 } else { 0 }) as usize
        });
        let bridge = self.hub.clone();
        // Resolve a project against the authority that can see the note. Never trust a
        // caller-supplied "resolved" id or hold the vault lock across a device wait.
        let seed = match name.as_str() {
            "shards_project" => arguments["project_id"].as_str(),
            "shards_search" | "shards_memory_recall" => arguments["project"].as_str(),
            _ => None,
        };
        let project = if let Some(seed) = seed {
            let raw = seed.to_owned();
            let auth = (agent.clone(), token.clone());
            let hub = self.hub.clone();
            let tool = name.clone();
            let args = arguments.clone();
            let admitted = self
                .run(&context, move |_, principal, profile| {
                    if !principal.permitted(&tool) || !principal.permitted("shards_project") {
                        return Err(ShardsError::validation("remote access denied").into());
                    }
                    if profile != ToolProfile::All {
                        catalog::resolve(
                            profile,
                            &hub_surfaces::tools(&principal),
                            true,
                            &tool,
                            &args,
                        )?;
                    }
                    Ok(hub.bridge.enqueue(
                        auth.0,
                        auth.1,
                        &principal,
                        "shards_project",
                        &json!({"project_id":raw}),
                    ))
                })
                .await?;
            let reply = match admitted {
                Ok(Ok(ticket)) => self.hub.bridge.wait(ticket).await,
                Ok(Err(error)) => error,
                Err(error) => failure(error, false, max_bytes),
            };
            if reply["isError"] == true {
                return Ok(typed::<CallToolResult>(reply)?.into());
            }
            // Re-enter the normal admission path for the hub sections with a fresh grant check.
            let place = parts
                .extensions
                .get::<Place>()
                .ok_or_else(|| internal("missing queue"))?;
            let slot = self.hub.reserve().map_err(|_| internal("hub busy"))?;
            *place.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(slot);
            Some((seed.to_owned(), reply["structuredContent"].clone()))
        } else {
            None
        };
        let response_auth = (agent.clone(), token.clone());
        let outcome = self.run(&context, move |vault, principal, profile| {
            let (name, arguments) = if profile == ToolProfile::All {
                (name.as_str(), arguments)
            } else {
                catalog::resolve(
                    profile,
                    &hub_surfaces::tools(&principal),
                    true,
                    &name,
                    &arguments,
                )?
            };
            use shards::spaces::Space;
            if !principal.permitted(name) {
                return Err(ShardsError::validation("remote access denied").into());
            }
            if name == "shards_memory_new"
                && arguments.get("supersedes").is_some_and(|s| !s.is_null())
            {
                let result = replacement::replace(
                    vault,
                    &bridge,
                    (&agent, &token),
                    principal.hub_only(),
                    arguments,
                    &meta,
                )?;
                return Ok(CallOutcome::Standard(Some(result), None, vec![], 0));
            }
            let mut arguments = arguments;
            let direct = name.starts_with("shards_note_")
                || name.starts_with("shards_scratch_")
                || name.starts_with("shards_asset_")
                || name == "shards_project";
            if name == "shards_asset_attach"
                && !arguments["target"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("n-"))
            {
                let space = match arguments["target"]
                    .as_str()
                    .and_then(|id| id.split_once('-'))
                {
                    Some(("t", _)) => Space::Tasks,
                    Some(("m", _)) => Space::Memories,
                    _ => return Err(ShardsError::validation("invalid attachment target").into()),
                };
                if !principal.allows(space, true) || !principal.allows(Space::Assets, true) {
                    return Err(ShardsError::validation("remote access denied").into());
                }
            }
            let mutation = if shards::mcp::schema::find(name)
                .is_some_and(|tool| tool.ann != shards::mcp::schema::Ann::ReadOnly)
                && (name != "shards_task_next" || arguments["claim"] == true)
            {
                let mutation = crate::hub::bridge::Mutation::parse(&meta, name, &arguments)?;
                if let Some(result) = mutation.known(vault, &agent)? {
                    return Ok(CallOutcome::Standard(Some(result), None, vec![], 0));
                }
                Some(mutation)
            } else {
                if meta.get("shards/outcome").is_some() || meta.get("shards/requestId").is_some() {
                    return Err(ShardsError::validation(
                        "this operation does not accept outcome metadata",
                    )
                    .into());
                }
                None
            };
            let hub_principal = if let Some((raw, mut view)) = project {
                let id = view["project"]["id"].as_str().ok_or_else(graph::refused)?;
                let scoped = principal.for_linked_project(&raw, id)?;
                if name == "shards_project" {
                    let sections = vault.write(|cfg| scoped.project_sections(cfg, &raw), None)?;
                    for key in ["tasks", "memories"] {
                        if let Some(map) = view.as_object_mut() {
                            map.remove(key);
                            if let Some(rows) = sections.get(key) {
                                map.insert(key.into(), rows.clone());
                            }
                        }
                    }
                    return Ok(CallOutcome::Standard(
                        Some(errors::success(&view, false)),
                        None,
                        vec![],
                        0,
                    ));
                }
                scoped
            } else {
                principal.hub_only()
            };
            let search = name == "shards_search";
            let activity = name == "shards_recent_activity";
            let session = name == "shards_session_start";
            if matches!(name, "shards_build_context" | "shards_graph") {
                let query = GraphQuery::parse(&arguments, name == "shards_graph")?;
                let seed_space = graph::seed_space(&query.seed_id);
                if seed_space == Space::Assets || !principal.allows(seed_space, false) {
                    return Err(graph::refused().into());
                }
                let synced: Vec<_> = [Space::Tasks, Space::Memories]
                    .into_iter()
                    .filter(|space| principal.allows(*space, false))
                    .collect();
                if query.depth > 0 && principal.allows(Space::Notes, false) && !synced.is_empty() {
                    return Ok(CallOutcome::Graph(Box::new(graph::Pending::start(
                        vault,
                        &bridge,
                        (agent, token),
                        &principal,
                        query,
                        name == "shards_build_context",
                        synced,
                    ))));
                }
                if seed_space == Space::Notes {
                    let ticket = bridge
                        .bridge
                        .enqueue(agent, token, &principal, name, &arguments);
                    return Ok(CallOutcome::Standard(None, Some(ticket), vec![], 0));
                }
            }
            let requested = arguments["spaces"].as_array();
            let eligible = |space: Space| {
                principal.allows(space, false)
                    && (!search || requested.is_none_or(|a| a.iter().any(|v| v == space.name())))
            };
            let local: Vec<_> = [Space::Notes, Space::Scratch, Space::Assets]
                .into_iter()
                .filter(|s| eligible(*s) && (search || *s == Space::Notes))
                .map(Space::name)
                .collect();
            let synced: Vec<_> = [Space::Tasks, Space::Memories]
                .into_iter()
                .filter(|s| eligible(*s) && (!activity || *s == Space::Tasks))
                .map(Space::name)
                .collect();
            if search
                && requested.is_some_and(|a| {
                    a.iter().any(|s| {
                        s.as_str()
                            .and_then(Space::from_name)
                            .is_none_or(|s| !principal.allows(s, false))
                    })
                })
            {
                return Err(ShardsError::validation("remote access denied").into());
            }
            let mut live = None;
            let limit = arguments["limit"]
                .as_i64()
                .unwrap_or(if activity { 20 } else { 10 })
                .max(0) as usize;
            if direct || ((search || activity || session) && !local.is_empty()) {
                let mut args = arguments.clone();
                if search {
                    args["spaces"] = json!(local);
                    arguments["spaces"] = json!(synced);
                }
                if direct || synced.is_empty() {
                    return Ok(CallOutcome::Standard(
                        None,
                        Some(
                            bridge
                                .bridge
                                .submit(agent, token, &principal, name, &args, mutation),
                        ),
                        if name == "shards_project" {
                            synced
                        } else {
                            vec![]
                        },
                        limit,
                    ));
                }
                // Only budget a merged warm start, after establishing section order.
                if session {
                    args["budget"] = 0.into();
                    arguments["budget"] = 0.into();
                }
                live = Some(
                    bridge
                        .bridge
                        .enqueue(agent.clone(), token, &principal, name, &args),
                );
            }
            let guide_tools = if name == "shards_guide" {
                Some(catalog::project(
                    profile,
                    &hub_surfaces::tools(&principal),
                    true,
                ))
            } else {
                None
            };
            let principal = hub_principal;
            let record = mutation.as_ref().map(|mutation| -> Record<'_, _> {
                let agent = &agent;
                Box::new(move |records, _| records.record_mcp_write(agent, mutation))
            });
            // A read goes the same way as a write: it changes no file, so nothing commits.
            let written = vault.write(
                |config| {
                    principal.validate_config(config)?;
                    if let Some(tools) = guide_tools {
                        return hub_surfaces::guide(profile, &tools, &arguments);
                    }
                    let ctx = CallCtx {
                        cfg: Arc::new(config.clone()),
                        principal: Some(principal),
                    };
                    let server = Server::for_daemon_request(config.clone(), ToolProfile::All, None);
                    server.call_in(&ctx, name, &arguments)
                },
                record,
            );
            // Asked here: the next call on the vault clears it.
            let mut answer = match written {
                Ok(outcome) => errors::success(&outcome.value, outcome.list),
                Err(error) => failure(error, vault.unknown(), max_bytes),
            };
            if let Some(mutation) = mutation {
                answer["_meta"] = json!({"shards/requestId":mutation.reference});
            }
            Ok(CallOutcome::Standard(
                Some(answer),
                live,
                if search || session || activity {
                    local
                } else {
                    vec![]
                },
                limit,
            ))
        });
        let result = match outcome.await? {
            Ok(CallOutcome::Graph(pending)) => pending.answer(&self.hub).await,
            Ok(CallOutcome::Standard(hub, live, spaces, limit)) => {
                let result = match live {
                    Some(Ok(ticket)) => Some(self.hub.bridge.wait(ticket).await),
                    Some(Err(error)) => Some(error),
                    None => None,
                };
                // A failed device call can still leave a successful hub snapshot. Never
                // return that snapshot under a grant revoked during the device wait.
                if hub.is_some()
                    && result.is_some()
                    && !self
                        .hub
                        .lookup(Kind::Agent, &response_auth.1)
                        .await
                        .is_ok_and(|grant| grant.as_ref() == Some(&response_auth.0))
                {
                    errors::failure(&ShardsError::kinded(
                        "grant_changed",
                        "the key changed while this call was running",
                    ))
                } else {
                    combine(hub, result, spaces, limit, session_budget)
                }
            }
            Err(error) => failure(error, false, max_bytes),
        };
        Ok(typed::<CallToolResult>(result)?.into())
    }
}

fn combine(
    hub: Option<Value>,
    live: Option<Value>,
    spaces: Vec<&str>,
    limit: usize,
    session_budget: Option<usize>,
) -> Value {
    let incomplete = |mut answer: Value| {
        if spaces.is_empty() || answer["isError"] == true {
            return answer;
        }
        let data = &mut answer["structuredContent"];
        data["partial"] = true.into();
        data["missing_spaces"] = json!(spaces);
        errors::success(data, false)
    };
    let Some(mut answer) = hub else {
        return incomplete(live.unwrap_or_default());
    };
    let Some(other) = live else {
        return incomplete(answer);
    };
    if answer["isError"] == true {
        return answer;
    }
    if other["isError"] == true {
        if let (Some(budget), Some(rows)) = (
            session_budget,
            answer["structuredContent"]["result"].as_array_mut(),
        ) {
            shards::domain::lenses::bound_session(rows, budget);
        }
        return incomplete(answer);
    }
    if let (Some(rows), Some(extra)) = (
        answer["structuredContent"]["result"].as_array_mut(),
        other["structuredContent"]["result"].as_array(),
    ) {
        rows.extend(extra.iter().cloned());
        let score = |r: &Value| r["score"].as_f64().unwrap_or_default();
        let mtime = |r: &Value| r["mtime"].as_f64().unwrap_or_default();
        let section = |r: &Value| match r["reason"].as_str() {
            Some("task") => 0,
            Some("mention") => 1,
            Some("memory") => 2,
            _ => 3,
        };
        rows.sort_by(|a, b| {
            let updated = || b["updated"].as_str().cmp(&a["updated"].as_str());
            if session_budget.is_some() {
                // Keep the task queue and ranked memories in their source order.
                return section(a).cmp(&section(b)).then_with(|| match section(a) {
                    1 | 3 => updated().then_with(|| mtime(b).total_cmp(&mtime(a))),
                    _ => std::cmp::Ordering::Equal,
                });
            }
            score(b)
                .total_cmp(&score(a))
                .then_with(|| mtime(b).total_cmp(&mtime(a)))
                .then_with(updated)
                .then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
        });
        let mut seen = std::collections::HashSet::new();
        rows.retain(|row| {
            row["id"].is_null() || seen.insert((row["space"].clone(), row["id"].clone()))
        });
        if let Some(budget) = session_budget {
            shards::domain::lenses::bound_session(rows, budget)
        } else if limit != 0 {
            rows.truncate(limit);
        }
        return errors::success(&json!(rows), true);
    }
    answer
}

#[cfg(test)]
mod merge_tests {
    use super::*;

    #[test]
    fn activity_uses_mtime_before_the_global_limit() {
        let hub = errors::success(&json!([{"id":"t-A","mtime":1}]), true);
        let live = errors::success(&json!([{"id":"n-Z","mtime":9}]), true);
        let result = combine(Some(hub), Some(live), vec![], 1, None);
        assert_eq!(
            result["structuredContent"]["result"],
            json!([{"id":"n-Z","mtime":9}])
        );
    }

    #[test]
    fn warm_start_keeps_work_before_more_recent_activity() {
        let hub = errors::success(
            &json!([{"id":"t-Z","reason":"task"},{"id":"m-A","reason":"memory"}]),
            true,
        );
        let live = errors::success(
            &json!([{"id":"n-A","reason":"activity","mtime":50},{"id":"n-B","reason":"mention"}]),
            true,
        );
        let result = combine(Some(hub), Some(live), vec![], 0, Some(6000));
        let rows = &result["structuredContent"]["result"];
        assert_eq!(rows[0]["reason"], "task");
        assert_eq!(rows[1]["reason"], "mention");
        assert_eq!(rows[2]["reason"], "memory");
        assert_eq!(rows[3]["reason"], "activity");
    }
}
