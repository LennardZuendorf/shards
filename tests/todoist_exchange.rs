//! `shards::todoist::sync_with`: a sync whose HTTP exchange the caller supplies.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use shards::config::{load_config, Config};
use shards::mcp::tools::Server;
use shards::mcp::ToolProfile;
use shards::todoist::status::Source;
use shards::todoist::{sync_with, Exchange, ExchangeReply, SyncOptions, SyncOutcome, SyncReport};

const PROJECTS: &str = "/api/v1/projects";
const SECTIONS: &str = "/api/v1/sections";
const TASKS: &str = "/api/v1/tasks";
const COMPLETED: &str = "/api/v1/tasks/completed/by_completion_date";

struct Vault {
    _dir: tempfile::TempDir,
    root: PathBuf,
    config: PathBuf,
}

impl Vault {
    fn new() -> Vault {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("vault");
        std::fs::create_dir_all(&root).expect("create vault");
        let root = std::fs::canonicalize(root).expect("canonical vault");
        let config = dir.path().join("config.toml");
        // The token variable is one nothing sets, so a resolved token is impossible to get.
        let body = format!(
            "[core]\nvault_path = \"{}\"\nagent = \"test-agent\"\n\n\
             [todoist]\nprojects = [\"Work\"]\ntoken_env = \"SHARDS_EXCHANGE_TEST_UNSET\"\n",
            root.display()
        );
        std::fs::write(&config, body).expect("write config");
        Vault {
            _dir: dir,
            root,
            config,
        }
    }

    fn cfg(&self) -> Config {
        load_config(Some(&self.config), Some(&self.root)).expect("load config")
    }

    fn sync(&self, fake: &Rc<Fake>) -> shards::Result<SyncReport> {
        let outcome = sync_with(
            &self.cfg(),
            &self.config,
            SyncOptions::new(Source::Cli, false),
            Box::new(Handle(Rc::clone(fake))),
        )?;
        match outcome {
            SyncOutcome::Done(report) => Ok(*report),
            SyncOutcome::Busy => panic!("nothing else is syncing"),
        }
    }

    /// The one task file whose text contains `needle`.
    fn task_file(&self, needle: &str) -> PathBuf {
        let mut found: Vec<PathBuf> = markdown_files(&self.root.join("tasks"))
            .into_iter()
            .filter(|path| {
                std::fs::read_to_string(path)
                    .expect("read task")
                    .contains(needle)
            })
            .collect();
        assert_eq!(found.len(), 1, "one task file holds {needle:?}");
        found.remove(0)
    }
}

fn markdown_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            out.extend(markdown_files(&path));
        } else if path.extension().is_some_and(|ext| ext == "md") {
            out.push(path);
        }
    }
    out
}

type Probe = Box<dyn Fn()>;

/// Todoist held in memory.
#[derive(Default)]
struct Fake {
    tasks: RefCell<Vec<Value>>,
    /// Served by ID only: open in Todoist, but in neither list.
    hidden: RefCell<Vec<Value>>,
    /// `(path, posted)` of every request.
    requests: RefCell<Vec<(String, bool)>>,
    /// Answer every request with this status.
    status: Cell<Option<u16>>,
    /// Runs inside every request, before it is answered.
    probe: RefCell<Option<Probe>>,
}

struct Handle(Rc<Fake>);

impl Exchange for Handle {
    fn exchange(&self, path: &str, payload: Option<&str>) -> Result<ExchangeReply, String> {
        let fake = &self.0;
        fake.requests
            .borrow_mut()
            .push((path.to_string(), payload.is_some()));
        if let Some(probe) = fake.probe.borrow().as_ref() {
            probe();
        }
        if let Some(status) = fake.status.get() {
            return Ok(ExchangeReply {
                status,
                retry_after_secs: None,
                body: None,
            });
        }
        let route = path.split('?').next().unwrap_or(path);
        let (status, body) = match (route, payload) {
            (PROJECTS, None) => (200, json!([{"id": "p1", "name": "Work"}])),
            (SECTIONS | COMPLETED, None) => (200, json!([])),
            (TASKS, None) => (200, Value::Array(fake.tasks.borrow().clone())),
            (_, Some(_)) => (200, json!({})),
            (other, None) => {
                let id = other.rsplit('/').next().unwrap_or_default();
                let found = fake
                    .tasks
                    .borrow()
                    .iter()
                    .chain(fake.hidden.borrow().iter())
                    .find(|task| task["id"] == id)
                    .cloned();
                match found {
                    Some(task) => (200, task),
                    None => (404, json!({})),
                }
            }
        };
        Ok(ExchangeReply {
            status,
            retry_after_secs: None,
            body: Some(body.to_string()),
        })
    }
}

