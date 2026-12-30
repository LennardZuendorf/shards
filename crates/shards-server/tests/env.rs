#![allow(clippy::unwrap_used)]

use std::path::PathBuf;

use shards_server::env::Env;

const SECRET: &str = "0123456789abcdef0123456789abcdef";

fn read(vars: &[(&str, &str)]) -> Result<Env, String> {
    Env::read(|name| {
        vars.iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.to_string())
    })
}

#[test]
fn defaults_apply_when_nothing_is_set() {
    let env = read(&[]).unwrap();
    assert_eq!(env.port, 8080);
    assert_eq!(env.data, PathBuf::from("/data"));
    assert_eq!(env.max_vault_bytes, 1024 * 1024 * 1024);
    assert_eq!(env.todoist_url, "https://api.todoist.com");
    assert_eq!(env.admin_secret, None);
    assert_eq!(env.todoist_token, None);
}

#[test]
fn set_variables_replace_the_defaults() {
    let env = read(&[
        ("PORT", "0"),
        ("SHARDS_DATA_DIR", "/srv/hub"),
        ("SHARDS_MAX_VAULT_MB", "2"),
        ("ADMIN_SECRET", SECRET),
        ("TODOIST_TOKEN", "token"),
    ])
    .unwrap();
    assert_eq!(env.port, 0);
    assert_eq!(env.data, PathBuf::from("/srv/hub"));
    assert_eq!(env.max_vault_bytes, 2 * 1024 * 1024);
    assert_eq!(env.admin_secret.as_deref(), Some(SECRET));
    assert_eq!(env.todoist_token.as_deref(), Some("token"));
}

#[test]
fn a_number_that_does_not_parse_is_an_error_that_names_the_variable() {
    for (name, value) in [
        ("PORT", "70000"),
        ("SHARDS_MAX_VAULT_MB", "1GB"),
        ("SHARDS_MAX_VAULT_MB", "18446744073709551615"),
    ] {
        let error = read(&[(name, value)]).err().unwrap();
        assert!(error.contains(name), "{value}: {error}");
    }
}

#[test]
fn secret_files_are_read_without_the_trailing_newline() {
    let dir = tempfile::tempdir().unwrap();
    let admin = dir.path().join("admin");
    let token = dir.path().join("token");
    std::fs::write(&admin, format!("{SECRET}\r\n")).unwrap();
    std::fs::write(&token, "token\n").unwrap();
    let env = read(&[
        ("ADMIN_SECRET_FILE", admin.to_str().unwrap()),
        ("TODOIST_TOKEN_FILE", token.to_str().unwrap()),
    ])
    .unwrap();
    assert_eq!(env.admin_secret.as_deref(), Some(SECRET));
    assert_eq!(env.todoist_token.as_deref(), Some("token"));
}

#[test]
fn an_unreadable_secret_file_is_an_error_that_names_the_variable() {
    let error = read(&[("TODOIST_TOKEN_FILE", "/nonexistent/token")])
        .err()
        .unwrap();
    assert!(error.contains("TODOIST_TOKEN_FILE"), "{error}");
}

#[test]
fn both_forms_of_one_variable_is_an_error_that_names_both() {
    for name in ["ADMIN_SECRET", "TODOIST_TOKEN"] {
        let file = format!("{name}_FILE");
        let error = read(&[(name, SECRET), (&file, "/run/secrets/x")])
            .err()
            .unwrap();
        assert!(error.contains(&format!("{name} and {file}")), "{error}");
    }
}

#[test]
fn an_admin_secret_that_is_too_weak_or_malformed_is_dropped() {
    let short = "a".repeat(31);
    let long = "a".repeat(513);
    let spaced = format!("{SECRET} x");
    let accented = format!("{SECRET}é");
    for bad in [&short, &long, &spaced, &accented] {
        assert_eq!(read(&[("ADMIN_SECRET", bad)]).unwrap().admin_secret, None);
    }
    let longest = "~".repeat(512);
    let env = read(&[("ADMIN_SECRET", &longest)]).unwrap();
    assert_eq!(env.admin_secret, Some(longest));
}

#[test]
fn the_todoist_url_override_accepts_loopback_only() {
    for bad in [
        "http://example.com",
        "https://example.com",
        "http://127.0.0.1@example.com",
        "127.0.0.1:9",
    ] {
        let error = read(&[("TODOIST_URL", bad)]).err().unwrap();
        assert!(error.contains("TODOIST_URL"), "{bad}: {error}");
    }
    let env = read(&[("TODOIST_URL", "http://127.0.0.1:9")]).unwrap();
    assert_eq!(env.todoist_url, "http://127.0.0.1:9");
}

#[test]
fn the_todoist_url_override_is_used_without_spaces_or_a_trailing_slash() {
    let env = read(&[("TODOIST_URL", " http://127.0.0.1:9/ \n")]).unwrap();
    assert_eq!(env.todoist_url, "http://127.0.0.1:9");
}

#[test]
fn an_unusable_admin_secret_is_flagged_and_dropped() {
    let env = read(&[("ADMIN_SECRET", "short")]).unwrap();
    assert_eq!(env.admin_secret, None);
    assert!(env.admin_secret_unusable);
    for usable in [&[("ADMIN_SECRET", SECRET)][..], &[]] {
        assert!(!read(usable).unwrap().admin_secret_unusable);
    }
}

#[test]
fn credential_key_requires_32_hex_encoded_bytes_without_echoing_input() {
    let variable = "SHARDS_TODOIST_CREDENTIAL_KEY";
    let valid = "aB".repeat(32);
    assert_eq!(
        read(&[(variable, &valid)]).unwrap().todoist_credential_key,
        Some([0xab; 32])
    );
    for bad in ["invalid-key-with-private-text".to_string(), "xy".repeat(32)] {
        let error = read(&[(variable, &bad)]).err().unwrap();
        assert!(error.contains(variable));
        assert!(!error.contains(&bad));
    }
}
