#![allow(clippy::unwrap_used)]

use std::collections::HashMap;

use rusqlite::Connection;
use shards_server::db::{self, Db, DbError, Entry};

const DAY: i64 = 86_400_000;

fn open() -> (tempfile::TempDir, Db) {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("hub.sqlite")).unwrap();
    (dir, db)
}

fn write(path: &str, body: &str) -> Entry {
    Entry::Write {
        path: path.into(),
        body: body.into(),
    }
}

fn delete(path: &str) -> Entry {
    Entry::Delete { path: path.into() }
}

/// The files of a vault, applied to the records as one commit applies them.
#[derive(Default)]
struct Files(HashMap<String, Vec<u8>>);

impl Files {
    fn commit(&mut self, db: &mut Db, entries: &[Entry], now_ms: i64) -> bool {
        let mut after = self.0.clone();
        for entry in entries {
            match entry {
                Entry::Write { path, body } => after.insert(path.clone(), body.clone()),
                Entry::Delete { path } => after.remove(path),
            };
        }
        let tx = db.conn.transaction().unwrap();
        let revised = db::revise(
            &tx,
            entries,
            &|path| after.contains_key(path),
            &|path| self.0.get(path).cloned(),
            now_ms,
        )
        .unwrap();
        tx.commit().unwrap();
        self.0 = after;
        revised
    }

    fn page(&self, db: &Db, since: u64) -> db::Page {
        db::page(&db.conn, since, &|path| {
            self.0
                .get(path)
                .and_then(|body| String::from_utf8(body.clone()).ok())
        })
        .unwrap()
    }
}

fn keys(page: &db::Page) -> Vec<&str> {
    page.records.iter().map(|r| r.key.as_str()).collect()
}

fn column<T: rusqlite::types::FromSql>(conn: &Connection, sql: &str) -> T {
    conn.query_row(sql, [], |row| row.get(0)).unwrap()
}

#[test]
fn a_file_has_a_record_key_only_when_it_syncs() {
    let long = "a".repeat(200);
    let longest_task = format!("tasks/open/t-{long}.md");
    let too_long_task = format!("tasks/open/t-a{long}.md");
    let longest_conflict = format!("tasks/.conflicts/{}.md", "a".repeat(197));
    let too_long_conflict = format!("tasks/.conflicts/{}.md", "a".repeat(198));
    for (path, key) in [
        ("tasks/open/t-7KQ2.md", Some("t-7KQ2")),
        ("tasks/done/t-7KQ2.md", Some("t-7KQ2")),
        (longest_task.as_str(), longest_task.get(11..213)),
        (
            "tasks/.conflicts/t-7KQ2.2026.md",
            Some("conflict/t-7KQ2.2026.md"),
        ),
        (
            longest_conflict.as_str(),
            Some(format!("conflict/{}.md", "a".repeat(197)).as_str()),
        ),
        (".shards/todoist/status.json", Some("todoist/status")),
        (
            ".shards/todoist/deleted/123.json",
            Some("todoist/deleted/123"),
        ),
    ] {
        assert_eq!(db::record_key(path).as_deref(), key, "{path}");
    }
    for path in [
        "notes/n-1.md",
        "tasks/t-1.md",
        "tasks/open/n-1.md",
        "tasks/open/t-.md",
        "tasks/open/t-a.b.md",
        "tasks/open/t-1.txt",
        "tasks/open/sub/t-1.md",
        "tasks/open/.t-1.md",
        "tasks/.conflicts/.x.md",
        "tasks/.conflicts/a/b.md",
        "tasks/.conflicts/x.txt",
        ".shards/todoist/.x.json",
        ".shards/todoist/sync.lock",
        ".shards/todoist/other/x.json",
        ".shards/x.json",
        too_long_task.as_str(),
        too_long_conflict.as_str(),
    ] {
        assert_eq!(db::record_key(path), None, "{path}");
    }
}

#[test]
fn record_paths_name_where_a_record_can_be() {
    assert_eq!(
        db::record_paths("t-1"),
        ["tasks/open/t-1.md", "tasks/done/t-1.md"]
    );
    assert_eq!(db::record_paths("conflict/x.md"), ["tasks/.conflicts/x.md"]);
    assert_eq!(
        db::record_paths("todoist/deleted/1"),
        [".shards/todoist/deleted/1.json"]
    );
}

