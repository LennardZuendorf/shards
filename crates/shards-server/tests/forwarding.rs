#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use serde_json::{json, Value};
use shards::config::Config;
use shards::domain::{assets, scratch};
use shards::mcp::{errors, remote::Principal};
use shards::model::asset::AssetSidecar;
use shards_server::vault::{Faults, Point};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use support::{exchange, message, parsed, Raw, TestHub, SECRET};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

const REFERENCE: &str = "0123456789abcdef0123456789abcdef";
const LEASE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const NEXT_LEASE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn options(faults: Faults) -> support::Options {
    support::Options {
        faults,
        real_keys: true,
        ..support::Options::default()
    }
}

fn frame(method: &str, path: &str, key: &str, body: &Value) -> Vec<u8> {
    message(
        method,
        path,
        "hub",
        key,
        "content-type: application/json\r\naccept: application/json, text/event-stream\r\n",
        body.to_string().as_bytes(),
    )
}

async fn admin(hub: &TestHub, method: &str, path: &str, body: Value) -> Option<Value> {
    let path = format!("/admin/{path}");
    let reply = exchange(hub, &frame(method, &path, SECRET, &body)).await;
    assert!(reply.status < 300, "{}", support::text(&reply));
    (reply.status != 204).then(|| parsed(&reply))
}

struct Fixture {
    hub: TestHub,
    device: Value,
    agent: Value,
}

impl Fixture {
    async fn start(faults: Faults) -> Self {
        let hub = TestHub::start_with(options(faults)).await;
        admin(&hub, "PUT", "vault", json!({"owner":"me","timezone":"UTC"})).await;
        let agent = Self::issue_agent(&hub).await;
        let device = Self::issue_device(&hub).await;
        Self { hub, device, agent }
    }

    async fn issue_agent(hub: &TestHub) -> Value {
        admin(
            hub,
            "POST",
            "tokens",
            json!({"agent":"bot","spaces":["tasks","memories","scratch","assets","notes"],"allow":["notes:adopt"],"profile":"compact"}),
        )
        .await
        .unwrap()
    }

    async fn issue_device(hub: &TestHub) -> Value {
        admin(
            hub,
            "POST",
            "tokens",
            json!({"device":"laptop","forwarding":true}),
        )
        .await
        .unwrap()
    }

    async fn revoke(&self, key: &Value) {
        admin(
            &self.hub,
            "DELETE",
            &format!("tokens/{}", key["id"].as_str().unwrap()),
            Value::Null,
        )
        .await;
    }

    fn call_frame(&self, rpc: &Value) -> Vec<u8> {
        frame("POST", "/mcp", self.agent["token"].as_str().unwrap(), rpc)
    }

    async fn begin(&self, rpc: &Value) -> TcpStream {
        let mut connection = self.hub.connect().await;
        connection.write_all(&self.call_frame(rpc)).await.unwrap();
        connection
    }

    async fn call(&self, rpc: &Value) -> Raw {
        exchange(&self.hub, &self.call_frame(rpc)).await
    }

    async fn forward(&self, lease: &str, op: &str, ticket: &Value, result: Value) -> Raw {
        exchange(
            &self.hub,
            &frame(
                "POST",
                "/sync/forward",
                self.device["token"].as_str().unwrap(),
                &json!({"lease":lease,"op":op,"id":ticket["id"],"result":result}),
            ),
        )
        .await
    }

    async fn poll(&self, lease: &str) -> Value {
        let reply = self.forward(lease, "poll", &Value::Null, Value::Null).await;
        assert_eq!(reply.status, 200, "{}", support::text(&reply));
        parsed(&reply)
    }

