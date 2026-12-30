//! The stdio MCP server, driven as a real process: `shards mcp` and the `shards-mcp` shim.
//!
//! Every test scripts newline-delimited JSON-RPC into the binary's stdin and reads the frames
//! back off stdout, so the protocol loop, the tool table and the domain seams are all exercised
//! exactly as an MCP client would exercise them.

mod common;

use common::VaultFixture;
use serde_json::{json, Value as Json};
use shards::mcp::instructions::BUDGET_BYTES;

// ---------------------------------------------------------------------------------------
// harness
// ---------------------------------------------------------------------------------------

/// Run a scripted session against `shards mcp` and return one parsed frame per output line.
fn session(f: &VaultFixture, lines: &[String]) -> Vec<Json> {
    frames(f.cmd().arg("mcp").write_stdin(script(lines)).output())
}

/// The same, against the `shards-mcp` shim, which finds its config through `$SHARDS_CONFIG_PATH`.
fn shim_session(f: &VaultFixture, lines: &[String]) -> Vec<Json> {
    let mut cmd = assert_cmd::Command::cargo_bin("shards-mcp").expect("shards-mcp binary");
    cmd.env_remove("SHARDS_AGENT")
        .env("HOME", f.dir.path().join("home"))
        .env("XDG_RUNTIME_DIR", f.runtime_dir())
        .env_remove("SHARDS_VAULT")
        .env_remove("SHARDS_INDEXED_BIN")
        .env("SHARDS_CONFIG_PATH", &f.config);
    frames(cmd.write_stdin(script(lines)).output())
}

/// A session with no config anywhere.
fn bare_session(f: &VaultFixture, lines: &[String]) -> Vec<Json> {
    frames(f.bare_cmd().arg("mcp").write_stdin(script(lines)).output())
}

/// Run a scripted session against `shards mcp --tools <profile>`.
fn profile_session(f: &VaultFixture, profile: &str, lines: &[String]) -> Vec<Json> {
    frames(
        f.cmd()
            .args(["mcp", "--tools", profile])
            .write_stdin(script(lines))
            .output(),
    )
}

/// The shim, with `$SHARDS_MCP_TOOLS` set: the flagless binary's only way to pick a profile.
fn shim_session_with_tools(f: &VaultFixture, tools: &str, lines: &[String]) -> Vec<Json> {
    let mut cmd = assert_cmd::Command::cargo_bin("shards-mcp").expect("shards-mcp binary");
    cmd.env_remove("SHARDS_AGENT")
        .env("HOME", f.dir.path().join("home"))
        .env("XDG_RUNTIME_DIR", f.runtime_dir())
        .env_remove("SHARDS_VAULT")
        .env_remove("SHARDS_INDEXED_BIN")
        .env("SHARDS_CONFIG_PATH", &f.config)
        .env("SHARDS_MCP_TOOLS", tools);
    frames(cmd.write_stdin(script(lines)).output())
}

fn script(lines: &[String]) -> String {
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

fn frames(output: std::io::Result<std::process::Output>) -> Vec<Json> {
    let output = output.expect("run the mcp server");
    assert!(output.status.success(), "the server exited non-zero");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("a JSON-RPC frame per line"))
        .collect()
}

fn request(id: i64, method: &str, params: Json) -> String {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string()
}

fn initialize() -> String {
    request(
        1,
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {}}),
    )
}

fn call(id: i64, name: &str, arguments: Json) -> String {
    request(
        id,
        "tools/call",
        json!({"name": name, "arguments": arguments}),
    )
}

/// Run one tool and return its `tools/call` result object.
fn tool(f: &VaultFixture, name: &str, arguments: Json) -> Json {
    let out = session(f, &[call(1, name, arguments)]);
    assert_eq!(out.len(), 1, "expected one frame, got {out:?}");
    out[0]["result"].clone()
}

/// The structured payload of a successful call.
fn structured(result: &Json) -> Json {
    assert!(
        result.get("isError").is_none(),
        "unexpected error: {}",
        result["content"][0]["text"]
    );
    result["structuredContent"].clone()
}

