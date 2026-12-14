//! The gateway executes every admitted call in the vault's resident core: over the core's
//! loopback listener, under the persistent network token, carrying the grant's principal. The
//! core enforces that principal itself and admits it only on that listener under that token.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use chrono::Utc;
use serde_json::{json, Value};
use shards::core_client::{
    encode_actor, vault_digest, CoreClient, CoreClientError, PRINCIPAL_HEADER, PROTOCOL,
};
use shards::mcp::{remote::Principal, remote::RemoteMember, ToolProfile};
use shards_gateway::{
    config::LoadedGatewayConfig,
    grants::{issue_connector, issue_grant, GrantRegistry, Member, MemberKind},
    http,
};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tower::ServiceExt;

mod support;

struct Gateway {
    _dir: tempfile::TempDir,
    root: PathBuf,
    vault: PathBuf,
    core: PathBuf,
    config: LoadedGatewayConfig,
    connector: String,
}

impl Gateway {
    /// A vault declaring `bot` and `other`, both agents, with no core started yet.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        let vault = root.join("vault");
        fs::create_dir(&vault).unwrap();
        let core = root.join("core.toml");
        fs::write(
            &core,
            format!(
                "[core]\nvault_path = {:?}\n[tasks]\ncollections = [\"bot\", \"other\"]\n",
                vault.to_str().unwrap()
            ),
        )
        .unwrap();
        let registry = root.join("grants.json");
        let member = |id: &str| Member {
            id: id.into(),
            kind: MemberKind::Agent,
            sponsor: None,
        };
        fs::write(
            &registry,
            serde_json::to_vec(&GrantRegistry {
                schema_version: 1,
                vault_id: "fixture".into(),
                members: vec![member("bot"), member("other")],
                grants: vec![],
                connectors: vec![],
            })
            .unwrap(),
        )
        .unwrap();
        fs::set_permissions(&registry, fs::Permissions::from_mode(0o600)).unwrap();
        let path = root.join("gateway.toml");
        fs::write(&path, format!("vault_id = \"fixture\"\nvault_path = {:?}\ncore_config = {:?}\nexternal_origin = \"https://gateway.example.ts.net\"\ngrants_file = {:?}\n",vault.to_str().unwrap(),core.to_str().unwrap(),registry.to_str().unwrap())).unwrap();
        let config = LoadedGatewayConfig::load(&path).unwrap();
        let connector = issue_connector(&config, "c", "2099-01-01T00:00:00Z").unwrap();
        Self {
            _dir: dir,
            root,
            vault,
            core,
            config,
            connector,
        }
    }

    fn grant(&self, id: &str, scopes: &[&str]) -> String {
        let scopes = scopes.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        issue_grant(&self.config, id, "bot", &scopes, "2099-01-01T00:00:00Z").unwrap()
    }

    fn app(&self) -> Router {
        http::router(self.config.clone()).unwrap()
    }

    async fn call(&self, client: &str, tool: &str, args: Value) -> (StatusCode, Value) {
        let body = json!({"v":1,"request_id":"01234567-89ab-cdef-0123-456789abcdef","vault_id":"fixture",
            "deadline_ms":Utc::now().timestamp_millis()+10_000,"tool":tool,"arguments":args});
        let request = Request::builder()
            .method("POST")
            .uri("/v1/call")
            .header("host", "gateway.example.ts.net")
            .header("content-type", "application/json")
            .header("x-shards-connector", &self.connector)
            .header("authorization", format!("Bearer {client}"))
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = self.app().oneshot(request).await.unwrap();
        let status = response.status();
        let raw = to_bytes(response.into_body(), 32 * 1024 * 1024)
            .await
            .unwrap();
        (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
    }

    fn start_core(&self) -> support::Core {
        support::Core::start(&self.root, &self.core, &self.vault)
    }

    /// An unrestricted local client on the core's own socket, acting as `actor`.
    fn local(&self, tool: &str, args: Value, actor: &str) -> Value {
        CoreClient::new(&self.vault)
            .unwrap()
            .call_mcp(tool, &args, Some(actor), ToolProfile::All, None)
            .unwrap()
            .value
    }

    fn principal(&self, actor: &str, scopes: &[&str], members: &[&str]) -> Principal {
        let members = members
            .iter()
            .map(|id| RemoteMember {
                id: (*id).into(),
                kind: "agent".into(),
                sponsor: None,
            })
            .collect::<Vec<_>>();
        let scopes = scopes.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        Principal::new(actor, &scopes, &members).unwrap()
    }

    fn loopback(&self, core: &support::Core, token: String) -> CoreClient {
        CoreClient::loopback(
            "127.0.0.1",
            core.port(),
            Some(token),
            PathBuf::new(),
            vault_digest(&self.vault).unwrap(),
        )
    }
}

