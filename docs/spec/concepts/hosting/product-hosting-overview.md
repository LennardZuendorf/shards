---
type: concept
updated: 2026-12-10
---

# product-hosting: Overview

# Hosted service — Product

Personal Sync and Team are paid, hosted services run by one EU-based owner. Charging for them
creates duties that the local product never had: availability, backups, data protection law,
security response and billing. This document states those duties as gates. **Sync GA (feature
18) and the paid launch do not happen until every requirement here holds.** Prices are in
[product-roadmap.md](../roadmap/README.md) § Pricing. Feature 18b (billing) and the sync and
remote-mcp features implement what is stated here.

For live vault access, the future `shards-server` forwards authorized MCP operations to
the vault’s `shards-daemon`. An offline vault machine makes that route unavailable. The sync
service’s replica, backups and availability commitments apply to the separately delivered
paid sync product. Local use needs neither a subscription nor a running remote service.

Parent: [Section index](README.md).
