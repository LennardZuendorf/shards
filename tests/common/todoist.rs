//! A local fake Todoist API shared by the pull and sync integration tests.
//!
//! No network: `FakeTodoist` is a one-thread HTTP/1.1 server on 127.0.0.1 that serves the four
//! endpoints a sync reads, records every POST it accepts, and can inject a 429, a 500 on writes,
//! or an authentication failure.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value as Json};

use super::VaultFixture;

pub const TOKEN: &str = "sentinel-not-a-real-token-7f4a";

// ---------------------------------------------------------------------------------------
// a fake Todoist API
// ---------------------------------------------------------------------------------------

pub type PostHook = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
pub struct State {
    pub projects: Vec<Json>,
    pub sections: Vec<Json>,
    pub tasks: Vec<Json>,
    pub completed: Vec<Json>,
    /// Tasks that exist (or are completed long ago) but are in neither list: served by
    /// `GET /api/v1/tasks/<id>` only. An id found nowhere answers 404, which is how Todoist
    /// reports a deleted task.
    pub hidden: Vec<Json>,
    /// Fail this many POSTs with a 500 (nothing recorded) before serving normally.
    pub fail_posts: usize,
    /// Respond 429 to this many requests before serving normally.
    pub rate_limit: usize,
    /// Force this status on every route (the token-leak test uses 401).
    pub status: Option<u16>,
    pub requests: Vec<String>,
    pub auth: Vec<String>,
    /// `(path, body)` of every POST that was served (not rate limited or forced to fail).
    pub posts: Vec<(String, String)>,
    /// Runs after a POST is recorded and before it is answered, with the request path. Lets a
    /// test change the vault in the middle of a sync.
    pub on_post: Option<PostHook>,
    /// Behave like Todoist for the writes a sync sends: an update changes the task, a close
    /// completes it (a recurring task moves to its next occurrence), and `updated_at` moves.
    /// Off by default, so a test that scripts the remote by hand is not surprised.
    pub simulate: bool,
    /// Todoist ids closed while `simulate` is on, one entry per close, in order.
    pub completions: Vec<String>,
    clock: u32,
}