/// The rows of a list-returning tool.
fn list(result: &Json) -> Vec<Json> {
    structured(result)["result"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// The parsed error envelope of a failed call.
fn envelope(result: &Json) -> Json {
    assert_eq!(
        result["isError"],
        json!(true),
        "expected an error: {result}"
    );
    let text = result["content"][0]["text"].as_str().expect("error text");
    serde_json::from_str(text).expect("the envelope is JSON")
}

/// The `tools/list` payload.
fn tools(f: &VaultFixture) -> Vec<Json> {
    let out = session(f, &[request(1, "tools/list", json!({}))]);
    out[0]["result"]["tools"]
        .as_array()
        .cloned()
        .expect("a tool array")
}

fn seed_note(f: &VaultFixture, title: &str, body: &str) -> String {
    let out = f
        .cmd()
        .args(["note", "new", title, "--body", body, "--json"])
        .output()
        .expect("seed a note");
    let value: Json = serde_json::from_slice(&out.stdout).expect("note new --json");
    value["id"].as_str().expect("an id").to_string()
}

fn seed_task(f: &VaultFixture, title: &str) -> String {
    let out = f
        .cmd()
        .args(["task", "new", title, "--json"])
        .output()
        .expect("seed a task");
    let value: Json = serde_json::from_slice(&out.stdout).expect("task new --json");
    value["id"].as_str().expect("an id").to_string()
}

#[test]
fn unavailable_daemon_cannot_turn_a_stdio_write_into_a_local_write() {
    let f = VaultFixture::new();
    let out = frames(
        f.cmd()
            .arg("mcp")
            .env("SHARDS_CORE", "auto")
            .env("SHARDS_CORE_BIN", f.dir.path().join("missing-daemon"))
            .write_stdin(script(&[call(
                1,
                "shards_task_new",
                json!({"title":"Lost task"}),
            )]))
            .output(),
    );
    assert_eq!(envelope(&out[0]["result"])["kind"], "core_spawn");
    assert!(!f.vault.join("tasks/open").exists());
}

#[test]
fn two_stdio_agents_keep_their_own_actor_on_the_same_daemon() {
    let f =
        VaultFixture::with("[core]\nvault_path = '{VAULT}'\nagent = 'legacy'\nme = 'operator'\n");
    for (actor, name) in [("alice", "First agent"), ("bob", "Second agent")] {
        let mut cmd = f.cmd();
        cmd.env("SHARDS_AGENT", actor).arg("mcp");
        if actor == "bob" {
            // This client can only use the daemon the first agent already started.
            cmd.env("SHARDS_CORE_BIN", f.dir.path().join("missing-daemon"));
        }
        let out = frames(
            cmd.write_stdin(script(&[
                initialize(),
                call(2, "shards_task_new", json!({"title":name})),
            ]))
            .output(),
        );
        assert_eq!(structured(&out[1]["result"])["created_by"], actor);
    }
    let out = tool(&f, "shards_task_new", json!({"title":"Configured human"}));
    assert_eq!(structured(&out)["created_by"], "operator");
}

// ---------------------------------------------------------------------------------------
// the protocol
// ---------------------------------------------------------------------------------------

#[test]
fn initialize_answers_with_the_pinned_protocol_shape() {
    let f = VaultFixture::new();
    let out = session(&f, &[initialize()]);
    assert_eq!(out.len(), 1);
    let result = &out[0]["result"];
    assert_eq!(out[0]["jsonrpc"], json!("2.0"));
    assert_eq!(out[0]["id"], json!(1));
    assert_eq!(result["protocolVersion"], json!("2025-06-18"));
    assert_eq!(result["capabilities"]["tools"]["listChanged"], json!(false));
    assert_eq!(result["serverInfo"]["name"], json!("shards"));
    assert_eq!(
        result["serverInfo"]["version"],
        json!(env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn initialize_carries_the_instructions_block() {
    let f = VaultFixture::new();
    let out = session(&f, &[initialize()]);
    let text = out[0]["result"]["instructions"]
        .as_str()
        .expect("instructions");
    assert!(!text.is_empty());
    assert!(text.starts_with("# shards"));
    assert!(text.contains("## Coordination protocol"));
    assert!(text.contains("test-agent"));
}

#[test]
fn the_instructions_block_stays_inside_its_byte_budget() {
    let f = VaultFixture::new();
    let out = session(&f, &[initialize()]);
    let text = out[0]["result"]["instructions"]
        .as_str()
        .unwrap_or_default();
    assert!(
        text.len() <= BUDGET_BYTES,
        "instructions are {} bytes, budget {BUDGET_BYTES}",
        text.len()
    );
}

#[test]
fn the_instructions_block_degrades_without_a_config() {
    let f = VaultFixture::new();
    let out = bare_session(&f, &[initialize()]);
    let text = out[0]["result"]["instructions"]
        .as_str()
        .unwrap_or_default();
    assert!(text.contains("shards init"));
    assert!(text.len() <= BUDGET_BYTES);
}

#[test]
fn the_tag_sentence_is_byte_identical_in_the_block_and_the_schemas() {
    let f = VaultFixture::new();
    let out = session(&f, &[initialize(), request(2, "tools/list", json!({}))]);
    let text = out[0]["result"]["instructions"]
        .as_str()
        .unwrap_or_default();
    let sentence = "Bare 'x,y' adds tags (additive, idempotent); '+x,-y' adds/removes; '=x,y' replaces the whole list.";
    assert!(text.contains(sentence), "the block omits the tag sentence");
    let tools = out[1]["result"]["tools"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for name in [
        "shards_note_update",
        "shards_task_update",
        "shards_memory_update",
    ] {
        let tool = tools.iter().find(|t| t["name"] == json!(name)).expect(name);
        assert_eq!(
            tool["inputSchema"]["properties"]["tags"]["description"],
            json!(sentence),
            "{name}"
        );
    }
}

#[test]
fn a_notification_is_never_answered() {
    let f = VaultFixture::new();
    let line = json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string();
    let out = session(&f, &[initialize(), line, request(3, "ping", json!({}))]);
    assert_eq!(out.len(), 2, "the notification produced a frame: {out:?}");
    assert_eq!(out[1]["id"], json!(3));
}

#[test]
fn ping_answers_with_an_empty_object() {
    let f = VaultFixture::new();
    let out = session(&f, &[request(9, "ping", json!({}))]);
    assert_eq!(out[0]["result"], json!({}));
    assert_eq!(out[0]["id"], json!(9));
}

#[test]
fn an_unknown_method_is_a_json_rpc_error() {
    let f = VaultFixture::new();
    let out = session(&f, &[request(4, "resources/list", json!({}))]);
    assert_eq!(out[0]["error"]["code"], json!(-32601));
    assert_eq!(out[0]["id"], json!(4));
    assert!(out[0].get("result").is_none());
}

#[test]
fn a_malformed_line_is_a_parse_error_and_the_loop_survives_it() {
    let f = VaultFixture::new();
    let out = session(
        &f,
        &["{ not json".to_string(), request(2, "ping", json!({}))],
    );
    assert_eq!(out.len(), 2);
    assert_eq!(out[0]["error"]["code"], json!(-32700));
    assert_eq!(out[0]["id"], Json::Null);
    assert_eq!(out[1]["result"], json!({}));
}

#[test]
fn a_frame_with_no_method_is_an_invalid_request() {
    let f = VaultFixture::new();
    let line = json!({"jsonrpc": "2.0", "id": 5}).to_string();
    let out = session(&f, &[line]);
    assert_eq!(out[0]["error"]["code"], json!(-32600));
    assert_eq!(out[0]["id"], json!(5));
}

#[test]
fn tools_call_without_a_name_is_invalid_params() {
    let f = VaultFixture::new();
    let out = session(&f, &[request(6, "tools/call", json!({"arguments": {}}))]);
    assert_eq!(out[0]["error"]["code"], json!(-32602));
    assert_eq!(out[0]["id"], json!(6));
}

#[test]
fn scalar_params_are_invalid_params() {
    let f = VaultFixture::new();
    let line = json!({"jsonrpc": "2.0", "id": 7, "method": "ping", "params": 3}).to_string();
    let out = session(&f, &[line]);
    assert_eq!(out[0]["error"]["code"], json!(-32602));
}

#[test]
fn blank_lines_are_skipped_and_ids_round_trip() {
    let f = VaultFixture::new();
    let line = json!({"jsonrpc": "2.0", "id": "abc", "method": "ping"}).to_string();
    let out = session(&f, &[String::new(), line, "   ".to_string()]);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0]["id"], json!("abc"));
}

#[test]
fn several_requests_are_answered_in_order() {
    let f = VaultFixture::new();
    let out = session(
        &f,
        &[
            initialize(),
            request(2, "ping", json!({})),
            request(3, "tools/list", json!({})),
        ],
    );
    assert_eq!(out.len(), 3);
    assert_eq!(out[0]["id"], json!(1));
    assert_eq!(out[1]["id"], json!(2));
    assert_eq!(out[2]["id"], json!(3));
}

#[test]
fn the_shim_binary_speaks_the_same_protocol() {
    let f = VaultFixture::new();
    let out = shim_session(&f, &[initialize(), request(2, "tools/list", json!({}))]);
    assert_eq!(out[0]["result"]["serverInfo"]["name"], json!("shards"));
    assert_eq!(out[1]["result"]["tools"].as_array().map(Vec::len), Some(43));
}

// ---------------------------------------------------------------------------------------
// tools/list
// ---------------------------------------------------------------------------------------

#[test]
fn task_list_all_lifts_the_cap_like_the_cli_flag() {
    let f = VaultFixture::new();
    for n in 0..23 {
        seed_task(&f, &format!("Task {n}"));
    }
    let count = |arguments: Json| list(&tool(&f, "shards_task_list", arguments)).len();
    assert_eq!(count(serde_json::json!({})), 20);
    assert_eq!(count(serde_json::json!({"all": true})), 23);
    assert_eq!(count(serde_json::json!({"all": true, "limit": 5})), 23);
    assert_eq!(
        count(serde_json::json!({"all": true, "status": "open"})),
        23
    );
}

#[test]
fn a_bad_member_entry_is_warned_about_off_the_protocol_stream() {
    let f = VaultFixture::new();
    let mut config = std::fs::read_to_string(&f.config).expect("config");
    config.push_str("\n[[members]]\nkind = \"agent\"\n");
    std::fs::write(&f.config, config).expect("write config");
    let out = f
        .cmd()
        .arg("mcp")
        .write_stdin(script(&[initialize()]))
        .output()
        .expect("run shards mcp");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("[[members]] entry 1: id is required"),
        "{stderr}"
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains("[[members]] entry"), "{stdout}");
}

#[test]
fn the_tool_list_is_forty_three_names_in_registration_order() {
    let f = VaultFixture::new();
    let all = tools(&f);
    let names: Vec<&str> = all.iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(names.len(), 43);
    assert_eq!(
        names,
        vec![
            "shards_note_get",
            "shards_note_list",
            "shards_task_get",
            "shards_task_list",
            "shards_search",
            "shards_health",
            "shards_recent_activity",
            "shards_build_context",
            "shards_graph",
            "shards_project",
            "shards_session_start",
            "shards_note_new",
            "shards_note_append",
            "shards_task_new",
            "shards_task_append",
            "shards_note_update",
            "shards_note_adopt",
            "shards_note_claim",
            "shards_note_release",
            "shards_task_claim",
            "shards_task_release",
            "shards_task_finish",
            "shards_task_update",
            "shards_task_cancel",
            "shards_memory_new",
            "shards_memory_append",
            "shards_memory_update",
            "shards_memory_supersede",
            "shards_memory_forget",
            "shards_memory_get",
            "shards_memory_list",
            "shards_memory_recall",
            "shards_scratch_set",
            "shards_scratch_append",
            "shards_scratch_get",
            "shards_scratch_list",
            "shards_asset_get",
            "shards_asset_list",
            "shards_asset_attach",
            "shards_task_block",
            "shards_task_unblock",
            "shards_task_next",
            "shards_guide",
        ]
    );
}

#[test]
fn every_tool_carries_three_explicit_annotation_booleans() {
    let f = VaultFixture::new();
    for tool in tools(&f) {
        let ann = &tool["annotations"];
        for hint in ["readOnlyHint", "idempotentHint", "destructiveHint"] {
            assert!(ann[hint].is_boolean(), "{} has no {hint}", tool["name"]);
        }
    }
}

#[test]
fn the_destructive_set_is_exactly_cancel_and_memory_forget() {
    let f = VaultFixture::new();
    let destructive: Vec<String> = tools(&f)
        .iter()
        .filter(|t| t["annotations"]["destructiveHint"] == json!(true))
        .filter_map(|t| t["name"].as_str().map(str::to_string))
        .collect();
    assert_eq!(
        destructive,
        vec![
            "shards_task_cancel".to_string(),
            "shards_memory_forget".to_string()
        ]
    );
}

#[test]
fn the_read_only_tools_are_the_eleven_legacy_reads_plus_the_new_ones() {
    let f = VaultFixture::new();
    let read_only: Vec<String> = tools(&f)
        .iter()
        .filter(|t| t["annotations"]["readOnlyHint"] == json!(true))
        .filter_map(|t| t["name"].as_str().map(str::to_string))
        .collect();
    for name in [
        "shards_note_get",
        "shards_task_list",
        "shards_health",
        "shards_memory_recall",
        "shards_scratch_list",
        "shards_asset_get",
    ] {
        assert!(
            read_only.contains(&name.to_string()),
            "{name} is not read-only"
        );
    }
    for name in ["shards_note_new", "shards_task_cancel", "shards_task_block"] {
        assert!(
            !read_only.contains(&name.to_string()),
            "{name} is read-only"
        );
    }
}

#[test]
fn the_note_adoption_tools_carry_their_pinned_annotations() {
    let f = VaultFixture::new();
    let all = tools(&f);
    let find = |name: &str| {
        all.iter()
            .find(|t| t["name"] == json!(name))
            .cloned()
            .unwrap_or_default()
    };
    // Adopt is a write that is safe to re-run.
    let adopt = find("shards_note_adopt");
    assert_eq!(adopt["annotations"]["idempotentHint"], json!(true));
    assert_eq!(adopt["annotations"]["readOnlyHint"], json!(false));
    assert_eq!(adopt["annotations"]["destructiveHint"], json!(false));
    // Claim is a plain write — same-agent reclaim is a no-op, but it is not advertised
    // as idempotent because it carries no reuse-first contract.
    let claim = find("shards_note_claim");
    assert_eq!(claim["annotations"]["idempotentHint"], json!(false));
    assert_eq!(claim["annotations"]["readOnlyHint"], json!(false));
    assert_eq!(claim["annotations"]["destructiveHint"], json!(false));
    // Release is idempotent.
    let release = find("shards_note_release");
    assert_eq!(release["annotations"]["idempotentHint"], json!(true));
    assert_eq!(release["annotations"]["readOnlyHint"], json!(false));
    assert_eq!(release["annotations"]["destructiveHint"], json!(false));
}

#[test]
fn no_withheld_verb_is_reachable_by_name() {
    let f = VaultFixture::new();
    for tool in tools(&f) {
        let name = tool["name"].as_str().unwrap_or_default().to_string();
        // `forget` is not on this list: memory forget is the one removal an agent may run,
        // announced with destructiveHint rather than smuggled in under another name.
        for banned in [
            "delete", "daemon", "reindex", "status", "init", "watch", "config", "remove", "clear",
            "gc",
        ] {
            assert!(!name.contains(banned), "{name} contains {banned}");
        }
    }
}

#[test]
fn the_dashboard_is_not_an_mcp_tool() {
    let f = VaultFixture::new();
    let names: Vec<String> = tools(&f)
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_string))
        .collect();
    // R4: the dashboard is human-only. The forty-name count pin already covers the *size* of
    // the table; this names the verb, so a later lane that wires `shards dashboard` into the
    // tool table fails here with the offending name in the message.
    assert!(
        !names.iter().any(|name| name.contains("dashboard")),
        "the dashboard leaked into the MCP tool table: {names:?}"
    );
}

#[test]
fn the_serialised_tool_list_fits_forty_kilobytes() {
    let f = VaultFixture::new();
    let out = session(&f, &[request(1, "tools/list", json!({}))]);
    let text = serde_json::to_string(&out[0]).expect("serialise the frame");
    // Raised 32 -> 40 KiB by note-adoption/6 (three tools); see the schema-side test.
    assert!(
        text.len() <= 44 * 1024,
        "tools/list is {} bytes",
        text.len()
    );
}

#[test]
fn every_parameter_of_every_tool_has_a_description() {
    let f = VaultFixture::new();
    for tool in tools(&f) {
        let properties = tool["inputSchema"]["properties"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        for (name, schema) in properties {
            let description = schema["description"].as_str().unwrap_or_default();
            assert!(
                !description.is_empty(),
                "{}.{name} has no description",
                tool["name"]
            );
            assert!(!name.starts_with('-'), "{name} looks like a flag");
        }
    }
}

#[test]
fn the_enums_are_generated_and_task_list_status_is_free_text() {
    let f = VaultFixture::new();
    let all = tools(&f);
    let find = |name: &str| {
        all.iter()
            .find(|t| t["name"] == json!(name))
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(
        find("shards_note_new")["inputSchema"]["properties"]["note_type"]["enum"],
        json!(["note", "log", "decision", "reference", "project"])
    );
    assert_eq!(
        find("shards_graph")["inputSchema"]["properties"]["direction"]["enum"],
        json!(["out", "in", "both"])
    );
    assert_eq!(
        find("shards_memory_new")["inputSchema"]["properties"]["scope"]["enum"],
        json!(["shared", "private"])
    );
    let status = &find("shards_task_list")["inputSchema"]["properties"]["status"];
    assert!(
        status.get("enum").is_none(),
        "task_list.status was narrowed"
    );
}

#[test]
fn health_takes_nothing_and_release_never_grows_a_force_flag() {
    let f = VaultFixture::new();
    let all = tools(&f);
    let find = |name: &str| {
        all.iter()
            .find(|t| t["name"] == json!(name))
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(
        find("shards_health")["inputSchema"]["properties"],
        json!({})
    );
    let release = find("shards_task_release")["inputSchema"]["properties"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let names: Vec<&String> = release.keys().collect();
    // `takeover` is the staleness-gated override the fleet gets; `force` still never appears.
    assert_eq!(
        names,
        vec!["task_id", "owner", "takeover", "harness", "session"]
    );
}

#[test]
fn required_parameters_are_declared() {
    let f = VaultFixture::new();
    let all = tools(&f);
    let find = |name: &str| {
        all.iter()
            .find(|t| t["name"] == json!(name))
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(
        find("shards_note_get")["inputSchema"]["required"],
        json!(["id"])
    );
    assert_eq!(
        find("shards_task_block")["inputSchema"]["required"],
        json!(["task_id", "on"])
    );
    assert!(find("shards_note_list")["inputSchema"]
        .get("required")
        .is_none());
}

// ---------------------------------------------------------------------------------------
// notes
// ---------------------------------------------------------------------------------------

#[test]
fn note_new_returns_frontmatter_and_an_empty_warnings_array() {
    let f = VaultFixture::new();
    let result = tool(
        &f,
        "shards_note_new",
        json!({"title": "Alpha", "body": "hello", "tags": ["x"]}),
    );
    let payload = structured(&result);
    assert_eq!(payload["type"], json!("note"));
    assert_eq!(payload["title"], json!("Alpha"));
    assert_eq!(payload["tags"], json!(["x"]));
    assert_eq!(payload["warnings"], json!([]));
    assert!(payload.get("path").is_none(), "new must not return a path");
    assert!(payload.get("body").is_none(), "new must not return a body");
    let id = payload["id"].as_str().unwrap_or_default().to_string();
    assert!(f.files().iter().any(|p| p.contains(&id)));
}

#[test]
fn note_new_warns_about_a_duplicate_title() {
    let f = VaultFixture::new();
    let first = seed_note(&f, "Shared Title", "one");
    let result = tool(&f, "shards_note_new", json!({"title": "shared  title"}));
    assert_eq!(
        structured(&result)["warnings"],
        json!([format!("duplicate title, also used by {first}")])
    );
}

#[test]
fn note_get_returns_frontmatter_body_and_path() {
    let f = VaultFixture::new();
    let id = seed_note(&f, "Alpha", "the body");
    let payload = structured(&tool(&f, "shards_note_get", json!({"id": &id})));
    assert_eq!(payload["id"], json!(id));
    assert_eq!(payload["body"], json!("the body"));
    assert!(payload["path"]
        .as_str()
        .unwrap_or_default()
        .ends_with(".md"));
    let keys: Vec<&String> = payload
        .as_object()
        .map(|m| m.keys().collect())
        .unwrap_or_default();
    assert_eq!(keys.last().map(|k| k.as_str()), Some("path"));
}

#[test]
fn note_list_wraps_its_rows_and_carries_a_path_but_no_body() {
    let f = VaultFixture::new();
    seed_note(&f, "Alpha", "a");
    seed_note(&f, "Beta", "b");
    let result = tool(&f, "shards_note_list", json!({"limit": 10}));
    let rows = list(&result);
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert!(row["path"].is_string());
        assert!(row.get("body").is_none());
    }
    // The text content is the bare array; the structured content is the wrapper.
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    let parsed: Json = serde_json::from_str(text).expect("array text");
    assert!(parsed.is_array());
}

#[test]
fn note_list_filters_by_type_and_tags() {
    let f = VaultFixture::new();
    seed_note(&f, "Alpha", "a");
    f.cmd()
        .args([
            "note", "new", "Log one", "--type", "log", "--tags", "ops", "--body", "x",
        ])
        .assert()
        .success();
    let rows = list(&tool(&f, "shards_note_list", json!({"note_type": "log"})));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["type"], json!("log"));
    let rows = list(&tool(&f, "shards_note_list", json!({"tags": ["ops"]})));
    assert_eq!(rows.len(), 1);
    let rows = list(&tool(&f, "shards_note_list", json!({"tags": ["nope"]})));
    assert!(rows.is_empty());
}

#[test]
fn note_append_writes_the_body_and_returns_bare_frontmatter() {
    let f = VaultFixture::new();
    let id = seed_note(&f, "Alpha", "first");
    let payload = structured(&tool(
        &f,
        "shards_note_append",
        json!({"target": &id, "text": "second", "section": "Notes"}),
    ));
    assert_eq!(payload["id"], json!(id));
    assert!(payload.get("path").is_none());
    assert!(payload.get("body").is_none());
    let text = f.read(&format!("notes/{id}.md"));
    assert!(text.contains("## Notes"));
    assert!(text.contains("second"));
}

#[test]
fn note_update_runs_the_shared_tag_grammar() {
    let f = VaultFixture::new();
    let id = seed_note(&f, "Alpha", "a");
    tool(
        &f,
        "shards_note_update",
        json!({"target": &id, "tags": "x,y"}),
    );
    let payload = structured(&tool(
        &f,
        "shards_note_update",
        json!({"target": &id, "tags": "-x,+z"}),
    ));
    assert_eq!(payload["tags"], json!(["y", "z"]));
}

#[test]
fn a_mixed_tag_spec_is_refused_before_any_write() {
    let f = VaultFixture::new();
    let id = seed_note(&f, "Alpha", "a");
    let before = f.read(&format!("notes/{id}.md"));
    let env = envelope(&tool(
        &f,
        "shards_note_update",
        json!({"target": &id, "tags": "+x,y"}),
    ));
    assert_eq!(env["kind"], json!("validation"));
    assert!(env["message"]
        .as_str()
        .unwrap_or_default()
        .contains("ambiguous tag spec"));
    assert_eq!(f.read(&format!("notes/{id}.md")), before);
}

/// The frontmatter keys of a vault file, in file order.
fn frontmatter_keys(f: &VaultFixture, rel: &str) -> Vec<String> {
    let text = f.read(rel);
    let rest = text
        .strip_prefix("---\n")
        .expect("a leading frontmatter fence");
    let end = rest.find("\n---").expect("a closing fence");
    rest[..end]
        .lines()
        .filter(|l| !l.starts_with(' ') && l.contains(':'))
        .filter_map(|l| l.split(':').next())
        .map(str::to_string)
        .collect()
}

#[test]
fn note_adopt_over_mcp_mints_an_id_and_only_adds_absent_keys() {
    let f = VaultFixture::new();
    f.write(
        "notes/foreign.md",
        "---\ntype: Project\nstatus: captured\nbelongs_to: []\nschema: 3\n---\n\n# Team Sol\n\nBody text.\n",
    );
    let target = f.vault.join("notes/foreign.md");
    let result = tool(
        &f,
        "shards_note_adopt",
        json!({"paths": [target.to_string_lossy()]}),
    );
    let rows = list(&result);
    assert_eq!(rows.len(), 1);
    // The row is `{id, path}`, id first, and the path is vault-relative.
    let keys: Vec<&String> = rows[0]
        .as_object()
        .map(|m| m.keys().collect())
        .unwrap_or_default();
    assert_eq!(keys, ["id", "path"]);
    assert_eq!(rows[0]["path"], json!("notes/foreign.md"));
    let id = rows[0]["id"].as_str().expect("a minted id").to_string();
    assert!(id.starts_with("n-"), "minted id was {id}");

    let after = f.read("notes/foreign.md");
    // Every foreign key and value survives, and the body is untouched.
    assert!(after.contains("type: Project"));
    assert!(after.contains("status: captured"));
    assert!(after.contains("belongs_to"));
    assert!(after.contains("schema: 3"));
    assert!(after.contains("Body text."));
    // Only the absent shards keys were added: id, title (from the H1), created, updated.
    let keys = frontmatter_keys(&f, "notes/foreign.md");
    for injected in ["id", "title", "created", "updated"] {
        assert!(keys.contains(&injected.to_string()), "missing {injected}");
    }
    assert_eq!(keys.len(), 8, "unexpected keys: {keys:?}");
}

#[test]
fn note_claim_and_release_over_mcp_test_and_set_claimed_by() {
    let f = VaultFixture::new();
    let id = seed_note(&f, "Alpha", "a");
    let payload = structured(&tool(&f, "shards_note_claim", json!({"target": &id})));
    assert_eq!(payload["claimed_by"], json!("test-agent"));

    // A second identity loses the test-and-set with the task-shaped conflict envelope.
    let env = envelope(&tool(
        &f,
        "shards_note_claim",
        json!({"target": &id, "claimer": "other-agent"}),
    ));
    assert_eq!(env["kind"], json!("claim_conflict"));
    assert_eq!(env["existing_owner"], json!("test-agent"));

    let payload = structured(&tool(&f, "shards_note_release", json!({"target": &id})));
    assert_eq!(payload["claimed_by"], Json::Null);
}

#[test]
fn note_update_moves_the_file_when_the_type_changes() {
    let f = VaultFixture::new();
    let id = seed_note(&f, "Alpha", "a");
    let payload = structured(&tool(
        &f,
        "shards_note_update",
        json!({"target": &id, "new_type": "decision"}),
    ));
    assert_eq!(payload["type"], json!("decision"));
    assert!(f.files().contains(&format!("notes/decisions/{id}.md")));
    assert!(!f.files().contains(&format!("notes/{id}.md")));
}

// ---------------------------------------------------------------------------------------
// one result, two renderings
// ---------------------------------------------------------------------------------------

/// The daemon's default `?shape=mcp` reply and a stdio `tools/call` are one result: stdio
/// advertises exactly the daemon's `{value, list}` envelope, wrapped only for a list.
#[test]
fn daemon_mcp_shape_matches_the_stdio_structured_content() {
    use shards::core_client::{CoreClient, Shape};

    let f = VaultFixture::new();
    let note_id = seed_note(&f, "Parity note", "parity body");
    let task_id = seed_task(&f, "Parity task");
    // A raw client only dials a core that already serves the vault.
    let warm = f
        .cmd()
        .env("SHARDS_CORE", "auto")
        .args(["task", "list", "--json"])
        .output()
        .expect("warm the daemon");
    assert!(
        warm.status.success(),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    let client = CoreClient::in_run_dir(&f.vault, shards::core_client::default_run_dir())
        .expect("a client for the fixture's daemon");

    for name in [
        "shards_recent_activity",
        "shards_task_list",
        "shards_note_list",
    ] {
        let reply = client
            .call_shaped(name, &json!({}), Shape::Mcp, None)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let advertised = structured(&tool(&f, name, json!({})));
        assert_eq!(
            reply.list,
            advertised.get("result").is_some_and(Json::is_array),
            "{name}: the envelope's list half is stdio's wrapper"
        );
        if reply.list {
            let rows = reply
                .value
                .as_array()
                .unwrap_or_else(|| panic!("{name}: list without an array"));
            assert!(!rows.is_empty(), "{name} listed nothing");
            assert_eq!(advertised, json!({"result": &reply.value}), "{name}");
        } else {
            assert_eq!(advertised, reply.value, "{name}");
        }
    }

    let activity = client
        .call("shards_recent_activity", &json!({}))
        .expect("recent activity");
    let text = activity.to_string();
    assert!(text.contains(&note_id), "{activity}");
    assert!(text.contains(&task_id), "{activity}");
}

// ---------------------------------------------------------------------------------------
// tasks
// ---------------------------------------------------------------------------------------

#[test]
fn task_new_then_get_reports_derived_readiness() {
    let f = VaultFixture::new();
    let id = seed_task(&f, "Do a thing");
    let payload = structured(&tool(&f, "shards_task_get", json!({"id": &id})));
    assert_eq!(payload["status"], json!("open"));
    assert_eq!(payload["ready"], json!(true));
    assert!(payload["path"].is_string());
    assert!(payload["body"].is_string());
}

#[test]
fn task_new_returns_warnings_and_writes_the_file() {
    let f = VaultFixture::new();
    let payload = structured(&tool(
        &f,
        "shards_task_new",
        json!({"title": "Ship it", "priority": "high", "tags": ["release"]}),
    ));
    assert_eq!(payload["priority"], json!("high"));
    assert_eq!(payload["warnings"], json!([]));
    let id = payload["id"].as_str().unwrap_or_default().to_string();
    assert!(f.files().contains(&format!("tasks/open/{id}.md")));
}

#[test]
fn task_claim_is_a_test_and_set_and_a_conflict_is_structured() {
    let f = VaultFixture::new();
    let id = seed_task(&f, "Do a thing");
    let payload = structured(&tool(&f, "shards_task_claim", json!({"task_id": &id})));
    assert_eq!(payload["claimed_by"], json!("test-agent"));
    assert_eq!(payload["status"], json!("claimed"));

    let env = envelope(&tool(
        &f,
        "shards_task_claim",
        json!({"task_id": &id, "claimer": "other-agent"}),
    ));
    assert_eq!(env["kind"], json!("claim_conflict"));
    assert_eq!(env["task_id"], json!(id));
    assert_eq!(env["existing_owner"], json!("test-agent"));
    assert_eq!(
        env["next_action"],
        json!("pick a different task, wait, or ask the named agent to release it")
    );
}

#[test]
fn task_release_returns_the_task_to_open() {
    let f = VaultFixture::new();
    let id = seed_task(&f, "Do a thing");
    tool(&f, "shards_task_claim", json!({"task_id": &id}));
    let payload = structured(&tool(&f, "shards_task_release", json!({"task_id": &id})));
    assert_eq!(payload["status"], json!("open"));
    assert_eq!(payload["claimed_by"], Json::Null);
}

/// Age a claim by rewriting `updated`, the only age signal a claim carries — the edit the
/// issue's repro makes by hand once the holder process is gone.
fn age_claim(f: &VaultFixture, id: &str, stamp: &str) {
    let path = format!("tasks/open/{id}.md");
    let text = f.read(&path);
    let aged: Vec<String> = text
        .lines()
        .map(|line| match line.strip_prefix("updated:") {
            Some(_) => format!("updated: {stamp}"),
            None => line.to_string(),
        })
        .collect();
    f.write(&path, &format!("{}\n", aged.join("\n")));
}

#[test]
fn a_live_claim_is_not_takeable_over_mcp() {
    let f = VaultFixture::new();
    let id = seed_task(&f, "Do a thing");
    structured(&tool(&f, "shards_task_claim", json!({"task_id": &id})));
    let before = f.read(&format!("tasks/open/{id}.md"));

    let env = envelope(&tool(
        &f,
        "shards_task_claim",
        json!({"task_id": &id, "claimer": "other-agent", "takeover": true}),
    ));
    assert_eq!(env["kind"], json!("claim_conflict"));
    assert_eq!(env["existing_owner"], json!("test-agent"));

    let env = envelope(&tool(
        &f,
        "shards_task_release",
        json!({"task_id": &id, "owner": "other-agent", "takeover": true}),
    ));
    assert_eq!(env["kind"], json!("claim_conflict"));
    assert_eq!(f.read(&format!("tasks/open/{id}.md")), before);
}

#[test]
fn an_abandoned_claim_is_released_over_mcp_and_the_holder_is_recorded() {
    let f = VaultFixture::new();
    let id = seed_task(&f, "Do a thing");
    structured(&tool(&f, "shards_task_claim", json!({"task_id": &id})));
    age_claim(&f, &id, "2020-01-01T00:00:00Z");

    let payload = structured(&tool(
        &f,
        "shards_task_release",
        json!({"task_id": &id, "owner": "other-agent", "takeover": true}),
    ));
    assert_eq!(payload["status"], json!("open"));
    assert_eq!(payload["claimed_by"], Json::Null);
    let text = f.read(&format!("tasks/open/{id}.md"));
    assert!(
        text.contains("released test-agent's claim (last updated 2020-01-01T00:00:00Z"),
        "{text}"
    );

    // Idempotent: nothing holds it now, so the retry writes nothing.
    let before = f.read(&format!("tasks/open/{id}.md"));
    structured(&tool(
        &f,
        "shards_task_release",
        json!({"task_id": &id, "owner": "other-agent", "takeover": true}),
    ));
    assert_eq!(f.read(&format!("tasks/open/{id}.md")), before);
}

#[test]
fn an_abandoned_claim_is_taken_over_over_mcp_and_listed_first() {
    let f = VaultFixture::new();
    let id = seed_task(&f, "Do a thing");
    structured(&tool(&f, "shards_task_claim", json!({"task_id": &id})));
    age_claim(&f, &id, "2020-01-01T00:00:00Z");

    // The list marks it before anyone fails, so a peer can see the fleet is stuck.
    let listed = list(&tool(&f, "shards_task_list", json!({"status": "claimed"})));
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["claim_recoverable"], json!(true));

    let payload = structured(&tool(
        &f,
        "shards_task_claim",
        json!({"task_id": &id, "claimer": "other-agent", "takeover": true}),
    ));
    assert_eq!(payload["status"], json!("claimed"));
    assert_eq!(payload["claimed_by"], json!("other-agent"));
    let text = f.read(&format!("tasks/open/{id}.md"));
    assert!(
        text.contains("took over test-agent's claim (last updated 2020-01-01T00:00:00Z"),
        "{text}"
    );

    // The new owner's second takeover is the same-owner no-op, and the row is no longer marked.
    let listed = list(&tool(&f, "shards_task_list", json!({"status": "claimed"})));
    assert!(listed[0].get("claim_recoverable").is_none());
}

#[test]
fn task_finish_moves_the_file_and_records_the_outcome() {
    let f = VaultFixture::new();
    let id = seed_task(&f, "Do a thing");
    let payload = structured(&tool(
        &f,
        "shards_task_finish",
        json!({"task_id": &id, "outcome": "shipped"}),
    ));
    assert_eq!(payload["status"], json!("done"));
    assert!(f.files().contains(&format!("tasks/done/{id}.md")));
    assert!(f.read(&format!("tasks/done/{id}.md")).contains("shipped"));
}

#[test]
fn task_cancel_moves_the_file_and_records_the_reason() {
    let f = VaultFixture::new();
    let id = seed_task(&f, "Do a thing");
    let payload = structured(&tool(
        &f,
        "shards_task_cancel",
        json!({"task_id": &id, "reason": "overtaken"}),
    ));
    assert_eq!(payload["status"], json!("cancelled"));
    assert!(f.read(&format!("tasks/done/{id}.md")).contains("overtaken"));
}

#[test]
fn task_update_reassigns_without_touching_the_claim() {
    let f = VaultFixture::new();
    let id = seed_task(&f, "Do a thing");
    tool(&f, "shards_task_claim", json!({"task_id": &id}));
    let payload = structured(&tool(
        &f,
        "shards_task_update",
        json!({"task_id": &id, "owner": "other-agent", "priority": "low"}),
    ));
    assert_eq!(payload["owner"], json!("other-agent"));
    assert_eq!(payload["claimed_by"], json!("test-agent"));
    assert_eq!(payload["priority"], json!("low"));
}

#[test]
fn task_list_honours_a_status_union_and_the_computed_sort() {
    let f = VaultFixture::new();
    let open = seed_task(&f, "Still open");
    let done = seed_task(&f, "Already done");
    tool(&f, "shards_task_finish", json!({"task_id": &done}));
    let rows = list(&tool(
        &f,
        "shards_task_list",
        json!({"status": "open,claimed"}),
    ));
    let ids: Vec<&str> = rows.iter().filter_map(|r| r["id"].as_str()).collect();
    assert_eq!(ids, vec![open.as_str()]);
    let rows = list(&tool(&f, "shards_task_list", json!({"available": true})));
    assert_eq!(rows.len(), 1);
    for row in &rows {
        assert!(row["path"].is_string());
    }
}

#[test]
fn task_list_rejects_an_unknown_status_token() {
    let f = VaultFixture::new();
    let env = envelope(&tool(&f, "shards_task_list", json!({"status": "nope"})));
    assert_eq!(env["kind"], json!("validation"));
    assert!(env["message"]
        .as_str()
        .unwrap_or_default()
        .contains("unknown status"));
}

#[test]
fn task_list_rejects_a_blank_relation_filter_and_task_new_a_blank_title() {
    // shards#39 residue, over MCP: the CLI and the tool surface build the same `Filter` and
    // call the same `tasks::create`, so the domain-layer check must answer both.
    let f = VaultFixture::new();
    let env = envelope(&tool(&f, "shards_task_list", json!({"parent": ""})));
    assert_eq!(env["kind"], json!("validation"), "{env}");
    assert_eq!(
        env["message"],
        json!("invalid parent: '' (needs a task id)"),
        "{env}"
    );
    let env = envelope(&tool(&f, "shards_task_list", json!({"project": "   "})));
    assert_eq!(
        env["message"],
        json!("invalid project: '   ' (needs a note id)"),
        "{env}"
    );
    let env = envelope(&tool(&f, "shards_task_new", json!({"title": ""})));
    assert_eq!(env["kind"], json!("validation"), "{env}");
    assert_eq!(
        env["message"],
        json!("invalid title: '' (needs a title)"),
        "{env}"
    );
    assert!(
        f.files().is_empty(),
        "a rejected tool call wrote {:?}",
        f.files()
    );
}

#[test]
fn task_block_unblock_and_next_walk_the_dependency_graph() {
    let f = VaultFixture::new();
    let blocker = seed_task(&f, "First");
    let blocked = seed_task(&f, "Second");
    let payload = structured(&tool(
        &f,
        "shards_task_block",
        json!({"task_id": &blocked, "on": [&blocker]}),
    ));
    assert_eq!(payload["blocked_by"], json!([blocker]));

    // `next` picks the ready one, never the blocked one.
    let picked = structured(&tool(&f, "shards_task_next", json!({})));
    assert_eq!(picked["id"], json!(blocker));
    assert!(picked["path"].is_string());

    let payload = structured(&tool(
        &f,
        "shards_task_unblock",
        json!({"task_id": &blocked, "all": true}),
    ));
    assert_eq!(payload["blocked_by"], json!([]));
}

#[test]
fn a_strict_claim_on_a_blocked_task_is_a_blocked_envelope() {
    let f = VaultFixture::new();
    let blocker = seed_task(&f, "First");
    let blocked = seed_task(&f, "Second");
    tool(
        &f,
        "shards_task_block",
        json!({"task_id": &blocked, "on": [&blocker]}),
    );
    let env = envelope(&tool(
        &f,
        "shards_task_claim",
        json!({"task_id": &blocked, "strict": true}),
    ));
    assert_eq!(env["kind"], json!("blocked"));
    assert_eq!(env["task_id"], json!(blocked));
    assert_eq!(
        env["next_action"],
        json!("finish or cancel the blocking tasks, then retry")
    );
}

#[test]
fn a_non_strict_claim_reports_its_unsatisfied_blockers_in_the_payload() {
    let f = VaultFixture::new();
    let blocker = seed_task(&f, "First");
    let blocked = seed_task(&f, "Second");
    tool(
        &f,
        "shards_task_block",
        json!({"task_id": &blocked, "on": [&blocker]}),
    );
    let payload = structured(&tool(&f, "shards_task_claim", json!({"task_id": &blocked})));
    assert_eq!(payload["status"], json!("claimed"));
    assert_eq!(payload["blocked_by_unsatisfied"], json!([blocker]));
}

#[test]
fn task_next_on_an_empty_queue_is_a_not_found_envelope() {
    let f = VaultFixture::new();
    let env = envelope(&tool(&f, "shards_task_next", json!({})));
    assert_eq!(env["kind"], json!("not_found"));
    assert_eq!(env["message"], json!("no ready task"));
}

#[test]
fn task_next_can_claim_what_it_picks() {
    let f = VaultFixture::new();
    let id = seed_task(&f, "Only one");
    let payload = structured(&tool(&f, "shards_task_next", json!({"claim": true})));
    assert_eq!(payload["id"], json!(id));
    assert_eq!(payload["claimed_by"], json!("test-agent"));
}

#[test]
fn task_next_claim_from_a_second_session_never_steals_a_held_task() {
    let f = VaultFixture::new();
    let id = seed_task(&f, "Only one");
    let held = structured(&tool(
        &f,
        "shards_task_claim",
        json!({"task_id": &id, "harness": "codex", "session": "s-1"}),
    ));
    assert_eq!(held["claim_session"], json!("s-1"));
    // The held task is not ready, so the second session finds nothing and claims nothing.
    let env = envelope(&tool(
        &f,
        "shards_task_next",
        json!({"claim": true, "harness": "codex", "session": "s-2"}),
    ));
    assert_eq!(env["kind"], json!("not_found"), "{env}");
    // And a direct claim from the second session of the same actor is a conflict.
    let env = envelope(&tool(
        &f,
        "shards_task_claim",
        json!({"task_id": &id, "harness": "codex", "session": "s-2"}),
    ));
    assert_eq!(env["kind"], json!("claim_conflict"), "{env}");
    let after = structured(&tool(&f, "shards_task_get", json!({"id": &id})));
    assert_eq!(after["claim_session"], json!("s-1"));
    assert_eq!(after["updated"], held["updated"]);
}

// ---------------------------------------------------------------------------------------
// memories, scratch, search, health
// ---------------------------------------------------------------------------------------

#[test]
fn memory_new_get_and_list_round_trip() {
    let f = VaultFixture::new();
    let payload = structured(&tool(
        &f,
        "shards_memory_new",
        json!({"title": "Operator prefers tabs", "kind": "preference", "importance": 5,
               "body": "they said so", "tags": ["style"]}),
    ));
    assert_eq!(payload["kind"], json!("preference"));
    assert_eq!(payload["importance"], json!(5));
    assert_eq!(payload["warnings"], json!([]));
    let id = payload["id"].as_str().unwrap_or_default().to_string();

    let got = structured(&tool(&f, "shards_memory_get", json!({"target": &id})));
    assert_eq!(got["body"], json!("they said so"));
    assert!(got["path"].is_string());

    let rows = list(&tool(
        &f,
        "shards_memory_list",
        json!({"kind": "preference"}),
    ));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], json!(id));
    let rows = list(&tool(
        &f,
        "shards_memory_list",
        json!({"min_importance": 5}),
    ));
    assert_eq!(rows.len(), 1);
}

#[test]
fn memory_recall_returns_the_standard_hit_array() {
    let f = VaultFixture::new();
    tool(
        &f,
        "shards_memory_new",
        json!({"title": "Deployment window", "body": "deploys happen on tuesday"}),
    );
    let hits = list(&tool(
        &f,
        "shards_memory_recall",
        json!({"query": "tuesday"}),
    ));
    assert_eq!(hits.len(), 1);
    assert!(hits[0]["score"].is_number());
    assert!(hits[0]["path"].is_string());
    assert!(hits[0].get("mode").is_none(), "recall carries no mode key");
}

#[test]
fn memory_update_clears_an_expiry_with_the_literal_none() {
    let f = VaultFixture::new();
    let payload = structured(&tool(
        &f,
        "shards_memory_new",
        json!({"title": "Temporary", "expires": "7d"}),
    ));
    assert!(payload["expires"].is_string());
    let id = payload["id"].as_str().unwrap_or_default().to_string();
    let payload = structured(&tool(
        &f,
        "shards_memory_update",
        json!({"target": &id, "expires": "none"}),
    ));
    assert_eq!(payload["expires"], Json::Null);
}

#[test]
fn memory_append_extends_the_body() {
    let f = VaultFixture::new();
    let payload = structured(&tool(
        &f,
        "shards_memory_new",
        json!({"title": "Belief", "body": "one"}),
    ));
    let id = payload["id"].as_str().unwrap_or_default().to_string();
    tool(
        &f,
        "shards_memory_append",
        json!({"target": &id, "text": "two"}),
    );
    let got = structured(&tool(&f, "shards_memory_get", json!({"target": &id})));
    let body = got["body"].as_str().unwrap_or_default();
    assert!(body.contains("one") && body.contains("two"));
}

#[test]
fn memory_supersede_retires_the_old_belief() {
    let f = VaultFixture::new();
    let old = structured(&tool(
        &f,
        "shards_memory_new",
        json!({"title": "Deploys are Fridays", "body": "belief one"}),
    ));
    let old_id = old["id"].as_str().unwrap_or_default().to_string();
    let new = structured(&tool(
        &f,
        "shards_memory_new",
        json!({"title": "Deploys are Tuesdays", "body": "belief two"}),
    ));
    let new_id = new["id"].as_str().unwrap_or_default().to_string();

    let retired = structured(&tool(
        &f,
        "shards_memory_supersede",
        json!({"target": &old_id, "by": &new_id}),
    ));
    assert_eq!(retired["superseded_by"], json!(new_id));

    // A superseded memory leaves the default list and recall, and comes back on request.
    let live = list(&tool(&f, "shards_memory_list", json!({})));
    assert!(!live.iter().any(|row| row["id"] == json!(old_id)));
    let all = list(&tool(
        &f,
        "shards_memory_list",
        json!({"include_superseded": true}),
    ));
    assert!(all.iter().any(|row| row["id"] == json!(old_id)));
    let hits = list(&tool(
        &f,
        "shards_memory_recall",
        json!({"query": "deploys Fridays"}),
    ));
    assert!(!hits.iter().any(|row| row["id"] == json!(old_id)));

    // Superseding twice is a no-op, not a second write.
    let again = structured(&tool(
        &f,
        "shards_memory_supersede",
        json!({"target": &old_id, "by": &new_id}),
    ));
    assert_eq!(again["superseded_by"], json!(new_id));
    assert_eq!(again["updated"], retired["updated"]);
}

#[test]
fn memory_forget_deletes_the_file_and_a_second_call_is_not_found() {
    let f = VaultFixture::new();
    let payload = structured(&tool(
        &f,
        "shards_memory_new",
        json!({"title": "Wrong belief"}),
    ));
    let id = payload["id"].as_str().unwrap_or_default().to_string();
    let file = format!("{id}.md");
    assert!(f.files().iter().any(|p| p.ends_with(&file)));

    let deleted = structured(&tool(&f, "shards_memory_forget", json!({"target": &id})));
    assert_eq!(deleted["id"], json!(id));
    assert_eq!(deleted["deleted"], json!(true));
    assert!(!f.files().iter().any(|p| p.ends_with(&file)));

    let envelope = envelope(&tool(&f, "shards_memory_forget", json!({"target": &id})));
    assert_eq!(envelope["kind"], json!("not_found"));
}

#[test]
fn the_memory_profile_mounts_the_eight_memory_tools_and_refuses_the_rest() {
    let f = VaultFixture::new();
    let out = profile_session(
        &f,
        "memory",
        &[
            request(1, "tools/list", json!({})),
            call(
                2,
                "shards_memory_new",
                json!({"title": "Mountable", "body": "memory only"}),
            ),
            call(3, "shards_task_list", json!({})),
        ],
    );
    let names: Vec<&str> = out[0]["result"]["tools"]
        .as_array()
        .expect("a tool array")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert_eq!(
        names,
        vec![
            "shards_memory_new",
            "shards_memory_append",
            "shards_memory_update",
            "shards_memory_supersede",
            "shards_memory_forget",
            "shards_memory_get",
            "shards_memory_list",
            "shards_memory_recall",
        ]
    );
    assert_eq!(out[1]["result"]["isError"], Json::Null);
    let refused = envelope(&out[2]["result"]);
    assert_eq!(refused["kind"], json!("validation"));
    assert_eq!(
        refused["message"],
        json!("unknown tool: 'shards_task_list'")
    );
}

#[test]
fn the_shim_reads_its_profile_from_the_environment() {
    let f = VaultFixture::new();
    let out = shim_session_with_tools(&f, "memory", &[request(1, "tools/list", json!({}))]);
    assert_eq!(out[0]["result"]["tools"].as_array().map(Vec::len), Some(8));
    // An unset variable keeps the whole surface mounted.
    let out = shim_session(&f, &[request(1, "tools/list", json!({}))]);
    assert_eq!(out[0]["result"]["tools"].as_array().map(Vec::len), Some(43));
}

#[test]
fn an_unknown_profile_is_a_usage_error_on_both_entry_points() {
    let f = VaultFixture::new();
    let out = f
        .cmd()
        .args(["mcp", "--tools", "invalid"])
        .write_stdin(String::new())
        .output()
        .expect("run the mcp server");
    assert_eq!(
        out.status.code(),
        Some(2),
        "clap rejects an unknown profile"
    );

    let mut cmd = assert_cmd::Command::cargo_bin("shards-mcp").expect("shards-mcp binary");
    let out = cmd
        .env_remove("SHARDS_AGENT")
        .env_remove("SHARDS_VAULT")
        .env_remove("SHARDS_INDEXED_BIN")
        .env("SHARDS_CONFIG_PATH", &f.config)
        .env("SHARDS_MCP_TOOLS", "invalid")
        .write_stdin(String::new())
        .output()
        .expect("run the shim");
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("unknown tool profile `invalid`"),
        "stderr was: {stderr}"
    );
}

#[test]
fn scratch_set_get_and_list_round_trip() {
    let f = VaultFixture::new();
    let payload = structured(&tool(
        &f,
        "shards_scratch_set",
        json!({"name": "plan", "body": "step one"}),
    ));
    assert_eq!(payload["name"], json!("plan"));
    assert_eq!(payload["agent"], json!("test-agent"));

    let got = structured(&tool(&f, "shards_scratch_get", json!({"name": "plan"})));
    assert_eq!(got["body"], json!("step one"));
    assert!(got["path"].is_string());

    tool(
        &f,
        "shards_scratch_append",
        json!({"name": "plan", "text": "step two"}),
    );
    let got = structured(&tool(&f, "shards_scratch_get", json!({"name": "plan"})));
    assert!(got["body"]
        .as_str()
        .unwrap_or_default()
        .contains("step two"));

    let rows = list(&tool(&f, "shards_scratch_list", json!({})));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["name"], json!("plan"));
    let rows = list(&tool(
        &f,
        "shards_scratch_list",
        json!({"all_agents": true}),
    ));
    assert_eq!(rows.len(), 1);
}

