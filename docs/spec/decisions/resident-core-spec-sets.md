---
type: decision
updated: 2026-12-10
---

# Resident core spec sets — one canonical set

The 2026-12-10 goal names the local process `shards-daemon` and the future hosted service `shards-server`. The current [daemon design](../tech/architecture/tech-resident-core-design.md) and its linked contracts govern the migration. The branch decisions below describe the earlier host prototype.

Two workers wrote a full spec set for the resident core from the same card (`t_f6a157fd`), each on
its own branch. One of them is the answer.

**Canonical: `tech-resident-core-*`.** The design note, the lifecycle folder and the transport, API,
consumers and network threat model notes under `tech/architecture/`. Full stop — it owns every
contract, and [the decision](../tech/architecture/tech-core-service-decision.md) points at it row by row.

**Not a second answer: `tech-core-service-*`.** The parallel draft. A reviewer approved it as
PR #172 (10/10 checks, round-2 execution lens) on branch `wt/t_f6a157fd`; it was closed unmerged
when PR #173 landed as `44eed50`. It is the precision source of the canonical set: the `--service`
binding trigger, the lock-loser semantics, the state-dir layout and the 2 s / 5 ms readiness budget
are carried into `tech-resident-core-*` clause by clause by the reconciliation. Read it as the
origin of that wording, never as an alternative contract; where the two differ, the canonical note
is the contract and code is corrected to it.

Two `tech-core-service-*` files stay, for a different job:

- [the decision](../tech/architecture/tech-core-service-decision.md) — the decision of record.
- [the spike](../tech/architecture/tech-core-service-spike.md) — the evidence behind it.

They are not a contract set; they carry no lifecycle, transport or API rules.

**Provenance, retained deliberately.** Do not delete branch `wt/t_f6a157fd` (tip `2412ac6`). It is
the record of the reviewer-approved sentences behind the `--service` trigger, the lock-loser
semantics, the state-dir layout and the readiness budget; deleting it deletes the only branch copy of
that wording. #172 stays closed — re-open nothing.

**Why it happened.** Two workers, one card, no shared contract: each wrote a complete set on its own
branch and neither saw the other. `tech-resident-core-lifecycle` did not name the bind trigger, so a
plain start and an opt-in start could both be defended and the disagreement reached code before
prose (card `t_b7032f16`). The resolution at the time was opt-in for the legacy host, as recorded in the
[binding contract](../tech/architecture/tech-resident-core-lifecycle/binding-contract.md), which
also fixes the state-dir layout.

For the next reader: `tech-core-service-*` material in history, the closed PR or an old branch is
provenance, not a candidate. Bring anything you need from it into the canonical notes.

Parent: [Tech hub](../tech.md).
