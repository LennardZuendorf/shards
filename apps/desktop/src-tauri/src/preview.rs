use std::ffi::OsStr;
use std::fs::Metadata;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const IDENTIFIER: &str = "app.shards.preview";

pub fn paths(home: &Path) -> io::Result<(PathBuf, PathBuf)> {
    let dir = home.join(".shards-preview");
    let config = dir.join("config.toml");
    check_path(&dir, Metadata::is_dir, "directory")?;
    check_path(&config, Metadata::is_file, "file")?;
    Ok((config, home.join("Shards Preview Vault")))
}

fn check_path(path: &Path, matches: fn(&Metadata) -> bool, kind: &str) -> io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if matches(&metadata) => Ok(()),
        Ok(_) => Err(io::Error::other(format!(
            "Shards Preview requires a regular {kind} at {}",
            path.display()
        ))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn inherited_override(key: &OsStr) -> bool {
    let bytes = key.as_encoded_bytes();
    (bytes.starts_with(b"SHARDS_") && key != "SHARDS_DESKTOP_TRACE") || bytes.starts_with(b"MESH_")
}

/// Keep the normal Finder launch path when the environment is already clean. A terminal
/// launch can carry stable config, identity or daemon overrides. Replace the process with a
/// clean environment before Tauri starts, so every config read and the daemon inherit it.
pub fn prepare_launch() -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let daemon = exe.with_file_name("shards-daemon");
    if !std::fs::metadata(&daemon)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    {
        return Err(io::Error::other(format!(
            "Shards Preview requires the daemon bundled at {}",
            daemon.display()
        )));
    }

    let mut command = Command::new(exe);
    for (key, _) in std::env::vars_os().filter(|(key, _)| inherited_override(key)) {
        command.env_remove(key);
    }
    if command.get_envs().len() == 0 {
        return Ok(());
    }
    Err(command.args(std::env::args_os().skip(1)).exec())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn preview_chooses_separate_paths_and_refuses_config_symlinks() {
        let home = std::env::temp_dir().join(format!("shards-preview-{}", std::process::id()));
        std::fs::create_dir(&home).unwrap();
        let _cleanup = RemoveDir(&home);
        let (config, vault) = paths(&home).unwrap();
        assert_eq!(config, home.join(".shards-preview/config.toml"));
        assert_eq!(vault, home.join("Shards Preview Vault"));

        let stable = home.join(".shards");
        std::fs::create_dir(&stable).unwrap();
        std::fs::write(stable.join("config.toml"), "").unwrap();
        let dir = home.join(".shards-preview");
        symlink(&stable, &dir).unwrap();
        assert!(paths(&home).is_err());
        std::fs::remove_file(&dir).unwrap();
        std::fs::create_dir(&dir).unwrap();
        symlink(stable.join("config.toml"), &config).unwrap();
        assert!(paths(&home).is_err());
    }

    struct RemoveDir<'a>(&'a Path);

    impl Drop for RemoveDir<'_> {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0);
        }
    }

    #[test]
    fn preview_drops_stable_overrides_and_keeps_native_launch_environment() {
        for key in [
            "SHARDS_CONFIG_PATH",
            "SHARDS_VAULT",
            "SHARDS_AGENT",
            "SHARDS_CORE",
            "SHARDS_CORE_BIN",
            "SHARDS_CORE_SOCKET",
            "SHARDS_HOST_URL",
            "SHARDS_CORE_TOKEN",
            "SHARDS_CORE_EXPOSE",
            "MESH_CONFIG_PATH",
            "MESH_VAULT",
        ] {
            assert!(inherited_override(OsStr::new(key)));
        }
        for key in ["HOME", "PATH", "DISPLAY", "SHARDS_DESKTOP_TRACE"] {
            assert!(!inherited_override(OsStr::new(key)));
        }
    }
}