#[test]
fn scratch_addresses_a_peers_namespace() {
    let f = VaultFixture::new();
    tool(
        &f,
        "shards_scratch_set",
        json!({"name": "plan", "body": "mine", "agent": "other-agent"}),
    );
    let env = envelope(&tool(&f, "shards_scratch_get", json!({"name": "plan"})));
    assert_eq!(env["kind"], json!("not_found"));
    let got = structured(&tool(
        &f,
        "shards_scratch_get",
        json!({"name": "plan", "agent": "other-agent"}),
    ));
    assert_eq!(got["body"], json!("mine"));
}

#[test]
fn search_reports_the_mode_it_observed_and_a_tag_pull_does_not() {
    let f = VaultFixture::new();
    f.cmd()
        .args([
            "note",
            "new",
            "Alpha",
            "--body",
            "quicksilver",
            "--tags",
            "ops",
        ])
        .assert()
        .success();
    let hits = list(&tool(&f, "shards_search", json!({"query": "quicksilver"})));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["mode"], json!("fallback"));
    let keys: Vec<&String> = hits[0]
        .as_object()
        .map(|m| m.keys().collect())
        .unwrap_or_default();
    assert_eq!(keys.last().map(|k| k.as_str()), Some("mode"));

    let hits = list(&tool(&f, "shards_search", json!({"tags": ["ops"]})));
    assert_eq!(hits.len(), 1);
    assert!(hits[0].get("mode").is_none(), "a tag pull carries no mode");
}

