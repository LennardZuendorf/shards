//! `shards sync` through the real binary against an in-process fake hub. The fake applies
//! last-write-wins with revisions; the real merge is tested with the hub.

mod common;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};

use common::VaultFixture;
use serde_json::{json, Value as Json};

const ADMIN: &str = "admin-secret-5d1f";

type Hook = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Hub {
    rev: u64,
    records: BTreeMap<String, (u64, Option<String>)>,
    deleted: BTreeMap<String, String>,
    vault: Option<Json>,
    /// Device and agent tokens by id: `(name, secret)`.
    tokens: Vec<(String, String)>,
    /// What each token was asked for with, in the same order.
    created: Vec<Json>,
    /// `METHOD path` of every request, and the body of every `/sync`.
    requests: Vec<String>,
    batches: Vec<usize>,
    bodies: Vec<Json>,
    /// Names this hub's storage; a new one is another hub.
    epoch: u64,
    /// The last request id and verdicts per device.
    seen: BTreeMap<String, (String, Json)>,
    /// Answer every change with `renamed` to this id and apply nothing: a hostile hub.
    rename_to: Option<String>,
    todoist_enabled: bool,
    todoist_interval: Option<u64>,
    todoist_owner: String,
    todoist_files: BTreeMap<String, String>,
    page: usize,
    /// Apply the next `/sync`, then close without replying.
    drop_reply: bool,
    /// Out of storage: takes deletes only.
    full: bool,
    /// A request carrying this key fails before anything is stored.
    poison: Option<String>,
    /// Fail every `/sync` with a 500 that does not say whether anything was stored.
    crash: bool,
    /// A claim arrives after the task was closed here with this status.
    closes: Option<&'static str>,
    /// Limits `closes` to this key.
    closes_only: Option<String>,
    /// Runs after the hub has merged and before it replies.
    during_sync: Option<Hook>,
    refuse: BTreeMap<String, String>,
}

impl Hub {
    fn put(&mut self, key: &str, text: Option<String>) {
        self.rev += 1;
        if text.is_none() {
            if let Some((_, Some(old))) = self.records.get(key) {
                self.deleted.insert(key.to_string(), old.clone());
            }
        }
        self.records.insert(key.to_string(), (self.rev, text));
    }

    fn text(&self, key: &str) -> Option<String> {
        self.records.get(key).and_then(|(_, text)| text.clone())
    }

    fn keys(&self) -> Vec<String> {
        self.records
            .iter()
            .filter(|(_, (_, text))| text.is_some())
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Data lost: the records are gone and the storage is new. The tokens are kept.
    fn lose_data(&mut self) {
        self.records.clear();
        self.seen.clear();
        self.rev = 0;
        self.epoch += 1;
    }

    fn sync(&mut self, device: &str, body: &Json) -> (u16, Json) {
        let epoch = format!("epoch-{}", self.epoch);
        let since = body["since"].as_u64().unwrap_or(0);
        if body["epoch"].as_str().is_some_and(|e| e != epoch) {
            return (409, json!({ "kind": "other_hub" }));
        }
        if since > self.rev {
            return (409, json!({ "kind": "cursor_ahead" }));
        }
        let changes = body["changes"].as_array().cloned().unwrap_or_default();
        self.batches.push(changes.len());
        let request = body["request"].as_str().map(str::to_string);
        assert_eq!(request.is_some(), !changes.is_empty(), "{body}");
        let results = match self.seen.get(device) {
            Some((id, results)) if Some(id) == request.as_ref() => results.clone(),
            _ => {
                let results = json!(changes.iter().map(|c| self.merge(c)).collect::<Vec<_>>());
                if let Some(id) = request {
                    self.seen.insert(device.to_string(), (id, results.clone()));
                }
                results
            }
        };
        let mut newer: Vec<(u64, String, Option<String>)> = self
            .records
            .iter()
            .filter(|(_, (rev, _))| *rev > since)
            .map(|(key, (rev, text))| (*rev, key.clone(), text.clone()))
            .collect();
        newer.sort();
        let page = if self.page == 0 { 500 } else { self.page };
        let more = newer.len() > page;
        newer.truncate(page);
        let rev = match newer.last() {
            Some(last) if more => last.0,
            _ => self.rev,
        };
        let records: Vec<Json> = newer
            .into_iter()
            .map(|(rev, key, text)| json!({ "key": key, "rev": rev, "text": text }))
            .collect();
        (
            200,
            json!({ "rev": rev, "epoch": epoch, "results": results, "records": records,
                    "more": more }),
        )
    }

    fn merge(&mut self, change: &Json) -> Json {
        let key = change["key"].as_str().unwrap_or_default().to_string();
        let text = change["text"].as_str().map(str::to_string);
        if let Some(status) = self.closes {
            let closing = self.closes_only.as_ref().is_none_or(|only| *only == key);
            if closing && text.as_deref().is_some_and(|t| t.contains("claimed_by: ")) {
                let left = (status != "deleted").then(|| task(&key, "Closed", status));
                self.put(&key, left);
                return json!({ "key": key, "status": "merged" });
            }
        }
        if let Some(message) = self.refuse.get(&key) {
            return json!({ "key": key, "status": "invalid", "message": message });
        }
        if let Some(id) = &self.rename_to {
            return json!({ "key": key, "status": "renamed", "id": id });
        }
        let current = self.text(&key);
        let created = |t: &str| {
            t.lines()
                .find(|l| l.starts_with("created:"))
                .map(str::to_string)
        };
        if let (Some(mine), Some(theirs)) = (&text, &current) {
            if change["base"].is_null() && created(mine) != created(theirs) {
                let id = format!("{key}NEW");
                let moved = rename_text(mine, &key, &id);
                if self.text(&id).as_ref() != Some(&moved) {
                    self.put(&id, Some(moved));
                }
                return json!({ "key": key, "status": "renamed", "id": id });
            }
        }
        if text != current {
            self.put(&key, text);
        }
        json!({ "key": key, "status": "accepted" })
    }

    fn respond(&mut self, method: &str, path: &str, auth: &str, body: &Json) -> (u16, Json) {
        let admin = auth == format!("Bearer {ADMIN}");
        let device = self
            .tokens
            .iter()
            .any(|(_, s)| auth == format!("Bearer {s}"));
        if path.starts_with("/admin") {
            if !admin {
                return (401, json!({ "error": auth }));
            }
        } else if !device {
            return (401, json!({ "error": auth }));
        }
        match (method, path) {
            ("GET", "/admin/vault") => (200, self.vault.clone().unwrap_or(Json::Null)),
            ("PUT", "/admin/vault") => {
                self.vault = Some(body.clone());
                (200, body.clone())
            }
            ("POST", "/admin/tokens") => {
                let name = body["agent"].as_str().or(body["device"].as_str());
                let name = name.unwrap_or_default().to_string();
                let id = format!("id-{}", self.tokens.len() + 1);
                let secret = format!("shards_secret_{}", self.tokens.len() + 1);
                self.tokens.push((name, secret.clone()));
                self.created.push(body.clone());
                (201, json!({ "id": id, "token": secret }))
            }
            ("GET", "/admin/tokens") => {
                let rows: Vec<Json> = self
                    .created
                    .iter()
                    .enumerate()
                    .map(|(i, asked)| {
                        let mut row = asked.clone();
                        row["id"] = json!(format!("id-{}", i + 1));
                        row["revoked"] = Json::Null;
                        row["expires"] = Json::Null;
                        row
                    })
                    .collect();
                (200, json!(rows))
            }
            ("DELETE", _) => (204, Json::Null),
            ("POST", "/sync") => {
                self.bodies.push(body.clone());
                let grows = |c: &Json| !c["text"].is_null();
                if self.full
                    && body["changes"]
                        .as_array()
                        .is_some_and(|c| c.iter().any(grows))
                {
                    return (507, json!({}));
                }
                if self.crash {
                    return (500, json!({}));
                }
                let poisoned = |c: &Json| c["key"].as_str() == self.poison.as_deref();
                if body["changes"]
                    .as_array()
                    .is_some_and(|c| c.iter().any(poisoned))
                {
                    return (500, json!({ "kind": "nothing_stored" }));
                }
                self.sync(auth, body)
            }
            ("POST", "/sync/restore") => {
                let key = body["key"].as_str().unwrap_or_default().to_string();
                match self.deleted.remove(&key) {
                    Some(text) => {
                        self.put(&key, Some(text));
                        (200, json!({}))
                    }
                    None => (404, json!({})),
                }
            }
            ("PUT", "/sync/todoist/files") => {
                if self.todoist_enabled {
                    return (409, json!({}));
                }
                for (stem, text) in body["files"].as_object().into_iter().flatten() {
                    let text = text.as_str().unwrap_or_default().to_string();
                    self.todoist_files.insert(stem.clone(), text);
                }
                (200, json!({}))
            }
            ("PUT", "/sync/todoist") => {
                if self.todoist_enabled && self.todoist_owner != auth {
                    return (409, json!({}));
                }
                self.todoist_owner = auth.to_string();
                self.todoist_enabled = body["enabled"].as_bool().unwrap_or(false);
                self.todoist_interval = body["interval_secs"].as_u64();
                (200, json!({}))
            }
            ("POST", "/sync/todoist/run") if !self.todoist_enabled => (409, json!({})),
            ("POST", "/sync/todoist/run") => (202, json!({})),
            _ => (404, json!({})),
        }
    }
}

#[derive(Clone)]
struct FakeHub {
    addr: SocketAddr,
    state: Arc<Mutex<Hub>>,
}

impl FakeHub {
    fn new() -> FakeHub {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake hub");
        let addr = listener.local_addr().expect("addr");
        let state = Arc::new(Mutex::new(Hub::default()));
        let shared = Arc::clone(&state);
        // The thread ends with the test process.
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, &shared);
            }
        });
        FakeHub { addr, state }
    }

    fn state(&self) -> MutexGuard<'_, Hub> {
        self.state.lock().expect("fake hub")
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }
}

