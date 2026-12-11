---
type: tech
applies: "**"
updated: 2026-12-10
---

# tech-core: Performance

## Performance

Measure local CLI startup, a first call that starts the daemon, and a call to a running daemon
separately. The [performance budgets](../architecture/tech-performance-budgets.md) own the
targets and measurement conditions. The existing `tests/foundation_cli.rs` minimum-of-ten
warm-filesystem check is a CLI regression check. It cannot certify a cold daemon start or the
latency of a large vault.

Inside the daemon, task readiness for a list is computed once through `deps::readiness_all`.
Lists still scan Markdown, so include fixture size and limits when measuring UI or CLI calls.
Measure external-file change to visible UI update end to end.

Parent: [Section index](README.md).
