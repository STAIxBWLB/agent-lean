---
name: audit
description: Audit a repository for marked shortcuts and read-only complexity candidates without changing files.
---

Start with `alean debt --age` for the shortcut ledger. For candidates, inspect `alean rw . --hotspots`, `--clones`, `--dead-code`, and `--quality-panel`, then read each candidate in its source before reporting it. The `alean rw` lines need the optional engine: if it is missing, pass the printed install command to the person, do not run it, and say which views are missing.

Never run `--quality-baseline` or `--quality-ack`; they write files. `unknown` or unavailable evidence is not none, and `floor` is a lower bound. Report only evidence you checked, one line per finding: tag, `path:line`, what to remove, and its replacement. Keep findings to simplification. Change nothing.