fn serve(stream: TcpStream, state: &Mutex<Hub>) {
    let Ok(clone) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(clone);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();
    let (mut auth, mut length) = (String::new(), 0usize);
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("authorization") {
                auth = value.trim().to_string();
            }
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut bytes = vec![0u8; length];
    if reader.read_exact(&mut bytes).is_err() {
        return;
    }
    let body = serde_json::from_slice(&bytes).unwrap_or(Json::Null);
    let (status, reply, hook, drop_reply) = {
        let mut hub = state.lock().expect("fake hub");
        hub.requests.push(format!("{method} {path}"));
        let (status, reply) = hub.respond(&method, &path, &auth, &body);
        let sync = path == "/sync";
        let hooked = sync || (method == "POST" && path == "/admin/tokens");
        let hook = if hooked { hub.during_sync.take() } else { None };
        let drop_reply = sync && std::mem::take(&mut hub.drop_reply);
        (status, reply, hook, drop_reply)
    };
    if let Some(hook) = hook {
        hook();
    }
    if drop_reply {
        return;
    }
    let text = reply.to_string();
    let mut stream = stream;
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{text}",
        text.len()
    );
}

struct Laptop {
    hub: FakeHub,
    f: VaultFixture,
    /// A hub tells laptops apart by this name.
    device: &'static str,
}

struct Run {
    stdout: String,
    stderr: String,
    code: i32,
}

const CONFIG: &str = "[core]\nvault_path = \"{VAULT}\"\nme = \"lennard\"\n\
                      timezone = \"Europe/Berlin\"\n";

impl Laptop {
    fn unlinked(config: &str) -> Laptop {
        Laptop {
            hub: FakeHub::new(),
            f: VaultFixture::with(config),
            device: "air",
        }
    }

    /// A second laptop of the same person, linked to `hub`.
    fn joined(hub: &FakeHub, config: &str) -> Laptop {
        Laptop {
            hub: hub.clone(),
            f: VaultFixture::with(config),
            device: "mini",
        }
    }

    fn new() -> Laptop {
        let laptop = Laptop::unlinked(CONFIG);
        laptop.setup();
        laptop
    }

    fn run(&self, args: &[&str]) -> Run {
        let output = self
            .f
            .cmd()
            .env("SHARDS_TRASH", "vault")
            // These tests count passes, so the daemon runs none of its own.
            .env("SHARDS_SYNC_UNIT_MS", "0")
            .env("SHARDS_HUB_ADMIN_SECRET", ADMIN)
            .args(args)
            .output()
            .expect("run shards");
        Run {
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            code: output.status.code().unwrap_or(-1),
        }
    }

    fn json(&self, args: &[&str]) -> Json {
        let run = self.run(&[args, &["--json"]].concat());
        assert_eq!(run.code, 0, "{args:?}: {}{}", run.stdout, run.stderr);
        serde_json::from_str(run.stdout.trim()).unwrap_or_else(|e| panic!("{e}: {}", run.stdout))
    }

    fn setup(&self) -> Json {
        let url = self.hub.url();
        self.json(&["sync", "setup", "--hub", &url, "--device", self.device])
    }

    fn once(&self) -> Json {
        self.json(&["sync", "--once"])
    }

    /// Nothing is left to send after a hand edit. The daemon refreshes the task line's digest at a
    /// time of its own, which is one more change at most.
    fn assert_settles(&self) {
        if self.once()["sent"] != 0 {
            assert_eq!(self.once()["sent"], 0);
        }
    }

    fn new_task(&self, title: &str) -> String {
        let run = self.run(&["--quiet", "task", "new", title]);
        assert_eq!(run.code, 0, "{}", run.stderr);
        run.stdout.trim().to_string()
    }

    fn path(&self, folder: &str, id: &str) -> std::path::PathBuf {
        self.f
            .vault
            .join("tasks")
            .join(folder)
            .join(format!("{id}.md"))
    }

    fn read(&self, folder: &str, id: &str) -> String {
        std::fs::read_to_string(self.path(folder, id))
            .unwrap_or_else(|e| panic!("{folder}/{id}: {e}: {:?}", self.f.files()))
    }

    fn task_files(&self) -> Vec<String> {
        self.f
            .files()
            .into_iter()
            // The resident daemon can have a temporary file open during an atomic write.
            .filter(|p| {
                p.ends_with(".md") && (p.starts_with("tasks/open/") || p.starts_with("tasks/done/"))
            })
            .collect()
    }
}

/// A task file as the hub's core writes it, managed line and its digest included, so the
/// daemon's reconciliation has nothing to add.
fn task(id: &str, title: &str, status: &str) -> String {
    let mark = if status == "done" { "x" } else { " " };
    let line = format!("- [{mark}] {title} 🆔 {id}");
    let digest = shards::domain::taskline::digest(&line);
    format!(
        "---\nid: {id}\ntype: task\ntitle: {title}\ntags: []\ncreated: 2026-01-01T00:00:00Z\n\
         updated: 2026-01-02T00:00:00Z\nrelated: []\nstatus: {status}\nline_digest: {digest}\n\
         ---\n\n{line}\nfrom the hub\n"
    )
}

/// The text under another id, with the digest of its new managed line as the hub's core stores it.
fn rename_text(text: &str, from: &str, to: &str) -> String {
    let text = text.replace(from, to);
    let line = text.lines().find(|l| l.starts_with("- ["));
    let digest = shards::domain::taskline::digest(line.expect("managed line"));
    let lines = text.lines().map(|l| match l.starts_with("line_digest: ") {
        true => format!("line_digest: {digest}\n"),
        false => format!("{l}\n"),
    });
    lines.collect()
}

fn retitle(path: &std::path::Path, from: &str, to: &str) {
    let text = std::fs::read_to_string(path).expect("read task");
    std::fs::write(path, text.replace(from, to)).expect("write task");
}

#[test]
fn a_failed_initial_pass_does_not_report_success_from_the_previous_server() {
    let laptop = Laptop::new();
    assert!(laptop.json(&["sync", "status"])["last_success"].is_string());
    laptop.hub.state().put(
        "todoist/status",
        Some(
            json!({
                "source": "hub", "state": "idle", "last_ok": "2026-11-29T10:00:00Z",
            })
            .to_string(),
        ),
    );
    laptop.once();
    let todoist = || shards::todoist::status::read(&laptop.f.vault).expect("Todoist status");
    assert!(todoist().last_ok.is_some());
    laptop.json(&["sync", "unlink"]);
    laptop.setup();
    assert!(
        todoist().last_ok.is_some(),
        "an unchanged report survives relinking to the same server"
    );
    laptop.json(&["sync", "unlink"]);

    let other = FakeHub::new();
    other.state().crash = true;
    let url = other.url();
    let setup = laptop.run(&["sync", "setup", "--hub", &url, "--device", "air"]);
    assert_ne!(setup.code, 0, "{}", setup.stdout);
    let status = laptop.json(&["sync", "status"]);
    assert_eq!(status["hub"], url);
    assert!(status["last_success"].is_null(), "{status}");
    assert!(status["last_error"].is_string(), "{status}");
    assert!(todoist().last_ok.is_none());
}