fn mcp_text(value: &Value) -> Value {
    serde_json::from_str(value["mcp_result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[tokio::test]
async fn an_allowed_read_is_served_by_the_resident_core() {
    let g = Gateway::new();
    let mut core = g.start_core();
    let created = g.local("shards_task_new", json!({"title":"seeded in core"}), "bot");
    let id = created["id"].as_str().unwrap().to_string();
    let client = g.grant("g", &["tasks:write"]);

    let (status, got) = g.call(&client, "shards_task_get", json!({"id": id})).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(
        got["mcp_result"]["structuredContent"]["title"], "seeded in core",
        "{got}"
    );
    let (status, new) = g
        .call(
            &client,
            "shards_task_new",
            json!({"title":"through the hop"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{new}");
    let hop_id = new["mcp_result"]["structuredContent"]["id"]
        .as_str()
        .unwrap();
    // The core ran the write as the grant's actor and serves it to its other clients.
    let local = g.local("shards_task_get", json!({"id": hop_id}), "other");
    assert_eq!(local["owner"], "bot", "{local}");

    // With the core gone the gateway has nothing to run the call in: no in-process fallback.
    core.stop();
    let (status, down) = g.call(&client, "shards_task_get", json!({"id": id})).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{down}");
    assert_eq!(down["error"]["kind"], "unavailable");
    assert_eq!(down["error"]["execution"], "not_started");
}

/// A loopback listener standing in for the core: it answers health for `vault` and `config`,
/// counts every call, and drops each call's connection without a reply.
struct Stub {
    calls: Arc<AtomicUsize>,
    connections: Arc<AtomicUsize>,
    state: PathBuf,
}

impl Stub {
    fn start(vault: &Path, config: &Path) -> Stub {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let vault = fs::canonicalize(vault).unwrap();
        support::plant_network_token(&vault);
        let state = support::state_dir(&vault);
        fs::write(
            state.join("core.json"),
            json!({"pid": std::process::id(), "version": shards::VERSION, "protocol": PROTOCOL,
                "socket": null, "listener": format!("http://127.0.0.1:{port}"),
                "started_at": "2026-01-01T00:00:00Z", "vault": vault, "in_flight": 0})
            .to_string(),
        )
        .unwrap();
        let health = json!({"status":"ok","version":shards::VERSION,"protocol":PROTOCOL,
            "vault":vault_digest(&vault).unwrap(),"pid":std::process::id(),"idle_exit_in":0,
            "config_path":fs::canonicalize(config).unwrap()})
        .to_string();
        let (calls, connections) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (seen, opened) = (calls.clone(), connections.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                opened.fetch_add(1, Ordering::SeqCst);
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    if header.trim().is_empty() {
                        break;
                    }
                    if let Some((k, v)) = header.split_once(':') {
                        if k.eq_ignore_ascii_case("content-length") {
                            length = v.trim().parse().unwrap();
                        }
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                if line.starts_with("GET /api/health") {
                    let _ = stream.write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{health}",
                            health.len()
                        )
                        .as_bytes(),
                    );
                } else {
                    seen.fetch_add(1, Ordering::SeqCst);
                    // The call was received, so it may have run; its reply is lost.
                }
            }
        });
        Stub {
            calls,
            connections,
            state,
        }
    }
}

impl Drop for Stub {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.state);
    }
}

#[tokio::test]
async fn a_disallowed_tool_is_refused_before_it_reaches_the_core() {
    let g = Gateway::new();
    let stub = Stub::start(&g.vault, &g.core);
    let client = g.grant("g", &["tasks:read"]);
    for (tool, args) in [
        ("shards_task_new", json!({"title":"must not exist"})),
        ("shards_note_list", json!({})),
        ("host_task_delete", json!({})),
    ] {
        let (status, refused) = g.call(&client, tool, args).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{tool}: {refused}");
        assert_eq!(refused["error"]["kind"], "forbidden", "{tool}");
        assert_eq!(refused["error"]["execution"], "not_started", "{tool}");
    }
    assert_eq!(
        stub.connections.load(Ordering::SeqCst),
        0,
        "a refused tool never opens a connection to the core"
    );
}

#[tokio::test]
async fn a_mutation_whose_reply_is_lost_is_outcome_unknown_and_never_retried() {
    let g = Gateway::new();
    let stub = Stub::start(&g.vault, &g.core);
    let client = g.grant("g", &["tasks:write"]);
    let (status, lost) = g
        .call(&client, "shards_task_new", json!({"title":"maybe landed"}))
        .await;
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT, "{lost}");
    assert_eq!(lost["error"]["kind"], "outcome_unknown", "{lost}");
    assert_eq!(lost["error"]["execution"], "unknown", "{lost}");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        stub.calls.load(Ordering::SeqCst),
        1,
        "the call was sent exactly once"
    );
}

