//! Per-stdio-connection daemon binding and feature discovery.

use std::{collections::BTreeSet, path::PathBuf};

use serde_json::Value as Json;

use crate::{
    cli::{forward, globals::GlobalOpts},
    config::resolve_config_path,
    core_client::{input_capability, CoreClient, CoreLease},
    core_connection::{client_error, connect},
    ctx::Ctx,
    error::{Result, ShardsError},
};

use super::{errors, instructions, schema, tools, ToolProfile};

pub(super) struct Session {
    ctx: Ctx,
    pub profile: ToolProfile,
    client_name: Option<String>,
    active: Option<Binding>,
}

struct Binding {
    client: CoreClient,
    pid: u32,
    _lease: CoreLease,
}

fn supports_input(available: &BTreeSet<String>, tool: &str, param: &schema::Param) -> bool {
    param.kind.is_required() || available.contains(&input_capability(tool, param.name))
}

impl Session {
    pub fn new(
        config: Option<PathBuf>,
        vault: Option<PathBuf>,
        owner: Option<String>,
        profile: ToolProfile,
    ) -> Self {
        Self {
            ctx: Ctx::new(GlobalOpts {
                config,
                vault,
                owner,
                ..GlobalOpts::default()
            }),
            profile,
            client_name: None,
            active: None,
        }
    }

    pub fn initialize(&mut self, client_name: Option<String>) -> Result<String> {
        self.client_name = client_name;
        self.active = None;
        match self.ctx.cfg() {
            Ok(cfg) => {
                // stdout carries the protocol; the operator reads stderr.
                for warning in &cfg.tasks.member_warnings {
                    eprintln!("shards: {warning}");
                }
                self.discover()?;
            }
            Err(ShardsError::ConfigMissing { .. }) => {}
            Err(error) => return Err(error),
        }
        let cfg = self
            .ctx
            .cfg()
            .ok()
            .map(|cfg| cfg.with_agent(self.ctx.actor()));
        Ok(instructions::build(cfg.as_ref()))
    }

    /// Keep a lease across requests; re-admit if the process serving this vault changes.
    fn daemon(&mut self) -> Result<CoreClient> {
        let cfg = self.ctx.cfg()?;
        let path = resolve_config_path(self.ctx.g.config.as_deref());
        if let Some(active) = &self.active {
            if active
                .client
                .health_for_config(&path)
                .is_ok_and(|health| health.pid == active.pid)
            {
                return Ok(active.client.clone());
            }
        }
        self.active = None;
        let client = connect(cfg.vault(), &path)?;
        let pid = client.health_for_config(&path).map_err(client_error)?.pid;
        let lease = client.lease().map_err(client_error)?;
        self.active = Some(Binding {
            client: client.clone(),
            pid,
            _lease: lease,
        });
        Ok(client)
    }

    fn discover(&mut self) -> Result<(CoreClient, BTreeSet<String>)> {
        let client = self.daemon()?;
        let capabilities = client
            .mcp_capabilities(self.profile)
            .map_err(client_error)?;
        Ok((client, capabilities))
    }

    pub fn tools(&mut self) -> Result<Json> {
        let tools = self.canonical_tools()?;
        if self.profile.compact() {
            Ok(Json::Array(super::catalog::project(
                self.profile,
                tools.as_array().map_or(&[], Vec::as_slice),
                false,
            )))
        } else {
            Ok(tools)
        }
    }

    fn canonical_tools(&mut self) -> Result<Json> {
        if matches!(self.ctx.cfg(), Err(ShardsError::ConfigMissing { .. })) {
            return Ok(Json::Array(
                schema::find("shards_guide")
                    .filter(|tool| self.profile.mounts(tool.name))
                    .map(schema::ToolDef::json)
                    .into_iter()
                    .collect(),
            ));
        }
        let (_, available) = self.discover()?;
        Ok(Json::Array(
            schema::TOOLS
                .iter()
                .filter(|tool| self.profile.mounts(tool.name) && available.contains(tool.name))
                .map(|tool| tool.json_with(|param| supports_input(&available, tool.name, param)))
                .collect(),
        ))
    }

    pub fn call(&mut self, name: &str, arguments: &Json) -> Result<tools::Outcome> {
        let resolved;
        let (name, arguments) = if self.profile.compact() {
            let canonical = self.canonical_tools()?;
            let public = canonical.as_array().map_or(&[][..], Vec::as_slice);
            resolved = super::catalog::resolve(self.profile, public, false, name, arguments)?;
            if resolved.0 == "shards_guide" {
                return super::surfaces::guide(
                    &super::catalog::project(self.profile, public, false),
                    &resolved.1,
                );
            }
            (resolved.0, &resolved.1)
        } else {
            (name, arguments)
        };
        let tool = schema::find(name)
            .filter(|tool| self.profile.mounts(tool.name))
            .ok_or_else(|| errors::unknown_tool(name))?;
        if name == "shards_guide"
            && matches!(self.ctx.cfg(), Err(ShardsError::ConfigMissing { .. }))
        {
            return tools::guide_outcome(arguments, self.client_name.as_deref());
        }
        let (client, available) = self.discover()?;
        if !available.contains(name) {
            return Err(errors::unknown_tool(name));
        }
        for key in arguments
            .as_object()
            .into_iter()
            .flatten()
            .map(|(key, _)| key)
        {
            let supported = tool
                .params
                .iter()
                .any(|param| param.name == key && supports_input(&available, name, param));
            if !supported {
                return Err(ShardsError::Validation(format!(
                    "unsupported parameter '{key}' for '{name}'"
                )));
            }
        }
        let profile = self.profile;
        let actor = self.ctx.actor().map(str::to_owned);
        let client_name = self.client_name.clone();
        let deadline = forward::deadline(name, forward::timeout_override().as_deref());
        match client.with_deadline(deadline).call_mcp(
            name,
            arguments,
            actor.as_deref(),
            profile,
            client_name.as_deref(),
        ) {
            Ok(reply) => Ok(tools::Outcome {
                value: reply.value,
                list: reply.list,
            }),
            Err(error) => {
                if tool.ann != schema::Ann::ReadOnly && error.uncertain_reply() {
                    return Err(ShardsError::OutcomeUnknown(format!("{name}: daemon reply lost ({error}); re-read the affected record before resubmitting")));
                }
                Err(client_error(error))
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn optional_inputs_require_positive_discovery() {
        let tool = schema::find("shards_task_new").expect("task new tool");
        let available = BTreeSet::from([input_capability(tool.name, "priority")]);
        let schema = tool.json_with(|param| supports_input(&available, tool.name, param));
        assert!(schema.pointer("/inputSchema/properties/title").is_some());
        assert!(schema.pointer("/inputSchema/properties/priority").is_some());
        assert!(schema.pointer("/inputSchema/properties/owner").is_none());
    }
}
