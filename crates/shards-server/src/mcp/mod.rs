//! `/mcp`: the task tools over Streamable HTTP, stateless and answered with JSON. The core
//! decides what a key may see and do; this module carries the call there and back.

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
use shards::mcp::tools::Server;
use shards::mcp::{catalog, errors, surfaces, ToolProfile};
use shards::ShardsError;
use tower_http::compression::CompressionLayer;

use crate::hub::bearer;
use crate::hub::{principal, Grant, Hub, Kind, Slot, Vault, WriteError};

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
                return Ok((Some(result), None, vec![], 0));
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
            let mutation = if direct
                && shards::mcp::schema::find(name)
                    .is_some_and(|tool| tool.ann != shards::mcp::schema::Ann::ReadOnly)
            {
                let mutation = crate::hub::bridge::Mutation::parse(&meta, name, &arguments)?;
                if let Some(result) = mutation.known(vault, &agent)? {
                    return Ok((Some(result), None, vec![], 0));
                }
                Some(mutation)
            } else {
                if meta.get("shards/outcome").is_some() || meta.get("shards/requestId").is_some() {
                    return Err(ShardsError::validation(
                        "outcome metadata is for linked mutations only",
                    )
                    .into());
                }
                None
            };
            let search = name == "shards_search";
            let activity = name == "shards_recent_activity";
            let session = name == "shards_session_start";
            let graph = matches!(name, "shards_build_context" | "shards_graph");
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
                .as_u64()
                .unwrap_or(if activity { 20 } else { 10 }) as usize;
            if direct || ((search || activity || session || graph) && !local.is_empty()) {
                let mut args = arguments.clone();
                if search {
                    args["spaces"] = json!(local);
                    arguments["spaces"] = json!(synced);
                }
                let linked_seed = graph
                    && arguments["seed_id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("n-"));
                if direct || synced.is_empty() || linked_seed {
                    return Ok((
                        None,
                        Some(
                            bridge
                                .bridge
                                .submit(agent, token, &principal, name, &args, mutation),
                        ),
                        if graph || name == "shards_project" {
                            synced
                        } else {
                            vec![]
                        },
                        limit,
                    ));
                }
                if !graph {
                    live = Some(bridge.bridge.enqueue(agent, token, &principal, name, &args));
                }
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
            let principal = principal.hub_only();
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
                None,
            );
            // Asked here: the next call on the vault clears it.
            Ok((
                Some(match written {
                    Ok(outcome) => errors::success(&outcome.value, outcome.list),
                    Err(error) => failure(error, vault.unknown(), max_bytes),
                }),
                live,
                if graph || search || session || activity {
                    local
                } else {
                    vec![]
                },
                limit,
            ))
        });
        let result = match outcome.await? {
            Ok((hub, live, spaces, limit)) => {
                let result = match live {
                    Some(Ok(ticket)) => Some(self.hub.bridge.wait(ticket).await),
                    Some(Err(error)) => Some(error),
                    None => None,
                };
                combine(hub, result, spaces, limit, session_budget)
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
        return incomplete(answer);
    }
    if let (Some(rows), Some(extra)) = (
        answer["structuredContent"]["result"].as_array_mut(),
        other["structuredContent"]["result"].as_array(),
    ) {
        rows.extend(extra.iter().cloned());
        let score = |r: &Value| r["score"].as_f64().unwrap_or_default();
        rows.sort_by(|a, b| {
            score(b)
                .total_cmp(&score(a))
                .then_with(|| b["updated"].as_str().cmp(&a["updated"].as_str()))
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