fn remote_task(id: &str, content: &str) -> Value {
    json!({"id": id, "content": content, "project_id": "p1"})
}

fn seeded() -> Rc<Fake> {
    let fake = Fake::default();
    *fake.tasks.borrow_mut() = vec![
        remote_task("101", "Edit me"),
        remote_task("102", "Delete me"),
        remote_task("103", "Drop me"),
    ];
    Rc::new(fake)
}

fn entity_locks(vault: &Path) -> Vec<String> {
    match std::fs::read_dir(vault.join("tasks").join(".locks")) {
        Ok(entries) => entries
            .map(|entry| {
                entry
                    .expect("lock entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

#[test]
fn no_entity_lock_is_held_during_a_todoist_request() {
    let vault = Vault::new();
    let fake = seeded();
    vault.sync(&fake).expect("seeding pull");

    let edited = vault.task_file("Edit me");
    let text = std::fs::read_to_string(&edited).expect("read task");
    std::fs::write(&edited, text.replace("Edit me", "Edited here")).expect("edit task");
    let edited_id = task_id(&text);
    std::fs::remove_file(vault.task_file("Delete me")).expect("delete task");
    let dropped = fake.tasks.borrow_mut().pop().expect("a third task");
    fake.hidden.borrow_mut().push(dropped);
    fake.requests.borrow_mut().clear();

    let probed = Rc::new(Cell::new(0));
    let (cfg, root, count) = (vault.cfg(), vault.root.clone(), Rc::clone(&probed));
    *fake.probe.borrow_mut() = Some(Box::new(move || {
        assert_eq!(entity_locks(&root), Vec::<String>::new());
        let server = Server::for_daemon_request(cfg.clone(), ToolProfile::All, None);
        let started = Instant::now();
        server
            .call_with(
                cfg.clone(),
                "shards_task_append",
                &json!({"task_id": edited_id, "text": "during a request"}),
            )
            .expect("append during a request");
        assert!(started.elapsed() < Duration::from_secs(1));
        count.set(count.get() + 1);
    }));

    let report = vault.sync(&fake).expect("sync");

    assert_eq!(report.failed, Vec::new());
    let requests = fake.requests.borrow();
    assert_eq!(probed.get(), requests.len(), "every request was probed");
    let sent = |path: &str, posted: bool| requests.iter().any(|(p, b)| p == path && *b == posted);
    assert!(sent("/api/v1/tasks/101", true), "an update: {requests:?}");
    assert!(
        sent("/api/v1/tasks/102/close", true),
        "a close: {requests:?}"
    );
    assert!(
        sent("/api/v1/tasks/103", false),
        "a fetch by id: {requests:?}"
    );
}

/// The vault id in a task file's frontmatter.
fn task_id(text: &str) -> String {
    let id = text
        .lines()
        .find_map(|line| line.strip_prefix("id:"))
        .expect("an id in the frontmatter");
    id.trim().trim_matches(['\'', '"']).to_string()
}

#[test]
fn an_injected_exchange_needs_no_token() {
    let vault = Vault::new();
    let outcome = sync_with(
        &vault.cfg(),
        &vault.config,
        SyncOptions::new(Source::Cli, false),
        Box::new(Handle(seeded())),
    )
    .expect("sync without a token");
    assert!(matches!(outcome, SyncOutcome::Done(_)));
}

#[test]
fn a_429_from_an_exchange_with_no_retries_fails_at_once() {
    let vault = Vault::new();
    let fake = seeded();
    fake.status.set(Some(429));

    let error = vault.sync(&fake).expect_err("rate limited");

    assert!(error.to_string().contains("HTTP 429"), "{error}");
    assert_eq!(fake.requests.borrow().len(), 1);
}
