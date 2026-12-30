//! The Todoist run on the hub: it never holds the vault across a request.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::{json, Value};
use shards_server::todoist;
use shards_server::vault::Point;
use support::todoist::{remote, FakeTodoist, Fault};
use support::{exchange, message, parsed, text, Options, TestHub, SECRET};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TOKEN: &str = "todoist-secret-token";
const STOPPED: &str = "Todoist: the run stopped early";

struct Setup {
    hub: TestHub,
    fake: FakeTodoist,
    key: String,
}

async fn admin(hub: &TestHub, method: &str, path: &str, body: Value) -> Value {
    let path = format!("/admin/{path}");
    let body = body.to_string();
    let bytes = message(method, &path, "hub", SECRET, "", body.as_bytes());
    let reply = exchange(hub, &bytes).await;
    assert!(reply.reply.status < 300, "{}", text(&reply));
    serde_json::from_slice(&reply.bytes).unwrap_or(Value::Null)
}

fn settings(hub: &TestHub, enabled: bool) {
    let value = json!({"enabled": enabled, "projects": ["Work"], "interval_secs": 300});
    let db = rusqlite::Connection::open(hub.database()).unwrap();
    db.execute(
        "INSERT OR REPLACE INTO settings (name, value) VALUES ('todoist', ?1)",
        [value.to_string()],
    )
    .unwrap();
}

async fn setup_with(tasks: Vec<Value>, mut options: Options) -> Setup {
    let fake = FakeTodoist::start(tasks);
    options.real_keys = true;
    options.todoist.0 = Some(fake.url.clone());
    let hub = TestHub::start_with(options).await;
    let vault = json!({"owner": "me", "timezone": "Europe/Berlin"});
    admin(&hub, "PUT", "vault", vault).await;
    let grant = json!({"agent": "bot", "spaces": ["tasks"], "access": "write", "days": 1});
    let key = admin(&hub, "POST", "tokens", grant).await["token"]
        .as_str()
        .unwrap()
        .to_string();
    settings(&hub, true);
    Setup { hub, fake, key }
}

fn options() -> Options {
    Options {
        todoist: (None, Some(TOKEN)),
        ..Options::default()
    }
}

async fn setup(tasks: Vec<Value>) -> Setup {
    setup_with(tasks, options()).await
}

fn three() -> Vec<Value> {
    vec![
        remote("100", "Alpha"),
        remote("101", "Bravo"),
        remote("102", "Charlie"),
    ]
}

impl Setup {
    fn start_run(&self) -> JoinHandle<bool> {
        let hub = self.hub.hub.clone();
        tokio::task::spawn_blocking(move || todoist::run(&hub, None))
    }

    async fn run(&self) {
        self.start_run().await.unwrap();
    }

    async fn tool(&self, name: &str, arguments: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                          "params": {"name": name, "arguments": arguments}})
        .to_string();
        let more = "content-type: application/json\r\n\
                    accept: application/json, text/event-stream\r\n";
        let bytes = message("POST", "/mcp", "hub", &self.key, more, body.as_bytes());
        let reply = exchange(&self.hub, &bytes).await;
        let result = parsed(&reply)["result"].clone();
        assert_ne!(result["isError"], json!(true), "{result}");
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    fn volume(&self) -> PathBuf {
        self.hub.database().parent().unwrap().join("vault")
    }

    /// Every file on the volume, by relative path.
    fn files(&self) -> Vec<(String, String)> {
        fn read(root: &Path, folder: &Path, out: &mut Vec<(String, String)>) {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    read(root, &path, out);
                } else {
                    let name = path.strip_prefix(root).unwrap().to_string_lossy();
                    let body = String::from_utf8_lossy(&fs::read(&path).unwrap()).into_owned();
                    out.push((name.into_owned(), body));
                }
            }
        }
        let mut out = Vec::new();
        read(&self.volume(), &self.volume(), &mut out);
        out.sort();
        out
    }

    /// The volume without the status file.
    fn content(&self) -> Vec<(String, String)> {
        let mut files = self.files();
        files.retain(|(name, _)| !name.ends_with("status.json"));
        files
    }

    fn status(&self) -> Value {
        let path = self.volume().join(".shards/todoist/status.json");
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
    }

    /// The id and text of the task file that holds `title`.
    fn task(&self, title: &str) -> (String, String) {
        let title = format!("title: {title}\n");
        let (_, body) = self
            .files()
            .into_iter()
            .find(|(name, body)| name.ends_with(".md") && body.contains(&title))
            .unwrap_or_else(|| panic!("no task {title}"));
        let id = body.lines().find_map(|line| line.strip_prefix("id: "));
        (id.unwrap().to_string(), body)
    }

    async fn append(&self, title: &str, line: &str) {
        let id = self.task(title).0;
        let arguments = json!({"task_id": id, "text": line});
        self.tool("shards_task_append", arguments).await;
    }

    /// Pull the remote tasks, then change each one here so that the next run pushes it.
    async fn linked_and_edited(&self) {
        self.run().await;
        for title in ["Alpha", "Bravo", "Charlie"] {
            let id = self.task(title).0;
            let arguments = json!({"task_id": id, "title": format!("{title} edited")});
            self.tool("shards_task_update", arguments).await;
        }
        self.fake.clear();
    }

    fn assert_stopped(&self, reason: &str) {
        let status = self.status();
        let error = status["last_error"].as_str().unwrap();
        assert!(error.starts_with(STOPPED), "{error}");
        assert!(error.contains(reason), "{error}");
        assert_eq!(status["consecutive_failures"], 1);
    }
}

