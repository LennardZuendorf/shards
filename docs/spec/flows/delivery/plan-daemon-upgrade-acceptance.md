---
type: flow
updated: 2026-12-27
---

# Daemon upgrade acceptance

This is a manual check and does not gate publication (owner, 2026-12-27). Run it on disposable vaults using installed binaries from versioned packages. Exercise the native UI on desktop targets and CLI and stdio MCP on tools-only targets. Verify artifact digests, executable versions, target, resolved paths and daemon identity. The [rollout](plan-resident-core-rollout.md) owns the local milestone. Run it when the daemon protocol, capabilities or replacement change.

## Select the versions

- For each candidate, select the preceding published daemon-bearing release for the applicable platform and release channel. Exercise a compatible minor or patch pair with matching binary major and wire protocol. If the preceding release crosses a compatibility boundary, record its real refusal and exercise a compatible pair separately. Record the version and capabilities actually present in each package.
- At the first release of each Shards-major/daemon-protocol pair, package a separately versioned baseline and candidate from that family when there is no compatible published predecessor. Retain both revisions and hashes and label the result bootstrap compatibility evidence. A pre-daemon package establishes absence or migration behavior only. Once a compatible published daemon exists, use its retained release bytes.
- Always exercise the actual candidate in both directions for common operations, replacement and restart. For the capability-skew cases use packages spanning a real additive operation, optional input and optional result field. These can be distinct pairs. When an unchanged-feature candidate shares all of its predecessor's features, run these cases separately using identified historical or bootstrap builds with the required difference. Label the coverage for each pair.

## Cases

| Installed actors | Required observation |
|---|---|
| Previous CLI → candidate daemon | Issue an existing read and mutation using both ordinary and JSON output. Domain result, exit status, identity and stored data match the previous contract. Trace the serving process so a legacy direct-disk fallback cannot pass. |
| Candidate client → previous daemon | The native UI on desktop targets, and installed CLI and MCP on tools-only targets, attach to the existing owner and complete a common read and write. Reconnect and verify the same owner serves the vault. |
| New operation across an additive release | Connect the newer client to the older daemon. The new action is unavailable with an explanation, while existing views and commands work. After starting the newer daemon and rediscovering, the authorized client can perform the action. |
| New fields on a shared operation | The newer MCP adapter omits the unsupported optional input from its tool schema against the old daemon. Supplying it directly via MCP or the CLI is refused before mutation. Omitting it preserves the old default. After upgrade, the authorized caller discovers the input and obtains its specified effect. The older CLI still handles the newer daemon's additional optional result field. |
| Already-running previous MCP session → previous daemon during package replacement | Begin a mutation with a unique, observable side effect. Hold it after admission, replace the installed executables through the supported upgrade path, and confirm the same daemon PID still owns the vault. Let the original call complete and observe exactly one effect and one reply. Repeat with a fresh marker, commit once and interrupt the reply. The client reports `outcome_unknown`; reconcile via a read and verify one effect and one dispatch after reconnect. |
| Deliberate restart | With the old owner still serving after replacement, an operator explicitly invokes `shards daemon stop`. Verify pending work is safely refused or drained and clients never kill the old owner automatically. Start from the upgraded installation and check a new daemon PID, same vault identity, candidate version, installed candidate executable identity and exactly one owner. Re-establish sessions and fetch live capabilities. |
| Authority after reconnect | Use a restricted MCP profile alongside the authorized client before and after restart. Discovery lists only the intersection of live daemon support and that caller’s grants/profile. An excluded operation remains undiscoverable and refused when invoked directly. A newly authorized capability appears only when the daemon supports it. |
| Incompatible peers | Vary protocol alone and binary major alone, using versioned negative-control builds if published incompatibles are unavailable. Each authenticates against the same intended vault and fails before vault dispatch with a version-specific diagnostic. The serving daemon survives and no write, second owner, automatic restart or direct-vault fallback occurs. |
| Recovery across an incompatible upgrade | Keep the old daemon running through replacement of its on-disk package. Follow the refusal's documented recovery using the installed client or verified management tooling obtainable by the operator. Test a busy authenticated stop and confirm that admitted work completes. Deliberately stop the old owner, start the candidate from its installed path, and verify one owner of the same vault. A candidate client must renegotiate, rediscover and complete a vault read. A test-only copy of the old executable cannot establish recovery. |

For every case, record artifact hashes, release or bootstrap provenance, negotiated versions, vault and process identities, observed output and side effects. Preserve evidence of the lost-reply boundary and denied dispatches without credentials. A mocked handshake, file manifest inspection or a pair built from the same feature set cannot establish live mixed-version feature behavior.

Parent: [Delivery index](README.md).
