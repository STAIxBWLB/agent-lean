---
name: audit
description: Audit a repository for marked shortcuts and read-only complexity candidates without changing files.
---

Start with `alean debt --age` for the shortcut ledger. Run `alean clones .` for duplicate functions, or `alean clones test` for a test directory. Check both bodies before recommending a shared helper. For other candidates, inspect `alean rw . --hotspots`, `--dead-code`, and `--quality-panel`, then read each candidate in its source before reporting it. The `alean rw` lines need the optional engine: if it is missing, pass what it prints (the install command, or why an installed engine would not be used) to the person, do not run the command, and say which views are missing.

Never run `--quality-baseline` or `--quality-ack`; they write files. `unknown` or unavailable evidence is not none, and `floor` is a lower bound. Report only evidence you checked, one line per finding: tag, `path:line`, what to remove, and its replacement. Keep findings to simplification. Change nothing.
