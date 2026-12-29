---
type: concept
updated: 2026-12-28
---

# product: Design principles

## Design principles

1. **Files are the product.** In any storage debate, the readable, editable Markdown file wins.
2. **Lead with the to-do app.** It feels like Todoist on day one; agents extend it (research: market §9).
3. **Humans are accountable, agents act.** Linear's assignee and delegate split (research: market §3a).
4. **Local is complete; the server adds reach.** The server adds devices, cloud agents and people.
5. **Three first-class surfaces.** UI, CLI and local MCP send vault operations to one local daemon. Remote MCP uses the [hub](../../decisions/hosted-hub.md). Each surface presents committed data subject to the caller’s permissions.
6. **Removal stays scoped.** The UI and operator CLI expose destructive actions. Local MCP’s memory-curation exception is defined in [R3](product-requirements-2.md). Remote MCP keeps its own allowlist.
7. **Surface growth is earned.** New fields, verbs and tools need a spec change and owner sign-off.
8. **Agents are free; the compute is yours.** No per-agent price and no resold model compute.

Parent: [Section index](README.md).
