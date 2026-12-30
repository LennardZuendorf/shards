//! Single-flight outbound link. Never hold the vault while waiting on a device.
use crate::{
    http::bearer,
    hub::{Grant, Hub, Kind, Slot, Vault},
    keys::{hex, random},
};
use axum::{
    extract::{Extension, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde_json::{json, Value};
use shards::mcp::{errors, remote::Principal};
use std::{
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};
use tokio::sync::oneshot;
const LEASE: Duration = Duration::from_secs(6);
const TTL: Duration = Duration::from_secs(15);
#[derive(Default)]
pub(crate) struct Bridge(Mutex<Link>);
#[derive(Default)]
struct Link {
    owner: Option<(String, String, Instant)>,
    job: Option<Job>,
}
struct Job {
    parent: Option<(Principal, Value)>,
    finalizing: bool,
    mutation: Option<Mutation>,
    id: String,
    payload: Value,
    agent: Grant,
    token: String,
    since: Instant,
    started: bool,
    reply: oneshot::Sender<Value>,
}
pub(crate) struct Ticket(String, String, oneshot::Receiver<Value>);
fn unavailable() -> Value {
    errors::failure_envelope(
        &json!({"kind":"vault_unavailable","message":"The linked vault is offline or busy.","outcome":"not_started"}),
    )
}
impl Bridge {
    pub fn enqueue(
        &self,
        agent: Grant,
        token: String,
        p: &Principal,
        name: &str,
        args: &Value,
    ) -> Result<Ticket, Value> {
        self.submit(agent, token, p, name, args, None)
    }
    pub fn submit(
        &self,
        agent: Grant,
        token: String,
        p: &Principal,
        name: &str,
        args: &Value,
        mutation: Option<Mutation>,
    ) -> Result<Ticket, Value> {
        let mut link = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if link
            .owner
            .as_ref()
            .is_none_or(|(_, _, at)| at.elapsed() >= LEASE)
            || link
                .job
                .as_ref()
                .is_some_and(|j| j.since.elapsed() < TTL && (!j.reply.is_closed() || j.started))
        {
            return Err(unavailable());
        }
        let id = hex(&random::<16>());
        let reference = mutation
            .as_ref()
            .map_or_else(|| id.clone(), |m| m.reference.clone());
        let (reply, rx) = oneshot::channel();
        let mut payload = json!({"id":id,"tool":name,"arguments":args,"principal":p.to_wire(),"adopt":p.permitted("shards_note_adopt")});
        let parent = if name == "shards_asset_attach"
            && !args["target"].as_str().is_some_and(|s| s.starts_with("n-"))
        {
            payload["tool"] = "shards_internal_asset_reserve".into();
            payload["arguments"] = json!({"asset_id":args["asset_id"],"operation_id":reference});
            Some((p.clone(), args.clone()))
        } else {
            None
        };
        link.job = Some(Job {
            parent,
            finalizing: false,
            mutation,
            id: id.clone(),
            payload,
            agent,
            token,
            since: Instant::now(),
            started: false,
            reply,
        });
        Ok(Ticket(id, reference, rx))
    }
    pub async fn wait(&self, Ticket(id, reference, mut rx): Ticket) -> Value {
        if let Ok(Ok(result)) = tokio::time::timeout(TTL, &mut rx).await {
            return result;
        }
        let mut link = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Ok(result) = rx.try_recv() {
            return result;
        }
        if link
            .job
            .as_ref()
            .is_some_and(|j| j.id == id && !j.started && !j.finalizing)
        {
            link.job = None;
            return unavailable();
        }
        if link.job.as_ref().is_some_and(|j| j.id == id) {
            link.job = None;
        }
        errors::failure_envelope(
            &json!({"kind":"outcome_unknown","request_id":reference,"message":"Read the authoritative record before retrying."}),
        )
    }

    fn handle(
        &self,
        hub: &Hub,
        vault: &mut Vault,
        device: &Grant,
        lease: String,
        v: Value,
    ) -> Result<Value, StatusCode> {
        let mut link = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let poll = v["op"] == "poll";
        let current = link
            .owner
            .as_ref()
            .filter(|(_, _, at)| at.elapsed() < LEASE);
        if current.is_some_and(|(key, l, _)| key != &device.id || l != &lease)
            || (current.is_none() && !poll)
        {
            return Err(StatusCode::CONFLICT);
        }
        if current.is_none()
            && link
                .owner
                .as_ref()
                .is_some_and(|(key, l, _)| key != &device.id || l != &lease)
        {
            if let Some(job) = link.job.take() {
                if !job.started && !job.finalizing {
                    let _ = job.reply.send(unavailable());
                }
            }
        }
        link.owner = Some((device.id.clone(), lease, Instant::now()));
        let Some(j) = link.job.as_mut() else {
            return Ok(json!({}));
        };
        if j.since.elapsed() >= TTL || j.reply.is_closed() {
            return Ok(json!({}));
        }
        if !hub
            .confirms(vault, Kind::Agent, &j.token, &j.agent)
            .unwrap_or(false)
        {
            if let Some(job) = link.job.take() {
                if !job.started && !job.finalizing {
                    let _ = job.reply.send(unavailable());
                }
            }
            return Err(StatusCode::FORBIDDEN);
        }
        if poll {
            return Ok(if j.started {
                json!({})
            } else {
                j.payload.clone()
            });
        }
        if v["id"] != j.payload["id"] {
            return Err(StatusCode::CONFLICT);
        }
        if v["op"] == "start" && !j.started {
            if let Some(m) = j
                .mutation
                .as_ref()
                .filter(|m| !j.finalizing && !m.reconcile)
            {
                vault.key_table().execute("INSERT INTO forward_verdicts(agent,actor,reference,digest,status) VALUES (?1,?2,?3,?4,'outcome_unknown')",
 (&j.agent.id,&j.agent.name,&m.reference,&m.digest)).map_err(|_|StatusCode::CONFLICT)?;
            }
            j.started = true;
        } else if v["op"] == "complete" && v["result"]["content"].is_array() {
            let mut result = v["result"].clone();
            if !j.started {
                result = if j.finalizing {
                    partial_attach(j)
                } else {
                    unavailable()
                };
            } else if j.mutation.is_some() {
                if j.parent.is_some() && result["isError"] != true {
                    match commit_parent(j, vault, &result["structuredContent"]) {
                        Ok(()) => return Ok(json!({"ok":true})),
                        Err(error) => result = error,
                    }
                }
                if j.finalizing && result["isError"] == true {
                    result = partial_attach(j)
                }
                let m = j.mutation.as_ref().ok_or(StatusCode::CONFLICT)?;
                let status = if (j.finalizing || m.reconcile) && result["isError"] == true {
                    "parent_committed"
                } else if result["isError"] == true {
                    "reported_error"
                } else {
                    "completed"
                };
                vault.key_table().execute("UPDATE forward_verdicts SET status=?1 WHERE agent=?2 AND actor=?3 AND reference=?4 AND digest=?5",
 (status,&j.agent.id,&j.agent.name,&m.reference,&m.digest)).map_err(|_|StatusCode::INTERNAL_SERVER_ERROR)?;
                result["_meta"] = json!({"shards/requestId":m.reference});
            }
            if let Some(job) = link.job.take() {
                let _ = job.reply.send(result);
            }
        } else {
            return Err(StatusCode::CONFLICT);
        }
        Ok(json!({"ok":true}))
    }
}
pub(crate) async fn exchange(
    State(hub): State<Arc<Hub>>,
    Extension(device): Extension<Grant>,
    Extension(slot): Extension<Slot>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, StatusCode> {
    if !device.scopes.iter().any(|s| s == "replica:forward") {
        return Err(StatusCode::FORBIDDEN);
    }
    let token = bearer(&headers).ok_or(StatusCode::UNAUTHORIZED)?.to_owned();
    let lease = v["lease"]
        .as_str()
        .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(StatusCode::BAD_REQUEST)?
        .to_owned();
    let h = hub.clone();
    hub.call(slot, move |vault| {
        if !h
            .confirms(vault, Kind::Device, &token, &device)
            .unwrap_or(false)
        {
            return Err(StatusCode::FORBIDDEN);
        }
        h.bridge.handle(&h, vault, &device, lease, v).map(Json)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

// Persist the execution boundary before acknowledging start. A crash can leave an
// unknown outcome but can never convert a started mutation into a retry.
pub(crate) struct Mutation {
    pub(crate) reference: String,
    pub(crate) digest: String,
    pub(crate) lookup: bool,
    reconcile: bool,
}
impl Mutation {
    pub fn parse(meta: &Value, name: &str, args: &Value) -> shards::Result<Self> {
        let reference = match meta.get("shards/requestId") {
            None => hex(&random::<16>()),
            Some(value) => value
                .as_str()
                .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(|| {
                    shards::ShardsError::validation("expected a 32-digit hexadecimal request ID")
                })?
                .to_owned(),
        };
        let lookup = match meta.get("shards/outcome") {
            None => false,
            Some(Value::Bool(v)) => *v,
            _ => return Err(shards::ShardsError::validation("invalid outcome lookup")),
        };
        let reconcile = match meta.get("shards/reconcile") {
            None => false,
            Some(Value::Bool(true)) if name == "shards_asset_attach" && !lookup => true,
            _ => {
                return Err(shards::ShardsError::validation(
                    "reconciliation requires a pending asset attachment",
                ))
            }
        };
        let digest = crate::keys::hash(&json!([name, args]).to_string());
        Ok(Self {
            reference,
            digest,
            lookup,
            reconcile,
        })
    }
    pub fn known(
        &self,
        vault: &Vault,
        agent: &Grant,
    ) -> Result<Option<Value>, crate::vault::WriteError> {
        use rusqlite::OptionalExtension;
        let row=vault.conn()?.query_row("SELECT digest, status FROM forward_verdicts WHERE agent=?1 AND actor=?2 AND reference=?3",
 (&agent.id,&agent.name,&self.reference),|row|Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?))).optional()?;
        match row {
            Some((digest, status)) if digest == self.digest => {
                if self.reconcile && status == "parent_committed" {
                    return Ok(None);
                }
                let payload = json!({"request_id":self.reference,"outcome":status});
                Ok(Some(if self.lookup {
                    errors::success(&payload, false)
                } else {
                    errors::failure_envelope(
                        &json!({"kind":"already_dispatched","message":"Inspect the outcome before taking another action.","request_id":self.reference,"outcome":status}),
                    )
                }))
            }
            None if !self.lookup && !self.reconcile => Ok(None),
            _ => Err(
                shards::ShardsError::validation("request ID unavailable for this operation").into(),
            ),
        }
    }
}

pub(crate) async fn capabilities(
    Extension(device): Extension<Grant>,
) -> Result<Json<Value>, StatusCode> {
    if device.scopes.iter().any(|s| s == "replica:forward") {
        Ok(Json(json!({"forwarding":1})))
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

fn partial_attach(j: &Job) -> Value {
    errors::failure_envelope(
        &json!({"kind":"partial_attachment","request_id":j.payload["arguments"]["operation_id"],"message":"The parent was saved. Check the asset sidecar before reconciling its link."}),
    )
}

fn commit_parent(j: &mut Job, vault: &mut Vault, reservation: &Value) -> Result<(), Value> {
    let (p, args) = j.parent.as_ref().ok_or_else(unavailable)?;
    let operation = &j.payload["arguments"]["operation_id"];
    if args["asset_id"] != reservation["asset_id"] || reservation["revision"].is_null() {
        return Err(errors::failure_envelope(
            &json!({"kind":"invalid_reservation","message":"The linked asset could not be verified."}),
        ));
    }
    let args = json!({"asset_id":args["asset_id"],"target":args["target"],"section":args["section"],
 "operation_id":operation,"blob":reservation["blob"],"revision":reservation["revision"]});
    let mut parent_args = args.clone();
    if j.mutation.as_ref().is_some_and(|m| m.reconcile) {
        parent_args["verify_only"] = true.into();
    }
    vault.write(|cfg|shards::domain::assets::attach_parent(cfg,p,&parent_args),None)
 .map_err(|error|match error{
 crate::vault::WriteError::Core(_)=>errors::failure_envelope(&json!({"kind":"attachment_refused","message":"The requested parent could not be updated."})),
 _=>errors::failure_envelope(&json!({"kind":"outcome_unknown","request_id":operation,"message":"Check the target before reconciling this attachment."}))
 })?;
    j.parent = None;
    j.payload["id"] = hex(&random::<16>()).into();
    j.payload["tool"] = "shards_internal_asset_finalize".into();
    j.payload["arguments"] = args;
    j.started = false;
    j.finalizing = true;
    vault.key_table().execute("UPDATE forward_verdicts SET status='parent_committed' WHERE agent=?1 AND actor=?2 AND reference=?3",
 (&j.agent.id,&j.agent.name,j.payload["arguments"]["operation_id"].as_str())).map_err(|_|partial_attach(j))?;
    Ok(())
}
