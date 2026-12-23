---
name: review
description: Review one diff for removable complexity using read-only facts and concise, tagged findings.
---

Review only code that need not exist. For a committed range, use `alean delta A..B`; add `--quality` when its quality report is needed and the optional engine is installed. For uncommitted work, use `alean delta HEAD --worktree` and `alean facts pr-context HEAD --changed-lines`. Both include nonignored untracked files. Drop `--changed-lines` for whole-file context. Check `skipped` and inspect the diff for deletions and edits outside definitions. Inspect the source before reporting.

Identify the requested behavior and a boundary the change must preserve. If both are covered without extra code, stop. Check a caller and a sibling for reuse, then the standard library or an installed dependency, then the smallest sufficient change. Trace unresolved names through imports or nearby calls. Unknown, empty or ambiguous evidence alone cannot justify deletion or merging. Withhold a suggestion if equivalence is unclear.

Use one Ponytail-derived vocabulary tag per finding: `delete`, `stdlib`, `native`, `yagni`, or `shrink`. The vocabulary is from Ponytail (MIT); copyright (c) 2026 DietrichGebert. See `plugin/LICENSE`.

Write one line per finding with tag, location, what to remove, a concrete replacement and a suggested check that would catch a tempting shortcut. Example:

`[shrink] cache.rs:42 replace the duplicate expiry test with is_expired, check an entry exactly at its deadline`

Review simplification only. Correctness, security, and performance findings are out of scope. `unknown` is not none and `floor` is a lower bound. Suggest checks without running them. Change nothing.
