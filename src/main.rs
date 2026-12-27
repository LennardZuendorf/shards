//! The `shards` binary: parse, dispatch, map the error to an exit status. Nothing else.

use std::process::ExitCode;

use clap::Parser;

use shards::cli::globals::GlobalOpts;
use shards::cli::style::Caps;
use shards::cli::{self, Cli};
use shards::ctx::Ctx;

fn main() -> ExitCode {
    // A panic must never print a Rust backtrace on a user-facing path.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let outcome = std::panic::catch_unwind(run);
    std::panic::set_hook(previous);
    let code = match outcome {
        Ok(code) => code,
        Err(payload) => {
            let message = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unexpected failure".to_string());
            eprintln!("internal error: {message}");
            1
        }
    };
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

/// `-h`/`--help` with no subcommand named: the request is for the root help.
fn is_root_help_request() -> bool {
    use clap::CommandFactory;
    let root = Cli::command();
    let args: Vec<String> = std::env::args().skip(1).collect();
    args.iter().any(|a| a == "-h" || a == "--help")
        && !args.iter().any(|a| root.find_subcommand(a).is_some())
}

fn run() -> i32 {
    let parsed = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            let code = if e.use_stderr() { 2 } else { 0 };
            if e.kind() == clap::error::ErrorKind::DisplayHelp && is_root_help_request() {
                let style = Caps::detect().stdout(false, false);
                if style.enabled {
                    println!("{}", cli::root_help(&style).trim_end());
                    return code;
                }
            }
            let _ = e.print();
            return code;
        }
    };

    if parsed.version {
        println!("{}", shards::VERSION);
        return 0;
    }

    let globals = GlobalOpts {
        json: parsed.json,
        quiet: parsed.quiet,
        owner: parsed.owner,
        mine: parsed.mine,
        config: parsed.config,
        vault: parsed.vault,
    };
    let mut ctx = Ctx::new(globals);

    let Some(command) = parsed.command else {
        if let Some(text) = cli::home(&Caps::detect(), ctx.g.json, ctx.g.quiet) {
            println!("{}", text.trim_end());
            return 2;
        }
        return cli::help_to_stdout(&[], &ctx.style());
    };

    let code = match cli::forward::run(&mut ctx, command) {
        Ok(code) => code,
        Err(e) => {
            cli::out::render_error(&ctx, &e);
            e.code()
        }
    };
    // Last, so `--json` is settled: machine output keeps stderr for its error object.
    if let Some(cfg) = ctx.loaded_cfg().filter(|_| !ctx.g.json) {
        for warning in &cfg.tasks.member_warnings {
            eprintln!("shards: {warning}");
        }
    }
    code
}
