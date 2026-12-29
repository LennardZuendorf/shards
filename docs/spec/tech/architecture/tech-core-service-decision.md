---
type: tech
applies: "**"
updated: 2026-12-28
---

# Decision: one local daemon per vault

The UI, CLI and MCP are peers. Every Shards vault operation from these surfaces goes through
one local Rust process, `shards-daemon`, which calls the existing synchronous domain implementation.
`shards daemon` is the operator's lifecycle command family. The on-disk files remain authoritative.

| Decision | Contract |
|---|---|
| A local client starts or joins the daemon for its selected vault. Concurrent starts elect one serving process. | [Lifecycle](tech-resident-core-lifecycle/README.md) |
| The daemon serves after its launcher exits. It may be kept running explicitly. Otherwise it exits after 300 idle seconds. | [Idle and recovery](tech-resident-core-lifecycle/exit-and-recovery.md) |
| Native clients use the same-user socket. A guarded loopback transport supports browser development. | [Transport](tech-resident-core-transport.md) |
| Vault access requires the daemon. A missing binary, refused call or incompatible version produces an actionable error. | [Consumers](tech-resident-core-consumers.md) |
| Each caller retains its tool profile and authority at dispatch. Desktop-only tools and the local event stream stay local. | [API](tech-resident-core-api.md) |
| Hosted MCP terminates at the distinct `shards-server`, which runs the core on its own synced copy. It forwards nothing to the daemon. | [Hosted hub](../../decisions/hosted-hub.md) |

## Ownership

| Context | Responsibility |
|---|---|
| Vault domain | Five spaces, readiness, filters, frontmatter, entity locks and atomic writes belong to the existing Rust core, executed inside the daemon. |
| Retrieval and integrations | The daemon invokes retrieval and Todoist operations through the same domain. Indexes and receipts remain rebuildable or auxiliary. |
| UI, CLI and MCP | Rendering, terminal interaction and protocol negotiation belong to their respective clients. |
| Remote service | Authenticates callers. Its dispatcher enforces the verified principal, grants and visibility on each request. |

## Previous decisions

The [2026-12-02 spike](tech-core-service-spike.md) measured the original host. The 2026-12-05
resident-core proposal established demand-spawn, socket discovery and idle exit. Its linked-core
escape and optional service-binary packaging applied to the migration. The 2026-12-10 goal requires
the daemon for all surface vault access. The current `shards-host --service` implementation is the
starting point for the daemon. [Spec provenance](../../decisions/resident-core-spec-sets.md).
