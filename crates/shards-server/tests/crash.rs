//! The redo journal: a write is committed once or not at all, wherever the hub stops.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use shards::config::Config;
use shards::domain::tasks::{self, NewTask, Terminal};
use shards_server::db::Db;
use shards_server::vault::{Faults, Point, Vault, WriteError};

const GIB: u64 = 1 << 30;

/// Picks the points at which a test fails.
type At = fn(&Point) -> bool;

fn no_faults() -> Faults {
    Arc::new(|_| Ok(()))
}

/// Fails at `at` while the switch is on.
fn fail_at(at: At) -> (Faults, Arc<AtomicBool>) {
    let on = Arc::new(AtomicBool::new(true));
    let switch = on.clone();
    let faults: Faults = Arc::new(move |point| {
        if switch.load(Ordering::SeqCst) && at(&point) {
            return Err(std::io::Error::other("injected"));
        }
        Ok(())
    });
    (faults, on)
}

fn open(data: &Path) -> Vault {
    Vault::open(data, GIB, no_faults()).unwrap()
}

fn create(vault: &mut Vault, title: &str) -> String {
    add(vault, title, "").unwrap()
}

fn add(vault: &mut Vault, title: &str, body: &str) -> Result<String, WriteError> {
    vault.write(
        |cfg| {
            let new = NewTask {
                body: body.into(),
                ..NewTask::default()
            };
            Ok(tasks::create(cfg, title, new)?.id)
        },
        None,
    )
}

fn finish(vault: &mut Vault, id: &str) -> Result<(), WriteError> {
    vault.write(
        |cfg| tasks::terminate(cfg, id, Terminal::Finish, None, None).map(|_| ()),
        None,
    )
}

fn title(vault: &mut Vault, id: &str) -> Option<String> {
    vault
        .write(
            |cfg| Ok(tasks::get(cfg, id).ok().map(|view| view.item.title)),
            None,
        )
        .unwrap()
}

/// A path in the vault as it is on the volume.
fn volume(data: &Path, rel: &str) -> PathBuf {
    data.join("vault").join(rel)
}

fn journal_rows(data: &Path) -> i64 {
    let db = Db::open(&data.join("hub.sqlite")).unwrap();
    db.conn
        .query_row("SELECT COUNT(*) FROM journal", [], |row| row.get(0))
        .unwrap()
}

fn verdict_rows(data: &Path) -> i64 {
    let db = Db::open(&data.join("hub.sqlite")).unwrap();
    db.conn
        .query_row("SELECT COUNT(*) FROM requests", [], |row| row.get(0))
        .unwrap()
}

/// Every file of the volume with its bytes.
fn files(data: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    fn walk(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            } else {
                let body = std::fs::read(&path).unwrap();
                out.push((path, body));
            }
        }
    }
    let mut out = Vec::new();
    walk(&data.join("vault"), &mut out);
    out.sort();
    out
}

fn verdicts(vault: &mut Vault, id: &str) -> Result<(), WriteError> {
    let id = id.to_string();
    vault.write(
        |_| Ok(()),
        Some(Box::new(move |records, ()| {
            records.store_verdicts("laptop", &id, &[])
        })),
    )
}

#[test]
fn a_crash_at_each_point_keeps_the_write_or_nothing() {
    let points: [(At, bool); 4] = [
        (|p| matches!(p, Point::BeforeCommit), false),
        (|p| matches!(p, Point::AfterCommit), true),
        (|p| matches!(p, Point::Apply(1)), true),
        (|p| matches!(p, Point::BeforeClear), true),
    ];
    for (n, (point, committed)) in points.into_iter().enumerate() {
        let data = tempfile::tempdir().unwrap();
        let data = data.path();
        let id = create(&mut open(data), "Ship it");
        let before = files(data);
        let head = open(data).head();

        let (faults, _) = fail_at(point);
        let mut vault = Vault::open(data, GIB, faults).unwrap();
        assert_eq!(finish(&mut vault, &id).is_ok(), committed, "point {n}");
        drop(vault);

        let vault = open(data);
        let (old, new) = (format!("tasks/open/{id}.md"), format!("tasks/done/{id}.md"));
        assert_eq!(volume(data, &new).exists(), committed, "point {n}");
        assert_eq!(volume(data, &old).exists(), !committed, "point {n}");
        assert_eq!(journal_rows(data), 0, "point {n}");
        assert_eq!(vault.head(), head + u64::from(committed), "point {n}");
        if !committed {
            assert_eq!(files(data), before);
        }
    }
}

