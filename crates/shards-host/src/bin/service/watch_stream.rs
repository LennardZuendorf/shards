//! Forward one maintenance subscription over the daemon's existing filesystem observer.
use super::{busy_response, request_refusal, AppState};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{json, Value};
use shards::cli::globals::GlobalOpts;
use shards::cli::out;
use shards::cli::watch::Maintenance;
use shards::cli::WatchArgs;
use shards::ctx::Ctx;
use shards::error::{Result, ShardsError};
use std::convert::Infallible;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};
use tokio_stream::wrappers::ReceiverStream;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    args: WatchArgs,
    quiet: bool,
}

pub(super) async fn subscribe(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<Request>,
) -> Response {
    if let Some(refusal) = request_refusal(&headers, &st.core) {
        return refusal;
    }
    if headers.contains_key(super::MCP_PROFILE_HEADER)
        || headers
            .get("x-shards-surface")
            .and_then(|h| h.to_str().ok())
            != Some("cli")
    {
        return super::envelope(
            axum::http::StatusCode::FORBIDDEN,
            "forbidden",
            2,
            "watch requires a local CLI connection".into(),
        );
    }
    if let Some(response) = st.core.observer_refusal() {
        return response;
    }
    let Some(lease) = st.core.lease() else {
        return busy_response();
    };
    let changes = st.tx.subscribe();
    let (output, frames) = mpsc::channel(16);
    tokio::task::spawn_blocking(move || {
        let _lease = lease;
        if let Err(e) = serve(st, request, changes, &output) {
            let _ =
                output.blocking_send(json!({"error": out::error_envelope(&e), "code": e.code()}));
        }
    });
    let stream = ReceiverStream::new(frames)
        .map(|value| Ok::<_, Infallible>(Event::default().data(value.to_string())));
    Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(1)))
        .into_response()
}

fn serve(
    st: AppState,
    request: Request,
    mut changes: broadcast::Receiver<shards_host::VaultChange>,
    output: &mpsc::Sender<Value>,
) -> Result<()> {
    if request.args.once {
        return Err(ShardsError::validation(
            "use the one-shot watch command for --once",
        ));
    }
    let mut session = {
        let _active = st
            .core
            .try_enter()
            .ok_or_else(|| ShardsError::CoreUnavailable("daemon is stopping".into()))?;
        let _gate = st
            .core
            .maintenance_gate
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let config_path = st.host.config_path();
        let cfg = st.host.admitted_config()?;
        let ctx = Ctx::with_config(
            GlobalOpts {
                json: request.args.json,
                quiet: request.quiet,
                config: Some(config_path),
                ..Default::default()
            },
            cfg,
            false,
        );
        captured(output, || Maintenance::start(ctx, request.args))?
    };
    let runtime = tokio::runtime::Handle::current();
    loop {
        let changed = runtime.block_on(async {
            tokio::select! {
                biased;
                () = output.closed() => None,
                updated = changes.recv() => match updated {
                    Ok(batch) => Some(Some(batch.paths)),
                    Err(broadcast::error::RecvError::Lagged(_)) => Some(None),
                    Err(broadcast::error::RecvError::Closed) => None,
                },
                () = tokio::time::sleep(session.wake_after()) => Some(Some(Vec::new())),
            }
        });
        let Some(changed) = changed else {
            return Ok(());
        };
        let Some(_active) = st.core.try_enter() else {
            return Ok(());
        };
        let cfg = st.host.admitted_config()?;
        captured(output, || session.advance(cfg, changed))?;
    }
}

fn captured<T>(output: &mpsc::Sender<Value>, action: impl FnOnce() -> Result<T>) -> Result<T> {
    let (result, printed) = out::capture(action);
    if !printed.stdout.is_empty() || !printed.stderr.is_empty() {
        output
            .blocking_send(json!({"stdout": printed.stdout, "stderr": printed.stderr}))
            .map_err(|_| ShardsError::CoreUnavailable("watch client disconnected".into()))?;
    }
    result
}