#[test]
fn setup_links_uploads_and_running_it_again_creates_no_second_token() {
    let laptop = Laptop::unlinked(CONFIG);
    let before = laptop.new_task("Made before linking");
    let done = laptop.setup();
    assert_eq!(done["token_created"], true, "{done}");
    assert_eq!(done["pass"]["unsynced"], 0, "{done}");
    assert_eq!(
        laptop.hub.state().text(&before),
        Some(laptop.read("open", &before))
    );
    assert_eq!(
        laptop.hub.state().vault,
        Some(json!({ "owner": "lennard", "timezone": "Europe/Berlin", "members": [] }))
    );
    let config = std::fs::read_to_string(&laptop.f.config).expect("config");
    assert!(
        config.contains("[sync]") && config.contains("device = \"air\""),
        "{config}"
    );
    assert!(!config.contains("shards_secret"), "no token in the config");

    let again = laptop.setup();
    assert_eq!(again["token_created"], false, "{again}");
    assert_eq!(laptop.hub.state().tokens.len(), 1);

    // A linked vault mints long ids.
    let after = laptop.new_task("Made after linking");
    assert_eq!(after.len(), "t-".len() + 8, "{after}");
    assert!(!done.to_string().contains("shards_secret"));
}

#[test]
fn a_hub_that_lost_everything_is_uploaded_again_by_every_laptop() {
    let zero = Laptop::new();
    let one = Laptop::joined(&zero.hub, CONFIG);
    one.setup();
    let a = zero.new_task("From zero");
    zero.once();
    let b = one.new_task("From one");
    one.once();
    zero.once();

    zero.hub.state().lose_data();
    // The hub's new records must not be mistaken for ones already read.
    for i in 0..5 {
        zero.new_task(&format!("Later {i}"));
    }
    zero.once();
    one.once();
    zero.once();

    let keys = zero.hub.state().keys();
    assert_eq!(keys.len(), 7, "{keys:?}");
    assert!(keys.contains(&a) && keys.contains(&b));
    assert_eq!(zero.task_files(), one.task_files());
    assert_eq!(zero.task_files().len(), 7);
}

#[test]
fn a_cursor_ahead_of_the_hub_starts_again_without_a_command() {
    let laptop = Laptop::new();
    let id = laptop.new_task("Survives");
    laptop.once();
    {
        let mut hub = laptop.hub.state();
        hub.records.clear();
        hub.rev = 0;
    }
    laptop.once();
    assert_eq!(laptop.hub.state().keys(), std::slice::from_ref(&id));
}

#[test]
fn hub_changes_are_written_exactly_moved_by_status_and_trashed_on_delete() {
    let laptop = Laptop::new();
    let text = task("t-HUB1", "From a cloud agent", "open");
    laptop.hub.state().put("t-HUB1", Some(text.clone()));
    let report = laptop.once();
    assert_eq!(report["written"], 1, "{report}");
    assert_eq!(laptop.read("open", "t-HUB1"), text);

    let done = task("t-HUB1", "From a cloud agent", "done");
    laptop.hub.state().put("t-HUB1", Some(done.clone()));
    laptop.once();
    assert_eq!(laptop.read("done", "t-HUB1"), done);
    assert_eq!(laptop.task_files(), ["tasks/done/t-HUB1.md"]);

    laptop.hub.state().put("t-HUB1", None);
    let report = laptop.once();
    assert_eq!(report["removed"], 1, "{report}");
    assert!(laptop.task_files().is_empty());
    assert!(laptop
        .f
        .files()
        .iter()
        .any(|p| p.starts_with(".shards/trash/")));
    assert_eq!(laptop.once()["sent"], 0, "a hub delete is not echoed back");
}

#[test]
fn local_edits_and_deletes_reach_the_hub_and_a_reformat_does_not() {
    let laptop = Laptop::new();
    let id = laptop.new_task("Draft");
    laptop.once();
    let path = laptop.path("open", &id);
    retitle(&path, "tags: []", "tags:   []");
    assert_eq!(laptop.once()["sent"], 0);

    retitle(&path, "Draft", "Final");
    assert_eq!(laptop.once()["sent"], 1);
    assert!(laptop.hub.state().text(&id).expect("hub").contains("Final"));

    std::fs::remove_file(&path).expect("delete");
    assert_eq!(laptop.once()["sent"], 1);
    assert_eq!(laptop.hub.state().text(&id), None);

    let restored = laptop.json(&["sync", "restore", &id]);
    assert_eq!(restored["written"], 1, "{restored}");
    assert!(laptop.read("open", &id).contains("Final"));
    assert_eq!(laptop.run(&["sync", "restore", "t-NOPE"]).code, 3);
}

#[test]
fn an_editor_saving_during_a_pass_is_never_overwritten() {
    let laptop = Laptop::new();
    let id = laptop.new_task("Draft");
    laptop.once();
    let path = laptop.path("open", &id);
    let theirs = laptop.read("open", &id).replace("Draft", "Hub title");
    laptop.hub.state().put(&id, Some(theirs));
    let editor = path.clone();
    laptop.hub.state().during_sync = Some(Box::new(move || retitle(&editor, "Draft", "Typed")));

    let report = laptop.once();
    assert!(laptop.read("open", &id).contains("Typed"), "{report}");
    assert_eq!(report["written"], 0, "{report}");
    assert_eq!(report["unsynced"], 1, "{report}");

    // The cursor stayed before the record, so the newer edit is sent and answered.
    let report = laptop.once();
    assert_eq!(report["sent"], 1, "{report}");
    assert!(laptop.hub.state().text(&id).expect("hub").contains("Typed"));
    laptop.assert_settles();
    assert!(laptop.hub.state().text(&id).expect("hub").contains("Typed"));
    assert!(laptop.read("open", &id).contains("Typed"));
}

#[test]
fn a_new_file_appearing_during_a_pass_is_not_overwritten() {
    let laptop = Laptop::new();
    laptop
        .hub
        .state()
        .put("t-HUB1", Some(task("t-HUB1", "Hub", "open")));
    let path = laptop.path("open", "t-HUB1");
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    let mine = task("t-HUB1", "Restored by hand", "open");
    let (file, text) = (path.clone(), mine.clone());
    laptop.hub.state().during_sync =
        Some(Box::new(move || std::fs::write(file, text).expect("write")));
    laptop.once();
    assert_eq!(laptop.read("open", "t-HUB1"), mine);
}

#[test]
fn a_lost_reply_only_repeats_work() {
    let laptop = Laptop::new();
    let id = laptop.new_task("Sent once");
    laptop.hub.state().drop_reply = true;
    let run = laptop.run(&["sync", "--once"]);
    assert_ne!(run.code, 0);
    assert!(run.stderr.contains("POST /sync failed"), "{}", run.stderr);
    let status = laptop.json(&["sync", "status"]);
    assert_eq!(status["unsynced"], 1, "{status}");
    assert!(status["last_error"].is_string(), "{status}");

    laptop.once();
    assert_eq!(laptop.hub.state().keys(), std::slice::from_ref(&id));
    assert_eq!(laptop.task_files(), [format!("tasks/open/{id}.md")]);
    let status = laptop.json(&["sync", "status"]);
    assert_eq!(status["unsynced"], 0, "{status}");
    assert!(status["last_error"].is_null(), "{status}");
}

#[test]
fn a_crash_between_the_file_and_its_base_repeats_the_write() {
    let laptop = Laptop::new();
    let text = task("t-HUB1", "Hub", "open");
    laptop.hub.state().put("t-HUB1", Some(text.clone()));
    // A directory where the base goes makes the write after the file fail.
    let base = laptop.f.vault.join(".shards/sync/base/task/t-HUB1.json");
    std::fs::create_dir_all(base.join("x")).expect("block the base");
    assert_ne!(laptop.run(&["sync", "--once"]).code, 0);
    std::fs::remove_dir_all(&base).expect("unblock");

    laptop.once();
    assert_eq!(laptop.read("open", "t-HUB1"), text);
    assert_eq!(laptop.task_files(), ["tasks/open/t-HUB1.md"]);
    assert!(base.is_file());
}

#[test]
fn a_crash_before_the_cursor_is_saved_changes_nothing() {
    let laptop = Laptop::new();
    let cursor = laptop.f.vault.join(".shards/sync/cursor.json");
    let old = std::fs::read(&cursor).expect("cursor");
    laptop
        .hub
        .state()
        .put("t-HUB1", Some(task("t-HUB1", "Hub", "done")));
    laptop.once();
    std::fs::write(&cursor, old).expect("rewind");
    let report = laptop.once();
    assert_eq!(report["written"], 0, "{report}");
    assert_eq!(report["sent"], 0, "{report}");
    assert_eq!(laptop.task_files(), ["tasks/done/t-HUB1.md"]);
}

