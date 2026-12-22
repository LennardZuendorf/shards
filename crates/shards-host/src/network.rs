//! The opt-in tailnet listener's pure rules (`tech-resident-core-network-threat-model.md`,
//! `tech-resident-core-transport.md` § Network and § Authentication): which address it may
//! bind, the persistent bearer token, the failure backoff, the per-token rate budget and the
//! caller-identity rule. The daemon's network guard applies them; nothing here serves.

use std::io::Read;
use std::net::IpAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::core_service;

/// What every start-up refusal of the network listener names.
pub const TAILNET_RULE: &str = "the network listener binds only loopback (127.0.0.0/8, ::1) or a \
Tailscale address (100.64.0.0/10, fd7a:115c:a1e0::/48), and only with a 0600 token file for \
this vault";

/// Tool arguments that name who a call acts as. Off loopback each must be absent or equal the
/// configured actor.
pub const IDENTITY_ARGS: [&str; 4] = ["owner", "claimed_by", "claimer", "agent"];

/// Authentication failures answered without delay before the backoff starts.
pub const FREE_FAILURES: u32 = 5;
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// Requests per second a token may sustain.
pub const RATE_PER_SEC: f64 = 60.0;
/// Requests a token may burst above its rate.
pub const RATE_BURST: f64 = 120.0;
/// How long a `tailscale` invocation may take before start-up gives up on it.
const TAILSCALE_WAIT: Duration = Duration::from_secs(5);

/// Whether `ip` is inside the Tailscale ranges, `100.64.0.0/10` or `fd7a:115c:a1e0::/48`.
pub fn tailnet_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            a == 100 && (64..128).contains(&b)
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0
        }
    }
}

/// The address `bind` names, or why it is refused. Loopback is always allowed; anything else
/// only inside the Tailscale ranges. `"tailscale"` asks `resolve` (normally
/// [`tailscale_ip4`]) and holds its answer to the same rule. A hostname, a wildcard, LAN or
/// public address is refused; nothing here ever widens or substitutes an address.
pub fn bind_address(
    bind: &str,
    resolve: impl FnOnce() -> Option<String>,
) -> Result<IpAddr, String> {
    let bind = bind.trim();
    if bind == "tailscale" {
        let Some(answer) = resolve() else {
            return Err(
                "bind = \"tailscale\" but `tailscale ip -4` printed no address (is Tailscale \
                 installed and up?)"
                    .to_string(),
            );
        };
        let first = answer.lines().map(str::trim).find(|l| !l.is_empty());
        return match first.and_then(|l| l.parse::<IpAddr>().ok()) {
            Some(ip) if tailnet_ip(ip) => Ok(ip),
            _ => Err(format!(
                "bind = \"tailscale\" but `tailscale ip -4` printed {:?}, not a Tailscale address",
                first.unwrap_or("")
            )),
        };
    }
    match bind.parse::<IpAddr>() {
        Ok(ip) if ip.is_loopback() || tailnet_ip(ip) => Ok(ip),
        Ok(ip) => Err(format!(
            "bind = \"{ip}\" is outside loopback and the Tailscale ranges"
        )),
        Err(_) => Err(format!(
            "bind = \"{bind}\" is not an address literal, and only \"tailscale\" is resolved"
        )),
    }
}

/// `tailscale <args>` on `$PATH`: its stdout on success, `None` when it is absent, fails or
/// does not finish within a few seconds.
pub fn tailscale(args: &[&str]) -> Option<String> {
    let mut child = Command::new("tailscale")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    // A reader thread, so a large `status --json` cannot fill the pipe and stall the wait.
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        stdout.read_to_string(&mut text).ok().map(|_| text)
    });
    let deadline = Instant::now() + TAILSCALE_WAIT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let text = reader.join().ok().flatten()?;
                return status.success().then_some(text);
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// `tailscale ip -4`.
pub fn tailscale_ip4() -> Option<String> {
    tailscale(&["ip", "-4"])
}

/// `Self.DNSName` from `tailscale status --json`, without its trailing dot.
pub fn tailscale_dns_name() -> Option<String> {
    let status: Value = serde_json::from_str(&tailscale(&["status", "--json"])?).ok()?;
    dns_name(&status)
}

fn dns_name(status: &Value) -> Option<String> {
    let name = status["Self"]["DNSName"].as_str()?.trim();
    let name = name.strip_suffix('.').unwrap_or(name);
    (!name.is_empty()).then(|| name.to_ascii_lowercase())
}

