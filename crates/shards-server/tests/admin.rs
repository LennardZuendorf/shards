#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use shards_server::hub::Kind;
use shards_server::keys;
use support::{Options, Reply, TestHub, SECRET};

const DAY_MS: i64 = 86_400_000;

async fn start() -> TestHub {
    TestHub::start_with(Options {
        real_keys: true,
        ..Options::default()
    })
    .await
}

async fn admin(hub: &TestHub, method: &str, path: &str, body: Value) -> Reply {
    let body = if body.is_null() && method != "POST" && method != "PUT" {
        String::new()
    } else {
        body.to_string()
    };
    let path = format!("/admin/{path}");
    hub.request(method, &path, Some(SECRET), body.as_bytes())
        .await
}

fn parsed(reply: &Reply) -> Value {
    serde_json::from_str(&reply.body).unwrap()
}

fn error(reply: &Reply) -> (u16, String) {
    let message = parsed(reply)["error"].as_str().unwrap().to_string();
    (reply.status, message)
}

async fn configure(hub: &TestHub) {
    let body = json!({"owner": "me", "timezone": "Europe/Berlin"});
    let reply = admin(hub, "PUT", "vault", body).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
}

async fn issue(hub: &TestHub, body: Value) -> Value {
    let reply = admin(hub, "POST", "tokens", body).await;
    assert_eq!(reply.status, 201, "{}", reply.body);
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    parsed(&reply)
}

async fn tokens(hub: &TestHub) -> Vec<Value> {
    let reply = admin(hub, "GET", "tokens", Value::Null).await;
    assert_eq!(reply.status, 200);
    parsed(&reply).as_array().unwrap().clone()
}

/// The status a key gets on a route. A route nothing serves yet answers 404 once the key passed.
/// What `/mcp` answers a good key here: the request names no content type it accepts.
const PAST_THE_KEY: u16 = 406;

async fn status(hub: &TestHub, path: &str, token: &str) -> u16 {
    hub.request("POST", path, Some(token), b"{}").await.status
}

fn now_ms() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    since.as_millis() as i64
}

#[test]
fn a_new_token_is_refused_with_the_reason() {
    let name = "agent must be a short name such as claude-cloud";
    let device = "device must be a short name such as laptop";
    let days = "days must be 1 to 3650, or null for no expiry";
    let spaces = "spaces must be a non-empty list of tasks, memories, notes, scratch or assets";
    let long = "a".repeat(65);
    for (body, message) in [
        (Value::Null, name),
        (json!({}), name),
        (json!({"agent": ""}), name),
        (json!({"agent": 1}), name),
        (json!({"agent": "-x"}), name),
        (json!({"agent": "a b"}), name),
        (json!({"agent": "Grüße"}), name),
        (json!({ "agent": long }), name),
        (json!({"device": ""}), device),
        (json!({"agent": "x", "scope": 1}), "unknown field: scope"),
        (
            json!({"device": "laptop", "agent": "x"}),
            "unknown field: agent",
        ),
        (
            json!({"device": "laptop", "spaces": ["tasks"]}),
            "unknown field: spaces",
        ),
        (
            json!({"device": "laptop", "access": "read"}),
            "unknown field: access",
        ),
        (
            json!({"device": "Shards-Hub"}),
            "shards-hub is the hub's own name; choose another device name",
        ),
        (
            json!({"agent": "x", "spaces": ["tasks", "unknown"]}),
            spaces,
        ),
        (json!({"agent": "x", "spaces": []}), spaces),
        (json!({"agent": "x", "spaces": null}), spaces),
        (json!({"agent": "x", "spaces": "tasks"}), spaces),
        (
            json!({"agent": "x", "access": "admin"}),
            "access must be read or write",
        ),
        (json!({"agent": "x", "days": 0}), days),
        (json!({"agent": "x", "days": 3651}), days),
        (json!({"agent": "x", "days": 1.5}), days),
        (json!({"agent": "x", "days": "1"}), days),
        (json!({"device": "x", "days": 0}), days),
    ] {
        let refused = keys::parse_new_token(&body, 0).map(|_| ());
        assert_eq!(refused, Err(message.to_string()), "{body}");
    }
}