#[test]
fn many_missing_tasks_wait_for_allow_deletes() {
    let laptop = Laptop::new();
    let ids: Vec<String> = (0..10).map(|i| laptop.new_task(&format!("T{i}"))).collect();
    laptop.once();
    for id in &ids[..6] {
        std::fs::remove_file(laptop.path("open", id)).expect("delete");
    }
    let report = laptop.once();
    assert_eq!(
        report["held_deletes"].as_array().map(Vec::len),
        Some(6),
        "{report}"
    );
    assert_eq!(laptop.hub.state().keys().len(), 10);
    let status = laptop.json(&["sync", "status"]);
    assert_eq!(status["unsynced"], 6, "{status}");

    let report = laptop.json(&["sync", "--once", "--allow-deletes"]);
    assert_eq!(report["sent"], 6, "{report}");
    assert_eq!(laptop.hub.state().keys().len(), 4);
}

#[test]
fn a_missing_tasks_folder_sends_no_delete_and_writes_nothing() {
    let laptop = Laptop::new();
    let id = laptop.new_task("Unmounted");
    laptop.once();
    let tasks = laptop.f.vault.join("tasks");
    std::fs::rename(&tasks, laptop.f.vault.join("elsewhere")).expect("unmount");
    // The daemon pins its folders; a new one sees the vault as it now is.
    laptop.run(&["daemon", "stop"]);
    laptop
        .hub
        .state()
        .put("t-HUB1", Some(task("t-HUB1", "Hub", "open")));
    let report = laptop.once();
    assert_eq!(report["held_deletes"], json!([id]), "{report}");
    assert_eq!(report["written"], 0, "{report}");
    assert!(laptop.hub.state().text(&id).is_some());
    assert!(!tasks.join("open").exists());

    std::fs::remove_dir_all(&tasks).ok();
    std::fs::rename(laptop.f.vault.join("elsewhere"), &tasks).expect("mount");
    laptop.run(&["daemon", "stop"]);
    laptop.once();
    assert!(laptop.path("open", "t-HUB1").is_file());
}

#[test]
fn a_broken_or_doubled_file_is_reported_and_never_deleted_or_overwritten() {
    let laptop = Laptop::new();
    let broken = laptop.new_task("Broken");
    let doubled = laptop.new_task("Doubled");
    laptop.once();
    let good = laptop.read("open", &broken);
    std::fs::write(laptop.path("open", &broken), "half a save").expect("break");
    let copy = laptop.f.vault.join("tasks/open/copy.md");
    std::fs::copy(laptop.path("open", &doubled), &copy).expect("copy");
    let hub_text = task(&broken, "Hub edit", "open");
    laptop.hub.state().put(&broken, Some(hub_text));

    let report = laptop.once();
    assert_eq!(report["sent"], 0, "{report}");
    assert_eq!(report["written"], 0, "{report}");
    assert_eq!(report["unsynced"], 2, "{report}");
    let skipped = report["skipped"].to_string();
    assert!(
        skipped.contains(&broken) && skipped.contains("two files"),
        "{skipped}"
    );
    assert_eq!(laptop.hub.state().keys().len(), 2);
    assert_eq!(laptop.read("open", &broken), "half a save");

    // Repaired, it receives the record the cursor kept.
    std::fs::write(laptop.path("open", &broken), good).expect("repair");
    std::fs::remove_file(copy).expect("remove");
    laptop.once();
    assert!(laptop.read("open", &broken).contains("Hub edit"));
}

#[test]
fn hub_data_that_is_not_a_valid_record_is_refused_and_passed() {
    let laptop = Laptop::new();
    {
        let mut hub = laptop.hub.state();
        hub.put("t-../../escape", Some(task("t-x", "Escape", "open")));
        hub.put("t-LIAR", Some(task("t-OTHER", "Wrong id", "open")));
        hub.put("t-JUNK", Some("not a task".to_string()));
        hub.put("conflict/../../x.md", Some("x".to_string()));
        hub.put("todoist/../../x", Some("x".to_string()));
    }
    let report = laptop.once();
    assert_eq!(
        report["skipped"].as_array().map(Vec::len),
        Some(5),
        "{report}"
    );
    assert!(laptop.task_files().is_empty());
    assert!(!laptop.f.dir.path().join("escape.md").exists());
    assert_eq!(
        laptop.once()["skipped"],
        json!([]),
        "the cursor passed them"
    );
}

#[test]
fn a_refused_change_keeps_the_local_text() {
    let laptop = Laptop::new();
    let id = laptop.new_task("Mine");
    laptop
        .hub
        .state()
        .refuse
        .insert(id.clone(), "no such owner".to_string());
    laptop
        .hub
        .state()
        .put(&id, Some(task(&id, "Theirs", "open")));
    let report = laptop.once();
    assert!(
        report["skipped"].to_string().contains("no such owner"),
        "{report}"
    );
    assert!(laptop.read("open", &id).contains("Mine"));
}

/// The hub holds another task under the id a task made offline got.
fn collide(laptop: &Laptop) -> String {
    let id = laptop.new_task("Mine");
    let other = task(&id, "The hub's other task", "open");
    laptop.hub.state().put(&id, Some(other));
    id
}

fn assert_both(laptop: &Laptop, id: &str, mine: &str) {
    let renamed = format!("{id}NEW");
    let mut expected = [
        format!("tasks/open/{id}.md"),
        format!("tasks/open/{renamed}.md"),
    ];
    expected.sort();
    assert_eq!(laptop.task_files(), expected);
    assert!(laptop.read("open", id).contains("The hub's other task"));
    assert!(laptop.read("open", &renamed).contains(mine));
    assert_eq!(laptop.hub.state().keys().len(), 2);
    assert!(laptop
        .hub
        .state()
        .text(&renamed)
        .expect("hub")
        .contains(mine));
}

#[test]
fn a_renamed_task_leaves_the_laptop_with_both_tasks() {
    let laptop = Laptop::new();
    let id = collide(&laptop);
    let report = laptop.once();
    assert_eq!(report["renamed"][0]["to"], format!("{id}NEW"), "{report}");
    assert_both(&laptop, &id, "Mine");
    assert_eq!(laptop.once()["sent"], 0);
}

#[test]
fn a_renamed_task_edited_during_the_pass_is_not_duplicated() {
    let laptop = Laptop::new();
    let id = collide(&laptop);
    let editor = laptop.path("open", &id);
    laptop.hub.state().during_sync = Some(Box::new(move || retitle(&editor, "Mine", "Typed")));
    laptop.once();
    laptop.once();
    assert_both(&laptop, &id, "Typed");
    laptop.assert_settles();
    assert_both(&laptop, &id, "Typed");
}

#[test]
fn a_renamed_task_survives_a_lost_reply() {
    let laptop = Laptop::new();
    let id = collide(&laptop);
    laptop.hub.state().drop_reply = true;
    assert_ne!(laptop.run(&["sync", "--once"]).code, 0);
    laptop.once();
    assert_both(&laptop, &id, "Mine");
}

#[test]
fn large_vaults_go_in_batches_and_pages() {
    let laptop = Laptop::new();
    for i in 0..205 {
        let id = format!("t-L{i:03}");
        let path = laptop.path("open", &id);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, task(&id, "Local", "open")).expect("write");
    }
    for i in 0..5 {
        let id = format!("t-H{i}");
        laptop.hub.state().put(&id, Some(task(&id, "Hub", "open")));
    }
    laptop.hub.state().page = 3;
    laptop.hub.state().batches.clear();
    let report = laptop.once();
    assert_eq!(report["sent"], 205, "{report}");
    assert_eq!(report["written"], 5, "{report}");
    assert_eq!(laptop.hub.state().batches[..2], [200, 5]);
    assert_eq!(laptop.hub.state().keys().len(), 210);
    let again = laptop.once();
    assert_eq!(
        (&again["sent"], &again["written"]),
        (&json!(0), &json!(0)),
        "{again}"
    );
}

#[test]
fn kept_versions_are_listed_resolved_and_dropped_on_the_hub() {
    let laptop = Laptop::new();
    let id = laptop.new_task("Current");
    laptop.once();
    let other = laptop.read("open", &id).replace("Current", "Other");
    let (a, b) = (format!("{id}.aaaa.md"), format!("{id}.bbbb.md"));
    for name in [&a, &b] {
        let key = format!("conflict/{name}");
        laptop.hub.state().put(&key, Some(other.clone()));
    }
    laptop.once();
    let listed = laptop.json(&["sync", "conflicts"]);
    assert_eq!(
        listed["conflicts"].as_array().map(Vec::len),
        Some(2),
        "{listed}"
    );
    assert_eq!(listed["conflicts"][0]["title"], "Other");

    laptop.json(&["sync", "resolve", &a, "--keep", "current"]);
    assert!(laptop.read("open", &id).contains("Current"));
    let written = laptop.json(&["sync", "resolve", &b, "--keep", "other"]);
    assert_eq!(written["written"], id.as_str());
    assert!(laptop.read("open", &id).contains("Other"));

    laptop.once();
    assert_eq!(laptop.hub.state().keys(), std::slice::from_ref(&id));
    assert!(laptop.hub.state().text(&id).expect("hub").contains("Other"));
    assert_ne!(
        laptop
            .run(&["sync", "resolve", "../x.md", "--keep", "other"])
            .code,
        0
    );
}

