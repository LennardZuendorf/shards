//! The resident core's local listener: a per-vault Unix socket, mode 0600, whose authenticator is
//! the kernel-checked peer credential of every connection. The core binds it at the client
//! contract path `~/.shards/run/shards-<hash12>.core.sock` (`core_service::core_socket_path`),
//! or at `$SHARDS_CORE_SOCKET` when that override is set.
//!
//! A connection from another uid is answered 403 by [`PeerListener`] before axum ever sees the
//! stream, so no request from it is parsed or dispatched. The socket file is removed only by
//! the holder of `core.lock`, and only while it is still the socket that was observed (or
//! bound): never through a symlink, never a file of another type.

use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};

/// The generic socket file name `socket_path` falls back to inside a caller-supplied directory.
/// The core itself uses the client contract path, not this name.
pub const SOCKET_FILE: &str = "core.sock";
/// Overrides the socket path (default: the client contract path from
/// `core_service::core_socket_path`).
pub const SOCKET_ENV: &str = "SHARDS_CORE_SOCKET";

/// `sizeof(sockaddr_un.sun_path)`, NUL terminator included.
#[cfg(target_os = "linux")]
pub const SUN_PATH_LEN: usize = 108;
/// `sizeof(sockaddr_un.sun_path)`, NUL terminator included (macOS and the BSDs).
#[cfg(not(target_os = "linux"))]
pub const SUN_PATH_LEN: usize = 104;

const SOCKET_MODE: u32 = 0o600;
/// How long a refused peer gets to read its 403 before the stream is dropped.
const REFUSAL_DRAIN: Duration = Duration::from_millis(500);
/// How much of a refused peer's request is read (and discarded) while draining.
const REFUSAL_DRAIN_BYTES: usize = 64 * 1024;

/// Serialises the unit tests that read or write `$SHARDS_CORE_SOCKET`.
#[cfg(test)]
pub(crate) static SOCKET_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// [`socket_path`] with an explicit override value.
pub fn socket_path_for(dir: &Path, over: Option<OsString>) -> PathBuf {
    match over.filter(|p| !p.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => dir.join(SOCKET_FILE),
    }
}

/// `$SHARDS_CORE_SOCKET` when set and non-empty, else `<dir>/core.sock`. A generic
/// override-aware path for callers that pass a directory (the lock's legacy fallback and the
/// tests); the core gets its path from `core_service::core_socket_path(vault)`, whose default is
/// the client contract `~/.shards/run/shards-<hash12>.core.sock`.
pub fn socket_path(dir: &Path) -> PathBuf {
    socket_path_for(dir, std::env::var_os(SOCKET_ENV))
}

/// Whether `path` fits `sun_path` with its NUL terminator.
pub fn fits(path: &Path) -> bool {
    path.as_os_str().as_bytes().len() < SUN_PATH_LEN
}

/// The real uid of this process.
pub fn own_uid() -> u32 {
    rustix::process::getuid().as_raw()
}

/// The peer decision: a connection is refused unless its uid is ours.
pub fn peer_refused(peer_uid: u32) -> bool {
    peer_uid != own_uid()
}

/// A socket file's identity, compared before it is unlinked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SocketId {
    dev: u64,
    ino: u64,
}

/// The identity of the socket at `path`, never following a symlink. `Ok(None)` when nothing
/// is there; an error when something other than a socket is.
pub fn socket_id(path: &Path) -> std::io::Result<Option<SocketId>> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !meta.file_type().is_socket() {
        return Err(std::io::Error::other(format!(
            "{} exists and is not a socket; refusing to replace it",
            path.display()
        )));
    }
    Ok(Some(SocketId {
        dev: meta.dev(),
        ino: meta.ino(),
    }))
}

/// Unlink the socket at `path` while it is still `expected` (the identity recorded at bind
/// time) or, with no expectation, the socket observed just now. Callers hold `core.lock`.
/// Answers whether a socket was removed; a non-socket at the path is an error, untouched.
pub fn remove_socket(path: &Path, expected: Option<SocketId>) -> std::io::Result<bool> {
    let Some(seen) = socket_id(path)? else {
        return Ok(false);
    };
    if expected.is_some_and(|id| id != seen) {
        return Ok(false);
    }
    // Re-observe right before the unlink so a replacement in between is left alone.
    if socket_id(path)? != Some(seen) {
        return Ok(false);
    }
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Bind the socket at `path` and pin it to 0600. Never binds over an existing path: the lock
/// holder has already removed a stale socket, so anything still there is refused.
///
/// The socket is created with the umask's mode and narrowed right after. The state dir is
/// 0700, so no other user can connect in that window; the peer check refuses one anyway.
pub fn bind(path: &Path) -> std::io::Result<(UnixListener, SocketId)> {
    if socket_id(path)?.is_some() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AddrInUse,
            format!("{} is still present", path.display()),
        ));
    }
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(SOCKET_MODE))?;
    let id = socket_id(path)?
        .ok_or_else(|| std::io::Error::other(format!("{} vanished after bind", path.display())))?;
    Ok((listener, id))
}

/// A Unix listener that hands axum only connections from our own uid.
#[derive(Debug)]
pub struct PeerListener {
    inner: UnixListener,
}

impl PeerListener {
    pub fn new(inner: UnixListener) -> PeerListener {
        PeerListener { inner }
    }
}

impl axum::serve::Listener for PeerListener {
    type Io = UnixStream;
    type Addr = tokio::net::unix::SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let (stream, addr) = axum::serve::Listener::accept(&mut self.inner).await;
            let message = match stream.peer_cred() {
                Ok(cred) if !peer_refused(cred.uid()) => return (stream, addr),
                Ok(cred) => format!(
                    "peer uid {} is not this core's user (uid {})",
                    cred.uid(),
                    own_uid()
                ),
                Err(e) => format!("cannot read the peer's credentials: {e}"),
            };
            // Off the accept loop: a refused peer that never reads cannot stall the others.
            tokio::spawn(refuse(stream, message));
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.inner.local_addr()
    }
}

