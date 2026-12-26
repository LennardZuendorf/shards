//! Typed, local-only CLI dispatch. The service binds the config and vault independently
//! of the payload. Interactive input is collected by the invoking terminal.
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::globals::GlobalOpts;
use super::style::Caps;
use super::{
    memory, note, scratch, sync, todoist, AgentSub, AssetSub, Command, MemorySub, NoteSub,
    ScratchSub, SyncSub, SyncTokenSub, TaskSub, TodoistSub,
};
use crate::config::Config;
use crate::ctx::Ctx;
use crate::error::{Result, ShardsError};

pub const CAPABILITY: &str = "cli.v1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invocation {
    command: Command,
    json: bool,
    quiet: bool,
    mine: bool,
    owner: Option<String>,
    interactive: bool,
    confirmed_delete: Option<String>,
    caps: Caps,
    #[serde(default)]
    structured: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    config_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    trash_policy: Option<crate::storage::trash::Policy>,
}

/// The parser, config bootstrap, credential store and terminal shell run in the client.
/// A bare command group just prints its usage.
pub fn local(command: &Command) -> bool {
    match command {
        Command::Daemon(_)
        | Command::Init(_)
        | Command::Mcp(_)
        | Command::Dashboard(_)
        | Command::Completions(_)
        | Command::Install(_) => true,
        Command::Config(a) => !matches!(a.sub, Some(super::ConfigSub::Set { .. })),
        Command::Note(a) => a.sub.is_none(),
        Command::Task(a) => a.sub.is_none(),
        Command::Memory(a) => a.sub.is_none(),
        Command::Scratch(a) => a.sub.is_none(),
        Command::Asset(a) => a.sub.is_none(),
        Command::Agent(a) => a.sub.is_none(),
        Command::Todoist(a) => matches!(a.sub, None | Some(TodoistSub::Token { .. })),
        Command::Watch(a) => !a.once,
        Command::Sync(a) => a.sub.is_none() && !a.once,
        _ => false,
    }
}

impl Invocation {
    pub fn prepare(ctx: &mut Ctx, mut command: Command) -> Result<Self> {
        match &mut command {
            Command::Note(a) => {
                if let Some(NoteSub::New {
                    body, file, out, ..
                }) = &mut a.sub
                {
                    ctx.coalesce(out.json, out.quiet, None);
                    *body = Some(note::resolve_body(ctx, body.take(), file.take())?);
                }
            }
            Command::Memory(a) => {
                if let Some(MemorySub::New {
                    body, file, out, ..
                }) = &mut a.sub
                {
                    ctx.coalesce(out.json, out.quiet, None);
                    *body = Some(memory::resolve_body(ctx, body.take(), file.take())?);
                }
            }
            Command::Scratch(a) => {
                if let Some(ScratchSub::Set {
                    body,
                    file,
                    source,
                    out,
                    ..
                }) = &mut a.sub
                {
                    ctx.coalesce(out.json, out.quiet, None);
                    *body = Some(scratch::resolve_body(
                        ctx,
                        body.as_deref(),
                        file.as_deref(),
                        source.as_deref(),
                    )?);
                    *file = None;
                    *source = None;
                }
            }
            Command::Asset(a) => {
                if let Some(AssetSub::Add { path, .. }) = &mut a.sub {
                    *path = std::path::absolute(&*path)?;
                }
            }
            Command::Todoist(a) => {
                if let Some(TodoistSub::Connect { token, .. }) = &mut a.sub {
                    if token.is_none() {
                        *token = Some(todoist::read_token_input("todoist connect")?);
                    }
                }
            }
            Command::Sync(a) => {
                if let Some(secret) = a.sub.as_mut().and_then(sync::admin_secret) {
                    if secret.is_none() {
                        *secret = Some(sync::read_admin_secret()?);
                    }
                }
            }
            _ => {}
        }
        let may_remove = match &command {
            Command::Task(a) => matches!(a.sub, Some(TaskSub::Delete { .. })),
            Command::Note(a) => matches!(a.sub, Some(NoteSub::Delete { .. })),
            Command::Memory(a) => matches!(a.sub, Some(MemorySub::Forget { .. })),
            Command::Scratch(a) => matches!(a.sub, Some(ScratchSub::Clear { .. })),
            Command::Todoist(a) => matches!(
                a.sub,
                Some(TodoistSub::Sync { dry_run: false, .. } | TodoistSub::Connect { .. })
            ),
            Command::Sync(a) => match &a.sub {
                None => a.once,
                Some(sub) => matches!(
                    sub,
                    SyncSub::Setup { .. }
                        | SyncSub::Resolve { .. }
                        | SyncSub::Restore { .. }
                        | SyncSub::Unlink { .. }
                ),
            },
            _ => false,
        };
        let trash_policy = may_remove
            .then(crate::storage::trash::Policy::from_environment)
            .transpose()?;
        let config_revision = if matches!(&command, Command::Config(_)) {
            let path = crate::config::resolve_config_path(ctx.g.config.as_deref());
            Some(crate::ids::sha256_hex(&std::fs::read(path)?))
        } else {
            None
        };
        Ok(Self {
            command,
            config_revision,
            trash_policy,
            json: ctx.g.json,
            quiet: ctx.g.quiet,
            mine: ctx.g.mine,
            owner: ctx.g.owner.clone(),
            interactive: ctx.tty,
            confirmed_delete: None,
            caps: ctx.caps,
            structured: true,
        })
    }

