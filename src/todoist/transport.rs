//! One HTTP exchange with Todoist: the only part of the client that differs by target, and
//! the seam through which a caller supplies its own. Retries, status codes, pagination and error
//! text stay in `client.rs`.

#[cfg(not(target_family = "wasm"))]
mod native;
#[cfg(not(target_family = "wasm"))]
pub(super) use native::Transport;

#[cfg(target_family = "wasm")]
mod paused;
#[cfg(target_family = "wasm")]
pub(super) use paused::Transport;

/// The answer to one request.
pub struct ExchangeReply {
    pub status: u16,
    /// The `Retry-After` of the answer, in seconds.
    pub retry_after_secs: Option<u64>,
    /// `None` when the body was not read or could not be read.
    pub body: Option<String>,
}

/// One authorized HTTP exchange with Todoist. A path with a payload is a POST, else a GET.
/// An implementation owns the base URL and the token; an error is a redacted reason.
pub trait Exchange {
    fn exchange(
        &self,
        path: &str,
        payload: Option<&str>,
    ) -> std::result::Result<ExchangeReply, String>;

    /// How many times the client may send a request again after a 429.
    fn retries(&self) -> u32 {
        0
    }
}
