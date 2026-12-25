//! Durable storage primitives: atomic writes, locks, the sandbox and the walk.

pub mod atomic;
pub mod lock;
pub mod raw;
pub mod sandbox;
pub mod trash;
pub mod walk;
pub mod watch_lock;

pub use atomic::atomic_write;
pub use lock::{acquire, create_lock, entity_lock, hold, is_stale, touch, LockGuard};
pub use sandbox::{realpath, safe_resolve};
pub use walk::iter_md;
