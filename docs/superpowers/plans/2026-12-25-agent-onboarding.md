# Agent onboarding implementation plan

**Spec:** [design](../specs/2026-12-25-agent-onboarding-design.md)

Branch `claude/agent-onboarding`. No pull request, no merge.

| # | Task | Files | Check |
|---|---|---|---|
| 1 | `shards install`: detect agents, select, generate the local plugin, register it, roster, `--agents`, `--dry-run`, `--undo` | `src/cli/install*`, `tests/install_cli.rs` | tests with fake `claude` and `codex` on `PATH` |
| 2 | `shards install --local [DIR]`: instruction block, `CLAUDE.md` import, undo | same | create, rerun, existing text, broken markers, symlink, undo |
| 3 | Source plugin runs `shards-mcp`; add `.codex-plugin/plugin.json`; hooks move to `guard/`; packager composes the guarded build | `plugins/shards/**`, `scripts/**`, `tests/bundle.rs` | bundle and packager tests |
| 4 | Usage triggers in both skills and `src/mcp/instructions.rs`; #276 text; stale lines | skills, `src/mcp/instructions.rs`, tests | `bundle`, `mcp_cli` tests |
| 5 | README, CLI and MCP references, spec note, sign-off line in `AGENTS.md` | docs | `vibe-spec validate` |
| 6 | Real hosts: install, second run, undo on isolated `claude` and `codex` profiles; agent session claims unprompted | none | recorded output |
| 7 | `task check`, independent review, fixes, push | all | green checks, review verdict |