#[test]
fn a_new_token_gets_its_scopes_and_expiry() {
    let agent = keys::parse_new_token(&json!({"agent": "claude"}), 5).unwrap();
    assert_eq!((agent.kind, agent.name.as_str()), (Kind::Agent, "claude"));
    assert_eq!(agent.scopes, ["tasks:write"]);
    assert_eq!(agent.expires, Some(5 + 90 * DAY_MS));
    let body = json!({"agent": "a", "spaces": ["tasks", "tasks"], "access": "read", "days": null});
    let reader = keys::parse_new_token(&body, 5).unwrap();
    assert_eq!(reader.scopes, ["tasks:read"]);
    assert_eq!(reader.expires, None);
    let device = keys::parse_new_token(&json!({"device": "laptop", "days": 1}), 5).unwrap();
    assert_eq!((device.kind, device.scopes.len()), (Kind::Device, 0));
    assert_eq!(device.expires, Some(5 + DAY_MS));
    let linked = keys::parse_new_token(&json!({"device":"laptop","forwarding":true}), 5).unwrap();
    assert_eq!(linked.scopes, ["replica:forward"]);
    let note = keys::parse_new_token(
        &json!({"agent":"researcher","spaces":["notes"],"profile":"knowledge"}),
        5,
    )
    .unwrap();
    assert_eq!(note.scopes, ["notes:write"]);
    assert_eq!(note.profile.unwrap().name(), "knowledge");
    for body in [
        json!({"agent":"researcher","profile":"unknown"}),
        json!({"agent":"researcher","profile":"memory"}),
        json!({"device":"laptop","profile":"compact"}),
        json!({"device":"laptop","forwarding":"true"}),
    ] {
        assert!(keys::parse_new_token(&body, 5).is_err(), "{body}");
    }
}

#[test]
fn secrets_are_32_random_bytes() {
    let (one, two) = (keys::new_secret(), keys::new_secret());
    assert_ne!(one, two);
    for secret in [one, two] {
        let rest = secret.strip_prefix("shards_").unwrap();
        assert_eq!(rest.len(), 43);
        let url_safe = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        assert!(rest.chars().all(url_safe));
    }
}

#[tokio::test]
async fn keys_need_an_owner_and_a_time_zone_the_core_accepts() {
    let hub = start().await;
    assert_eq!(admin(&hub, "GET", "vault", Value::Null).await.body, "null");
    let early = admin(&hub, "POST", "tokens", json!({"agent": "claude"})).await;
    let first = "set the owner and timezone with PUT /admin/vault first";
    assert_eq!(error(&early), (409, first.into()));
    for body in [
        Value::Null,
        json!({"owner": "me"}),
        json!({"owner": 1, "timezone": "UTC"}),
    ] {
        let reply = admin(&hub, "PUT", "vault", body).await;
        assert_eq!(
            error(&reply),
            (400, "owner and timezone are required".into())
        );
    }
    for body in [
        json!({"owner": "me", "timezone": "Mars/Base"}),
        json!({"owner": "", "timezone": "UTC"}),
    ] {
        let reply = admin(&hub, "PUT", "vault", body.clone()).await;
        assert_eq!(reply.status, 400, "{body}");
    }
    assert_eq!(admin(&hub, "GET", "vault", Value::Null).await.body, "null");
    configure(&hub).await;
    let stored = admin(&hub, "GET", "vault", Value::Null).await;
    let expected = r#"{"owner":"me","timezone":"Europe/Berlin","members":[]}"#;
    assert_eq!(stored.body, expected);
}

#[tokio::test]
async fn members_are_checked_and_kept_when_not_sent() {
    let hub = start().await;
    configure(&hub).await;
    issue(&hub, json!({"agent": "claude"})).await;
    let members = json!(["anna", "me", "claude", "codex"]);
    let body = json!({"owner": "me", "timezone": "Europe/Berlin", "members": members});
    assert_eq!(admin(&hub, "PUT", "vault", body).await.status, 200);
    let body = json!({"owner": "me", "timezone": "UTC"});
    assert_eq!(admin(&hub, "PUT", "vault", body).await.status, 200);
    let stored = parsed(&admin(&hub, "GET", "vault", Value::Null).await);
    assert_eq!(stored["members"], members);

    let many: Vec<String> = (0..101).map(|i| format!("m{i}")).collect();
    let list = "members must be a list of at most 100 names";
    for bad in [
        json!(many),
        json!(vec![""; 101]),
        json!([1]),
        json!("anna"),
        Value::Null,
        json!(["a".repeat(65)]),
    ] {
        let body = json!({"owner": "me", "timezone": "UTC", "members": bad});
        let reply = admin(&hub, "PUT", "vault", body).await;
        assert_eq!(error(&reply), (400, list.into()), "{bad}");
    }
    for bad in [json!(["Claude"]), json!(["Anna", "anna"]), json!([""])] {
        let body = json!({"owner": "me", "timezone": "UTC", "members": bad});
        let reply = admin(&hub, "PUT", "vault", body).await;
        assert_eq!(reply.status, 400, "{bad}");
    }
    let stored = parsed(&admin(&hub, "GET", "vault", Value::Null).await);
    assert_eq!(stored["members"], members, "a refusal stores nothing");

    issue(&hub, json!({"agent": "codex"})).await;
    let unusable = "this agent name is not usable: it matches the owner or another agent";
    for name in ["Anna", "me", "Claude"] {
        let reply = admin(&hub, "POST", "tokens", json!({ "agent": name })).await;
        assert_eq!(error(&reply), (400, unusable.into()), "{name}");
    }
    assert_eq!(tokens(&hub).await.len(), 2);
}

