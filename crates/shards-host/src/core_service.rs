//! The resident core's per-vault state: the state dir, the `core.lock` flock that makes the
//! core a single instance, and the `core.json` manifest that names its endpoint.
//!
//! The holder of the flock owns every file in the state dir. A loser never removes anything,
//! and the kernel drops the lock when the holder dies, so no pid or TTL heuristic is needed.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::{flock, FlockOperation};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use shards::core_client::{default_run_dir, vault_digest};

use crate::uds::{self, SocketId};

/// The wire protocol this core speaks; `x-shards-protocol` must match it.
pub use shards::core_client::PROTOCOL;
/// The binary version the manifest and health report.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const LOCK_FILE: &str = "core.lock";
pub const MANIFEST_FILE: &str = "core.json";
/// The per-launch loopback token of a `--service` HTTP listener. It exists only while that
/// listener serves (browser dev, or the `sun_path` fallback); a socket-only core has none.
pub const HTTP_TOKEN_FILE: &str = "core.http-token";
/// The persistent network bearer. It survives every exit path — idle exit, `/api/shutdown`,
/// SIGTERM — untouched: never created, never removed, never rewritten, never re-permissioned.
/// Only a future token rotation replaces it.
pub const NETWORK_TOKEN_FILE: &str = "core.token";

const DIR_MODE: u32 = 0o700;
const FILE_MODE: u32 = 0o600;

/// The first 16 lowercase hex chars of `sha256(<canonical vault path bytes>)`.
pub fn vault_key(vault: &Path) -> String {
    let digest = Sha256::digest(vault.as_os_str().as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// Same authoritative directory used by native clients and the management CLI.
pub fn state_dir(vault: &Path) -> Option<PathBuf> {
    shards::core_spawn::state_dir(vault)
}

pub use shards::core_spawn::check_legacy_owner;

/// A live Unix socket may belong to a prior version using another lock layout.
/// Reclaim a refused socket under our authority lock only if its inode is unchanged.
pub fn reclaim_socket(path: &Path) -> std::io::Result<()> {
    let Some(id) = uds::socket_id(path)? else {
        return Ok(());
    };
    match std::os::unix::net::UnixStream::connect(path) {
        Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {
            uds::remove_socket(path, Some(id))?;
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(_) => Err(std::io::Error::new(
            std::io::ErrorKind::AddrInUse,
            "another process serves this vault socket; stop it before upgrading",
        )),
    }
}

/// The phase-0 client's run directory, `~/.shards/run`. It is the one place the core's socket
/// and token live, so server and client cannot drift apart. `None` when no home is resolvable.
pub fn client_run_dir() -> Option<PathBuf> {
    let dir = default_run_dir();
    dir.is_absolute().then_some(dir)
}

/// `~/.shards/run/shards-<hash12>.core.sock`: the path the phase-0 client dials
/// (`tech-resident-core-transport.md`, `tech-resident-core-lifecycle/binding-contract.md`).
pub fn client_socket_path(vault: &Path) -> Option<PathBuf> {
    let digest = vault_digest(vault).ok()?;
    Some(client_run_dir()?.join(format!("shards-{digest}.core.sock")))
}

/// `~/.shards/run/shards-<hash12>.core.token`: the bearer token the phase-0 client reads
/// before every call. It exists only while a core serves the vault.
pub fn client_token_path(vault: &Path) -> Option<PathBuf> {
    let digest = vault_digest(vault).ok()?;
    Some(client_run_dir()?.join(format!("shards-{digest}.core.token")))
}

/// The socket this core binds: `$SHARDS_CORE_SOCKET` when set and non-empty (tests, embedding),
/// else the client contract path. `None` only when neither a home nor an override exists.
pub fn core_socket_path(vault: &Path) -> Option<PathBuf> {
    match std::env::var_os(uds::SOCKET_ENV).filter(|p| !p.is_empty()) {
        Some(over) => Some(PathBuf::from(over)),
        None => client_socket_path(vault),
    }
}

/// Write the per-vault bearer token the phase-0 client reads: the run directory is forced to
/// 0700 and the token atomically to 0600. A stale file or symlink is replaced, never followed.
pub fn write_core_token(path: &Path, token: &str) -> std::io::Result<()> {
    let dir = path.parent().ok_or_else(|| {
        std::io::Error::other(format!("{} has no parent directory", path.display()))
    })?;
    ensure_private_dir(dir)?;
    write_private_atomic(path, token.as_bytes())
}

/// Create `dir` (and missing parents) as 0700 and force the leaf to 0700 whatever the umask
/// or an earlier run left. A symlink at the leaf is refused, never followed.
pub fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(DIR_MODE)
        .create(dir)?;
    let meta = std::fs::symlink_metadata(dir)?;
    if !meta.is_dir() {
        return Err(std::io::Error::other(format!(
            "{} is not a directory",
            dir.display()
        )));
    }
    if meta.permissions().mode() & 0o777 != DIR_MODE {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(DIR_MODE))?;
    }
    Ok(())
}

/// Write `bytes` to `path` atomically: a fresh 0600 temp file in the same dir, fsynced, then
/// renamed over the target. Callers serialise writes to one path.
pub fn write_private_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    match std::fs::remove_file(&tmp) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(FILE_MODE)
            .open(&tmp)?;
        file.set_permissions(std::fs::Permissions::from_mode(FILE_MODE))?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// `core.lock`, held `flock(LOCK_EX)` for as long as this value lives.
///
/// Dropping it removes the state the holder owns (manifest, per-launch token and socket) and
/// only then closes the descriptor, which releases the lock: nothing is left pointing at a dead
/// pid.
#[derive(Debug)]
pub struct CoreLock {
    dir: PathBuf,
    /// The socket this holder bound, with the identity it had at bind time.
    socket: Option<(PathBuf, SocketId)>,
    /// The per-vault client token this holder wrote, removed with the socket on release.
    token: Option<PathBuf>,
    _file: File,
}

impl CoreLock {
    /// Take `<dir>/core.lock` without blocking. `Ok(None)` when another process holds it.
    pub fn try_acquire(dir: &Path) -> std::io::Result<Option<CoreLock>> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(FILE_MODE)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(dir.join(LOCK_FILE))?;
        file.set_permissions(std::fs::Permissions::from_mode(FILE_MODE))?;
        match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => Ok(Some(CoreLock {
                dir: dir.to_path_buf(),
                socket: None,
                token: None,
                _file: file,
            })),
            Err(e) if e == rustix::io::Errno::WOULDBLOCK => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// The state dir this lock guards.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Record the socket this holder bound, so clearing removes only that inode.
    pub fn record_socket(&mut self, path: PathBuf, id: SocketId) {
        self.socket = Some((path, id));
    }

    /// Record the per-vault client token this holder wrote; clearing removes it beside the
    /// socket, so no credential outlives the process that honoured it.
    pub fn record_token(&mut self, path: PathBuf) {
        self.token = Some(path);
    }

    /// Remove the state a previous holder left (a SIGKILLed core cannot clean up), or this
    /// holder's own on drop. The socket goes only while it is still the one bound here, or,
    /// before this holder bound one, the socket observed at [`uds::socket_path`]; a file of
    /// another type there is left in place.
    pub fn clear_state(&self) {
        for name in [MANIFEST_FILE, HTTP_TOKEN_FILE] {
            let _ = std::fs::remove_file(self.dir.join(name));
        }
        if let Some(token) = &self.token {
            let _ = std::fs::remove_file(token);
        }
        let _ = match &self.socket {
            Some((path, id)) => uds::remove_socket(path, Some(*id)),
            None => Ok(false),
        };
    }
}

impl Drop for CoreLock {
    fn drop(&mut self) {
        self.clear_state();
        // Closing is not enough: a child forked by another thread shares this open file, and
        // with it the lock, until it execs.
        let _ = flock(&self._file, FlockOperation::Unlock);
    }
}

/// `core.json`: who serves this vault and where. Field order is the wire order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub pid: u32,
    pub version: String,
    pub protocol: u32,
    /// The Unix socket path; `null` when the path would overflow `sun_path`.
    pub socket: Option<String>,
    /// The loopback HTTP URL (`http://127.0.0.1:<port>`); `null` for a socket-only core.
    pub listener: Option<String>,
    pub started_at: String,
    pub vault: String,
    /// Best-effort snapshot; `/api/health` is the live counter.
    pub in_flight: u32,
}

