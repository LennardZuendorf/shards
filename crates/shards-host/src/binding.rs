//! One local daemon's vault and authority, held across ordinary config updates.
use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use shards::config::Config;
use shards::spaces::Space;
use shards::{Result, ShardsError};

use crate::members::{parse_host_config, HostConfig};

pub(crate) struct Snapshot {
    pub config: Config,
    pub members: HostConfig,
}

#[derive(PartialEq)]
struct Authority {
    raw_vault: Vec<Option<toml::Value>>,
    vault: PathBuf,
    roots: Vec<Option<PathBuf>>,
    collections: Vec<String>,
    network: Option<toml::Value>,
}

pub(crate) struct Binding {
    source: PathBuf,
    vault_override: Option<PathBuf>,
    authority: Authority,
    directories: Mutex<BTreeMap<PathBuf, (u64, u64)>>,
}

fn rebind() -> ShardsError {
    ShardsError::CoreUnavailable(
        "daemon authority changed; stop the old daemon and rebind the vault".into(),
    )
}

fn read(source: &Path, vault: Option<&Path>) -> Result<(Snapshot, Authority)> {
    let text = std::fs::read_to_string(source)?;
    let table = text.parse::<toml::Table>().map_err(|error| {
        ShardsError::validation(format!("invalid config at {}: {error}", source.display()))
    })?;
    let mut config = shards::config::from_table(&table, vault)?;
    config.daemon_pid = Some(std::process::id());
    let core = table.get("core");
    // A daemon must never inherit an operator identity from the client that spawned it.
    config.core.agent = ["me", "agent"]
        .iter()
        .find_map(|name| {
            core.and_then(|table| table.get(*name))?
                .as_str()
                .map(str::trim)
                .filter(|v| !v.is_empty())
        })
        .map(str::to_owned);
    let authority = Authority {
        raw_vault: ["vault_path", "path", "tolaria_path"]
            .into_iter()
            .map(|name| core.and_then(|t| t.get(name)).cloned())
            .collect(),
        vault: config.vault().to_owned(),
        roots: Space::ALL
            .into_iter()
            .map(|space| config.root(space).ok().map(Path::to_owned))
            .collect(),
        collections: config.tasks.collections.clone(),
        network: core.and_then(|t| t.get("network")).cloned(),
    };
    Ok((
        Snapshot {
            config,
            members: parse_host_config(&text),
        },
        authority,
    ))
}

impl Binding {
    pub fn new(source: &Path, vault_override: Option<&Path>) -> Result<Self> {
        let source = source.canonicalize()?;
        let (_, authority) = read(&source, vault_override)?;
        let binding = Binding {
            source,
            vault_override: vault_override.map(Path::to_owned),
            authority,
            directories: Mutex::default(),
        };
        binding.check_directories()?;
        Ok(binding)
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        if self.source.canonicalize()? != self.source {
            return Err(rebind());
        }
        let (snapshot, authority) = read(&self.source, self.vault_override.as_deref())?;
        if self.authority != authority {
            return Err(rebind());
        }
        self.check_directories()?;
        Ok(snapshot)
    }

    pub(crate) fn check_directories(&self) -> Result<()> {
        let mut pinned = self.directories.lock().map_err(|_| rebind())?;
        for path in
            std::iter::once(&self.authority.vault).chain(self.authority.roots.iter().flatten())
        {
            match std::fs::metadata(path) {
                Ok(metadata) if metadata.is_dir() && path.canonicalize()? == *path => {
                    let identity = (metadata.dev(), metadata.ino());
                    if pinned.get(path).is_some_and(|old| *old != identity) {
                        return Err(rebind());
                    }
                    pinned.insert(path.clone(), identity);
                }
                Err(error)
                    if error.kind() == std::io::ErrorKind::NotFound
                        && !pinned.contains_key(path) => {}
                _ => return Err(rebind()),
            }
        }
        Ok(())
    }
}
