//! Locate the matching service binaries, including in custom Cargo target directories.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// Build the daemon and the development host beside the CLI for standalone package tests.
/// `cargo test -p shards` does not build another package's binary, so build it once when absent.
pub fn host_bin() -> PathBuf {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let host = shards_bin().with_file_name("shards-host");
            if !host.is_file() || !host.with_file_name("shards-daemon").is_file() {
                let status = host_build_command()
                    .status()
                    .expect("run cargo build -p shards-host");
                assert!(status.success(), "cargo build -p shards-host failed");
            }
            assert!(
                host.is_file(),
                "no shards-host beside {}",
                shards_bin().display()
            );
            host
        })
        .clone()
}

pub fn shards_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_shards"))
}

/// `cargo build` for `shards-host` into the target dir, profile and triple that hold the
/// `shards` under test. A wrapper such as `cargo llvm-cov` builds into its own target dir,
/// which a bare nested `cargo build` would miss.
fn host_build_command() -> Command {
    let target_dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .expect("CARGO_TARGET_TMPDIR is <target-dir>/tmp")
        .to_path_buf();
    let profile_dir = shards_bin().parent().unwrap().to_path_buf();
    let mut cmd = Command::new(env!("CARGO"));
    cmd.args(["build", "--locked", "-q", "-p", "shards-host", "--bins"])
        .arg("--target-dir")
        .arg(&target_dir)
        .current_dir(env!("CARGO_MANIFEST_DIR"));
    match profile_dir.file_name().and_then(|name| name.to_str()) {
        Some("debug") | None => {}
        Some("release") => {
            cmd.arg("--release");
        }
        Some(profile) => {
            cmd.args(["--profile", profile]);
        }
    }
    if let Some(triple_dir) = profile_dir.parent().filter(|dir| *dir != target_dir) {
        if let Some(triple) = triple_dir.file_name() {
            cmd.arg("--target").arg(triple);
        }
    }
    cmd
}
