//! The tty styling layer: no escape bytes on any machine, piped or opted-out path, and
//! coloured, padded output on a real pty (where `script(1)` exists).

mod common;

use common::VaultFixture;

fn seeded() -> VaultFixture {
    let fixture = VaultFixture::new();
    for title in ["alpha", "beta"] {
        fixture
            .cmd()
            .args(["task", "new", title])
            .assert()
            .success();
    }
    fixture
}

fn has_esc(bytes: &[u8]) -> bool {
    bytes.contains(&0x1b)
}

#[test]
fn piped_and_opted_out_runs_emit_no_escape_bytes() {
    let fixture = seeded();
    type Run<'a> = (Vec<&'a str>, Vec<(&'a str, &'a str)>);
    let runs: Vec<Run> = vec![
        (vec!["task", "list"], vec![]),
        (vec!["task", "list"], vec![("NO_COLOR", "1")]),
        (vec!["task", "list"], vec![("TERM", "dumb")]),
        (vec!["task", "list", "--json"], vec![]),
        (vec!["task", "list", "--quiet"], vec![]),
        (vec!["task", "get", "t-ZZZZ"], vec![]),
        (vec!["task", "get", "t-ZZZZ", "--json"], vec![]),
        (vec!["--help"], vec![]),
        (vec!["task", "--help"], vec![]),
        (vec![], vec![]),
        (vec!["task", "bogus"], vec![]),
    ];
    for (args, env) in runs {
        let mut cmd = fixture.std_cmd();
        cmd.args(&args).env("COLORTERM", "truecolor");
        for (k, v) in &env {
            cmd.env(k, v);
        }
        let out = cmd.output().expect("run shards");
        assert!(!has_esc(&out.stdout), "{args:?} {env:?} stdout");
        assert!(!has_esc(&out.stderr), "{args:?} {env:?} stderr");
    }
}

#[test]
fn piped_task_rows_stay_tab_separated() {
    let fixture = seeded();
    let out = fixture
        .cmd()
        .args(["task", "list"])
        .output()
        .expect("run shards");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.lines().all(|l| l.split('\t').count() >= 6), "{text}");
}

/// Run `shards` under a pty through `script(1)`; None when it is unavailable.
fn on_pty(fixture: &VaultFixture, args: &[&str], env: &[(&str, &str)]) -> Option<String> {
    pty_input(fixture, args, env, None)
}

