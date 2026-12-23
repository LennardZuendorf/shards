//! Seeded simulation: two or three laptops run the real `sync::pass::run` over HTTP against an
//! in-process hub that calls the real `sync::hub::apply` and does what the Worker does around it
//! (records.ts and vault.ts: revisions, tombstones, paging, repeated requests). Faults: lost
//! replies, edits while a request is in flight, a cursor that was not saved, small pages, skewed
//! mtimes, equal ids, undone deletes. At the end every vault must be equal and no text that was
//! not deleted on purpose may be lost or doubled.
//!
//! `SIM_SEEDS=500 SIM_FROM=1 SIM_STEPS=60 SIM_FEATURES=rhcdukl SIM_LOG=1 cargo test --test
//! sync_sim -- --nocapture`. Features: r = lost replies, h = edits in flight, c = cursor not
//! saved, d = deletes, u = undo of a delete, k = skewed mtimes, l = managed line removed.
//!
//! A seed fixes the actions, not the ids or the clock, so a failing seed may need a few runs.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use serde_json::{json, Value as Json};
use shards::config::{load_config, Config};
use shards::domain::tasks::{self, NewTask, Terminal, UpdateTask};
use shards::domain::AppendOpts;
use shards::sync::client::Client;
use shards::sync::pass::{self, Options, Report};
use shards::sync::{hub, record, Change, Verdict};

type Hook = Box<dyn FnOnce() + Send>;

const EPOCH: &str = "sim";

struct Rec {
    rev: u64,
    path: String,
    last: Option<String>,
    gone: bool,
}

struct HubState {
    cfg: Config,
    root: PathBuf,
    stored: BTreeMap<String, String>,
    records: BTreeMap<String, Rec>,
    /// The last request id and verdicts per device.
    seen: BTreeMap<String, (String, Json)>,
    page: usize,
    drop_reply: bool,
    hook: Option<Hook>,
}

fn files(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for sub in ["open", "done", ".conflicts"] {
        for e in std::fs::read_dir(root.join(sub))
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || !name.ends_with(".md") {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(e.path()) {
                out.insert(format!("{sub}/{name}"), text);
            }
        }
    }
    out
}

fn key_of(path: &str) -> String {
    match path.strip_prefix(".conflicts/") {
        Some(n) => format!("conflict/{n}"),
        None => path
            .split('/')
            .nth(1)
            .unwrap()
            .trim_end_matches(".md")
            .to_string(),
    }
}

