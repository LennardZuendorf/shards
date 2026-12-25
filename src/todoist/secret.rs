//! The Todoist token store: environment, keychain, an owner-only file, then legacy `.env` files.
//!
//! The token is returned to the caller that asks for it and goes nowhere else. `source()` names
//! where a token lives and never carries its value. No type here formats the token into `Debug`,
//! an error or a log line, and the macOS keychain receives it on stdin, never in argv.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::error::{Result, ShardsError};

/// The macOS keychain service name.
pub const KEYCHAIN_SERVICE: &str = "shards-todoist";
/// `SHARDS_KEYCHAIN=none` turns the keychain off (the file store takes over).
pub const KEYCHAIN_ENV: &str = "SHARDS_KEYCHAIN";
/// Test only: a directory that stands in for the keychain, so no test touches the real one.
pub const KEYCHAIN_FAKE_DIR_ENV: &str = "SHARDS_KEYCHAIN_FAKE_DIR";
/// The longest token the store accepts. Todoist tokens are 40 hex characters.
const MAX_TOKEN_LEN: usize = 512;

/// Where a resolved token came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Env,
    Keychain,
    File,
    Dotenv,
    None,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Env => "env",
            Source::Keychain => "keychain",
            Source::File => "file",
            Source::Dotenv => "dotenv",
            Source::None => "none",
        }
    }
}

/// One secret backend that can hold the token (the macOS keychain, or a test fake).
pub trait Keychain {
    fn get(&self) -> Result<Option<String>>;
    fn set(&self, token: &str) -> Result<()>;
    fn clear(&self) -> Result<()>;
}

/// What the messages call a secret, from its keychain service: `shards-todoist` is `todoist`.
fn label(service: &str) -> &str {
    service.strip_prefix("shards-").unwrap_or(service)
}

fn keychain_error(service: &str, what: &str) -> ShardsError {
    ShardsError::Validation(format!("{}: keychain {what}", label(service)))
}

/// The keychain that is not there: other platforms, or `SHARDS_KEYCHAIN=none`.
struct NoKeychain(String);

impl Keychain for NoKeychain {
    fn get(&self) -> Result<Option<String>> {
        Ok(None)
    }
    fn set(&self, _token: &str) -> Result<()> {
        Err(keychain_error(&self.0, "is not available"))
    }
    fn clear(&self) -> Result<()> {
        Ok(())
    }
}

/// A directory standing in for the keychain (tests only, chosen by `SHARDS_KEYCHAIN_FAKE_DIR`).
struct DirKeychain(PathBuf, String);

impl Keychain for DirKeychain {
    fn get(&self) -> Result<Option<String>> {
        Ok(std::fs::read_to_string(self.0.join(&self.1))
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty()))
    }
    fn set(&self, token: &str) -> Result<()> {
        std::fs::create_dir_all(&self.0).map_err(|_| keychain_error(&self.1, "write failed"))?;
        std::fs::write(self.0.join(&self.1), token)
            .map_err(|_| keychain_error(&self.1, "write failed"))
    }
    fn clear(&self) -> Result<()> {
        match std::fs::remove_file(self.0.join(&self.1)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(keychain_error(&self.1, "delete failed")),
        }
    }
}

/// The macOS keychain through `/usr/bin/security`. The token goes in on stdin (the tool prompts
/// for the password and a retype, and reads both from a pipe), so it never appears in argv.
#[cfg(target_os = "macos")]
struct MacKeychain {
    service: String,
    account: String,
}

#[cfg(target_os = "macos")]
impl MacKeychain {
    const TOOL: &'static str = "/usr/bin/security";

    fn with_service(service: &str) -> MacKeychain {
        let account = std::env::var("USER")
            .ok()
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| "shards".to_string());
        MacKeychain {
            service: service.to_string(),
            account,
        }
    }

    fn command(&self, verb: &str) -> std::process::Command {
        let mut cmd = std::process::Command::new(Self::TOOL);
        cmd.arg(verb)
            .args(["-s", &self.service, "-a", &self.account])
            .stderr(std::process::Stdio::null());
        cmd
    }
}