fn pty_input(
    fixture: &VaultFixture,
    args: &[&str],
    env: &[(&str, &str)],
    input: Option<&[u8]>,
) -> Option<String> {
    let std = fixture.std_cmd();
    let mut parts = vec![std.get_program().to_string_lossy().to_string()];
    parts.extend(std.get_args().map(|a| a.to_string_lossy().to_string()));
    parts.extend(args.iter().map(|s| (*s).to_string()));
    let quoted: Vec<String> = parts
        .iter()
        .map(|p| format!("'{}'", p.replace('\'', "'\\''")))
        .collect();
    let mut cmd = std::process::Command::new("script");
    cmd.args(["-qec", &quoted.join(" "), "/dev/null"]);
    for (key, value) in std.get_envs() {
        match value {
            Some(v) => cmd.env(key, v),
            None => cmd.env_remove(key),
        };
    }
    cmd.env_remove("NO_COLOR").env("TERM", "xterm-256color");
    cmd.env_remove("COLORTERM");
    cmd.env_remove("LC_ALL").env_remove("LC_CTYPE");
    cmd.env("LANG", "en_US.UTF-8");
    for (k, v) in env {
        cmd.env(k, v);
    }
    use std::{io::Write, process::Stdio};
    let mut child = cmd
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    if let Some(text) = input {
        child.stdin.take()?.write_all(text).ok()?;
    }
    let out = child.wait_with_output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

#[test]
fn a_pty_gets_padded_dim_rows_and_a_footer() {
    let fixture = seeded();
    let Some(text) = on_pty(&fixture, &["task", "list"], &[]) else {
        eprintln!("skipped: script(1) unavailable");
        return;
    };
    if text.trim().is_empty() {
        eprintln!("skipped: no pty");
        return;
    }
    assert!(text.contains("\x1b[2mt-"), "ids are dim: {text:?}");
    assert!(text.contains("2 tasks · 0 claimed"), "footer: {text:?}");
    assert!(!text.contains('\t'), "padded, not tabbed: {text:?}");
    assert!(!text.contains("\x1b[4"), "no background: {text:?}");
    // The opt-outs still win on a pty.
    for (args, env) in [
        (vec!["task", "list", "--json"], vec![]),
        (vec!["task", "list", "--quiet"], vec![]),
        (vec!["task", "list"], vec![("NO_COLOR", "1")]),
        (vec!["task", "list"], vec![("TERM", "dumb")]),
    ] {
        let text = on_pty(&fixture, &args, &env).unwrap_or_default();
        assert!(!text.contains('\x1b'), "{args:?} {env:?}: {text:?}");
    }
}

#[test]
fn a_pty_error_has_a_carnelian_kind_and_a_dim_next_line() {
    let fixture = seeded();
    let Some(text) = on_pty(
        &fixture,
        &["task", "get", "t-ZZZZ"],
        &[("COLORTERM", "truecolor")],
    ) else {
        eprintln!("skipped: script(1) unavailable");
        return;
    };
    if text.trim().is_empty() {
        eprintln!("skipped: no pty");
        return;
    }
    assert!(text.contains("\x1b[38;2;217;95;45mnot_found"), "{text:?}");
    assert!(text.contains("\x1b[2mnext  "), "{text:?}");
    assert_eq!(text.trim_end().lines().count(), 2, "{text:?}");
}

#[test]
fn a_pty_root_help_has_the_header_and_groups() {
    let fixture = seeded();
    let Some(text) = on_pty(&fixture, &["--help"], &[]) else {
        eprintln!("skipped: script(1) unavailable");
        return;
    };
    if text.trim().is_empty() {
        eprintln!("skipped: no pty");
        return;
    }
    let plain: String = {
        let mut out = String::new();
        let mut skip = false;
        for c in text.chars() {
            match (skip, c) {
                (false, '\x1b') => skip = true,
                (true, 'm') => skip = false,
                (false, c) => out.push(c),
                _ => {}
            }
        }
        out.replace('\r', "")
    };
    assert!(
        plain.contains(&format!(
            "shards {}  Productivity for humans and agents, in Markdown you own.",
            env!("CARGO_PKG_VERSION")
        )),
        "{plain}"
    );
    for group in ["work", "recall", "hold", "connect", "set up"] {
        assert!(plain.contains(&format!("\n{group}\n")), "{group}: {plain}");
    }
}

#[test]
fn a_pty_shows_the_mark_on_arrival_only_and_never_to_a_machine() {
    let fixture = seeded();
    let Some(home) = on_pty(&fixture, &[], &[("COLORTERM", "truecolor")]) else {
        eprintln!("skipped: script(1) unavailable");
        return;
    };
    if home.trim().is_empty() {
        eprintln!("skipped: no pty");
        return;
    }
    assert!(home.contains("▟███▌\x1b[38;2;217;95;45m▐█▄"), "{home:?}");
    assert!(home.contains("next"), "{home:?}");

    let no_color = on_pty(&fixture, &[], &[("NO_COLOR", "1")]).unwrap_or_default();
    assert!(no_color.contains("▟███▌▐█▄"), "{no_color:?}");
    assert!(!no_color.contains('\x1b'), "{no_color:?}");

    for (args, env) in [
        (vec![], vec![("TERM", "dumb")]),
        (vec![], vec![("LANG", "C")]),
        (vec!["--json"], vec![]),
        (vec!["--quiet"], vec![]),
        (vec!["--version"], vec![]),
        (vec!["--help"], vec![]),
        (vec!["task", "list"], vec![]),
        (vec!["task", "get", "t-ZZZZ"], vec![]),
    ] {
        let text = on_pty(&fixture, &args, &env).unwrap_or_default();
        assert!(!text.contains('▟'), "{args:?} {env:?}: {text:?}");
    }

    let piped = fixture.cmd().env("LANG", "en_US.UTF-8").output().unwrap();
    assert_eq!(piped.status.code(), Some(2));
    assert!(!String::from_utf8_lossy(&piped.stdout).contains('▟'));
}

#[test]
fn the_first_init_at_a_terminal_draws_the_large_mark() {
    let fixture = VaultFixture::new();
    std::fs::remove_file(&fixture.config).expect("start with no config");
    let vault = fixture.vault.to_str().expect("utf-8 path").to_string();
    let args = ["init", "--path", vault.as_str(), "--force"];
    let Some(first) = on_pty(&fixture, &args, &[]) else {
        eprintln!("skipped: script(1) unavailable");
        return;
    };
    if first.trim().is_empty() {
        eprintln!("skipped: no pty");
        return;
    }
    assert!(first.contains("▟██████"), "{first:?}");
    assert!(first.contains("wrote config to"), "{first:?}");
    let again = on_pty(&fixture, &args, &[]).unwrap_or_default();
    assert!(!again.contains('▟'), "{again:?}");
    assert!(again.contains("wrote config to"), "{again:?}");
}

#[cfg(target_os = "linux")]
#[test]
fn interactive_delete_asks_the_client_for_the_resolved_task() {
    let f = VaultFixture::new();
    let output = f
        .cmd()
        .args(["task", "new", "prompt here", "--quiet"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let id = String::from_utf8(output.stdout).unwrap();
    let id = id.trim();
    let delete = ["task", "delete", id];
    for (answer, exists) in [(b"n\n", true), (b"y\n", false)] {
        let Some(text) = pty_input(&f, &delete, &[("SHARDS_TRASH", "vault")], Some(answer)) else {
            return;
        };
        assert!(text.contains(&format!("Delete {id}?")), "{text}");
        let got = f
            .cmd()
            .args(["task", "get", id, "--json"])
            .output()
            .unwrap();
        assert_eq!(got.status.success(), exists);
    }
}
