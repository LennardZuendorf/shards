//! The one background tick every interface runs (`todoist::tick::tick_if_due`).
//!
//! No network: the shared fake API records every request, so "did not touch the network" is a
//! count, not an inference. The token lives in the fixture's `.env`, never in this process.

mod common;

use std::path::PathBuf;
use std::sync::OnceLock;

use common::todoist::{project, task, FakeTodoist, TOKEN};
use common::VaultFixture;
use shards::config::{load_config, Config};
use shards::todoist::status;
use shards::todoist::tick::{self, TickOutcome};

/// The variable the fixture's `[todoist]` section reads its token from.
const TOKEN_VAR: &str = "SHARDS_TODOIST_TICK_TOKEN";

/// A home with no keychain and no `~/.shards/secrets/todoist`, so the only token is the
/// fixture's `.env`. One directory for the whole binary: `HOME` is process-wide.
fn isolated_home() -> &'static PathBuf {
    static HOME: OnceLock<PathBuf> = OnceLock::new();
    HOME.get_or_init(|| {
        let dir = tempfile::tempdir().expect("home");
        let path = dir.path().to_path_buf();
        std::mem::forget(dir);
        std::env::set_var("HOME", &path);
        std::env::set_var("SHARDS_KEYCHAIN", "none");
        path
    })
}

/// A vault whose `[todoist]` points at `fake`, with `body` as the rest of the section and the
/// token in the vault's `.env`.
fn fixture(fake: &FakeTodoist, body: &str) -> VaultFixture {
    isolated_home();
    {
        let mut state = fake.state();
        state.projects = vec![project("p1", "Work")];
        state.tasks = vec![task("11", "Ship it", "p1")];
    }
    let f = VaultFixture::with(&format!(
        "[core]\nvault_path = \"{{VAULT}}\"\nagent = \"test-agent\"\n\n\
         [todoist]\nprojects = [\"Work\"]\nbase_url = \"{}\"\ntoken_env = \"{TOKEN_VAR}\"\n{body}",
        fake.base_url()
    ));
    std::fs::write(f.vault.join(".env"), format!("{TOKEN_VAR}={TOKEN}\n")).expect("write .env");
    f
}

fn config(f: &VaultFixture) -> Config {
    load_config(Some(&f.config), Some(&f.vault)).expect("load the fixture config")
}

fn requests(fake: &FakeTodoist) -> usize {
    fake.state().requests.len()
}

fn stored_status(f: &VaultFixture) -> serde_json::Value {
    let text = std::fs::read_to_string(status::path(&f.vault)).expect("a status file");
    serde_json::from_str(&text).expect("status json")
}

// ---------------------------------------------------------------------------------------
// the negative controls: nothing switched on means no request, no status
// ---------------------------------------------------------------------------------------

#[test]
fn background_false_is_never_due_and_never_calls_the_api() {
    let fake = FakeTodoist::new();
    let f = fixture(&fake, "background = false\n");
    assert_eq!(
        tick::tick_if_due(&config(&f), &f.config).expect("tick"),
        TickOutcome::NotDue
    );
    assert_eq!(
        requests(&fake),
        0,
        "the negative control touches no network"
    );
    assert!(
        !status::path(&f.vault).exists(),
        "an off schedule writes no status"
    );
}

#[test]
fn an_interval_of_zero_is_never_due_even_with_a_token() {
    let fake = FakeTodoist::new();
    let f = fixture(&fake, "interval_secs = 0\n");
    let cfg = config(&f);
    let todoist = cfg.todoist.as_ref().expect("[todoist] section");
    assert!(
        shards::todoist::client::token_store(todoist, &f.config, &f.vault)
            .get()
            .is_some(),
        "the fixture really holds a token"
    );
    assert_eq!(
        tick::tick_if_due(&cfg, &f.config).expect("tick"),
        TickOutcome::NotDue
    );
    assert_eq!(requests(&fake), 0);
    assert!(!status::path(&f.vault).exists());
}

// ---------------------------------------------------------------------------------------
// a due tick syncs once and records it
// ---------------------------------------------------------------------------------------