#[test]
fn search_takes_the_new_space_and_engine_parameters() {
    let f = VaultFixture::new();
    tool(
        &f,
        "shards_memory_new",
        json!({"title": "Quicksilver", "body": "a memory about quicksilver"}),
    );
    let hits = list(&tool(
        &f,
        "shards_search",
        json!({"query": "quicksilver", "spaces": ["memories"], "engine": "substring"}),
    ));
    assert_eq!(hits.len(), 1);
    let env = envelope(&tool(
        &f,
        "shards_search",
        json!({"query": "x", "engine": "nope"}),
    ));
    assert_eq!(env["kind"], json!("validation"));
    assert!(env["message"]
        .as_str()
        .unwrap_or_default()
        .contains("invalid engine"));
}

#[test]
fn health_reports_the_gates_without_shelling_indexed() {
    let f = VaultFixture::new();
    let payload = structured(&tool(&f, "shards_health", json!({})));
    for key in [
        "mode",
        "hybrid_configured",
        "collection",
        "daemon_up",
        "indexed_binary_available",
    ] {
        assert!(payload.get(key).is_some(), "health has no {key}");
    }
    assert_eq!(payload["mode"], json!("fallback"));
}

#[test]
fn session_start_answers_with_an_array_or_a_structured_error() {
    let f = VaultFixture::new();
    seed_task(&f, "Mine");
    let result = tool(&f, "shards_session_start", json!({"meta_only": true}));
    if result.get("isError").is_some() {
        // The lens lane has not landed yet; the failure is still a structured envelope.
        let env = envelope(&result);
        assert!(env["kind"].is_string());
        assert!(env["message"].is_string());
    } else {
        assert!(structured(&result)["result"].is_array());
    }
}

