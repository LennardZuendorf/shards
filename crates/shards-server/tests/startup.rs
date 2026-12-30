//! Startup: one hub per data folder, the volume compared with what the database knows, and a
//! working copy that never follows a link.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use shards::domain::tasks::{self, NewTask};
use shards::sync::Record;
use shards_server::vault::{new_epoch, StartError, Vault};

mod support;

use support::no_faults;

const GIB: u64 = 1 << 30;

fn open(data: &Path) -> Vault {
    Vault::open(data, GIB, no_faults()).unwrap()
}

fn create(vault: &mut Vault, title: &str) -> String {
    vault
        .write(
            |cfg| Ok(tasks::create(cfg, title, NewTask::default())?.id),
            None,
        )
        .unwrap()
}

/// A data folder with this many tasks and no hub running on it.
fn seeded(count: usize) -> (tempfile::TempDir, Vec<String>) {
    let data = tempfile::tempdir().unwrap();
    let mut vault = open(data.path());
    let ids = (0..count)
        .map(|n| create(&mut vault, &format!("Task {n}")))
        .collect();
    drop(vault);
    (data, ids)
}

fn volume(data: &Path, rel: &str) -> PathBuf {
    data.join("vault").join(rel)
}

fn task(data: &Path, id: &str) -> PathBuf {
    volume(data, &format!("tasks/open/{id}.md"))
}

fn record<'a>(records: &'a [Record], key: &str) -> &'a Record {
    records.iter().find(|r| r.key == key).unwrap()
}

fn private_memory() -> &'static str {
    "---\nid: m-CARD\ntype: memory\ntitle: My card\ntags: []\nowner: alice\n\
      created: 2026-01-02T00:00:00Z\nupdated: 2026-01-02T00:00:00Z\nrelated: []\n\
      scope: private\nunknown_custom: [a, b]\n---\n\n  Keep exact spaces  \n\nAnother line\n"
}

#[test]
fn memory_backfill_keeps_exact_bytes_and_tracks_renames_by_frontmatter_id() {
    let (data, _) = seeded(1);
    let original = volume(data.path(), "memories/m-CARD.md");
    fs::create_dir_all(original.parent().unwrap()).unwrap();
    fs::write(&original, private_memory()).unwrap();
    let vault = open(data.path());
    assert_eq!(vault.page(0).unwrap().records.len(), 1);
    assert_eq!(vault.stored_memory_head().unwrap(), 1);
    drop(vault);

    let renamed = volume(data.path(), "memories/archive/card.md");
    fs::create_dir_all(renamed.parent().unwrap()).unwrap();
    fs::rename(original, &renamed).unwrap();
    let mut vault = open(data.path());
    assert_eq!(
        vault.memory_paths().unwrap()["m-CARD"],
        "memories/archive/card.md"
    );
    let page = vault.memory_page(1).unwrap();
    assert_eq!(page.rev, 2);
    assert_eq!(
        record(&page.records, "m-CARD").text.as_deref(),
        Some(private_memory())
    );
    assert_eq!(vault.head(), 1);
    assert_eq!(*vault.revs().borrow(), 1);

    vault
        .write(
            |cfg| {
                fs::remove_file(cfg.vault().join("memories/archive/card.md"))?;
                Ok(())
            },
            None,
        )
        .unwrap();
    assert!(vault.memory_deleted("m-CARD").unwrap());
    assert_eq!(
        vault.tombstone("m-CARD").unwrap(),
        Some((
            "memories/archive/card.md".into(),
            private_memory().as_bytes().into()
        ))
    );
    assert!(!renamed.exists());
    let reused = vault.write(
        |cfg| {
            let rewritten = private_memory().replace("My card", "Unrelated new record");
            fs::write(cfg.vault().join("memories/archive/card.md"), rewritten)?;
            Ok(())
        },
        None,
    );
    assert!(reused.is_err());
    assert!(vault.memory_deleted("m-CARD").unwrap());
    assert!(vault.healthy());
    drop(vault);
    fs::write(&renamed, private_memory()).unwrap();

    let vault = open(data.path());
    assert!(vault.memory_quarantined("m-CARD"));
    assert!(vault.memory_deleted("m-CARD").unwrap());
    assert!(!vault
        .config()
        .unwrap()
        .vault()
        .join("memories/archive/card.md")
        .exists());
    assert_eq!(
        record(&vault.memory_page(2).unwrap().records, "m-CARD").text,
        None
    );
}