#[test]
fn a_move_in_one_batch_is_one_revision() {
    let (_dir, mut db) = open();
    let mut files = Files::default();
    files.commit(&mut db, &[write("tasks/open/t-1.md", "a")], 0);
    files.commit(
        &mut db,
        &[delete("tasks/open/t-1.md"), write("tasks/done/t-1.md", "b")],
        0,
    );
    assert_eq!(db::head(&db.conn).unwrap(), 2);
    let page = files.page(&db, 0);
    assert_eq!(keys(&page), ["t-1"]);
    assert_eq!(page.records[0].text.as_deref(), Some("b"));
    assert_eq!(
        column::<String>(&db.conn, "SELECT path FROM records"),
        "tasks/done/t-1.md"
    );
}

#[test]
fn a_removed_copy_leaves_the_record_live_at_the_other_one() {
    let (_dir, mut db) = open();
    let mut files = Files::default();
    files.commit(&mut db, &[write("tasks/done/t-1.md", "done")], 0);
    files.commit(&mut db, &[write("tasks/open/t-1.md", "open")], 0);
    files.commit(&mut db, &[delete("tasks/open/t-1.md")], 0);
    assert_eq!(files.page(&db, 0).records[0].text.as_deref(), Some("done"));
    assert_eq!(
        column::<String>(&db.conn, "SELECT hash FROM records"),
        db::content_hash(b"done")
    );
}

#[test]
fn a_file_that_does_not_sync_revises_nothing() {
    let (_dir, mut db) = open();
    let mut files = Files::default();
    assert!(!files.commit(&mut db, &[write("notes/n-1.md", "a")], 0));
    assert!(files.commit(&mut db, &[write("tasks/open/t-1.md", "a")], 0));
    assert_eq!(db::head(&db.conn).unwrap(), 1);
}

#[test]
fn a_deleted_record_keeps_its_text_for_30_days() {
    let (_dir, mut db) = open();
    let mut files = Files::default();
    files.commit(&mut db, &[write("tasks/open/t-1.md", "last")], 0);
    files.commit(&mut db, &[delete("tasks/open/t-1.md")], 1000);
    let page = files.page(&db, 1);
    assert_eq!(keys(&page), ["t-1"]);
    assert_eq!(page.records[0].text, None);
    let kept = Some(("tasks/open/t-1.md".to_string(), b"last".to_vec()));
    let at = |day: i64| db::tombstone(&db.conn, "t-1", 1000 + day * DAY).unwrap();
    assert_eq!(at(29), kept);
    assert_eq!(
        db::tombstone(&db.conn, "t-1", 999 + 30 * DAY).unwrap(),
        kept
    );
    assert_eq!(at(31), None);
    assert_eq!(db::tombstone(&db.conn, "t-2", 1000).unwrap(), None);

    // The next commit past the limit drops the text itself.
    files.commit(&mut db, &[write("tasks/open/t-2.md", "a")], 1000 + 31 * DAY);
    let held: i64 = column(
        &db.conn,
        "SELECT count(*) FROM records WHERE last IS NOT NULL",
    );
    assert_eq!(held, 0);
}

#[test]
fn a_page_holds_500_records_and_says_there_are_more() {
    let (_dir, mut db) = open();
    let mut files = Files::default();
    let entries: Vec<Entry> = (0..501)
        .map(|n| write(&format!("tasks/open/t-{n}.md"), "a"))
        .collect();
    files.commit(&mut db, &entries, 0);
    let first = files.page(&db, 0);
    assert_eq!(
        (first.records.len(), first.rev, first.more),
        (500, 500, true)
    );
    let rest = files.page(&db, first.rev);
    assert_eq!((rest.records.len(), rest.rev, rest.more), (1, 501, false));
}