impl HubState {
    fn head(&self) -> u64 {
        self.records.values().map(|r| r.rev).max().unwrap_or(0)
    }
    /// records.ts `revise`
    fn commit(&mut self) {
        let now = files(&self.root);
        let mut changed: BTreeMap<String, (Option<String>, Option<String>)> = BTreeMap::new();
        for (p, t) in &now {
            if self.stored.get(p) != Some(t) {
                changed.entry(key_of(p)).or_default().0 = Some(p.clone());
            }
        }
        for p in self.stored.keys() {
            if !now.contains_key(p) {
                changed.entry(key_of(p)).or_default().1 = Some(p.clone());
            }
        }
        let mut rev = self.head();
        for (key, (w, r)) in changed {
            rev += 1;
            let path = w.or_else(|| now.keys().find(|p| key_of(p) == key).cloned());
            let rec = match path {
                Some(path) => Rec {
                    rev,
                    path,
                    last: None,
                    gone: false,
                },
                None => {
                    let p = r.unwrap();
                    Rec {
                        rev,
                        last: self.stored.get(&p).cloned(),
                        path: p,
                        gone: true,
                    }
                }
            };
            self.records.insert(key, rec);
        }
        self.stored = now;
    }
    fn text(&self, key: &str) -> Option<&String> {
        self.records
            .get(key)
            .filter(|r| !r.gone)
            .and_then(|r| self.stored.get(&r.path))
    }
    /// vault.ts `merge`: apply, give what the hub kept against a change a revision.
    fn merge(&mut self, mut changes: Vec<Change>) -> Json {
        for c in &mut changes {
            c.deleted = self
                .records
                .get(&c.key)
                .filter(|r| r.gone)
                .and_then(|r| r.last.clone());
        }
        let before = self.head();
        let results = hub::apply(&self.cfg, &changes).unwrap();
        self.commit();
        for outcome in &results {
            if matches!(
                outcome.verdict,
                Verdict::Invalid { .. } | Verdict::Renamed { .. }
            ) {
                continue;
            }
            let sent = changes
                .iter()
                .find(|c| c.key == outcome.key)
                .and_then(|c| c.text.as_ref());
            let next = self.head() + 1;
            if self.text(&outcome.key) != sent {
                if let Some(rec) = self.records.get_mut(&outcome.key) {
                    if rec.rev <= before {
                        rec.rev = next;
                    }
                }
            }
        }
        json!(results)
    }
    fn sync(&mut self, device: &str, body: &Json) -> (u16, Json) {
        let since = body["since"].as_u64().unwrap();
        if body["epoch"].as_str().is_some_and(|e| e != EPOCH) {
            return (409, json!({"kind": "other_hub"}));
        }
        if since > self.head() {
            return (409, json!({"kind": "cursor_ahead"}));
        }
        let mut results = json!([]);
        if let Some(id) = body["request"].as_str() {
            results = match self.seen.get(device) {
                Some((last, results)) if last == id => results.clone(),
                _ => {
                    let results =
                        self.merge(serde_json::from_value(body["changes"].clone()).unwrap());
                    self.seen
                        .insert(device.to_string(), (id.to_string(), results.clone()));
                    results
                }
            };
        }
        let mut rows: Vec<(&String, &Rec)> =
            self.records.iter().filter(|(_, r)| r.rev > since).collect();
        rows.sort_by_key(|(_, r)| r.rev);
        let more = rows.len() > self.page;
        rows.truncate(self.page);
        let rev = if more {
            rows.last().unwrap().1.rev
        } else {
            self.head()
        };
        let records: Vec<Json> = rows
            .iter()
            .map(|(k, r)| json!({"key": k, "rev": r.rev, "text": self.text(k)}))
            .collect();
        (
            200,
            json!({"rev": rev, "epoch": EPOCH, "results": results, "records": records, "more": more}),
        )
    }
}

fn serve(stream: TcpStream, state: &Mutex<HubState>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let (mut len, mut device) = (0, String::new());
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
            break;
        }
        let h = h.to_ascii_lowercase();
        if let Some(v) = h.strip_prefix("content-length:") {
            len = v.trim().parse().unwrap();
        }
        if let Some(v) = h.strip_prefix("authorization:") {
            device = v.trim().to_string();
        }
    }
    let mut buf = vec![0; len];
    reader.read_exact(&mut buf).unwrap();
    let body: Json = serde_json::from_slice(&buf).unwrap_or(Json::Null);
    let (status, reply, hook, dropped) = {
        let mut s = state.lock().unwrap();
        let (st, r) = s.sync(&device, &body);
        (st, r, s.hook.take(), std::mem::take(&mut s.drop_reply))
    };
    if let Some(h) = hook {
        h();
    }
    if dropped {
        return;
    }
    let text = reply.to_string();
    let mut stream = stream;
    let _ = write!(stream, "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
}

fn vault(dir: &Path, name: &str, sync: &str) -> Config {
    std::env::set_var("SHARDS_TRASH", "vault");
    let base = dir.join(name);
    std::fs::create_dir_all(base.join("vault/tasks/open")).unwrap();
    std::fs::create_dir_all(base.join("vault/tasks/done")).unwrap();
    let config = base.join("config.toml");
    std::fs::write(
        &config,
        format!(
            "[core]\nvault_path = {:?}\ntimezone = \"UTC\"\n[tasks]\ncollections = []\n{sync}",
            base.join("vault")
        ),
    )
    .unwrap();
    load_config(Some(&config), None).unwrap()
}

struct World {
    _dir: tempfile::TempDir,
    url: String,
    hub: Arc<Mutex<HubState>>,
    laptops: Vec<Config>,
}

