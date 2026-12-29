//! A fake Todoist on loopback: the routes the sync uses, a request log, faults and holds.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

/// What the fake does with one request instead of answering it.
#[derive(Clone)]
pub enum Fault {
    Status(u16, Vec<(&'static str, String)>),
    /// Close the connection without a reply.
    Drop,
    /// Reply 200 with this many bytes.
    Huge(usize),
}

#[derive(Clone)]
pub struct Seen {
    /// `METHOD /path`, without the query.
    pub line: String,
    pub body: Value,
    pub authorization: String,
}

type Faulty = Box<dyn FnMut(&str) -> Option<Fault> + Send>;

struct Hold {
    prefix: String,
    arrived: tokio::sync::oneshot::Sender<()>,
    release: mpsc::Receiver<()>,
}

#[derive(Default)]
struct State {
    tasks: Vec<Value>,
    log: Vec<Seen>,
    fault: Option<Faulty>,
    hold: Option<Hold>,
}

#[derive(Clone)]
pub struct FakeTodoist {
    pub url: String,
    state: Arc<Mutex<State>>,
}

/// A request the fake is holding. Dropping `release` answers it too.
pub struct Held {
    arrived: tokio::sync::oneshot::Receiver<()>,
    release: mpsc::Sender<()>,
}

impl Held {
    pub async fn arrived(&mut self) {
        tokio::time::timeout(Duration::from_secs(10), &mut self.arrived)
            .await
            .expect("the held request never came")
            .unwrap();
    }

    pub fn release(&self) {
        let _ = self.release.send(());
    }
}

pub fn remote(id: &str, content: &str) -> Value {
    json!({
        "id": id, "content": content, "description": "", "project_id": "p1", "priority": 1,
        "labels": [], "checked": false, "completed_at": null,
        "updated_at": "2026-12-01T00:00:00Z"
    })
}

impl FakeTodoist {
    pub fn start(tasks: Vec<Value>) -> FakeTodoist {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(State {
            tasks,
            ..State::default()
        }));
        let shared = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let state = shared.clone();
                std::thread::spawn(move || answer(&stream, &state));
            }
        });
        FakeTodoist { url, state }
    }

    pub fn task(&self, id: &str) -> Value {
        let state = self.state.lock().unwrap();
        state.tasks.iter().find(|t| t["id"] == id).unwrap().clone()
    }

    pub fn log(&self) -> Vec<Seen> {
        self.state.lock().unwrap().log.clone()
    }

    pub fn lines(&self) -> Vec<String> {
        self.log().into_iter().map(|seen| seen.line).collect()
    }

    pub fn posts(&self) -> Vec<String> {
        let mut lines = self.lines();
        lines.retain(|line| line.starts_with("POST "));
        lines
    }

    pub fn clear(&self) {
        self.state.lock().unwrap().log.clear();
    }

    pub fn fault(&self, fault: impl FnMut(&str) -> Option<Fault> + Send + 'static) {
        self.state.lock().unwrap().fault = Some(Box::new(fault));
    }

    pub fn heal(&self) {
        self.state.lock().unwrap().fault = None;
    }

    /// Hold the next request whose line starts with `prefix`.
    pub fn hold(&self, prefix: &str) -> Held {
        let (arrive, arrived) = tokio::sync::oneshot::channel();
        let (release, released) = mpsc::channel();
        self.state.lock().unwrap().hold = Some(Hold {
            prefix: prefix.to_string(),
            arrived: arrive,
            release: released,
        });
        Held { arrived, release }
    }
}

fn answer(stream: &TcpStream, state: &Mutex<State>) {
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    if reader.read_line(&mut first).unwrap_or(0) == 0 {
        return;
    }
    let mut words = first.split(' ');
    let (method, target) = (words.next().unwrap(), words.next().unwrap());
    let path = target.split('?').next().unwrap();
    let line = format!("{method} {path}");
    let (mut length, mut authorization) = (0, String::new());
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        let Some((name, value)) = header.trim_end().split_once(": ") else {
            break;
        };
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.parse().unwrap(),
            "authorization" => authorization = value.to_string(),
            _ => {}
        }
    }
    let mut text = vec![0; length];
    reader.read_exact(&mut text).unwrap();
    let body: Value = serde_json::from_slice(&text).unwrap_or(Value::Null);

    let (fault, hold) = {
        let mut state = state.lock().unwrap();
        state.log.push(Seen {
            line: line.clone(),
            body: body.clone(),
            authorization,
        });
        let fault = state.fault.as_mut().and_then(|fault| fault(&line));
        let held = matches!(&state.hold, Some(hold) if line.starts_with(&hold.prefix));
        (fault, held.then(|| state.hold.take()).flatten())
    };
    if let Some(hold) = hold {
        let _ = hold.arrived.send(());
        let _ = hold.release.recv_timeout(Duration::from_secs(20));
    }
    match fault {
        Some(Fault::Drop) => {}
        Some(Fault::Status(status, headers)) => send(stream, status, &headers, b""),
        Some(Fault::Huge(bytes)) => send(stream, 200, &[], &vec![b' '; bytes]),
        None => {
            let (status, value) = route(&mut state.lock().unwrap().tasks, method, path, &body);
            let text = value.map_or(String::new(), |value| value.to_string());
            send(stream, status, &[], text.as_bytes());
        }
    }
}

fn send(mut stream: &TcpStream, status: u16, headers: &[(&str, String)], body: &[u8]) {
    let mut head = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\nconnection: close\r\n\
         content-length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
}

fn page(results: Vec<Value>) -> (u16, Option<Value>) {
    (200, Some(json!({"results": results, "next_cursor": null})))
}

fn route(tasks: &mut [Value], method: &str, path: &str, body: &Value) -> (u16, Option<Value>) {
    let checked = |want: bool| tasks.iter().filter(move |t| t["checked"] == want).cloned();
    match (method, path) {
        ("GET", "/api/v1/projects") => return page(vec![json!({"id": "p1", "name": "Work"})]),
        ("GET", "/api/v1/sections") => return page(Vec::new()),
        ("GET", "/api/v1/tasks") => return page(checked(false).collect()),
        ("GET", "/api/v1/tasks/completed/by_completion_date") => {
            return page(checked(true).collect())
        }
        _ => {}
    }
    let rest = path.strip_prefix("/api/v1/tasks/").unwrap_or("");
    let (id, verb) = rest.split_once('/').unwrap_or((rest, ""));
    let Some(task) = tasks.iter_mut().find(|t| t["id"] == id) else {
        return (404, None);
    };
    if method == "GET" {
        return (200, Some(task.clone()));
    }
    let task = task.as_object_mut().unwrap();
    let done = |task: &mut serde_json::Map<String, Value>, checked: bool, at: Value| {
        task.insert("checked".into(), checked.into());
        task.insert("completed_at".into(), at);
    };
    match verb {
        "close" => done(task, true, "2026-12-02T00:00:00Z".into()),
        "reopen" => done(task, false, Value::Null),
        _ => {
            for (key, value) in body.as_object().into_iter().flatten() {
                task.insert(key.clone(), value.clone());
            }
        }
    }
    task.insert("updated_at".into(), "2026-12-03T00:00:00Z".into());
    (204, None)
}
