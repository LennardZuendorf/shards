//! The gateway's execution hop reaches the vault's resident core over its Unix socket and
//! carries the resolved principal there.
//!
//! This is its own test binary with a single test: it sets `HOME`, `XDG_RUNTIME_DIR` and
//! `SHARDS_CORE_BIN` for the whole process, so the core it spawns lives in a temp dir.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use chrono::Utc;
use serde_json::{json, Value};
use shards_gateway::{
    config::LoadedGatewayConfig,
    grants::{self, *},
    http,
};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};
use tower::ServiceExt;

/// `shards-host` in the target dir this test was built into, built once when absent.
fn host_bin() -> PathBuf {
    let target = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .expect("CARGO_TARGET_TMPDIR is <target-dir>/tmp")
        .to_path_buf();
    let profile = std::env::current_exe()
        .unwrap()
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .to_path_buf();
    let host = profile.join("shards-host");
    if !host.is_file() {
        let mut cmd = Command::new(env!("CARGO"));
        cmd.args([
            "build",
            "--locked",
            "-q",
            "-p",
            "shards-host",
            "--bin",
            "shards-host",
        ])
        .arg("--target-dir")
        .arg(&target)
        .current_dir(env!("CARGO_MANIFEST_DIR"));
        if profile.file_name().and_then(|n| n.to_str()) == Some("release") {
            cmd.arg("--release");
        }
        assert!(cmd.status().unwrap().success(), "build shards-host");
    }
    assert!(host.is_file(), "no shards-host at {}", host.display());
    host
}

async fn call(app: &Router, connector: &str, client: &str, tool: &str, args: Value) -> Value {
    let body = json!({"v":1,"request_id":"01234567-89ab-cdef-0123-456789abcdef","vault_id":"fixture",
        "deadline_ms":Utc::now().timestamp_millis()+10_000,"tool":tool,"arguments":args});
    let request = Request::builder()
        .method("POST")
        .uri("/v1/call")
        .header("host", "gateway.example.ts.net")
        .header("content-type", "application/json")
        .header("x-shards-connector", connector)
        .header("authorization", format!("Bearer {client}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let raw = to_bytes(response.into_body(), 32 * 1024 * 1024)
        .await
        .unwrap();
    let value: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    assert_eq!(status, StatusCode::OK, "{value}");
    value
}

fn manifests(runtime: &Path) -> Vec<Value> {
    fs::read_dir(runtime.join("shards"))
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| fs::read_to_string(e.path().join("core.json")).ok())
                .map(|text| serde_json::from_str(&text).unwrap())
                .collect()
        })
        .unwrap_or_default()
}

fn markdown(dir: &Path, out: &mut Vec<String>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            markdown(&path, out);
        } else if path.extension().is_some_and(|e| e == "md") {
            out.push(fs::read_to_string(path).unwrap());
        }
    }
}

#[tokio::test]
async fn the_hop_runs_in_the_resident_core_under_the_gateway_principal() {
    let host = host_bin();
    // A short root under /tmp: the core socket must fit `sun_path`.
    let dir = tempfile::Builder::new()
        .prefix("gw-")
        .tempdir_in("/tmp")
        .unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let (home, runtime, vault) = (root.join("h"), root.join("r"), root.join("v"));
    for d in [&home, &runtime, &vault] {
        fs::create_dir(d).unwrap();
    }
    std::env::set_var("HOME", &home);
    std::env::set_var("XDG_RUNTIME_DIR", &runtime);
    std::env::set_var("SHARDS_CORE", "auto");
    std::env::set_var("SHARDS_CORE_BIN", &host);
    for var in [
        "SHARDS_HOST_URL",
        "SHARDS_AGENT",
        "SHARDS_CONFIG_PATH",
        "SHARDS_VAULT",
    ] {
        std::env::remove_var(var);
    }

    let core = root.join("core.toml");
    fs::write(
        &core,
        format!(
            "[core]\nvault_path = {:?}\n[tasks]\ncollections = [\"bot\"]\n",
            vault.to_str().unwrap()
        ),
    )
    .unwrap();
    let registry = root.join("grants.json");
    fs::write(
        &registry,
        serde_json::to_vec(&GrantRegistry {
            schema_version: 1,
            vault_id: "fixture".into(),
            members: vec![Member {
                id: "bot".into(),
                kind: MemberKind::Agent,
                sponsor: None,
            }],
            grants: vec![],
            connectors: vec![],
        })
        .unwrap(),
    )
    .unwrap();
    fs::set_permissions(&registry, fs::Permissions::from_mode(0o600)).unwrap();
    let config_path = root.join("gateway.toml");
    fs::write(&config_path, format!("vault_id = \"fixture\"\nvault_path = {:?}\ncore_config = {:?}\nexternal_origin = \"https://gateway.example.ts.net\"\ngrants_file = {:?}\n",vault.to_str().unwrap(),core.to_str().unwrap(),registry.to_str().unwrap())).unwrap();
    let config = LoadedGatewayConfig::load(&config_path).unwrap();
    let client = issue_grant(
        &config,
        "g",
        "bot",
        &["tasks:write".to_string()],
        "2099-01-01T00:00:00Z",
    )
    .unwrap();
    let connector = issue_connector(&config, "c", "2099-01-01T00:00:00Z").unwrap();
    let _ = grants::validate(&config);
    let app = http::router(config).unwrap();
    assert!(manifests(&runtime).is_empty(), "cold state");

    // A write through the gateway: executed by a core this hop spawned, acting as the actor
    // the grant resolved.
    let created = call(
        &app,
        &connector,
        &client,
        "shards_task_new",
        json!({"title":"hop task"}),
    )
    .await;
    let result = &created["mcp_result"];
    assert!(result.get("isError").is_none(), "{created}");
    assert!(result["structuredContent"]["id"].is_string(), "{created}");
    let cores = manifests(&runtime);
    assert_eq!(cores.len(), 1, "the hop spawned exactly one core");
    let pid = cores[0]["pid"].as_u64().unwrap();
    let mut files = Vec::new();
    markdown(&vault, &mut files);
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(
        files[0].contains("owner: bot"),
        "the core honoured the gateway's actor: {}",
        files[0]
    );

    // The principal travelled: under it, health reports only the remote route.
    let health = call(&app, &connector, &client, "shards_health", json!({})).await;
    assert_eq!(
        health["mcp_result"]["structuredContent"],
        json!({"mode":"builtin"}),
        "{health}"
    );
    assert_eq!(
        manifests(&runtime)[0]["pid"].as_u64(),
        Some(pid),
        "the second call joined the same core"
    );

    let _ = Command::new(&host)
        .env("HOME", &home)
        .env("XDG_RUNTIME_DIR", &runtime)
        .arg("--shutdown")
        .arg("--config")
        .arg(&core)
        .status();
}