#[cfg(target_os = "macos")]
impl Keychain for MacKeychain {
    fn get(&self) -> Result<Option<String>> {
        let output = self
            .command("find-generic-password")
            .arg("-w")
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|_| keychain_error(&self.service, "could not be started"))?;
        match output.status.code() {
            Some(0) => {
                let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
                Ok(Some(value).filter(|v| !v.is_empty()))
            }
            // errSecItemNotFound.
            Some(44) => Ok(None),
            _ => Err(keychain_error(&self.service, "read failed")),
        }
    }

    fn set(&self, token: &str) -> Result<()> {
        let mut child = self
            .command("add-generic-password")
            .args(["-U", "-w"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .map_err(|_| keychain_error(&self.service, "could not be started"))?;
        let wrote = child
            .stdin
            .take()
            .map(|mut stdin| stdin.write_all(format!("{token}\n{token}\n").as_bytes()))
            .transpose();
        let status = child
            .wait()
            .map_err(|_| keychain_error(&self.service, "write failed"))?;
        if wrote.is_err() || !status.success() {
            return Err(keychain_error(&self.service, "write failed"));
        }
        // A mismatched retype still exits 0, so read the item back.
        if self.get()?.as_deref() != Some(token) {
            return Err(keychain_error(&self.service, "write could not be verified"));
        }
        Ok(())
    }

    fn clear(&self) -> Result<()> {
        let status = self
            .command("delete-generic-password")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .status()
            .map_err(|_| keychain_error(&self.service, "could not be started"))?;
        match status.code() {
            Some(0) | Some(44) => Ok(()),
            _ => Err(keychain_error(&self.service, "delete failed")),
        }
    }
}

/// The keychain this process uses: the test directory, none, or the platform's own.
pub fn default_keychain(service: &str) -> Box<dyn Keychain> {
    if let Some(dir) = std::env::var_os(KEYCHAIN_FAKE_DIR_ENV).filter(|d| !d.is_empty()) {
        return Box::new(DirKeychain(PathBuf::from(dir), service.to_string()));
    }
    if std::env::var(KEYCHAIN_ENV).is_ok_and(|v| v.eq_ignore_ascii_case("none")) {
        return Box::new(NoKeychain(service.to_string()));
    }
    #[cfg(target_os = "macos")]
    {
        Box::new(MacKeychain::with_service(service))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Box::new(NoKeychain(service.to_string()))
    }
}

/// The store: lookup order env > keychain > file > dotenv.
pub struct SecretStore {
    service: String,
    env_name: String,
    keychain: Box<dyn Keychain>,
    file: PathBuf,
    dotenv: Vec<PathBuf>,
}

impl SecretStore {
    pub fn new(
        env_name: &str,
        keychain: Box<dyn Keychain>,
        file: PathBuf,
        dotenv: Vec<PathBuf>,
    ) -> SecretStore {
        SecretStore {
            service: KEYCHAIN_SERVICE.to_string(),
            env_name: env_name.to_string(),
            keychain,
            file,
            dotenv,
        }
    }

    /// The store for this machine: the platform keychain and `~/.shards/secrets/todoist`.
    pub fn standard(env_name: &str, dotenv: Vec<PathBuf>) -> SecretStore {
        SecretStore::named(env_name, KEYCHAIN_SERVICE, "secrets/todoist", dotenv)
    }

    /// A store for another secret: its own keychain `service` and file under `~/.shards/`.
    pub fn named(env_name: &str, service: &str, file: &str, dotenv: Vec<PathBuf>) -> SecretStore {
        let keychain = default_keychain(service);
        let file = crate::config::home_path(file);
        let mut store = SecretStore::new(env_name, keychain, file, dotenv);
        store.service = service.to_string();
        store
    }

    fn lookup(&self) -> (Option<String>, Source) {
        if let Ok(value) = std::env::var(&self.env_name) {
            let value = value.trim().to_string();
            if !value.is_empty() {
                return (Some(value), Source::Env);
            }
        }
        if let Ok(Some(value)) = self.keychain.get() {
            return (Some(value), Source::Keychain);
        }
        if let Some(value) = read_secret_file(&self.file) {
            return (Some(value), Source::File);
        }
        for path in &self.dotenv {
            if let Some(value) = super::client::read_dotenv(path, &self.env_name) {
                return (Some(value), Source::Dotenv);
            }
        }
        (None, Source::None)
    }

    /// The token, from the first place that holds one.
    pub fn get(&self) -> Option<String> {
        self.lookup().0
    }

    /// Where the token lives. Never the value.
    pub fn source(&self) -> Source {
        self.lookup().1
    }

    /// Store the token in the keychain, or in the owner-only file when the keychain fails.
    pub fn set(&self, token: &str) -> Result<Source> {
        let token = token.trim();
        if token.is_empty() || token.len() > MAX_TOKEN_LEN || token.chars().any(char::is_control) {
            return Err(ShardsError::Validation(format!(
                "{}: the token is empty, too long or has control characters",
                label(&self.service)
            )));
        }
        if self.keychain.set(token).is_ok() {
            // A stale file must not outlive the move into the keychain.
            remove_file(&self.service, &self.file)?;
            return Ok(Source::Keychain);
        }
        // The file ranks below the keychain: an older keychain token would keep winning.
        let _ = self.keychain.clear();
        if matches!(self.keychain.get(), Ok(Some(_))) {
            return Err(ShardsError::Validation(format!(
                "{}: the keychain holds an older token it cannot replace or remove; \
                 clear it in Keychain Access (service {}) and retry",
                label(&self.service),
                self.service
            )));
        }
        write_secret_file(&self.service, &self.file, token)?;
        Ok(Source::File)
    }

    /// Remove the keychain item and the file. Nothing stored is not an error.
    pub fn clear(&self) -> Result<()> {
        let keychain = self.keychain.clear();
        remove_file(&self.service, &self.file)?;
        keychain
    }
}

impl std::fmt::Debug for SecretStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretStore")
            .field("env_name", &self.env_name)
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

fn file_error(service: &str, what: &str, path: &Path) -> ShardsError {
    ShardsError::Validation(format!("{}: {what} {}", label(service), path.display()))
}

/// The token in the file. A symlink or anything but a regular file is ignored.
fn read_secret_file(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    let value = std::fs::read_to_string(path).ok()?.trim().to_string();
    Some(value).filter(|v| !v.is_empty())
}

fn remove_file(service: &str, path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(file_error(service, "could not remove", path)),
    }
}