#[tokio::test]
async fn the_owner_cannot_change_once_an_agent_has_a_key() {
    let hub = start().await;
    configure(&hub).await;
    let other = json!({"owner": "other", "timezone": "UTC"});
    assert_eq!(admin(&hub, "PUT", "vault", other.clone()).await.status, 200);
    configure(&hub).await;
    issue(&hub, json!({"agent": "claude"})).await;
    let reply = admin(&hub, "PUT", "vault", other).await;
    let fixed = "the owner cannot change once tokens exist";
    assert_eq!(error(&reply), (409, fixed.into()));
}

#[tokio::test]
async fn unsupported_spaces_store_no_key() {
    let hub = start().await;
    configure(&hub).await;
    for spaces in [
        json!(["projects"]),
        json!(["tasks", "unknown"]),
        json!(["scratch", ""]),
        json!(["assets", true]),
    ] {
        let body = json!({"agent": "x", "spaces": spaces});
        let reply = admin(&hub, "POST", "tokens", body).await;
        assert_eq!(
            error(&reply),
            (
                400,
                "spaces must be a non-empty list of tasks, memories, notes, scratch or assets"
                    .into()
            )
        );
    }
    assert!(tokens(&hub).await.is_empty());
}

#[tokio::test]
async fn a_secret_is_shown_once_and_only_its_hash_is_stored() {
    let hub = start().await;
    configure(&hub).await;
    let made = issue(&hub, json!({"agent": "claude"})).await;
    let secret = made["token"].as_str().unwrap();
    assert!(secret.starts_with("shards_") && secret.len() == 50);
    assert_eq!(made["agent"], "claude");
    assert_eq!(made["scopes"], json!(["tasks:write"]));
    let created = made["created"].as_i64().unwrap();
    let expires = made["expires"].as_i64().unwrap();
    assert_eq!(expires - created, 90 * DAY_MS);
    assert!((expires - now_ms() - 90 * DAY_MS).abs() < 60_000);
    let laptop = issue(&hub, json!({"device": "laptop", "days": null})).await;
    assert_eq!(
        (&laptop["device"], &laptop["expires"]),
        (&json!("laptop"), &Value::Null)
    );

    let listed = tokens(&hub).await;
    let keys_of = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    let fields = ["id", "agent", "scopes", "created", "expires", "revoked"];
    assert_eq!(keys_of(&listed[0]), fields);
    assert_eq!(listed[1]["device"], "laptop");
    assert_eq!(listed[0]["id"], made["id"]);
    assert_eq!(listed[0]["created"], made["created"]);

    let c = rusqlite::Connection::open(hub.database()).unwrap();
    let stored: String = c
        .query_row("SELECT hash FROM tokens WHERE kind = 'agent'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let digest: String = Sha256::digest(secret)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(stored, digest);
    let file = std::fs::read(hub.database()).unwrap();
    assert!(!file.windows(secret.len()).any(|w| w == secret.as_bytes()));

    let find = |token: &str, kind, now| keys::lookup(&c, token, kind, now).unwrap();
    let found = find(secret, Kind::Agent, now_ms()).unwrap();
    assert_eq!(
        (found.name.as_str(), found.id.as_str()),
        ("claude", made["id"].as_str().unwrap())
    );
    assert!(find(secret, Kind::Agent, expires - 1).is_some());
    assert!(find(secret, Kind::Agent, expires).is_none());
    let forever = laptop["token"].as_str().unwrap();
    assert!(find(forever, Kind::Device, i64::MAX).is_some());
}

#[tokio::test]
async fn a_key_of_one_kind_opens_nothing_else() {
    let hub = start().await;
    configure(&hub).await;
    let agent = issue(&hub, json!({"agent": "claude"})).await;
    let device = issue(&hub, json!({"device": "laptop"})).await;
    let (agent, device) = (
        agent["token"].as_str().unwrap(),
        device["token"].as_str().unwrap(),
    );
    assert_eq!(status(&hub, "/mcp", agent).await, PAST_THE_KEY);
    assert_eq!(status(&hub, "/sync", device).await, 400);
    assert_eq!(status(&hub, "/mcp", device).await, 401);
    assert_eq!(status(&hub, "/sync", agent).await, 401);
    assert_eq!(status(&hub, "/sync/restore", agent).await, 401);
    for token in [agent, device] {
        let reply = hub.request("GET", "/admin/tokens", Some(token), b"").await;
        assert_eq!(reply.status, 401);
    }
}

#[tokio::test]
async fn a_revoked_key_is_refused_on_its_next_call() {
    let hub = start().await;
    configure(&hub).await;
    let made = issue(&hub, json!({"agent": "claude"})).await;
    let (id, token) = (
        made["id"].as_str().unwrap(),
        made["token"].as_str().unwrap(),
    );
    assert!(id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    assert_eq!(status(&hub, "/mcp", token).await, PAST_THE_KEY);
    let path = format!("tokens/{id}");
    let gone = admin(&hub, "DELETE", &path, Value::Null).await;
    assert_eq!((gone.status, gone.body.as_str()), (204, ""));
    assert_eq!(status(&hub, "/mcp", token).await, 401);
    let again = admin(&hub, "DELETE", &path, Value::Null).await;
    assert_eq!(error(&again), (404, "no active token has this id".into()));
    assert!(tokens(&hub).await[0]["revoked"].is_i64());
}

#[tokio::test]
async fn the_301st_call_in_a_minute_is_refused() {
    let hub = start().await;
    configure(&hub).await;
    let one = issue(&hub, json!({"agent": "claude"})).await;
    let two = issue(&hub, json!({"device": "laptop"})).await;
    let (one, two) = (
        one["token"].as_str().unwrap(),
        two["token"].as_str().unwrap(),
    );
    // The count starts over with the clock minute, so do not start just before the next one.
    let into = (now_ms() % 60_000) as u64;
    if into > 45_000 {
        tokio::time::sleep(Duration::from_millis(60_000 - into)).await;
    }
    for call in 1..=300 {
        assert_eq!(status(&hub, "/mcp", one).await, PAST_THE_KEY, "call {call}");
    }
    // Refused before the body is read: nothing of the declared body is sent.
    let head = support::head("POST", "/mcp", Some(one), "content-length: 10\r\n");
    let reply = hub.send(&head).await;
    assert_eq!(
        (reply.status, reply.body.as_str()),
        (429, "Too many requests")
    );
    assert_eq!(reply.header("retry-after"), Some("60"));
    assert_eq!(
        status(&hub, "/sync", two).await,
        400,
        "each key has its own count"
    );
}

#[tokio::test]
async fn a_3_mib_body_reaches_an_admin_handler_whole() {
    let hub = start().await;
    let padding = "a".repeat(3 * 1024 * 1024);
    // The fields come after the padding, so a cut body would not parse.
    let body = json!({"padding": padding, "owner": "me", "timezone": "UTC"});
    assert_eq!(admin(&hub, "PUT", "vault", body).await.status, 200);
    let stored = parsed(&admin(&hub, "GET", "vault", Value::Null).await);
    assert_eq!(stored["owner"], "me");
}

#[tokio::test]
async fn other_admin_routes_are_not_found() {
    let hub = start().await;
    for (method, path) in [
        ("POST", "vault"),
        ("PUT", "tokens"),
        ("GET", "test/config"),
        ("DELETE", "tokens/a/b"),
    ] {
        let reply = admin(&hub, method, path, Value::Null).await;
        assert_eq!(error(&reply), (404, "not found".into()), "{method} {path}");
    }
}

#[tokio::test]
async fn a_key_that_cannot_be_looked_up_is_not_refused() {
    let hub = start().await;
    configure(&hub).await;
    let made = issue(&hub, json!({"agent": "claude"})).await;
    let token = made["token"].as_str().unwrap();
    let c = rusqlite::Connection::open(hub.database()).unwrap();
    for broken in [
        "UPDATE tokens SET scopes = 'not json'",
        "ALTER TABLE tokens RENAME TO gone",
    ] {
        c.execute_batch(broken).unwrap();
        let reply = hub.request("POST", "/mcp", Some(token), b"{}").await;
        assert_eq!(reply.status, 503, "{broken}: {}", reply.body);
        assert!(!reply.body.contains("nothing_stored"), "{}", reply.body);
    }
}
