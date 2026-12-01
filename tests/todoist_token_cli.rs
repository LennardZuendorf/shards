//! `shards todoist token set|clear|status` through the real binary, and the token route into the
//! Todoist client (keychain stand-in directory, owner-only file, then the legacy lookups).
//!
//! No test touches the real keychain: `common::VaultFixture` sets `SHARDS_KEYCHAIN=none` and a
//! fixture `HOME`; the keychain tests point `SHARDS_KEYCHAIN_FAKE_DIR` at a fixture directory.

mod common;

use common::todoist::{project, task, FakeTodoist, TOKEN};
use common::VaultFixture;
use serde_json::Value as Json;

fn fake_keychain_dir(f: &VaultFixture) -> std::path::PathBuf {
    f.dir.path().join("fake-keychain")
}

fn secret_file(f: &VaultFixture) -> std::path::PathBuf {
    f.dir.path().join("home/.shards/secrets/todoist")
}

/// `shards todoist token <args>` with the fake keychain, no env token, and `stdin` piped in.
fn token(f: &VaultFixture, keychain: bool, args: &[&str], stdin: &str) -> (String, String, i32) {
    let mut cmd = f.cmd();
    cmd.env_remove("TODOIST_API_TOKEN")
        .args(["todoist", "token"])
        .args(args)
        .write_stdin(stdin.to_string());
    if keychain {
        cmd.env("SHARDS_KEYCHAIN_FAKE_DIR", fake_keychain_dir(f))
            .env_remove("SHARDS_KEYCHAIN");
    }
    let output = cmd.output().expect("run shards todoist token");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.code().unwrap_or(-1),
    )
}

fn seeded_fake() -> FakeTodoist {
    let fake = FakeTodoist::new();
    {
        let mut state = fake.state();
        state.projects = vec![project("p1", "Work")];
        state.tasks = vec![task("101", "Ship it", "p1")];
    }
    fake
}

// ---- token set ------------------------------------------------------------------------

#[test]
fn set_reads_stdin_and_stores_in_the_keychain() {
    let f = VaultFixture::new();
    let (stdout, stderr, code) = token(&f, true, &["set"], &format!("{TOKEN}\n"));
    assert_eq!(code, 0, "stderr={stderr}");
    let stored = std::fs::read_to_string(fake_keychain_dir(&f).join("shards-todoist")).unwrap();
    assert_eq!(stored.trim(), TOKEN);
    assert!(!stdout.contains(TOKEN) && !stderr.contains(TOKEN));
    assert!(stdout.contains("keychain"), "names the store: {stdout}");
}

#[test]
fn set_falls_back_to_a_0600_file_when_there_is_no_keychain() {
    use std::os::unix::fs::PermissionsExt;
    let f = VaultFixture::new();
    let (stdout, stderr, code) = token(&f, false, &["set"], &format!("{TOKEN}\n"));
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(stdout.contains("file"), "{stdout}");
    let meta = std::fs::symlink_metadata(secret_file(&f)).expect("secret file");
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    assert_eq!(
        std::fs::read_to_string(secret_file(&f)).unwrap().trim(),
        TOKEN
    );
}

#[test]
fn set_refuses_a_token_in_argv_and_never_echoes_it() {
    let f = VaultFixture::new();
    for args in [
        vec!["set", TOKEN],
        vec!["set", "--token", TOKEN],
        vec!["set", "--token=sentinel-not-a-real-token-7f4a"],
    ] {
        let (stdout, stderr, code) = token(&f, true, &args, "");
        assert_ne!(code, 0, "{args:?}");
        assert!(
            !stdout.contains(TOKEN) && !stderr.contains(TOKEN),
            "{args:?}: {stderr}"
        );
        assert!(
            stderr.contains("stdin"),
            "tells the owner what to do: {stderr}"
        );
    }
    assert!(!fake_keychain_dir(&f).join("shards-todoist").exists());
}

#[test]
fn set_refuses_empty_stdin() {
    let f = VaultFixture::new();
    let (_, stderr, code) = token(&f, true, &["set"], "\n");
    assert_ne!(code, 0);
    assert!(stderr.contains("empty"), "{stderr}");
    assert!(!fake_keychain_dir(&f).join("shards-todoist").exists());
}

// ---- token status ---------------------------------------------------------------------