/// The `Host` values the network listener accepts on `port`: the loopback names, the bound
/// address and the tailnet DNS name with and without its trailing dot. All lowercase.
pub fn allowed_hosts(port: u16, bound: IpAddr, dns: Option<&str>) -> Vec<String> {
    let mut hosts = vec![
        format!("localhost:{port}"),
        format!("127.0.0.1:{port}"),
        format!("[::1]:{port}"),
        match bound {
            IpAddr::V4(v4) => format!("{v4}:{port}"),
            IpAddr::V6(v6) => format!("[{v6}]:{port}"),
        },
    ];
    if let Some(name) = dns {
        hosts.push(format!("{name}:{port}"));
        hosts.push(format!("{name}.:{port}"));
    }
    hosts.dedup();
    hosts
}

/// The persistent network bearer, `v1.<vault key>.<64 lowercase hex>`. Its `Debug` never
/// prints the value.
pub struct NetworkToken(String);

impl std::fmt::Debug for NetworkToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NetworkToken(<redacted>)")
    }
}

impl NetworkToken {
    /// Constant-time comparison against a presented token.
    pub fn matches(&self, given: &[u8]) -> bool {
        let expected = self.0.as_bytes();
        given.len() == expected.len()
            && given
                .iter()
                .zip(expected)
                .fold(0u8, |acc, (a, b)| acc | (a ^ b))
                == 0
    }
}

fn lower_hex(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Why `token` is not a well-formed token for the vault keyed `key`.
pub fn check_token(token: &str, key: &str) -> Result<(), &'static str> {
    let mut parts = token.split('.');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some("v1"), Some(k), Some(secret), None) if lower_hex(k, 16) && lower_hex(secret, 64) => {
            if k == key {
                Ok(())
            } else {
                Err("carries another vault's key")
            }
        }
        _ => Err("is malformed (expected v1.<vault key>.<64 lowercase hex>)"),
    }
}

/// Load the token at `path`, or mint it there when it is the default path and absent. An
/// `explicit` path must already exist. An existing file must be a regular 0600 file holding a
/// well-formed token for `key`; it is never rewritten or re-permissioned. Answers the token and
/// whether it was minted. No message carries the token.
pub fn load_token(path: &Path, explicit: bool, key: &str) -> Result<(NetworkToken, bool), String> {
    let shown = path.display();
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if explicit {
                return Err(format!(
                    "[core.network].token_file {shown} does not exist; create it (mode 0600, \
                     v1.{key}.<64 lowercase hex>) first"
                ));
            }
            let secret = crate::ui_session::secret()
                .map_err(|e| format!("cannot mint the network token {shown}: {e}"))?;
            let token = format!("v1.{key}.{secret}");
            core_service::write_private_atomic(path, token.as_bytes())
                .map_err(|e| format!("cannot write the network token {shown}: {e}"))?;
            Ok((NetworkToken(token), true))
        }
        Err(e) => Err(format!("cannot read the network token file {shown}: {e}")),
        Ok(meta) if !meta.is_file() => Err(format!(
            "the network token file {shown} is not a regular file"
        )),
        Ok(meta) => {
            let mode = meta.permissions().mode() & 0o777;
            if mode != 0o600 {
                return Err(format!(
                    "the network token file {shown} has mode {mode:04o}; it must be 0600"
                ));
            }
            let text = std::fs::read_to_string(path)
                .map_err(|e| format!("cannot read the network token file {shown}: {e}"))?;
            let token = text.trim();
            check_token(token, key)
                .map_err(|why| format!("the network token file {shown} {why}"))?;
            Ok((NetworkToken(token.to_owned()), false))
        }
    }
}

/// The process-local authentication failure counter. The first [`FREE_FAILURES`] failures
/// cost nothing; after that every attempt waits 1 s, doubling to 30 s. A success resets it.
#[derive(Debug, Default)]
pub struct Backoff {
    failures: u32,
}

impl Backoff {
    /// How long the next authentication attempt waits before it is answered.
    pub fn delay(&self) -> Duration {
        let Some(over) = self.failures.checked_sub(FREE_FAILURES) else {
            return Duration::ZERO;
        };
        Duration::from_secs(1u64 << over.min(5)).min(MAX_BACKOFF)
    }

    pub fn fail(&mut self) {
        self.failures = self.failures.saturating_add(1);
    }