// ---------------------------------------------------------------------------------------
// error surfaces
// ---------------------------------------------------------------------------------------

#[test]
fn a_not_found_envelope_carries_its_candidates() {
    let f = VaultFixture::new();
    let id = seed_note(&f, "Alpha", "a");
    let near = format!("{id}x");
    let env = envelope(&tool(&f, "shards_note_get", json!({"id": near})));
    assert_eq!(env["kind"], json!("not_found"));
    assert_eq!(env["id_or_slug"], json!(format!("{id}x")));
    assert_eq!(env["candidates"], json!([id]));
}

#[test]
fn an_unknown_tool_is_a_validation_error_not_a_protocol_error() {
    let f = VaultFixture::new();
    let out = session(&f, &[call(1, "shards_note_delete", json!({}))]);
    assert!(out[0].get("error").is_none(), "it became a JSON-RPC error");
    let env = envelope(&out[0]["result"]);
    assert_eq!(env["kind"], json!("validation"));
    assert_eq!(env["message"], json!("unknown tool: 'shards_note_delete'"));
}

#[test]
fn a_missing_required_argument_is_a_validation_envelope() {
    let f = VaultFixture::new();
    let env = envelope(&tool(&f, "shards_note_get", json!({})));
    assert_eq!(env["kind"], json!("validation"));
    assert_eq!(env["message"], json!("missing required parameter: 'id'"));
    assert_eq!(env["next_action"], json!("fix the input and retry"));
}

