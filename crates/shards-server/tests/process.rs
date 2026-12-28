//! What the server sets up for its own process: panic output and the listening socket.

#![allow(clippy::unwrap_used, clippy::panic)]

use std::process::Command;

use tokio::net::TcpStream;

const CHILD: &str = "SHARDS_TEST_PANIC";

#[test]
fn a_panic_prints_its_place_and_not_its_message() {
    if std::env::var_os(CHILD).is_some() {
        shards_server::quiet_panics();
        panic!("task text: {}", "call the bank");
    }
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_panic_prints_its_place_and_not_its_message",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let printed = String::from_utf8_lossy(&output.stderr);
    assert!(
        printed.contains("shards-server: panicked at crates/shards-server/tests/process.rs:"),
        "{printed}"
    );
    assert!(!printed.contains("bank"), "{printed}");
}

#[tokio::test]
async fn the_hub_listens_on_every_address() {
    let listener = shards_server::http::listen(0).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    // Not every machine has IPv6.
    if listener.local_addr().unwrap().is_ipv6() {
        TcpStream::connect(("::1", port)).await.unwrap();
    }
}