#[test]
fn a_due_tick_syncs_once_and_records_the_pulled_count() {
    let fake = FakeTodoist::new();
    let f = fixture(&fake, "background = true\ninterval_secs = 1\n");
    let outcome = tick::tick_if_due(&config(&f), &f.config).expect("tick");
    match outcome {
        TickOutcome::Synced(counts) => {
            assert_eq!(counts.pulled, 1, "one task was pulled");
            assert_eq!(counts.pushed, 0);
        }
        other => panic!("expected one sync, got {other:?}"),
    }
    assert_eq!(requests(&fake), 4, "projects, sections, tasks, completed");

    let status = stored_status(&f);
    assert_eq!(status["state"], "idle");
    assert_eq!(status["source"], "host");
    assert_eq!(status["last_report"]["pulled"], 1);
    assert!(status["last_ok"].is_string(), "{status}");
    assert!(status["next_due"].is_string(), "{status}");

    let tasks = std::fs::read_dir(f.vault.join("tasks/open")).expect("tasks/open");
    assert_eq!(tasks.count(), 1, "the pulled task is a real file");
}

#[test]
fn a_second_immediate_tick_respects_the_interval_and_sends_nothing() {
    let fake = FakeTodoist::new();
    let f = fixture(&fake, "background = true\ninterval_secs = 2\n");
    let cfg = config(&f);
    assert!(matches!(
        tick::tick_if_due(&cfg, &f.config).expect("first tick"),
        TickOutcome::Synced(_)
    ));
    let after_first = requests(&fake);
    let first_ok = stored_status(&f)["last_ok"].clone();

    assert_eq!(
        tick::tick_if_due(&cfg, &f.config).expect("second tick"),
        TickOutcome::NotDue,
        "the interval has not elapsed"
    );
    assert_eq!(requests(&fake), after_first, "no second sync was sent");
    assert_eq!(
        stored_status(&f)["last_ok"],
        first_ok,
        "the second call changed nothing"
    );
}

// ---------------------------------------------------------------------------------------
// the publish window: a reader never sees `last_ok` without `next_due`
// ---------------------------------------------------------------------------------------

/// While `background = true` and `interval_secs > 0`, a tick must never leave a persisted status
/// with `last_ok` set and `next_due` absent: a reader (the desktop's poll, `shards todoist
/// status`, the host's own test) can land between the tick's status writes and see "synced,
/// nothing scheduled".
///
/// The tick calls the seam in its own thread immediately before it publishes `next_due` — inside
/// the window, with no timing race. On the two-write path this sample is the sync's `record_ok`
/// write, so the assertion fails; a tick that publishes one snapshot passes.
#[test]
fn a_tick_never_persists_last_ok_without_next_due() {
    let fake = FakeTodoist::new();
    let f = fixture(&fake, "background = true\ninterval_secs = 1\n");
    let cfg = config(&f);
    let todoist = cfg.todoist.as_ref().expect("[todoist] section");
    assert!(
        todoist.background && todoist.interval_secs > 0,
        "the invariant only applies to an active background schedule"
    );

    let mut samples: Vec<serde_json::Value> = Vec::new();
    let outcome = tick::tick_if_due_observing(&cfg, &f.config, |vault| {
        let text = std::fs::read_to_string(status::path(vault)).expect("the status file mid-tick");
        let status: serde_json::Value = serde_json::from_str(&text).expect("status json");
        assert!(
            !status["last_ok"].is_string() || status["next_due"].is_string(),
            "the window is open: background = true and interval_secs = {} but the persisted \
             status has last_ok without next_due: {status}",
            todoist.interval_secs
        );
        samples.push(status);
    })
    .expect("tick");

    assert!(
        matches!(outcome, TickOutcome::Synced(_)),
        "expected one sync, got {outcome:?}"
    );
    assert_eq!(
        samples.len(),
        1,
        "the seam runs once, at the tick's final publish"
    );

    // The completed tick is consistent; the red run failed before this point.
    let status = stored_status(&f);
    assert!(status["last_ok"].is_string(), "{status}");
    assert!(status["next_due"].is_string(), "{status}");
}
