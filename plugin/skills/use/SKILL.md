---
name: use
description: Answer codebase questions with alean's checked facts and read-only views, treating unknown results as unknown and counts as lower bounds.
---

Identify the behavior and one boundary. If both are covered, recommend no change. Otherwise check a caller, a sibling, the standard library and installed dependencies for reuse. Suggest the least code needed.

On `symbol-not-found`, a positive `skipped.unsupported_language` means an unread file may define the name. Check `similar` and retry a verified name. `similar_complete: false` means a timeout. `calls_by_name` is a name-only floor. For calls without a definition, trace imports or inspect call sites.

Use facts for `.sh`, `.bash`, extensionless sh/bash scripts with a shebang and `.pyi` stubs. Add `--extensions` to facts or clones for unsupported suffix counts. For Swift, C, Java or Ruby try `alean rw . --callers=NAME` and check `alean rw . --skipped`. Check `sql.unread` in `alean delta HEAD^..HEAD --json` for SQL gaps.

Choose the narrowest command.

- `alean facts at <file>:<line>` finds enclosing definitions.
- `alean facts callers <symbol>` and `alean facts callees <symbol>` show direct edges.
- `callers` keeps all unambiguous rows and the first 100 ambiguous ones. If `has_more` is true, `total` counts both kinds before the limit. `--all` gives every row, `--limit N` another ambiguous count.
- `--calls` shows `skipped` even for known bare names and up to 20 call lines per row. For more (`calls_total`), use `--all`. Verify test paths and execution separately.
- For `callees` with `defs` above 1, use `--in <file>` to narrow the target. `omitted` lists names with too many definitions. `--all` includes their rows.
- `alean facts pr-context <base>` lists symbols in changed files since the merge base.
- `alean clones DIR` finds repeated functions without an engine. Use `alean test --clones` for XML in a directory named `test`. Check `unsupported_language`, `skipped`, `type3_capped` and `has_more`. Also try `alean rw DIR --clones`.
- `alean rw . --for="<question>"` uses the optional engine for a read-only code map.

`floor` is a lower bound. Check the source before stating a fact. Unknown, empty, ambiguous, truncated or partial results alone cannot justify deleting code or merging behaviors.

For missing commands, including alean and its engine, relay the exact error. Do not install, infer absence, invent a replacement or edit files.
