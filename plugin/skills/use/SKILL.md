---
name: use
description: Answer codebase questions with alean's checked facts and read-only views, treating unknown results as unknown and counts as lower bounds.
---

Identify the requested behavior and one boundary that must survive. If the code already covers both, recommend no change. Otherwise inspect a caller and a sibling implementation for a sufficient existing operation, then check the standard library or an installed dependency. Only then suggest the least code needed. Omit speculative features.

On `symbol-not-found`, check `skipped.unsupported_language`. If positive, an unread file may define the name. Try `alean rw . --callers=NAME` for more languages. Check `similar` and retry with a verified name. `similar_complete: false` means the suggestion search timed out. `calls_by_name` is a name-only floor. For calls without a definition, trace imports or inspect call sites.

Use native facts for `.sh` and `.bash`. For Swift, C, Java or Ruby use `alean rw . --callers=NAME` and check `alean rw . --skipped`. For changed SQL declarations check `sql.unread` in `alean delta HEAD^..HEAD --json`.

Use the narrowest command that answers:

- `alean facts at <file>:<line>` finds enclosing definitions.
- `alean facts callers <symbol>` and `alean facts callees <symbol>` show direct edges.
- `callers` keeps all unambiguous rows and the first 100 ambiguous ones. If `has_more` is true, `total` counts both kinds before the limit. `--all` gives every row, `--limit N` another ambiguous count.
- `--calls` shows `skipped` even for known bare names and up to 20 call lines per row. For more (`calls_total`), use `--all`. Verify test paths and execution separately.
- When `callees` joins several definitions of `<symbol>` (`defs` above 1), add `--in <file>` to ask about one file's. `omitted` lists called names with too many possible definitions; `--all` gives their rows.
- `alean facts pr-context <base>` lists symbols in changed files since the merge base.
- `alean clones DIR` finds repeated functions without an engine. Use `alean test --clones` for XML in a directory named `test`. Check `unsupported_language`, `skipped`, `type3_capped` and `has_more`. For more languages, try `alean rw DIR --clones`.
- `alean rw . --for="<question>"` gives a read-only code map when facts are not enough. It needs the optional engine.

`floor` is a lower bound. Check the source before stating a fact. Unknown, empty, ambiguous, truncated or partial results alone cannot justify deleting code or merging behaviors.

If alean or the optional engine is missing, pass what it prints to the person; do not run an install command. If another command is missing, report the exact error. Do not infer absence, invent a replacement command, or change files.
