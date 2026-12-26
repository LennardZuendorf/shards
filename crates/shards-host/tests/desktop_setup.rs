//! The desktop app sets up a machine with no config, and moves it to another vault folder.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod support;
use support::*;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;
use shards_host::desktop_bridge::DesktopBridge;
use shards_host::CallError;

/// The bridge demand-starts real daemons. Every test in this binary wants the same settings.
fn daemons() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        std::env::set_var("SHARDS_CORE_BIN", env!("CARGO_BIN_EXE_shards-daemon"));
        std::env::set_var("SHARDS_CORE_IDLE_TIMEOUT", "5");
        std::env::set_var("SHARDS_KEYCHAIN", "none");
        for name in ["SHARDS_VAULT", "SHARDS_AGENT", "SHARDS_CONFIG_PATH"] {
            std::env::remove_var(name);
        }
    });
}

fn bridge(config: &Path) -> Arc<DesktopBridge> {
    DesktopBridge::new(Some(config), |_| {})
}

/// Which vault the bridge serves, once its subscription has settled.
fn served_vault(desktop: &DesktopBridge) -> String {
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        match desktop.call("host_status", &json!({})) {
            Ok(reply) => return reply["value"]["vault"].as_str().unwrap().to_owned(),
            Err(error) => assert!(Instant::now() < until, "never came back: {error:?}"),
        }
        std::thread::sleep(POLL);
    }
}

#[test]
fn the_first_run_writes_a_config_and_connects() {
    daemons();
    let fixture = env();
    let config = fixture.root.join("fresh/config.toml");
    let vault = fixture.root.join("fresh/vault");
    let desktop = bridge(&config);
    desktop.select(None).unwrap_err();
    assert!(!desktop.configured());

    assert_eq!(desktop.first_run(&vault, "Ada", None).unwrap(), vault);
    assert!(desktop.configured());
    assert_eq!(desktop.connection_state(), "live");
    assert_eq!(served_vault(&desktop), vault.to_str().unwrap());
    desktop
        .call("shards_task_new", &json!({"title":"first","owner":"ada"}))
        .unwrap();

    let written = std::fs::read_to_string(&config).unwrap();
    let again = desktop.first_run(&fixture.vault, "Bob", None).unwrap_err();
    assert!(format!("{again:?}").contains("already exists"), "{again:?}");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), written);
}

#[test]
fn a_first_run_that_cannot_connect_leaves_no_config_behind() {
    daemons();
    let other = env();
    // A daemon already serves this vault under another config, so ours cannot join it.
    let mut running = service(&other, "other");
    wait_manifest(&other, &mut running, DEADLINE);
    let config = other.root.join("second.toml");
    let desktop = bridge(&config);
    let error = desktop.first_run(&other.vault, "Ada", None).unwrap_err();
    assert!(matches!(error, CallError::Unknown { .. }), "{error:?}");
    assert!(!config.exists(), "the person can simply try again");
}

#[test]
fn a_first_run_does_not_pretend_to_move_off_shards_vault() {
    daemons();
    let fixture = env();
    let config = fixture.root.join("fresh.toml");
    let pinned = fixture.vault.to_str().unwrap();
    let error = bridge(&config)
        .first_run(&fixture.root.join("elsewhere"), "Ada", Some(pinned))
        .unwrap_err();
    assert!(format!("{error:?}").contains("SHARDS_VAULT"), "{error:?}");
    assert!(!config.exists());
}

#[test]
fn changing_the_folder_moves_the_config_and_the_app_together() {
    daemons();
    let fixture = env();
    let config = fixture.root.join("fresh.toml");
    let first = fixture.root.join("first");
    let second = fixture.root.join("second");
    std::fs::create_dir_all(&second).unwrap();
    let desktop = bridge(&config);
    desktop.first_run(&first, "Ada", None).unwrap();

    assert_eq!(desktop.change_vault(&second, None).unwrap(), second);
    assert_eq!(served_vault(&desktop), second.to_str().unwrap());
    let cfg = shards::config::load_config(Some(&config), None).unwrap();
    assert_eq!(cfg.vault(), second, "the CLI and agents follow");
    assert_eq!(cfg.core.me.as_deref(), Some("ada"));
}

#[test]
fn a_folder_that_fails_leaves_the_old_vault_and_config_untouched() {
    daemons();
    let fixture = env();
    let other = env();
    let mut running = service(&other, "other");
    wait_manifest(&other, &mut running, DEADLINE);
    let config = fixture.root.join("fresh.toml");
    let first = fixture.root.join("first");
    let desktop = bridge(&config);
    desktop.first_run(&first, "Ada", None).unwrap();
    let written = std::fs::read(&config).unwrap();

    let pinned = first.to_str().unwrap();
    let cases = [
        (other.vault.clone(), None),
        (fixture.root.join("missing"), None),
        (fixture.vault.clone(), Some(pinned)),
    ];
    for (folder, env_vault) in cases {
        let error = desktop.change_vault(&folder, env_vault).unwrap_err();
        assert_eq!(
            matches!(error, CallError::Unknown { .. }),
            folder == other.vault,
            "only the unservable folder gets as far as connecting: {error:?}"
        );
        assert_eq!(std::fs::read(&config).unwrap(), written, "{folder:?}");
        assert_eq!(served_vault(&desktop), first.to_str().unwrap());
    }
}

#[test]
fn a_linked_vault_is_moved_by_hand_not_by_the_app() {
    daemons();
    let fixture = env();
    let config = fixture.root.join("fresh.toml");
    let second = fixture.root.join("second");
    std::fs::create_dir_all(&second).unwrap();
    let desktop = bridge(&config);
    desktop
        .first_run(&fixture.root.join("first"), "Ada", None)
        .unwrap();
    desktop.can_change_vault(None).unwrap();
    let plain = std::fs::read_to_string(&config).unwrap();

    for linked in [
        format!("{plain}\n[sync]\nhub = \"https://hub.example\"\n"),
        format!("{plain}\n[todoist]\nbackground = true\n"),
        plain.replace("notes = \"notes\"", "notes = \"/srv/notes\""),
    ] {
        std::fs::write(&config, &linked).unwrap();
        for refused in [
            desktop.can_change_vault(None).unwrap_err(),
            desktop.change_vault(&second, None).unwrap_err(),
        ] {
            let CallError::Domain { message } = refused else {
                panic!("expected a plain refusal: {refused:?}");
            };
            assert!(message.contains("by hand"), "{message}");
            assert!(message.contains(config.to_str().unwrap()), "{message}");
        }
        assert_eq!(std::fs::read_to_string(&config).unwrap(), linked);
    }
}
