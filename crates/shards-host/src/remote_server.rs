//! Remote server settings. All requests are scoped to the currently admitted desktop vault.

use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};
use shards::config::{hub_url, Config};
use shards::error::{Result, ShardsError};
use shards::sync::{client::Client, link, pass, state};

const CHECK_TIMEOUT: Duration = Duration::from_secs(2);

fn value(result: impl Serialize) -> Result<Value> {
    serde_json::to_value(result)
        .map_err(|_| ShardsError::validation("Could not encode the remote server result"))
}

fn text<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ShardsError::validation(format!("{key} is required")))
}

fn flag(args: &Value, key: &str) -> Result<Option<bool>> {
    args.get(key)
        .map(|value| {
            value
                .as_bool()
                .ok_or_else(|| ShardsError::validation(format!("{key} must be a boolean")))
        })
        .transpose()
}

fn url(raw: &str) -> Result<String> {
    hub_url(raw).map_err(|_| ShardsError::validation("Enter a valid server HTTPS URL"))
}

fn check_vault(cfg: &Config, args: &Value) -> Result<()> {
    if Path::new(text(args, "vault")?) != cfg.vault() {
        return Err(ShardsError::validation(
            "The active vault changed. Reopen Remote server settings.",
        ));
    }
    Ok(())
}

fn check_target(cfg: &Config, args: &Value) -> Result<()> {
    if cfg.sync.hub.as_deref() != Some(url(text(args, "url")?)?.as_str()) {
        return Err(ShardsError::validation(
            "The linked server changed. Refresh Remote server settings.",
        ));
    }
    Ok(())
}

fn status(cfg: &Config) -> Result<Value> {
    let mut snapshot = serde_json::to_value(state::snapshot(cfg)?)
        .map_err(|_| ShardsError::validation("Could not encode the sync status"))?;
    if let Value::Object(fields) = &mut snapshot {
        let linked = cfg.sync.hub.is_some();
        fields.extend([
            ("linked".into(), json!(linked)),
            ("hub".into(), json!(cfg.sync.hub)),
            ("device".into(), json!(cfg.sync.device)),
            ("default_device".into(), json!(link::default_device(cfg))),
            ("owner".into(), json!(cfg.core.me)),
            ("todoist_configured".into(), json!(cfg.todoist.is_some())),
            ("vault".into(), json!(cfg.vault())),
            (
                "conflicts".into(),
                json!(if linked {
                    link::conflicts(cfg)?.len()
                } else {
                    0
                }),
            ),
        ]);
    }
    Ok(snapshot)
}

fn check(cfg: &Config, args: &Value) -> Result<Value> {
    let target = match args.get("url") {
        Some(_) => url(text(args, "url")?)?,
        None => cfg.sync.hub.clone().ok_or_else(pass::not_linked)?,
    };
    let healthy = Client::healthy(&target, CHECK_TIMEOUT);
    let authorization = if healthy && cfg.sync.hub.as_deref() == Some(target.as_str()) {
        match link::token_store(&target).get() {
            Some(token) => match Client::new(&target, &token, CHECK_TIMEOUT).token_works() {
                Ok(true) => "authorized",
                Ok(false) => "unauthorized",
                Err(_) => "unknown",
            },
            None => "unauthorized",
        }
    } else {
        "unknown"
    };
    Ok(json!({
        "health": if healthy { "healthy" } else { "unreachable" },
        "authorization": authorization,
    }))
}

fn create_token(config: &link::ConfigEdit<'_>, admin: &Client, args: &Value) -> Result<Value> {
    let agent = text(args, "agent")?;
    let days = args
        .get("days")
        .and_then(Value::as_u64)
        .filter(|days| (1..=3650).contains(days))
        .ok_or_else(|| ShardsError::validation("Expiry must be 1 to 3650 days"))?;
    let read_only = flag(args, "read_only")?.unwrap_or(true);
    let access = if read_only { "read" } else { "write" };
    let request = json!({ "agent": agent, "days": days, "access": access });
    let link::IssuedAgentToken {
        metadata: reply,
        token,
        roster,
    } = link::issue_agent_token(config, admin, agent, &request)?;
    let (rebind, warning) = match roster {
        Ok((_, rebind)) => (rebind, None),
        Err(_) => (
            false,
            Some("Token created, but the local task roster could not be updated."),
        ),
    };
    Ok(json!({
        "id": reply.get("id").and_then(Value::as_str),
        "agent": agent,
        "token": token,
        "scopes": reply.get("scopes"),
        "created": reply.get("created").and_then(Value::as_i64),
        "expires": reply.get("expires").and_then(Value::as_i64),
        "rebind_required": rebind,
        "warning": warning,
    }))
}

