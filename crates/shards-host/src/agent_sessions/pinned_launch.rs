//! The daemon owns the snapshot directory. These pins protect against changes in the
//! source and workspace paths. They cannot isolate code with the daemon's OS identity.

use std::fs::{File, Permissions};
use std::os::unix::fs::PermissionsExt;

use rustix::fs::{open, openat, unlinkat, AtFlags, Mode};
use rustix::process::geteuid;

use super::*;

pub(super) const MAX_EXECUTABLE_BYTES: u64 = 128 * 1024 * 1024;
const PREFIX: &str = "acp-exec-";
const LAUNCH: &str = "--internal-acp-exec-v1";

pub(super) struct PinnedLaunch {
    root: File,
    name: String,
    path: PathBuf,
    stamp: ExecutableStamp,
    launcher: PathBuf,
}

impl PinnedLaunch {
    pub(super) fn create(binding: &PreparedBinding, dir: &Path, digest: &str) -> io::Result<Self> {
        let dir = dir.canonicalize()?;
        let root = private_directory(&dir)?;
        let (mut source, metadata) = open_executable(&binding.executable)?;
        if ExecutableStamp::of(&metadata) != binding.executable_stamp {
            return Err(invalid_pin());
        }
        check_quarantine(&source)?;

        let mut random = [0; 16];
        File::open("/dev/urandom")?.read_exact(&mut random)?;
        let name = format!("{PREFIX}{:032x}", u128::from_be_bytes(random));
        let mut copy = File::from(openat(
            &root,
            name.as_str(),
            OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::WRONLY,
            Mode::RUSR | Mode::WUSR,
        )?);
        let result = (|| {
            let copied = io::copy(
                &mut Read::by_ref(&mut source).take(MAX_EXECUTABLE_BYTES + 1),
                &mut copy,
            )?;
            check_quarantine(&source)?;
            if copied != metadata.len()
                || ExecutableStamp::of(&source.metadata()?) != binding.executable_stamp
            {
                return Err(invalid_pin());
            }
            copy.set_permissions(Permissions::from_mode(0o500))?;
            let stamp = ExecutableStamp::of(&copy.metadata()?);
            let path = dir.join(&name);
            if hash_executable(&path)? != digest {
                return Err(invalid_pin());
            }
            Ok((path, stamp, std::env::current_exe()?))
        })();
        match result {
            Ok((path, stamp, launcher)) => Ok(Self {
                root,
                name,
                path,
                stamp,
                launcher,
            }),
            Err(error) => {
                let _ = unlinkat(&root, name.as_str(), AtFlags::empty());
                Err(error)
            }
        }
    }

    pub(super) fn validate(&self) -> Result<bool, SessionError> {
        Ok(ExecutableStamp::read(&self.path)? == self.stamp)
    }

    pub(super) fn command(&self, cwd: (u64, u64)) -> Command {
        let mut command = Command::new(&self.launcher);
        command
            .arg(LAUNCH)
            .arg(format!("{}:{}", cwd.0, cwd.1))
            .arg(format!(
                "{}:{}",
                self.stamp.identity.0, self.stamp.identity.1
            ))
            .arg(&self.path);
        command
    }
}

impl Drop for PinnedLaunch {
    fn drop(&mut self) {
        let _ = unlinkat(&self.root, self.name.as_str(), AtFlags::empty());
    }
}

fn private_directory(path: &Path) -> io::Result<File> {
    if !path.is_absolute() || path.canonicalize()? != path {
        return Err(invalid_pin());
    }
    let fd = open(
        path,
        OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY,
        Mode::empty(),
    )?;
    let dir = File::from(fd);
    let metadata = dir.metadata()?;
    if metadata.uid() != geteuid().as_raw() || metadata.mode() & 0o777 != 0o700 {
        return Err(invalid_pin());
    }
    Ok(dir)
}

#[cfg(target_os = "macos")]
fn check_quarantine(file: &File) -> io::Result<()> {
    let mut buffer = [0; 1];
    match rustix::fs::fgetxattr(file, "com.apple.quarantine", &mut buffer[..]) {
        Err(rustix::io::Errno::NOATTR) => Ok(()),
        _ => Err(io::Error::other(
            "ACP adapter has quarantine metadata or it cannot be verified",
        )),
    }
}

#[cfg(not(target_os = "macos"))]
fn check_quarantine(_: &File) -> io::Result<()> {
    Ok(())
}

/// Private launch bootstrap shared by the installed daemon and development host.
/// The OS enters the requested cwd before startup. Check the directory actually entered,
/// then replace the helper with the adapter, retaining that same working-directory inode.
pub fn exec_pinned_adapter_if_requested() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(LAUNCH)) {
        return;
    }
    if let Ok(mut command) = checked_command(args) {
        let _ = command.exec();
    }
    std::process::exit(126);
}

fn checked_command(mut args: impl Iterator<Item = OsString>) -> io::Result<Command> {
    let expected_cwd = args.next().ok_or_else(invalid_pin)?;
    let expected_file = args.next().ok_or_else(invalid_pin)?;
    let path = PathBuf::from(args.next().ok_or_else(invalid_pin)?);
    let cwd = fs::metadata(".")?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(invalid_pin)?;
    let Some(suffix) = name.strip_prefix(PREFIX) else {
        return Err(invalid_pin());
    };
    if suffix.len() != 32 || !suffix.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(invalid_pin());
    }
    let root = private_directory(path.parent().ok_or_else(invalid_pin)?)?;
    let file = File::from(openat(
        &root,
        name,
        OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY | OFlags::NONBLOCK,
        Mode::empty(),
    )?);
    let file = file.metadata()?;
    if expected_cwd.to_str() != Some(format!("{}:{}", cwd.dev(), cwd.ino()).as_str())
        || expected_file.to_str() != Some(format!("{}:{}", file.dev(), file.ino()).as_str())
        || !file.is_file()
        || file.uid() != geteuid().as_raw()
        || file.mode() & 0o777 != 0o500
    {
        return Err(invalid_pin());
    }
    let mut command = Command::new(path);
    command.args(args);
    Ok(command)
}

fn invalid_pin() -> io::Error {
    io::Error::other("could not verify the pinned ACP launch")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn bootstrap_refuses_a_different_working_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o700)).unwrap();
        let executable = path.join(format!("{PREFIX}{:032x}", 0));
        fs::write(&executable, "#!/bin/sh\nexit 0").unwrap();
        fs::set_permissions(&executable, Permissions::from_mode(0o500)).unwrap();
        let file = executable.metadata().unwrap();
        let args = |cwd: Metadata| {
            [
                format!("{}:{}", cwd.dev(), cwd.ino()).into(),
                format!("{}:{}", file.dev(), file.ino()).into(),
                executable.clone().into_os_string(),
            ]
            .into_iter()
        };
        assert!(checked_command(args(fs::metadata(".").unwrap())).is_ok());
        assert!(checked_command(args(path.metadata().unwrap())).is_err());
    }
}