/// The raw HTTP/1.1 403 a refused peer gets, in the guard's `{kind, message}` shape.
pub fn refusal_response(message: &str) -> Vec<u8> {
    let body = serde_json::json!({"kind": "forbidden", "message": message}).to_string();
    format!(
        "HTTP/1.1 403 Forbidden\r\ncontent-type: application/json\r\n\
         content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// Write the 403, close our write side, then drain what the peer sent (bounded in time and
/// bytes). Dropping a Unix stream with unread input resets the peer, which could then see
/// `ECONNRESET` instead of the 403.
async fn refuse(mut stream: UnixStream, message: String) {
    if stream.write_all(&refusal_response(&message)).await.is_err() {
        return;
    }
    let _ = stream.shutdown().await;
    let drain = async {
        let mut buf = [0u8; 4096];
        let mut read = 0;
        while read < REFUSAL_DRAIN_BYTES {
            match stream.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => read += n,
            }
        }
    };
    let _ = tokio::time::timeout(REFUSAL_DRAIN, drain).await;
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    /// An absolute path of exactly `len` bytes.
    fn path_of_len(len: usize) -> PathBuf {
        let mut s = String::from("/");
        s.push_str(&"s".repeat(len - 1));
        PathBuf::from(s)
    }

    #[test]
    fn the_path_budget_counts_the_nul_terminator() {
        assert!(fits(&path_of_len(SUN_PATH_LEN - 1)));
        assert!(!fits(&path_of_len(SUN_PATH_LEN)));
        assert!(!fits(&path_of_len(SUN_PATH_LEN + 1)));
        #[cfg(target_os = "linux")]
        assert_eq!(SUN_PATH_LEN, 108);
        #[cfg(target_os = "macos")]
        assert_eq!(SUN_PATH_LEN, 104);
    }

    #[test]
    fn the_override_wins_when_set_and_non_empty() {
        let dir = Path::new("/run/shards/abc");
        assert_eq!(socket_path_for(dir, None), dir.join("core.sock"));
        assert_eq!(socket_path_for(dir, Some("".into())), dir.join("core.sock"));
        assert_eq!(
            socket_path_for(dir, Some("/tmp/x.sock".into())),
            PathBuf::from("/tmp/x.sock")
        );
    }

    #[test]
    fn socket_path_reads_the_environment_and_restores_it() {
        let _env = SOCKET_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let before = std::env::var_os(SOCKET_ENV);
        let dir = Path::new("/run/shards/abc");
        std::env::set_var(SOCKET_ENV, "/tmp/override.sock");
        let over = socket_path(dir);
        std::env::remove_var(SOCKET_ENV);
        let default = socket_path(dir);
        match &before {
            Some(v) => std::env::set_var(SOCKET_ENV, v),
            None => std::env::remove_var(SOCKET_ENV),
        }
        assert_eq!(over, PathBuf::from("/tmp/override.sock"));
        assert_eq!(default, dir.join("core.sock"));
        assert_eq!(std::env::var_os(SOCKET_ENV), before, "restored");
    }

    #[test]
    fn only_our_own_uid_is_admitted() {
        let me = own_uid();
        assert!(!peer_refused(me));
        assert!(peer_refused(me.wrapping_add(1)));
        assert!(peer_refused(if me == 0 { 65534 } else { 0 }));
    }

    #[test]
    fn the_refusal_is_a_complete_403_with_the_guard_shape() {
        let raw = String::from_utf8(refusal_response("nope")).unwrap();
        let (head, body) = raw.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{head}");
        assert!(head.contains(&format!("content-length: {}", body.len())));
        let v: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"kind": "forbidden", "message": "nope"})
        );
    }

    #[test]
    fn only_a_socket_with_the_expected_identity_is_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("core.sock");
        assert!(!remove_socket(&path, None).unwrap(), "nothing there");

        let first = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let id = socket_id(&path).unwrap().unwrap();
        drop(first);
        std::fs::remove_file(&path).unwrap();
        let _second = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let other = socket_id(&path).unwrap().unwrap();
        if other != id {
            assert!(
                !remove_socket(&path, Some(id)).unwrap(),
                "a replaced socket stays"
            );
            assert!(path.exists());
        }
        assert!(remove_socket(&path, Some(other)).unwrap());
        assert!(!path.exists());

        // A regular file or a symlink at the path is refused, never unlinked or followed.
        std::fs::write(&path, "not a socket").unwrap();
        assert!(remove_socket(&path, None).is_err());
        assert!(path.exists());
        std::fs::remove_file(&path).unwrap();
        let target = tmp.path().join("target.sock");
        let _t = std::os::unix::net::UnixListener::bind(&target).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        assert!(remove_socket(&path, None).is_err());
        assert!(target.exists() && std::fs::symlink_metadata(&path).is_ok());
    }

    #[tokio::test]
    async fn bind_pins_0600_and_never_binds_over_a_path() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("core.sock");
        let (_l, id) = bind(&path).unwrap();
        let meta = std::fs::symlink_metadata(&path).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(socket_id(&path).unwrap(), Some(id));
        let again = bind(&path).unwrap_err();
        assert_eq!(again.kind(), std::io::ErrorKind::AddrInUse, "{again}");

        let file = tmp.path().join("plain");
        std::fs::write(&file, "x").unwrap();
        assert!(bind(&file)
            .unwrap_err()
            .to_string()
            .contains("not a socket"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "x");
    }
}
