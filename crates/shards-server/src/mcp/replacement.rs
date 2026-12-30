//! A replacement memory must survive a failed link. Commit each phase together
//! with its own status so the original request can be looked up after a restart.
use super::{
    errors, CallCtx, Grant, Hub, Kind, Principal, Server, ShardsError, ToolProfile, Vault,
    WriteError,
};
use crate::hub::bridge::Mutation;
use rusqlite::OptionalExtension;
use serde_json::{json, Value};
use shards::mcp::tools::Outcome;
use std::sync::Arc;

pub(super) fn replace(
    vault: &mut Vault,
    hub: &Hub,
    key: (&Grant, &str),
    p: Principal,
    mut args: Value,
    meta: &Value,
) -> Result<Value, WriteError> {
    let (agent, token) = key;
    let denied = || ShardsError::validation("memory replacement unavailable");
    if !p.permitted("shards_memory_supersede") {
        return Err(denied().into());
    }
    let request = Mutation::parse(meta, "shards_memory_new", &args)?;
    let reference = &request.reference;
    let old = args
        .as_object_mut()
        .and_then(|a| a.remove("supersedes"))
        .ok_or_else(denied)?;
    if !old.as_str().is_some_and(|s| s.starts_with("m-")) {
        return Err(denied().into());
    }
    let execute = |cfg: &shards::config::Config, name: &str, a: &Value| {
        let ctx = CallCtx {
            cfg: Arc::new(cfg.clone()),
            principal: Some(p.clone()),
        };
        Server::for_daemon_request(cfg.clone(), ToolProfile::All, None).call_in(&ctx, name, a)
    };
    let stored=vault.conn()?.query_row("SELECT digest,status,created FROM forward_verdicts LEFT JOIN memory_replacements USING(agent,actor,reference) WHERE agent=?1 AND actor=?2 AND reference=?3",
 (&agent.id,&agent.name,reference),|row|Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,Option<String>>(2)?))).optional()?;
    if let Some((digest, status, id)) = stored {
        if digest != request.digest {
            return Err(denied().into());
        }
        let id = id.ok_or_else(denied)?;
        execute(&vault.config()?, "shards_memory_get", &json!({"target":id}))?;
        let payload = json!({"id":id,"request_id":reference,"outcome":status});
        return Ok(if request.lookup {
            errors::success(&payload, false)
        } else {
            errors::failure_envelope(
                &json!({"kind":"already_dispatched","message":"The replacement was already created.","id":id,"request_id":reference,"outcome":status}),
            )
        });
    }
    if request.lookup {
        return Err(denied().into());
    }
    let target = execute(
        &vault.config()?,
        "shards_memory_get",
        &json!({"target":old}),
    )?;
    if target.value["id"] != old {
        return Err(denied().into());
    }
    let mut created = vault.write(
        |cfg| execute(cfg, "shards_memory_new", &args),
        Some(Box::new(|records, created: &Outcome| {
            let id = created.value["id"]
                .as_str()
                .ok_or(rusqlite::Error::InvalidQuery)?;
            records.record_replacement(agent, reference, &request.digest, id)
        })),
    )?;
    let id = created.value["id"].clone();
    if !hub.confirms(vault, Kind::Agent, token, agent)? {
        return Err(denied().into());
    }
    let linked = vault.write(
        |cfg| {
            execute(
                cfg,
                "shards_memory_supersede",
                &json!({"target":old,"by":id}),
            )
        },
        Some(Box::new(|records, _| {
            records.finish_replacement(agent, reference)
        })),
    );
    if linked.is_err() {
        return Ok(errors::failure_envelope(
            &json!({"kind":"partial_memory_replacement","message":"The replacement was created. Read both records to verify the link before using memory_supersede.","id":id,"request_id":reference}),
        ));
    }
    created.value["request_id"] = reference.clone().into();
    created.value["link_status"] = "completed".into();
    Ok(errors::success(&created.value, false))
}
