---
name: review
description: Review one diff for removable complexity using read-only facts and concise, tagged findings.
---

Review only code that need not exist. For a committed range, use `alean delta A..B`; add `--quality` when its quality report is needed and the optional engine is installed. For uncommitted work, read `git diff`. Inspect the source before reporting.

Use one Ponytail-derived vocabulary tag per finding: `delete`, `stdlib`, `native`, `yagni`, or `shrink`. The vocabulary is from Ponytail (MIT); copyright (c) 2026 DietrichGebert. See `plugin/LICENSE`.

Write one line per finding with tag, location, what to remove, and its replacement. Review simplification only; correctness, security, and performance findings are out of scope. `unknown` is not none and `floor` is a lower bound. Change nothing.
