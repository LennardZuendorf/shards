---
type: flow
updated: 2026-12-25
---

# plan: Feature Sequence (3/3)

- **14, 15 and 16 are closed** (owner, 2026-12-25) without meeting their original done checks.
  What is left is tracked in [#274](https://github.com/LennardZuendorf/shards/issues/274), [#275](https://github.com/LennardZuendorf/shards/issues/275) and [#276](https://github.com/LennardZuendorf/shards/issues/276). Their feature folders stay as
  the contracts until each is wrapped up through the spec skill.
- **The sanctioned exception 17 ∥ 18.** Sync is the only revenue and must not wait for polish.
  The two do not share paths: 18 lives in `crates/shards-server` and the client module, and the
  app only gains a sync status badge, which 18 adds after 17's last UI unit lands.
- **18b** starts when 18 reaches beta (multi-device dogfood running). 18 is DONE only when 18b is
  DONE and every [product-hosting.md](../../concepts/hosting/README.md) commitment is met.
- **20** carries a business gate: paying Personal Sync subscribers at the KPI K9 threshold (server count), at any time, not only within K9's 90-day window.
- **Rows 17–23** get their own feature spec when tackled. app-polish's spec is written
  after the Now exit review, from the outcomes in [product-roadmap.md](../../concepts/roadmap/README.md) § Next.

---

- **16p** is independent of sync and public OAuth. The owner approved code-first implementation
  on 2026-10-30. 16p delivered S1 `call_with` and principal-aware `call_in` over one dispatcher;
  desktop may adopt the local wrapper independently of the platform gate. Serialize shared-file
  edits with 15/16 and reuse this implementation. Do not
  introduce cross-feature unit dependencies or duplicate the seam. A failed/unproven Vercel
  gate blocks 16p release, not local code or desktop, for a deployment decision.

Parent: [Section index](README.md).
