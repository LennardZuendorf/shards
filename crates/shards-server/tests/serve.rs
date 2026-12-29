//! The binary: its warning, its `health` command and its exit on SIGTERM.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::net::SocketAddr;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use rustix::fs::{flock, FlockOperation};
use rustix::process::{kill_process, Pid, Signal};

fn server(args: &[&str], data: &Path, port: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_shards-server"));
    command
        .args(args)
        .env_clear()
        .env("SHARDS_DATA_DIR", data)
        .env("PORT", port)
        // `health` must not send its loopback request through a proxy.
        .env("HTTP_PROXY", "http://127.0.0.1:9")
        .env("http_proxy", "http://127.0.0.1:9");
    command
}

#[test]
fn serve_warns_about_an_unusable_secret_answers_health_and_stops_on_sigterm() {
    let data = tempfile::tempdir().unwrap();
    let mut child = server(&["serve"], data.path(), "0")
        .env("ADMIN_SECRET", "tooshort-value")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    // `[::]:PORT`, or `0.0.0.0:PORT` on a machine without IPv6.
    let port = line
        .trim()
        .strip_prefix("shards-server listening on ")
        .and_then(|address| address.parse::<SocketAddr>().ok())
        .unwrap_or_else(|| panic!("unexpected first line: {line:?}"))
        .port()
        .to_string();

    let health = server(&["health"], data.path(), &port).status().unwrap();
    assert_eq!(health.code(), Some(0));

    kill_process(Pid::from_child(&child), Signal::TERM).unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(0));
    let mut errors = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut errors)
        .unwrap();
    assert!(errors.contains("ADMIN_SECRET"), "{errors}");
    assert!(!errors.contains("tooshort-value"), "{errors}");

    let health = server(&["health"], data.path(), &port).status().unwrap();
    assert_eq!(health.code(), Some(1));
}

#[test]
fn sigterm_while_the_start_waits_for_the_data_folder_stops_cleanly() {
    let data = tempfile::tempdir().unwrap();
    let held = File::create(data.path().join("hub.lock")).unwrap();
    flock(&held, FlockOperation::LockExclusive).unwrap();
    let mut child = server(&["serve"], data.path(), "0").spawn().unwrap();
    // Nothing is printed while the start waits, so give the process time to get there.
    thread::sleep(Duration::from_secs(1));

    kill_process(Pid::from_child(&child), Signal::TERM).unwrap();

    // Without a handler the signal kills the process; as PID 1 of a container it is ignored.
    assert_eq!(child.wait().unwrap().code(), Some(0));
}
