---
name: audit
description: Audit a repository for marked shortcuts and read-only complexity candidates without changing files.
---

Start with `alean debt --age` for the shortcut ledger. For candidates, inspect `alean rw . --hotspots`, `--clones`, `--dead-code`, and `--quality-panel`, then read each candidate in its source before reporting it.

Never run `--quality-baseline` or `--quality-ack`; they write files. `unknown` or unavailable evidence is not none, and `floor` is a lower bound. Report only evidence you checked. Change nothing.