#[test]
fn status_reports_none_then_the_source_and_never_the_value() {
    let f = VaultFixture::new();
    let (stdout, _, code) = token(&f, true, &["status", "--json"], "");
    assert_eq!(code, 0);
    let before: Json = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(
        before,
        serde_json::json!({"present": false, "source": "none"})
    );

    token(&f, true, &["set"], &format!("{TOKEN}\n"));
    let (stdout, stderr, code) = token(&f, true, &["status", "--json"], "");
    assert_eq!(code, 0, "{stderr}");
    let after: Json = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(
        after,
        serde_json::json!({"present": true, "source": "keychain"})
    );
    assert!(!stdout.contains(TOKEN));

    let (text, _, _) = token(&f, true, &["status"], "");
    assert!(
        text.contains("present") && text.contains("keychain"),
        "{text}"
    );
    assert!(!text.contains(TOKEN));
}

#[test]
fn status_reports_the_env_source_when_the_variable_is_set() {
    let f = VaultFixture::new();
    let output = f
        .cmd()
        .env("TODOIST_API_TOKEN", TOKEN)
        .args(["todoist", "token", "status", "--json"])
        .output()
        .expect("run");
    let report: Json = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(
        report,
        serde_json::json!({"present": true, "source": "env"})
    );
}

// ---- token clear ----------------------------------------------------------------------

#[test]
fn clear_removes_the_keychain_item_and_the_file() {
    let f = VaultFixture::new();
    token(&f, true, &["set"], &format!("{TOKEN}\n"));
    token(&f, false, &["set"], &format!("{TOKEN}\n"));
    assert!(secret_file(&f).exists());
    let (stdout, stderr, code) = token(&f, true, &["clear"], "");
    assert_eq!(code, 0, "{stderr}");
    assert!(!stdout.contains(TOKEN));
    assert!(!fake_keychain_dir(&f).join("shards-todoist").exists());
    assert!(!secret_file(&f).exists());
    let (stdout, _, _) = token(&f, true, &["status", "--json"], "");
    let report: Json = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(report["present"], false);
}

#[test]
fn clear_with_nothing_stored_succeeds() {
    let f = VaultFixture::new();
    let (_, stderr, code) = token(&f, true, &["clear"], "");
    assert_eq!(code, 0, "{stderr}");
}

// ---- the route into the client --------------------------------------------------------

#[test]
fn a_stored_keychain_token_authenticates_a_pull() {
    let fake = seeded_fake();
    let f = fake.fixture();
    token(&f, true, &["set"], &format!("{TOKEN}\n"));
    let output = f
        .cmd()
        .env_remove("TODOIST_API_TOKEN")
        .env("SHARDS_KEYCHAIN_FAKE_DIR", fake_keychain_dir(&f))
        .env_remove("SHARDS_KEYCHAIN")
        .args(["todoist", "pull", "--json"])
        .output()
        .expect("run pull");
    assert!(output.status.success(), "{output:?}");
    let auth = fake.state().auth.last().cloned().unwrap_or_default();
    assert_eq!(auth, format!("Bearer {TOKEN}"));
}

#[test]
fn a_stored_file_token_authenticates_a_pull() {
    let fake = seeded_fake();
    let f = fake.fixture();
    token(&f, false, &["set"], &format!("{TOKEN}\n"));
    let output = f
        .cmd()
        .env_remove("TODOIST_API_TOKEN")
        .args(["todoist", "pull", "--json"])
        .output()
        .expect("run pull");
    assert!(output.status.success(), "{output:?}");
    let auth = fake.state().auth.last().cloned().unwrap_or_default();
    assert_eq!(auth, format!("Bearer {TOKEN}"));
}

#[test]
fn the_environment_token_wins_over_a_stored_one() {
    let fake = seeded_fake();
    let f = fake.fixture();
    token(&f, true, &["set"], "stored-loser\n");
    let output = f
        .cmd()
        .env("TODOIST_API_TOKEN", TOKEN)
        .env("SHARDS_KEYCHAIN_FAKE_DIR", fake_keychain_dir(&f))
        .env_remove("SHARDS_KEYCHAIN")
        .args(["todoist", "pull", "--json"])
        .output()
        .expect("run pull");
    assert!(output.status.success(), "{output:?}");
    let auth = fake.state().auth.last().cloned().unwrap_or_default();
    assert_eq!(auth, format!("Bearer {TOKEN}"));
}

#[test]
fn a_missing_token_names_every_place_it_looked_without_a_value() {
    let fake = seeded_fake();
    let f = fake.fixture();
    let output = f
        .cmd()
        .env_remove("TODOIST_API_TOKEN")
        .args(["todoist", "pull"])
        .output()
        .expect("run pull");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("is not set"), "{stderr}");
    assert!(stderr.contains("keychain"), "{stderr}");
    assert!(stderr.contains("shards todoist token set"), "{stderr}");
}
