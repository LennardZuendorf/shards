//! One HTTP exchange with Todoist: the only part of the client that differs by target.
//! Retries, status codes, pagination and error text stay in `client.rs`.

#[cfg(not(target_family = "wasm"))]
mod native;
#[cfg(not(target_family = "wasm"))]
pub(super) use native::Transport;

#[cfg(target_family = "wasm")]
mod paused;
#[cfg(target_family = "wasm")]
pub(super) use paused::Transport;
