//! Agent folders: `<agents-dir>/<name>/`, plain Markdown beside the spaces.
//!
//! A folder is an agent when it holds `AGENTS.md` or `CLAUDE.md`; its name is an identity.
//! Nothing here follows a link out of the folder it reads.

use std::os::fd::{AsFd, OwnedFd};
use std::path::{Component, Path, PathBuf};

use rustix::fs::{openat, statat, AtFlags, Dir, FileType, Mode, OFlags, CWD};
use serde::Serialize;

use crate::config::Config;
use crate::error::{Result, ShardsError};
use crate::storage::walk::MAX_FILE_BYTES;
use crate::storage::{atomic_write, realpath};
use crate::text::slugify;

/// The files that mark a folder as an agent.
const MARKERS: [&str; 2] = ["AGENTS.md", "CLAUDE.md"];
const ROUTINES: &str = "ROUTINES.md";
const SKILLS: &str = "skills";

// Lookup of known names only needs search permission on the parent directory.
#[cfg(any(target_os = "linux", target_os = "android"))]
const SEARCH_DIRECTORY: OFlags = OFlags::PATH;
#[cfg(target_vendor = "apple")]
const SEARCH_DIRECTORY: OFlags = OFlags::from_bits_retain(libc::O_SEARCH as u32);
#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
const SEARCH_DIRECTORY: OFlags = OFlags::RDONLY;

/// One `## ` section of `ROUTINES.md`. Shards shows routines and never runs them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Routine {
    pub name: String,
    pub schedule: Option<String>,
    pub text: String,
}

/// The agents folder, or an error when `[agents].dir = false`.
fn root(cfg: &Config) -> Result<&Path> {
    cfg.agents_dir
        .as_deref()
        .ok_or_else(|| ShardsError::validation("agent folders are disabled: [agents].dir is false"))
}

/// One plain path component that is not hidden.
fn is_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(Component::Normal(part)) if part == name)
        && parts.next().is_none()
        && !name.starts_with('.')
        && !name.chars().any(char::is_control)
}

fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// The text of `folder/file`, only when it is a regular, small file that stays inside `folder`.
fn read_inside(folder: &Path, file: &str) -> Option<String> {
    let path = realpath(&folder.join(file));
    if !path.starts_with(realpath(folder)) {
        return None;
    }
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// The folder of the agent called `name`.
pub fn folder(cfg: &Config, name: &str) -> Option<PathBuf> {
    let path = cfg.agents_dir.as_deref()?.join(name);
    (is_name(name) && is_real_dir(&path) && MARKERS.iter().any(|m| read_inside(&path, m).is_some()))
        .then_some(path)
}

/// Every agent name, sorted. A missing folder holds no agents.
pub fn names(cfg: &Config) -> Vec<String> {
    let Some(dir) = cfg.agents_dir.as_deref() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| folder(cfg, name).is_some())
        .collect();
    out.sort();
    out
}

/// Like [`names`], but a disabled agents folder is an error.
pub fn list(cfg: &Config) -> Result<Vec<String>> {
    root(cfg)?;
    Ok(names(cfg))
}

/// The folder of `name`, or "not found" (exit 3).
pub fn require(cfg: &Config, name: &str) -> Result<PathBuf> {
    root(cfg)?;
    folder(cfg, name).ok_or_else(|| ShardsError::Empty(format!("agent not found: {name}")))
}

/// The folder's own entries, sorted, directories with a trailing `/`. Not recursive: the
/// folder's content is the agent's business.
pub fn entries(folder: &Path) -> Vec<String> {
    let Ok(read) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut out: Vec<String> = read
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            if name.starts_with('.') {
                return None;
            }
            let dir = e.file_type().is_ok_and(|t| t.is_dir());
            Some(if dir { format!("{name}/") } else { name })
        })
        .collect();
    out.sort();
    out
}

/// Sorted paths of regular skill manifests relative to an absolute agent folder.
pub fn skills(folder: &Path) -> Vec<String> {
    let Some(role) = open_role_for_skills(folder) else {
        return Vec::new();
    };
    let mut manifests = Vec::new();
    for root in [SKILLS, ".agents/skills", ".claude/skills"] {
        // Open each component relative to its parent without following links.
        let dir = match root.split_once('/') {
            Some((parent, name)) => open_skill_dir(&role, parent, SEARCH_DIRECTORY)
                .and_then(|parent| open_skill_dir(&parent, name, OFlags::RDONLY)),
            None => open_skill_dir(&role, root, OFlags::RDONLY),
        };
        let Ok(dir) = dir else { continue };
        let Ok(entries) = Dir::read_from(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            if !is_name(name) {
                continue;
            }
            let Ok(skill) = open_skill_dir(&dir, name, SEARCH_DIRECTORY) else {
                continue;
            };
            let manifest = statat(&skill, "SKILL.md", AtFlags::SYMLINK_NOFOLLOW);
            if manifest.is_ok_and(|stat| FileType::from_raw_mode(stat.st_mode).is_file()) {
                manifests.push(format!("{root}/{name}/SKILL.md"));
            }
        }
    }
    manifests.sort();
    manifests
}

fn open_role_for_skills(folder: &Path) -> Option<OwnedFd> {
    let relative = folder.strip_prefix("/").ok()?;
    let mut directory = open_skill_dir(CWD, "/", SEARCH_DIRECTORY).ok()?;
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return None;
        };
        directory = open_skill_dir(&directory, name, SEARCH_DIRECTORY).ok()?;
    }
    Some(directory)
}

