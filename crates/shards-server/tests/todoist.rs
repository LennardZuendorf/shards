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
    fn start_run(&self) -> JoinHandle<()> {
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
    assert_eq!(error, "Todoist: set TODOIST_TOKEN on the hub");
}
