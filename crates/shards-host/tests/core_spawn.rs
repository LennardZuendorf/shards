//! Phase 2: the client-side spawn protocol, proven against the real `shards-host`.
//!
//! Every test needs its own `$HOME`, `$XDG_RUNTIME_DIR` and `$SHARDS_CORE_BIN`, so the file
//! serialises itself on one mutex: the environment is process-wide and a core spawned by one
//! test must never be found by another.

use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rustix::process::{test_kill_process, Pid};
use shards::core_spawn::{ensure_core, CoreSpawnError, SPAWN_BUDGET};
use tempfile::TempDir;

/// One environment for one test at a time.
static ENV: Mutex<()> = Mutex::new(());

/// Page the freshly linked host binary in once, so the 2 s readiness budget measures the
/// core's start and not this filesystem's first read of a large debug binary.
static WARM: std::sync::Once = std::sync::Once::new();

struct Fixture {
    root: TempDir,
    vault: PathBuf,
    config: PathBuf,
    home: PathBuf,
    state: PathBuf,
    /// Released last: the next test may not see this test's environment mid-teardown.
    _env: MutexGuard<'static, ()>,
}

impl Fixture {
    fn new() -> Self {
        let env = ENV.lock().unwrap_or_else(|e| e.into_inner());
        WARM.call_once(|| {
            let _ = std::process::Command::new(env!("CARGO_BIN_EXE_shards-host"))
                .arg("--help")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        });
        // A short root under `/tmp`: the core socket must fit `sun_path` (104 bytes on
        // macOS), and `$TMPDIR` under `/var/folders` leaves no room for the run directory.
        let root = tempfile::Builder::new()
            .prefix("sc-")
            .tempdir_in("/tmp")
            .unwrap();
        let vault = root.path().join("vault");
        std::fs::create_dir(&vault).unwrap();
        let home = root.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let runtime = root.path().join("runtime");
        std::fs::create_dir(&runtime).unwrap();
        let config = root.path().join("config.toml");
        std::fs::write(
            &config,
            format!("[core]\nvault_path = {:?}\n", vault.to_str().unwrap()),
        )
        .unwrap();

        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_RUNTIME_DIR", &runtime);
        std::env::set_var("SHARDS_CORE_BIN", env!("CARGO_BIN_EXE_shards-host"));
        std::env::remove_var("SHARDS_CORE");
        std::env::remove_var("SHARDS_CONFIG_PATH");
        std::env::remove_var("SHARDS_VAULT");

        let key = state_key(&vault);
        let state = runtime.join("shards").join(key);
        Self {
            root,
            vault,
            config,
            home,
            state,
            _env: env,
        }
    }

    fn socket(&self) -> PathBuf {
        let digest = digest12(&self.vault);
        self.home
            .join(".shards")
            .join("run")
            .join(format!("shards-{digest}.core.sock"))
    }

    fn log(&self) -> PathBuf {
        self.state.join("core.log")
    }

    fn manifest(&self) -> Option<serde_json::Value> {
        let text = std::fs::read_to_string(self.state.join("core.json")).ok()?;
        serde_json::from_str(&text).ok()
    }

    fn lock_is_free(&self) -> bool {
        use rustix::fs::{flock, FlockOperation};
        let Ok(file) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.state.join("core.lock"))
        else {
            return false;
        };
        flock(&file, FlockOperation::NonBlockingLockExclusive).is_ok()
    }

    fn temp_script(&self, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = self.root.path().join(name);
        std::fs::write(&path, body).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }
}

/// Kill the core a test started, so no service outlives the test binary.
struct CoreGuard(u32);

impl CoreGuard {
    fn new(pid: u32) -> Self {
        Self(pid)
    }
}

