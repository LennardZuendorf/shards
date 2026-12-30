#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod todoist;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use shards_server::env::Env;
use shards_server::http::{serve_with, Limits};
use shards_server::hub::{Grant, Hub, Kind, Lookup};
use shards_server::vault::{Faults, Point};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

pub const SECRET: &str = "0123456789abcdef0123456789abcdef";
/// The only key the test lookup knows, for both kinds.
pub const KEY: &str = "shards_known";

pub struct TestHub {
    pub addr: SocketAddr,
    pub hub: Arc<Hub>,
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<std::io::Result<()>>,
    _data: tempfile::TempDir,
}

pub struct Options {
    pub faults: Faults,
    pub limits: Limits,
    pub secret: Option<&'static str>,
    /// Look keys up in the database, as `serve` does, instead of the test lookup.
    pub real_keys: bool,
    pub max_vault_bytes: Option<u64>,
    /// `TODOIST_URL` and `TODOIST_TOKEN`.
    pub todoist: (Option<String>, Option<&'static str>),
    pub todoist_credential_key: Option<[u8; 32]>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            faults: Arc::new(|_| Ok(())),
            limits: Limits::default(),
            secret: Some(SECRET),
            real_keys: false,
            max_vault_bytes: None,
            todoist: (None, None),
            todoist_credential_key: None,
        }
    }
}

fn lookup() -> Lookup {
    Arc::new(|_, _: Kind, key| {
        Ok((key == KEY).then(|| Grant {
            id: "k1".into(),
            name: "tester".into(),
            scopes: vec!["tasks:write".into()],
            profile: shards::mcp::ToolProfile::All,
        }))
    })
}

impl TestHub {
    pub async fn start() -> TestHub {
        TestHub::start_with(Options::default()).await
    }

    pub async fn start_with(options: Options) -> TestHub {
        TestHub::start_in(tempfile::tempdir().unwrap(), options).await
    }

    /// Stop, then serve the same data directory again.
    pub async fn restart(mut self, options: Options) -> TestHub {
        self.stop().await;
        let TestHub { hub, _data, .. } = self;
        drop(hub);
        TestHub::start_in(_data, options).await
    }

    async fn start_in(data: tempfile::TempDir, options: Options) -> TestHub {
        let path = data.path().to_str().unwrap().to_string();
        let mut env = Env::read(|name| match name {
            "SHARDS_DATA_DIR" => Some(path.clone()),
            "PORT" => Some("0".into()),
            _ => None,
        })
        .unwrap();
        env.admin_secret = options.secret.map(String::from);
        if let Some(bytes) = options.max_vault_bytes {
            env.max_vault_bytes = bytes;
        }
        let (url, token) = options.todoist;
        env.todoist_url = url.unwrap_or(env.todoist_url);
        env.todoist_token = token.map(String::from);
        env.todoist_credential_key = options.todoist_credential_key;
        let hub = if options.real_keys {
            Hub::open(env, options.faults)
        } else {
            Hub::open_with(env, options.faults, lookup())
        }
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(serve_with(
            hub.clone(),
            listener,
            async move {
                let _ = stopped.await;
            },
            options.limits,
        ));
        TestHub {
            addr,
            hub,
            stop: Some(stop),
            task,
            _data: data,
        }
    }

    pub fn database(&self) -> PathBuf {
        self._data.path().join("hub.sqlite")
    }

    /// Ask the server to stop and wait until `serve` returns.
    pub async fn stop(&mut self) {
        // Once: a test may stop the hub and then restart it.
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
            (&mut self.task).await.unwrap().unwrap();
        }
    }

    pub async fn connect(&self) -> TcpStream {
        TcpStream::connect(self.addr).await.unwrap()
    }

    /// Send only what is given, then read one response.
    pub async fn send(&self, bytes: &[u8]) -> Reply {
        let mut stream = self.connect().await;
        stream.write_all(bytes).await.unwrap();
        read_reply(&mut stream).await
    }

    pub async fn request(
        &self,
        method: &str,
        path: &str,
        bearer: Option<&str>,
        body: &[u8],
    ) -> Reply {
        let mut bytes = head(
            method,
            path,
            bearer,
            &format!("content-length: {}\r\n", body.len()),
        );
        bytes.extend_from_slice(body);
        self.send(&bytes).await
    }
}