#[test]
fn a_page_stops_before_2_mib_but_always_holds_one_record() {
    let (_dir, mut db) = open();
    let mut files = Files::default();
    let big = "a".repeat(3 * 1024 * 1024);
    let half = "a".repeat(1_100_000);
    files.commit(&mut db, &[write("tasks/open/t-1.md", &big)], 0);
    files.commit(&mut db, &[write("tasks/open/t-2.md", &half)], 0);
    files.commit(&mut db, &[write("tasks/open/t-3.md", &half)], 0);
    for (since, key, more) in [(0, "t-1", true), (1, "t-2", true), (2, "t-3", false)] {
        let page = files.page(&db, since);
        assert_eq!(keys(&page), [key]);
        assert_eq!((page.rev, page.more), (since + 1, more));
    }
}

#[test]
fn a_live_record_without_text_is_left_out_of_the_page() {
    let (_dir, mut db) = open();
    let mut files = Files::default();
    files.commit(
        &mut db,
        &[
            write("tasks/open/t-1.md", "a"),
            write("tasks/open/t-2.md", "b"),
        ],
        0,
    );
    files.0.insert("tasks/open/t-2.md".into(), vec![0xff]);
    let page = files.page(&db, 0);
    assert_eq!(keys(&page), ["t-1"]);
    assert_eq!((page.rev, page.more), (2, false));
}

#[test]
fn records_left_out_do_not_end_the_pages_early() {
    let (_dir, mut db) = open();
    let mut files = Files::default();
    let entries: Vec<Entry> = (0..600)
        .map(|n| write(&format!("tasks/open/t-{n}.md"), "a"))
        .collect();
    files.commit(&mut db, &entries, 0);
    for n in 0..50 {
        files.0.remove(&format!("tasks/open/t-{n}.md"));
    }
    let first = files.page(&db, 0);
    assert_eq!(
        (first.records.len(), first.rev, first.more),
        (500, 550, true)
    );
    assert_eq!(files.page(&db, first.rev).records.len(), 50);
}

#[test]
fn restate_gives_a_revision_only_to_an_unrevised_record_with_another_text() {
    let (_dir, mut db) = open();
    let mut files = Files::default();
    files.commit(&mut db, &[write("tasks/open/t-1.md", "a")], 0);
    files.commit(&mut db, &[write("tasks/open/t-2.md", "a")], 0);
    let tx = db.conn.transaction().unwrap();
    let restate = |key, sent, stored, before| db::restate(&tx, key, sent, stored, before).unwrap();
    assert!(!restate("t-1", Some("a"), Some("a"), 2));
    assert!(!restate("t-1", None, None, 2));
    assert!(!restate("t-2", Some("b"), Some("a"), 1), "revised after");
    assert!(!restate("t-9", Some("b"), None, 2), "no record");
    assert_eq!(db::head(&tx).unwrap(), 2);
    assert!(restate("t-1", Some("b"), Some("a"), 2));
    assert_eq!(db::head(&tx).unwrap(), 3);
    assert!(restate("t-2", Some("b"), None, 3));
    assert_eq!(db::head(&tx).unwrap(), 4);
}

#[test]
fn a_new_database_is_one_durable_file_with_an_epoch_set_once() {
    let (dir, db) = open();
    let epoch: String = column(&db.conn, "SELECT value FROM settings WHERE name = 'epoch'");
    assert_eq!(epoch.len(), 32);
    assert!(epoch.bytes().all(|b| b"0123456789abcdef".contains(&b)));
    assert_eq!(column::<String>(&db.conn, "PRAGMA journal_mode"), "delete");
    assert_eq!(column::<i64>(&db.conn, "PRAGMA synchronous"), 3);
    assert_eq!(column::<i64>(&db.conn, "PRAGMA user_version"), 3);
    let tables: String = column(
        &db.conn,
        "SELECT group_concat(name) FROM (SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name)",
    );
    assert_eq!(
        tables,
        "adoption_progress,forward_verdicts,journal,memory_replacements,records,requests,settings,todoist_credential,tokens"
    );
    drop(db);
    let db = Db::open(&dir.path().join("hub.sqlite")).unwrap();
    assert_eq!(
        column::<String>(&db.conn, "SELECT value FROM settings WHERE name = 'epoch'"),
        epoch
    );
    let (_other, other) = open();
    assert_ne!(
        column::<String>(
            &other.conn,
            "SELECT value FROM settings WHERE name = 'epoch'"
        ),
        epoch
    );
}