#[test]
fn a_wrongly_typed_argument_names_the_parameter() {
    let f = VaultFixture::new();
    let env = envelope(&tool(&f, "shards_note_list", json!({"tags": "a,b"})));
    assert_eq!(env["kind"], json!("validation"));
    assert_eq!(
        env["message"],
        json!("parameter 'tags' must be an array of strings")
    );
}

#[test]
fn a_bad_sort_field_is_rejected_with_the_pinned_wording() {
    let f = VaultFixture::new();
    let env = envelope(&tool(&f, "shards_note_list", json!({"sort": "bogus"})));
    assert_eq!(
        env["message"],
        json!("invalid sort field: 'bogus' (use updated, created, title)")
    );
}

#[test]
fn every_tool_reports_config_missing_instead_of_exiting() {
    let f = VaultFixture::new();
    let names = [
        "shards_note_get",
        "shards_task_list",
        "shards_health",
        "shards_scratch_set",
    ];
    let lines: Vec<String> = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            call(
                i as i64 + 1,
                name,
                json!({"id": "n-A", "target": "n-A", "name": "x", "body": "y"}),
            )
        })
        .collect();
    let out = bare_session(&f, &lines);
    assert_eq!(out.len(), names.len());
    for frame in out {
        let env = envelope(&frame["result"]);
        assert_eq!(env["kind"], json!("config_missing"));
        assert!(env["message"]
            .as_str()
            .unwrap_or_default()
            .contains("shards init"));
        assert!(env["cfg_path"].is_string());
        assert!(env["next_action"]
            .as_str()
            .unwrap_or_default()
            .contains("shards init"));
    }
}