impl World {
    fn new(n: usize, page: usize) -> World {
        let dir = tempfile::tempdir().unwrap();
        let cfg = vault(dir.path(), "hub", "");
        let root = root(&cfg);
        let hub = Arc::new(Mutex::new(HubState {
            cfg,
            root,
            stored: BTreeMap::new(),
            records: BTreeMap::new(),
            seen: BTreeMap::new(),
            page,
            drop_reply: false,
            hook: None,
        }));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let shared = hub.clone();
        std::thread::spawn(move || {
            for s in listener.incoming().flatten() {
                serve(s, &shared);
            }
        });
        let laptops = (0..n)
            .map(|i| {
                vault(
                    dir.path(),
                    &format!("lap{i}"),
                    &format!("[sync]\nhub = \"{url}\"\ndevice = \"lap{i}\"\n"),
                )
            })
            .collect();
        World {
            _dir: dir,
            url,
            hub,
            laptops,
        }
    }
    fn pass(&self, i: usize) -> Result<Report, String> {
        let client = Client::new(&self.url, &format!("lap{i}"), Duration::from_secs(20));
        pass::run(
            &self.laptops[i],
            &client,
            Options {
                allow_deletes: true,
            },
        )
        .map_err(|e| e.to_string())
    }
    fn settle(&self) {
        for _ in 0..4 {
            for i in 0..self.laptops.len() {
                let r = self.pass(i);
                assert!(r.is_ok(), "{r:?}");
            }
        }
    }
    fn hub_files(&self) -> BTreeMap<String, String> {
        files(&self.hub.lock().unwrap().root)
    }
    fn lap(&self, i: usize) -> BTreeMap<String, String> {
        files(&root(&self.laptops[i]))
    }
    fn on_hub<T>(&self, f: impl FnOnce(&Config) -> T) -> T {
        let mut h = self.hub.lock().unwrap();
        let out = f(&h.cfg.clone());
        h.commit();
        out
    }
    fn differences(&self) -> Vec<String> {
        let hub = self.hub_files();
        let mut out = vec![];
        for i in 0..self.laptops.len() {
            let lap = self.lap(i);
            for (p, t) in &hub {
                match lap.get(p) {
                    None => out.push(format!("lap{i} lacks {p}")),
                    Some(l) if !record::same(l, t) && l != t => {
                        out.push(format!("lap{i} differs {p}\n--hub\n{t}--lap\n{l}"))
                    }
                    _ => {}
                }
            }
            for p in lap.keys() {
                if !hub.contains_key(p) {
                    out.push(format!("hub lacks {p} of lap{i}"));
                }
            }
        }
        out
    }
}

fn root(cfg: &Config) -> PathBuf {
    cfg.vault().join("tasks")
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 11) as usize % n
    }
}

#[derive(Default)]
struct Book {
    next: usize,
    live: BTreeSet<String>,
    /// Removals per token not yet undone: an undo takes back only its own.
    gone: BTreeMap<String, usize>,
    bin: Vec<(usize, String, String)>,
    log: Vec<String>,
}

fn tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| w.starts_with("tok") && w.len() > 3)
        .map(str::to_string)
        .collect()
}