    pub fn succeed(&mut self) {
        self.failures = 0;
    }
}

/// A token bucket: [`RATE_PER_SEC`] sustained, [`RATE_BURST`] at once.
#[derive(Debug)]
pub struct Bucket {
    tokens: f64,
    last: Instant,
}

impl Bucket {
    pub fn new(now: Instant) -> Bucket {
        Bucket {
            tokens: RATE_BURST,
            last: now,
        }
    }

    /// Spend one request at `now`; `false` when the budget is exhausted.
    pub fn take(&mut self, now: Instant) -> bool {
        let earned = now.saturating_duration_since(self.last).as_secs_f64() * RATE_PER_SEC;
        self.tokens = (self.tokens + earned).min(RATE_BURST);
        self.last = now;
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

/// The first identity argument in `args` that is present and not `actor`.
pub fn foreign_identity(args: &Value, actor: &str) -> Option<&'static str> {
    IDENTITY_ARGS.into_iter().find(|key| match args.get(key) {
        None | Some(Value::Null) => false,
        Some(Value::String(name)) => name != actor,
        Some(_) => true,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use serde_json::json;

    fn never() -> Option<String> {
        panic!("only bind = \"tailscale\" asks Tailscale")
    }

    #[test]
    fn loopback_and_the_tailscale_ranges_are_the_only_binds() {
        for ok in [
            "127.0.0.1",
            "127.1.2.3",
            "::1",
            "100.64.0.0",
            "100.107.131.85",
            "100.127.255.255",
            "fd7a:115c:a1e0::1",
            "fd7a:115c:a1e0:ffff::1",
            " 100.100.1.1 ",
        ] {
            assert!(bind_address(ok, never).is_ok(), "{ok}");
        }
        for refused in [
            "0.0.0.0",
            "::",
            "192.168.1.5",
            "10.0.0.1",
            "172.16.0.1",
            "8.8.8.8",
            "100.63.255.255",
            "100.128.0.1",
            "fd7a:115c:a1e1::1",
            "fd7a:115c::1",
            "::ffff:100.64.0.1",
            "::ffff:127.0.0.1",
            "localhost",
            "example.com",
            "remote.tail8e2a1e.ts.net",
            "[::1]",
            "127.0.0.1:7878",
            "",
        ] {
            assert!(bind_address(refused, never).is_err(), "{refused}");
        }
    }

    #[test]
    fn tailscale_resolves_the_first_address_and_holds_it_to_the_rule() {
        let ip = bind_address("tailscale", || Some("100.107.131.85\n".into())).unwrap();
        assert_eq!(ip.to_string(), "100.107.131.85");
        let ip = bind_address("tailscale", || Some("\n100.64.0.9\n100.64.0.10\n".into())).unwrap();
        assert_eq!(ip.to_string(), "100.64.0.9");
        for answer in [None, Some(String::new()), Some("192.168.1.5\n".into())] {
            let err = bind_address("tailscale", || answer.clone()).unwrap_err();
            assert!(err.contains("tailscale ip -4"), "{answer:?}: {err}");
        }
        // A loopback answer from Tailscale is not a tailnet address: never widen, never guess.
        assert!(bind_address("tailscale", || Some("127.0.0.1".into())).is_err());
    }

    #[test]
    fn the_dns_name_drops_its_trailing_dot() {
        let status = json!({"Self": {"DNSName": "Remote.tail8e2a1e.ts.net."}});
        assert_eq!(
            dns_name(&status).as_deref(),
            Some("remote.tail8e2a1e.ts.net")
        );
        assert_eq!(dns_name(&json!({"Self": {"DNSName": ""}})), None);
        assert_eq!(dns_name(&json!({})), None);
        let hosts = allowed_hosts(
            7878,
            "100.107.131.85".parse().unwrap(),
            Some("remote.tail8e2a1e.ts.net"),
        );
        for host in [
            "localhost:7878",
            "127.0.0.1:7878",
            "[::1]:7878",
            "100.107.131.85:7878",
            "remote.tail8e2a1e.ts.net:7878",
            "remote.tail8e2a1e.ts.net.:7878",
        ] {
            assert!(hosts.iter().any(|h| h == host), "{host} in {hosts:?}");
        }
        let v6 = allowed_hosts(1, "fd7a:115c:a1e0::1".parse().unwrap(), None);
        assert!(v6.iter().any(|h| h == "[fd7a:115c:a1e0::1]:1"), "{v6:?}");
    }

    #[test]
    fn a_token_names_its_vault_and_has_one_shape() {
        let key = "0123456789abcdef";
        let secret = "ab".repeat(32);
        assert_eq!(check_token(&format!("v1.{key}.{secret}"), key), Ok(()));
        assert_eq!(
            check_token(&format!("v1.fedcba9876543210.{secret}"), key),
            Err("carries another vault's key")
        );
        for bad in [
            String::new(),
            "not-a-token".into(),
            format!("v2.{key}.{secret}"),
            format!("v1.{key}.{}", secret.to_uppercase()),
            format!("v1.{key}.{secret}0"),
            format!("v1.{key}.{secret}.x"),
            format!("v1.{key}"),
        ] {
            assert!(check_token(&bad, key).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_default_token_is_minted_once_and_an_explicit_one_must_exist() {
        let dir = tempfile::tempdir().unwrap();
        let key = "0123456789abcdef";
        let path = dir.path().join("core.token");
        let explicit = load_token(&path, true, key).unwrap_err();
        assert!(explicit.contains("does not exist"), "{explicit}");
        assert!(!path.exists(), "an explicit path is never minted");

        let (minted, fresh) = load_token(&path, false, key).unwrap();
        assert!(fresh);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(minted.matches(text.as_bytes()));
        assert_eq!(check_token(&text, key), Ok(()));
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(
            !format!("{minted:?}").contains(&text),
            "Debug redacts the value"
        );

        let (again, fresh) = load_token(&path, false, key).unwrap();
        assert!(!fresh, "an existing token is reused");
        assert!(again.matches(text.as_bytes()));
        assert!(!again.matches(text.to_uppercase().as_bytes()));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            text,
            "never rewritten"
        );

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let wide = load_token(&path, false, key).unwrap_err();
        assert!(wide.contains("0644") && wide.contains("0600"), "{wide}");
        assert!(!wide.contains(&text), "{wide}");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o644,
            "never re-permissioned"
        );

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let foreign = load_token(&path, false, "fedcba9876543210").unwrap_err();
        assert!(foreign.contains("another vault"), "{foreign}");

        let link = dir.path().join("link.token");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(load_token(&link, true, key)
            .unwrap_err()
            .contains("regular file"));
    }

    #[test]
    fn the_backoff_starts_after_five_failures_and_caps_at_thirty_seconds() {
        let mut backoff = Backoff::default();
        let mut delays = Vec::new();
        for _ in 0..12 {
            delays.push(backoff.delay().as_secs());
            backoff.fail();
        }
        assert_eq!(delays, [0, 0, 0, 0, 0, 1, 2, 4, 8, 16, 30, 30]);
        backoff.succeed();
        assert_eq!(backoff.delay(), Duration::ZERO);
    }

    #[test]
    fn the_bucket_bursts_then_refills_at_its_rate() {
        let start = Instant::now();
        let mut bucket = Bucket::new(start);
        assert_eq!((0..120).filter(|_| bucket.take(start)).count(), 120);
        assert!(!bucket.take(start), "the burst is spent");
        assert!(
            bucket.take(start + Duration::from_millis(20)),
            "one request per 1/60 s"
        );
        assert!(!bucket.take(start + Duration::from_millis(20)));
        let later = start + Duration::from_secs(10);
        assert_eq!((0..200).filter(|_| bucket.take(later)).count(), 120);
    }

    #[test]
    fn identity_arguments_must_be_absent_or_the_actor() {
        assert_eq!(foreign_identity(&json!({}), "lennard"), None);
        assert_eq!(
            foreign_identity(&json!({"owner": "lennard"}), "lennard"),
            None
        );
        assert_eq!(foreign_identity(&json!({"owner": null}), "lennard"), None);
        assert_eq!(foreign_identity(&json!({"title": "x"}), "lennard"), None);
        for (args, key) in [
            (json!({"owner": "mallory"}), "owner"),
            (json!({"claimed_by": "mallory"}), "claimed_by"),
            (json!({"claimer": "mallory"}), "claimer"),
            (json!({"agent": "mallory"}), "agent"),
            (json!({"owner": ["lennard"]}), "owner"),
            (json!({"owner": "Lennard"}), "owner"),
        ] {
            assert_eq!(foreign_identity(&args, "lennard"), Some(key), "{args}");
        }
    }
}
