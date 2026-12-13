---
applyTo: "**/*.{ts,tsx,js,jsx}"
---

# VICUT instructions pointer

This repository is **VICUT V2**: a 100% native Rust video editor
(GPUI desktop app + Rust engine crates). The authoritative agent
instructions are:

- [`AGENTS.md`](../AGENTS.md) — engineering rules, zero-warning gate,
  GPUI compile hygiene, pre-push audit.
- [`docs/ARCHITECTURE_V2.md`](../docs/ARCHITECTURE_V2.md) — crate
  topology, contracts, and phase status.

Any legacy JavaScript/TypeScript guidance from the v0.x web app
(Ultracite/Biome style rules previously pasted here) is **superseded**
and must not be applied: there is no web frontend in the V2 product
path. If a `.ts`/`.js` file is touched at all (tooling only), keep the
change minimal, match the surrounding file's conventions, and defer to
`AGENTS.md` for anything Rust/desktop/CI related.

Do not introduce new JS/TS dependencies or frameworks.
