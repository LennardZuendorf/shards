//! The stdio transport: one JSON-RPC frame per line, for a local client.

use std::io::{BufRead, Write};
use std::path::PathBuf;

use super::*;

/// Serve the stdio MCP loop and report the process exit status.
pub fn serve_stdio() -> std::process::ExitCode {
    std::process::ExitCode::from(u8::try_from(serve_stdio_code()).unwrap_or(1))
}

/// The same loop, as an `i32`, for the `shards-mcp` shim, which takes no flags: it resolves its
/// config through `$SHARDS_CONFIG_PATH` and its tool profile through `$SHARDS_MCP_TOOLS`.
/// `shards mcp` passes the parsed globals and `--tools` instead.
pub fn serve_stdio_code() -> i32 {
    serve_with_config(None)
}

/// An enrolled harness binds stdio to the same validated config path as its hook reader.
pub fn serve_with_config(config: Option<PathBuf>) -> i32 {
    let profile = match std::env::var(ENV_TOOLS) {
        Err(_) => ToolProfile::All,
        Ok(raw) => match ToolProfile::parse(&raw) {
            Some(profile) => profile,
            None => {
                eprintln!(
                    "shards-mcp: unknown tool profile `{raw}` (expected one of: {})",
                    ToolProfile::NAMES.join(", ")
                );
                return 2;
            }
        },
    };
    serve(
        &mut std::io::stdin().lock(),
        &mut std::io::stdout(),
        config,
        None,
        profile,
    )
}

/// The loop itself: one request line in, at most one response line out.
///
/// Nothing here can fail the process. A malformed line is a JSON-RPC error frame, an unknown
/// method is `-32601`, and a domain failure is a successful call carrying `isError`.
pub fn serve(
    input: &mut impl BufRead,
    output: &mut impl Write,
    config: Option<PathBuf>,
    vault: Option<PathBuf>,
    profile: ToolProfile,
) -> i32 {
    serve_as(input, output, config, vault, None, profile)
}

/// The CLI may select an actor independently of the daemon launch environment.
pub fn serve_as(
    input: &mut impl BufRead,
    output: &mut impl Write,
    config: Option<PathBuf>,
    vault: Option<PathBuf>,
    owner: Option<String>,
    profile: ToolProfile,
) -> i32 {
    let mut server = session::Session::new(config, vault, owner, profile);
    let mut line = String::new();
    loop {
        line.clear();
        match input.read_line(&mut line) {
            Ok(0) | Err(_) => return 0,
            Ok(_) => {}
        }
        let Some(parsed) = proto::parse(&line) else {
            continue;
        };
        let response = match parsed {
            proto::Parsed::Error(frame) => Some(frame),
            proto::Parsed::Request(request) => handle(&mut server, &request),
        };
        if let Some(frame) = response {
            if output.write_all(proto::frame(&frame).as_bytes()).is_err() {
                return 0;
            }
            let _ = output.flush();
        }
    }
}

/// Answer one request, or `None` when the frame is a notification.
fn handle(server: &mut session::Session, request: &proto::Request) -> Option<serde_json::Value> {
    let id = request.reply_id();
    let result = match request.method.as_str() {
        "initialize" => {
            let name = request
                .params
                .pointer("/clientInfo/name")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
            server
                .initialize(name)
                .map(initialize_result)
                .map_err(|error| proto::failure(&id, -32603, &errors::envelope_text(&error)))
        }
        "notifications/initialized" => return None,
        "ping" => Ok(serde_json::json!({})),
        "tools/list" => server
            .tools()
            .map(|tools| serde_json::json!({"tools": tools}))
            .map_err(|error| proto::failure(&id, -32603, &errors::envelope_text(&error))),
        "tools/call" => call_result(server, &request.params),
        _ if request.method.starts_with("notifications/") => return None,
        other => Err(proto::failure(
            &id,
            proto::METHOD_NOT_FOUND,
            &format!("method not found: {other}"),
        )),
    };
    if request.is_notification() {
        return None;
    }
    Some(match result {
        Ok(value) => proto::success(&id, value),
        Err(frame) => reframe(frame, &id),
    })
}

/// A protocol-level failure built against a placeholder id, re-stamped with the real one.
fn reframe(mut frame: serde_json::Value, id: &serde_json::Value) -> serde_json::Value {
    if let Some(map) = frame.as_object_mut() {
        map.insert("id".to_string(), id.clone());
    }
    frame
}

/// The `initialize` result: protocol version, capabilities, identity, instructions.
fn initialize_result(instructions: String) -> serde_json::Value {
    serde_json::json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": {"tools": {"listChanged": false}},
        "serverInfo": {"name": SERVER_NAME, "version": crate::VERSION},
        "instructions": instructions,
    })
}

/// `tools/call`: dispatch by name, then render success or the error envelope.
fn call_result(
    server: &mut session::Session,
    params: &serde_json::Value,
) -> std::result::Result<serde_json::Value, serde_json::Value> {
    let Some(name) = params.get("name").and_then(|v| v.as_str()) else {
        return Err(proto::failure(
            &serde_json::Value::Null,
            proto::INVALID_PARAMS,
            "invalid params: tools/call needs a tool name",
        ));
    };
    let empty = serde_json::json!({});
    let arguments = match params.get("arguments") {
        None | Some(serde_json::Value::Null) => empty,
        Some(value @ serde_json::Value::Object(_)) => value.clone(),
        Some(_) => {
            return Err(proto::failure(
                &serde_json::Value::Null,
                proto::INVALID_PARAMS,
                "invalid params: arguments must be an object",
            ))
        }
    };
    Ok(match server.call(name, &arguments) {
        Ok(outcome) => errors::success(&outcome.value, outcome.list),
        Err(e) => errors::failure(&e),
    })
}
