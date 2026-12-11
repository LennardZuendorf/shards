//! The CLI as the resident core's default `--json` consumer, proven with the real `shards` and
//! `shards-host` binaries on a cold state: own `HOME`, own `XDG_RUNTIME_DIR`, `shards-host`
//! found beside `shards`.
//!
//! Every test drives child processes only, so the file needs no process-wide environment and
//! runs at default parallelism. Each fixture stops the cores it caused when it drops.

use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde_json::Value as Json;
use shards::core_client::{vault_digest, CoreClient, Shape};
use tempfile::TempDir;

/// `shards-host` beside the `shards` under test, where the CLI's spawn protocol looks first.
/// `cargo test -p shards` does not build another package's binary, so build it once when absent.
fn host_bin() -> PathBuf {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let host = shards_bin().with_file_name("shards-host");
            if !host.is_file() {
                let status = host_build_command()
                    .status()
                    .expect("run cargo build -p shards-host");
                assert!(status.success(), "cargo build -p shards-host failed");
            }
            assert!(
                host.is_file(),
                "no shards-host beside {}",
                shards_bin().display()
            );
            host
        })
        .clone()
}

fn shards_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_shards"))
}

/// `cargo build` for `shards-host` into the target dir, profile and triple that hold the
/// `shards` under test. A wrapper such as `cargo llvm-cov` builds into its own target dir,
/// which a bare nested `cargo build` would miss.
fn host_build_command() -> Command {
    let target_dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .expect("CARGO_TARGET_TMPDIR is <target-dir>/tmp")
        .to_path_buf();
    let profile_dir = shards_bin().parent().unwrap().to_path_buf();
    let mut cmd = Command::new(env!("CARGO"));
    cmd.args([
        "build",
        "--locked",
        "-q",
        "-p",
        "shards-host",
        "--bin",
        "shards-host",
    ])
    .arg("--target-dir")
    .arg(&target_dir)
    .current_dir(env!("CARGO_MANIFEST_DIR"));
    match profile_dir.file_name().and_then(|name| name.to_str()) {
        Some("debug") | None => {}
        Some("release") => {
            cmd.arg("--release");
        }
        Some(profile) => {
            cmd.args(["--profile", profile]);
        }
    }
    if let Some(triple_dir) = profile_dir.parent().filter(|dir| *dir != target_dir) {
        if let Some(triple) = triple_dir.file_name() {
            cmd.arg("--target").arg(triple);
        }
    }
    cmd
}