#[test]
fn missing_root_and_duplicate_files_cannot_become_memory_deletions() {
    let data = tempfile::tempdir().unwrap();
    let original = volume(data.path(), "memories/m-CARD.md");
    fs::create_dir_all(original.parent().unwrap()).unwrap();
    fs::write(&original, private_memory()).unwrap();
    assert_eq!(open(data.path()).stored_memory_head().unwrap(), 1);

    let away = data.path().join("disconnected-memory-root");
    fs::rename(original.parent().unwrap(), &away).unwrap();
    let vault = open(data.path());
    assert!(vault.memory_quarantined("m-CARD"));
    assert!(vault.memory_page(0).unwrap().records.is_empty());
    assert!(!vault.memory_deleted("m-CARD").unwrap());
    drop(vault);
    fs::rename(away, original.parent().unwrap()).unwrap();

    let duplicate = volume(data.path(), "memories/second-copy.md");
    fs::write(&duplicate, private_memory()).unwrap();
    let vault = open(data.path());
    assert!(vault.memory_quarantined("m-CARD"));
    assert!(vault.memory_page(0).unwrap().records.is_empty());
    assert!(!vault.memory_deleted("m-CARD").unwrap());
    let working = vault.config().unwrap();
    assert!(!working.vault().join("memories/m-CARD.md").exists());
    assert!(!working.vault().join("memories/second-copy.md").exists());
    drop(vault);

    fs::remove_file(duplicate).unwrap();
    let vault = open(data.path());
    let page = vault.memory_page(1).unwrap();
    assert!(!vault.memory_quarantined("m-CARD"));
    assert_eq!(page.rev, 2);
    assert_eq!(
        record(&page.records, "m-CARD").text.as_deref(),
        Some(private_memory())
    );
}

#[test]
fn memory_journal_replays_the_conflict_and_deletion_together() {
    use shards_server::vault::Point;
    use support::fail_at;

    let data = tempfile::tempdir().unwrap();
    let original = volume(data.path(), "memories/m-CARD.md");
    let hash: String = shards::ids::sha256_hex(private_memory().as_bytes())
        .chars()
        .take(12)
        .collect();
    let name = format!("m-CARD.{hash}.md");
    let conflict_path = format!("memories/.conflicts/{name}");
    fs::create_dir_all(original.parent().unwrap()).unwrap();
    fs::write(&original, private_memory()).unwrap();
    let (faults, _) = fail_at(|point| matches!(point, Point::AfterCommit));
    let mut vault = Vault::open(data.path(), GIB, faults).unwrap();
    vault
        .write(
            |cfg| {
                let conflict = cfg.vault().join(&conflict_path);
                fs::create_dir_all(conflict.parent().unwrap())?;
                fs::write(conflict, private_memory())?;
                fs::remove_file(cfg.vault().join("memories/m-CARD.md"))?;
                Ok(())
            },
            None,
        )
        .unwrap();
    assert!(original.exists());
    assert!(!volume(data.path(), &conflict_path).exists());
    drop(vault);

    let vault = open(data.path());
    assert!(!original.exists());
    let conflict = volume(data.path(), &conflict_path);
    assert_eq!(fs::read_to_string(&conflict).unwrap(), private_memory());
    let mode = fs::metadata(conflict.parent().unwrap())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    let page = vault.memory_page(1).unwrap();
    assert_eq!(page.records.len(), 2);
    assert_eq!(record(&page.records, "m-CARD").text, None);
    assert_eq!(
        record(&page.records, &format!("memory-conflict/{name}"))
            .text
            .as_deref(),
        Some(private_memory())
    );
    assert!(vault.page(0).unwrap().records.is_empty());
}

#[test]
fn a_second_hub_waits_for_the_lock_and_gives_up() {
    let data = tempfile::tempdir().unwrap();
    let first = open(data.path());

    let wait = Duration::from_millis(100);
    let started = Instant::now();
    let second = Vault::open_waiting(data.path(), GIB, no_faults(), wait);
    assert!(matches!(second, Err(StartError::Locked)));
    assert!(started.elapsed() >= wait);

    drop(first);
    Vault::open_waiting(data.path(), GIB, no_faults(), wait).unwrap();
}

#[test]
fn a_hub_that_waits_gets_the_lock_when_the_other_stops() {
    let data = tempfile::tempdir().unwrap();
    let first = open(data.path());
    let stop = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(first);
    });
    Vault::open_waiting(data.path(), GIB, no_faults(), Duration::from_secs(10)).unwrap();
    stop.join().unwrap();
}