/// One random action of one vault. `who == 9` is the hub. Raw file edits only happen on laptops.
fn act(cfg: &Config, who: usize, rng: &mut Rng, book: &Mutex<Book>, features: &str) {
    let mut b = book.lock().unwrap();
    b.next += 1;
    let tok = format!("tok{}x", b.next);
    let dir = root(cfg);
    let all: Vec<(String, String)> = files(&dir).into_iter().collect();
    let mut task_files: Vec<_> = all
        .iter()
        .filter(|(p, _)| !p.starts_with('.'))
        .cloned()
        .collect();
    // By title, so a seed picks the same task whatever its id came out as.
    task_files.sort_by_key(|(_, text)| {
        text.lines()
            .find(|l| l.starts_with("title:"))
            .map(str::to_string)
    });
    let me = format!("agent{who}");
    let op = rng.below(18);
    if task_files.is_empty() || op == 0 {
        let recur = (rng.below(3) == 0).then(|| "FREQ=DAILY".to_string());
        let due = recur.as_ref().map(|_| "2026-12-01".to_string());
        let body = if rng.below(2) == 0 {
            b.live.insert(tok.clone());
            format!("first {tok}\n\nmid line\n\nlast line")
        } else {
            String::new()
        };
        let t = tasks::create(
            cfg,
            &format!("Task {}", b.next),
            NewTask {
                body,
                recur,
                due,
                ..NewTask::default()
            },
        );
        b.log.push(format!("{who} create {:?}", t.map(|t| t.id)));
        return;
    }
    let (path, text) = task_files[rng.below(task_files.len())].clone();
    let id = key_of(&path);
    let full = dir.join(&path);
    let raw = |new: String, rng: &mut Rng| {
        std::fs::write(&full, new).unwrap();
        if features.contains('k') {
            let now = SystemTime::now();
            let at = match rng.below(4) {
                0 => now + Duration::from_secs(7200),
                1 => now - Duration::from_secs(7200),
                _ => now,
            };
            std::fs::File::options()
                .write(true)
                .open(&full)
                .unwrap()
                .set_modified(at)
                .unwrap();
        }
    };
    let name;
    let mut res = String::new();
    match op {
        1 | 2 => {
            name = "append";
            b.live.insert(tok.clone());
            res = format!(
                "{:?}",
                tasks::append(cfg, &id, &tok, AppendOpts::default()).map(|_| ())
            );
        }
        3 => {
            name = "section";
            b.live.insert(tok.clone());
            res = format!(
                "{:?}",
                tasks::append(
                    cfg,
                    &id,
                    &tok,
                    AppendOpts {
                        section: Some("Progress".into()),
                        ..Default::default()
                    }
                )
                .map(|_| ())
            );
        }
        4 => {
            name = "tag";
            let _ = tasks::update(
                cfg,
                &id,
                UpdateTask {
                    tags: Some(format!("a,{tok}")),
                    ..Default::default()
                },
            );
        }
        5 => {
            name = "title";
            let _ = tasks::update(
                cfg,
                &id,
                UpdateTask {
                    title: Some(format!("Title {}", b.next)),
                    ..Default::default()
                },
            );
        }
        6 => {
            name = "priority";
            let p = ["high", "low", "urgent"][rng.below(3)];
            let _ = tasks::update(
                cfg,
                &id,
                UpdateTask {
                    priority: Some(p.into()),
                    ..Default::default()
                },
            );
        }
        7 => {
            name = "claim";
            res = format!(
                "{:?}",
                tasks::claim(cfg, &id, &me, false).map(|_| ()).is_ok()
            );
        }
        8 => {
            name = "release";
            let _ = tasks::release(cfg, &id, &me, true);
        }
        9 => {
            name = "finish";
            b.live.insert(tok.clone());
            let r = tasks::terminate(cfg, &id, Terminal::Finish, Some(&tok), Some(&me));
            if !files(&dir).values().any(|t| t.contains(&tok)) {
                b.live.remove(&tok);
            }
            res = format!("{:?}", r.is_ok());
        }
        10 => {
            name = "cancel";
            let _ = tasks::terminate(cfg, &id, Terminal::Cancel, None, Some(&me));
        }
        11 => {
            name = "reopen";
            let _ = tasks::update(
                cfg,
                &id,
                UpdateTask {
                    status: Some("open".into()),
                    ..Default::default()
                },
            );
        }
        12 if features.contains('d') && rng.below(2) == 0 => {
            name = "delete";
            std::fs::remove_file(&full).unwrap();
            for t in tokens(&text) {
                *b.gone.entry(t).or_default() += 1;
            }
            b.bin.push((who, path.clone(), text.clone()));
        }
        13 if who != 9 => {
            name = "ed-append";
            b.live.insert(tok.clone());
            raw(format!("{}\n{tok}\n", text.trim_end()), rng);
        }
        14 if who != 9 => {
            name = "ed-line";
            let mut lines: Vec<String> = text.trim_end().lines().map(str::to_string).collect();
            let start = lines.iter().skip(1).position(|l| l == "---").unwrap() + 4;
            if lines.len() > start {
                let at = start + rng.below(lines.len() - start);
                for t in tokens(&lines[at]) {
                    *b.gone.entry(t).or_default() += 1;
                }
                b.live.insert(tok.clone());
                lines[at] = format!("edited {tok}");
                raw(lines.join("\n") + "\n", rng);
            }
        }
        15 if who != 9 => {
            name = "ed-tick";
            raw(text.replacen("- [ ] ", "- [x] ", 1), rng);
        }
        16 if who != 9 && features.contains('l') => {
            name = "ed-drop-line";
            let kept: Vec<&str> = text.lines().filter(|l| !l.starts_with("- [")).collect();
            raw(kept.join("\n") + "\n", rng);
        }
        17 if who != 9 && features.contains('u') => {
            name = "undo";
            if let Some(at) = b.bin.iter().rposition(|(w, ..)| *w == who) {
                let (_, p, t) = b.bin.remove(at);
                if !task_files.iter().any(|(q, _)| key_of(q) == key_of(&p)) {
                    std::fs::write(dir.join(&p), &t).unwrap();
                    for k in tokens(&t) {
                        if let Some(n) = b.gone.get_mut(&k) {
                            *n = n.saturating_sub(1);
                        }
                    }
                }
            }
        }
        _ => {
            name = "none";
        }
    }
    b.log.push(format!("{who} {name} {id} {tok} {res}"));
}