#[tokio::test]
async fn the_core_refuses_another_members_scratch_and_private_memory() {
    let g = Gateway::new();
    let core = g.start_core();
    g.local(
        "shards_scratch_set",
        json!({"name":"plan","body":"other's secret plan","agent":"other"}),
        "other",
    );
    let memory = g.local(
        "shards_memory_new",
        json!({"title":"other's private belief","scope":"private"}),
        "other",
    );
    let memory_id = memory["id"].as_str().unwrap().to_string();
    let client = g.grant("g", &["scratch:read", "memories:read"]);

    // Through the gateway: the grant admits the tools, and the core refuses the records.
    let (status, scratch) = g
        .call(
            &client,
            "shards_scratch_get",
            json!({"name":"plan","agent":"other"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{scratch}");
    assert_eq!(scratch["mcp_result"]["isError"], true, "{scratch}");
    assert_eq!(mcp_text(&scratch)["message"], "remote access denied");
    let (_, private) = g
        .call(&client, "shards_memory_get", json!({"target": memory_id}))
        .await;
    assert_eq!(private["mcp_result"]["isError"], true, "{private}");
    assert!(!private.to_string().contains("private belief"), "{private}");

    // The refusal is the core's own: the same principal sent straight to the core is refused,
    // while the network bearer without a principal reads the record.
    let principal = g.principal("bot", &["scratch:read", "memories:read"], &["bot", "other"]);
    let direct = g.loopback(&core, core.token.clone());
    let args = json!({"name":"plan","agent":"other"});
    match direct.call_as_principal("shards_scratch_get", &args, "bot", &principal.to_wire()) {
        Err(CoreClientError::Refused {
            status: 422,
            envelope,
            ..
        }) => assert_eq!(envelope["message"], "remote access denied"),
        other => panic!("the core must refuse the principal: {other:?}"),
    }
    let open = direct
        .call_mcp(
            "shards_scratch_get",
            &args,
            Some("bot"),
            ToolProfile::All,
            None,
        )
        .unwrap();
    assert!(open.value.to_string().contains("other's secret plan"));
}

/// One raw request carrying a principal header; answers the status.
fn raw<S: Read + Write>(mut stream: S, token: &str, vault: &str, extra: &str) -> u16 {
    let body = r#"{}"#;
    let request = format!(
        "POST /api/call/shards_task_list HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n\
         x-shards-client: 1\r\nx-shards-protocol: {PROTOCOL}\r\nx-shards-version: {}\r\n\
         x-shards-vault: {vault}\r\nx-shards-token: {token}\r\nx-shards-mcp-profile: all\r\n\
         content-type: application/json\r\ncontent-length: {}\r\n{extra}\r\n{body}",
        shards::VERSION,
        body.len()
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply.split_whitespace().nth(1).unwrap().parse().unwrap()
}

#[tokio::test]
async fn a_principal_is_admitted_only_on_the_listener_under_the_network_token() {
    let g = Gateway::new();
    let core = g.start_core();
    let vault = vault_digest(&g.vault).unwrap();
    let wire = |p: &Principal| encode_actor(&p.to_wire());
    let bot = g.principal("bot", &["tasks:read"], &["bot", "other"]);
    let header = |p: &Principal, actor: &str| {
        format!(
            "{PRINCIPAL_HEADER}: {}\r\nx-shards-actor: {actor}\r\n",
            wire(p)
        )
    };
    let tcp = || TcpStream::connect(("127.0.0.1", core.port())).unwrap();
    let state = support::state_dir(&g.vault);
    let launch = fs::read_to_string(state.join("core.http-token")).unwrap();
    let socket_token = fs::read_to_string(
        CoreClient::new(&g.vault)
            .unwrap()
            .endpoint()
            .with_extension("token"),
    )
    .unwrap();

    assert_eq!(raw(tcp(), &core.token, &vault, &header(&bot, "bot")), 200);
    // The same principal under the launch token, or over the Unix socket, is refused.
    assert_eq!(raw(tcp(), launch.trim(), &vault, &header(&bot, "bot")), 403);
    let unix = UnixStream::connect(core.socket()).unwrap();
    assert_eq!(
        raw(unix, socket_token.trim(), &vault, &header(&bot, "bot")),
        403
    );
    // An actor that differs from the principal's, or none at all, is refused.
    assert_eq!(raw(tcp(), &core.token, &vault, &header(&bot, "other")), 403);
    let bare = format!("{PRINCIPAL_HEADER}: {}\r\n", wire(&bot));
    assert_eq!(raw(tcp(), &core.token, &vault, &bare), 403);
    // A member the core's own configuration does not declare is refused, never run unrestricted.
    let ghost = g.principal("bot", &["tasks:read"], &["bot", "ghost"]);
    assert_eq!(raw(tcp(), &core.token, &vault, &header(&ghost, "bot")), 403);
    // A malformed principal is refused.
    let junk = format!("{PRINCIPAL_HEADER}: %7Bnot-json\r\nx-shards-actor: bot\r\n");
    assert_eq!(raw(tcp(), &core.token, &vault, &junk), 403);
    // A UI session cannot carry one either.
    let ui = format!("{}x-shards-ui-session: forged\r\n", header(&bot, "bot"));
    assert_eq!(raw(tcp(), &core.token, &vault, &ui), 403);
}