#[test]
fn a_file_edited_while_closed_gets_a_new_revision() {
    let (data, ids) = seeded(2);
    let head = open(data.path()).head();
    let path = task(data.path(), &ids[0]);
    let edited = fs::read_to_string(&path).unwrap() + "Edited by hand\n";
    fs::write(&path, &edited).unwrap();

    let vault = open(data.path());
    assert_eq!(vault.head(), head + 1);
    assert_eq!(*vault.revs().borrow(), head + 1);
    let records = vault.page(head).unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(record(&records, &ids[0]).text.as_deref(), Some(&*edited));
    drop(vault);
    assert_eq!(open(data.path()).head(), head + 1, "seen once");
}

#[test]
fn a_file_moved_while_closed_stays_one_record() {
    let (data, ids) = seeded(1);
    let from = task(data.path(), &ids[0]);
    let to = volume(data.path(), &format!("tasks/done/{}.md", ids[0]));
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    fs::rename(from, to).unwrap();

    let records = open(data.path()).page(0).unwrap().records;
    assert_eq!(records.len(), 1);
    assert!(records[0].text.is_some());
    assert_eq!(records[0].rev, 2);
}

#[test]
fn a_file_removed_while_closed_becomes_a_delete() {
    let (data, ids) = seeded(2);
    fs::remove_file(task(data.path(), &ids[0])).unwrap();

    let vault = open(data.path());
    let records = vault.page(2).unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(record(&records, &ids[0]).text, None);
    assert!(vault.tombstone(&ids[0]).unwrap().is_none());
}

#[test]
fn many_missing_files_stop_the_start() {
    let (data, ids) = seeded(20);
    for id in &ids[..6] {
        fs::remove_file(task(data.path(), id)).unwrap();
    }
    let refused = Vault::open(data.path(), GIB, no_faults()).err().unwrap();
    assert!(
        matches!(
            refused,
            StartError::Missing {
                missing: 6,
                total: 20
            }
        ),
        "{refused:?}"
    );
    assert!(refused.to_string().contains("new-epoch"), "{refused}");
    // Nothing was accepted on the way.
    assert!(Vault::open(data.path(), GIB, no_faults()).is_err());
}

#[test]
fn a_quarter_of_the_files_missing_opens() {
    let (data, ids) = seeded(20);
    for id in &ids[..5] {
        fs::remove_file(task(data.path(), id)).unwrap();
    }
    assert_eq!(open(data.path()).head(), 25);
}

#[test]
fn a_new_epoch_accepts_the_volume() {
    let (data, ids) = seeded(20);
    let before = open(data.path()).epoch().unwrap();
    for id in &ids[..6] {
        fs::remove_file(task(data.path(), id)).unwrap();
    }

    new_epoch(data.path()).unwrap();

    let vault = open(data.path());
    assert_ne!(vault.epoch().unwrap(), before);
    let records = vault.page(0).unwrap().records;
    assert_eq!(records.iter().filter(|r| r.text.is_none()).count(), 6);
}

#[test]
fn a_lost_database_starts_a_new_epoch() {
    let (data, ids) = seeded(1);
    let before = open(data.path()).epoch().unwrap();
    fs::remove_file(data.path().join("hub.sqlite")).unwrap();

    let vault = open(data.path());
    assert_ne!(vault.epoch().unwrap(), before);
    assert!(record(&vault.page(0).unwrap().records, &ids[0])
        .text
        .is_some());
}

#[test]
fn links_and_other_files_survive_untouched() {
    let (data, _) = seeded(1);
    let data = data.path();
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("secret.md");
    fs::write(&secret, "secret").unwrap();
    fs::create_dir_all(volume(data, "notes")).unwrap();
    let links = [
        ("tasks/open/t-link.md", secret.clone()),
        ("notes/shared", outside.path().to_path_buf()),
        ("dangling", outside.path().join("nothing")),
    ];
    for (link, target) in &links {
        symlink(target, volume(data, link)).unwrap();
    }
    let files: [(&str, &[u8]); 2] = [
        ("tasks/open/.DS_Store", b"\0\x01store"),
        ("notes/picture.bin", &[0xff, 0xfe, 0x00]),
    ];
    for (file, body) in files {
        fs::write(volume(data, file), body).unwrap();
    }

    let mut vault = open(data);
    create(&mut vault, "Next");

    for (link, target) in &links {
        assert_eq!(&fs::read_link(volume(data, link)).unwrap(), target);
    }
    for (file, body) in files {
        assert_eq!(fs::read(volume(data, file)).unwrap(), body, "{file}");
    }
    assert_eq!(fs::read_to_string(secret).unwrap(), "secret");
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 1);
    assert_eq!(vault.page(0).unwrap().records.len(), 2);
}

