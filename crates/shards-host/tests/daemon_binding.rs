#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use std::fs;

use serde_json::json;
use shards_host::Host;

#[test]
fn config_revisions_are_immutable_per_call_and_recover_after_invalid_edits() {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("vault");
    fs::create_dir(&vault).unwrap();
    let config = dir.path().join("config.toml");
    let source = format!(
        "# preserved\n[core]\nvault_path = {:?}\nme = \"human\"\n[search]\nengine = \"auto\"\n",
        vault
    );
    fs::write(&config, &source).unwrap();
    let host = Host::bind(Some(config.clone()), Some(vault.clone())).unwrap();
    let first = host.admitted_config().unwrap();
    let revision = shards::ids::sha256_hex(source.as_bytes());
    host.call(
        "host_config_set",
        &json!({"key":"core.me","value":"next","expected_revision":revision}),
    )
    .unwrap();
    assert!(fs::read_to_string(&config)
        .unwrap()
        .starts_with("# preserved\n"));
    let conflict = host
        .call(
            "host_config_set",
            &json!({"key":"core.me","value":"stale","expected_revision":revision}),
        )
        .unwrap_err();
    assert!(format!("{conflict:?}").contains("conflict"));
    assert!(host
        .call(
            "host_config_set",
            &json!({"key":"tasks.collections","value":"any"})
        )
        .is_err());

    let ordinary = fs::read_to_string(&config)
        .unwrap()
        .replace("engine = \"auto\"", "engine = \"builtin\"");
    let replacement = dir.path().join("next.toml");
    fs::write(&replacement, &ordinary).unwrap();
    fs::rename(&replacement, &config).unwrap();
    assert_eq!(host.admitted_config().unwrap().search.engine, "builtin");
    assert_eq!(first.search.engine, "auto");

    fs::write(&config, "invalid = [").unwrap();
    assert!(host.admitted_config().is_err());
    fs::write(&config, &ordinary).unwrap();
    assert!(host.admitted_config().is_ok());

    fs::write(
        &config,
        format!("{ordinary}\n[spaces]\nnotes = \"elsewhere\"\n"),
    )
    .unwrap();
    assert!(host
        .admitted_config()
        .unwrap_err()
        .to_string()
        .contains("rebind"));
    assert!(!vault.join("elsewhere").exists());
}

#[test]
fn rebound_directory_identity_blocks_admission_even_with_identical_config() {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("vault");
    fs::create_dir_all(vault.join("notes")).unwrap();
    let config = dir.path().join("config.toml");
    fs::write(&config, format!("[core]\nvault_path = {:?}\n", vault)).unwrap();
    let host = Host::bind(Some(config), Some(vault.clone())).unwrap();
    fs::rename(vault.join("notes"), vault.join("old-notes")).unwrap();
    fs::create_dir(vault.join("notes")).unwrap();
    assert!(host
        .admitted_config()
        .unwrap_err()
        .to_string()
        .contains("rebind"));
}

#[test]
fn runtime_validation_checks_each_parent_before_creating_the_lock_directory() {
    use std::os::unix::fs::symlink;
    let home = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let shards = home.path().join(".shards");
    let state = shards.join("run/key");
    symlink(other.path(), &shards).unwrap();
    assert!(shards::core_spawn::verify_state_path(&state, true).is_err());
    assert!(!other.path().join("run").exists());
    fs::remove_file(&shards).unwrap();
    shards::core_spawn::verify_state_path(&state, true).unwrap();
    assert!(state.is_dir());
}

#[test]
#[cfg(target_os = "linux")]
fn private_unrelated_lock_owner_fixture() {
    let Some(dir) = std::env::var_os("SHARDS_TEST_PRIVATE_FLOCK") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let lock = std::fs::File::create(dir.join("unrelated.lock")).unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive).unwrap();
    rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable).unwrap();
    std::fs::write(dir.join("ready"), "").unwrap();
    use std::io::Read;
    let _ = std::io::stdin().read(&mut [0]);
}

#[test]
#[cfg(target_os = "linux")]
fn an_uninspectable_unrelated_flock_cannot_block_daemon_discovery() {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let temp = tempfile::tempdir().unwrap();
    let mut holder = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "private_unrelated_lock_owner_fixture"])
        .env("SHARDS_TEST_PRIVATE_FLOCK", temp.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(3);
    while !temp.path().join("ready").exists() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    let ready = temp.path().join("ready").exists();
    let result = shards::core_spawn::check_legacy_owner(temp.path(), &temp.path().join("own"));
    drop(holder.stdin.take());
    assert!(holder.wait().unwrap().success() && ready);
    assert!(result.is_ok(), "{result:?}");
}