#[test]
fn a_failed_apply_is_committed_then_refuses_new_writes() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let (faults, on) = fail_at(|p| matches!(p, Point::Apply(_)));
    let mut vault = Vault::open(data, GIB, faults).unwrap();

    let first = create(&mut vault, "First");
    assert!(!vault.healthy());
    assert_eq!(vault.head(), 1);
    assert!(!volume(data, &format!("tasks/open/{first}.md")).exists());

    let refused = add(&mut vault, "Second", "");
    assert!(
        matches!(refused, Err(WriteError::Unavailable)),
        "{refused:?}"
    );
    assert_eq!(title(&mut vault, &first).as_deref(), Some("First"));
    let page = vault.page(0).unwrap();
    assert_eq!(page.records.len(), 1, "the refused task is gone");
    assert!(page.records[0].text.as_deref().unwrap().contains("First"));

    on.store(false, Ordering::SeqCst);
    let second = create(&mut vault, "Second");
    assert!(vault.healthy());
    for id in [first, second] {
        assert!(volume(data, &format!("tasks/open/{id}.md")).exists());
    }
    assert_eq!(journal_rows(data), 0);
}

#[test]
fn a_pending_journal_is_applied_by_commit_without_a_new_write() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let (faults, on) = fail_at(|p| matches!(p, Point::Apply(_)));
    let mut vault = Vault::open(data, GIB, faults).unwrap();
    let id = create(&mut vault, "First");

    on.store(false, Ordering::SeqCst);
    vault.commit().unwrap();
    assert!(vault.healthy());
    assert!(volume(data, &format!("tasks/open/{id}.md")).exists());
    assert_eq!(vault.head(), 1);
}

#[test]
fn a_core_error_or_panic_restores_the_working_copy() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let mut vault = open(data);
    let id = create(&mut vault, "Keep me");
    let before = files(data);

    for panics in [false, true] {
        let failed = vault.write(
            |cfg| -> shards::Result<()> {
                tasks::terminate(cfg, &id, Terminal::Finish, None, None)?;
                tasks::create(cfg, "Half done", NewTask::default())?;
                assert!(!panics, "injected panic");
                Err(shards::ShardsError::Validation("injected".into()))
            },
            None,
        );
        assert!(matches!(failed, Err(WriteError::Core(_))), "{failed:?}");
        // The next commit finds nothing left over.
        vault.commit().unwrap();
        assert_eq!(vault.head(), 1);
        assert_eq!(files(data), before);
        assert_eq!(title(&mut vault, &id).as_deref(), Some("Keep me"));
        assert_eq!(vault.page(0).unwrap().records.len(), 1);
    }
}

#[test]
fn a_recorded_request_commits_without_a_file_change() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let mut vault = open(data);
    verdicts(&mut vault, "r1").unwrap();
    assert_eq!(vault.verdicts("laptop", "r1").unwrap(), Some(Vec::new()));
    assert_eq!(vault.verdicts("laptop", "r2").unwrap(), None);
    assert_eq!(vault.head(), 0);
    assert_eq!(journal_rows(data), 0);
}

#[test]
fn a_recorded_request_restates_the_record_the_sender_holds_wrong() {
    let data = tempfile::tempdir().unwrap();
    let mut vault = open(data.path());
    let id = create(&mut vault, "Ship it");
    let revs = vault.revs();
    let key = id.clone();
    vault
        .write(
            |_| Ok(()),
            Some(Box::new(move |records, ()| {
                records.restate(&key, Some("another text")).map(|_| ())
            })),
        )
        .unwrap();
    assert_eq!(vault.head(), 2);
    assert_eq!(*revs.borrow(), 2);
    assert_eq!(vault.page(1).unwrap().records[0].key, id);
}

#[test]
fn a_deleted_task_keeps_its_last_text() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let mut vault = open(data);
    let id = create(&mut vault, "Ship it");
    let text = std::fs::read(volume(data, &format!("tasks/open/{id}.md"))).unwrap();
    vault
        .write(|cfg| tasks::delete(cfg, &id).map(|_| ()), None)
        .unwrap();

    let (path, last) = vault.tombstone(&id).unwrap().unwrap();
    assert_eq!((path, last), (format!("tasks/open/{id}.md"), text));
    assert!(!volume(data, &format!("tasks/open/{id}.md")).exists());
    assert!(!volume(data, ".shards/trash").exists());
    assert!(!volume(data, "tasks/.locks").exists());
}