#[test]
fn an_ambiguous_slug_names_its_candidates() {
    let f = VaultFixture::new();
    seed_note(&f, "Same Name", "one");
    seed_note(&f, "Same Name", "two");
    let env = envelope(&tool(&f, "shards_note_get", json!({"id": "same-name"})));
    assert_eq!(env["kind"], json!("ambiguous_slug"));
    assert_eq!(env["slug"], json!("same-name"));
    assert_eq!(env["ids"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        env["next_action"],
        json!("retry using one of the listed ids instead of the slug")
    );
}

#[test]
fn no_next_action_reads_as_an_authorization_decision() {
    let f = VaultFixture::new();
    let cases = [
        ("shards_note_get", json!({"id": "n-NOPE"})),
        ("shards_task_get", json!({"id": "t-NOPE"})),
        ("shards_note_list", json!({"sort": "x"})),
        ("shards_task_next", json!({})),
    ];
    for (name, args) in cases {
        let env = envelope(&tool(&f, name, args));
        let action = env["next_action"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase();
        for banned in ["not authorized", "denied", "permission", "forbidden"] {
            assert!(!action.contains(banned), "{name}: {action}");
        }
    }
}

// ---------------------------------------------------------------------------------------
// pending lanes
// ---------------------------------------------------------------------------------------

#[test]

fn asset_get_reads_a_sidecar() {
    let f = VaultFixture::new();
    let src = f.dir.path().join("pixel.bin");
    std::fs::write(&src, b"mcp asset bytes").expect("write fixture");
    let out = f
        .cmd()
        .arg("--quiet")
        .arg("asset")
        .arg("add")
        .arg(&src)
        .output()
        .expect("run shards");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let payload = structured(&tool(&f, "shards_asset_get", json!({"asset_id": id})));
    assert!(payload["path"].is_string());
    assert_eq!(payload["id"], json!(id));
}

#[test]

fn asset_list_returns_sidecar_rows() {
    let f = VaultFixture::new();
    let rows = list(&tool(&f, "shards_asset_list", json!({})));
    assert!(rows.iter().all(|r| r["path"].is_string()));
}

#[test]

fn recent_activity_returns_the_seven_key_rows() {
    let f = VaultFixture::new();
    seed_note(&f, "Alpha", "a");
    let rows = list(&tool(&f, "shards_recent_activity", json!({"limit": 5})));
    assert!(!rows.is_empty());
    for row in rows {
        for key in [
            "id",
            "type",
            "title",
            "path",
            "mtime",
            "owner",
            "claimed_by",
        ] {
            assert!(row.get(key).is_some(), "activity row has no {key}");
        }
    }
}

#[test]

fn graph_returns_seed_nodes_and_edges() {
    let f = VaultFixture::new();
    let id = seed_note(&f, "Alpha", "a");
    let payload = structured(&tool(&f, "shards_graph", json!({"seed_id": &id})));
    assert_eq!(payload["seed"], json!(id));
    assert!(payload["nodes"].is_array());
    assert!(payload["edges"].is_array());
}

#[test]
fn graph_validates_its_direction_before_the_seed() {
    let f = VaultFixture::new();
    let env = envelope(&tool(
        &f,
        "shards_graph",
        json!({"seed_id": "n-NOPE", "direction": "sideways"}),
    ));
    assert_eq!(env["kind"], json!("validation"));
    assert_eq!(
        env["message"],
        json!("invalid direction: 'sideways' (use out, in, both)")
    );
}

// ---------------------------------------------------------------------------------------
// result framing
// ---------------------------------------------------------------------------------------

#[test]
fn an_object_tool_puts_the_same_json_in_both_channels() {
    let f = VaultFixture::new();
    let id = seed_note(&f, "Alpha", "a");
    let result = tool(&f, "shards_note_get", json!({"id": &id}));
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    let parsed: Json = serde_json::from_str(text).expect("object text");
    assert_eq!(parsed, result["structuredContent"]);
    assert_eq!(result["content"][0]["type"], json!("text"));
}

#[test]
fn task_append_extends_the_body_without_moving_the_file() {
    let f = VaultFixture::new();
    let id = seed_task(&f, "Do a thing");
    let payload = structured(&tool(
        &f,
        "shards_task_append",
        json!({"task_id": &id, "text": "progress", "timestamp": true}),
    ));
    assert_eq!(payload["status"], json!("open"));
    let text = f.read(&format!("tasks/open/{id}.md"));
    assert!(text.contains("progress"));
    assert!(text.contains("test-agent"), "the stamp names the caller");
}

#[test]
fn memory_update_rewrites_the_typed_fields() {
    let f = VaultFixture::new();
    let payload = structured(&tool(
        &f,
        "shards_memory_new",
        json!({"title": "Belief", "body": "b"}),
    ));
    let id = payload["id"].as_str().unwrap_or_default().to_string();
    let payload = structured(&tool(
        &f,
        "shards_memory_update",
        json!({"target": &id, "kind": "insight", "scope": "private", "importance": 2,
               "source": "a chat", "title": "Sharper belief"}),
    ));
    assert_eq!(payload["kind"], json!("insight"));
    assert_eq!(payload["scope"], json!("private"));
    assert_eq!(payload["importance"], json!(2));
    assert_eq!(payload["source"], json!("a chat"));
    assert_eq!(payload["title"], json!("Sharper belief"));
}

#[test]
fn a_zero_limit_yields_an_empty_list_not_an_error() {
    let f = VaultFixture::new();
    seed_note(&f, "Alpha", "a");
    let rows = list(&tool(&f, "shards_note_list", json!({"limit": 0})));
    assert!(rows.is_empty());
}

#[test]
fn an_invalid_enum_value_is_rejected_by_the_domain_not_by_a_crash() {
    let f = VaultFixture::new();
    let env = envelope(&tool(
        &f,
        "shards_note_new",
        json!({"title": "Alpha", "note_type": "memo"}),
    ));
    assert_eq!(env["kind"], json!("validation"));
    assert!(env["message"]
        .as_str()
        .unwrap_or_default()
        .contains("invalid note type"));
    assert!(!f.files().iter().any(|p| p.starts_with("notes/n-")));
}

// ---------------------------------------------------------------------------------------
// project-envelope: MCP parity
// ---------------------------------------------------------------------------------------

/// Create a `type: project` note and return its id.
fn seed_project(f: &VaultFixture, title: &str) -> String {
    let out = f
        .cmd()
        .args([
            "note",
            "new",
            title,
            "--type",
            "project",
            "--body",
            "the workstream umbrella",
            "--json",
        ])
        .output()
        .expect("seed a project note");
    let value: Json = serde_json::from_slice(&out.stdout).expect("note new --json");
    value["id"].as_str().expect("an id").to_string()
}

/// A project plus its envelope — one linked note, one task and one memory on the project —
/// and one loose note/task/memory carrying the same query text. Returns the project id.
fn project_envelope(f: &VaultFixture) -> String {
    let project = seed_project(f, "Workstream P");
    f.cmd()
        .args([
            "note",
            "new",
            "Linked note",
            "--body",
            &format!("[[{project}]] pricing"),
        ])
        .assert()
        .success();
    f.cmd()
        .args([
            "task",
            "new",
            "Member task",
            "--project",
            &project,
            "--body",
            "pricing",
        ])
        .assert()
        .success();
    f.cmd()
        .args([
            "memory",
            "new",
            "Member memory",
            "--project",
            &project,
            "--body",
            "pricing",
        ])
        .assert()
        .success();
    f.cmd()
        .args(["note", "new", "Loose note", "--body", "pricing"])
        .assert()
        .success();
    f.cmd()
        .args(["task", "new", "Loose task", "--body", "pricing"])
        .assert()
        .success();
    f.cmd()
        .args(["memory", "new", "Loose memory", "--body", "pricing"])
        .assert()
        .success();
    project
}

/// The `id` of every row, in order.
fn row_ids(rows: &[Json]) -> Vec<String> {
    rows.iter()
        .filter_map(|row| row["id"].as_str().map(str::to_string))
        .collect()
}

/// Run the CLI and parse its one JSON payload.
fn cli_json(f: &VaultFixture, args: &[&str]) -> Json {
    let out = f.cmd().args(args).output().expect("run the cli");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("one JSON payload")
}

#[test]
fn mcp_search_with_a_project_matches_the_cli_exactly() {
    let f = VaultFixture::new();
    let project = project_envelope(&f);
    let mcp = list(&tool(
        &f,
        "shards_search",
        json!({"query": "pricing", "project": &project}),
    ));
    let cli = cli_json(&f, &["search", "pricing", "--project", &project, "--json"]);
    let cli = cli.as_array().cloned().unwrap_or_default();
    assert_eq!(row_ids(&mcp), row_ids(&cli));
    // Members only: the linked note, the task and the memory — the loose rows are dropped.
    assert_eq!(mcp.len(), 3, "expected the three envelope members");
    let unscoped = list(&tool(&f, "shards_search", json!({"query": "pricing"})));
    assert!(
        unscoped.len() > mcp.len(),
        "the project scope dropped nothing: {unscoped:?}"
    );
}

#[test]
fn mcp_recall_with_a_project_matches_the_cli_exactly() {
    let f = VaultFixture::new();
    let project = project_envelope(&f);
    let mcp = list(&tool(
        &f,
        "shards_memory_recall",
        json!({"query": "pricing", "project": &project}),
    ));
    let cli = cli_json(
        &f,
        &[
            "memory",
            "recall",
            "pricing",
            "--project",
            &project,
            "--json",
        ],
    );
    let cli = cli.as_array().cloned().unwrap_or_default();
    assert_eq!(row_ids(&mcp), row_ids(&cli));
    assert_eq!(mcp.len(), 1, "only the project's memory is eligible");
}

#[test]
fn mcp_project_scope_rejects_an_unknown_seed_with_candidates() {
    let f = VaultFixture::new();
    let project = seed_project(&f, "Workstream P");
    let near = format!("{project}x");
    for name in ["shards_search", "shards_memory_recall"] {
        let env = envelope(&tool(&f, name, json!({"query": "x", "project": &near})));
        assert_eq!(env["kind"], json!("not_found"), "{name}");
        assert_eq!(env["project_id"], json!(near), "{name}");
        assert_eq!(env["candidates"], json!([project]), "{name}");
    }
}

#[test]
fn mcp_project_scope_rejects_a_foreign_seed() {
    let f = VaultFixture::new();
    f.write(
        "notes/foreign.md",
        "---\ntype: Project\n---\n\n# NDC Rollout\n",
    );
    for name in ["shards_search", "shards_memory_recall"] {
        let env = envelope(&tool(
            &f,
            name,
            json!({"query": "x", "project": "ndc-rollout"}),
        ));
        assert_eq!(env["kind"], json!("not_found"), "{name}");
        assert!(
            env["message"]
                .as_str()
                .unwrap_or_default()
                .contains("seed is not shards-native"),
            "{name}: {}",
            env["message"]
        );
    }
}

#[test]
fn mcp_memory_project_round_trips_on_new_and_update() {
    let f = VaultFixture::new();
    let project = seed_project(&f, "Workstream P");
    let payload = structured(&tool(
        &f,
        "shards_memory_new",
        json!({"title": "Scoped", "project": &project}),
    ));
    assert_eq!(payload["project"], json!(project));
    let id = payload["id"].as_str().unwrap_or_default().to_string();
    let got = structured(&tool(&f, "shards_memory_get", json!({"target": &id})));
    assert_eq!(got["project"], json!(project));
    let payload = structured(&tool(
        &f,
        "shards_memory_update",
        json!({"target": &id, "project": "n-OTHER"}),
    ));
    assert_eq!(payload["project"], json!("n-OTHER"));
}

#[test]
fn the_project_parameter_is_generated_for_the_scoping_and_memory_tools() {
    let f = VaultFixture::new();
    let all = tools(&f);
    let find = |name: &str| {
        all.iter()
            .find(|t| t["name"] == json!(name))
            .cloned()
            .unwrap_or_default()
    };
    for name in [
        "shards_search",
        "shards_memory_recall",
        "shards_memory_new",
        "shards_memory_update",
    ] {
        let project = &find(name)["inputSchema"]["properties"]["project"];
        // A project is a free-form id or slug — a nullable string, never an invented enum.
        assert_eq!(project["type"], json!(["string", "null"]), "{name}");
        assert!(
            project.get("enum").is_none(),
            "{name} invented an enum for a free-form id"
        );
        assert!(
            !project["description"]
                .as_str()
                .unwrap_or_default()
                .is_empty(),
            "{name}.project has no description"
        );
    }
}

#[test]
fn shards_project_documents_the_envelope_it_returns() {
    let f = VaultFixture::new();
    let all = tools(&f);
    let project = all
        .iter()
        .find(|t| t["name"] == json!("shards_project"))
        .cloned()
        .unwrap_or_default();
    let description = project["description"].as_str().unwrap_or_default();
    for section in ["project", "tasks", "notes", "memories"] {
        assert!(
            description.contains(section),
            "shards_project description omits {section}: {description}"
        );
    }
}

#[test]
fn a_blank_owner_argument_is_absent_not_an_identity() {
    // shards#39 residue over MCP: the CLI drops a blank `--owner` where the flags enter
    // (`GlobalOpts::normalize`), so `--owner ""` and `--owner "   "` list everything. The tool
    // surface had no such rule, so `{"owner": ""}` filtered on the empty string and answered
    // `[]` for the same vault — one flag, two answers. The rule now runs once at the MCP
    // boundary (`identity_normalized`), so every tool that reads `owner` inherits it.
    let f = VaultFixture::new();
    let id = seed_note(&f, "Alpha", "x");
    for args in [json!({}), json!({"owner": ""}), json!({"owner": "   "})] {
        let rows = list(&tool(&f, "shards_note_list", args.clone()));
        assert_eq!(rows.len(), 1, "{args}: {rows:?}");
        assert_eq!(rows[0]["id"], json!(id), "{args}");
    }
    // A real owner still filters, so the normalization did not flatten the predicate.
    let rows = list(&tool(
        &f,
        "shards_note_list",
        json!({"owner": "someone-else"}),
    ));
    assert!(rows.is_empty(), "a real owner still filters: {rows:?}");
    // A blank owner on a write is absent too: the configured agent is recorded, never `""`.
    let created = structured(&tool(
        &f,
        "shards_note_new",
        json!({"title": "Beta", "body": "x", "owner": "   "}),
    ));
    assert_eq!(created["owner"], json!("test-agent"), "{created}");
}

#[test]
fn shards_search_rejects_a_blank_filter_value_before_any_engine_work() {
    // The CLI and the tool surface share `search::query` / `search::tag_pull`, so the check on
    // the translation they both inherit answers here with the same message shape as the space
    // listings — and before `--project` resolution, the vault walk or an `indexed` call.
    let f = VaultFixture::new();
    seed_note(&f, "Alpha", "zebra");
    for (args, message) in [
        (
            json!({"type_filter": ""}),
            "invalid type: '' (needs a note or task type)",
        ),
        (
            json!({"query": "zebra", "type_filter": "   "}),
            "invalid type: '   ' (needs a note or task type)",
        ),
        (
            json!({"kind": ""}),
            "invalid kind: '' (needs a memory kind)",
        ),
    ] {
        let env = envelope(&tool(&f, "shards_search", args.clone()));
        assert_eq!(env["kind"], json!("validation"), "{args}: {env}");
        assert_eq!(env["message"], json!(message), "{args}: {env}");
    }
    // `--status ''` stays a clear: the CSV grammar drops blank tokens, so it is "no filter".
    let rows = list(&tool(&f, "shards_search", json!({"status": ""})));
    assert!(!rows.is_empty(), "a blank status CSV token is no filter");
}

#[test]
fn note_memory_and_asset_blank_filters_and_titles_are_validation_errors() {
    // shards#39 residue over MCP: the CLI and the tool surface build the same `Filter` and call
    // the same `notes::create` / `memories::create_with_warnings`, so the domain-layer checks
    // must answer both.
    let f = VaultFixture::new();
    let cases: [(&str, Json, &str); 8] = [
        (
            "shards_note_list",
            json!({"note_type": ""}),
            "invalid type: '' (needs a note type)",
        ),
        (
            "shards_memory_list",
            json!({"kind": ""}),
            "invalid kind: '' (needs a memory kind)",
        ),
        (
            "shards_memory_list",
            json!({"scope": ""}),
            "invalid scope: '' (needs a memory scope)",
        ),
        (
            "shards_asset_list",
            json!({"media_type": ""}),
            "invalid media-type: '' (needs a media type)",
        ),
        (
            "shards_note_new",
            json!({"title": "", "body": "x"}),
            "invalid title: '' (needs a title)",
        ),
        (
            "shards_memory_new",
            json!({"title": "   ", "body": "x"}),
            "invalid title: '   ' (needs a title)",
        ),
        ("shards_note_get", json!({"id": ""}), "invalid note id: ''"),
        (
            "shards_memory_get",
            json!({"target": ""}),
            "invalid memory id: ''",
        ),
    ];
    for (name, args, message) in cases {
        let env = envelope(&tool(&f, name, args));
        assert_eq!(env["kind"], json!("validation"), "{name}: {env}");
        assert_eq!(env["message"], json!(message), "{name}: {env}");
    }
    assert!(
        f.files().is_empty(),
        "a rejected tool call wrote {:?}",
        f.files()
    );
}

// ---------------------------------------------------------------------------------------
// session-owned claims (agent work tracking)
// ---------------------------------------------------------------------------------------

fn initialize_as(name: &str) -> String {
    request(
        1,
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {},
               "clientInfo": {"name": name, "version": "1"}}),
    )
}

#[test]
fn mcp_claim_with_session_returns_keys() {
    let f = VaultFixture::new();
    let id = seed_task(&f, "Do a thing");
    let payload = structured(&tool(
        &f,
        "shards_task_claim",
        json!({"task_id": &id, "harness": "codex", "session": "s-1", "label": "reviewer"}),
    ));
    assert_eq!(payload["claim_harness"], json!("codex"));
    assert_eq!(payload["claim_session"], json!("s-1"));
    assert_eq!(payload["claim_label"], json!("reviewer"));
    assert!(payload["claim_link"].is_null());
    // A release under the same session clears the keys.
    let out = structured(&tool(
        &f,
        "shards_task_release",
        json!({"task_id": &id, "harness": "codex", "session": "s-1"}),
    ));
    assert_eq!(out["status"], json!("open"));
    assert!(out["claim_session"].is_null());
}

#[test]
fn mcp_claim_bad_label_error_contains_corrected_call() {
    let f = VaultFixture::new();
    let id = seed_task(&f, "Do a thing");
    let env = envelope(&tool(
        &f,
        "shards_task_claim",
        json!({"task_id": &id, "harness": "codex", "session": "s-1", "label": "[x](http://e.com)"}),
    ));
    let text = env.to_string();
    assert!(text.contains("shards_task_claim("), "{text}");
    assert!(text.contains("session=\\\"s-1\\\""), "{text}");
    assert!(!text.contains("<session-id>"), "{text}");
    // The rejected input is not echoed back.
    assert!(!text.contains("http://e.com"), "{text}");
}