#[test]
fn linking_hands_todoist_over_and_unlinking_takes_it_back() {
    let config = format!("{CONFIG}[todoist]\nprojects = [\"Work\"]\n");
    let laptop = Laptop::unlinked(&config);
    let dir = laptop.f.vault.join(".shards/todoist");
    std::fs::create_dir_all(dir.join("deleted")).expect("mkdir");
    std::fs::write(dir.join("101.json"), "{\"base\":1}").expect("base");
    std::fs::write(dir.join("deleted/9.json"), "{}").expect("deletion mark");
    // Together too large for one request.
    for name in ["201.json", "202.json"] {
        std::fs::write(dir.join(name), "x".repeat(600_000)).expect("large base");
    }
    std::fs::write(dir.join("status.json"), "{}").expect("status");
    laptop.new_task("Linked");
    let done = laptop.setup();
    assert_eq!(done["todoist"], true, "{done}");
    {
        let hub = laptop.hub.state();
        assert!(hub.todoist_enabled);
        assert_eq!(
            hub.todoist_files.keys().collect::<Vec<_>>(),
            ["101", "201", "202", "deleted/9"]
        );
        let uploads = |r: &&String| *r == "PUT /sync/todoist/files";
        assert_eq!(hub.requests.iter().filter(uploads).count(), 2);
        let at = |request: &str| hub.requests.iter().position(|r| r == request);
        assert!(at("POST /sync") < at("PUT /sync/todoist/files"));
        assert!(at("PUT /sync/todoist/files") < at("PUT /sync/todoist"));
    }
    // Running it again meets the refusal of an enabled hub and finishes.
    laptop.setup();

    for args in [&["todoist", "pull"][..], &["todoist", "sync", "--dry-run"]] {
        let run = laptop.run(args);
        assert_ne!(run.code, 0, "{args:?}");
        assert!(run.stderr.contains("linked to a hub"), "{}", run.stderr);
    }
    let asked = laptop.json(&["todoist", "sync"]);
    assert_eq!(asked["requested"], "hub");
    assert!(laptop
        .hub
        .state()
        .requests
        .contains(&"POST /sync/todoist/run".to_string()));

    // The hub's Todoist files are mirrored.
    let record = "{\"base\":2}".to_string();
    laptop.hub.state().put("todoist/102", Some(record.clone()));
    laptop
        .hub
        .state()
        .put("todoist/deleted/8", Some(record.clone()));
    laptop.once();
    assert!(dir.join("deleted/8.json").exists());
    assert_eq!(
        std::fs::read_to_string(dir.join("102.json")).expect("mirror"),
        record
    );

    laptop.hub.state().requests.clear();
    laptop.json(&["sync", "unlink"]);
    assert!(!laptop.hub.state().todoist_enabled);
    assert_eq!(
        laptop.hub.state().requests,
        ["PUT /sync/todoist", "POST /sync"]
    );
    let config = std::fs::read_to_string(&laptop.f.config).expect("config");
    assert!(
        !config.contains("[sync]") && config.contains("[todoist]"),
        "{config}"
    );
    let run = laptop.run(&["sync", "--once"]);
    assert_eq!(run.code, 2);
    assert!(run.stderr.contains("not linked"), "{}", run.stderr);
}

#[test]
fn a_token_is_printed_once_and_the_agent_joins_the_roster() {
    let config = format!("{CONFIG}[tasks]\ncollections = [\"lennard\"]\n");
    let laptop = Laptop::unlinked(&config);
    laptop.setup();
    let made = laptop.json(&["sync", "token", "create", "claude-cloud", "--read-only"]);
    assert_eq!(made["token"], "shards_secret_2", "{made}");
    assert_eq!(made["added_to_collections"], true, "{made}");
    assert_eq!(
        made["mcp_json"]["mcpServers"]["shards"]["url"],
        format!("{}/mcp", laptop.hub.url())
    );
    assert!(!made["mcp_json"].to_string().contains("shards_secret"));
    let config = std::fs::read_to_string(&laptop.f.config).expect("config");
    assert!(config.contains("claude-cloud") && !config.contains("shards_secret"));
    // The roster is part of the daemon's authority.
    laptop.run(&["daemon", "stop"]);

    let list = laptop.run(&["sync", "token", "list"]);
    assert_eq!(list.code, 0, "{}", list.stderr);
    assert!(list.stdout.contains("claude-cloud") && !list.stdout.contains("shards_secret"));
    assert_eq!(laptop.run(&["sync", "token", "revoke", "id-2"]).code, 0);
    assert!(laptop
        .hub
        .state()
        .requests
        .contains(&"DELETE /admin/tokens/id-2".to_string()));

    let wrong = laptop
        .f
        .cmd()
        .env("SHARDS_HUB_ADMIN_SECRET", "wrong-secret-77")
        .args(["sync", "token", "list"])
        .output()
        .expect("run");
    let stderr = String::from_utf8_lossy(&wrong.stderr);
    assert!(
        stderr.contains("GET /admin/tokens returned HTTP 401"),
        "{stderr}"
    );
    assert!(!stderr.contains("wrong-secret-77"), "{stderr}");
}

#[test]
fn setup_needs_an_owner_and_a_safe_address() {
    let laptop = Laptop::unlinked("[core]\nvault_path = \"{VAULT}\"\n");
    let url = laptop.hub.url();
    let run = laptop.run(&["sync", "setup", "--hub", &url]);
    assert!(run.stderr.contains("[core].me"), "{}", run.stderr);
    let run = laptop.run(&["sync", "setup", "--hub", "http://hub.example.com"]);
    assert!(run.stderr.contains("https://"), "{}", run.stderr);
    assert!(laptop.hub.state().requests.is_empty());
}

/// The `/sync` bodies that carried changes.
fn sent_bodies(laptop: &Laptop) -> Vec<Json> {
    let hub = laptop.hub.state();
    let with_changes = |b: &&Json| b["changes"].as_array().is_some_and(|c| !c.is_empty());
    hub.bodies.iter().filter(with_changes).cloned().collect()
}

#[test]
fn a_lost_reply_is_asked_again_unchanged_before_new_edits_are_sent() {
    let laptop = Laptop::new();
    let id = laptop.new_task("Draft");
    laptop.once();
    let path = laptop.path("open", &id);
    retitle(&path, "Draft", "First");
    laptop.hub.state().bodies.clear();
    laptop.hub.state().drop_reply = true;
    assert_ne!(laptop.run(&["sync", "--once"]).code, 0);
    let saved = laptop.f.vault.join(".shards/sync/request.json");
    assert!(saved.is_file());

    retitle(&path, "First", "Second");
    laptop.once();
    let bodies = sent_bodies(&laptop);
    assert_eq!(bodies[0], bodies[1], "resent as it was");
    assert_ne!(bodies[2]["request"], bodies[1]["request"]);
    // The verdict of the first made it the base of the second.
    let base = bodies[2]["changes"][0]["base"].as_str().expect("base");
    assert!(base.contains("First"), "{base}");
    assert!(laptop
        .hub
        .state()
        .text(&id)
        .expect("hub")
        .contains("Second"));
    assert!(laptop.read("open", &id).contains("Second"));
    assert!(!saved.exists());
}

#[test]
fn undoing_a_delete_whose_reply_was_lost_brings_the_task_back() {
    let laptop = Laptop::new();
    let id = laptop.new_task("Undo me");
    laptop.once();
    let path = laptop.path("open", &id);
    let bytes = std::fs::read(&path).expect("read");
    std::fs::remove_file(&path).expect("delete");
    laptop.hub.state().drop_reply = true;
    assert_ne!(laptop.run(&["sync", "--once"]).code, 0);
    std::fs::write(&path, bytes).expect("undo");

    laptop.hub.state().bodies.clear();
    laptop.once();
    laptop.once();
    assert!(path.is_file(), "the undone task was trashed again");
    assert!(laptop.hub.state().text(&id).is_some());
    let bodies = sent_bodies(&laptop);
    assert_eq!(bodies[1]["changes"][0]["base"], Json::Null, "a new task");
}

#[test]
fn a_task_retitled_after_the_reply_to_its_rename_was_lost_is_not_duplicated() {
    let laptop = Laptop::new();
    let id = collide(&laptop);
    laptop.hub.state().drop_reply = true;
    assert_ne!(laptop.run(&["sync", "--once"]).code, 0);
    retitle(&laptop.path("open", &id), "Mine", "Better");
    laptop.once();
    laptop.once();
    assert_both(&laptop, &id, "Better");
}