#[test]
fn growth_over_the_limit_is_refused_and_delete_still_works() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let id = create(&mut open(data), "Ship it");

    let mut vault = Vault::open(data, 10, no_faults()).unwrap();
    let refused = add(&mut vault, "More", "");
    assert!(matches!(refused, Err(WriteError::Full)), "{refused:?}");
    assert_eq!(vault.head(), 1);
    assert_eq!(vault.page(0).unwrap().records.len(), 1);

    let status = |cfg: &Config| {
        let dir = cfg.vault().join(".shards/todoist");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("status.json"), "{\"state\":\"error\"}")?;
        Ok(())
    };
    vault.write(status, None).unwrap();
    assert!(volume(data, ".shards/todoist/status.json").exists());

    vault
        .write(|cfg| tasks::delete(cfg, &id).map(|_| ()), None)
        .unwrap();
    assert!(!volume(data, &format!("tasks/open/{id}.md")).exists());
}

#[test]
fn an_unchanged_call_writes_nothing() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let mut vault = open(data);
    let id = create(&mut vault, "Ship it");
    let before = files(data);
    let db = std::fs::read(data.join("hub.sqlite")).unwrap();
    let revs = vault.revs();

    assert_eq!(title(&mut vault, &id).as_deref(), Some("Ship it"));
    // The same bytes in a new file are no change either.
    let path = format!("tasks/open/{id}.md");
    vault
        .write(
            |cfg| {
                let path = cfg.vault().join(&path);
                let text = std::fs::read_to_string(&path)?;
                shards::storage::atomic_write(&path, &text)
            },
            None,
        )
        .unwrap();
    vault.commit().unwrap();

    assert_eq!(std::fs::read(data.join("hub.sqlite")).unwrap(), db);
    assert_eq!(files(data), before);
    assert_eq!(journal_rows(data), 0);
    assert_eq!(vault.head(), 1);
    assert!(!revs.has_changed().unwrap());
}

#[test]
fn a_full_disk_is_reported_and_the_working_copy_restored() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let mut vault = open(data);
    create(&mut vault, "Ship it");
    let before = files(data);
    let mut file = PathBuf::new();

    let failed = vault.write(
        |cfg| -> shards::Result<()> {
            file = cfg.vault().join("tasks/open/t-HALF0000.md");
            std::fs::write(&file, "half")?;
            Err(std::io::Error::from_raw_os_error(28).into())
        },
        Some(Box::new(|records, ()| {
            records.store_verdicts("laptop", "r1", &[])
        })),
    );

    assert!(matches!(failed, Err(WriteError::DiskFull)), "{failed:?}");
    assert!(!file.exists());
    assert_eq!(verdict_rows(data), 0);
    assert_eq!(files(data), before);
    assert_eq!(vault.head(), 1);
}

#[test]
fn a_task_file_that_is_not_utf8_stays_and_is_never_sent_as_deleted() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    drop(open(data));
    let bytes = [0xff, 0xfe, b'\n'];
    std::fs::create_dir_all(volume(data, "tasks/open")).unwrap();
    std::fs::write(volume(data, "tasks/open/t-BADBYTES.md"), bytes).unwrap();

    let mut vault = open(data);
    let id = create(&mut vault, "Ship it");

    assert_eq!(
        std::fs::read(volume(data, "tasks/open/t-BADBYTES.md")).unwrap(),
        bytes
    );
    let page = vault.page(0).unwrap();
    assert_eq!(page.records.len(), 1);
    assert_eq!(page.records[0].key, id);
}

#[test]
fn bytes_that_are_not_utf8_reach_the_volume_unchanged() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let mut vault = open(data);
    let bytes = [0xff, 0x00, 0xfe];
    vault
        .write(
            |cfg| {
                std::fs::write(cfg.vault().join("blob.bin"), bytes)?;
                Ok(())
            },
            None,
        )
        .unwrap();
    assert_eq!(std::fs::read(volume(data, "blob.bin")).unwrap(), bytes);
}