#[test]
fn a_database_from_a_newer_version_does_not_open() {
    let (dir, db) = open();
    db.conn.pragma_update(None, "user_version", 4).unwrap();
    drop(db);
    let error = Db::open(&dir.path().join("hub.sqlite")).err().unwrap();
    assert!(matches!(error, DbError::Newer(4)), "{error}");
}

#[test]
fn v1_task_cursors_and_memory_cursors_have_independent_revisions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub.sqlite");
    let old = Connection::open(&path).unwrap();
    old.execute_batch(
        "CREATE TABLE records (key TEXT PRIMARY KEY, rev INTEGER NOT NULL, path TEXT NOT NULL,
         hash TEXT, last BLOB, deleted_at INTEGER) WITHOUT ROWID;
         CREATE INDEX records_rev ON records (rev);
         INSERT INTO records (key, rev, path) VALUES ('t-old', 41, 'tasks/open/t-old.md');
         PRAGMA user_version = 1;",
    )
    .unwrap();
    drop(old);

    let mut db = Db::open(&path).unwrap();
    let mut files = Files::default();
    files.commit(&mut db, &[write("memories/m-1.md", "secret")], 0);
    assert_eq!(db::head(&db.conn).unwrap(), 41);
    assert_eq!(files.page(&db, 41).rev, 41);
    assert_eq!(db::memory_head(&db.conn).unwrap(), 1);
    assert_eq!(
        keys(&db::memory_page(&db.conn, 0, &|_| Some("secret".into())).unwrap()),
        ["m-1"]
    );

    files.commit(&mut db, &[delete("memories/m-1.md")], 1);
    files.commit(&mut db, &[write("tasks/open/t-2.md", "task")], 31 * DAY);
    assert_eq!(files.page(&db, 41).rev, 42);
    assert_eq!(db::tombstone(&db.conn, "m-1", 31 * DAY).unwrap(), None);
    assert!(db::deleted(&db.conn, "m-1").unwrap());
    let memory = db::memory_page(&db.conn, 0, &|_| Some("unexpected live text".into())).unwrap();
    assert_eq!(memory.rev, 2);
    assert_eq!(keys(&memory), ["m-1"]);
    assert_eq!(memory.records[0].text, None);
}

#[test]
fn both_v2_schemas_upgrade_without_losing_records_or_credentials() {
    for unified_mcp in [false, true] {
        let (dir, mut db) = open();
        let path = dir.path().join("hub.sqlite");
        let epoch: String = column(&db.conn, "SELECT value FROM settings WHERE name = 'epoch'");
        let mut files = Files::default();
        files.commit(&mut db, &[write("tasks/open/t-1.md", "task")], 0);
        if unified_mcp {
            db.conn
                .execute_batch("DROP TABLE todoist_credential;")
                .unwrap();
            files.commit(&mut db, &[write("memories/m-1.md", "memory")], 0);
        } else {
            db.conn
                .execute_batch(
                    "DROP INDEX records_stream_rev;
                     ALTER TABLE records DROP COLUMN memory;
                     ALTER TABLE records DROP COLUMN quarantined;
                     ALTER TABLE tokens DROP COLUMN profile;
                     CREATE INDEX records_rev ON records (rev);
                     INSERT INTO todoist_credential (id, sealed) VALUES (1, X'112233');",
                )
                .unwrap();
        }
        db.conn.pragma_update(None, "user_version", 2).unwrap();
        drop(db);

        let db = Db::open(&path).unwrap();
        assert_eq!(column::<i64>(&db.conn, "PRAGMA user_version"), 3);
        assert_eq!(
            column::<String>(&db.conn, "SELECT value FROM settings WHERE name = 'epoch'"),
            epoch
        );
        assert_eq!(db::head(&db.conn).unwrap(), 1);
        assert_eq!(db::memory_head(&db.conn).unwrap(), u64::from(unified_mcp));
        assert_eq!(
            column::<i64>(&db.conn, "SELECT count(*) FROM todoist_credential"),
            i64::from(!unified_mcp)
        );
        if !unified_mcp {
            assert_eq!(
                column::<Vec<u8>>(&db.conn, "SELECT sealed FROM todoist_credential"),
                [0x11, 0x22, 0x33]
            );
        }
    }
}
