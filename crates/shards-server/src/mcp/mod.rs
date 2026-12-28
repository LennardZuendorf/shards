//! `/mcp`: the task tools over Streamable HTTP, stateless and answered with JSON. The core
//! decides what a key may see and do; this module carries the call there and back.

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
use shards::mcp::{errors, ToolProfile};
use tower_http::compression::CompressionLayer;

use crate::hub::{principal, Grant, Hub, Slot, Vault, WriteError};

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
        work: impl FnOnce(&mut Vault, Principal) -> Result<T, WriteError> + Send + 'static,
    ) -> Result<Result<T, WriteError>, McpError> {
        let parts = context.extensions.get::<axum::http::request::Parts>();
        let extensions = parts.map(|parts| &parts.extensions);
        let grant = extensions.and_then(|e| e.get::<Grant>()).cloned();
        let slot = extensions
            .and_then(|e| e.get::<Place>())
            .and_then(Place::take);
        let (Some(grant), Some(slot)) = (grant, slot) else {
            return Err(internal("this request carries no key"));
        };
        let call = self.hub.call(slot, move |vault| {
            let principal = principal(vault.conn()?, &grant.name, &grant.scopes)?;
            work(vault, principal)
        });
        call.await.map_err(|_| internal("the call failed"))
    }

    async fn instructions(&self, context: &RequestContext<RoleServer>) -> Result<String, McpError> {
        let instructions = self.run(context, |_, principal| {
            Ok(format!("{WORKFLOW}\n\n{}", principal.instructions()))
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
        Ok(result.with_instructions(self.instructions(&context).await?))
    }

    async fn discover(
        &self,
        context: RequestContext<RoleServer>,
    ) -> Result<DiscoverResult, McpError> {
        let info = self
            .get_info()
            .with_instructions(self.instructions(&context).await?);
        let versions = self.supported_protocol_versions().into_owned();
        Ok(DiscoverResult::from_server_info(versions, info))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let tools = self.run(&context, |_, principal| Ok(principal.tools()));
        let tools = tools.await?.map_err(unreadable)?;
        typed(json!({"tools": tools}))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let name = request.name.into_owned();
        let arguments = Value::Object(request.arguments.unwrap_or_default());
        let max_bytes = self.hub.env().max_vault_bytes;
        let outcome = self.run(&context, move |vault, principal| {
            // A read goes the same way as a write: it changes no file, so nothing commits.
            let written = vault.write(
                |config| {
                    principal.validate_config(config)?;
                    let ctx = CallCtx {
                        cfg: Arc::new(config.clone()),
                        principal: Some(principal),
                    };
                    let server = Server::for_daemon_request(config.clone(), ToolProfile::All, None);
                    server.call_in(&ctx, &name, &arguments)
                },
                None,
            );
            // Asked here: the next call on the vault clears it.
            Ok(match written {
                Ok(outcome) => errors::success(&outcome.value, outcome.list),
                Err(error) => failure(error, vault.unknown(), max_bytes),
            })
        });
        let result = match outcome.await? {
            Ok(result) => result,
            Err(error) => failure(error, false, max_bytes),
        };
        Ok(typed::<CallToolResult>(result)?.into())
    }
}