pub(crate) fn call(cfg: &Config, path: &Path, tool: &str, args: &Value) -> Result<Value> {
    match tool {
        "host_hub_status" => return status(cfg),
        "host_hub_check" => return check(cfg, args),
        "host_hub_link" => {
            check_vault(cfg, args)?;
            if cfg.core.me.as_deref() != Some(text(args, "expected_owner")?) {
                return Err(ShardsError::kinded(
                    "hub_owner_changed",
                    "The vault owner changed. Refresh and review the link again.",
                ));
            }
            if flag(args, "todoist_configured")? != Some(cfg.todoist.is_some()) {
                return Err(ShardsError::validation(
                    "Todoist settings changed. Refresh and review the link again.",
                ));
            }
            return value(link::setup(
                cfg,
                &link::ConfigEdit::capture(path, cfg, None)?,
                &url(text(args, "url")?)?,
                text(args, "admin_secret")?,
                text(args, "device")?,
            )?);
        }
        _ => {}
    }
    check_target(cfg, args)?;
    if !matches!(
        tool,
        "host_hub_token_list" | "host_hub_todoist_credential_status"
    ) || args.get("vault").is_some()
    {
        check_vault(cfg, args)?;
    }
    match tool {
        "host_hub_sync_now" => {
            return value(pass::run(
                cfg,
                &link::client(cfg)?,
                pass::Options::default(),
            )?)
        }
        "host_hub_unlink" => {
            return value(link::unlink(
                cfg,
                &link::ConfigEdit::capture(path, cfg, None)?,
                flag(args, "force")?.unwrap_or(false),
            )?)
        }
        _ => {}
    }
    let admin = link::admin_client(cfg, text(args, "admin_secret")?)?;
    match tool {
        "host_hub_token_list" => {
            let mut rows = Vec::new();
            for row in admin.list_tokens()? {
                if row.get("device").and_then(Value::as_str).is_some()
                    && row.get("agent").is_none_or(Value::is_null)
                {
                    continue;
                }
                let id = row.get("id").and_then(Value::as_str);
                let agent = row.get("agent").and_then(Value::as_str);
                let (Some(id), Some(agent)) = (id, agent) else {
                    return Err(ShardsError::validation(
                        "The remote server returned an invalid token list.",
                    ));
                };
                rows.push(json!({
                    "id": id, "agent": agent, "scopes": row.get("scopes"),
                    "created": row.get("created").and_then(Value::as_i64),
                    "expires": row.get("expires").and_then(Value::as_i64),
                    "revoked": row.get("revoked").and_then(Value::as_i64),
                }));
            }
            Ok(json!(rows))
        }
        "host_hub_token_create" => {
            create_token(&link::ConfigEdit::capture(path, cfg, None)?, &admin, args)
        }
        "host_hub_token_revoke" => {
            let id = text(args, "id")?;
            if !admin.list_tokens()?.iter().any(|row| {
                row.get("id").and_then(Value::as_str) == Some(id)
                    && row.get("agent").and_then(Value::as_str).is_some()
                    && row.get("device").is_none()
            }) {
                return Err(ShardsError::validation(
                    "This action can only revoke an agent token.",
                ));
            }
            admin.revoke_token(id)?;
            Ok(json!({ "revoked": id }))
        }
        "host_hub_todoist_credential_status" => value(admin.todoist_credential()?),
        "host_hub_todoist_set_credential" => value(admin.set_todoist_credential(
            text(args, "token")?,
            flag(args, "override_deployment")?.unwrap_or(false),
        )?),
        _ => Err(ShardsError::validation("Unknown remote server action")),
    }
}
