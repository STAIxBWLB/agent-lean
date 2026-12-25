---
name: use
description: Answer codebase questions with alean's checked facts and read-only views, treating unknown results as unknown and counts as lower bounds.
---

Identify the requested behavior and one boundary that must survive. If the code already covers both, recommend no change. Otherwise inspect a caller and a sibling implementation for a sufficient existing operation, then check the standard library or an installed dependency. Only then suggest the least code needed. Omit speculative features.

On `symbol-not-found`, check stderr for nearby spellings and retry with a verified name. If that search ran out of time, the list is incomplete. The call count is a name-only floor. If calls exist without a definition, trace the import or inspect the call site. Unknown, empty or ambiguous results alone cannot justify deleting code or merging behaviors.

Use the narrowest command that answers:

- `alean facts at <file>:<line>` finds enclosing definitions.
- `alean facts callers <symbol>` and `alean facts callees <symbol>` show direct edges.
- `callers` keeps all unambiguous rows and the first 100 ambiguous ones. If `has_more` is true, `total` counts both kinds before the limit. `--all` gives every row, `--limit N` another ambiguous count.
- `--calls` adds `skipped` and 20 call lines per row; `calls_total` means more (`--all`). To verify a test, add your own test-file list and proof that it ran.
- When `callees` joins several definitions of `<symbol>` (`defs` above 1), add `--in <file>` to ask about one file's. `omitted` lists called names with too many possible definitions; `--all` gives their rows.
- `alean facts pr-context <base>` lists symbols in changed files since the merge base.
- `alean clones DIR` finds repeated functions without an engine. Use `alean test --clones` for XML in a directory named `test`. Check `skipped`, `type3_capped` and `has_more` before interpreting a page.
- `alean rw . --for="<question>"` gives a read-only code map when facts are not enough. It needs the optional engine.

`floor` is a lower bound, never a total. `unknown`, `truncated`, `partial`, and `symbol-not-found` do not mean none; `symbol-not-found` only means no definition was found. Check the source before stating a result as fact.

If alean or the optional engine is missing, pass what it prints to the person; do not run an install command. If another command is missing, report the exact error. Do not infer absence, invent a replacement command, or change files.
