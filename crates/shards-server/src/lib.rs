//! The single-owner Shards hub.
#![forbid(unsafe_code)]

mod admin;
pub(crate) mod bridge;
pub mod db;
pub mod env;
pub mod http;
pub mod hub;
pub mod keys;
mod mcp;
mod sync;
pub mod todoist;
pub mod vault;

/// Say only where a panic happened: its message can quote a task.
pub fn quiet_panics() {
    std::panic::set_hook(Box::new(|info| match info.location() {
        Some(at) => eprintln!("shards-server: panicked at {}:{}", at.file(), at.line()),
        None => eprintln!("shards-server: panicked"),
    }));
}
