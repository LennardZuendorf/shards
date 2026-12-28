#![forbid(unsafe_code)]

use std::process::ExitCode;

use shards_server::env::Env;
use shards_server::vault::new_epoch;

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
        Err(error) => {
            eprintln!("shards-server: {error}");
            return ExitCode::FAILURE;
        }
    };
    if command != "new-epoch" {
        eprintln!("shards-server: {command} is not built yet");
        return ExitCode::FAILURE;
    }
    match new_epoch(&env.data) {
        Ok(()) => {
            println!("shards-server: accepted the volume as it is, in a new epoch");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("shards-server: {error}");
            ExitCode::FAILURE
        }
    }
}