#[test]
fn a_commit_that_reports_an_error_but_landed_is_committed() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let (faults, _) = fail_at(|p| matches!(p, Point::Committed));
    let mut vault = Vault::open(data, GIB, faults).unwrap();

    let id = create(&mut vault, "Ship it");
    assert_eq!(vault.head(), 1);
    assert!(volume(data, &format!("tasks/open/{id}.md")).exists());
    assert_eq!(journal_rows(data), 0);
    verdicts(&mut vault, "r1").unwrap();
    assert_eq!(vault.verdicts("laptop", "r1").unwrap(), Some(Vec::new()));
    assert_eq!(vault.page(0).unwrap().records.len(), 1);
}

#[test]
fn an_unreadable_database_after_a_commit_refuses_calls_until_it_reads_again() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let (faults, on) = fail_at(|p| matches!(p, Point::Committed | Point::Reread));
    let mut vault = Vault::open(data, GIB, faults).unwrap();

    let failed = add(&mut vault, "Ship it", "");
    assert!(matches!(failed, Err(WriteError::Storage)), "{failed:?}");
    assert!(!vault.healthy());
    assert!(matches!(vault.page(0), Err(WriteError::Storage)));
    assert!(matches!(vault.commit(), Err(WriteError::Storage)));
    assert!(matches!(vault.epoch(), Err(WriteError::Storage)));
    assert!(matches!(
        vault.verdicts("laptop", "r1"),
        Err(WriteError::Storage)
    ));

    on.store(false, Ordering::SeqCst);
    // The first call restores the copy, and says so.
    assert!(matches!(vault.commit(), Err(WriteError::Storage)));
    vault.commit().unwrap();
    assert!(vault.healthy());
    assert_eq!(vault.head(), 1);
    let page = vault.page(0).unwrap();
    assert_eq!(page.records.len(), 1);
    assert!(volume(data, &format!("tasks/open/{}.md", page.records[0].key)).exists());
    assert_eq!(journal_rows(data), 0);
}

#[test]
fn a_commit_that_does_not_land_is_restored() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let mut vault = open(data);

    // A reader on another connection makes COMMIT itself fail, after the busy timeout.
    let reader = Db::open(&data.join("hub.sqlite")).unwrap();
    reader.conn.execute_batch("BEGIN").unwrap();
    reader
        .conn
        .query_row("SELECT COUNT(*) FROM journal", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap();
    let failed = add(&mut vault, "Refused", "");
    assert!(matches!(failed, Err(WriteError::Storage)), "{failed:?}");
    reader.conn.execute_batch("COMMIT").unwrap();

    vault.commit().unwrap();
    assert_eq!(vault.head(), 0);
    assert_eq!(vault.page(0).unwrap().records.len(), 0);
    assert!(files(data).is_empty());
}

#[test]
fn a_failed_restore_is_done_before_the_next_write() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let (faults, on) = fail_at(|p| matches!(p, Point::Restore));
    on.store(false, Ordering::SeqCst);
    let mut vault = Vault::open(data, GIB, faults).unwrap();
    create(&mut vault, "Kept");
    on.store(true, Ordering::SeqCst);

    let refused = vault.write(
        |cfg| -> shards::Result<()> {
            tasks::create(cfg, "Refused", NewTask::default())?;
            Err(shards::ShardsError::Validation("injected".into()))
        },
        None,
    );
    assert!(matches!(refused, Err(WriteError::Core(_))), "{refused:?}");
    assert!(!vault.healthy());
    assert!(matches!(vault.page(0), Err(WriteError::Storage)));
    let waiting = add(&mut vault, "Waiting", "");
    assert!(matches!(waiting, Err(WriteError::Storage)), "{waiting:?}");

    on.store(false, Ordering::SeqCst);
    create(&mut vault, "Next");
    assert!(vault.healthy());
    assert_eq!(files(data).len(), 2);
    assert_eq!(vault.head(), 2);
    assert_eq!(vault.page(0).unwrap().records.len(), 2);
}

#[test]
fn a_panic_while_recording_restores_the_working_copy() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let mut vault = open(data);

    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        vault.write(
            |cfg| tasks::create(cfg, "Refused", NewTask::default()),
            Some(Box::new(|_, _| panic!("injected panic"))),
        )
    }));
    assert!(panicked.is_err());
    assert!(matches!(vault.page(0), Err(WriteError::Storage)));

    create(&mut vault, "Next");
    assert_eq!(files(data).len(), 1);
    assert_eq!(vault.page(0).unwrap().records.len(), 1);
}

