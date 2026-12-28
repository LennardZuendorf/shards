#![forbid(unsafe_code)]

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use shards_server::env::Env;
use shards_server::http;
use shards_server::hub::Hub;
use shards_server::vault::new_epoch;
use tokio::net::TcpListener;
use tokio::signal::unix::{signal, SignalKind};

const USAGE: &str = "usage: shards-server [serve | health | new-epoch]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = match args.as_slice() {
        [] => "serve",
        [command] if ["serve", "health", "new-epoch"].contains(&command.as_str()) => command,
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let env = match Env::read(|name| std::env::var(name).ok()) {
        Ok(env) => env,
        Err(error) => return fail(error),
    };
    match command {
        "serve" => serve(env),
        "health" => health(env.port),
        _ => accept_volume(&env),
    }
}

fn fail(error: impl std::fmt::Display) -> ExitCode {
    eprintln!("shards-server: {error}");
    ExitCode::FAILURE
}

fn serve(env: Env) -> ExitCode {
    if env.admin_secret_unusable {
        eprintln!(
            "shards-server: ADMIN_SECRET is not 32 to 512 letters, digits and symbols without \
             spaces; the admin routes answer 503"
        );
    }
    let port = env.port;
    let hub = match Hub::open(env, Arc::new(|_| Ok(()))) {
        Ok(hub) => hub,
        Err(error) => return fail(error),
    };
    let served = tokio::runtime::Runtime::new().and_then(|runtime| {
        runtime.block_on(async {
            let mut terminate = signal(SignalKind::terminate())?;
            let mut interrupt = signal(SignalKind::interrupt())?;
            let listener = TcpListener::bind(("0.0.0.0", port)).await?;
            http::serve(hub, listener, async move {
                tokio::select! {
                    _ = terminate.recv() => {}
                    _ = interrupt.recv() => {}
                }
            })
            .await
        })
    });
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => fail(error),
    }
}

/// The container's health check: exit 0 when the running server answers 200.
fn health(port: u16) -> ExitCode {
    let config = ureq::Agent::config_builder()
        // The environment's proxy must not see a loopback call.
        .proxy(None)
        .timeout_global(Some(Duration::from_secs(5)))
        .build();
    let url = format!("http://127.0.0.1:{port}/health");
    match ureq::Agent::new_with_config(config).get(&url).call() {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => fail(error),
    }
}

fn accept_volume(env: &Env) -> ExitCode {
    match new_epoch(&env.data) {
        Ok(()) => {
            println!("shards-server: accepted the volume as it is, in a new epoch");
            ExitCode::SUCCESS
        }
        Err(error) => fail(error),
    }
}
