//! The server's own environment names no acting identity. This file has one test, because it
//! sets an environment variable.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use shards_server::vault::Vault;

#[test]
fn the_server_environment_gives_no_acting_identity() {
    std::env::set_var("SHARDS_AGENT", "someone-from-the-shell");
    let data = tempfile::tempdir().unwrap();
    let vault = Vault::open(data.path(), 1 << 30, Arc::new(|_| Ok(()))).unwrap();
    assert_eq!(vault.config().unwrap().agent(), None);
}