/// Write the token through an exclusive 0600 temp file in the same directory, then rename it
/// over the target, so a reader sees the old or the new file and never a partial one.
fn write_secret_file(service: &str, path: &Path, token: &str) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let dir = path
        .parent()
        .ok_or_else(|| file_error(service, "has no directory:", path))?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|_| file_error(service, "could not create", dir))?;
    // The directory may predate this call; keep it private either way.
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    let mut temp = tempfile::Builder::new()
        .prefix(".todoist-")
        .tempfile_in(dir)
        .map_err(|_| file_error(service, "could not write", dir))?;
    temp.as_file()
        .set_permissions(std::fs::Permissions::from_mode(0o600))
        .map_err(|_| file_error(service, "could not write", path))?;
    temp.write_all(format!("{token}\n").as_bytes())
        .and_then(|()| temp.as_file().sync_all())
        .map_err(|_| file_error(service, "could not write", path))?;
    temp.persist(path)
        .map_err(|_| file_error(service, "could not write", path))?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::error::ShardsError;
    use std::cell::RefCell;
    use std::rc::Rc;

    const SECRET: &str = "sentinel-secret-token-91c2";

    /// An in-memory keychain; `broken` makes every call fail the way a locked keychain does.
    #[derive(Clone, Default)]
    struct Fake {
        value: Rc<RefCell<Option<String>>>,
        broken: bool,
    }

    impl Keychain for Fake {
        fn get(&self) -> Result<Option<String>> {
            if self.broken {
                return Err(ShardsError::Validation("keychain unavailable".into()));
            }
            Ok(self.value.borrow().clone())
        }
        fn set(&self, token: &str) -> Result<()> {
            if self.broken {
                return Err(ShardsError::Validation("keychain unavailable".into()));
            }
            *self.value.borrow_mut() = Some(token.to_string());
            Ok(())
        }
        fn clear(&self) -> Result<()> {
            if self.broken {
                return Err(ShardsError::Validation("keychain unavailable".into()));
            }
            *self.value.borrow_mut() = None;
            Ok(())
        }
    }

    struct Rig {
        dir: tempfile::TempDir,
        keychain: Fake,
        env: String,
    }

    impl Rig {
        fn new(tag: &str) -> Rig {
            Rig {
                dir: tempfile::tempdir().expect("tempdir"),
                keychain: Fake::default(),
                // One variable name per test: tests share one process environment.
                env: format!("SHARDS_TEST_TOKEN_{tag}"),
            }
        }
        fn file(&self) -> PathBuf {
            self.dir.path().join("home/.shards/secrets/todoist")
        }
        fn dotenv(&self) -> PathBuf {
            self.dir.path().join(".env")
        }
        fn store(&self) -> SecretStore {
            SecretStore::new(
                &self.env,
                Box::new(self.keychain.clone()),
                self.file(),
                vec![self.dotenv()],
            )
        }
    }

    fn put_file(rig: &Rig, token: &str) {
        let path = rig.file();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("{token}\n")).unwrap();
    }

    #[test]
    fn nothing_set_resolves_to_none() {
        let rig = Rig::new("NONE");
        let store = rig.store();
        assert_eq!(store.get(), None);
        assert_eq!(store.source(), Source::None);
    }

    #[test]
    fn env_beats_keychain_file_and_dotenv() {
        let rig = Rig::new("ENV");
        *rig.keychain.value.borrow_mut() = Some("from-keychain".into());
        put_file(&rig, "from-file");
        std::fs::write(rig.dotenv(), format!("{}=from-dotenv\n", rig.env)).unwrap();
        std::env::set_var(&rig.env, "from-env");
        let store = rig.store();
        assert_eq!(store.get().as_deref(), Some("from-env"));
        assert_eq!(store.source(), Source::Env);
        std::env::remove_var(&rig.env);
        assert_eq!(store.get().as_deref(), Some("from-keychain"));
        assert_eq!(store.source(), Source::Keychain);
    }

    #[test]
    fn an_empty_env_value_counts_as_unset() {
        let rig = Rig::new("EMPTY");
        std::env::set_var(&rig.env, "   ");
        put_file(&rig, "from-file");
        let store = rig.store();
        assert_eq!(store.source(), Source::File);
        std::env::remove_var(&rig.env);
    }

    #[test]
    fn keychain_beats_file_and_file_beats_dotenv() {
        let rig = Rig::new("ORDER");
        std::fs::write(rig.dotenv(), format!("{}=from-dotenv\n", rig.env)).unwrap();
        let store = rig.store();
        assert_eq!(store.source(), Source::Dotenv);
        put_file(&rig, "from-file");
        assert_eq!(store.get().as_deref(), Some("from-file"));
        assert_eq!(store.source(), Source::File);
        *rig.keychain.value.borrow_mut() = Some("from-keychain".into());
        assert_eq!(store.get().as_deref(), Some("from-keychain"));
        assert_eq!(store.source(), Source::Keychain);
    }

    #[test]
    fn a_broken_keychain_falls_through_to_the_file() {
        let mut rig = Rig::new("BROKEN");
        rig.keychain.broken = true;
        put_file(&rig, "from-file");
        assert_eq!(rig.store().get().as_deref(), Some("from-file"));
    }

    #[test]
    fn source_names_never_hold_the_value() {
        let names: Vec<&str> = [
            Source::Env,
            Source::Keychain,
            Source::File,
            Source::Dotenv,
            Source::None,
        ]
        .iter()
        .map(|s| s.as_str())
        .collect();
        assert_eq!(names, ["env", "keychain", "file", "dotenv", "none"]);
    }

    #[test]
    fn set_stores_in_the_keychain_and_drops_a_stale_file() {
        let rig = Rig::new("SETKC");
        put_file(&rig, "stale");
        let source = rig.store().set(SECRET).expect("set");
        assert_eq!(source, Source::Keychain);
        assert_eq!(rig.keychain.value.borrow().as_deref(), Some(SECRET));
        assert!(!rig.file().exists(), "a stale file must not linger");
    }

    #[test]
    fn set_falls_back_to_an_owner_only_file_when_the_keychain_fails() {
        use std::os::unix::fs::PermissionsExt;
        let mut rig = Rig::new("SETFILE");
        rig.keychain.broken = true;
        let source = rig.store().set(SECRET).expect("set");
        assert_eq!(source, Source::File);
        let meta = std::fs::symlink_metadata(rig.file()).expect("file");
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        let dir = std::fs::metadata(rig.file().parent().unwrap()).unwrap();
        assert_eq!(
            dir.permissions().mode() & 0o077,
            0,
            "secrets dir is private"
        );
        assert_eq!(rig.store().get().as_deref(), Some(SECRET));
    }

    #[test]
    fn set_replaces_an_existing_file_atomically_leaving_no_temp_files() {
        let mut rig = Rig::new("SETREPL");
        rig.keychain.broken = true;
        put_file(&rig, "old");
        rig.store().set(SECRET).expect("set");
        let names: Vec<_> = std::fs::read_dir(rig.file().parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["todoist"]);
        assert_eq!(rig.store().get().as_deref(), Some(SECRET));
    }

    #[test]
    fn set_refuses_an_empty_or_multiline_token() {
        let rig = Rig::new("SETBAD");
        for bad in ["", "   ", "a\nb", "a\0b"] {
            assert!(rig.store().set(bad).is_err(), "{bad:?}");
        }
        assert!(rig.keychain.value.borrow().is_none());
        assert!(!rig.file().exists());
    }

    #[test]
    fn set_refuses_to_leave_an_older_keychain_token_shadowing_the_file() {
        // The keychain answers reads but refuses writes: the new token would land in the file
        // while the old one keeps winning the lookup order.
        #[derive(Clone)]
        struct ReadOnly;
        impl Keychain for ReadOnly {
            fn get(&self) -> Result<Option<String>> {
                Ok(Some("older".into()))
            }
            fn set(&self, _: &str) -> Result<()> {
                Err(ShardsError::Validation("denied".into()))
            }
            fn clear(&self) -> Result<()> {
                Err(ShardsError::Validation("denied".into()))
            }
        }
        let rig = Rig::new("SHADOW");
        let store = SecretStore::new(&rig.env, Box::new(ReadOnly), rig.file(), vec![]);
        let err = store.set(SECRET).expect_err("must refuse");
        assert!(!err.to_string().contains(SECRET));
        assert!(!rig.file().exists());
    }

    #[test]
    fn clear_removes_the_keychain_item_and_the_file() {
        let rig = Rig::new("CLEAR");
        *rig.keychain.value.borrow_mut() = Some("a".into());
        put_file(&rig, "b");
        rig.store().clear().expect("clear");
        assert!(rig.keychain.value.borrow().is_none());
        assert!(!rig.file().exists());
        rig.store().clear().expect("clearing nothing is fine");
    }

    #[test]
    fn debug_and_errors_never_contain_the_token() {
        let mut rig = Rig::new("DEBUG");
        rig.keychain.broken = true;
        std::fs::write(rig.dotenv(), format!("{}={SECRET}\n", rig.env)).unwrap();
        let store = rig.store();
        let debug = format!("{store:?}");
        assert!(!debug.contains(SECRET), "{debug}");
        // A file write that fails (the parent is a regular file) must not echo the token.
        let blocker = rig.dir.path().join("blocker");
        std::fs::write(&blocker, "x").unwrap();
        let store = SecretStore::new(
            &rig.env,
            Box::new(rig.keychain.clone()),
            blocker.join("todoist"),
            vec![],
        );
        let err = store.set(SECRET).expect_err("write must fail");
        assert!(!err.to_string().contains(SECRET), "{err}");
        assert!(!format!("{err:?}").contains(SECRET));
    }

    #[test]
    fn a_symlinked_secret_file_is_not_read() {
        let rig = Rig::new("SYMLINK");
        let target = rig.dir.path().join("elsewhere");
        std::fs::write(&target, "from-link\n").unwrap();
        std::fs::create_dir_all(rig.file().parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&target, rig.file()).unwrap();
        assert_eq!(rig.store().get(), None);
    }

    /// The real `/usr/bin/security` path, against a throwaway service name (never the user's).
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "touches the real macOS keychain (throwaway service); run with --ignored"]
    fn the_macos_keychain_round_trips_without_argv() {
        let kc = MacKeychain::with_service("shards-todoist-unit-test");
        kc.clear().expect("start clean");
        assert_eq!(kc.get().expect("get"), None);
        kc.set(SECRET).expect("set");
        assert_eq!(kc.get().expect("get").as_deref(), Some(SECRET));
        kc.set("second-sentinel").expect("update with -U");
        assert_eq!(kc.get().expect("get").as_deref(), Some("second-sentinel"));
        kc.clear().expect("clear");
        assert_eq!(kc.get().expect("get"), None);
    }

    #[test]
    fn messages_name_the_integration_the_secret_belongs_to() {
        let dir = tempfile::tempdir().unwrap();
        // A file where the secrets directory should be.
        let blocked = dir.path().join("secrets");
        std::fs::write(&blocked, "").unwrap();
        for (service, name) in [(KEYCHAIN_SERVICE, "todoist"), ("shards-sync", "sync")] {
            let keychain = Fake {
                broken: true,
                ..Fake::default()
            };
            let mut store = SecretStore::new(
                "SHARDS_TEST_UNSET_LABEL",
                Box::new(keychain),
                blocked.join("token"),
                Vec::new(),
            );
            store.service = service.to_string();
            let error = store.set("abc").unwrap_err().to_string();
            assert!(error.starts_with(&format!("{name}: could not ")), "{error}");

            let error = DirKeychain(blocked.clone(), service.into())
                .set("abc")
                .unwrap_err()
                .to_string();
            assert_eq!(error, format!("{name}: keychain write failed"));
        }
    }
}