#[test]
fn a_task_that_is_not_text_is_left_alone() {
    let (data, ids) = seeded(2);
    let path = task(data.path(), &ids[0]);
    let body = b"private \xff words";
    fs::write(&path, body).unwrap();

    let mut vault = open(data.path());
    create(&mut vault, "Next");

    let page = vault.page(0).unwrap();
    assert!(page.records.iter().all(|r| r.text.is_some()), "no delete");
    assert!(page.records.iter().all(|r| r.key != ids[0]), "left out");
    assert_eq!(fs::read(&path).unwrap(), body);
}

#[test]
fn a_file_that_is_not_text_is_logged_by_path_only() {
    let (data, ids) = seeded(1);
    fs::write(task(data.path(), &ids[0]), b"private \xff words").unwrap();

    let run = std::process::Command::new(env!("CARGO_BIN_EXE_shards-server"))
        .arg("new-epoch")
        .env_clear()
        .env("SHARDS_DATA_DIR", data.path())
        .output()
        .unwrap();

    let log = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{log}");
    assert!(log.contains(&format!("tasks/open/{}.md", ids[0])), "{log}");
    assert!(!log.contains("private"), "{log}");
}

#[test]
fn a_task_replaced_by_a_link_is_logged_as_deleted() {
    let (data, ids) = seeded(1);
    let outside = tempfile::tempdir().unwrap();
    let elsewhere = outside.path().join("task.md");
    fs::rename(task(data.path(), &ids[0]), &elsewhere).unwrap();
    symlink(&elsewhere, task(data.path(), &ids[0])).unwrap();

    let run = std::process::Command::new(env!("CARGO_BIN_EXE_shards-server"))
        .arg("new-epoch")
        .env_clear()
        .env("SHARDS_DATA_DIR", data.path())
        .output()
        .unwrap();

    let log = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{log}");
    assert!(
        log.contains(&format!("tasks/open/{}.md is a link", ids[0])),
        "{log}"
    );
    let said = String::from_utf8_lossy(&run.stdout);
    assert_eq!(said.lines().count(), 1, "{said}");
}

#[test]
fn a_start_that_cannot_use_a_folder_names_it() {
    let data = tempfile::tempdir().unwrap();
    fs::write(data.path().join("vault"), "not a folder").unwrap();

    let refused = Vault::open(data.path(), GIB, no_faults()).err().unwrap();

    let path = data.path().join("vault").display().to_string();
    assert!(refused.to_string().contains(&path), "{refused}");
}

#[test]
fn temp_files_of_a_stopped_write_are_removed() {
    let (data, _) = seeded(1);
    let data = data.path();
    let left = [
        "tasks/open/.shards-hub-write-a1.tmp",
        ".shards-hub-write-b2.tmp",
    ];
    let kept = ["tasks/open/.mine.tmp", "tasks/open/.shards-hub-write-notes"];
    for file in left.iter().chain(&kept) {
        fs::write(volume(data, file), "half").unwrap();
    }
    let link = volume(data, ".shards-hub-write-link.tmp");
    symlink(volume(data, kept[0]), &link).unwrap();

    drop(open(data));

    for file in left {
        assert!(!volume(data, file).exists(), "{file}");
    }
    for file in kept {
        assert!(volume(data, file).exists(), "{file}");
    }
    assert!(fs::symlink_metadata(link).is_ok());
}

#[test]
fn working_copies_of_a_killed_hub_are_cleared() {
    let (data, _) = seeded(1);
    let vault = open(data.path());
    let working = vault.config().unwrap().core.vault_path;
    let parent = working.parent().unwrap().parent().unwrap().to_path_buf();
    drop(vault);
    // What SIGKILL leaves: nothing ran the cleanup.
    let left = parent.join("left-behind");
    fs::create_dir_all(left.join("vault")).unwrap();

    let vault = open(data.path());
    assert!(!left.exists());
    assert_eq!(fs::read_dir(&parent).unwrap().count(), 1);
    drop(vault);

    // Another data folder has its own parent, so it cannot clear this one.
    let other = tempfile::tempdir().unwrap();
    let working = open(other.path()).config().unwrap().core.vault_path;
    assert_ne!(working.parent().unwrap().parent().unwrap(), parent);
}

#[test]
fn a_data_folder_that_cannot_be_written_names_the_user() {
    let message = StartError::NotWritable { uid: 10001 }.to_string();
    assert!(message.contains("10001"), "{message}");

    let data = tempfile::tempdir().unwrap();
    fs::set_permissions(data.path(), fs::Permissions::from_mode(0o500)).unwrap();
    // Root writes anywhere, so there is nothing to refuse.
    if fs::write(data.path().join("probe"), "").is_ok() {
        return;
    }
    let refused = Vault::open(data.path(), GIB, no_faults()).err().unwrap();
    assert!(
        matches!(refused, StartError::NotWritable { .. }),
        "{refused:?}"
    );
}
