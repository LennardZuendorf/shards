---
type: tech
applies: "**"
updated: 2026-12-10
---

# Daemon upgrades and API compatibility

## What can run together

Each local distribution ships clients and a daemon from one Shards release. Separate installations can be upgraded at different times. Before vault work, authenticate the endpoint and verify the vault, configuration binding, integer daemon protocol and Shards release major. Equal protocol and major permit different minor and patch versions in either direction. The MCP adapter negotiates its public MCP protocol separately.

Within one daemon protocol, preserve operation identifiers, accepted inputs, defaults, result and error meanings, exit codes and mutation effects. New operations, optional inputs with the original default, and optional output fields are additive. Readers ignore unknown optional output fields. Removing or renaming an operation, requiring a new input, or changing the meaning of an existing field or error requires a new protocol integer. A new client gates use of an additive input or behavior just as it gates use of a new operation. The receiver validates requested inputs against its admitted schema before dispatch. An unsupported input fails the request even when the underlying operation exists. Silently dropping it could execute a different mutation.

## Discovering operations

After handshake and caller admission, `GET /api/capabilities` returns JSON with a `capabilities` array of stable string identifiers. An existing tool uses its wire name, for example `{"capabilities":["shards_task_list"]}` for a caller with only that operation available. Internal CLI operations and optional behaviors have distinct documented identifiers. Clients ignore unfamiliar identifiers and require a positive match for each optional feature they use.

The daemon derives the list from implemented operations, the selected vault and the admitted surface, actor, tool profile and current grants. Desktop-only identifiers require an admitted UI session. Public MCP `tools/list` is the intersection of the adapter's own supported schemas and the operations available to its admitted MCP caller. The adapter exposes only supported optional inputs. The health endpoint carries no operation inventory.

Discovery describes availability at the time of the request. Dispatch checks authorization and support again, including object-level rules. Scope a cached result to the connection, daemon instance and admitted context. Discard it on reconnect, vault or profile change, and refresh after a configuration or grant change or a refusal. A stale list never authorizes a call.

If a capability is absent, keep shared operations working. The UI disables the affected action, the CLI explains the unavailable feature before dispatch, and MCP omits it from discovery. An unavailable response need not reveal whether the feature exists for another caller.

The first supported shared-daemon release includes discovery. Assign a new protocol integer at that boundary if the predecessor uses the same integer without this required route. An older host that predates the contract follows the [legacy migration](tech-resident-core-lifecycle/binding-contract.md#transition-from-the-existing-host). A missing or malformed discovery response from a peer claiming support is a protocol error. Authentication and transport failures retain their own errors. Clients never guess capabilities from semver or trial writes.

## Replacing the running daemon

An installer replaces the on-disk binaries while the existing process retains the vault lock and serves its sessions. Compatible clients attach to it. Its normal idle exit permits the next demand-start to use the daemon packaged with the launching client. When installations differ, starting explicitly with the upgraded installation selects its daemon once the previous owner has exited.

A protocol or Shards-major mismatch refuses vault work before dispatch with HTTP 409, both release and protocol versions, and a recovery action. A client never takes over a live owner's lock, kills it or retries a write to fix skew. An operator can close active work and run `shards daemon stop`, then `shards daemon start` from the intended installation. Keep local authenticated status and graceful stop compatible across the transition, or give the operator a documented way to obtain and verify matching management tooling after the previous package has been replaced. Check vault and owner identity for either path. A busy stop preserves admitted work.

On reconnect, renegotiate and rediscover. A lost reply to a dispatched mutation yields `outcome_unknown`; reconcile by reading the record, or resume the same admitted job by its existing handle. An upgrade never turns an uncertain result into a second submission.

See the [API](tech-resident-core-api.md), [handshake](tech-resident-core-lifecycle/spawn.md) and [mixed-version release tests](../../flows/delivery/plan-daemon-upgrade-acceptance.md).