fn snapshot_title(setup: &Setup, id: &str) -> Value {
    let path = setup.volume().join(format!(".shards/todoist/{id}.json"));
    let base: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    base["snapshot"]["title"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_run_creates_the_tasks_and_the_token_stays_out_of_the_files() {
    let setup = setup(three()).await;
    setup.run().await;

    setup.task("Alpha");
    let status = setup.status();
    assert_eq!(status["state"], "idle");
    assert_eq!(status["source"], "hub");
    assert_eq!(status["last_report"]["pulled"], 3, "{status}");
    let sent = format!("Bearer {TOKEN}");
    assert!(setup.fake.log().iter().all(|s| s.authorization == sent));
    assert!(setup.files().iter().all(|(_, body)| !body.contains(TOKEN)));
}

#[tokio::test(flavor = "multi_thread")]
async fn edits_travel_both_ways_and_finished_tasks_close() {
    let setup = setup(three()).await;
    setup.linked_and_edited().await;
    let id = setup.task("Bravo edited").0;
    let arguments = json!({"task_id": id});
    setup.tool("shards_task_finish", arguments).await;
    setup.run().await;

    assert_eq!(setup.fake.task("100")["content"], "Alpha edited");
    assert_eq!(setup.fake.task("101")["checked"], true);
    assert_eq!(snapshot_title(&setup, "100"), "Alpha edited");
    assert_eq!(setup.status()["last_error"], Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_write_while_a_request_is_held_and_the_run_pushes_what_they_wrote() {
    let setup = setup(three()).await;
    setup.linked_and_edited().await;
    let mut held = setup.fake.hold("POST ");
    let run = setup.start_run();
    held.arrived().await;
    // The task written below is the one whose push is held.
    assert_eq!(setup.fake.posts(), ["POST /api/v1/tasks/100"]);

    let id = setup.task("Alpha edited").0;
    let other = setup.task("Charlie edited").0;
    let started = Instant::now();
    let note = json!({"task_id": id, "text": "written during the run"});
    setup.tool("shards_task_append", note).await;
    let claim = json!({"task_id": other});
    setup.tool("shards_task_claim", claim).await;
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(setup
        .files()
        .iter()
        .all(|(name, _)| !name.ends_with("sync.lock")));

    held.release();
    run.await.unwrap();
    setup.run().await;
    assert!(setup
        .task("Alpha edited")
        .1
        .contains("written during the run"));
    let pushed = setup.fake.task("100")["description"].to_string();
    assert!(pushed.contains("written during the run"), "{pushed}");
    assert!(setup
        .files()
        .iter()
        .all(|(name, _)| !name.ends_with("sync.lock")));
}

type Socket = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;

async fn revision(socket: &mut Socket) -> u64 {
    let got = tokio::time::timeout(Duration::from_secs(5), socket.next()).await;
    let message = got.expect("no revision").unwrap().unwrap();
    let body: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
    body["rev"].as_u64().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn each_step_is_on_the_volume_and_streamed_before_the_next_request() {
    let setup = setup(three()).await;
    setup.linked_and_edited().await;
    let device = json!({"device": "laptop", "days": 1});
    let device = admin(&setup.hub, "POST", "tokens", device).await;
    let mut request = format!("ws://{}/sync/stream", setup.hub.addr)
        .into_client_request()
        .unwrap();
    let bearer = format!("Bearer {}", device["token"].as_str().unwrap());
    request
        .headers_mut()
        .insert("authorization", bearer.parse().unwrap());
    let stream = setup.hub.connect().await;
    let (mut socket, _) = tokio_tungstenite::client_async(request, stream)
        .await
        .unwrap();
    let before = revision(&mut socket).await;

    // The second push: the first one is recorded by then.
    let fake = setup.fake.clone();
    let mut first = fake.hold("POST ");
    let run = setup.start_run();
    first.arrived().await;
    let mut second = fake.hold("POST ");
    first.release();
    second.arrived().await;

    assert_eq!(setup.fake.posts().len(), 2);
    let pushed = setup.fake.posts()[0]
        .rsplit('/')
        .next()
        .unwrap()
        .to_string();
    let title = setup.fake.task(&pushed)["content"].clone();
    // What a restart now would read.
    assert_eq!(snapshot_title(&setup, &pushed), title);
    let mut rev = revision(&mut socket).await;
    while rev <= before {
        rev = revision(&mut socket).await;
    }
    second.release();
    run.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_429_delays_the_run_and_not_an_agent_call() {
    let setup = setup(three()).await;
    let mut limited = 0;
    setup.fake.fault(move |_| {
        limited += 1;
        (limited == 1).then(|| Fault::Status(429, vec![("retry-after", "2".into())]))
    });
    let started = Instant::now();
    let run = setup.start_run();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let asked = Instant::now();
    setup.tool("shards_task_list", json!({})).await;
    assert!(asked.elapsed() < Duration::from_secs(1));
    run.await.unwrap();

    assert!(started.elapsed() >= Duration::from_secs(2));
    assert_eq!(setup.status()["state"], "idle");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_endless_429_is_tried_four_times_and_then_is_an_error() {
    let setup = setup(three()).await;
    setup
        .fake
        .fault(|_| Some(Fault::Status(429, vec![("retry-after", "0".into())])));
    setup.run().await;

    assert_eq!(setup.fake.log().len(), 4);
    let status = setup.status();
    assert_eq!(status["state"], "error");
    let error = status["last_error"].as_str().unwrap();
    assert!(error.ends_with("returned HTTP 429"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_error_status_and_a_redirect_leave_the_files_and_are_recorded() {
    for code in [500, 302] {
        let setup = setup(three()).await;
        let elsewhere = format!("{}/api/v1/elsewhere", setup.fake.url);
        setup
            .fake
            .fault(move |_| Some(Fault::Status(code, vec![("location", elsewhere.clone())])));
        let before = setup.content();
        setup.run().await;

        assert_eq!(setup.fake.lines().len(), 1, "{:?}", setup.fake.lines());
        let status = setup.status();
        assert_eq!(status["state"], "error");
        let expected = format!("returned HTTP {code}");
        assert!(status["last_error"].as_str().unwrap().ends_with(&expected));
        assert_eq!(setup.content(), before);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reply_over_8_mib_stops_the_run() {
    let setup = setup(three()).await;
    setup.fake.fault(|_| Some(Fault::Huge(8 * 1024 * 1024 + 1)));
    setup.run().await;

    assert_eq!(setup.fake.log().len(), 1);
    setup.assert_stopped("the reply is over 8 MiB");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_connection_sends_nothing_more_and_the_next_run_sends_the_rest() {
    let setup = setup(three()).await;
    setup.linked_and_edited().await;
    let mut posts = 0;
    setup.fake.fault(move |line| {
        posts += usize::from(line.starts_with("POST "));
        (posts == 2).then_some(Fault::Drop)
    });
    let mut first = setup.fake.hold("POST ");
    let run = setup.start_run();
    first.arrived().await;
    let mut lost = setup.fake.hold("POST ");
    first.release();
    lost.arrived().await;
    setup.append("Charlie edited", "kept").await;
    lost.release();
    run.await.unwrap();

    assert!(setup.task("Charlie edited").1.contains("kept"));
    assert_eq!(setup.fake.posts().len(), 2);
    let last = setup.fake.lines().last().unwrap().clone();
    assert!(last.starts_with("POST "), "{last}");
    setup.assert_stopped("");
    // The first push stays recorded.
    let sent = setup.fake.posts()[0]
        .rsplit('/')
        .next()
        .unwrap()
        .to_string();
    assert_eq!(
        snapshot_title(&setup, &sent),
        setup.fake.task(&sent)["content"]
    );

    setup.fake.heal();
    setup.fake.clear();
    setup.run().await;
    assert_eq!(setup.fake.posts().len(), 2);
    assert!(!setup.fake.posts().iter().any(|line| line.ends_with(&sent)));
    assert_eq!(setup.status()["last_error"], Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_commit_stops_the_run_and_restores_the_files() {
    let fail = Arc::new(AtomicBool::new(false));
    let armed = fail.clone();
    let mut options = options();
    options.faults = Arc::new(move |point| {
        if matches!(point, Point::BeforeCommit) && armed.swap(false, Ordering::SeqCst) {
            return Err(std::io::Error::other("no commit"));
        }
        Ok(())
    });
    let setup = setup_with(three(), options).await;
    setup.linked_and_edited().await;
    let mut held = setup.fake.hold("POST ");
    let run = setup.start_run();
    held.arrived().await;
    setup.append("Charlie edited", "kept").await;
    let before = setup.content();
    fail.store(true, Ordering::SeqCst);
    held.release();
    run.await.unwrap();

    assert_eq!(setup.fake.posts().len(), 1);
    assert_eq!(setup.content(), before);
    setup.assert_stopped("the vault could not be written");
    // The working copy was restored too: the next write does not carry the lost step.
    setup.append("Charlie edited", "again").await;
    let after = setup.content();
    let bases = |files: &[(String, String)]| {
        let mut files = files.to_vec();
        files.retain(|(name, _)| name.starts_with(".shards/todoist/"));
        files
    };
    assert_eq!(bases(&after), bases(&before));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_volume_that_cannot_be_written_stops_the_run_before_the_next_request() {
    let fail = Arc::new(AtomicBool::new(false));
    let armed = fail.clone();
    let mut options = options();
    options.faults = Arc::new(move |point| {
        if matches!(point, Point::Apply(_)) && armed.load(Ordering::SeqCst) {
            return Err(std::io::Error::other("volume not writable"));
        }
        Ok(())
    });
    let setup = setup_with(three(), options).await;
    setup.linked_and_edited().await;
    let mut held = setup.fake.hold("POST ");
    let run = setup.start_run();
    held.arrived().await;
    fail.store(true, Ordering::SeqCst);
    held.release();
    run.await.unwrap();

    let posts = setup.fake.posts();
    assert_eq!(posts.len(), 1, "{posts:?}");
    assert_eq!(setup.fake.lines().last(), posts.last());

    // The committed step reaches the volume with the next write.
    fail.store(false, Ordering::SeqCst);
    setup.append("Charlie edited", "after").await;
    let sent = posts[0].rsplit('/').next().unwrap();
    assert_eq!(
        snapshot_title(&setup, sent),
        setup.fake.task(sent)["content"]
    );
    setup.fake.clear();
    setup.run().await;
    assert_eq!(setup.fake.posts().len(), 2);
    assert!(!setup.fake.posts().contains(&posts[0]));
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_off_records_the_held_reply_and_sends_nothing_more() {
    let setup = setup(three()).await;
    setup.linked_and_edited().await;
    let mut held = setup.fake.hold("POST ");
    let run = setup.start_run();
    held.arrived().await;
    setup.append("Charlie edited", "kept").await;
    settings(&setup.hub, false);
    held.release();
    run.await.unwrap();

    let posts = setup.fake.posts();
    assert_eq!(posts.len(), 1);
    assert_eq!(setup.fake.lines().last(), posts.last());
    let sent = posts[0].rsplit('/').next().unwrap();
    assert_eq!(
        snapshot_title(&setup, sent),
        setup.fake.task(sent)["content"]
    );
    let status = setup.status();
    assert_eq!(status["state"], "off");
    assert_eq!(status["last_error"], Value::Null);
    assert_eq!(status["consecutive_failures"], 0);
    assert_eq!(status["next_due"], Value::Null);
    assert!(setup.task("Charlie edited").1.contains("kept"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_while_switched_off_does_nothing() {
    let setup = setup(three()).await;
    settings(&setup.hub, false);
    let before = setup.files();
    setup.run().await;

    assert!(setup.fake.log().is_empty());
    assert_eq!(setup.files(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_token_is_recorded_and_nothing_is_sent() {
    let setup = setup_with(three(), Options::default()).await;
    let before = setup.content();
    setup.run().await;

    assert!(setup.fake.log().is_empty());
    assert_eq!(setup.content(), before);
    let error = setup.status()["last_error"].clone();
    assert_eq!(
        error,
        "Todoist: set TODOIST_TOKEN or save a credential on the hub"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_reopened_on_the_hub_is_active_again_in_todoist() {
    let setup = setup(three()).await;
    setup.run().await;
    let id = setup.task("Alpha").0;
    setup
        .tool("shards_task_finish", json!({"task_id": id}))
        .await;
    setup.run().await;
    assert_eq!(setup.fake.task("100")["checked"], true);

    let reopen = json!({"task_id": id, "status": "open"});
    setup.tool("shards_task_update", reopen).await;
    setup.fake.clear();
    setup.run().await;

    assert_eq!(setup.fake.posts(), ["POST /api/v1/tasks/100/reopen"]);
    assert_eq!(setup.fake.task("100")["checked"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_task_and_a_todoist_import_get_long_ids() {
    let setup = setup(three()).await;
    setup.run().await;
    let new = json!({"title": "From an agent"});
    setup.tool("shards_task_new", new).await;

    for title in ["Alpha", "From an agent"] {
        let id = setup.task(title).0;
        // A vault that syncs mints longer ids, so two copies do not collide.
        assert!(id.len() >= "t-".len() + 8, "{title}: {id}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_on_a_full_vault_says_so_in_its_status() {
    let mut options = options();
    options.max_vault_bytes = Some(100);
    let setup = setup_with(three(), options).await;
    setup.run().await;

    setup.assert_stopped("the vault is full");
    assert!(setup.files().iter().all(|(name, _)| !name.ends_with(".md")));
}

// The schedule and the two routes a linked laptop calls.

fn now_ms() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.unwrap().as_millis() as i64
}

/// Poll until `done`, or fail.
async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Long enough for a run that should not start to show itself.
async fn quiet() {
    tokio::time::sleep(Duration::from_millis(300)).await;
}

impl Setup {
    async fn device(&self, name: &str) -> (String, String) {
        let grant = json!({"device": name, "days": 1});
        let reply = admin(&self.hub, "POST", "tokens", grant).await;
        let field = |name: &str| reply[name].as_str().unwrap().to_string();
        (field("id"), field("token"))
    }

    async fn put(&self, key: &str, enabled: bool, interval: u64) -> (u16, Value) {
        let body = json!({"enabled": enabled, "projects": ["Work"], "interval_secs": interval});
        self.send("PUT", "/sync/todoist", key, &body.to_string())
            .await
    }

    async fn run_now(&self, key: &str) -> (u16, Value) {
        self.send("POST", "/sync/todoist/run", key, "").await
    }

    async fn send(&self, method: &str, path: &str, key: &str, body: &str) -> (u16, Value) {
        let reply = self
            .hub
            .request(method, path, Some(key), body.as_bytes())
            .await;
        let value = serde_json::from_str(&reply.body).unwrap_or(Value::Null);
        (reply.status, value)
    }

    fn next(&self) -> Option<i64> {
        let db = rusqlite::Connection::open(self.hub.database()).unwrap();
        let sql = "SELECT value FROM settings WHERE name = 'todoist_next'";
        let value: Option<String> = db.query_row(sql, [], |row| row.get(0)).ok();
        value.map(|value| value.parse().unwrap())
    }

    /// The state in the status file, or empty before the first run.
    fn state(&self) -> String {
        let path = self.volume().join(".shards/todoist/status.json");
        let text = fs::read_to_string(path).unwrap_or_default();
        let status: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        status["state"].as_str().unwrap_or_default().to_string()
    }

    fn runs(&self) -> usize {
        let lines = self.fake.lines();
        lines
            .iter()
            .filter(|l| l.starts_with("GET /api/v1/projects"))
            .count()
    }

    async fn ran(&self, state: &str) {
        until("the run does not end", || self.state() == state).await;
    }

    /// Stop the hub, store when the next run is due, and start it again.
    async fn restarted(self, next: i64) -> Setup {
        let db = rusqlite::Connection::open(self.hub.database()).unwrap();
        db.execute(
            "INSERT OR REPLACE INTO settings (name, value) VALUES ('todoist_next', ?1)",
            [next.to_string()],
        )
        .unwrap();
        drop(db);
        let mut options = options();
        options.real_keys = true;
        options.todoist.0 = Some(self.fake.url.clone());
        let hub = self.hub.restart(options).await;
        Setup { hub, ..self }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_todoist_body_is_refused_and_stores_nothing() {
    let s = setup(Vec::new()).await;
    let (_, key) = s.device("laptop").await;
    let shape = "the body must be {enabled, projects, interval_secs}";
    let interval = "interval_secs must be 0 or more";
    for (body, message) in [
        ("[true, [], 0]", shape),
        (r#"{"enabled": true, "projects": []}"#, shape),
        (
            r#"{"enabled": true, "enabled": false, "projects": [], "interval_secs": 0}"#,
            shape,
        ),
        (
            r#"{"enabled": "yes", "projects": [], "interval_secs": 0}"#,
            "enabled must be true or false",
        ),
        (
            r#"{"enabled": true, "projects": [1], "interval_secs": 0}"#,
            "projects must be a list of names",
        ),
        (
            r#"{"enabled": true, "projects": [], "interval_secs": -1}"#,
            interval,
        ),
        (
            r#"{"enabled": true, "projects": [], "interval_secs": 1.5}"#,
            interval,
        ),
        (
            r#"{"enabled": true, "projects": [], "interval_secs": 9007199254740992}"#,
            interval,
        ),
    ] {
        let (status, reply) = s.send("PUT", "/sync/todoist", &key, body).await;
        assert_eq!(status, 400, "{body}: {reply}");
        assert_eq!(reply["error"], message, "{body}: {reply}");
    }
    assert_eq!(s.next(), None);

    let body = r#"{"enabled": false, "projects": [], "interval_secs": 60.0, "extension": {"field": true}}"#;
    let (status, reply) = s.send("PUT", "/sync/todoist", &key, body).await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["interval_secs"], 60);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_device_that_switched_todoist_on_changes_it_while_its_key_lives() {
    let s = setup(Vec::new()).await;
    let (id, laptop) = s.device("laptop").await;
    let (_, desktop) = s.device("desktop").await;

    let (status, reply) = s.put(&laptop, true, 300).await;
    assert_eq!(status, 200);
    let expected = json!({"enabled": true, "projects": ["Work"], "interval_secs": 300});
    assert_eq!(reply, expected);
    let (status, reply) = s.put(&desktop, false, 300).await;
    assert_eq!(status, 409);
    let message = "another device turned Todoist on; only it can change it";
    assert_eq!(reply["error"], message);

    admin(&s.hub, "DELETE", &format!("tokens/{id}"), Value::Null).await;
    assert_eq!(s.put(&desktop, false, 300).await.0, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn run_now_is_refused_while_todoist_is_off() {
    let s = setup(Vec::new()).await;
    let (_, key) = s.device("laptop").await;
    assert_eq!(s.put(&key, false, 300).await.0, 200);
    let (status, reply) = s.run_now(&key).await;
    assert_eq!((status, &reply["error"]), (409, &json!("Todoist is off")));
    assert_eq!(s.next(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn interval_zero_runs_once_and_again_only_when_asked() {
    let s = setup(three()).await;
    let (_, key) = s.device("laptop").await;
    assert_eq!(s.put(&key, true, 0).await.0, 200);
    s.ran("idle").await;
    until("the next time stays", || s.next().is_none()).await;
    assert_eq!(s.status().get("next_due").and_then(Value::as_str), None);
    let runs = s.runs();
    quiet().await;
    assert_eq!(s.runs(), runs);

    assert_eq!(s.run_now(&key).await.0, 202);
    until("no second run", || s.runs() > runs).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_interval_under_a_minute_runs_every_minute() {
    let s = setup(Vec::new()).await;
    let (_, key) = s.device("laptop").await;
    let before = now_ms();
    assert_eq!(s.put(&key, true, 1).await.0, 200);
    s.ran("idle").await;
    let next = s.next().unwrap();
    assert!(
        (before + 60_000..=now_ms() + 60_000).contains(&next),
        "{next}"
    );
    let shown = s.status()["next_due"].as_str().unwrap().to_string();
    let shown = chrono::DateTime::parse_from_rfc3339(&shown).unwrap();
    assert_eq!(shown.timestamp(), next / 1000);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_next_time_is_stored_before_the_run_and_runs_do_not_overlap() {
    let s = setup(three()).await;
    let (_, key) = s.device("laptop").await;
    let mut held = s.fake.hold("GET /api");
    let before = now_ms();
    assert_eq!(s.put(&key, true, 300).await.0, 200);
    held.arrived().await;
    assert!(s.next().unwrap() >= before + 300_000);

    assert_eq!(s.run_now(&key).await.0, 202);
    let second = s.start_run();
    quiet().await;
    assert!(!second.is_finished());
    assert_eq!(s.state(), "running");
    assert_eq!(s.status()["consecutive_failures"], 0);

    held.release();
    second.await.unwrap();
    until("the asked run does not start", || s.runs() >= 3).await;
    s.ran("idle").await;
    assert_eq!(s.status()["consecutive_failures"], 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_off_returns_only_after_the_run_ended() {
    let s = setup(three()).await;
    let (_, key) = s.device("laptop").await;
    let mut held = s.fake.hold("GET /api");
    assert_eq!(s.put(&key, true, 300).await.0, 200);
    held.arrived().await;

    let off = s.put(&key, false, 300);
    tokio::pin!(off);
    let early = tokio::time::timeout(Duration::from_millis(300), off.as_mut()).await;
    assert!(early.is_err(), "it did not wait for the run");
    held.release();
    assert_eq!(off.await.0, 200);
    assert_eq!(s.state(), "off");
    assert_eq!(s.next(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missed_run_starts_once_after_a_restart_whatever_the_status_says() {
    for (interval, kept) in [(300, true), (0, false)] {
        let s = setup(three()).await;
        let (_, key) = s.device("laptop").await;
        assert_eq!(s.put(&key, true, interval).await.0, 200);
        s.ran("idle").await;
        // What a stop in the middle of a run leaves.
        let status = json!({"state": "running", "consecutive_failures": 0, "source": "hub"});
        let path = s.volume().join(".shards/todoist/status.json");
        fs::write(path, status.to_string()).unwrap();
        let runs = s.runs();

        let before = now_ms();
        let s = s.restarted(before - 3_600_000).await;
        s.ran("idle").await;
        quiet().await;
        assert_eq!(s.runs(), runs + 1, "interval {interval}");
        match s.next() {
            Some(next) => assert!(kept && next >= before + 300_000, "{next}"),
            None => assert!(!kept),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stored_time_starts_a_run_when_it_comes() {
    let s = setup(three()).await;
    let due = now_ms() + 1_500;
    let s = s.restarted(due).await;
    assert_eq!(s.runs(), 0);
    s.ran("idle").await;
    assert!(now_ms() >= due);
}

/// Stop the hub in the background, so that the test can answer what the fake still holds.
fn stop(mut setup: Setup) -> JoinHandle<Setup> {
    tokio::spawn(async move {
        setup.hub.stop().await;
        setup
    })
}

async fn stopped(stopping: JoinHandle<Setup>) -> Setup {
    let limit = Duration::from_secs(10);
    let ended = tokio::time::timeout(limit, stopping).await;
    ended.expect("the server did not stop").unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_stop_records_the_held_reply_and_a_restart_continues_the_run() {
    let s = setup(three()).await;
    let (_, key) = s.device("laptop").await;
    assert_eq!(s.put(&key, true, 0).await.0, 200);
    s.ran("idle").await;
    for title in ["Alpha", "Bravo", "Charlie"] {
        let id = s.task(title).0;
        let arguments = json!({"task_id": id, "title": format!("{title} edited")});
        s.tool("shards_task_update", arguments).await;
    }
    s.fake.clear();
    let mut held = s.fake.hold("POST ");
    assert_eq!(s.run_now(&key).await.0, 202);
    held.arrived().await;

    let stopping = stop(s);
    quiet().await;
    assert!(!stopping.is_finished(), "stopped before the reply came");
    held.release();
    let s = stopped(stopping).await;

    let posts = s.fake.posts();
    assert_eq!(posts.len(), 1, "{posts:?}");
    assert_eq!(s.fake.lines().last(), posts.last());
    let sent = posts[0].rsplit('/').next().unwrap();
    assert_eq!(snapshot_title(&s, sent), s.fake.task(sent)["content"]);
    s.assert_stopped("the server is stopping");
    let due = s.next().expect("the run that stopped is forgotten");

    let s = s.restarted(due).await;
    until("the run does not continue", || s.next().is_none()).await;
    let posts = s.fake.posts();
    assert_eq!(posts.len(), 3, "{posts:?}");
    assert!(!posts[1..].contains(&posts[0]), "{posts:?}");
    assert_eq!(s.state(), "idle");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_stop_ends_the_wait_after_a_429() {
    let s = setup(three()).await;
    s.linked_and_edited().await;
    s.fake.fault(|line| {
        let limited = Fault::Status(429, vec![("retry-after", "30".into())]);
        line.starts_with("POST ").then_some(limited)
    });
    let (_, key) = s.device("laptop").await;
    assert_eq!(s.put(&key, true, 0).await.0, 200);
    until("nothing is sent", || !s.fake.posts().is_empty()).await;

    let s = stopped(stop(s)).await;
    assert_eq!(s.fake.posts().len(), 1);
    s.assert_stopped("the server is stopping");
    assert!(s.next().is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_cannot_read_the_vault_keeps_its_time() {
    let s = setup(three()).await;
    let (_, key) = s.device("laptop").await;
    assert_eq!(s.put(&key, true, 0).await.0, 200);
    s.ran("idle").await;
    until("the next time stays", || s.next().is_none()).await;
    let timezone = |zone: &str| {
        let db = rusqlite::Connection::open(s.hub.database()).unwrap();
        db.execute(
            "UPDATE settings SET value = ?1 WHERE name = 'timezone'",
            [zone],
        )
        .unwrap();
    };
    timezone("Nowhere/Nothing");
    let runs = s.runs();

    assert_eq!(s.run_now(&key).await.0, 202);
    let due = s.next().unwrap();
    quiet().await;
    assert_eq!(s.next(), Some(due));
    assert_eq!(s.runs(), runs);

    timezone("Europe/Berlin");
    let s = s.restarted(due).await;
    until("the kept run does not start", || s.runs() > runs).await;
}

const CREDENTIAL: &str = "/admin/todoist/credential";
const MANAGED: &str = "test-new-managed-credential";
const WRONG: &str = "test-invalid-credential";
const ENCRYPTION_KEY: [u8; 32] = [41; 32];

async fn credential_call(hub: &TestHub, method: &str, key: &str, body: Value) -> (u16, Value) {
    let body = body.to_string();
    let bytes = message(method, CREDENTIAL, "hub", key, "", body.as_bytes());
    let reply = exchange(hub, &bytes).await;
    assert!(!text(&reply).contains(MANAGED));
    assert!(!text(&reply).contains(WRONG));
    (reply.reply.status, parsed(&reply))
}

#[tokio::test(flavor = "multi_thread")]
async fn credential_settings_require_admin_and_explicit_deployment_override() {
    let setup = setup_with(
        vec![],
        Options {
            todoist_credential_key: Some(ENCRYPTION_KEY),
            ..options()
        },
    )
    .await;
    let (_, device) = setup.device("laptop").await;
    for key in ["wrong-admin-key", &setup.key, &device] {
        assert_eq!(
            credential_call(&setup.hub, "GET", key, Value::Null).await.0,
            401
        );
        let body = json!({"token": MANAGED, "override_deployment": true});
        assert_eq!(credential_call(&setup.hub, "PUT", key, body).await.0, 401);
    }
    let (status, state) = credential_call(&setup.hub, "GET", SECRET, Value::Null).await;
    assert_eq!(status, 200);
    assert_eq!(
        state,
        json!({"present": true, "source": "deployment", "writable": true})
    );
    let refused = credential_call(&setup.hub, "PUT", SECRET, json!({"token": MANAGED})).await;
    assert_eq!(refused.0, 409);
    assert!(setup.fake.log().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn managed_credential_wakes_an_enabled_run_and_survives_restart() {
    let setup = setup_with(
        three(),
        Options {
            todoist_credential_key: Some(ENCRYPTION_KEY),
            ..options()
        },
    )
    .await;
    let (status, state) = credential_call(
        &setup.hub,
        "PUT",
        SECRET,
        json!({"token": MANAGED, "override_deployment": true}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        state,
        json!({"present": true, "source": "managed", "writable": true})
    );
    setup.ran("idle").await;
    setup.task("Alpha");

    setup.fake.fault(|_| Some(Fault::Status(401, vec![])));
    let denied = credential_call(&setup.hub, "PUT", SECRET, json!({"token": WRONG})).await;
    assert_eq!(denied.0, 422);
    setup.fake.heal();
    let count = setup.fake.log().len();
    let database = fs::read(setup.hub.database()).unwrap();
    assert!(!database
        .windows(MANAGED.len())
        .any(|part| part == MANAGED.as_bytes()));

    let Setup { hub, fake, key } = setup;
    let hub = hub
        .restart(Options {
            todoist: (Some(fake.url.clone()), Some(TOKEN)),
            real_keys: true,
            todoist_credential_key: Some(ENCRYPTION_KEY),
            ..Options::default()
        })
        .await;
    let setup = Setup { hub, fake, key };
    assert_eq!(
        credential_call(&setup.hub, "GET", SECRET, Value::Null).await,
        (200, state)
    );
    setup.run().await;
    let log = setup.fake.log();
    assert!(log.len() > count);
    assert!(log
        .iter()
        .skip(count)
        .all(|request| request.authorization == format!("Bearer {MANAGED}")));
}

#[tokio::test(flavor = "multi_thread")]
async fn saving_a_credential_does_not_enable_todoist_or_follow_redirects() {
    let fake = FakeTodoist::start(vec![]);
    let destination = FakeTodoist::start(vec![]);
    let hub = TestHub::start_with(Options {
        todoist: (Some(fake.url.clone()), None),
        todoist_credential_key: Some(ENCRYPTION_KEY),
        ..Options::default()
    })
    .await;
    let url = format!("{}/api/v1/projects", destination.url);
    fake.fault(move |_| Some(Fault::Status(302, vec![("Location", url.clone())])));
    let put = || credential_call(&hub, "PUT", SECRET, json!({"token": MANAGED}));
    assert_eq!(put().await.0, 502);
    assert!(destination.log().is_empty());
    assert_eq!(
        credential_call(&hub, "GET", SECRET, Value::Null).await,
        (
            200,
            json!({"present": false, "source": "none", "writable": true})
        )
    );
    fake.heal();
    fake.clear();

    assert_eq!(put().await.0, 200);
    let scheduled = rusqlite::Connection::open(hub.database()).unwrap();
    let count: i64 = scheduled
        .query_row(
            "SELECT count(*) FROM settings WHERE name IN ('todoist', 'todoist_next')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
    assert_eq!(fake.lines(), ["GET /api/v1/projects"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_encryption_key_does_not_fall_back_to_the_deployment_token() {
    let setup = setup_with(
        vec![],
        Options {
            todoist_credential_key: Some(ENCRYPTION_KEY),
            ..options()
        },
    )
    .await;
    let put = json!({"token": MANAGED, "override_deployment": true});
    assert_eq!(
        credential_call(&setup.hub, "PUT", SECRET, put.clone())
            .await
            .0,
        200
    );
    setup.ran("idle").await;

    let Setup { hub, fake, key } = setup;
    let hub = hub
        .restart(Options {
            todoist: (Some(fake.url.clone()), Some(TOKEN)),
            real_keys: true,
            ..Options::default()
        })
        .await;
    let setup = Setup { hub, fake, key };
    assert_eq!(
        credential_call(&setup.hub, "GET", SECRET, Value::Null).await,
        (
            200,
            json!({"present": true, "source": "managed", "writable": false})
        )
    );
    assert_eq!(credential_call(&setup.hub, "PUT", SECRET, put).await.0, 409);
    setup.fake.clear();
    setup.run().await;
    assert!(setup.fake.log().is_empty());
    assert_eq!(
        setup.status()["last_error"],
        "Todoist: the hub cannot read its managed credential"
    );
}