    pub fn confirm(&mut self, id: String) {
        self.confirmed_delete = Some(id);
    }

    pub fn mutates(&self) -> bool {
        match &self.command {
            Command::Note(a) => !matches!(a.sub, Some(NoteSub::Get { .. } | NoteSub::List { .. })),
            Command::Task(a) => !matches!(
                a.sub,
                Some(
                    TaskSub::Get { .. } | TaskSub::List { .. } | TaskSub::Next { claim: false, .. }
                )
            ),
            Command::Memory(a) => !matches!(
                a.sub,
                Some(MemorySub::Get { .. } | MemorySub::List { .. } | MemorySub::Recall { .. })
            ),
            Command::Scratch(a) => !matches!(
                a.sub,
                Some(ScratchSub::Get { .. } | ScratchSub::List { .. })
            ),
            Command::Agent(a) => matches!(a.sub, Some(AgentSub::New { .. })),
            Command::Asset(a) => !matches!(
                a.sub,
                Some(
                    AssetSub::Get { .. }
                        | AssetSub::Path { .. }
                        | AssetSub::List { .. }
                        | AssetSub::Gc { apply: false, .. }
                )
            ),
            Command::Todoist(a) => !matches!(
                a.sub,
                Some(TodoistSub::Status { .. } | TodoistSub::Projects { .. })
            ),
            Command::Sync(a) => !matches!(
                a.sub,
                Some(
                    SyncSub::Status { .. }
                        | SyncSub::Conflicts { .. }
                        | SyncSub::Token {
                            sub: SyncTokenSub::List { .. }
                        }
                )
            ),
            Command::Config(_) | Command::Reindex(_) | Command::Watch(_) => true,
            _ => false,
        }
    }

    pub fn long_running(&self) -> bool {
        // A full legal Markdown record can take longer than a short read to escape as
        // machine output. Prepare and retain its reply in a worker; each poll stays bounded.
        let full_record = match &self.command {
            Command::Note(super::NoteArgs {
                sub:
                    Some(NoteSub::Get {
                        full,
                        meta_only,
                        out,
                        related: false,
                        ..
                    }),
            })
            | Command::Memory(super::MemoryArgs {
                sub:
                    Some(MemorySub::Get {
                        full,
                        meta_only,
                        out,
                        related: false,
                        ..
                    }),
            })
            | Command::Task(super::TaskArgs {
                sub:
                    Some(TaskSub::Get {
                        full,
                        meta_only,
                        out,
                        ..
                    }),
            })
            | Command::Asset(super::AssetArgs {
                sub:
                    Some(AssetSub::Get {
                        full,
                        meta_only,
                        out,
                        ..
                    }),
            }) => !meta_only && (*full || self.json || out.json),
            Command::Scratch(super::ScratchArgs {
                sub: Some(ScratchSub::Get { .. }),
            }) => true,
            _ => false,
        };
        full_record
            || matches!(
                &self.command,
                Command::Note(super::NoteArgs {
                    sub: Some(NoteSub::Adopt { .. })
                }) | Command::Search(_)
                    | Command::Reindex(_)
                    | Command::Watch(_)
                    | Command::Todoist(_)
                    | Command::Sync(_)
                    | Command::Asset(super::AssetArgs {
                        sub: Some(AssetSub::Add { .. })
                    })
                    | Command::Memory(super::MemoryArgs {
                        sub: Some(MemorySub::Recall { .. })
                    })
            )
    }

