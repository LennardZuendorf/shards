//! Read-only migration check for a live pre-daemon vault owner. The old service locks
//! <runtime>/<canonical-vault-key>/core.lock even when its socket and HOME are overridden.
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::LOCK_FILE;

fn refuse(path: &Path) -> io::Error {
    io::Error::other(format!(
        "legacy daemon holds {} for this vault; stop that owner in its launch environment before upgrading",
        path.display()
    ))
}

fn matches(path: &Path, suffix: &Path, canonical: &Path) -> bool {
    path.ends_with(suffix) && path.parent() != Some(canonical)
}

#[cfg(target_os = "linux")]
pub(super) fn check(key: &str, canonical: &Path) -> io::Result<()> {
    use std::collections::BTreeSet;

    let suffix = PathBuf::from(key).join(LOCK_FILE);
    let account = rustix::process::geteuid().as_raw().to_string();
    let locks = std::fs::read_to_string("/proc/locks")?;
    let owners: BTreeSet<_> = locks
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace().skip(1);
            // Waiters have an extra "->" column. The legacy service holds an exclusive flock.
            (fields.next() == Some("FLOCK")
                && fields.next() == Some("ADVISORY")
                && fields.next() == Some("WRITE"))
            .then(|| fields.next()?.parse::<u32>().ok())
            .flatten()
        })
        .collect();
    for pid in owners {
        let proc = PathBuf::from("/proc").join(pid.to_string());
        if let Err(error) = inspect_locks(&proc, &account, &suffix, canonical) {
            // Non-dumpable processes, and processes in the middle of exec, can deny fdinfo
            // even to their own account. The previous binary can own this lock only when
            // its command line actually requested its --service mode.
            if error.kind() == io::ErrorKind::PermissionDenied {
                let cmdline = still_live(std::fs::read(proc.join("cmdline")))?;
                if cmdline.is_none_or(|args| {
                    !args
                        .split(|byte| *byte == 0)
                        .skip(1)
                        .any(|arg| arg == b"--service")
                }) {
                    continue;
                }
            }
            return Err(io::Error::new(
                error.kind(),
                format!("inspect daemon lock owner pid {pid}: {error}"),
            ));
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn inspect_locks(proc: &Path, account: &str, suffix: &Path, canonical: &Path) -> io::Result<()> {
    use std::ffi::OsStr;
    let Some(status) = still_live(std::fs::read_to_string(proc.join("status")))? else {
        return Ok(());
    };
    let uid = status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:")?.split_whitespace().nth(1));
    if uid != Some(account) {
        return Ok(());
    }
    let Some(descriptors) = still_live(std::fs::read_dir(proc.join("fd")))? else {
        return Ok(());
    };
    for fd in descriptors {
        let fd = fd?;
        let Some(link) = still_live(std::fs::read_link(fd.path()))? else {
            continue;
        };
        let bytes = link.as_os_str().as_bytes();
        let path = Path::new(OsStr::from_bytes(
            bytes.strip_suffix(b" (deleted)").unwrap_or(bytes),
        ));
        if matches(path, suffix, canonical) {
            let info = proc.join("fdinfo").join(fd.file_name());
            let Some(info) = still_live(std::fs::read_to_string(info))? else {
                continue;
            };
            if info
                .lines()
                .filter_map(|line| line.strip_prefix("lock:"))
                .any(|lock| {
                    let mut fields = lock.split_whitespace().skip(1);
                    fields.next() == Some("FLOCK")
                        && fields.next() == Some("ADVISORY")
                        && fields.next() == Some("WRITE")
                })
            {
                return Err(refuse(path));
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn still_live<T>(value: io::Result<T>) -> io::Result<Option<T>> {
    match value {
        Ok(value) => Ok(Some(value)),
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                || error.raw_os_error() == Some(rustix::io::Errno::SRCH.raw_os_error()) =>
        {
            Ok(None)
        }
        Err(error) => Err(io::Error::new(
            error.kind(),
            format!("cannot verify exclusive daemon ownership: {error}"),
        )),
    }
}

#[cfg(target_os = "macos")]
pub(super) fn check(key: &str, canonical: &Path) -> io::Result<()> {
    // Darwin's system lsof reads kernel vnode and advisory lock metadata. NUL-delimited
    // names preserve paths containing spaces or newlines. Select our account, never by executable name.
    let account = rustix::process::geteuid().as_raw().to_string();
    let output = std::process::Command::new("/usr/sbin/lsof")
        .args(["-nP", "-a", "-u", &account, "-F0fln"])
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(
            "cannot verify exclusive daemon ownership with the system lsof",
        ));
    }
    check_lsof(&output.stdout, key, canonical, |pid| {
        // lsof may have no vnode information for an unrelated protected process.
        // Unlimited-width arguments preserve the predecessor's required --service switch.
        let args = std::process::Command::new("/bin/ps")
            .args(["-ww", "-p", &pid.to_string(), "-o", "command="])
            .output()?;
        if !args.status.success() {
            if args.stdout.is_empty() && args.stderr.is_empty() {
                return Ok(false);
            }
            return Err(io::Error::other(
                "cannot inspect a potential legacy daemon service",
            ));
        }
        Ok(args
            .stdout
            .windows(b"--service".len())
            .any(|part| part == b"--service"))
    })
}

#[cfg(any(target_os = "macos", test))]
fn check_lsof(
    records: &[u8],
    key: &str,
    canonical: &Path,
    may_serve: impl Fn(u32) -> io::Result<bool>,
) -> io::Result<()> {
    use std::ffi::OsStr;
    let suffix = PathBuf::from(key).join(LOCK_FILE);
    let mut pid = None;
    let mut locked = false;
    for field in records.split(|byte| *byte == 0) {
        let field = field.strip_prefix(b"\n").unwrap_or(field);
        match field.split_first() {
            Some((b'p', bytes)) => {
                pid = std::str::from_utf8(bytes)
                    .ok()
                    .and_then(|id| id.parse().ok())
            }
            Some((b'f', b"NOFD")) => {
                let owner =
                    pid.ok_or_else(|| io::Error::other("lsof returned a file without an owner"))?;
                if !may_serve(owner)? {
                    continue;
                }
                return Err(io::Error::other(
                    "cannot inspect a same-account process for legacy daemon locks",
                ));
            }
            Some((b'f', _)) => locked = false,
            Some((b'l', lock)) => locked = matches!(lock, b"W" | b"w" | b"u" | b"U"),
            Some((b'n', name)) if locked => {
                let path = Path::new(OsStr::from_bytes(name));
                if matches(path, &suffix, canonical) {
                    return Err(refuse(path));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(super) fn check(_: &str, _: &Path) -> io::Result<()> {
    Err(io::Error::other(
        "daemon migration requires an OS that can verify same-account vault lock ownership",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn darwin_lock_inventory_refuses_only_an_open_legacy_vault_lock() {
        let own = Path::new("/user/run/key");
        let records = b"p10\0\nf1\0lW\0n/user/run/key/core.lock\0\nf2\0l \0n/elsewhere/key/core.lock\0\nf3\0lW\0n/elsewhere/other/core.lock\0\n";
        assert!(check_lsof(records, "key", own, |_| Ok(true)).is_ok());
        let inaccessible = b"p42\0\nfNOFD\0";
        assert!(check_lsof(inaccessible, "key", own, |_| Ok(false)).is_ok());
        assert!(check_lsof(inaccessible, "key", own, |_| Ok(true)).is_err());
        let locked = b"p10\0\nf3\0lW\0n/path with spaces/key/core.lock\0\n";
        assert!(check_lsof(locked, "key", own, |_| Ok(true)).is_err());
    }
}
