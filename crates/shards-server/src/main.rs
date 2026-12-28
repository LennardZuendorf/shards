#![forbid(unsafe_code)]

use std::process::ExitCode;

use shards_server::env::Env;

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
    if let Err(error) = Env::read(|name| std::env::var(name).ok()) {
        eprintln!("shards-server: {error}");
        return ExitCode::FAILURE;
    }
    eprintln!("shards-server: {command} is not built yet");
    ExitCode::FAILURE
}