pub struct FakeTodoist {
    addr: SocketAddr,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl FakeTodoist {
    pub fn new() -> FakeTodoist {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake todoist");
        let addr = listener.local_addr().expect("addr");
        listener.set_nonblocking(true).expect("nonblocking");
        let state = Arc::new(Mutex::new(State::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_state = Arc::clone(&state);
        let thread_stop = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            while !thread_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => serve(stream, &thread_state),
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        FakeTodoist {
            addr,
            state,
            stop,
            handle: Some(handle),
        }
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("fake state")
    }

    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn fixture(&self) -> VaultFixture {
        self.fixture_with_projects(r#"["Work"]"#)
    }

    pub fn fixture_with_projects(&self, projects: &str) -> VaultFixture {
        VaultFixture::with(&format!(
            "[core]\nvault_path = \"{{VAULT}}\"\nagent = \"test-agent\"\n\n\
             [todoist]\nprojects = {projects}\nbase_url = \"{}\"\n",
            self.base_url()
        ))
    }
}

impl Drop for FakeTodoist {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn serve(mut stream: TcpStream, state: &Arc<Mutex<State>>) {
    // `accept()` inherits the listener's O_NONBLOCK flag on BSD/macOS (it does not on Linux), so an
    // accepted stream there would return `WouldBlock` from the first `read_line` whenever the request
    // has not landed yet — the handler would bail out and the client would see "Peer disconnected".
    // The fake server is deliberately blocking, one request per connection.
    if stream.set_nonblocking(false).is_err() {
        return;
    }
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(clone) => clone,
        Err(_) => return,
    });
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut auth = String::new();
    let mut content_length: usize = 0;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("authorization") {
                auth = value.trim().to_string();
            }
            if name.trim().eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut body_bytes = vec![0u8; content_length];
    if content_length > 0 && reader.read_exact(&mut body_bytes).is_err() {
        return;
    }
    let request_body = String::from_utf8_lossy(&body_bytes).into_owned();
    let method = request_line
        .split_whitespace()
        .next()
        .unwrap_or("GET")
        .to_string();
    let path = request_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .to_string();
    let route = path.split('?').next().unwrap_or("/").to_string();

    let mut state = state.lock().expect("fake state");
    state.requests.push(path.clone());
    state.auth.push(auth.clone());
    if state.rate_limit > 0 {
        state.rate_limit -= 1;
        drop(state);
        respond(
            &mut stream,
            429,
            "{\"error\":\"rate limited\"}",
            "Retry-After: 0\r\n",
        );
        return;
    }
    if let Some(status) = state.status {
        // Deliberately echo the credential back: a client that prints a response body fails
        // the leak test.
        let body = format!("{{\"error\":\"unauthorized\",\"echo\":\"{auth}\"}}");
        drop(state);
        respond(&mut stream, status, &body, "");
        return;
    }
    if method == "POST" {
        if state.fail_posts > 0 {
            state.fail_posts -= 1;
            drop(state);
            respond(&mut stream, 500, "{\"error\":\"boom\"}", "");
            return;
        }
        if state.simulate {
            simulate_write(&mut state, &route, &request_body);
        }
        state.posts.push((route.clone(), request_body));
        let hook = state.on_post.clone();
        drop(state);
        if let Some(hook) = hook {
            hook(&route);
        }
        let body = if route == "/api/v1/tasks" {
            json!({"id": "new1"})
        } else {
            json!({})
        };
        respond(&mut stream, 200, &body.to_string(), "");
        return;
    }
    let (status, body) = match route.as_str() {
        "/api/v1/projects" => (200, Json::Array(state.projects.clone())),
        "/api/v1/sections" => (200, Json::Array(state.sections.clone())),
        "/api/v1/tasks" => (200, Json::Array(state.tasks.clone())),
        "/api/v1/tasks/completed/by_completion_date" => {
            // Like Todoist, only completions inside `since..until` are listed.
            let since = query_param(&path, "since")
                .and_then(|raw| chrono::DateTime::parse_from_rfc3339(&raw).ok());
            let inside: Vec<Json> = state
                .completed
                .iter()
                .filter(|task| {
                    let at = task["completed_at"]
                        .as_str()
                        .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok());
                    match (since, at) {
                        (Some(since), Some(at)) => at >= since,
                        _ => true,
                    }
                })
                .cloned()
                .collect();
            (200, Json::Array(inside))
        }
        other => match other.strip_prefix("/api/v1/tasks/") {
            Some(id) if !id.is_empty() && !id.contains('/') => {
                // The by-id endpoint serves active tasks only: a completed task answers 404, the
                // same as a deleted one. `hidden` stands for any task the lists do not show.
                let found = state
                    .tasks
                    .iter()
                    .chain(&state.hidden)
                    .find(|task| task["id"] == id)
                    .cloned();
                match found {
                    Some(task) => (200, task),
                    None => (404, json!({"error": "not found"})),
                }
            }
            _ => (404, json!({"error": "not found"})),
        },
    };
    drop(state);
    respond(&mut stream, status, &body.to_string(), "");
}

/// Apply one accepted write to the fake's tasks, the way Todoist does (see `State::simulate`).
fn simulate_write(state: &mut State, route: &str, body: &str) {
    let Some(rest) = route.strip_prefix("/api/v1/tasks/") else {
        return;
    };
    let (id, action) = rest.split_once('/').unwrap_or((rest, ""));
    state.clock += 1;
    let stamp = format!(
        "2026-11-30T09:{:02}:{:02}Z",
        state.clock / 60,
        state.clock % 60
    );
    let Some(index) = state.tasks.iter().position(|task| task["id"] == id) else {
        return;
    };
    match action {
        "close" => {
            state.completions.push(id.to_string());
            let recurring = state.tasks[index]["due"]["is_recurring"] == json!(true);
            if recurring {
                let date = state.tasks[index]["due"]["date"]
                    .as_str()
                    .and_then(|raw| chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d").ok());
                if let Some(next) = date.and_then(|day| day.succ_opt()) {
                    state.tasks[index]["due"]["date"] = json!(next.to_string());
                }
                state.tasks[index]["updated_at"] = json!(stamp);
            } else {
                let mut done = state.tasks.remove(index);
                done["checked"] = json!(true);
                done["is_completed"] = json!(true);
                done["completed_at"] = json!(chrono::Utc::now().to_rfc3339());
                done["updated_at"] = json!(stamp);
                state.completed.push(done);
            }
        }
        "" => {
            let fields: Json = serde_json::from_str(body).unwrap_or(Json::Null);
            let task = &mut state.tasks[index];
            for key in ["content", "description", "labels", "priority"] {
                if let Some(value) = fields.get(key) {
                    task[key] = value.clone();
                }
            }
            if let Some(date) = fields.get("due_date") {
                let mut due = task["due"].clone();
                if !due.is_object() {
                    due = json!({});
                }
                due["date"] = date.clone();
                task["due"] = due;
            }
            task["updated_at"] = json!(stamp);
        }
        _ => {}
    }
}

/// One decoded query parameter of a request path.
fn query_param(path: &str, key: &str) -> Option<String> {
    let query = path.split_once('?')?.1;
    let raw = query
        .split('&')
        .find_map(|pair| pair.strip_prefix(&format!("{key}=")))?;
    let bytes = raw.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn respond(stream: &mut TcpStream, status: u16, body: &str, extra: &str) {
    let reason = match status {
        200 => "OK",
        401 => "Unauthorized",
        404 => "Not Found",
        429 => "Too Many Requests",
        _ => "Error",
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n{extra}\r\n{body}",
        body.len()
    );
    let _ = stream.flush();
}

pub fn project(id: &str, name: &str) -> Json {
    json!({"id": id, "name": name})
}

pub fn section(id: &str, name: &str, project_id: &str) -> Json {
    json!({"id": id, "name": name, "project_id": project_id})
}

pub fn task(id: &str, content: &str, project_id: &str) -> Json {
    json!({"id": id, "content": content, "project_id": project_id})
}