impl Drop for CoreGuard {
    fn drop(&mut self) {
        if let Some(pid) = Pid::from_raw(self.0 as i32) {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until && alive(self.0) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn alive(pid: u32) -> bool {
    Pid::from_raw(pid as i32).is_some_and(|pid| test_kill_process(pid).is_ok())
}

fn digest12(vault: &Path) -> String {
    use sha2::{Digest, Sha256};
    let canonical = std::fs::canonicalize(vault).unwrap();
    let hex: String = Sha256::digest(canonical.as_os_str().as_encoded_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    hex[..12].to_string()
}

fn state_key(vault: &Path) -> String {
    use sha2::{Digest, Sha256};
    let canonical = std::fs::canonicalize(vault).unwrap();
    let hex: String = Sha256::digest(canonical.as_os_str().as_encoded_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    hex[..16].to_string()
}

/// The `--service` processes that name this vault, when `/proc` can tell us.
/// The `--vault` argument the spawner passes is canonical (`/private/tmp` on macOS), so the
/// needle must be canonical too even though the fixture names `/tmp`.
fn service_needle(vault: &Path) -> String {
    std::fs::canonicalize(vault)
        .unwrap_or_else(|_| vault.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

#[cfg(target_os = "linux")]
fn service_pids(vault: &Path) -> Vec<u32> {
    let needle = service_needle(vault);
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            let Ok(raw) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
                return false;
            };
            let args: Vec<&str> = raw
                .split(|b| *b == 0)
                .filter_map(|a| std::str::from_utf8(a).ok())
                .collect();
            args.contains(&"--service") && args.iter().any(|a| *a == needle)
        })
        .collect()
}

/// The same question on macOS: `ps` names every process and its argv.
#[cfg(not(target_os = "linux"))]
fn service_pids(vault: &Path) -> Vec<u32> {
    let needle = service_needle(vault);
    let Ok(output) = std::process::Command::new("ps")
        .args(["-axo", "pid=,command="])
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (pid, command) = line.trim().split_once(char::is_whitespace)?;
            let args: Vec<&str> = command.split_whitespace().collect();
            (args.contains(&"--service") && args.iter().any(|a| *a == needle))
                .then(|| pid.parse().ok())
                .flatten()
        })
        .collect()
}

/// A losing `--service` child lingers until it can name the winner from the manifest, so give
/// the count a moment to settle before asserting that one core serves the vault.
fn settled_service_pids(vault: &Path) -> Vec<u32> {
    let until = Instant::now() + Duration::from_secs(3);
    loop {
        let pids = service_pids(vault);
        if pids.len() <= 1 || Instant::now() >= until {
            return pids;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_cold_vault_spawns_one_service_core_and_returns_a_live_handle() {
    let fx = Fixture::new();
    let handle = ensure_core(&fx.vault, Some(&fx.config)).expect("the cold vault spawns a core");
    let _core = CoreGuard::new(handle.pid());

    assert!(handle.spawned(), "a cold vault is spawned by this process");
    let health = handle.health().expect("the handle answers health");
    assert_eq!(health.protocol, 1);
    assert_eq!(health.pid, handle.pid());
    assert_eq!(health.vault, digest12(&fx.vault));

    let manifest = fx.manifest().expect("the core wrote core.json");
    assert_eq!(manifest["pid"], handle.pid());
    let socket = std::fs::symlink_metadata(fx.socket()).expect("the socket exists");
    assert!(
        socket.file_type().is_socket(),
        "{} is a Unix socket",
        fx.socket().display()
    );
    assert!(
        fx.log().is_file(),
        "the log exists at {}",
        fx.log().display()
    );
    assert_eq!(settled_service_pids(&fx.vault), vec![handle.pid()]);
}

#[test]
fn a_warm_vault_is_joined_without_a_second_process_or_the_lock() {
    let fx = Fixture::new();
    let first = ensure_core(&fx.vault, Some(&fx.config)).expect("the first call spawns");
    let _core = CoreGuard::new(first.pid());
    let pid = first.pid();
    let manifest = std::fs::read(fx.state.join("core.json")).unwrap();

    let second = ensure_core(&fx.vault, Some(&fx.config)).expect("the second call joins");

    assert!(!second.spawned(), "a warm vault is never spawned again");
    assert_eq!(second.pid(), pid);
    assert_eq!(second.health().unwrap().pid, pid);
    assert_eq!(
        fx.manifest().unwrap()["pid"],
        pid,
        "the manifest is unchanged"
    );
    assert_eq!(
        std::fs::read(fx.state.join("core.json")).unwrap(),
        manifest,
        "the second call rewrote no core state"
    );
    assert_eq!(
        settled_service_pids(&fx.vault),
        vec![pid],
        "one process, not two"
    );
}

#[test]
fn two_threads_racing_on_a_cold_vault_produce_one_core_and_two_handles() {
    let fx = Fixture::new();
    let barrier = Arc::new(Barrier::new(2));
    let mut threads = Vec::new();
    for _ in 0..2 {
        let vault = fx.vault.clone();
        let config = fx.config.clone();
        let barrier = Arc::clone(&barrier);
        threads.push(std::thread::spawn(move || {
            barrier.wait();
            ensure_core(&vault, Some(&config))
        }));
    }
    let first = threads
        .remove(0)
        .join()
        .unwrap()
        .expect("thread one gets a handle");
    let _core = CoreGuard::new(first.pid());
    let second = threads
        .remove(0)
        .join()
        .unwrap()
        .expect("thread two gets a handle");

    assert_eq!(first.pid(), second.pid(), "both handles name the same core");
    assert_eq!(first.health().unwrap().pid, second.health().unwrap().pid);
    assert_eq!(
        settled_service_pids(&fx.vault),
        vec![first.pid()],
        "exactly one core serves the vault"
    );
    assert_eq!(fx.manifest().unwrap()["pid"], first.pid());
}

#[test]
fn a_spawn_that_never_becomes_ready_times_out_reaps_the_child_and_frees_the_lock() {
    let fx = Fixture::new();
    // A binary that starts, holds still and never binds anything.
    let fake = fx.temp_script("fake-shards-host", "#!/bin/sh\nexec sleep 30\n");
    std::env::set_var("SHARDS_CORE_BIN", &fake);

    let started = Instant::now();
    let err = ensure_core(&fx.vault, Some(&fx.config)).expect_err("a silent child is a timeout");
    let elapsed = started.elapsed();

    assert!(
        elapsed >= SPAWN_BUDGET && elapsed < SPAWN_BUDGET + Duration::from_secs(3),
        "the 2 s budget applied: {elapsed:?}"
    );
    let CoreSpawnError::Timeout {
        pid: Some(pid),
        log,
        ..
    } = err
    else {
        panic!("expected Timeout with the child pid, got {err:?}");
    };
    assert_eq!(log, fx.log(), "the error names the core log");
    assert!(log.exists(), "the log was created for the child");
    assert!(!alive(pid), "the child this process spawned was reaped");
    assert!(fx.lock_is_free(), "nothing is left holding core.lock");
    assert!(fx.manifest().is_none(), "the failed child left no manifest");
    assert!(!fx.socket().exists(), "the failed child left no socket");
}

#[test]
fn shards_core_off_is_disabled_and_starts_nothing() {
    let fx = Fixture::new();
    std::env::set_var("SHARDS_CORE", "off");

    let err = ensure_core(&fx.vault, Some(&fx.config)).expect_err("SHARDS_CORE=off disables");
    assert!(matches!(err, CoreSpawnError::Disabled), "got {err:?}");
    assert!(err.to_string().contains("SHARDS_CORE=off"), "{err}");
    assert!(!fx.socket().exists());
    assert!(fx.manifest().is_none());
    assert!(service_pids(&fx.vault).is_empty());
}

#[test]
fn a_missing_shards_host_is_a_typed_error_naming_the_binary() {
    let fx = Fixture::new();
    let missing = fx.root.path().join("no-such-dir").join("shards-host");
    std::env::set_var("SHARDS_CORE_BIN", &missing);

    let err = ensure_core(&fx.vault, Some(&fx.config)).expect_err("a missing binary is an error");
    match &err {
        CoreSpawnError::HostMissing { path } => assert_eq!(path, &missing),
        other => panic!("expected HostMissing, got {other:?}"),
    }
    assert!(err.to_string().contains("shards-host"), "{err}");
    assert!(err
        .to_string()
        .contains(&missing.to_string_lossy().into_owned()));
    assert!(!fx.socket().exists());
    assert!(fx.manifest().is_none());
}
