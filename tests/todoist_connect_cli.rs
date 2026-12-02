//! `shards todoist connect`: one paste stores the token, creates the `[todoist]` section the
//! background watcher reads, and runs exactly one sync.
//!
//! No network: the first test holds the sync lock so the connect-time sync reports `busy` without
//! any request, the second uses the local fake API, and the third points `base_url` at a loopback
//! port nothing listens on.

mod common;

use common::todoist::{project, task, FakeTodoist, TOKEN};
use common::VaultFixture;
use serde_json::Value as Json;

/// `shards todoist connect`, with no environment token and the token piped on stdin.
fn connect(f: &VaultFixture, args: &[&str], stdin: &str) -> (String, String, i32) {
    let output = f
        .cmd()
        .env_remove("TODOIST_API_TOKEN")
        .args(["todoist", "connect"])
        .args(args)
        .write_stdin(stdin.to_string())
        .output()
        .expect("run shards todoist connect");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.code().unwrap_or(-1),
    )
}

fn connect_json(f: &VaultFixture) -> Json {
    let (stdout, stderr, code) = connect(f, &["--json"], &format!("{TOKEN}\n"));
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(
        !stdout.contains(TOKEN) && !stderr.contains(TOKEN),
        "the token never reaches the output"
    );
    serde_json::from_str(stdout.trim()).unwrap_or_else(|e| panic!("json: {e}\n{stdout}"))
}

/// A loopback port nothing listens on: the connection is refused immediately.
fn closed_port_url() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    drop(listener);
    url
}

fn load(f: &VaultFixture) -> shards::config::Config {
    shards::config::load_config(Some(&f.config), None).expect("reload the config")
}

// ---------------------------------------------------------------------------------------
// a. no `[todoist]` section: connect creates it, and the settings view sees it
// ---------------------------------------------------------------------------------------

#[test]
fn connect_creates_the_section_and_the_view_reports_it_configured() {
    let f = VaultFixture::with("[core]\nvault_path = \"{VAULT}\"\nagent = \"test-agent\"\n");
    // Hold the sync lock: `busy` is a result, and no request leaves the machine.
    std::fs::create_dir_all(f.vault.join(".shards/todoist")).expect("mkdir");
    std::fs::write(
        f.vault.join(".shards/todoist/sync.lock"),
        format!("{}\n", std::process::id()),
    )
    .expect("hold the lock");

    let out = connect_json(&f);

    assert_eq!(out["token"]["present"], true, "{out}");
    assert_eq!(out["config"]["configured"], true, "{out}");
    assert_eq!(out["config"]["interval_secs"], 300, "{out}");
    assert_eq!(out["config"]["background"], true, "{out}");
    assert_eq!(out["first_sync"]["busy"], true, "the held lock is reported");
    assert_eq!(out["first_sync"]["report"], Json::Null);
    assert_eq!(out["first_sync"]["error"], Json::Null);

    let text = std::fs::read_to_string(&f.config).expect("config");
    assert!(text.contains("[todoist]"), "the section is created: {text}");
    assert!(
        text.contains("interval_secs = 300"),
        "the default interval is written: {text}"
    );
    assert!(
        text.contains("background = true"),
        "background sync is on: {text}"
    );

    let cfg = load(&f);
    let view = shards::todoist::overview::view(&cfg, &f.config).expect("view");
    assert_eq!(view["config"]["configured"], true, "{view}");
    assert_eq!(view["config"]["interval_secs"], 300, "{view}");
    assert_eq!(view["config"]["background"], true, "{view}");
}

// ---------------------------------------------------------------------------------------
// b. an interval the owner already set is never overwritten
// ---------------------------------------------------------------------------------------

#[test]
fn connect_keeps_an_interval_the_owner_already_set() {
    let fake = FakeTodoist::new();
    {
        let mut state = fake.state();
        state.projects = vec![project("p1", "Work")];
        state.tasks = vec![task("101", "Ship it", "p1")];
    }
    let f = VaultFixture::with(&format!(
        "[core]\nvault_path = \"{{VAULT}}\"\nagent = \"test-agent\"\n\n\
         [todoist]\nprojects = [\"Work\"]\nbase_url = \"{}\"\ninterval_secs = 60\n",
        fake.base_url()
    ));

    let out = connect_json(&f);

    assert_eq!(out["config"]["configured"], true, "{out}");
    assert_eq!(
        out["config"]["interval_secs"], 60,
        "the owner's value stays"
    );
    assert_eq!(
        out["config"]["background"], true,
        "the absent flag is added"
    );
    assert_eq!(out["first_sync"]["busy"], false, "{out}");
    assert_eq!(
        out["first_sync"]["report"]["pulled"]["counts"]["created"], 1,
        "{out}"
    );
    assert_eq!(out["first_sync"]["error"], Json::Null, "{out}");

    let text = std::fs::read_to_string(&f.config).expect("config");
    assert!(text.contains("interval_secs = 60"), "{text}");
    assert!(!text.contains("interval_secs = 300"), "{text}");
}

// ---------------------------------------------------------------------------------------
// c. a failed first sync keeps the token and reports the error
// ---------------------------------------------------------------------------------------

#[test]
fn connect_keeps_the_token_when_the_first_sync_fails() {
    let dead = closed_port_url();
    let f = VaultFixture::with(&format!(
        "[core]\nvault_path = \"{{VAULT}}\"\nagent = \"test-agent\"\n\n\
         [todoist]\nbase_url = \"{dead}\"\n"
    ));

    let out = connect_json(&f);

    assert_eq!(out["token"]["present"], true, "{out}");
    assert_eq!(out["token"]["source"], "file", "{out}");
    assert_eq!(out["first_sync"]["busy"], false, "{out}");
    assert_eq!(out["first_sync"]["report"], Json::Null);
    let error = out["first_sync"]["error"]
        .as_str()
        .unwrap_or_else(|| panic!("a first-sync error: {out}"));
    assert!(!error.is_empty(), "{out}");
    assert!(!error.contains(TOKEN), "{out}");

    // The token was not rolled back, and the section is still there for the next sync.
    let (stdout, stderr, code) = {
        let output = f
            .cmd()
            .env_remove("TODOIST_API_TOKEN")
            .args(["--json", "todoist", "token", "status"])
            .output()
            .expect("token status");
        (
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
            output.status.code().unwrap_or(-1),
        )
    };
    assert_eq!(code, 0, "stderr={stderr}");
    let status: Json = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(status["present"], true, "{status}");

    let text = std::fs::read_to_string(&f.config).expect("config");
    assert!(text.contains("interval_secs = 300"), "{text}");
    assert!(text.contains("background = true"), "{text}");
}