fn open_skill_dir(
    parent: impl AsFd,
    name: impl rustix::path::Arg,
    access: OFlags,
) -> rustix::io::Result<OwnedFd> {
    let flags = access | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    openat(parent, name, flags, Mode::empty())
}

/// The routines an agent folder declares.
pub fn routines(folder: &Path) -> Vec<Routine> {
    read_inside(folder, ROUTINES).map_or_else(Vec::new, |text| parse_routines(&text))
}

fn parse_routines(text: &str) -> Vec<Routine> {
    let mut out: Vec<Routine> = Vec::new();
    let mut fenced = false;
    let mut open = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if !fenced {
            if let Some(name) = line.strip_prefix("## ") {
                out.push(Routine {
                    name: name.trim().to_string(),
                    schedule: None,
                    text: String::new(),
                });
                open = true;
                continue;
            }
            if line.starts_with("# ") {
                open = false;
                continue;
            }
        }
        let Some(routine) = out.last_mut().filter(|_| open) else {
            continue;
        };
        if !fenced && routine.schedule.is_none() {
            if let Some((key, value)) = line.split_once(':') {
                if key.trim().eq_ignore_ascii_case("schedule") {
                    routine.schedule = Some(value.trim().to_string());
                    continue;
                }
            }
        }
        routine.text.push_str(line);
        routine.text.push('\n');
    }
    for routine in &mut out {
        routine.text = routine.text.trim().to_string();
    }
    out
}

/// Create the agent folder and every standard file it lacks; return what was created.
pub fn scaffold(cfg: &Config, name: &str) -> Result<(PathBuf, Vec<String>)> {
    let dir = root(cfg)?;
    if name.is_empty() || slugify(name) != name {
        return Err(ShardsError::validation(format!(
            "invalid agent name: '{name}' (lowercase letters, digits and '-')"
        )));
    }
    let folder = dir.join(name);
    if std::fs::symlink_metadata(&folder).is_ok_and(|m| !m.is_dir()) {
        return Err(ShardsError::validation(format!(
            "agent folder is not a directory: {}",
            folder.display()
        )));
    }
    std::fs::create_dir_all(&folder)?;
    let mut created = Vec::new();
    for (file, body) in [
        ("AGENTS.md", agents_md(name)),
        (
            "STATE.md",
            "# State\n\nWhat is in progress, and what comes next.\n".to_string(),
        ),
        (
            ROUTINES,
            "# Routines\n\nOne `## ` heading per routine, with a `Schedule:` line under it.\n"
                .to_string(),
        ),
        ("lessons.md", "# Lessons\n".to_string()),
    ] {
        let path = folder.join(file);
        // A link counts as present: writing through it could leave the folder.
        if std::fs::symlink_metadata(&path).is_err() {
            atomic_write(&path, &body)?;
            created.push(file.to_string());
        }
    }
    if std::fs::symlink_metadata(folder.join(SKILLS)).is_err() {
        std::fs::create_dir(folder.join(SKILLS))?;
        created.push(format!("{SKILLS}/"));
    }
    Ok((folder, created))
}

fn agents_md(name: &str) -> String {
    format!(
        "# {name}\n\nWhat this agent is for, and what it must not do.\n\n\
         - Read `STATE.md` and `lessons.md` before you start.\n\
         - Your tasks in Shards are the ones owned by `{name}`.\n\
         - Keep working files in this folder. Add any subfolders you need.\n"
    )
}

#[cfg(all(test, unix))]
#[allow(clippy::expect_used)]
mod tests {
    use std::{fs, os::unix::fs::symlink};

    use super::skills;

    #[test]
    fn skills_refuse_a_substituted_symlink_ancestor() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().canonicalize().expect("canonical tempdir");
        let agents = root.join("agents");
        let role = agents.join("triage");
        let skill = role.join("skills/review");
        fs::create_dir_all(&skill).expect("skill directory");
        fs::write(skill.join("SKILL.md"), "# Review").expect("skill manifest");
        assert_eq!(skills(&role), ["skills/review/SKILL.md"]);

        let moved = root.join("moved");
        fs::rename(&agents, &moved).expect("move agents directory");
        symlink(moved, agents).expect("replace agents directory with a link");
        assert!(skills(&role).is_empty());
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    fn skills_search_known_directories_without_read_permission() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().canonicalize().expect("canonical tempdir");
        let agents = root.join("agents");
        let role = agents.join("triage");
        let hidden = role.join(".agents");
        let review = hidden.join("skills/review");
        fs::create_dir_all(&review).expect("skill directory");
        fs::write(review.join("SKILL.md"), "# Review").expect("skill manifest");
        symlink(&review, hidden.join("skills/linked")).expect("linked skill directory");
        symlink(&hidden, role.join(".claude")).expect("linked intermediate directory");

        let search_only = [agents, role.clone(), hidden, review];
        for directory in &search_only {
            fs::set_permissions(directory, fs::Permissions::from_mode(0o111))
                .expect("set search-only permissions");
        }
        let discovered = skills(&role);
        for directory in &search_only {
            fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
                .expect("restore permissions for cleanup");
        }

        assert_eq!(discovered, [".agents/skills/review/SKILL.md"]);
    }
}