#[test]
fn a_hub_that_renames_everything_removes_nothing() {
    let laptop = Laptop::new();
    let ids: Vec<String> = (0..3).map(|i| laptop.new_task(&format!("T{i}"))).collect();
    laptop.once();
    for id in &ids {
        retitle(&laptop.path("open", id), "title: T", "title: Edited ");
    }
    let before: Vec<String> = ids.iter().map(|id| laptop.read("open", id)).collect();
    laptop.hub.state().rename_to = Some(ids[0].clone());
    let report = laptop.once();
    assert_eq!(laptop.task_files().len(), 3, "{report}");
    for (id, text) in ids.iter().zip(before) {
        assert_eq!(laptop.read("open", id), text);
    }
    assert_eq!(report["renamed"], json!([]), "{report}");
    assert!(report["skipped"].to_string().contains("another file here"));
}

#[test]
fn new_tasks_follow_a_renamed_task_and_synced_ones_do_not() {
    let laptop = Laptop::new();
    let old = laptop.new_task("Mine");
    let synced = format!("{}[[{old}]]\n", task("t-SYNCED", "Knows the hub's", "open"));
    laptop.hub.state().put("t-SYNCED", Some(synced));
    laptop.once();
    laptop.hub.state().records.remove(&old);
    std::fs::remove_dir_all(laptop.f.vault.join(".shards/sync/base/task")).expect("unsync");
    std::fs::create_dir_all(laptop.f.vault.join(".shards/sync/base/task")).expect("mkdir");
    let base = json!({ "rev": 1, "text": laptop.read("open", "t-SYNCED") });
    let at = laptop.f.vault.join(".shards/sync/base/task/t-SYNCED.json");
    std::fs::write(at, base.to_string()).expect("base");
    let other = task(&old, "The hub's other task", "open");
    laptop.hub.state().put(&old, Some(other));
    let needs = task("t-NEEDS", "Needs mine", "open").replace(
        "related: []",
        &format!("related: []\nparent: {old}\nblocked_by: [{old}]"),
    );
    std::fs::write(
        laptop.path("open", "t-NEEDS"),
        needs + &format!("[[{old}]]\n"),
    )
    .expect("write");

    laptop.once();
    laptop.once();
    let new = format!("{old}NEW");
    let followed = laptop.read("open", "t-NEEDS");
    assert!(followed.contains(&format!("parent: {new}")), "{followed}");
    assert!(followed.contains(&format!("[[{new}]]")), "{followed}");
    assert!(!followed.contains(&format!("{old}\n")), "{followed}");
    assert!(laptop
        .read("open", "t-SYNCED")
        .contains(&format!("[[{old}]]")));
    let hub = laptop.hub.state().text("t-NEEDS").expect("hub");
    assert!(hub.contains(&format!("parent: {new}")), "{hub}");
}

#[test]
fn moving_between_folders_never_replaces_another_file() {
    let laptop = Laptop::new();
    let text = task("t-AAAA", "Moves", "open");
    laptop.hub.state().put("t-AAAA", Some(text));
    laptop.once();
    let weekly = laptop.path("open", "Weekly");
    std::fs::rename(laptop.path("open", "t-AAAA"), &weekly).expect("rename");
    let precious = task("t-BBBB", "Precious", "done");
    std::fs::create_dir_all(laptop.path("done", "x").parent().expect("parent")).expect("mkdir");
    std::fs::write(laptop.path("done", "Weekly"), &precious).expect("other");
    laptop.once();

    let done = task("t-AAAA", "Moves", "done");
    laptop.hub.state().put("t-AAAA", Some(done.clone()));
    laptop.once();
    assert_eq!(laptop.read("done", "Weekly"), precious);
    assert_eq!(laptop.read("done", "t-AAAA"), done);
    assert!(!weekly.exists());
}

#[test]
fn a_file_that_cannot_be_read_is_not_a_delete() {
    let laptop = Laptop::new();
    let ids: Vec<String> = (0..3).map(|i| laptop.new_task(&format!("T{i}"))).collect();
    laptop.once();
    let mine = laptop.path("open", "My task");
    std::fs::rename(laptop.path("open", &ids[0]), &mine).expect("rename");
    laptop.once();

    // Latin-1, empty and over the size limit, all under the name the base remembers.
    let good = std::fs::read(&mine).expect("read");
    let mut latin = good.clone();
    latin.extend_from_slice(b"caf\xe9\n");
    for bytes in [latin, Vec::new(), vec![b'x'; 5 * 1024 * 1024]] {
        std::fs::write(&mine, bytes).expect("break");
        let report = laptop.once();
        assert_eq!(report["sent"], 0, "{report}");
        assert_eq!(laptop.hub.state().keys().len(), 3, "{report}");
    }

    // Nothing says whose this is, so no delete goes out while it is there.
    std::fs::write(&mine, good).expect("repair");
    let unknown = laptop.path("open", "Untitled");
    std::fs::write(&unknown, "").expect("empty");
    std::fs::remove_file(laptop.path("open", &ids[1])).expect("delete");
    let report = laptop.once();
    assert_eq!(report["held_deletes"], json!([ids[1]]), "{report}");
    assert!(report["skipped"].to_string().contains("cannot tell"));
    assert_eq!(laptop.hub.state().keys().len(), 3);

    std::fs::remove_file(unknown).expect("remove");
    laptop.once();
    assert_eq!(laptop.hub.state().keys().len(), 2);
}

const TODOIST: &str = "[todoist]\nprojects = [\"Work\"]\n";

#[test]
fn a_second_laptop_leaves_the_hubs_todoist_to_the_one_that_turned_it_on() {
    let config = format!("{CONFIG}{TODOIST}");
    let first = Laptop::unlinked(&config);
    first.setup();
    let second = Laptop::joined(&first.hub, &config);
    second.setup();
    assert!(first.hub.state().todoist_enabled);

    let done = second.json(&["sync", "unlink"]);
    assert!(done["notice"]
        .as_str()
        .expect("notice")
        .contains("background"));
    assert!(first.hub.state().todoist_enabled, "left running");
    let text = std::fs::read_to_string(&second.f.config).expect("config");
    assert!(text.contains("background = false"), "{text}");

    let done = first.json(&["sync", "unlink"]);
    assert_eq!(done["notice"], Json::Null);
    assert!(!first.hub.state().todoist_enabled);
    let text = std::fs::read_to_string(&first.f.config).expect("config");
    assert!(!text.contains("background = false"), "{text}");
}

/// The hub would take a linked task it never got for a deleted one, and close its item.
#[test]
fn setup_leaves_todoist_off_until_the_hub_has_every_task() {
    let laptop = Laptop::unlinked(&format!("{CONFIG}[todoist]\nprojects = [\"Work\"]\n"));
    let dir = laptop.f.vault.join(".shards/todoist");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(dir.join("555.json"), "{}").expect("base");
    let id = laptop.new_task("Linked");
    let copy = laptop.path("open", &format!("{id} 2"));
    std::fs::copy(laptop.path("open", &id), &copy).expect("a sync client's copy");
    let refused = laptop.new_task("Refused");
    laptop.hub.state().poison = Some(refused.clone());

    let url = laptop.hub.url();
    let setup = ["sync", "setup", "--hub", &url, "--device", "air"];
    let run = laptop.run(&setup);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    for named in [id.as_str(), &refused, "two files carry this id"] {
        assert!(run.stderr.contains(named), "{}", run.stderr);
    }
    assert!(laptop.hub.state().todoist_files.is_empty());
    assert!(!laptop.hub.state().todoist_enabled);
    let run = laptop.run(&["todoist", "sync"]);
    assert_eq!(run.code, 2, "{}", run.stdout);
    assert!(run.stderr.contains("off on the hub"), "{}", run.stderr);

    std::fs::remove_file(&copy).expect("remove the copy");
    laptop.hub.state().poison = None;
    let done = laptop.setup();
    assert_eq!(done["todoist"], true, "{done}");
    assert_eq!(laptop.hub.state().keys().len(), 2);
    assert!(laptop.hub.state().todoist_files.contains_key("555"));
    assert!(laptop.hub.state().todoist_enabled);
}