/// features: r=lost replies, h=edits in flight, c=cursor not saved, d=deletes, u=undo of a delete, k=skewed mtimes, l=managed line removed
fn simulate(seed: u64, steps: usize, features: &str) -> Result<(), String> {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let w = World::new(2 + rng.below(2), [2, 7, 500][rng.below(3)]);
    let book = Arc::new(Mutex::new(Book::default()));
    for _ in 0..steps {
        let i = rng.below(w.laptops.len());
        match rng.below(10) {
            0..=3 => act(&w.laptops[i], i, &mut rng, &book, features),
            4..=6 => w.on_hub(|cfg| act(cfg, 9, &mut rng, &book, features)),
            _ => {
                {
                    let mut h = w.hub.lock().unwrap();
                    if features.contains('r') && rng.below(4) == 0 {
                        h.drop_reply = true;
                    }
                    if features.contains('h') && rng.below(3) == 0 {
                        let (cfg, bk, f, s) = (
                            w.laptops[i].clone(),
                            book.clone(),
                            features.to_string(),
                            rng.next(),
                        );
                        h.hook = Some(Box::new(move || act(&cfg, i, &mut Rng(s | 1), &bk, &f)));
                    }
                }
                let cur = w.laptops[i].vault().join(".shards/sync/cursor.json");
                let before = std::fs::read(&cur).ok();
                let r = w.pass(i);
                if features.contains('c') && rng.below(5) == 0 {
                    if let Some(b) = before {
                        std::fs::write(&cur, b).unwrap();
                    }
                }
                let mut h = w.hub.lock().unwrap();
                h.hook = None;
                h.drop_reply = false;
                book.lock().unwrap().log.push(format!(
                    "{i} PASS {:?}",
                    r.map(|r| (r.sent, r.written, r.removed, r.conflicts, r.skipped))
                ));
            }
        }
    }
    w.settle();
    let mut bad = w.differences();
    let b = book.lock().unwrap();
    let hub = w.hub_files();
    let removed = |t: &String| b.gone.get(t).is_some_and(|n| *n > 0);
    for t in b.live.iter().filter(|t| !removed(t)) {
        if !hub.values().any(|text| tokens(text).contains(t)) {
            bad.push(format!("LOST {t}"));
        }
    }
    for t in &b.live {
        let mut n = 0;
        for (p, text) in &hub {
            if !p.starts_with('.') {
                n += tokens(text).iter().filter(|x| *x == t).count();
            }
        }
        if n > 1 {
            bad.push(format!("DUPLICATED {t} x{n}"));
        }
    }
    if bad.is_empty() {
        return Ok(());
    }
    Err(format!(
        "seed {seed}: {}\n{}",
        bad.join("\n"),
        if std::env::var("SIM_LOG").is_ok() {
            b.log.join("\n")
        } else {
            String::new()
        }
    ))
}

fn number(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn run(features: &str, seeds: u64) {
    let features = std::env::var("SIM_FEATURES").unwrap_or(features.into());
    let from = number("SIM_FROM", 1);
    let mut failed = Vec::new();
    for seed in from..from + number("SIM_SEEDS", seeds) {
        if let Err(e) = simulate(seed, number("SIM_STEPS", 60) as usize, &features) {
            println!("{e}\n");
            failed.push(seed);
        }
    }
    assert!(
        failed.is_empty(),
        "features {features}: seeds {failed:?} failed"
    );
}

#[test]
fn laptops_and_hub_converge_without_losing_text() {
    run("rhcdukl", 60);
}
