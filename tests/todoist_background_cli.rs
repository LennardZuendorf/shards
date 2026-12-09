//! The `[todoist]` config keys, and the one-shot `shards watch --once` pass.
//!
//! The long-form `shards watch` that used to run the sync loop is gone: the long form now execs
//! the resident core, and the host's `Scheduler` owns the always-on sync. That path is covered in
//! `crates/shards-host/tests/host_todoist.rs` (cadence, failure backoff, no-token state, busy
//! lock), together with `tests/todoist_tick.rs` (the never-due rules for `background = false` and
//! `interval_secs = 0`) and `tests/todoist_schedule.rs` (the backoff math). What stays here is
//! what the CLI itself still owns: the config surface, and `--once`, which runs no Todoist sync.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::todoist::FakeTodoist;
use common::VaultFixture;

fn stderr_of(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// A fixture whose config carries one `[todoist]` table body.
fn config_with_todoist(body: &str) -> VaultFixture {
    VaultFixture::with(&format!(
        "[core]\nvault_path = \"{{VAULT}}\"\nagent = \"test-agent\"\n\n[todoist]\n{body}"
    ))
}

/// Read the key one CLI get would return, through the same merge the commands use.
fn get(f: &VaultFixture, key: &str) -> String {
    let out = f.cmd().args(["config", "get", key]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "config get {key}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

// --------------------------------------------------------------------------------------------
// config keys
// --------------------------------------------------------------------------------------------

#[test]
fn the_background_keys_default_to_300_seconds_and_on() {
    let f = config_with_todoist("");
    assert_eq!(get(&f, "todoist.interval_secs"), "300");
    assert_eq!(get(&f, "todoist.background"), "true");
}

#[test]
fn the_background_keys_read_what_the_file_says() {
    let f = config_with_todoist("interval_secs = 45\nbackground = false\n");
    assert_eq!(get(&f, "todoist.interval_secs"), "45");
    assert_eq!(get(&f, "todoist.background"), "false");
    let zero = config_with_todoist("interval_secs = 0\n");
    assert_eq!(get(&zero, "todoist.interval_secs"), "0");
}

#[test]
fn config_set_round_trips_the_background_keys_as_typed_values() {
    let f = config_with_todoist("");
    f.cmd()
        .args(["config", "set", "todoist.interval_secs", "60"])
        .assert()
        .success();
    f.cmd()
        .args(["config", "set", "todoist.background", "false"])
        .assert()
        .success();
    let text = std::fs::read_to_string(&f.config).expect("read config");
    assert!(
        text.contains("interval_secs = 60\n"),
        "an integer, not a string: {text}"
    );
    assert!(text.contains("background = false"), "{text}");
    assert_eq!(get(&f, "todoist.interval_secs"), "60");
    assert_eq!(get(&f, "todoist.background"), "false");
    f.cmd()
        .args(["config", "set", "todoist.interval_secs", "0"])
        .assert()
        .success();
    assert_eq!(get(&f, "todoist.interval_secs"), "0", "0 means off");
}

#[test]
fn config_set_refuses_a_negative_or_non_integer_interval_and_writes_nothing() {
    let f = config_with_todoist("interval_secs = 120\n");
    let before = std::fs::read_to_string(&f.config).expect("read config");
    for bad in ["-5", "1.5", "soon", "[1]", ""] {
        let out = f
            .cmd()
            // `--` so clap passes "-5" through as a value rather than reading a flag.
            .args(["config", "set", "todoist.interval_secs", "--", bad])
            .output()
            .expect("run config set");
        assert_eq!(out.status.code(), Some(2), "{bad:?}: {}", stderr_of(&out));
        assert!(
            stderr_of(&out).contains("config set todoist.interval_secs: expected"),
            "{bad:?}: {}",
            stderr_of(&out)
        );
    }
    let out = f
        .cmd()
        .args(["config", "set", "todoist.background", "maybe"])
        .output()
        .expect("run config set");
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        std::fs::read_to_string(&f.config).expect("read config"),
        before,
        "a refused value leaves the file alone"
    );
}

#[test]
fn a_hand_written_bad_value_is_a_validation_error_naming_the_key() {
    for (body, key) in [
        ("interval_secs = -1\n", "[todoist].interval_secs"),
        ("interval_secs = 1.5\n", "[todoist].interval_secs"),
        ("interval_secs = \"60\"\n", "[todoist].interval_secs"),
        ("background = \"yes\"\n", "[todoist].background"),
        ("background = 1\n", "[todoist].background"),
    ] {
        let f = config_with_todoist(body);
        let out = f
            .cmd()
            .args(["config", "get", "todoist.interval_secs"])
            .output()
            .expect("run config get");
        assert_eq!(out.status.code(), Some(2), "{body}: {}", stderr_of(&out));
        assert!(stderr_of(&out).contains(key), "{body}: {}", stderr_of(&out));
    }
}

#[test]
fn a_config_without_a_todoist_table_still_loads_and_sets_no_background_keys() {
    let f = VaultFixture::new();
    let out = f
        .cmd()
        .args(["config", "get", "todoist.interval_secs"])
        .output()
        .expect("run config get");
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        stderr_of(&out),
        "unknown config key: 'todoist.interval_secs'\n"
    );
}

// --------------------------------------------------------------------------------------------
// the one-shot pass
// --------------------------------------------------------------------------------------------

/// `shards watch --once` is the one-shot sweep: with a configured project and a live token it
/// pulls nothing and records nothing. A vault without a `[todoist]` section never creates the
/// status file either.
#[test]
fn once_runs_no_todoist_sync_and_a_missing_section_records_nothing() {
    let fake = FakeTodoist::new();
    let f = config_with_todoist(&format!(
        "projects = [\"Work\"]\nbase_url = \"{}\"\ninterval_secs = 1",
        fake.base_url()
    ));
    f.cmd()
        .env("TODOIST_API_TOKEN", "secret-token")
        .args(["watch", "--once", "--no-index"])
        .assert()
        .success();
    assert!(
        fake.state().requests.is_empty(),
        "--once runs no sync: {:?}",
        fake.state().requests
    );
    assert!(
        !f.dir.path().join(".shards/todoist/status.json").exists(),
        "and nothing is on record"
    );

    let bare = VaultFixture::new();
    bare.cmd()
        .args(["watch", "--once", "--no-index"])
        .assert()
        .success();
    assert!(
        !bare.dir.path().join(".shards/todoist/status.json").exists(),
        "no section, no status"
    );
}