pub fn head(method: &str, path: &str, bearer: Option<&str>, more: &str) -> Vec<u8> {
    let auth = bearer.map_or(String::new(), |b| format!("authorization: Bearer {b}\r\n"));
    format!("{method} {path} HTTP/1.1\r\nhost: hub\r\n{auth}{more}\r\n").into_bytes()
}

#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub headers: String,
    pub body: String,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }
}

pub async fn read_reply(stream: &mut TcpStream) -> Reply {
    let read = async {
        let mut got = Vec::new();
        let mut chunk = [0; 4096];
        loop {
            let text = String::from_utf8_lossy(&got).into_owned();
            if let Some((headers, body)) = text.split_once("\r\n\r\n") {
                let status = headers.split(' ').nth(1).unwrap().parse().unwrap();
                let reply = Reply {
                    status,
                    headers: headers.to_string(),
                    body: body.to_string(),
                };
                let length: usize = reply
                    .header("content-length")
                    .unwrap_or("0")
                    .parse()
                    .unwrap();
                if reply.body.len() >= length {
                    return reply;
                }
            }
            let n = stream.read(&mut chunk).await.unwrap();
            assert!(n > 0, "closed without a response: {text:?}");
            got.extend_from_slice(&chunk[..n]);
        }
    };
    tokio::time::timeout(Duration::from_secs(5), read)
        .await
        .expect("no response in 5 s")
}

/// A response with its body as bytes, because it may be gzipped.
pub struct Raw {
    pub reply: Reply,
    pub bytes: Vec<u8>,
}

pub fn text(raw: &Raw) -> String {
    String::from_utf8_lossy(&raw.bytes).into_owned()
}

pub fn parsed(raw: &Raw) -> Value {
    serde_json::from_slice(&raw.bytes).unwrap_or_else(|_| panic!("not JSON: {}", text(raw)))
}

pub fn message(
    method: &str,
    path: &str,
    host: &str,
    key: &str,
    more: &str,
    body: &[u8],
) -> Vec<u8> {
    let mut bytes = format!(
        "{method} {path} HTTP/1.1\r\nhost: {host}\r\nauthorization: Bearer {key}\r\n\
         connection: close\r\ncontent-length: {}\r\n{more}\r\n",
        body.len()
    )
    .into_bytes();
    bytes.extend_from_slice(body);
    bytes
}

fn dechunk(mut rest: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    loop {
        let end = rest.windows(2).position(|w| w == b"\r\n").unwrap();
        let size = std::str::from_utf8(&rest[..end]).unwrap();
        let size = usize::from_str_radix(size.trim(), 16).unwrap();
        if size == 0 {
            return body;
        }
        body.extend_from_slice(&rest[end + 2..end + 2 + size]);
        rest = &rest[end + 2 + size + 2..];
    }
}

pub async fn exchange(hub: &TestHub, bytes: &[u8]) -> Raw {
    let mut stream = hub.connect().await;
    stream.write_all(bytes).await.unwrap();
    let mut got = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut got))
        .await
        .expect("no response in 10 s")
        .unwrap();
    let split = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let headers = String::from_utf8_lossy(&got[..split]).into_owned();
    let status = headers.split(' ').nth(1).unwrap().parse().unwrap();
    let reply = Reply {
        status,
        headers,
        body: String::new(),
    };
    let mut bytes = got[split + 4..].to_vec();
    if reply.header("transfer-encoding") == Some("chunked") {
        bytes = dechunk(&bytes);
    }
    Raw { reply, bytes }
}

impl std::ops::Deref for Raw {
    type Target = Reply;
    fn deref(&self) -> &Reply {
        &self.reply
    }
}

pub fn no_faults() -> Faults {
    Arc::new(|_| Ok(()))
}

/// Fails where `wanted` says while the switch is on.
pub fn fail_at(wanted: fn(&Point) -> bool) -> (Faults, Arc<AtomicBool>) {
    let on = Arc::new(AtomicBool::new(true));
    let switch = on.clone();
    let faults: Faults = Arc::new(move |point| {
        if switch.load(Ordering::SeqCst) && wanted(&point) {
            return Err(std::io::Error::other("injected"));
        }
        Ok(())
    });
    (faults, on)
}
