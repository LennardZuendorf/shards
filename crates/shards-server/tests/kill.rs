//! SIGKILL the real server during a sync, restart it, and send the request again.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const SECRET: &str = "0123456789abcdef0123456789abcdef";
const ROUNDS: u32 = 20;
/// Each round appends to this many tasks and creates as many.
const HALF: u32 = 100;

/// A running server. Dropping it sends SIGKILL.
struct Server {
    child: Child,
    port: u16,
}

impl Server {
    fn start(data: &Path) -> Server {
        let mut child = Command::new(env!("CARGO_BIN_EXE_shards-server"))
            .arg("serve")
            .env_clear()
            .env("SHARDS_DATA_DIR", data)
            .env("PORT", "0")
            .env("ADMIN_SECRET", SECRET)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        // `[::]:PORT`, or `0.0.0.0:PORT` on a machine without IPv6.
        let port = line
            .trim()
            .strip_prefix("shards-server listening on ")
            .and_then(|address| address.parse::<SocketAddr>().ok())
            .unwrap_or_else(|| panic!("the server did not start: {line:?}"))
            .port();
        Server { child, port }
    }

    fn send(&self, method: &str, path: &str, bearer: &str, body: &Value) -> TcpStream {
        let body = body.to_string();
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nhost: hub\r\nconnection: close\r\n\
             content-type: application/json\r\nauthorization: Bearer {bearer}\r\n\
             content-length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).unwrap();
        stream
    }

    fn call(&self, method: &str, path: &str, bearer: &str, body: &Value) -> Value {
        let mut reply = String::new();
        self.send(method, path, bearer, body)
            .read_to_string(&mut reply)
            .unwrap();
        let (head, body) = reply.split_once("\r\n\r\n").unwrap();
        let status = head.split(' ').nth(1).unwrap();
        assert!(status.starts_with('2'), "{method} {path}: {status} {body}");
        serde_json::from_str(body).unwrap_or(Value::Null)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Ids whose order mixes new tasks with old ones, so that a partly applied journal does too.
fn id(number: u32) -> String {
    format!("t-{:08x}", number.wrapping_mul(2_654_435_761))
}

fn task(id: &str, body: &str) -> String {
    format!(
        "---\nid: {id}\ntype: task\ntitle: {id}\nstatus: open\npriority: normal\ntags: []\n\
         created: 2026-12-01T00:00:00Z\nupdated: 2026-12-01T00:00:00Z\n---\n\n{body}\n"
    )
}

fn change(id: &str, base: Option<&str>, text: String) -> Value {
    json!({"key": id, "base": base, "text": text, "edited": "2026-12-23T10:00:00Z"})
}

fn open_tasks(data: &Path) -> usize {
    let Ok(entries) = fs::read_dir(data.join("vault/tasks/open")) else {
        return 0;
    };
    entries
        .filter(|entry| {
            let name = entry.as_ref().unwrap().file_name();
            name.to_string_lossy().starts_with("t-")
        })
        .count()
}

fn read_task(data: &Path, id: &str) -> String {
    let path = data.join(format!("vault/tasks/open/{id}.md"));
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Whether the killed server had committed a write that had not wholly reached the volume.
fn journal_pending(data: &Path) -> bool {
    let db = rusqlite::Connection::open(data.join("hub.sqlite")).unwrap();
    let count: i64 = db
        .query_row("SELECT COUNT(*) FROM journal", [], |row| row.get(0))
        .unwrap();
    count > 0
}

/// Every task is there exactly once, with each text given to it exactly once.
fn check_volume(data: &Path, expected: &BTreeMap<String, Vec<String>>, round: u32) {
    assert_eq!(open_tasks(data), expected.len(), "round {round}");
    for folder in ["vault/tasks/done", "vault/tasks/.conflicts"] {
        let extra = fs::read_dir(data.join(folder)).map_or(0, Iterator::count);
        assert_eq!(extra, 0, "round {round}: {folder}");
    }
    for (id, lines) in expected {
        let text = read_task(data, id);
        for line in lines {
            let count = text.matches(line.as_str()).count();
            assert_eq!(count, 1, "round {round}: {line:?} in {id}:\n{text}");
        }
    }
}

#[test]
fn a_killed_server_replays_and_applies_each_request_once() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();

    let server = Server::start(data);
    let vault = json!({"owner": "me", "timezone": "Europe/Berlin"});
    server.call("PUT", "/admin/vault", SECRET, &vault);
    let token = json!({"device": "laptop", "days": null});
    let token = server.call("POST", "/admin/tokens", SECRET, &token)["token"]
        .as_str()
        .unwrap()
        .to_string();

    // The tasks that every round appends to.
    let mut expected: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut changes = Vec::new();
    for number in 0..HALF {
        let id = id(number);
        changes.push(change(&id, None, task(&id, "seeded here.")));
        expected.insert(id, vec!["seeded here.".to_string()]);
    }
    let body = json!({"since": 0, "epoch": null, "request": "seed", "changes": changes});
    let mut head = server.call("POST", "/sync", &token, &body)["rev"]
        .as_u64()
        .unwrap();
    drop(server);

    let (mut unanswered, mut mid_apply) = (0, 0);
    for round in 0..ROUNDS {
        let mut changes = Vec::new();
        for number in 0..HALF {
            let id = id(number);
            let base = read_task(data, &id);
            let line = format!("appended in round {round:02}.");
            changes.push(change(&id, Some(&base), format!("{base}{line}\n")));
            expected.get_mut(&id).unwrap().push(line);
        }
        let before = expected.len();
        for number in 0..HALF {
            let id = id(HALF * (round + 1) + number);
            let line = format!("made in round {round:02}.");
            changes.push(change(&id, None, task(&id, &line)));
            expected.insert(id, vec![line]);
        }
        let keys: Vec<Value> = changes.iter().map(|change| change["key"].clone()).collect();
        let request = format!("round-{round}");
        let body = json!({"since": head, "epoch": null, "request": request, "changes": changes});

        let server = Server::start(data);
        let mut stream = server.send("POST", "/sync", &token, &body);
        if round % 4 == 0 {
            // Early: around the merge and the commit.
            thread::sleep(Duration::from_millis(u64::from(round) * 3));
        } else {
            // During apply: once this many of the new files are on the volume.
            let wanted = before + (round as usize * 7) % 60 + 1;
            let deadline = Instant::now() + Duration::from_secs(60);
            while open_tasks(data) < wanted {
                assert!(Instant::now() < deadline, "round {round}: nothing applied");
                thread::sleep(Duration::from_micros(200));
            }
        }
        drop(server);
        let mut reply = Vec::new();
        // A killed server closes or resets the connection.
        let _ = stream.read_to_end(&mut reply);
        unanswered += u32::from(reply.is_empty());
        mid_apply += u32::from(journal_pending(data));

        // The same request again. A head behind `since` would be refused.
        let server = Server::start(data);
        let reply = server.call("POST", "/sync", &token, &body);
        let results = reply["results"].as_array().unwrap();
        assert_eq!(results.len(), keys.len(), "round {round}");
        for (result, key) in results.iter().zip(&keys) {
            assert_eq!(&result["key"], key, "round {round}");
            // Merged: stored, in the hub's canonical form.
            let status = result["status"].as_str().unwrap();
            assert!(
                matches!(status, "accepted" | "merged"),
                "round {round}: {result}"
            );
        }
        assert_eq!(reply["more"], false, "round {round}");
        for record in reply["records"].as_array().unwrap() {
            let key = record["key"].as_str().unwrap();
            assert!(record["text"].is_string(), "round {round}: {key} deleted");
            assert_eq!(record["text"], read_task(data, key), "round {round}");
        }
        let rev = reply["rev"].as_u64().unwrap();
        assert_eq!(rev, head + u64::from(2 * HALF), "round {round}");
        head = rev;
        check_volume(data, &expected, round);
    }
    println!("killed before a reply: {unanswered}/{ROUNDS}, during apply: {mid_apply}/{ROUNDS}");
    assert!(mid_apply > 0, "no round killed the server during apply");
}
