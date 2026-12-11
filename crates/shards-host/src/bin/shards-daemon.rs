//! Installed vault service. The development host shares this implementation.

#![forbid(unsafe_code)]

#[path = "shards-host.rs"]
mod host;

fn main() {
    host::main();
}
