//! A real resident core for gateway tests: `shards-host --service --port 0` on a private
//! vault, with the persistent network token planted before it starts, killed on drop.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::Value;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

/// `shards-host` in the target dir this test was built into, built once when absent.
pub fn host_bin() -> PathBuf {
    static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BUILT
        .get_or_init(|| {
            let target = Path::new(env!("CARGO_TARGET_TMPDIR"))
                .parent()
                .expect("CARGO_TARGET_TMPDIR is <target-dir>/tmp")
                .to_path_buf();
            let profile = std::env::current_exe()
                .unwrap()
                .parent()
                .and_then(Path::parent)
                .unwrap()
                .to_path_buf();
            let host = profile.join("shards-host");
            if !host.is_file() {
                let mut cmd = Command::new(env!("CARGO"));
                cmd.args(["build", "--locked", "-q", "-p", "shards-host", "--bins"])
                    .arg("--target-dir")
                    .arg(&target)
                    .current_dir(env!("CARGO_MANIFEST_DIR"));
                if profile.file_name().and_then(|n| n.to_str()) == Some("release") {
                    cmd.arg("--release");
                }
                assert!(cmd.status().unwrap().success(), "build shards-host");
            }
            assert!(host.is_file(), "no shards-host at {}", host.display());
            host
        })
        .clone()
}

/// The authoritative state directory of `vault`, created private when absent.
pub fn state_dir(vault: &Path) -> PathBuf {
    let vault = fs::canonicalize(vault).unwrap();
    let dir = shards::core_spawn::state_dir(&vault).unwrap();
    shards::core_spawn::verify_state_path(&dir, true).unwrap();
    dir
}

/// Plant `<state-dir>/core.token` (`v1.<key>.<hex>`, 0600) as the operator would.
pub fn plant_network_token(vault: &Path) -> String {
    let dir = state_dir(vault);
    let key = dir.file_name().unwrap().to_str().unwrap().to_string();
    let token = format!("v1.{key}.{}", "cd".repeat(32));
    let path = dir.join("core.token");
    fs::write(&path, &token).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    token
}

pub fn read_manifest(vault: &Path) -> Option<Value> {
    let text = fs::read_to_string(state_dir(vault).join("core.json")).ok()?;
    serde_json::from_str(&text).ok()
}

/// A running core; killed, and its state directory removed, on drop.
pub struct Core {
    child: Child,
    vault: PathBuf,
    pub manifest: Value,
    pub token: String,
}

impl Core {
    pub fn start(home: &Path, config: &Path, vault: &Path) -> Core {
        let token = plant_network_token(vault);
        let log = home.join(format!("core-{}.log", std::process::id()));
        let child = Command::new(host_bin())
            .args(["--service", "--no-idle", "--port", "0", "--config"])
            .arg(config)
            .arg("--vault")
            .arg(vault)
            .env("HOME", home)
            .env_remove("SHARDS_HOST_PORT")
            .env_remove("SHARDS_HOST_TOKEN_FILE")
            .env_remove("SHARDS_CONFIG_PATH")
            .env_remove("SHARDS_VAULT")
            .env_remove("SHARDS_AGENT")
            .env_remove("SHARDS_CORE_SOCKET")
            .env_remove("SHARDS_CORE_IDLE_TIMEOUT")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(fs::File::create(&log).unwrap())
            .spawn()
            .unwrap();
        let mut core = Core {
            child,
            vault: vault.to_path_buf(),
            manifest: Value::Null,
            token,
        };
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(m) = read_manifest(vault) {
                if m["pid"].as_u64() == Some(u64::from(core.child.id()))
                    && m["listener"].is_string()
                {
                    core.manifest = m;
                    return core;
                }
            }
            if let Some(status) = core.child.try_wait().unwrap() {
                panic!(
                    "core exited early ({status}): {}",
                    fs::read_to_string(&log).unwrap_or_default()
                );
            }
            assert!(
                Instant::now() < until,
                "no core manifest: {}",
                fs::read_to_string(&log).unwrap_or_default()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn port(&self) -> u16 {
        self.manifest["listener"]
            .as_str()
            .and_then(|l| l.strip_prefix("http://127.0.0.1:"))
            .and_then(|p| p.parse().ok())
            .unwrap()
    }

    pub fn socket(&self) -> PathBuf {
        PathBuf::from(self.manifest["socket"].as_str().unwrap())
    }

    /// Stop gracefully, so the core removes its socket and per-launch tokens; kill on a hang.
    pub fn stop(&mut self) {
        if let Some(pid) = rustix::process::Pid::from_raw(self.child.id() as i32) {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
        }
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if self.child.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        self.stop();
        let _ = fs::remove_dir_all(state_dir(&self.vault));
    }
}
