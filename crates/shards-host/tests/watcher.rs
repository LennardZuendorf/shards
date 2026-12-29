//! The vault watcher behind `vault://changed`: what it reports, what it skips, and that dropping
//! it ends the reports.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use shards_host::{watch, Host, VaultChange, Watcher};

const DEBOUNCE: Duration = Duration::from_millis(50);
/// Long enough for several debounce ticks on a loaded runner.
const QUIET: Duration = Duration::from_millis(600);

struct Vault {
    _dir: tempfile::TempDir,
    root: PathBuf,
    cfg: PathBuf,
}

/// Only `tasks/` exists: the notes root stays missing until a test creates it.
fn vault() -> Vault {
    let dir = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(dir.path()).unwrap();
    let root = base.join("vault");
    std::fs::create_dir_all(root.join("tasks")).unwrap();
    std::fs::create_dir_all(base.join("conf")).unwrap();
    let cfg = base.join("conf/config.toml");
    std::fs::write(
        &cfg,
        format!("[core]\nvault_path = \"{}\"\n", root.display()),
    )
    .unwrap();
    Vault {
        _dir: dir,
        root,
        cfg,
    }
}

fn start(v: &Vault) -> (Watcher, Receiver<VaultChange>) {
    let host = Host::new(Some(v.cfg.clone()), Some(v.root.clone()));
    let (send, receive) = channel();
    let watcher = watch(
        &host,
        DEBOUNCE,
        move |change| {
            let _ = send.send(change);
        },
        || {},
    )
    .unwrap();
    (watcher, receive)
}

/// Collect changes until one names `path`, or fail after five seconds.
fn until_path(changes: &Receiver<VaultChange>, path: &std::path::Path) -> VaultChange {
    let wanted = path.display().to_string();
    let deadline = Instant::now() + Duration::from_secs(5);
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match changes.recv_timeout(left) {
            Ok(change) if change.paths.contains(&wanted) => return change,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    panic!("no change named {wanted}");
}

fn drain(changes: &Receiver<VaultChange>) -> Vec<VaultChange> {
    std::iter::from_fn(|| changes.recv_timeout(QUIET).ok()).collect()
}

#[test]
fn an_outside_write_is_reported_with_its_space_and_path() {
    let v = vault();
    let (_watcher, changes) = start(&v);
    let file = v.root.join("tasks/a.md");
    std::fs::write(&file, "one").unwrap();
    assert_eq!(until_path(&changes, &file).spaces, ["tasks"]);
    std::fs::remove_file(&file).unwrap();
    assert_eq!(until_path(&changes, &file).spaces, ["tasks"]);
}

#[test]
fn dot_paths_and_files_outside_the_roots_are_ignored() {
    let v = vault();
    std::fs::create_dir_all(v.root.join("tasks/.locks")).unwrap();
    let (_watcher, changes) = start(&v);
    std::fs::write(v.root.join("tasks/.locks/a.lock"), "x").unwrap();
    std::fs::write(v.root.join("tasks/.hidden.md"), "x").unwrap();
    std::fs::write(v.root.join("stray.md"), "x").unwrap();
    let seen = drain(&changes);
    assert!(seen.is_empty(), "{seen:?}");
}

#[test]
fn a_root_created_after_the_start_is_watched() {
    let v = vault();
    let (_watcher, changes) = start(&v);
    std::fs::create_dir(v.root.join("notes")).unwrap();
    // The new root invalidates everything once, which moves the watch onto it.
    assert!(!drain(&changes).is_empty());
    let file = v.root.join("notes/n.md");
    std::fs::write(&file, "one").unwrap();
    assert_eq!(until_path(&changes, &file).spaces, ["notes"]);
}

#[test]
fn a_config_edit_invalidates_every_space() {
    let v = vault();
    let (_watcher, changes) = start(&v);
    let mut text = std::fs::read_to_string(&v.cfg).unwrap();
    text.push_str("# edited\n");
    std::fs::write(&v.cfg, text).unwrap();
    let change = changes.recv_timeout(Duration::from_secs(5)).unwrap();
    for space in ["notes", "tasks", "memories", "scratch", "assets"] {
        assert!(change.spaces.iter().any(|s| s == space), "{change:?}");
    }
}

#[test]
fn dropping_the_watcher_stops_the_reports() {
    let v = vault();
    let (watcher, changes) = start(&v);
    drop(watcher);
    std::fs::write(v.root.join("tasks/late.md"), "x").unwrap();
    assert!(changes.recv_timeout(QUIET).is_err());
}
