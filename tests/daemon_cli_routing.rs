mod common;

use common::VaultFixture;

#[test]
fn unavailable_daemon_refuses_human_and_quiet_vault_writes() {
    for flags in [&[][..], &["--quiet"][..], &["--json"][..]] {
        let fx = VaultFixture::new();
        fx.cmd()
            .args(flags)
            .args(["task", "new", "must never be written"])
            .env("SHARDS_CORE", "auto")
            .env("SHARDS_CORE_BIN", fx.dir.path().join("missing-daemon"))
            .assert()
            .failure();
        assert_eq!(std::fs::read_dir(&fx.vault).unwrap().count(), 0);
    }
}

#[test]
fn dashboard_fetches_a_structured_frame_without_opening_a_terminal() {
    use clap::Parser;
    use shards::cli::{daemon_request::Invocation, globals::GlobalOpts, Cli};
    use shards::{config::load_config, ctx::Ctx};

    let fx = VaultFixture::new();
    let mut ctx = Ctx::new(GlobalOpts::default());
    let command = Cli::parse_from(["shards", "dashboard"]).command.unwrap();
    let request = Invocation::prepare(&mut ctx, command).unwrap();
    let json = serde_json::to_value(&request).unwrap();
    let request: Invocation = serde_json::from_value(json).unwrap();
    let cfg = load_config(Some(&fx.config), Some(&fx.vault)).unwrap();
    let reply = request.execute(cfg, fx.config.clone()).unwrap();
    assert!(reply["value"]["tasks"]["ready"].is_array());
    assert!(reply["value"]["health"]["notes_native"].is_number());
    assert_eq!(reply["stdout"], "");
}

#[test]
fn human_task_lists_return_data_for_client_side_table_layout() {
    use clap::Parser;
    use shards::cli::{daemon_request::Invocation, globals::GlobalOpts, Cli};
    use shards::{config::load_config, ctx::Ctx};
    let fx = VaultFixture::new();
    let mut ctx = Ctx::new(GlobalOpts::default());
    let command = Cli::parse_from(["shards", "task", "list"]).command.unwrap();
    let cfg = load_config(Some(&fx.config), Some(&fx.vault)).unwrap();
    let reply = Invocation::prepare(&mut ctx, command)
        .unwrap()
        .execute(cfg, fx.config.clone())
        .unwrap();
    assert_eq!(reply["value"]["presentation"][0]["kind"], "table");
    assert_eq!(reply["value"]["presentation"][0]["total"], 0);
    assert!(reply["value"]["presentation"][0]["entries"].is_array());
    assert_eq!(reply["stdout"], "");
}

#[test]
fn escaped_file_body_larger_than_the_json_budget_reaches_the_daemon_intact() {
    let fx = VaultFixture::new();
    let path = fx.dir.path().join("input.md");
    let text = "\u{1}".repeat(3 * 1024 * 1024);
    std::fs::write(&path, &text).unwrap();
    let result = fx
        .cmd()
        .args(["note", "new", "transferred", "--quiet", "--file"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let id = String::from_utf8(result.stdout).unwrap();
    let persisted = fx.read(&format!("notes/{}.md", id.trim()));
    assert!(persisted.ends_with(&format!("{text}\n")));
    let human = fx
        .cmd()
        .args(["note", "get", id.trim(), "--full"])
        .output()
        .unwrap();
    assert!(
        human.status.success(),
        "{}",
        String::from_utf8_lossy(&human.stderr)
    );
    assert!(String::from_utf8(human.stdout).unwrap().contains(&text));
    let machine = fx
        .cmd()
        .args(["--json", "note", "get", id.trim(), "--full"])
        .output()
        .unwrap();
    assert!(
        machine.status.success(),
        "{}",
        String::from_utf8_lossy(&machine.stderr)
    );
    let entry: serde_json::Value = serde_json::from_slice(&machine.stdout).unwrap();
    assert!(entry["body"].as_str().unwrap().trim_end_matches('\n') == text);
}

#[test]
fn full_detail_transfers_one_body_and_metadata_only_transfers_none() {
    use clap::Parser;
    use shards::cli::{daemon_request::Invocation, globals::GlobalOpts, Cli};
    use shards::{config::load_config, ctx::Ctx};
    let fx = VaultFixture::new();
    let body = "unique-body-marker".repeat(40);
    let cfg = load_config(Some(&fx.config), Some(&fx.vault)).unwrap();
    let note = shards::domain::notes::create(
        &cfg,
        "detail",
        shards::domain::notes::NewNote {
            note_type: "note".into(),
            tags: Vec::new(),
            owner: None,
            body: body.clone(),
        },
    )
    .unwrap();
    for flag in [Some("--full"), Some("--meta-only"), None] {
        let mut ctx = Ctx::new(GlobalOpts::default());
        let command = Cli::parse_from(
            ["shards", "note", "get", note.id.as_str()]
                .into_iter()
                .chain(flag),
        )
        .command
        .unwrap();
        let reply = Invocation::prepare(&mut ctx, command)
            .unwrap()
            .execute(cfg.clone(), fx.config.clone())
            .unwrap();
        let frame = &reply["value"]["presentation"][0];
        assert_eq!(frame["kind"], "detail");
        assert_eq!(frame["format"], "note");
        let body_copies = frame.to_string().matches(&body).count();
        assert_eq!(body_copies, usize::from(flag == Some("--full")));
        assert!(frame.get("text").is_none());
        let transported = frame["value"]["body"].as_str();
        match flag {
            Some("--meta-only") => assert!(transported.is_none()),
            None => assert_eq!(
                transported.unwrap().chars().count(),
                shards::text::PREVIEW_CHARS
            ),
            _ => {}
        }
    }
}
