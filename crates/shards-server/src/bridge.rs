//! Single-flight outbound link. Never hold the vault while waiting on a device.
use crate::{
    http::bearer,
    hub::{Grant, Hub, Kind, Slot, Vault},
    keys::{hex, random},
    vault::WriteError,
};
use axum::{
    extract::{Extension, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use shards::mcp::{errors, remote::Principal};
use std::{
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

const LEASE: Duration = Duration::from_secs(6);
const TTL: Duration = Duration::from_secs(15);
const RESERVE_STARTED: &str = "reserve_started";
const PARENT_COMMITTED: &str = "parent_committed";

#[derive(Default)]
pub(crate) struct Bridge(Mutex<Link>);

#[derive(Default)]
struct Link {
    owner: Option<(String, String, Instant)>,
    job: Option<Job>,
}

struct Job {
    attachment: Option<Attachment>,
    mutation: Option<Mutation>,
    id: String,
    payload: Value,
    agent: Grant,
    token: String,
    since: Instant,
    started: bool,
    reply: oneshot::Sender<Value>,
}

enum Attachment {
    Reserving {
        principal: Box<Principal>,
        args: Value,
    },
    Finalizing,
}

pub(crate) struct Ticket(String, String, oneshot::Receiver<Value>);

fn unavailable() -> Value {
    errors::failure_envelope(
        &json!({"kind":"vault_unavailable","message":"The linked vault is offline or busy.","outcome":"not_started"}),
    )
}

fn unknown(reference: &str) -> Value {
    errors::failure_envelope(
        &json!({"kind":"outcome_unknown","request_id":reference,"message":"Read the authoritative record before retrying."}),
    )
}

fn partial_attach(reference: &str) -> Value {
    errors::failure_envelope(
        &json!({"kind":"partial_attachment","request_id":reference,"outcome":"outcome_unknown","message":"The parent was saved. Check the asset sidecar before reconciling its link."}),
    )
}

fn split_attachment(name: &str, args: &Value) -> bool {
    name == "shards_asset_attach" && !args["target"].as_str().is_some_and(|s| s.starts_with("n-"))
}

impl Job {
    fn reference(&self) -> &str {
        self.mutation.as_ref().map_or(&self.id, |m| &m.reference)
    }

    fn interrupted(&self) -> Value {
        if matches!(self.attachment, Some(Attachment::Finalizing)) {
            partial_attach(self.reference())
        } else if self.started {
            unknown(self.reference())
        } else {
            unavailable()
        }
    }

    fn abandon(self) {
        let result = self.interrupted();
        let _ = self.reply.send(result);
    }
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
        if let Some(job) = link.job.take() {
            job.abandon();
        }
        let id = hex(&random::<16>());
        let reference = mutation
            .as_ref()
            .map_or_else(|| id.clone(), |m| m.reference.clone());
        let (reply, rx) = oneshot::channel();
        let mut payload = json!({"id":id,"tool":name,"arguments":args,"principal":p.to_link(),"adopt":p.permitted("shards_note_adopt")});
        if name == "shards_note_adopt"
            || (name == "shards_asset_attach" && !split_attachment(name, args))
        {
            let hash = crate::keys::hash(
                &json!([agent.id, agent.name, reference, name, args]).to_string(),
            );
            payload["operation_id"] = hash.chars().take(32).collect::<String>().into();
            payload["reconcile"] = mutation.as_ref().is_some_and(|m| m.reconcile).into();
        }
        let attachment = if split_attachment(name, args) {
            payload["tool"] = "shards_internal_asset_reserve".into();
            payload["arguments"] = json!({"asset_id":args["asset_id"],"operation_id":reference});
            if mutation.as_ref().is_some_and(|m| m.reconcile) {
                payload["arguments"]["reconcile"] = true.into();
            }
            Some(Attachment::Reserving {
                principal: Box::new(p.clone()),
                args: args.clone(),
            })
        } else {
            None
        };
        link.job = Some(Job {
            attachment,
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
        if link.job.as_ref().is_some_and(|j| j.id == id) {
            if let Some(job) = link.job.take() {
                return job.interrupted();
            }
        }
        unknown(&reference)
    }

    pub(crate) fn revoke(&self, id: &str) {
        let mut link = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let owner = link.owner.as_ref().is_some_and(|(key, _, _)| key == id);
        if owner {
            link.owner = None;
        }
        if owner || link.job.as_ref().is_some_and(|job| job.agent.id == id) {
            if let Some(job) = link.job.take() {
                job.abandon();
            }
        }
    }

    pub(crate) fn close(&self) {
        let mut link = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        link.owner = None;
        if let Some(job) = link.job.take() {
            job.abandon();
        }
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
        if current.is_none() {
            if let Some(job) = link.job.take() {
                job.abandon();
            }
        }
        link.owner = Some((device.id.clone(), lease, Instant::now()));
        let Some(j) = link.job.as_mut() else {
            return idle(poll);
        };
        // A dropped MCP connection cancels queued work. An already started local write
        // can still report its verdict, but a reservation alone cannot start a parent write.
        if j.since.elapsed() >= TTL
            || (j.reply.is_closed()
                && (poll
                    || !j.started
                    || matches!(j.attachment, Some(Attachment::Reserving { .. }))))
        {
            return idle(poll);
        }
        if !hub
            .confirms(vault, Kind::Agent, &j.token, &j.agent)
            .unwrap_or(false)
        {
            if let Some(job) = link.job.take() {
                job.abandon();
            }
            return Err(StatusCode::FORBIDDEN);
        }
        if poll {
            // Older devices might treat a read-only reconciliation as a fresh write.
            return Ok(
                if j.started
                    || (j.payload["reconcile"] == true && v["receipts"] != true)
                    || (j.payload["tool"] == "shards_asset_attach" && v["note_finalize"] != true)
                {
                    json!({})
                } else {
                    j.payload.clone()
                },
            );
        }
        if v["id"] != j.payload["id"] {
            return Err(StatusCode::CONFLICT);
        }
        if v["op"] == "start" && !j.started {
            j.start(vault)?;
            if j.payload["tool"] == "shards_asset_attach" {
                return Ok(json!({"ok":true,"note_finalize":true}));
            }
        } else if v["op"] == "note_finalize"
            && j.started
            && j.payload["tool"] == "shards_asset_attach"
            && !j.reply.is_closed()
        {
            // Device lease and both grants were just confirmed under the vault lock.
            return Ok(json!({"ok":true}));
        } else if v["op"] == "admit_item"
            && j.started
            && j.payload["tool"] == "shards_note_adopt"
            && j.payload["reconcile"] != true
        {
            let m = j.mutation.as_ref().ok_or(StatusCode::CONFLICT)?;
            let index = v["index"].as_u64().ok_or(StatusCode::CONFLICT)?;
            let count = m
                .adopted(vault.key_table(), &j.agent)
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
                .unwrap_or(0);
            if j.reply.is_closed()
                || index != count as u64 + 1
                || index
                    > j.payload["arguments"]["paths"]
                        .as_array()
                        .map_or(0, Vec::len) as u64
            {
                return Err(StatusCode::CONFLICT);
            }
        } else if v["op"] == "adopted"
            && j.started
            && j.payload["tool"] == "shards_note_adopt"
            && j.payload["reconcile"] != true
        {
            let m = j.mutation.as_ref().ok_or(StatusCode::CONFLICT)?;
            let count = v["committed_count"].as_u64().ok_or(StatusCode::CONFLICT)?;
            let paths = j.payload["arguments"]["paths"]
                .as_array()
                .ok_or(StatusCode::CONFLICT)?;
            if count == 0 || count > paths.len() as u64 {
                return Err(StatusCode::CONFLICT);
            }
            // Only persist the length of the contiguous confirmed prefix, never paths or IDs.
            let rows = vault.key_table().execute(
                "INSERT INTO adoption_progress(agent,actor,reference,committed)
                 SELECT ?1,?2,?3,?4 WHERE ?4 = 1 + COALESCE(
                    (SELECT committed FROM adoption_progress WHERE agent=?1 AND actor=?2 AND reference=?3),0)
                 ON CONFLICT(agent,actor,reference) DO UPDATE SET committed=excluded.committed",
                (&j.agent.id, &j.agent.name, &m.reference, count as i64)
            ).map_err(|_|StatusCode::INTERNAL_SERVER_ERROR)?;
            if rows != 1 {
                return Err(StatusCode::CONFLICT);
            }
        } else if v["op"] == "complete" && v["result"]["content"].is_array() {
            let result = j.complete(vault, v["result"].clone())?;
            if let (Some(job), Some(result)) = (link.job.take_if(|_| result.is_some()), result) {
                let _ = job.reply.send(result);
            }
        } else {
            return Err(StatusCode::CONFLICT);
        }
        Ok(json!({"ok":true}))
    }
}

fn idle(poll: bool) -> Result<Value, StatusCode> {
    if poll {
        Ok(json!({}))
    } else {
        Err(StatusCode::CONFLICT)
    }
}

impl Job {
    fn start(&mut self, vault: &Vault) -> Result<(), StatusCode> {
        if let Some(m) = self
            .mutation
            .as_ref()
            .filter(|m| !m.reconcile && !matches!(self.attachment, Some(Attachment::Finalizing)))
        {
            let status = if self.attachment.is_some() {
                RESERVE_STARTED
            } else {
                "outcome_unknown"
            };
            vault
                .key_table()
                .execute(
                    "INSERT INTO forward_verdicts(agent,actor,reference,digest,status)
                     VALUES (?1,?2,?3,?4,?5)",
                    (
                        &self.agent.id,
                        &self.agent.name,
                        &m.reference,
                        &m.digest,
                        status,
                    ),
                )
                .map_err(|_| StatusCode::CONFLICT)?;
        }
        self.started = true;
        Ok(())
    }

    fn complete(
        &mut self,
        vault: &mut Vault,
        mut result: Value,
    ) -> Result<Option<Value>, StatusCode> {
        if !self.started {
            return Ok(Some(self.interrupted()));
        }
        let Some(m) = self.mutation.as_ref() else {
            return Ok(Some(result));
        };
        if m.reconcile && self.attachment.is_none() {
            if result["isError"] == true {
                return Ok(Some(result));
            }
            if self.payload["tool"] == "shards_note_adopt" {
                let content = &result["structuredContent"];
                let count = content["committed"]
                    .as_array()
                    .ok_or(StatusCode::CONFLICT)?
                    .len();
                let total = self.payload["arguments"]["paths"]
                    .as_array()
                    .ok_or(StatusCode::CONFLICT)?
                    .len();
                if count > total
                    || content["committed_count"] != count
                    || content["partial"] != (count < total)
                {
                    return Err(StatusCode::CONFLICT);
                }
                let changed=vault.key_table().execute("INSERT INTO adoption_progress(agent,actor,reference,committed) VALUES (?1,?2,?3,?4)
                    ON CONFLICT(agent,actor,reference) DO UPDATE SET committed=excluded.committed WHERE committed<=excluded.committed",
                    (&self.agent.id,&self.agent.name,&m.reference,count as i64)).map_err(|_|StatusCode::INTERNAL_SERVER_ERROR)?;
                if changed != 1 {
                    return Err(StatusCode::CONFLICT);
                }
            }
        }
        match &self.attachment {
            Some(Attachment::Reserving { principal, args }) if result["isError"] != true => {
                match commit_parent(
                    vault,
                    m,
                    &self.agent,
                    principal,
                    args,
                    &result["structuredContent"],
                ) {
                    Ok(args) => {
                        self.attachment = Some(Attachment::Finalizing);
                        self.payload["id"] = hex(&random::<16>()).into();
                        self.payload["tool"] = "shards_internal_asset_finalize".into();
                        self.payload["arguments"] = args;
                        self.started = false;
                        return Ok(None);
                    }
                    // The durable phase controls recovery even if the commit acknowledgement was lost.
                    Err(error) => result = error,
                }
            }
            Some(Attachment::Reserving { .. }) if m.reconcile => {
                if m.status(vault.key_table(), &self.agent)
                    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
                    .as_deref()
                    == Some(PARENT_COMMITTED)
                {
                    result = partial_attach(&m.reference);
                }
            }
            Some(Attachment::Finalizing)
                if result["isError"] == true || result["structuredContent"]["linked"] != true =>
            {
                result = partial_attach(&m.reference);
            }
            _ => {
                let status = if result["isError"] == true {
                    "reported_error"
                } else if result["structuredContent"]["partial"] == true {
                    "partial"
                } else {
                    "completed"
                };
                m.set_status(vault.key_table(), &self.agent, status)
                    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            }
        }
        result["_meta"] = json!({"shards/requestId":m.reference});
        Ok(Some(result))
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
    local_recovery: bool,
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
        let local_recovery = name == "shards_note_adopt"
            || (name == "shards_asset_attach"
                && args["target"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("n-")));
        let reconcile = match meta.get("shards/reconcile") {
            None => false,
            Some(Value::Bool(true))
                if (local_recovery || split_attachment(name, args)) && !lookup =>
            {
                true
            }
            _ => {
                return Err(shards::ShardsError::validation(
                    "reconciliation requires a pending attachment or adoption",
                ))
            }
        };
        let digest = crate::keys::hash(&json!([name, args]).to_string());
        Ok(Self {
            reference,
            digest,
            lookup,
            reconcile,
            local_recovery,
        })
    }

    fn status(&self, conn: &Connection, agent: &Grant) -> rusqlite::Result<Option<String>> {
        conn.query_row(
            "SELECT status FROM forward_verdicts WHERE agent=?1 AND actor=?2 AND reference=?3 AND digest=?4",
            (&agent.id, &agent.name, &self.reference, &self.digest),
            |row| row.get(0),
        )
        .optional()
    }

    pub(crate) fn set_status(
        &self,
        conn: &Connection,
        agent: &Grant,
        status: &str,
    ) -> rusqlite::Result<()> {
        let rows = conn.execute(
            "UPDATE forward_verdicts SET status=?1 WHERE agent=?2 AND actor=?3 AND reference=?4 AND digest=?5",
            (status, &agent.id, &agent.name, &self.reference, &self.digest),
        )?;
        if rows != 1 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }

    fn adopted(&self, conn: &Connection, agent: &Grant) -> rusqlite::Result<Option<i64>> {
        conn.query_row(
            "SELECT committed FROM adoption_progress WHERE agent=?1 AND actor=?2 AND reference=?3",
            (&agent.id, &agent.name, &self.reference),
            |row| row.get::<_, i64>(0),
        )
        .optional()
    }

    pub fn known(&self, vault: &Vault, agent: &Grant) -> Result<Option<Value>, WriteError> {
        let conn = vault.conn()?;
        if let Some(status) = self.status(conn, agent)? {
            if self.reconcile
                && (matches!(status.as_str(), RESERVE_STARTED | PARENT_COMMITTED)
                    || (self.local_recovery
                        && matches!(
                            status.as_str(),
                            "outcome_unknown" | "partial" | "reported_error"
                        )))
            {
                return Ok(None);
            }
            let mut payload = json!({"request_id":self.reference,"outcome":status});
            if let Some(count) = self.adopted(conn, agent)? {
                payload["committed_count"] = count.into();
            }
            return Ok(Some(if self.lookup {
                errors::success(&payload, false)
            } else {
                errors::failure_envelope(
                    &json!({"kind":"already_dispatched","message":"Inspect the outcome before taking another action.","request_id":self.reference,"outcome":status}),
                )
            }));
        }
        if !self.lookup && !self.reconcile {
            let used = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM forward_verdicts WHERE agent=?1 AND actor=?2 AND reference=?3)",
                (&agent.id, &agent.name, &self.reference),
                |row| row.get::<_, bool>(0),
            )?;
            if !used {
                return Ok(None);
            }
        }
        Err(shards::ShardsError::validation("request ID unavailable for this operation").into())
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

fn commit_parent(
    vault: &mut Vault,
    mutation: &Mutation,
    agent: &Grant,
    principal: &Principal,
    args: &Value,
    reservation: &Value,
) -> Result<Value, Value> {
    if args["asset_id"] != reservation["asset_id"] || reservation["revision"].is_null() {
        return Err(errors::failure_envelope(
            &json!({"kind":"invalid_reservation","message":"The linked asset could not be verified."}),
        ));
    }
    let finalize_args = json!({
        "asset_id": args["asset_id"],
        "target": args["target"],
        "section": args["section"],
        "operation_id": mutation.reference,
        "blob": reservation["blob"],
        "revision": reservation["revision"]
    });
    let mut parent_args = finalize_args.clone();
    let phase = mutation
        .status(vault.key_table(), agent)
        .map_err(|_| unknown(&mutation.reference))?;
    if phase.as_deref() == Some(PARENT_COMMITTED) {
        parent_args["verify_only"] = true.into();
    }
    vault
        .write(
            |cfg| shards::domain::assets::attach_parent(cfg, principal, &parent_args),
            Some(Box::new(|records, _| {
                records.record_forward_phase(mutation, agent, PARENT_COMMITTED)
            })),
        )
        .map_err(|error| match error {
            WriteError::Core(_) => errors::failure_envelope(&json!({
                "kind":"attachment_refused","message":"The requested parent could not be updated."
            })),
            _ => unknown(&mutation.reference),
        })?;
    Ok(finalize_args)
}