struct Fixture {
    root: TempDir,
    vault: PathBuf,
    config: PathBuf,
    home: PathBuf,
    runtime: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        Self::with_core("agent = \"test-agent\"\n")
    }

    /// A cold vault whose `[core]` table carries `core_extra` after `vault_path`.
    fn with_core(core_extra: &str) -> Self {
        host_bin();
        // A short root under `/tmp`: the core socket must fit `sun_path`.
        let root = tempfile::Builder::new()
            .prefix("cc-")
            .tempdir_in("/tmp")
            .unwrap();
        let vault = root.path().join("vault");
        let home = root.path().join("home");
        let runtime = root.path().join("rt");
        for dir in [&vault, &home, &runtime] {
            std::fs::create_dir(dir).unwrap();
        }
        let config = root.path().join("config.toml");
        std::fs::write(
            &config,
            format!(
                "[core]\nvault_path = {:?}\n{core_extra}\n[tasks]\ncollections = []\n",
                vault.to_str().unwrap()
            ),
        )
        .unwrap();
        Self {
            root,
            vault,
            config,
            home,
            runtime,
        }
    }

    /// `shards --config <cfg> <args>` under this fixture's environment and `SHARDS_CORE=auto`.
    fn shards(&self) -> Command {
        let mut cmd = Command::new(shards_bin());
        cmd.env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.home)
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .env("XDG_DATA_HOME", self.root.path().join("xdg-data"))
            .env("SHARDS_KEYCHAIN", "none")
            .env("SHARDS_CORE", "auto")
            .arg("--config")
            .arg(&self.config);
        // `env_clear` would drop it, and an instrumented child under `cargo llvm-cov` would then
        // write its profile where the report never looks.
        if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
            cmd.env("LLVM_PROFILE_FILE", profile);
        }
        cmd
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_with(args, &[])
    }

    fn run_with(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut cmd = self.shards();
        for (key, value) in env {
            cmd.env(key, value);
        }
        cmd.args(args).output().expect("run shards")
    }

    fn linked(&self, args: &[&str]) -> Output {
        self.run_with(args, &[("SHARDS_CORE", "off")])
    }

    fn digest(&self) -> String {
        vault_digest(&self.vault).unwrap()
    }

    fn run_dir(&self) -> PathBuf {
        self.home.join(".shards").join("run")
    }

    fn socket(&self) -> PathBuf {
        self.run_dir()
            .join(format!("shards-{}.core.sock", self.digest()))
    }

    fn state_root(&self) -> PathBuf {
        self.runtime.join("shards")
    }

    /// The one core manifest under this fixture's state root, when there is one.
    fn manifest(&self) -> Option<Json> {
        let entries = std::fs::read_dir(self.state_root()).ok()?;
        let mut found = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path().join("core.json");
            if let Ok(text) = std::fs::read_to_string(&path) {
                found.push(serde_json::from_str::<Json>(&text).unwrap());
            }
        }
        assert!(found.len() <= 1, "more than one core manifest: {found:?}");
        found.pop()
    }

    fn core_pid(&self) -> u32 {
        let manifest = self.manifest().expect("a core manifest");
        u32::try_from(manifest["pid"].as_u64().expect("manifest pid")).unwrap()
    }

    /// Every live `shards-host --service` process serving this fixture's vault.
    fn service_pids(&self) -> Vec<u32> {
        let vault = self.vault.to_string_lossy().to_string();
        processes()
            .into_iter()
            .filter(|(pid, argv)| {
                argv.iter().any(|a| a == "--service")
                    && argv.iter().any(|a| a.contains(&vault))
                    && alive(*pid)
            })
            .map(|(pid, _)| pid)
            .collect()
    }

    /// A client for this vault's core, as the desktop shape (`Host::call`) sees it.
    fn mcp_client(&self) -> CoreClient {
        CoreClient::in_run_dir(&self.vault, self.run_dir()).unwrap()
    }

    /// Create a task linked and return its id.
    fn task(&self, title: &str) -> String {
        let out = self.linked(&["task", "new", title, "--json"]);
        assert!(out.status.success(), "{}", stderr(&out));
        json(&out)["id"].as_str().unwrap().to_string()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if !self.state_root().exists() {
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(20);
        // A core still finishing a held write refuses the shutdown as busy: wait it out.
        while Instant::now() < deadline {
            let status = Command::new(host_bin())
                .env_clear()
                .env("HOME", &self.home)
                .env("XDG_RUNTIME_DIR", &self.runtime)
                .arg("--shutdown")
                .arg("--config")
                .arg(&self.config)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if status.is_ok_and(|s| s.success()) || self.service_pids().is_empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

// Process checks go through POSIX `ps`, so Linux and macOS assert the same things through the
// same code. `ps` joins argv with spaces; that split is exact here because no fixture path
// contains a space (every root is `/tmp/cc-*`). `-ww` stops BSD `ps` cutting long argv.

/// Every process as `(pid, argv)`.
fn processes() -> Vec<(u32, Vec<String>)> {
    ps(&["-ww", "-A", "-o", "pid=,args="])
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let pid = words.next()?.parse().ok()?;
            Some((pid, words.map(str::to_string).collect()))
        })
        .collect()
}

/// `pid`'s argv, or `None` once it has gone.
fn cmdline(pid: u32) -> Option<Vec<String>> {
    let args = ps(&["-ww", "-p", &pid.to_string(), "-o", "args="])?;
    let argv: Vec<String> = args.split_whitespace().map(str::to_string).collect();
    (!argv.is_empty()).then_some(argv)
}

/// `pid` exists and is not a zombie.
fn alive(pid: u32) -> bool {
    ps(&["-p", &pid.to_string(), "-o", "stat="])
        .is_some_and(|stat| !stat.trim().is_empty() && !stat.trim_start().starts_with('Z'))
}

/// `ps <args>`'s stdout, or `None` when `ps` exits non-zero (no such process).
fn ps(args: &[&str]) -> Option<String> {
    let out = Command::new("ps")
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .expect("run ps");
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn json(out: &Output) -> Json {
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {}", stdout(out)))
}

/// The `id` of a successful create, or a panic carrying the child's stderr.
fn created_id(out: &Output) -> String {
    assert!(out.status.success(), "{}", stderr(out));
    json(out)["id"].as_str().expect("a created id").to_string()
}

fn wait_for(what: &str, budget: Duration, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + budget;
    while Instant::now() < deadline {
        if ready() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}

/// (1) The first forwarded `--json` read spawns exactly one core; the second reuses it.
#[test]
fn the_first_json_read_spawns_one_core_and_the_second_reuses_it() {
    let fx = Fixture::new();
    assert!(fx.manifest().is_none(), "cold state");
    assert!(!fx.socket().exists(), "cold state");

    let first = fx.run(&["task", "list", "--json"]);
    assert!(first.status.success(), "{}", stderr(&first));
    assert_eq!(stdout(&first), "{\"tasks\":[],\"total\":0}\n");
    assert_eq!(
        stderr(&first),
        "",
        "a spawned core prints nothing on the client"
    );

    let manifest = fx.manifest().expect("the first call wrote core.json");
    let pid = fx.core_pid();
    assert!(alive(pid), "core pid {pid} from core.json is alive");
    let socket = fx.socket();
    assert_eq!(
        socket.file_name().unwrap().to_str().unwrap().len(),
        "shards-".len() + 12 + ".core.sock".len(),
        "socket is ~/.shards/run/shards-<hash12>.core.sock: {}",
        socket.display()
    );
    assert!(
        std::fs::symlink_metadata(&socket)
            .unwrap()
            .file_type()
            .is_socket(),
        "{} is a socket",
        socket.display()
    );
    assert_eq!(manifest["socket"].as_str(), socket.to_str());
    assert_eq!(fx.service_pids(), vec![pid]);

    let second = fx.run(&["task", "list", "--json"]);
    assert!(second.status.success(), "{}", stderr(&second));
    assert_eq!(stdout(&second), stdout(&first));
    assert_eq!(fx.core_pid(), pid, "the second call reused the core");
    assert_eq!(
        fx.manifest().unwrap()["started_at"],
        manifest["started_at"],
        "no second core started"
    );
    assert_eq!(
        fx.service_pids(),
        vec![pid],
        "exactly one core serves the vault"
    );
}

/// (2) `SHARDS_CORE=off` touches no core state and prints the bytes the core path prints, for
/// a read and for a mutating verb.
#[test]
fn core_off_creates_no_state_and_matches_the_core_bytes() {
    let linked = Fixture::new();
    let a = linked.task("Alpha");
    let blocker = linked.task("Blocker");
    let block = linked.linked(&["task", "block", &a, "--on", &blocker, "--json"]);
    assert!(block.status.success(), "{}", stderr(&block));
    let claim = linked.linked(&["task", "claim", &a, "--json"]);
    assert!(claim.status.success(), "{}", stderr(&claim));

    // The same vault bytes under a second, cold fixture that will use the core.
    let core = Fixture::new();
    for entry in walk(&linked.vault) {
        let rel = entry.strip_prefix(&linked.vault).unwrap();
        let dest = core.vault.join(rel);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::copy(&entry, &dest).unwrap();
    }

    // A read, then a mutating verb: re-claiming an owned claim is a mutation that answers
    // without rewriting, so its bytes are deterministic. Then a write that lands.
    let cases: [Vec<&str>; 3] = [
        vec!["task", "list", "--json"],
        vec!["task", "claim", &a, "--json"],
        vec!["task", "get", &a, "--json"],
    ];
    for args in &cases {
        let off = linked.linked(args);
        let via = core.run(args);
        assert_eq!(off.status.code(), via.status.code(), "{args:?}");
        assert_eq!(stdout(&off), stdout(&via), "stdout of {args:?}");
        assert_eq!(stderr(&off), stderr(&via), "stderr of {args:?}");
    }
    let off = linked.linked(&["task", "append", &a, "one line", "--json"]);
    let via = core.run(&["task", "append", &a, "one line", "--json"]);
    assert!(off.status.success() && via.status.success());
    let mask = |out: &Output| {
        let mut value = json(out);
        value["updated"] = Json::Null;
        value
    };
    assert_eq!(mask(&off), mask(&via), "append payload");
    let body = |fx: &Fixture| json(&fx.linked(&["task", "get", &a, "--json"]))["body"].clone();
    assert!(body(&core).as_str().unwrap().contains("one line"));
    assert_eq!(body(&linked), body(&core), "the same body landed");

    assert!(core.manifest().is_some(), "the core path did use a core");
    assert!(
        !linked.state_root().exists(),
        "SHARDS_CORE=off created {}",
        linked.state_root().display()
    );
    assert!(
        !linked.home.join(".shards").exists(),
        "SHARDS_CORE=off created {}",
        linked.home.join(".shards").display()
    );
}

/// (2b) `search --json` forwards and prints the linked path's exact bytes; the invocations that
/// must stay linked (human output, `--quiet`, `--health`, a CSV `--status` union) create no core.
#[test]
fn search_json_matches_the_linked_bytes_and_linked_invocations_spawn_no_core() {
    let fx = Fixture::new();
    fx.task("Alpha report");
    let beta = fx.linked(&["task", "new", "Beta report", "--tags", "alpha", "--json"]);
    assert!(beta.status.success(), "{}", stderr(&beta));
    // The resident core's watcher materializes every enabled space root when it starts, and a
    // materialized non-legacy root (memories/scratch/assets) turns the per-hit `space` key on.
    // Give both sides the same corpus before taking any baseline: parity is with the linked
    // path at the same moment, not with the vault as it was before a core ever ran.
    for space in ["memories", "scratch", "assets"] {
        std::fs::create_dir_all(fx.vault.join(space)).unwrap();
    }

    // Still in-process: `--json` is the only forward trigger, `--health` answers from another
    // tool, and a CSV `--status` has no single-value schema spelling.
    for args in [
        vec!["search", "alpha"],
        vec!["search", "alpha", "--json", "--quiet"],
        vec!["search", "--json", "--health"],
        vec!["search", "--json", "--status", "open,done"],
    ] {
        let off = fx.linked(&args);
        let auto = fx.run(&args);
        assert_eq!(off.status.code(), auto.status.code(), "{args:?}");
        assert_eq!(stdout(&off), stdout(&auto), "{args:?}");
        assert_eq!(stderr(&off), stderr(&auto), "{args:?}");
    }
    assert!(
        fx.manifest().is_none(),
        "a stay-linked search created a core"
    );

    // Forwarded shapes: a query, a tag pull, the 1:1 filters, and a core-side failure whose
    // envelope and exit code must match the linked path.
    for args in [
        vec!["search", "alpha", "--json"],
        vec!["search", "--json", "--tags", "alpha"],
        vec![
            "search", "--json", "--type", "task", "--status", "open", "--limit", "5",
        ],
        vec!["search", "--json", "--owner", "test-agent"],
        vec!["search", "--json", "--engine", "nope"],
    ] {
        let off = fx.linked(&args);
        let via = fx.run(&args);
        assert_eq!(
            off.status.code(),
            via.status.code(),
            "{args:?}: {}",
            stderr(&via)
        );
        assert_eq!(stdout(&off), stdout(&via), "{args:?}");
        assert_eq!(stderr(&off), stderr(&via), "{args:?}");
    }
    assert!(fx.manifest().is_some(), "the forwarded search used a core");
}

/// (2c) The four graph lenses forward only in their all-flags-expressible `--json` shape: the
/// core prints the linked path's exact bytes, and a `--space` narrowing (which no lens tool can
/// spell) stays in-process and spawns no core.
#[test]
fn lens_json_matches_the_linked_bytes_and_a_space_stays_linked() {
    let fx = Fixture::new();
    // A corpus every lens answers from: a linked note pair, a project note with a scoped task
    // and memory, and the warm-start identity (`test-agent`, from `[core].agent`).
    let id = |out: &Output| {
        assert!(out.status.success(), "{}", stderr(out));
        json(out)["id"].as_str().unwrap().to_string()
    };
    let target = id(&fx.linked(&["note", "new", "Target", "--body", "target root", "--json"]));
    let body = format!("points at [[{target}]]");
    let seed = id(&fx.linked(&["note", "new", "Seed", "--body", body.as_str(), "--json"]));
    let project = id(&fx.linked(&[
        "note",
        "new",
        "Project X",
        "--type",
        "project",
        "--body",
        "project root",
        "--json",
    ]));
    for args in [
        vec![
            "task",
            "new",
            "Scoped task",
            "--project",
            project.as_str(),
            "--json",
        ],
        vec![
            "memory",
            "new",
            "Scoped memory",
            "--project",
            project.as_str(),
            "--body",
            "remember this",
            "--json",
        ],
    ] {
        let out = fx.linked(&args);
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
    }
    // The core's watcher materializes every enabled space root at startup, and a materialized
    // non-legacy root turns the per-hit `space` key on. Give both sides the same corpus before
    // taking any baseline.
    for space in ["memories", "scratch", "assets"] {
        std::fs::create_dir_all(fx.vault.join(space)).unwrap();
    }

    // Stay linked, byte-identical, and spawn no core: a `--space` narrowing, human output and
    // `--quiet` (only `--json` is a forward trigger).
    for args in [
        vec!["build-context", seed.as_str(), "--json", "--space", "notes"],
        vec!["graph", seed.as_str(), "--json", "--space", "notes"],
        vec!["project", project.as_str(), "--json", "--space", "notes"],
        vec!["session-start", "--json", "--space", "notes"],
        vec!["build-context", seed.as_str()],
        vec!["graph", seed.as_str(), "--quiet"],
    ] {
        let off = fx.linked(&args);
        let auto = fx.run(&args);
        assert_eq!(off.status.code(), auto.status.code(), "{args:?}");
        assert_eq!(stdout(&off), stdout(&auto), "{args:?}");
        assert_eq!(stderr(&off), stderr(&auto), "{args:?}");
    }
    assert!(fx.manifest().is_none(), "a stay-linked lens created a core");

    // Every forwardable shape, including a lens-side failure whose envelope and exit code must
    // match the linked path.
    for args in [
        vec!["build-context", seed.as_str(), "--json"],
        vec!["build-context", seed.as_str(), "--json", "--depth", "2"],
        vec!["graph", seed.as_str(), "--json", "--direction", "both"],
        vec!["project", project.as_str(), "--json"],
        vec!["session-start", "--json"],
        vec![
            "session-start",
            "--json",
            "--team",
            "--meta-only",
            "--budget",
            "400",
        ],
        vec!["--owner", "test-agent", "session-start", "--json"],
        vec!["build-context", "n-doesnotexist", "--json"],
        vec!["project", "n-doesnotexist", "--json"],
    ] {
        let off = fx.linked(&args);
        let via = fx.run(&args);
        assert_eq!(
            off.status.code(),
            via.status.code(),
            "{args:?}: {}",
            stderr(&via)
        );
        assert_eq!(stdout(&off), stdout(&via), "stdout of {args:?}");
        assert_eq!(stderr(&off), stderr(&via), "stderr of {args:?}");
    }
    assert!(fx.manifest().is_some(), "the forwarded lenses used a core");

    // The corpus was not vacuous: the linked baselines carry the seed's neighbour, the scoped
    // task and warm-start rows, so the parity above compared real payloads.
    let context = json(&fx.linked(&["build-context", seed.as_str(), "--json"]));
    assert!(
        context
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["id"] == target.as_str()),
        "{context}"
    );
    let graph = json(&fx.linked(&["graph", seed.as_str(), "--json"]));
    assert!(graph["nodes"]
        .as_array()
        .is_some_and(|nodes| !nodes.is_empty()));
    let view = json(&fx.linked(&["project", project.as_str(), "--json"]));
    assert_eq!(view["tasks"].as_array().unwrap().len(), 1, "{view}");
    let warm = json(&fx.linked(&["session-start", "--json"]));
    assert!(!warm.as_array().unwrap().is_empty(), "{warm}");
}

/// (2d) The four space verbs beside tasks — `note`, `memory`, `scratch` and `asset` — forward
/// their `--json` reads and print the linked path's exact bytes, while the flag shapes no tool
/// can spell (`--meta-only`, `--related`) stay in-process and spawn no core. Search (2b) and the
/// four lenses (2c) are gated by their own tests.
#[test]
fn space_json_matches_the_linked_bytes_and_unexpressible_flags_stay_linked() {
    let fx = Fixture::new();
    // A linked corpus in every space, created before any core exists: the notes, memories,
    // scratch and assets roots are all materialized, so the linked baseline and the core see
    // the same vault.
    let note =
        created_id(&fx.linked(&["note", "new", "Space note", "--body", "note body", "--json"]));
    let memory = created_id(&fx.linked(&[
        "memory",
        "new",
        "Space memory",
        "--body",
        "memory body",
        "--json",
    ]));
    let set = fx.linked(&[
        "scratch",
        "set",
        "scratchy",
        "--body",
        "scratch body",
        "--json",
    ]);
    assert!(set.status.success(), "{}", stderr(&set));
    let source = fx.root.path().join("pic.txt");
    std::fs::write(&source, "blob data\n").unwrap();
    let asset = created_id(&fx.linked(&["asset", "add", source.to_str().unwrap(), "--json"]));

    // Stay linked, byte-identical and core-free: `--meta-only` drops the body and `--related`
    // swaps the payload, and neither is a schema argument of the matching tool.
    for args in [
        vec!["note", "get", note.as_str(), "--json", "--meta-only"],
        vec!["memory", "get", memory.as_str(), "--json", "--related"],
        vec!["asset", "get", asset.as_str(), "--json", "--meta-only"],
    ] {
        let off = fx.linked(&args);
        let auto = fx.run(&args);
        assert_eq!(off.status.code(), auto.status.code(), "{args:?}");
        assert_eq!(stdout(&off), stdout(&auto), "{args:?}");
        assert_eq!(stderr(&off), stderr(&auto), "{args:?}");
    }
    assert!(
        fx.manifest().is_none(),
        "a stay-linked space read created a core"
    );

    // Every forwarded shape, byte for byte. `recall --no-decay` pins the recency term, whose
    // input is the wall clock: byte parity must not wait on which second each side read.
    for args in [
        vec!["note", "get", note.as_str(), "--json"],
        vec!["note", "list", "--json"],
        vec!["memory", "get", memory.as_str(), "--json"],
        vec!["memory", "list", "--json"],
        vec!["memory", "recall", "memory", "--json", "--no-decay"],
        vec!["scratch", "get", "scratchy", "--json"],
        vec!["scratch", "list", "--json"],
        vec!["asset", "get", asset.as_str(), "--json"],
        vec!["asset", "list", "--json"],
    ] {
        let off = fx.linked(&args);
        let via = fx.run(&args);
        assert_eq!(
            off.status.code(),
            via.status.code(),
            "{args:?}: {}",
            stderr(&via)
        );
        assert_eq!(stdout(&off), stdout(&via), "stdout of {args:?}");
        assert_eq!(stderr(&off), stderr(&via), "stderr of {args:?}");
    }
    assert!(
        fx.manifest().is_some(),
        "the forwarded space reads used a core"
    );

    // The baselines were not vacuous: each space's linked read carries the corpus above, so the
    // parity compared real payloads rather than two empty answers.
    let got = json(&fx.linked(&["note", "get", note.as_str(), "--json"]));
    assert_eq!(got["body"], "note body", "{got}");
    let got = json(&fx.linked(&["memory", "get", memory.as_str(), "--json"]));
    assert_eq!(got["body"], "memory body", "{got}");
    let got = json(&fx.linked(&["scratch", "get", "scratchy", "--json"]));
    assert_eq!(got["content"], "scratch body", "{got}");
    let got = json(&fx.linked(&["asset", "get", asset.as_str(), "--json"]));
    assert_eq!(got["filename"], "pic.txt", "{got}");
    let recalled = json(&fx.linked(&["memory", "recall", "memory", "--json", "--no-decay"]));
    assert_eq!(recalled.as_array().unwrap().len(), 1, "{recalled}");
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

/// (3) A domain error crosses the core with its envelope and its exit status.
#[test]
fn a_missing_task_exits_three_through_the_core() {
    let fx = Fixture::new();
    let out = fx.run(&["task", "get", "t-doesnotexist", "--json"]);
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    assert!(fx.manifest().is_some(), "the call went through a core");
    let envelope: Json = serde_json::from_str(stderr(&out).trim()).unwrap();
    assert_eq!(envelope["kind"], "not_found");
    assert_eq!(envelope["task_id"], "t-doesnotexist");
    let linked = fx.linked(&["task", "get", "t-doesnotexist", "--json"]);
    assert_eq!(linked.status.code(), Some(3));
    assert_eq!(stderr(&linked), stderr(&out), "the same envelope bytes");
    assert_eq!(stdout(&linked), stdout(&out));
}

/// (3b) A not-found lookup in every forwarded space keeps the linked path's envelope bytes and
/// its exit status: 3 with `kind: not_found` for the four space verbs and a lens. Search has no
/// not-found lookup, so its one failure — an unknown engine — keeps its validation code 2.
#[test]
fn a_missing_space_entity_exits_three_through_the_core() {
    let fx = Fixture::new();
    // Live entities in every space, so the not-found envelopes carry `candidates` that the core
    // has to resolve exactly as the linked path does.
    let note =
        created_id(&fx.linked(&["note", "new", "Space note", "--body", "note body", "--json"]));
    let memory = created_id(&fx.linked(&[
        "memory",
        "new",
        "Space memory",
        "--body",
        "memory body",
        "--json",
    ]));
    let set = fx.linked(&[
        "scratch",
        "set",
        "scratchy",
        "--body",
        "scratch body",
        "--json",
    ]);
    assert!(set.status.success(), "{}", stderr(&set));
    let source = fx.root.path().join("pic.txt");
    std::fs::write(&source, "blob data\n").unwrap();
    let asset = created_id(&fx.linked(&["asset", "add", source.to_str().unwrap(), "--json"]));

    let cases: [(&[&str], i32, &str); 6] = [
        (&["note", "get", "n-doesnotexist", "--json"], 3, "not_found"),
        (
            &["memory", "get", "m-doesnotexist", "--json"],
            3,
            "not_found",
        ),
        (
            &["scratch", "get", "doesnotexist", "--json"],
            3,
            "not_found",
        ),
        (
            &["asset", "get", "a-doesnotexist", "--json"],
            3,
            "not_found",
        ),
        (
            &["build-context", "n-doesnotexist", "--json"],
            3,
            "not_found",
        ),
        (&["search", "--engine", "nope", "--json"], 2, "validation"),
    ];
    for (args, code, kind) in cases {
        let via = fx.run(args);
        assert_eq!(via.status.code(), Some(code), "{args:?}: {}", stderr(&via));
        assert!(fx.manifest().is_some(), "the call went through a core");
        let envelope: Json = serde_json::from_str(stderr(&via).trim()).unwrap();
        assert_eq!(envelope["kind"], kind, "{args:?}: {envelope}");
        let linked = fx.linked(args);
        assert_eq!(linked.status.code(), Some(code), "{args:?}");
        assert_eq!(
            stderr(&linked),
            stderr(&via),
            "the same envelope bytes for {args:?}"
        );
        assert_eq!(stdout(&linked), stdout(&via), "{args:?}");
    }

    // The candidates the core offered are the linked path's own scan, not a stale or empty set:
    // each space's live entity shows up in its not-found envelope.
    for (args, id) in [
        (vec!["note", "get", "n-doesnotexist", "--json"], &note),
        (vec!["memory", "get", "m-doesnotexist", "--json"], &memory),
        (vec!["asset", "get", "a-doesnotexist", "--json"], &asset),
    ] {
        let envelope: Json = serde_json::from_str(stderr(&fx.run(&args)).trim()).unwrap();
        assert!(
            envelope["candidates"]
                .as_array()
                .is_some_and(|candidates| candidates.iter().any(|c| c == id.as_str())),
            "{envelope}"
        );
    }
}

/// (4) In-process verbs never touch core state, even with the core on.
#[test]
fn version_and_help_create_no_socket_or_manifest() {
    let fx = Fixture::new();
    for args in [
        vec!["--version"],
        vec!["--help"],
        vec!["task", "--help"],
        vec!["task", "list", "--help"],
    ] {
        let out = fx.run(&args);
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
    }
    assert!(!fx.state_root().exists(), "a state dir appeared");
    assert!(!fx.run_dir().exists(), "a run dir appeared");
    assert!(fx.service_pids().is_empty());
}

/// (5) A plain loopback `shards-host` is not the vault's core: the CLI still spawns a
/// `--service` core and leaves the plain host alone.
#[test]
fn a_plain_tcp_host_does_not_stop_the_cli_spawning_its_service_core() {
    let fx = Fixture::new();
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let token = fx.root.path().join("plain.token");
    let mut plain = Command::new(host_bin())
        .env_clear()
        .env("HOME", &fx.home)
        .env("XDG_RUNTIME_DIR", &fx.runtime)
        .env("SHARDS_HOST_TOKEN_FILE", &token)
        .arg("--port")
        .arg(port.to_string())
        .arg("--config")
        .arg(&fx.config)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_for("the plain host's token", Duration::from_secs(10), || {
        token.is_file() && std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
    });
    let token_before = std::fs::read_to_string(&token).unwrap();

    let out = fx.run(&["task", "list", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let pid = fx.core_pid();
    assert_ne!(pid, plain.id(), "the CLI spawned its own core");
    let argv = cmdline(pid).expect("the core is running");
    assert!(argv.iter().any(|a| a == "--service"), "{argv:?}");
    assert_eq!(fx.service_pids(), vec![pid]);

    assert!(
        plain.try_wait().unwrap().is_none(),
        "the plain host is still running"
    );
    let plain_argv = cmdline(plain.id()).expect("the plain host is running");
    assert!(
        !plain_argv.iter().any(|a| a == "--service"),
        "{plain_argv:?}"
    );
    assert_eq!(std::fs::read_to_string(&token).unwrap(), token_before);
    let _ = plain.kill();
    let _ = plain.wait();
}

/// (6) A mutation cut off by the deadline is `outcome_unknown`, exit 1, and never resent; the
/// next read shows what the vault really holds.
#[test]
fn a_mutation_past_its_deadline_is_outcome_unknown_and_not_retried() {
    let fx = Fixture::new();
    let id = fx.task("Held");
    // Warm the core so the deadline measures the call, not the spawn.
    assert!(fx.run(&["task", "list", "--json"]).status.success());

    // Hold the task's entity lock as a live process: the core's append waits on it.
    let lock = fx
        .vault
        .join("tasks")
        .join(".locks")
        .join(format!("{id}.lock"));
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    std::fs::write(&lock, std::process::id().to_string()).unwrap();

    let started = Instant::now();
    let out = fx.run_with(
        &["task", "append", &id, "exactly once", "--json"],
        &[("SHARDS_CORE_TIMEOUT_MS", "700")],
    );
    let elapsed = started.elapsed();
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(
        elapsed < Duration::from_secs(5),
        "cut at the deadline: {elapsed:?}"
    );
    assert_eq!(stdout(&out), "");
    let envelope: Json = serde_json::from_str(stderr(&out).trim()).unwrap();
    assert_eq!(envelope["kind"], "outcome_unknown", "{envelope}");
    assert_eq!(envelope["tool"], "shards_task_append");
    assert_eq!(envelope["target"], id.as_str());
    let observed = envelope["observed"]["body"].as_str().unwrap_or_default();
    assert!(
        !observed.contains("exactly once"),
        "re-read before the write: {envelope}"
    );

    // Release the lock: the one request the core holds now lands, once.
    std::fs::remove_file(&lock).unwrap();
    let body = || {
        let got = fx.run(&["task", "get", &id, "--json"]);
        assert!(got.status.success(), "{}", stderr(&got));
        json(&got)["body"].as_str().unwrap_or_default().to_string()
    };
    wait_for("the held append to land", Duration::from_secs(20), || {
        body().contains("exactly once")
    });
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        body().matches("exactly once").count(),
        1,
        "the client never resent the mutation"
    );
}

/// (6b) The deadline guarantee outside tasks: a note append cut off by the deadline is
/// `outcome_unknown` naming the note, its one re-read predates the write, and the held write
/// lands exactly once after the lock is released.
#[test]
fn a_note_mutation_past_its_deadline_is_outcome_unknown_and_not_retried() {
    let fx = Fixture::new();
    let id = created_id(&fx.linked(&["note", "new", "Held note", "--body", "held body", "--json"]));
    // Warm the core so the deadline measures the call, not the spawn.
    assert!(fx.run(&["task", "list", "--json"]).status.success());

    // Hold the note's entity lock as a live process: the core's append waits on it.
    let lock = fx
        .vault
        .join("notes")
        .join(".locks")
        .join(format!("{id}.lock"));
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    std::fs::write(&lock, std::process::id().to_string()).unwrap();

    let started = Instant::now();
    let out = fx.run_with(
        &["note", "append", &id, "exactly once", "--json"],
        &[("SHARDS_CORE_TIMEOUT_MS", "700")],
    );
    let elapsed = started.elapsed();
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(
        elapsed < Duration::from_secs(5),
        "cut at the deadline: {elapsed:?}"
    );
    assert_eq!(stdout(&out), "");
    let envelope: Json = serde_json::from_str(stderr(&out).trim()).unwrap();
    assert_eq!(envelope["kind"], "outcome_unknown", "{envelope}");
    assert_eq!(envelope["tool"], "shards_note_append");
    assert_eq!(envelope["target"], id.as_str());
    let observed = envelope["observed"]["body"].as_str().unwrap_or_default();
    assert!(
        !observed.contains("exactly once"),
        "re-read before the write: {envelope}"
    );

    // Release the lock: the one request the core holds now lands, once.
    std::fs::remove_file(&lock).unwrap();
    let body = || {
        let got = fx.run(&["note", "get", &id, "--json"]);
        assert!(got.status.success(), "{}", stderr(&got));
        json(&got)["body"].as_str().unwrap_or_default().to_string()
    };
    wait_for(
        "the held note append to land",
        Duration::from_secs(20),
        || body().contains("exactly once"),
    );
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        body().matches("exactly once").count(),
        1,
        "the client never resent the mutation"
    );
}

/// The CLI surface is never annotated with the desktop's `source`/`sync_state`, while the
/// desktop shape on the same core still is.
#[test]
fn the_cli_shape_skips_the_desktop_annotation() {
    let fx = Fixture::new();
    let id = fx.task("Plain");
    for args in [
        vec!["task", "list", "--json"],
        vec!["task", "get", &id, "--json"],
    ] {
        let via = fx.run(&args);
        let off = fx.linked(&args);
        assert!(via.status.success(), "{}", stderr(&via));
        assert_eq!(stdout(&via), stdout(&off), "{args:?}");
        assert!(!stdout(&via).contains("\"source\""), "{}", stdout(&via));
        assert!(!stdout(&via).contains("\"sync_state\""), "{}", stdout(&via));
    }
    let desktop = fx
        .mcp_client()
        .call_shaped(
            "shards_task_get",
            &serde_json::json!({ "id": id }),
            Shape::Desktop,
            None,
        )
        .unwrap()
        .value;
    assert_eq!(desktop["source"], "local", "{desktop}");
    assert!(desktop.get("sync_state").is_some(), "{desktop}");
    // The agent shape is the linked MCP reply: never annotated.
    let agent = fx
        .mcp_client()
        .call("shards_task_get", &serde_json::json!({ "id": id }))
        .unwrap();
    assert!(agent.get("source").is_none(), "{agent}");
    assert!(agent.get("sync_state").is_none(), "{agent}");
}

/// A forwarded write acts as the client's identity, not the identity the core was spawned
/// with or the host's configured `[core].me`.
#[test]
fn a_forwarded_write_acts_as_the_client_not_the_spawner() {
    let fx = Fixture::with_core("agent = \"test-agent\"\nme = \"operator\"\n");
    let spawn = fx.run_with(&["task", "list", "--json"], &[("SHARDS_AGENT", "spawner")]);
    assert!(spawn.status.success(), "{}", stderr(&spawn));
    let pid = fx.core_pid();

    let created = fx.run_with(
        &["task", "new", "Bob's", "--json"],
        &[("SHARDS_AGENT", "bob")],
    );
    assert!(created.status.success(), "{}", stderr(&created));
    let id = json(&created)["id"].as_str().unwrap().to_string();
    let claim = fx.run_with(
        &["task", "claim", &id, "--json"],
        &[("SHARDS_AGENT", "bob")],
    );
    assert!(claim.status.success(), "{}", stderr(&claim));
    // No `$SHARDS_AGENT`: the client's configured `[core].agent`.
    let note = fx.run(&["task", "append", &id, "from config agent", "--json"]);
    assert!(note.status.success(), "{}", stderr(&note));
    assert_eq!(fx.core_pid(), pid, "one core served every client");

    let got = fx.linked(&["task", "get", &id, "--json"]);
    let task = json(&got);
    assert_eq!(task["owner"], "bob", "{task}");
    assert_eq!(task["created_by"], "bob", "{task}");
    assert_eq!(task["claimed_by"], "bob", "{task}");
    assert_eq!(task["updated_by"], "test-agent", "{task}");
    for wrong in ["spawner", "operator"] {
        assert!(!stdout(&got).contains(wrong), "{wrong} leaked into {task}");
    }
}

/// `task claim --harness/--session/--label` stays linked: the tool carries no argument for them,
/// so the core is never spawned and the bytes are the linked bytes. An unflagged claim still
/// forwards.
#[test]
fn a_claim_with_session_flags_stays_linked_and_a_plain_claim_forwards() {
    let fx = Fixture::new();
    let a = fx.task("Alpha");
    let b = fx.task("Beta");

    // A harness without a session: the linked validation error, under either setting.
    let args = ["task", "claim", &a, "--harness", "h", "--json"];
    let off = fx.linked(&args);
    let via = fx.run(&args);
    assert_eq!(off.status.code(), Some(2), "{}", stderr(&off));
    assert_eq!(off.status.code(), via.status.code(), "{args:?}");
    assert_eq!(stdout(&off), stdout(&via), "stdout of {args:?}");
    assert_eq!(stderr(&off), stderr(&via), "stderr of {args:?}");

    // A complete session claim lands with every flag recorded, still without a core.
    let claim = fx.run(&[
        "task",
        "claim",
        &b,
        "--harness",
        "codex",
        "--session",
        "s-1",
        "--label",
        "lbl",
        "--json",
    ]);
    assert!(claim.status.success(), "{}", stderr(&claim));
    let text = walk(&fx.vault)
        .into_iter()
        .map(|p| std::fs::read_to_string(p).unwrap())
        .find(|t| t.contains(&format!("id: {b}")))
        .expect("task file");
    assert!(text.contains("claim_harness: codex"), "{text}");
    assert!(text.contains("claim_session: s-1"), "{text}");
    assert!(fx.manifest().is_none(), "a session claim spawned a core");
    assert!(
        !fx.state_root().exists(),
        "a session claim created core state"
    );
    assert!(
        !fx.socket().exists(),
        "a session claim created a core socket"
    );

    // An unflagged claim forwards, and its bytes still match the linked run.
    let first = fx.linked(&["task", "claim", &a, "--json"]);
    assert!(first.status.success(), "{}", stderr(&first));
    let args = ["task", "claim", &a, "--json"];
    let via = fx.run(&args);
    let off = fx.linked(&args);
    assert!(
        fx.manifest().is_some(),
        "an unflagged claim spawned no core"
    );
    assert_eq!(off.status.code(), via.status.code(), "{args:?}");
    assert_eq!(stdout(&off), stdout(&via), "stdout of {args:?}");
    assert_eq!(stderr(&off), stderr(&via), "stderr of {args:?}");
}

/// Start a plain loopback `shards-host` for `fx` and return it, its port and its token file.
fn plain_host(fx: &Fixture) -> (std::process::Child, u16, PathBuf) {
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let token = fx.root.path().join(format!("plain-{port}.token"));
    let child = Command::new(host_bin())
        .env_clear()
        .env("HOME", &fx.home)
        .env("XDG_RUNTIME_DIR", &fx.runtime)
        .env("SHARDS_HOST_TOKEN_FILE", &token)
        .arg("--port")
        .arg(port.to_string())
        .arg("--config")
        .arg(&fx.config)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_for("the plain host", Duration::from_secs(10), || {
        token.is_file() && std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
    });
    (child, port, token)
}

/// `SHARDS_HOST_URL` pins the endpoint: the call goes there with the token from
/// `SHARDS_HOST_TOKEN_FILE` or `SHARDS_CORE_TOKEN`, and no core is discovered or spawned.
#[test]
fn a_pinned_host_url_is_used_without_discovery_or_spawn() {
    let fx = Fixture::new();
    let id = fx.task("Pinned");
    let (mut plain, port, token) = plain_host(&fx);
    let url = format!("http://127.0.0.1:{port}");
    let token_file = token.to_str().unwrap().to_string();
    let expected = stdout(&fx.linked(&["task", "get", &id, "--json"]));

    let via_file = fx.run_with(
        &["task", "get", &id, "--json"],
        &[
            ("SHARDS_HOST_URL", &url),
            ("SHARDS_HOST_TOKEN_FILE", &token_file),
        ],
    );
    assert!(via_file.status.success(), "{}", stderr(&via_file));
    assert_eq!(stdout(&via_file), expected);

    let secret = std::fs::read_to_string(&token).unwrap();
    let via_env = fx.run_with(
        &["task", "get", &id, "--json"],
        &[
            ("SHARDS_HOST_URL", &url),
            ("SHARDS_CORE_TOKEN", secret.trim()),
        ],
    );
    assert!(via_env.status.success(), "{}", stderr(&via_env));
    assert_eq!(stdout(&via_env), expected);

    let wrong = fx.run_with(
        &["task", "get", &id, "--json"],
        &[
            ("SHARDS_HOST_URL", &url),
            ("SHARDS_CORE_TOKEN", "not-the-token"),
        ],
    );
    assert_eq!(
        wrong.status.code(),
        Some(1),
        "a rejected token fails closed"
    );
    assert_eq!(stdout(&wrong), "");

    assert!(fx.manifest().is_none(), "no core was spawned");
    assert!(fx.service_pids().is_empty());
    let _ = plain.kill();
    let _ = plain.wait();
}

/// No `shards-host` can be found: one notice, then the linked verb's own bytes.
#[test]
fn a_missing_host_binary_falls_back_to_the_linked_core_with_one_notice() {
    let fx = Fixture::new();
    let missing = fx.root.path().join("no-such-shards-host");
    let missing = missing.to_str().unwrap();
    let out = fx.run_with(&["task", "list", "--json"], &[("SHARDS_CORE_BIN", missing)]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        stdout(&fx.linked(&["task", "list", "--json"]))
    );
    let notice = stderr(&out);
    assert_eq!(notice.lines().count(), 1, "{notice}");
    assert!(
        notice.contains("running this command in-process"),
        "{notice}"
    );
    assert!(fx.service_pids().is_empty());
}

/// (7) A CLI call that lands after the core idled out respawns it through the spawn protocol:
/// the caller sees its answer, never `core_timeout` or `core_unavailable`.
#[test]
fn a_call_after_an_idle_exit_succeeds_through_a_respawn() {
    let fx = Fixture::new();
    let id = fx.task("Respawned");
    let idle = [("SHARDS_CORE_IDLE_TIMEOUT", "1")];
    let warm = fx.run_with(&["task", "list", "--json"], &idle);
    assert!(warm.status.success(), "{}", stderr(&warm));
    let first = fx.core_pid();
    wait_for("the idle core to exit", Duration::from_secs(5), || {
        !fx.socket().exists() && !alive(first)
    });

    let out = fx.run_with(&["task", "get", &id, "--json"], &idle);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        stdout(&fx.linked(&["task", "get", &id, "--json"]))
    );
    for (name, text) in [("stdout", stdout(&out)), ("stderr", stderr(&out))] {
        for kind in ["core_timeout", "core_unavailable"] {
            assert!(!text.contains(kind), "{name} names {kind}: {text}");
        }
    }
    assert_ne!(fx.core_pid(), first, "a fresh core answered");
}

/// (8) `shards watch` replaces itself with the vault's `--no-idle` core: same pid, no parent
/// left behind, serving verbs, healing misfiled tasks and stopping cleanly on SIGTERM.
#[test]
fn shards_watch_becomes_the_vaults_no_idle_core() {
    let fx = Fixture::new();
    // A recursive watch registers a brand-new subtree asynchronously: create it up front.
    std::fs::create_dir_all(fx.vault.join("tasks/open")).unwrap();
    let mut watch = fx
        .shards()
        .arg("watch")
        .env("SHARDS_CORE_IDLE_TIMEOUT", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let pid = watch.id();
    wait_for("the watch core's manifest", Duration::from_secs(10), || {
        fx.manifest()
            .is_some_and(|m| m["pid"].as_u64() == Some(u64::from(pid)))
    });
    let argv = cmdline(pid).expect("the watch process is running");
    assert!(
        argv.first().is_some_and(|a| a.ends_with("shards-host")),
        "the process image is shards-host: {argv:?}"
    );
    for flag in ["--service", "--no-idle"] {
        assert!(argv.iter().any(|a| a == flag), "{flag} in {argv:?}");
    }
    assert_eq!(fx.service_pids(), vec![pid]);

    let out = fx.run(&["task", "list", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(fx.core_pid(), pid, "the CLI used the watch core");

    std::fs::write(
        fx.vault.join("tasks/open/t-AAAA.md"),
        "---\nid: t-AAAA\ntype: task\ntitle: Ship it\nstatus: done\n---\n\nThe body.\n",
    )
    .unwrap();
    wait_for("the misfiled task to move", Duration::from_secs(10), || {
        fx.vault.join("tasks/done/t-AAAA.md").is_file()
    });
    // `--no-idle` beat the inherited 1 s timeout.
    assert!(alive(pid), "the watch core outlived the idle timeout");

    let term = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .unwrap();
    assert!(term.success());
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = watch.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "the watch core did not stop");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "SIGTERM is a clean exit: {status}");
    assert!(!fx.socket().exists(), "socket removed");
    assert!(fx.manifest().is_none(), "manifest removed");
}

/// (9) Flags only the old in-process loop honoured fail closed in the long form instead of
/// being ignored; `--once` keeps them.
#[test]
fn legacy_watch_flags_fail_closed_without_once() {
    let fx = Fixture::new();
    for flags in [
        vec!["--space", "tasks"],
        vec!["--debounce", "50"],
        vec!["--no-index"],
        vec!["--no-reconcile"],
        vec!["--no-todoist"],
    ] {
        let mut args = vec!["watch"];
        args.extend(&flags);
        let out = fx.run(&args);
        assert_eq!(out.status.code(), Some(2), "{flags:?}: {}", stderr(&out));
        let err = stderr(&out);
        assert_eq!(err.lines().count(), 1, "{flags:?}: one line: {err}");
        assert!(err.contains("--once"), "{flags:?} names --once: {err}");
        assert!(err.contains(flags[0]), "{flags:?} names the flag: {err}");
        let mut once = vec!["watch", "--once"];
        once.extend(&flags);
        if !flags.contains(&"--no-index") {
            once.push("--no-index");
        }
        let ok = fx.run(&once);
        assert!(ok.status.success(), "--once {flags:?}: {}", stderr(&ok));
    }
    assert!(fx.manifest().is_none(), "no core started");
    assert!(fx.service_pids().is_empty());
}