    /// The caller has already passed authentication, capability and vault checks.
    pub fn execute(self, mut cfg: Config, config: PathBuf) -> Result<Value> {
        if matches!(&self.command, Command::Dashboard(_)) {
            let frame =
                super::dashboard::snapshot(&cfg.with_agent(self.owner.as_deref()), self.mine);
            return Ok(
                json!({"value":frame,"list":false,"shape":"cli","stdout":"","stderr":"","exit":0}),
            );
        }
        if local(&self.command) {
            return Err(ShardsError::validation(
                "command is unavailable through daemon vault dispatch",
            ));
        }
        // Input-only operations may never prompt, open an editor or read caller-supplied
        // text files in the daemon. Only the canonical prepared form is accepted.
        let prepared = match &self.command {
            Command::Note(super::NoteArgs {
                sub: Some(NoteSub::New { body, file, .. }),
            })
            | Command::Memory(super::MemoryArgs {
                sub: Some(MemorySub::New { body, file, .. }),
            }) => body.is_some() && file.is_none(),
            Command::Scratch(super::ScratchArgs {
                sub:
                    Some(ScratchSub::Set {
                        body, file, source, ..
                    }),
            }) => body.is_some() && file.is_none() && source.is_none(),
            Command::Todoist(super::TodoistArgs {
                sub: Some(TodoistSub::Connect { token, .. }),
            }) => token.is_some(),
            Command::Asset(super::AssetArgs {
                sub: Some(AssetSub::Add { path, .. }),
            }) => path.is_absolute(),
            Command::Sync(super::SyncArgs {
                sub:
                    Some(
                        SyncSub::Setup { admin_secret, .. }
                        | SyncSub::Token {
                            sub:
                                SyncTokenSub::Create { admin_secret, .. }
                                | SyncTokenSub::List { admin_secret, .. }
                                | SyncTokenSub::Revoke { admin_secret, .. },
                        },
                    ),
                ..
            }) => admin_secret.is_some(),
            _ => true,
        };
        if matches!(&self.command, Command::Config(_)) && self.config_revision.is_none() {
            return Err(ShardsError::validation(
                "config set requires its expected revision",
            ));
        }
        if !prepared {
            return Err(ShardsError::validation(
                "CLI invocation requires client input",
            ));
        }
        cfg.trash_policy = self.trash_policy;
        let globals = GlobalOpts {
            json: self.json,
            quiet: self.quiet,
            mine: self.mine,
            owner: self.owner,
            config: Some(config),
            vault: Some(cfg.vault().to_owned()),
        };
        let mut ctx = Ctx::with_config(globals, cfg, false).with_caps(if self.structured {
            Caps::OFF
        } else {
            self.caps
        });
        ctx.config_revision = self.config_revision;
        if self.interactive {
            ctx.delete_approval = self.confirmed_delete.map_or(
                crate::ctx::DeleteApproval::AskClient,
                crate::ctx::DeleteApproval::Confirmed,
            );
        }
        let (result, captured) =
            super::out::capture_cli(self.structured && !ctx.is_machine(), || {
                super::dispatch(&mut ctx, self.command)
            });
        let exit = result?;
        let value = captured
            .presentation
            .map(|blocks| json!({"presentation":blocks}));
        Ok(
            json!({"value":value,"list":false,"shape":"cli","stdout":captured.stdout,"stderr":captured.stderr,"exit":exit}),
        )
    }
}