#[test]
fn setup_says_when_the_hub_gets_no_todoist_timer() {
    let laptop = Laptop::unlinked(&format!("{CONFIG}[todoist]\n"));
    assert_eq!(laptop.setup()["todoist_repeats"], true);
    assert_eq!(laptop.hub.state().todoist_interval, Some(300));
    // `--force` switches background sync off, and linking again keeps that.
    laptop.json(&["sync", "unlink", "--force"]);
    let url = laptop.hub.url();
    let run = laptop.run(&["sync", "setup", "--hub", &url, "--device", "air"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(laptop.hub.state().todoist_interval, Some(0));
    assert!(run.stdout.contains("background = true"), "{}", run.stdout);
}

#[test]
fn setup_stops_before_uploading_items_the_hub_holds_under_other_ids() {
    let laptop = Laptop::unlinked(CONFIG);
    let imported = |id: &str, item: usize| {
        task(id, "Imported", "open")
            .replace("related: []", &format!("related: []\ntodoist_id: '{item}'"))
    };
    std::fs::create_dir_all(laptop.path("open", "x").parent().expect("parent")).expect("mkdir");
    for i in 0..7 {
        laptop.hub.state().put(
            &format!("t-HUB{i}"),
            Some(imported(&format!("t-HUB{i}"), i)),
        );
        let id = format!("t-MINE{i}");
        std::fs::write(laptop.path("open", &id), imported(&id, i)).expect("write");
    }
    let url = laptop.hub.url();
    let run = laptop.run(&["sync", "setup", "--hub", &url, "--device", "air"]);
    assert_eq!(run.code, 2, "{}", run.stderr);
    assert!(run.stderr.contains("7 tasks"), "{}", run.stderr);
    assert!(run.stderr.contains("t-MINE4") && !run.stderr.contains("t-MINE5"));
    assert_eq!(laptop.hub.state().keys().len(), 7, "nothing uploaded");
    let config = std::fs::read_to_string(&laptop.f.config).expect("config");
    assert!(!config.contains("[sync]"), "{config}");
}

/// The refused request must not be asked again first, or the delete that makes room never goes out.
#[test]
fn a_full_hub_still_takes_a_delete() {
    let laptop = Laptop::new();
    let old = laptop.new_task("Old");
    laptop.once();
    laptop.hub.state().full = true;
    let new = laptop.new_task("No room");
    let refused = laptop.run(&["sync", "--once"]);
    assert_ne!(refused.code, 0);
    assert!(
        refused.stderr.contains("storage is full"),
        "{}",
        refused.stderr
    );
    std::fs::remove_file(laptop.path("open", &new)).expect("give up on the new one");
    std::fs::remove_file(laptop.path("open", &old)).expect("make room");
    assert_eq!(laptop.once()["sent"], 1);
    assert_eq!(laptop.hub.state().text(&old), None);
}

fn status_of(laptop: &Laptop) -> Json {
    laptop.json(&["sync", "status"])
}

fn saved_request(laptop: &Laptop) -> bool {
    laptop.f.vault.join(".shards/sync/request.json").exists()
}

/// The hub failing on one change must not stop the others, in either direction.
#[test]
fn a_change_the_hub_cannot_store_is_left_alone_and_the_rest_goes_on() {
    let laptop = Laptop::new();
    let bad = laptop.new_task("Poison");
    let good = laptop.new_task("Fine");
    laptop.hub.state().poison = Some(bad.clone());
    let theirs = "t-AGENT001";
    let text = task(theirs, "From an agent", "open");
    laptop.hub.state().put(theirs, Some(text));

    let run = laptop.run(&["sync", "--once", "--json"]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert!(run.stderr.contains(&bad), "{}", run.stderr);
    assert!(run.stdout.contains("HTTP 500"), "{}", run.stdout);
    assert!(laptop.hub.state().text(&good).is_some());
    assert!(laptop.read("open", theirs).contains("From an agent"));
    assert!(laptop.read("open", &bad).contains("Poison"));
    assert!(!saved_request(&laptop), "a refused request is not kept");
    let status = status_of(&laptop);
    assert_eq!(status["refused"][0]["what"], bad.as_str(), "{status}");
    assert_eq!(status["unsynced"], 1, "{status}");

    laptop.hub.state().poison = None;
    assert_eq!(laptop.once()["sent"], 1);
    assert!(laptop.hub.state().text(&bad).is_some());
    assert_eq!(status_of(&laptop)["refused"], json!([]));
}

/// Deletes make the room, so a new task in the same batch must not hold them back.
#[test]
fn a_full_hub_takes_the_deletes_of_a_batch_and_names_what_it_refused() {
    let laptop = Laptop::new();
    let old = laptop.new_task("Old");
    laptop.once();
    laptop.hub.state().full = true;
    std::fs::remove_file(laptop.path("open", &old)).expect("make room");
    let new = laptop.new_task("No room");
    laptop.hub.state().batches.clear();

    let run = laptop.run(&["sync", "--once"]);
    assert_ne!(run.code, 0);
    assert!(run.stderr.contains("storage is full"), "{}", run.stderr);
    assert!(run.stderr.contains(&new), "{}", run.stderr);
    assert_eq!(laptop.hub.state().text(&old), None, "the delete went out");
    assert_eq!(laptop.hub.state().text(&new), None);
    // A request that only fetches, the delete alone, and one more fetch. The refused requests,
    // the pair and the new task alone, never arrived.
    assert_eq!(laptop.hub.state().batches, [0, 1, 0]);
    assert!(!saved_request(&laptop));
}

#[test]
fn a_plain_failure_keeps_the_request_and_a_marked_one_on_replay_does_not_stop_sync() {
    let laptop = Laptop::new();
    let id = laptop.new_task("Waiting");
    laptop.hub.state().crash = true;
    assert_ne!(laptop.run(&["sync", "--once"]).code, 0);
    assert!(saved_request(&laptop), "it may have been stored");

    // The replay is refused with the mark: the request is dropped and the pass ends.
    laptop.hub.state().crash = false;
    laptop.hub.state().poison = Some(id.clone());
    let run = laptop.run(&["sync", "--once"]);
    assert_eq!(run.code, 2, "{}", run.stderr);
    assert!(!saved_request(&laptop));
    laptop.hub.state().poison = None;
    assert_eq!(laptop.once()["sent"], 1);
}

#[test]
fn setup_asks_for_a_token_without_expiry_and_a_refused_one_says_to_run_setup() {
    let laptop = Laptop::new();
    assert_eq!(
        laptop.hub.state().created,
        [json!({ "device": "air", "days": null })]
    );
    laptop.hub.state().tokens[0].1 = "revoked".to_string();
    let run = laptop.run(&["sync", "--once"]);
    assert_ne!(run.code, 0);
    assert!(
        run.stderr.contains("HTTP 401") && run.stderr.contains("shards sync setup"),
        "{}",
        run.stderr
    );
}

#[test]
fn setup_stops_before_anything_when_the_device_name_is_taken() {
    let first = Laptop::new();
    let mut second = Laptop::joined(&first.hub, CONFIG);
    second.device = "air";
    second.new_task("Mine");
    let url = first.hub.url();
    first.hub.state().requests.clear();

    let run = second.run(&["sync", "setup", "--hub", &url, "--device", "air"]);
    assert_eq!(run.code, 2, "{}", run.stderr);
    assert!(
        run.stderr.contains("--device") && run.stderr.contains("/admin/tokens/id-1"),
        "{}",
        run.stderr
    );
    assert_eq!(first.hub.state().requests, ["GET /admin/tokens"]);
    let config = std::fs::read_to_string(&second.f.config).expect("config");
    assert!(!config.contains("[sync]"), "{config}");

    // The laptop that owns the name runs setup again as often as it likes.
    first.setup();
    second.device = "mini";
    second.setup();
}

#[test]
fn a_claim_of_a_task_the_hub_already_closed_fails_and_names_the_state() {
    for state in ["done", "cancelled"] {
        let laptop = Laptop::new();
        let id = laptop.new_task("Contested");
        laptop.once();
        laptop.hub.state().closes = Some(state);
        let run = laptop.run(&["--owner", "lennard", "task", "claim", &id, "--json"]);
        assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
        assert!(
            run.stderr.contains("task_closed") && run.stderr.contains(&format!("already {state}")),
            "{}{}",
            run.stdout,
            run.stderr
        );
        assert!(laptop.path("done", &id).exists());
    }
}

#[test]
fn unlink_without_a_hub_needs_force_and_says_what_stays_behind() {
    let config = format!("{CONFIG}[todoist]\nprojects = [\"Work\"]\n");
    let laptop = Laptop::unlinked(&config);
    laptop.setup();
    let id = laptop.new_task("Kept");
    laptop.hub.state().tokens.clear();

    let run = laptop.run(&["sync", "unlink"]);
    assert_ne!(run.code, 0);
    assert!(run.stderr.contains("--force"), "{}", run.stderr);

    laptop.hub.state().requests.clear();
    let done = laptop.json(&["sync", "unlink", "--force"]);
    let notice = done["notice"].as_str().expect("notice");
    for said in ["token stays valid", "Todoist", "1 local changes"] {
        assert!(notice.contains(said), "{notice}");
    }
    assert!(laptop.hub.state().requests.is_empty());
    assert!(laptop.read("open", &id).contains("Kept"));
    let text = std::fs::read_to_string(&laptop.f.config).expect("config");
    assert!(
        !text.contains("[sync]") && text.contains("background = false"),
        "{text}"
    );
}

/// `open` is what a recurring finish on the hub leaves: the task, with no holder.
#[test]
fn next_claim_finding_only_tasks_the_hub_closed_is_an_empty_queue() {
    for state in ["done", "cancelled", "deleted", "open"] {
        let laptop = Laptop::new();
        laptop.new_task("First");
        laptop.new_task("Second");
        laptop.once();
        laptop.hub.state().closes = Some(state);
        let run = laptop.run(&["--owner", "lennard", "task", "next", "--claim"]);
        assert_eq!(run.code, 3, "{state}: {}{}", run.stdout, run.stderr);
        assert!(run.stderr.contains("no ready task"), "{}", run.stderr);
    }
}

#[test]
fn next_claim_goes_on_past_a_task_the_hub_left_without_a_holder() {
    let laptop = Laptop::new();
    laptop.new_task("One");
    laptop.new_task("Two");
    laptop.once();
    let first = laptop.json(&["task", "next"])["id"].clone();
    let first = first.as_str().expect("id").to_string();
    laptop.hub.state().closes = Some("open");
    laptop.hub.state().closes_only = Some(first.clone());
    let got = laptop.json(&["--owner", "lennard", "task", "next", "--claim"]);
    assert_ne!(got["id"], first.as_str(), "{got}");
    assert!(got.get("claim").is_none(), "{got}");
}

/// No verb finds a renamed file, but it must not make a full queue look empty.
#[test]
fn next_claim_goes_past_renamed_files_and_names_one_when_nothing_else_is_ready() {
    let laptop = Laptop::new();
    let ids: Vec<String> = (0..5).map(|n| laptop.new_task(&format!("T{n}"))).collect();
    laptop.once();
    let mut order = Vec::new();
    for _ in &ids {
        let id = laptop.json(&["task", "next"])["id"].clone();
        let id = id.as_str().expect("id").to_string();
        let kept = laptop.f.vault.join(format!("{id}.kept"));
        std::fs::rename(laptop.path("open", &id), &kept).expect("hide");
        order.push((id, kept));
    }
    for (n, (id, kept)) in order.iter().enumerate() {
        let name = if n < 4 {
            format!("renamed {n}")
        } else {
            id.clone()
        };
        std::fs::rename(kept, laptop.path("open", &name)).expect("show");
    }
    let got = laptop.json(&["--owner", "lennard", "task", "next", "--claim"]);
    assert_eq!(got["id"], order[4].0.as_str());
    let run = laptop.run(&["--owner", "lennard", "task", "next", "--claim"]);
    assert_eq!(run.code, 3, "{}", run.stderr);
    assert!(
        order[..4].iter().any(|(id, _)| run.stderr.contains(id)),
        "{}",
        run.stderr
    );
}

/// Exit 3 tells an agent that the queue is drained, so a conflict it can retry comes first.
#[test]
fn next_claim_reports_a_conflict_even_when_a_renamed_file_follows() {
    let laptop = Laptop::new();
    laptop.new_task("One");
    let two = laptop.new_task("Two");
    laptop.once();
    let first = laptop.json(&["task", "next"])["id"].clone();
    let first = first.as_str().expect("id").to_string();
    let second = if first == two {
        laptop
            .task_files()
            .iter()
            .find(|f| !f.contains(&two))
            .map(|f| laptop.f.vault.join(f))
            .expect("file")
    } else {
        laptop.path("open", &two)
    };
    std::fs::rename(second, laptop.path("open", "renamed")).expect("rename");
    laptop.f.write(
        &format!("tasks/.locks/{first}.lock"),
        &std::process::id().to_string(),
    );
    let run = laptop.run(&["--owner", "lennard", "task", "next", "--claim"]);
    assert_eq!(run.code, 4, "{}", run.stderr);
}

#[test]
fn a_claim_the_hub_left_without_a_holder_fails() {
    let laptop = Laptop::new();
    let id = laptop.new_task("Recurring");
    laptop.once();
    laptop.hub.state().closes = Some("open");
    let run = laptop.run(&["--owner", "lennard", "task", "claim", &id, "--json"]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("task_closed"), "{}", run.stderr);
    assert!(run.stderr.contains("pick another task"), "{}", run.stderr);
}

#[test]
fn an_unanswered_claim_says_it_is_tentative_to_a_person() {
    let laptop = Laptop::new();
    let id = laptop.new_task("Offline");
    laptop.once();
    laptop.hub.state().crash = true;
    let run = laptop.run(&["--owner", "lennard", "task", "claim", &id]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stderr.contains("claim is tentative"), "{}", run.stderr);
}

#[test]
fn a_created_token_is_printed_even_when_the_roster_cannot_be_written() {
    let config = format!("{CONFIG}[tasks]\ncollections = [\"lennard\"]\n");
    let laptop = Laptop::unlinked(&config);
    laptop.setup();
    let path = laptop.f.config.clone();
    let good = std::fs::read_to_string(&path).expect("config");
    for json_out in [true, false] {
        std::fs::write(&path, &good).expect("config");
        let broken = path.clone();
        laptop.hub.state().during_sync = Some(Box::new(move || {
            std::fs::write(broken, "not toml [").expect("break the config");
        }));
        let mut args = vec!["sync", "token", "create", "claude-cloud"];
        args.extend(json_out.then_some("--json"));
        let run = laptop.run(&args);
        assert_ne!(run.code, 0, "{}", run.stdout);
        let secret = laptop.hub.state().tokens.last().expect("token").1.clone();
        assert!(run.stdout.contains(&secret), "{}{}", run.stdout, run.stderr);
        assert!(
            run.stderr.contains("claude-cloud") && run.stderr.contains("[tasks].collections"),
            "{}",
            run.stderr
        );
        assert!(!run.stderr.contains(&secret), "{}", run.stderr);
        if json_out {
            let value: Json = serde_json::from_str(run.stdout.trim()).expect("one JSON object");
            assert_eq!(value["added_to_collections"], false);
        }
    }
}

#[test]
fn keeping_the_other_version_replaces_a_file_renamed_by_hand() {
    let laptop = Laptop::new();
    let id = laptop.new_task("Current");
    laptop.once();
    let other = laptop.read("open", &id).replace("Current", "Other");
    std::fs::rename(laptop.path("open", &id), laptop.path("open", "My title")).expect("rename");
    let name = format!("{id}.aaaa.md");
    let key = format!("conflict/{name}");
    laptop.hub.state().put(&key, Some(other));
    laptop.once();
    laptop.json(&["sync", "resolve", &name, "--keep", "other"]);
    assert_eq!(laptop.task_files(), ["tasks/open/My title.md"]);
    assert!(laptop.read("open", "My title").contains("Other"));
    assert_eq!(laptop.once()["skipped"], json!([]));
}

#[test]
fn a_sync_flag_beside_a_subcommand_is_a_usage_error() {
    let laptop = Laptop::new();
    for args in [
        &["sync", "--once", "status"][..],
        &["sync", "--once", "--allow-deletes", "status"],
    ] {
        let run = laptop.run(args);
        assert_eq!(run.code, 2, "{args:?}: {}{}", run.stdout, run.stderr);
    }
    for args in [
        &["sync", "status", "--json"][..],
        &["--json", "sync", "status"],
        &["sync", "status", "--quiet"],
        &["sync", "--once", "--json"],
        &["sync", "--json", "--once"],
    ] {
        let run = laptop.run(args);
        assert_eq!(run.code, 0, "{args:?}: {}", run.stderr);
    }
}

#[test]
fn a_second_laptops_setup_adds_its_members_to_the_hubs() {
    let roster = |names: &str| format!("{CONFIG}[tasks]\ncollections = [{names}]\n");
    let first = Laptop::unlinked(&roster("\"lennard\", \"anna\""));
    first.setup();
    let members = || first.hub.state().vault.as_ref().expect("vault")["members"].clone();
    Laptop::joined(&first.hub, CONFIG).setup();
    assert_eq!(members(), json!(["lennard", "anna"]));
    let mut third = Laptop::joined(&first.hub, &roster("\"lennard\", \"bo\""));
    third.device = "studio";
    for _ in 0..2 {
        third.setup();
        assert_eq!(members(), json!(["lennard", "anna", "bo"]));
    }
    // The hub refuses two spellings of one name, so the latest one replaces it.
    let mut fourth = Laptop::joined(&first.hub, &roster("\"Anna\""));
    fourth.device = "book";
    fourth.setup();
    assert_eq!(members(), json!(["lennard", "Anna", "bo"]));
}