impl Manifest {
    /// The manifest in `dir`, when one exists and parses.
    pub fn read(dir: &Path) -> Option<Manifest> {
        let text = std::fs::read_to_string(dir.join(MANIFEST_FILE)).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Write the manifest into `dir` atomically, mode 0600.
    pub fn write(&self, dir: &Path) -> std::io::Result<()> {
        let mut bytes = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        bytes.push(b'\n');
        write_private_atomic(&dir.join(MANIFEST_FILE), &bytes)
    }

    /// Where a client connects: the socket path when set, else the loopback URL.
    pub fn endpoint(&self) -> Option<&str> {
        self.socket.as_deref().or(self.listener.as_deref())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    /// The first look at the account's home starts `getent`, which holds a copy of every open
    /// lock and socket until it execs. Do it before a test opens one that it then closes.
    fn find_home_first() {
        let _ = default_run_dir();
    }

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    fn manifest() -> Manifest {
        Manifest {
            pid: 42,
            version: VERSION.to_string(),
            protocol: PROTOCOL,
            socket: None,
            listener: Some("http://127.0.0.1:5000".into()),
            started_at: "2026-12-05T10:00:00Z".into(),
            vault: "/v".into(),
            in_flight: 0,
        }
    }

    #[test]
    fn the_key_is_16_hex_deterministic_and_per_vault() {
        let a = vault_key(Path::new("/home/me/vault"));
        assert_eq!(a.len(), 16);
        assert!(a
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        assert_eq!(a, vault_key(Path::new("/home/me/vault")));
        assert_ne!(a, vault_key(Path::new("/home/me/other")));
        // The digest input is the raw path bytes, nothing more.
        let full = Sha256::digest(b"/v");
        let expected: String = full.iter().take(8).map(|b| format!("{b:02x}")).collect();
        assert_eq!(vault_key(Path::new("/v")), expected);
    }

    #[test]
    fn daemon_state_uses_the_canonical_user_rendezvous() {
        let v = Path::new("/example/vault");
        assert_eq!(state_dir(v), Some(default_run_dir().join(vault_key(v))));
    }

    #[test]
    fn the_state_dir_is_0700_even_when_it_existed_wider() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("shards/abc");
        ensure_private_dir(&dir).unwrap();
        assert_eq!(mode(&dir), 0o700);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        ensure_private_dir(&dir).unwrap();
        assert_eq!(mode(&dir), 0o700);

        let target = tmp.path().join("elsewhere");
        std::fs::create_dir(&target).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(
            ensure_private_dir(&link).is_err(),
            "a symlinked state dir is refused"
        );
    }

    #[test]
    fn the_manifest_round_trips_in_wire_order_as_0600() {
        let tmp = tempfile::tempdir().unwrap();
        let m = manifest();
        m.write(tmp.path()).unwrap();
        let path = tmp.path().join(MANIFEST_FILE);
        assert_eq!(mode(&path), 0o600);
        assert_eq!(Manifest::read(tmp.path()), Some(m.clone()));
        let raw: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let keys: Vec<&str> = raw
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "pid",
                "version",
                "protocol",
                "socket",
                "listener",
                "started_at",
                "vault",
                "in_flight"
            ]
        );
        assert!(raw["socket"].is_null());
        assert_eq!(m.endpoint(), Some("http://127.0.0.1:5000"));
        let sock = Manifest {
            socket: Some("/run/core.sock".into()),
            ..m
        };
        assert_eq!(sock.endpoint(), Some("/run/core.sock"));
        // No temp file is left beside it.
        let names: Vec<_> = std::fs::read_dir(tmp.path()).unwrap().flatten().collect();
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn dropping_the_lock_clears_the_state_it_owns() {
        find_home_first();
        let tmp = tempfile::tempdir().unwrap();
        let lock = CoreLock::try_acquire(tmp.path()).unwrap().unwrap();
        assert_eq!(mode(&tmp.path().join(LOCK_FILE)), 0o600);
        manifest().write(tmp.path()).unwrap();
        std::fs::write(tmp.path().join(HTTP_TOKEN_FILE), "t").unwrap();
        drop(lock);
        assert!(!tmp.path().join(MANIFEST_FILE).exists());
        assert!(!tmp.path().join(HTTP_TOKEN_FILE).exists());
        assert!(
            tmp.path().join(LOCK_FILE).exists(),
            "the lock file itself stays"
        );
        assert!(
            CoreLock::try_acquire(tmp.path()).unwrap().is_some(),
            "released"
        );
    }

    #[test]
    fn dropping_the_lock_releases_it_while_a_child_still_holds_the_descriptor() {
        find_home_first();
        let tmp = tempfile::tempdir().unwrap();
        let lock = CoreLock::try_acquire(tmp.path()).unwrap().unwrap();
        // What a process forked by another thread holds until it execs: the same open file.
        let inherited = lock._file.try_clone().unwrap();
        drop(lock);
        assert!(
            CoreLock::try_acquire(tmp.path()).unwrap().is_some(),
            "released"
        );
        drop(inherited);
    }

    #[test]
    fn the_lock_removes_a_stale_socket_and_only_its_own_bound_one() {
        find_home_first();
        let _env = crate::uds::SOCKET_ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let sock = tmp.path().join(uds::SOCKET_FILE);
        // A dead core's socket goes when the lock is taken.
        drop(std::os::unix::net::UnixListener::bind(&sock).unwrap());
        let lock = CoreLock::try_acquire(tmp.path()).unwrap().unwrap();
        reclaim_socket(&sock).unwrap();
        lock.clear_state();
        assert!(
            std::fs::symlink_metadata(&sock).is_err(),
            "stale socket removed"
        );

        // The holder's own socket goes on drop; a replacement inode does not.
        let mut lock = lock;
        let first = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        assert_eq!(
            reclaim_socket(&sock).unwrap_err().kind(),
            std::io::ErrorKind::AddrInUse
        );
        let id = uds::socket_id(&sock).unwrap().unwrap();
        lock.record_socket(sock.clone(), id);
        drop(first);
        std::fs::remove_file(&sock).unwrap();
        let _other = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let replaced = uds::socket_id(&sock).unwrap().unwrap() != id;
        drop(lock);
        assert_eq!(
            std::fs::symlink_metadata(&sock).is_ok(),
            replaced,
            "only the recorded inode is unlinked"
        );

        // A non-socket at the path is never unlinked.
        let _ = std::fs::remove_file(&sock);
        std::fs::write(&sock, "keep").unwrap();
        drop(CoreLock::try_acquire(tmp.path()).unwrap().unwrap());
        assert_eq!(std::fs::read_to_string(&sock).unwrap(), "keep");
    }
}