#[test]
fn a_linked_folder_is_never_written_through() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let outside = tempfile::tempdir().unwrap();
    let mut vault = open(data);
    std::fs::create_dir_all(volume(data, "tasks")).unwrap();
    std::os::unix::fs::symlink(outside.path(), volume(data, "tasks/open")).unwrap();

    let refused = add(&mut vault, "Ship it", "");
    assert!(matches!(refused, Err(WriteError::Storage)), "{refused:?}");
    assert_eq!(vault.head(), 0);
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);

    std::fs::remove_file(volume(data, "tasks/open")).unwrap();
    create(&mut vault, "Next");
    assert_eq!(files(data).len(), 1);
}

#[test]
fn a_pending_journal_is_not_applied_through_a_link() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let outside = tempfile::tempdir().unwrap();
    let (faults, on) = fail_at(|p| matches!(p, Point::Apply(_)));
    let mut vault = Vault::open(data, GIB, faults).unwrap();
    create(&mut vault, "Ship it");
    std::fs::create_dir_all(volume(data, "tasks")).unwrap();
    std::os::unix::fs::symlink(outside.path(), volume(data, "tasks/open")).unwrap();

    on.store(false, Ordering::SeqCst);
    vault.commit().unwrap();
    assert!(!vault.healthy());
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[test]
fn a_linked_folder_in_use_stops_the_start() {
    for link in [
        "tasks",
        "tasks/done",
        ".shards",
        ".shards/todoist",
        ".shards/todoist/deleted",
    ] {
        let data = tempfile::tempdir().unwrap();
        let data = data.path();
        let outside = tempfile::tempdir().unwrap();
        let link = volume(data, link);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(outside.path(), &link).unwrap();

        let error = Vault::open(data, GIB, no_faults()).err().unwrap();
        let message = error.to_string();
        assert!(message.contains("is a link"), "{message}");
        assert!(message.contains(link.to_str().unwrap()), "{message}");
    }
}

#[test]
fn an_old_text_that_cannot_be_read_fails_the_delete() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let mut vault = open(data);
    let id = create(&mut vault, "Ship it");
    let path = volume(data, &format!("tasks/open/{id}.md"));
    let text = std::fs::read(&path).unwrap();
    // A folder where the file was: reading it fails, and not with "not found".
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();

    let failed = vault.write(|cfg| tasks::delete(cfg, &id).map(|_| ()), None);
    assert!(matches!(failed, Err(WriteError::Storage)), "{failed:?}");
    assert_eq!(journal_rows(data), 0);
    assert!(vault.tombstone(&id).unwrap().is_none());

    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, &text).unwrap();
    assert_eq!(title(&mut vault, &id).as_deref(), Some("Ship it"));
    assert_eq!(vault.head(), 1);
}

#[test]
fn a_commit_that_had_to_restore_first_reports_the_dropped_edits() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let (faults, on) = fail_at(|p| matches!(p, Point::Restore));
    let mut vault = Vault::open(data, GIB, faults).unwrap();
    let refused = vault.write(
        |_| -> shards::Result<()> { Err(shards::ShardsError::Validation("injected".into())) },
        None,
    );
    assert!(refused.is_err());

    on.store(false, Ordering::SeqCst);
    let cfg = vault.config().unwrap();
    tasks::create(&cfg, "Edited on a stale copy", NewTask::default()).unwrap();
    assert!(matches!(vault.commit(), Err(WriteError::Storage)));
    vault.commit().unwrap();
    assert!(files(data).is_empty());
}

#[test]
fn edits_made_before_an_unknown_commit_is_recovered_are_reported_dropped() {
    let data = tempfile::tempdir().unwrap();
    let data = data.path();
    let (faults, on) = fail_at(|p| matches!(p, Point::Committed | Point::Reread));
    let mut vault = Vault::open(data, GIB, faults).unwrap();
    assert!(add(&mut vault, "Landed", "").is_err());

    on.store(false, Ordering::SeqCst);
    let cfg = vault.config().unwrap();
    tasks::create(&cfg, "Edited on a stale copy", NewTask::default()).unwrap();
    assert!(matches!(vault.commit(), Err(WriteError::Storage)));
    vault.commit().unwrap();
    assert_eq!(files(data).len(), 1);
    assert_eq!(vault.page(0).unwrap().records.len(), 1);
}