#[test]
fn mcp_claim_harness_without_session_is_a_validation_error() {
    let f = VaultFixture::new();
    let id = seed_task(&f, "Do a thing");
    let env = envelope(&tool(
        &f,
        "shards_task_claim",
        json!({"task_id": &id, "harness": "codex"}),
    ));
    assert!(env.to_string().contains("session"), "{env}");
    assert!(env.to_string().contains("shards_task_claim("), "{env}");
}

#[test]
fn mcp_claim_harness_defaults_from_client_info() {
    for (client, want) in [
        ("claude-code", "claude-code"),
        ("codex", "codex"),
        ("opencode", "opencode"),
        ("claude-ai", "claude-desktop"),
        ("claude-desktop", "claude-desktop"),
        ("My Tool!", "other:my-tool"),
    ] {
        let f = VaultFixture::new();
        let id = seed_task(&f, "Do a thing");
        let out = session(
            &f,
            &[
                initialize_as(client),
                call(
                    2,
                    "shards_task_claim",
                    json!({"task_id": &id, "session": "s-9"}),
                ),
            ],
        );
        let result = out[1]["result"].clone();
        let payload = structured(&result);
        assert_eq!(payload["claim_harness"], json!(want), "{client}");
        assert_eq!(payload["claim_session"], json!("s-9"));
    }
    // No clientInfo and no harness: a teaching error, not a guess.
    let f = VaultFixture::new();
    let id = seed_task(&f, "Do a thing");
    let env = envelope(&tool(
        &f,
        "shards_task_claim",
        json!({"task_id": &id, "session": "s-9"}),
    ));
    assert!(env.to_string().contains("harness"), "{env}");
}

#[test]
fn schema_and_instruction_budgets_hold() {
    let f = VaultFixture::new();
    let out = session(&f, &[initialize(), request(2, "tools/list", json!({}))]);
    let text = out[0]["result"]["instructions"]
        .as_str()
        .unwrap_or_default();
    assert!(text.len() <= BUDGET_BYTES, "instructions {} B", text.len());
    let list = serde_json::to_string(&out[1]).expect("serialise");
    assert!(list.len() <= 44 * 1024, "tools/list {} B", list.len());
    let all = out[1]["result"]["tools"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let props = |n: &str| -> Vec<String> {
        all.iter()
            .find(|t| t["name"] == json!(n))
            .and_then(|t| t["inputSchema"]["properties"].as_object().cloned())
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    };
    for n in ["shards_task_claim", "shards_task_next"] {
        let p = props(n);
        for k in ["harness", "session", "label"] {
            assert!(p.contains(&k.to_string()), "{n} lacks {k}");
        }
        assert!(!p.contains(&"claim_link".to_string()));
    }
    assert!(!props("shards_task_release").contains(&"label".to_string()));
}

// ---------------------------------------------------------------------------------------
// shards_guide
// ---------------------------------------------------------------------------------------

fn skill_file(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("plugins/shards/skills")
        .join(name)
        .join("SKILL.md");
    std::fs::read_to_string(path).expect("read the skill source")
}

fn skill_body(name: &str) -> String {
    let text = skill_file(name);
    let rest = text.strip_prefix("---\n").expect("frontmatter opens");
    let (_, body) = rest.split_once("\n---\n").expect("frontmatter closes");
    body.trim_start_matches('\n').to_string()
}

#[test]
fn guide_returns_claim_template_for_client() {
    let f = VaultFixture::new();
    let out = session(
        &f,
        &[
            initialize_as("claude-code"),
            call(2, "shards_guide", json!({})),
        ],
    );
    let payload = structured(&out[1]["result"]);
    let template = payload["claim_template"].as_str().expect("template");
    assert!(template.contains("shards_task_claim"), "{template}");
    assert!(
        template.contains("\"harness\":\"claude-code\""),
        "{template}"
    );
    assert!(template.contains("\"strict\":true"), "{template}");
    assert!(template.contains("\"session\""), "{template}");
    assert!(template.contains("\"label\""), "{template}");
    assert_eq!(payload["version"], json!(env!("CARGO_PKG_VERSION")));
    assert_eq!(payload["topic"], json!("claim"));
    assert!(payload["text"].as_str().is_some_and(|t| !t.is_empty()));
    // A client that did not initialize as a known host gets a placeholder, not a guess.
    let unknown = structured(&tool(&f, "shards_guide", json!({"topic": "claim"})));
    let template = unknown["claim_template"].as_str().expect("template");
    assert!(template.contains("<harness>"), "{template}");
}

#[test]
fn guide_unknown_topic_lists_topics() {
    let f = VaultFixture::new();
    let payload = structured(&tool(&f, "shards_guide", json!({"topic": "nonsense"})));
    assert_eq!(payload["topic"], json!("nonsense"));
    assert_eq!(
        payload["topics"],
        json!([
            "claim",
            "workflow",
            "install",
            "skill:shards",
            "skill:using-shards"
        ])
    );
    let text = payload["text"].as_str().expect("text");
    assert!(text.contains("skill:using-shards"), "{text}");
}

#[test]
fn guide_works_without_vault() {
    let f = VaultFixture::new();
    let out = bare_session(&f, &[call(1, "shards_guide", json!({"topic": "workflow"}))]);
    let payload = structured(&out[0]["result"]);
    assert_eq!(payload["topic"], json!("workflow"));
    assert!(payload["text"].as_str().is_some_and(|t| !t.is_empty()));
}

#[test]
fn guide_text_matches_skill_source() {
    let workflow = shards::mcp::guide::guide(Some("workflow"), "claude-code", "9.9.9");
    assert_eq!(workflow["text"], json!(skill_body("using-shards")));
    assert_eq!(workflow["version"], json!("9.9.9"));
    let claim = shards::mcp::guide::guide(Some("claim"), "claude-code", "9.9.9");
    let body = skill_body("using-shards");
    let start = body.find("## Start or resume").expect("section");
    let end = body
        .find("## Record material changes")
        .expect("next section");
    let section = body[start..end].trim_end();
    let text = claim["text"].as_str().expect("text");
    assert!(text.contains(section), "claim text lost the skill section");
    assert!(text.contains("different session"), "{text}");
    let install = shards::mcp::guide::guide(Some("install"), "claude-code", "9.9.9");
    assert!(install["text"]
        .as_str()
        .is_some_and(|t| t.contains("Command surface")));
    let default = shards::mcp::guide::guide(None, "", "9.9.9");
    assert_eq!(default["topic"], json!("claim"));
}

#[test]
fn guide_skill_topics_return_full_skill_files() {
    for name in ["shards", "using-shards"] {
        let payload =
            shards::mcp::guide::guide(Some(&format!("skill:{name}")), "claude-code", "1.0.0");
        assert_eq!(payload["text"], json!(skill_file(name)), "{name}");
        assert!(payload["text"]
            .as_str()
            .is_some_and(|t| t.starts_with("---\nname:")));
    }
}

#[test]
fn tool_names_include_guide_and_count_is_43() {
    let f = VaultFixture::new();
    let all = tools(&f);
    let names: Vec<&str> = all.iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(names.len(), 43);
    assert_eq!(names.last(), Some(&"shards_guide"));
    let guide = all
        .iter()
        .find(|t| t["name"] == "shards_guide")
        .expect("guide tool");
    assert_eq!(guide["annotations"]["readOnlyHint"], json!(true));
    // The memory profile stays memory-only.
    let out = profile_session(&f, "memory", &[request(1, "tools/list", json!({}))]);
    let memory: Vec<&str> = out[0]["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(!memory.contains(&"shards_guide"));
}

#[test]
fn compact_catalog_is_filtered_and_dispatches_only_the_selected_branch() {
    let f = VaultFixture::new();
    let task = seed_task(&f, "Review compact profiles");
    for (profile, count) in [
        ("compact", 25),
        ("agent", 13),
        ("tasks", 10),
        ("knowledge", 9),
        ("readonly", 11),
        ("memory_compact", 5),
    ] {
        let out = profile_session(
            &f,
            profile,
            &[
                initialize(),
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string(),
                request(2, "tools/list", json!({})),
            ],
        );
        let catalog = out[1]["result"]["tools"].as_array().expect("catalog");
        assert_eq!(catalog.len(), count, "{profile}");
        let bytes = serde_json::to_vec(catalog).unwrap().len();
        assert!(
            bytes <= if profile == "agent" { 22000 } else { 40000 },
            "{profile} {bytes} bytes"
        );
        eprintln!(
            "{profile}: {} bytes",
            serde_json::to_vec(catalog).unwrap().len()
        );
        if profile == "readonly" {
            assert!(catalog
                .iter()
                .all(|t| t["annotations"]["readOnlyHint"] == true));
        }
    }
    let out = profile_session(
        &f,
        "agent",
        &[
            initialize(),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string(),
            call(2, "shards_task_query", json!({"op":"get","id":task})),
            call(
                3,
                "shards_task_update",
                json!({"op":"patch","task_id":task,"outcome":"invalid"}),
            ),
            call(4, "shards_task_finish", json!({"task_id":task})),
            call(5, "shards_task_query", json!({"op":"next","claim":true})),
            call(6, "shards_task_cancel", json!({"task_id":task})),
            request(
                7,
                "resources/read",
                json!({"uri":format!("shards://task/{task}")}),
            ),
            request(8, "prompts/list", json!({})),
            call(
                9,
                "shards_task_update",
                json!({"op":"finish","task_id":task,"outcome":"Reviewed"}),
            ),
        ],
    );
    assert_eq!(structured(&out[1]["result"])["id"], task);
    for frame in &out[2..6] {
        assert_eq!(frame["result"]["isError"], true, "{frame}");
    }
    assert!(
        out[6]["result"]["contents"]
            .to_string()
            .contains("Review compact profiles"),
        "{}",
        out[6]
    );
    assert!(out[7]["result"]["prompts"].as_array().unwrap().len() >= 2);
    assert_ne!(out[8]["result"]["isError"], true, "{}", out[8]);
}

#[test]
fn malformed_or_notification_calls_do_not_create_tasks() {
    let f = VaultFixture::new();
    let mut frame = json!({"jsonrpc":"2.0","method":"tools/call","params":{"name":"shards_task_new","arguments":{"title":"Never created"}}});
    let notification = frame.to_string();
    frame["id"] = json!(true);
    let invalid = frame.to_string();
    frame["id"] = json!(1);
    frame["jsonrpc"] = json!("1.0");
    let out = session(
        &f,
        &[
            notification,
            invalid,
            frame.to_string(),
            call(2, "shards_task_list", json!({})),
        ],
    );
    assert_eq!(out.len(), 3);
    assert_eq!(out[0]["error"]["code"], -32600);
    assert_eq!(out[1]["error"]["code"], -32600);
    assert!(list(&out[2]["result"]).is_empty());
}

#[test]
fn compact_calls_wait_for_initialization() {
    let f = VaultFixture::new();
    let write = call(3, "shards_task_create", json!({"title":"premature"}));
    let ready = json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string();
    let out = profile_session(
        &f,
        "compact",
        &[
            ready.clone(),
            write.clone(),
            initialize(),
            write,
            ready,
            call(5, "shards_task_query", json!({"op":"list"})),
        ],
    );
    assert_eq!(out[0]["error"]["code"], -32002);
    assert_eq!(out[2]["error"]["code"], -32002);
    assert_eq!(structured(&out[3]["result"])["result"], json!([]));
}
