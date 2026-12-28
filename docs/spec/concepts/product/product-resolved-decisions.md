---
type: concept
updated: 2026-12-28
---

# product: Resolved decisions

## Resolved decisions

The full dated log is in [product-roadmap.md](../roadmap/README.md) § Decision log.

- **Shards pivot (2026-10-15).** mesh becomes Shards (D1–D6). The owner chose `shards` as the
  binary name against the research advice.
- **Delegation (2026-10-15).** `owner` is the accountable assignee and `claimed_by` is the
  delegate. Session states on the wire: `queued`, `working`, `needs_input`, `error`, `done`.
- **Remote identity (2026-10-15, D4 refinement).** Actor arguments (`claimer`, release `owner`,
  author `owner`, write `agent`) must equal the token actor. The assignee `owner` on task create
  and update may name any active workspace member. A refusal is tool error `identity_mismatch`.
- **Local runtime (2026-12-10).** One `shards-daemon` per vault serves UI, CLI and MCP through the Rust core. This supersedes the September single-binary execution model and preserves its five spaces. The future remote service is `shards-server`. See the [local daemon design](../../tech/architecture/tech-resident-core-design.md).

- **Remote hub (2026-12-28).** A self-hosted Docker container running the native `shards-server`. See [hosted hub](../../decisions/hosted-hub.md).

- **Private remote direction (2026-10-28).** Specify a Vercel-hosted TypeScript MCP process with
  built-in private Tailscale access, local Rust execution, and separate actor/space grants.
  No UI on Vercel. The owner approved code-first implementation on 2026-10-30. Deployment
  remains conditional on the real feasibility test and separate approval.

Parent: [Section index](README.md).