    async fn ticket(&self, lease: &str, tool: &str) -> Value {
        for _ in 0..100 {
            let ticket = self.poll(lease).await;
            if !ticket["id"].is_null() {
                assert_eq!(ticket["tool"], tool, "{ticket}");
                return ticket;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no forwarded request for {tool}");
    }

    async fn start_ticket(&self, lease: &str, ticket: &Value) {
        let reply = self.forward(lease, "start", ticket, Value::Null).await;
        assert_eq!(reply.status, 200, "{}", support::text(&reply));
        assert_eq!(parsed(&reply)["ok"], true);
    }

    async fn complete(&self, lease: &str, ticket: &Value, value: &Value) {
        let reply = self
            .forward(lease, "complete", ticket, errors::success(value, false))
            .await;
        assert_eq!(reply.status, 200, "{}", support::text(&reply));
        assert_eq!(parsed(&reply)["ok"], true);
    }

    async fn outcome(&self, rpc: &Value) -> Value {
        let mut rpc = rpc.clone();
        rpc["params"]["_meta"]["shards/outcome"] = true.into();
        call_payload(&parsed(&self.call(&rpc).await))
    }
}

fn rpc(tool: &str, arguments: Value, receipt: bool) -> Value {
    let mut call = json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":tool,"arguments":arguments}});
    if receipt {
        call["params"]["_meta"] = json!({"shards/requestId":REFERENCE});
    }
    call
}

fn call_payload(reply: &Value) -> Value {
    serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

async fn pending_payload(mut stream: TcpStream) -> Value {
    let reply = support::read_reply(&mut stream).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    call_payload(&serde_json::from_str(&reply.body).unwrap())
}

fn config(path: &Path) -> Config {
    let table = toml::from_str("[tasks]\ncollections = ['me', 'bot']\n").unwrap();
    shards::config::from_table(&table, Some(path)).unwrap()
}

fn principal(ticket: &Value) -> Principal {
    Principal::from_link(ticket["principal"].as_str().unwrap(), false).unwrap()
}

fn add_asset(dir: &Path) -> AssetSidecar {
    let source = dir.join("evidence.txt");
    std::fs::write(&source, "evidence").unwrap();
    assets::add(&config(dir), &source, assets::NewAsset::default())
        .unwrap()
        .asset
}

fn check_links(hub: &TestHub, local: &Path, asset: &AssetSidecar, parent: &str) -> (String, i64) {
    let doc_path = parent_path(hub, parent);
    let doc = shards::fm::read_doc(&doc_path).unwrap();
    assert_eq!(doc.body.matches(&format!("![[{}]]", asset.blob)).count(), 1);
    assert_eq!(
        doc.meta["related"].as_str_list().unwrap(),
        [asset.id.as_str()]
    );
    let local_asset = assets::get(&config(local), &asset.id).unwrap();
    assert_eq!(local_asset.item.related, [parent]);
    (
        std::fs::read_to_string(doc_path).unwrap(),
        parent_revision(hub, parent),
    )
}

fn parent_revision(hub: &TestHub, parent: &str) -> i64 {
    rusqlite::Connection::open(hub.database())
        .unwrap()
        .query_row("SELECT rev FROM records WHERE key=?1", [parent], |row| {
            row.get(0)
        })
        .unwrap()
}

fn parent_path(hub: &TestHub, parent: &str) -> PathBuf {
    let root = hub.database().parent().unwrap().join("vault");
    if parent.starts_with("m-") {
        root.join("memories").join(format!("{parent}.md"))
    } else {
        root.join("tasks/open").join(format!("{parent}.md"))
    }
}

#[tokio::test]
async fn hub_restart_fences_a_queued_ticket_and_fresh_admission_uses_a_new_ticket() {
    let mut f = Fixture::start(support::no_faults()).await;
    admin(
        &f.hub,
        "POST",
        "tokens",
        json!({"agent":"hub-only","spaces":["tasks"]}),
    )
    .await;
    let call = rpc(
        "shards_scratch_write",
        json!({"op":"set","name":"before","body":"queued"}),
        true,
    );
    assert_eq!(f.poll(LEASE).await, json!({}));
    let pending = f.begin(&call).await;
    let stale = f.ticket(LEASE, "shards_scratch_set").await;
    let linked = principal(&stale);
    assert_eq!(
        linked
            .members()
            .iter()
            .map(|member| member.id.as_str())
            .collect::<Vec<_>>(),
        ["me", "bot"]
    );
    assert_eq!(linked.members()[1].sponsor.as_deref(), Some("me"));

    f.hub.stop().await;
    let response = pending_payload(pending).await;
    assert_eq!(response["kind"], "vault_unavailable");
    assert_eq!(response["outcome"], "not_started");
    f.hub = f.hub.restart(options(support::no_faults())).await;
    assert_eq!(f.outcome(&call).await["outcome"], Value::Null);
    assert_eq!(f.poll(NEXT_LEASE).await, json!({}));
    let pending = f.begin(&call).await;
    let fresh = f.ticket(NEXT_LEASE, "shards_scratch_set").await;
    assert_ne!(fresh["id"], stale["id"]);
    let old = f.forward(LEASE, "start", &stale, Value::Null).await;
    let replay = f.forward(NEXT_LEASE, "start", &stale, Value::Null).await;
    assert_eq!((old.status, replay.status), (409, 409));
    f.start_ticket(NEXT_LEASE, &fresh).await;
    f.complete(NEXT_LEASE, &fresh, &json!({"name":"before"}))
        .await;
    assert_eq!(pending_payload(pending).await["name"], "before");
    assert_eq!(f.outcome(&call).await["outcome"], "completed");
}

#[tokio::test]
async fn an_expired_link_fences_admitted_mutations_and_reconnect_verifies_the_unknown_outcome() {
    let f = Fixture::start(support::no_faults()).await;
    let local = tempfile::tempdir().unwrap();
    let cfg = config(local.path());
    let call = rpc(
        "shards_scratch_write",
        json!({"op":"set","name":"state","body":"commit marker"}),
        true,
    );
    assert_eq!(f.poll(LEASE).await, json!({}));
    let pending = f.begin(&call).await;
    let stale = f.ticket(LEASE, "shards_scratch_set").await;
    f.start_ticket(LEASE, &stale).await;
    scratch::set(&cfg, "bot", "state", "commit marker").unwrap();

    // The local write landed, but the device goes away without reporting its result.
    tokio::time::sleep(Duration::from_millis(6200)).await;
    assert_eq!(f.poll(NEXT_LEASE).await, json!({}));
    let response = pending_payload(pending).await;
    assert_eq!(response["kind"], "outcome_unknown");
    assert_eq!(response["request_id"], REFERENCE);
    assert_eq!(f.outcome(&call).await["outcome"], "outcome_unknown");
    let retry = f.call(&call).await;
    assert_eq!(call_payload(&parsed(&retry))["kind"], "already_dispatched");
    assert_eq!(f.poll(NEXT_LEASE).await, json!({}));
    let read = rpc(
        "shards_scratch_query",
        json!({"op":"get","name":"state"}),
        false,
    );
    let pending = f.begin(&read).await;
    let ticket = f.ticket(NEXT_LEASE, "shards_scratch_get").await;
    f.start_ticket(NEXT_LEASE, &ticket).await;
    let saved = scratch::get(&cfg, "bot", "state").unwrap();
    f.complete(NEXT_LEASE, &ticket, &json!({"body":saved.body}))
        .await;
    assert_eq!(pending_payload(pending).await["body"], "commit marker");
}

#[tokio::test]
async fn agent_revocation_between_poll_and_start_fences_the_old_ticket() {
    let f = Fixture::start(support::no_faults()).await;
    let call = rpc(
        "shards_scratch_write",
        json!({"op":"set","name":"state","body":"denied"}),
        true,
    );
    assert_eq!(f.poll(LEASE).await, json!({}));
    let pending = f.begin(&call).await;
    let stale = f.ticket(LEASE, "shards_scratch_set").await;
    f.revoke(&f.agent).await;
    assert_eq!(pending_payload(pending).await["outcome"], "not_started");
    assert_eq!(
        f.forward(LEASE, "start", &stale, Value::Null).await.status,
        409
    );
    assert_eq!(f.poll(LEASE).await, json!({}));
    assert_eq!(f.call(&call).await.status, 401);
    let rows: i64 = rusqlite::Connection::open(f.hub.database())
        .unwrap()
        .query_row("SELECT count(*) FROM forward_verdicts", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(rows, 0);
}

#[derive(Clone, Copy, Debug)]
enum Disconnect {
    Reserved,
    BeforeParentCommit,
    ParentCommitUnknown,
    BeforeFinalize,
    AgentRevoked,
    Finalized,
    Completed,
}

#[tokio::test]
async fn split_attachment_recovers_each_durable_phase_with_exactly_one_embed_and_both_links() {
    for point in [
        Disconnect::Reserved,
        Disconnect::BeforeParentCommit,
        Disconnect::ParentCommitUnknown,
        Disconnect::BeforeFinalize,
        Disconnect::AgentRevoked,
        Disconnect::Finalized,
        Disconnect::Completed,
    ] {
        check_attachment_recovery(point).await;
    }
}

async fn check_attachment_recovery(point: Disconnect) {
    let arm_fault = Arc::new(AtomicBool::new(false));
    let armed = arm_fault.clone();
    let faults: Faults = Arc::new(move |step| {
        let fail_here = match point {
            Disconnect::BeforeParentCommit => matches!(step, Point::BeforeCommit),
            Disconnect::ParentCommitUnknown => matches!(step, Point::Committed | Point::Reread),
            _ => false,
        };
        if fail_here && armed.load(Ordering::SeqCst) {
            Err(io::Error::other("injected parent commit interruption"))
        } else {
            Ok(())
        }
    });
    let mut f = Fixture::start(faults).await;
    let local = tempfile::tempdir().unwrap();
    let asset = add_asset(local.path());
    let create = match point {
        Disconnect::Reserved | Disconnect::BeforeFinalize | Disconnect::Completed => {
            rpc("shards_task_create", json!({"title":"Attach once"}), false)
        }
        _ => rpc(
            "shards_memory_write",
            json!({"op":"create","title":"Attach once","scope":"private","body":"## Evidence"}),
            false,
        ),
    };
    let parent = call_payload(&parsed(&f.call(&create).await))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let call = rpc(
        "shards_asset_attach",
        json!({"asset_id":asset.id,"target":parent,"section":"Evidence"}),
        true,
    );
    assert_eq!(f.poll(LEASE).await, json!({}));
    let pending = f.begin(&call).await;
    let reserve = f.ticket(LEASE, "shards_internal_asset_reserve").await;
    assert_eq!(reserve["arguments"]["operation_id"], REFERENCE);
    f.start_ticket(LEASE, &reserve).await;
    let reservation = assets::reserve_link(
        &config(local.path()),
        &principal(&reserve),
        &reserve["arguments"],
    )
    .unwrap();

    let mut stale = reserve.clone();
    if !matches!(point, Disconnect::Reserved) {
        arm_fault.store(true, Ordering::SeqCst);
        f.complete(LEASE, &reserve, &reservation).await;
        arm_fault.store(false, Ordering::SeqCst);
    }
    if matches!(
        point,
        Disconnect::BeforeFinalize
            | Disconnect::AgentRevoked
            | Disconnect::Finalized
            | Disconnect::Completed
    ) {
        stale = f.ticket(LEASE, "shards_internal_asset_finalize").await;
        assert_eq!(stale["arguments"]["operation_id"], REFERENCE);
        if matches!(point, Disconnect::Finalized | Disconnect::Completed) {
            f.start_ticket(LEASE, &stale).await;
            let linked = assets::finalize_link(
                &config(local.path()),
                &principal(&stale),
                &stale["arguments"],
            )
            .unwrap();
            if matches!(point, Disconnect::Completed) {
                f.complete(LEASE, &stale, &linked).await;
            }
        }
    }
    if matches!(point, Disconnect::AgentRevoked) {
        f.revoke(&f.agent).await;
        assert_eq!(
            f.forward(LEASE, "start", &stale, Value::Null).await.status,
            409
        );
    }
    if matches!(
        point,
        Disconnect::Reserved | Disconnect::BeforeFinalize | Disconnect::Finalized
    ) {
        f.revoke(&f.device).await;
        let op = if matches!(point, Disconnect::BeforeFinalize) {
            "start"
        } else {
            "complete"
        };
        assert_eq!(f.forward(LEASE, op, &stale, Value::Null).await.status, 401);
        f.device = Fixture::issue_device(&f.hub).await;
    }

    if matches!(point, Disconnect::Completed) {
        // The MCP client loses its connection without reading the committed result.
        drop(pending);
        assert_eq!(f.outcome(&call).await["outcome"], "completed");
    } else {
        f.hub.stop().await;
        let result = pending_payload(pending).await;
        let kind = if matches!(
            point,
            Disconnect::BeforeFinalize | Disconnect::AgentRevoked | Disconnect::Finalized
        ) {
            "partial_attachment"
        } else {
            "outcome_unknown"
        };
        assert_eq!(result["kind"], kind, "{point:?} {result}");
        assert_eq!(result["request_id"], REFERENCE, "{point:?}");
    }

    f.hub = f.hub.restart(options(support::no_faults())).await;
    assert_eq!(f.poll(NEXT_LEASE).await, json!({}));
    assert_eq!(
        f.forward(NEXT_LEASE, "start", &stale, Value::Null)
            .await
            .status,
        409
    );
    let expected = match point {
        Disconnect::Reserved | Disconnect::BeforeParentCommit => "reserve_started",
        Disconnect::Completed => "completed",
        _ => "parent_committed",
    };
    if matches!(point, Disconnect::AgentRevoked) {
        assert_eq!(f.call(&call).await.status, 401);
        let durable: String = rusqlite::Connection::open(f.hub.database())
            .unwrap()
            .query_row(
                "SELECT status FROM forward_verdicts WHERE agent=?1 AND reference=?2",
                (f.agent["id"].as_str().unwrap(), REFERENCE),
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(durable, expected);
        f.agent = Fixture::issue_agent(&f.hub).await;
        assert_eq!(f.outcome(&call).await["outcome"], Value::Null);
        let mut repair = call.clone();
        repair["params"]["_meta"]["shards/reconcile"] = true.into();
        assert_eq!(parsed(&f.call(&repair).await)["result"]["isError"], true);
        assert_eq!(f.poll(NEXT_LEASE).await, json!({}));
        let parent_doc = shards::fm::read_doc(&parent_path(&f.hub, &parent)).unwrap();
        assert_eq!(
            parent_doc
                .body
                .matches(&format!("![[{}]]", asset.blob))
                .count(),
            1
        );
        assert_eq!(
            parent_doc.meta["related"].as_str_list().unwrap(),
            [asset.id.as_str()]
        );
        assert!(assets::get(&config(local.path()), &asset.id)
            .unwrap()
            .item
            .related
            .is_empty());
        return;
    }
    assert_eq!(f.outcome(&call).await["outcome"], expected, "{point:?}");
    assert_eq!(
        call_payload(&parsed(&f.call(&call).await))["kind"],
        "already_dispatched"
    );
    assert_eq!(f.poll(NEXT_LEASE).await, json!({}));
    let path = parent_path(&f.hub, &parent);
    let before = (
        std::fs::read_to_string(&path).unwrap(),
        parent_revision(&f.hub, &parent),
    );
    assert_eq!(
        before.0.contains(&format!("![[{}]]", asset.blob)),
        expected != "reserve_started"
    );
    let mut repair = call.clone();
    repair["params"]["_meta"]["shards/reconcile"] = true.into();
    if expected != "completed" {
        let pending = f.begin(&repair).await;
        let ticket = f.ticket(NEXT_LEASE, "shards_internal_asset_reserve").await;
        assert_eq!(ticket["arguments"]["reconcile"], true);
        f.start_ticket(NEXT_LEASE, &ticket).await;
        // The surviving device returns the original reservation, even when the finalized
        // sidecar already contains the new link and therefore has a different revision.
        f.complete(NEXT_LEASE, &ticket, &reservation).await;
        let ticket = f.ticket(NEXT_LEASE, "shards_internal_asset_finalize").await;
        assert_eq!(ticket["arguments"]["operation_id"], REFERENCE);
        assert_eq!(ticket["arguments"]["revision"], reservation["revision"]);
        f.start_ticket(NEXT_LEASE, &ticket).await;
        let linked = assets::finalize_link(
            &config(local.path()),
            &principal(&ticket),
            &ticket["arguments"],
        )
        .unwrap();
        f.complete(NEXT_LEASE, &ticket, &linked).await;
        assert_eq!(pending_payload(pending).await["linked"], true);
    }
    let snapshot = check_links(&f.hub, local.path(), &asset, &parent);
    if expected != "reserve_started" {
        assert_eq!(snapshot, before, "{point:?}");
    }
    assert_eq!(f.outcome(&call).await["outcome"], "completed");
    assert_eq!(
        call_payload(&parsed(&f.call(&repair).await))["kind"],
        "already_dispatched"
    );
    assert_eq!(f.poll(NEXT_LEASE).await, json!({}));
    assert_eq!(check_links(&f.hub, local.path(), &asset, &parent), snapshot);
}

#[tokio::test]
async fn adoption_remembers_only_the_confirmed_prefix_across_a_hub_restart() {
    let mut f = Fixture::start(support::no_faults()).await;
    let call = rpc(
        "shards_note_adopt",
        json!({"paths":["one.md","two.md"]}),
        true,
    );
    assert_eq!(f.poll(LEASE).await, json!({}));
    let pending = f.begin(&call).await;
    let ticket = f.ticket(LEASE, "shards_note_adopt").await;
    f.start_ticket(LEASE, &ticket).await;
    for (count, expected) in [(2, 409), (1, 200), (1, 409)] {
        let progress = frame(
            "POST",
            "/sync/forward",
            f.device["token"].as_str().unwrap(),
            &json!({"lease":LEASE,"id":ticket["id"],"op":"adopted","committed_count":count}),
        );
        assert_eq!(exchange(&f.hub, &progress).await.status, expected);
    }
    f.hub.stop().await;
    assert_eq!(pending_payload(pending).await["kind"], "outcome_unknown");
    f.hub = f.hub.restart(options(support::no_faults())).await;
    let verdict = f.outcome(&call).await;
    assert_eq!(
        verdict,
        json!({"outcome":"outcome_unknown","request_id":REFERENCE,"committed_count":1})
    );
    assert_eq!(
        call_payload(&parsed(&f.call(&call).await))["kind"],
        "already_dispatched"
    );
}

#[tokio::test]
async fn hub_creation_receipt_survives_restart_and_refuses_duplicate_or_changed_requests() {
    let mut f = Fixture::start(support::no_faults()).await;
    let call = rpc("shards_task_create", json!({"title":"Exactly once"}), true);
    let response = call_payload(&parsed(&f.call(&call).await));
    assert!(response["id"].is_string(), "{response}");
    f.hub.stop().await;
    f.hub = f.hub.restart(options(support::no_faults())).await;
    assert_eq!(f.outcome(&call).await["outcome"], "completed");
    assert_eq!(
        call_payload(&parsed(&f.call(&call).await))["kind"],
        "already_dispatched"
    );
    let changed = rpc("shards_task_create", json!({"title":"Other"}), true);
    assert_eq!(parsed(&f.call(&changed).await)["result"]["isError"], true);
    let list = rpc("shards_task_query", json!({"op":"list"}), false);
    let tasks = call_payload(&parsed(&f.call(&list).await));
    assert_eq!(tasks.as_array().unwrap().len(), 1);
    assert_eq!(tasks[0]["id"], response["id"]);
}

#[tokio::test]
async fn revocation_during_split_search_withholds_the_hub_snapshot() {
    let f = Fixture::start(support::no_faults()).await;
    let create = rpc("shards_task_create", json!({"title":"Zanzibar"}), false);
    assert!(call_payload(&parsed(&f.call(&create).await))["id"].is_string());
    assert_eq!(f.poll(LEASE).await, json!({}));
    let search = rpc("shards_search", json!({"query":"Zanzibar"}), false);
    let pending = f.begin(&search).await;
    f.ticket(LEASE, "shards_search").await;
    f.revoke(&f.agent).await;
    let result = pending_payload(pending).await;
    assert_eq!(result["kind"], "grant_changed", "{result}");
    assert!(!result.to_string().contains("Zanzibar"));
}

#[tokio::test]
async fn note_attachment_negotiates_finalization_before_admission() {
    let f = Fixture::start(support::no_faults()).await;
    let call = rpc(
        "shards_asset_attach",
        json!({"asset_id":"a-123456789abc","target":"n-project"}),
        true,
    );
    assert_eq!(f.poll(LEASE).await, json!({}));
    let pending = f.begin(&call).await;
    let modern = frame(
        "POST",
        "/sync/forward",
        f.device["token"].as_str().unwrap(),
        &json!({"op":"poll","lease":LEASE,"note_finalize":true}),
    );
    let mut ticket = Value::Null;
    for _ in 0..100 {
        ticket = parsed(&exchange(&f.hub, &modern).await);
        if ticket["id"].is_string() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(ticket["tool"], "shards_asset_attach");
    assert_eq!(f.poll(LEASE).await, json!({}));
    let ack = f.forward(LEASE, "start", &ticket, Value::Null).await;
    assert_eq!(parsed(&ack)["note_finalize"], true);
    f.revoke(&f.agent).await;
    assert_eq!(
        f.forward(LEASE, "note_finalize", &ticket, Value::Null)
            .await
            .status,
        409
    );
    assert_eq!(pending_payload(pending).await["kind"], "outcome_unknown");
}
