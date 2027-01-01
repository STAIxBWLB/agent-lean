# JSON contracts

Read `kind` and the integer `v` together. **v1 only grows.** Readers should
ignore unfamiliar fields. Removing a field or changing its meaning requires
a new version. Each command below writes one JSON object to stdout. Diagnostics
go to stderr. Exit 2 means invalid arguments and carries no JSON guarantee.
A write failure gives exit 3. Discard incomplete output.

In the tables, `[]` addresses each array element. A row field is present on
every element unless qualified. Line numbers start at 1. Counts are integers.
Treat `unknown` as unavailable evidence, even when arrays are empty. Match
reason prefixes through the colon, since the detail after it can vary.

## lean.facts

`alean facts` always emits JSON. Exit 0 means `known` and exit 3 means
`unknown`. With `--rev` the reader uses Git objects at that commit. Otherwise
it reads files on disk, so `head` alone cannot identify their contents.

| Field | Present | Meaning |
| --- | --- | --- |
| `kind` | Always | `lean.facts` |
| `v` | Always | `1` |
| `status` | Always | `known` or `unknown` |
| `reason` | Unknown | Failure described below |
| `query` | Always | Request object |
| `query.verb` | Always | `at`, `callers`, `callees` or `pr-context` |
| `query.arg` | Always | Normalized `file:line`, requested name or requested base revision |
| `query.in` | `callers` or `callees` with `--in FILE` | Normalized repository-relative path of the requested definitions |
| `query.scope` | `pr-context --changed-lines` | `changed-lines`, even on failure |
| `similar` | `callers` or `callees` with reason `symbol-not-found`, when close names were found | Array of one to five defined names, closest first |
| `similar_complete` | `callers` or `callees` with reason `symbol-not-found`, only when the search for close names ran out of time | Always `false`. Close names may exist although `similar` is absent |
| `calls_by_name` | `callers` or `callees` with reason `symbol-not-found` | Number of calls found by name, a lower bound that can be 0 |
| `root` | Always | Repository top directory, or starting directory before discovery |
| `head` | Always | Full commit ID, or `null` if unborn or unresolved |
| `engine` | Always | `"native <version>"` with the alean version |
| `base` | Always on known `pr-context` answers, optional on unknown ones | Full merge-base commit ID |
| `symbols` | Known | Array of matching definitions or file scopes |
| `symbols[].path` | Each row | Repository-relative path |
| `symbols[].line` | Each row | First line, 1 for file scope |
| `symbols[].end_line` | `at` and `pr-context --changed-lines` rows | Inclusive last line |
| `symbols[].name` | Each row | Definition name or `<file-scope>` |
| `symbols[].owner` | `at` and qualified or file-scoped edge rows | Nearest enclosing type or module, or `null` |
| `symbols[].kind` | Each row | `fn`, `method`, `cls`, `struct`, `iface`, `type`, `alias`, `functype`, `var`, `macro`, `other` or `modscope` for file scope |
| `symbols[].ambiguous` | Each row | Boolean flag for an uncertain call edge, false for non-edge queries |
| `symbols[].calls` | `callers --calls` rows | Array of the lines in `path` that hold the calls, in line order, one entry per line |
| `symbols[].calls[].line` | Each call line | Line of the call |
| `symbols[].calls[].ambiguous` | Each call line | `false` if any call on the line is certain |
| `symbols[].calls_total` | Only when a row leaves out call lines | Number of distinct call lines found for the row |
| `defs` | Known `callers` and `callees` | Count of definitions matching the name, owner and file filters |
| `definitions` | Known `callers` and `callees` with a qualified name or `--in` | Array of the definitions counted in `defs` |
| `definitions[].path` | Each definition | Repository-relative defining file |
| `definitions[].line` | Each definition | First line |
| `definitions[].end_line` | Each definition | Inclusive last line |
| `definitions[].owner` | Each definition | Nearest enclosing type or module, or `null` |
| `definitions[].kind` | Each definition | Same definition kinds as `symbols[].kind` |
| `floor` | Known `callers`, `callees` and `pr-context --changed-lines` | `true`. Results are lower bounds |
| `total` | Only when `callers` leaves out rows | Number of distinct caller rows before limiting, both ambiguous and unambiguous |
| `has_more` | Only with `total` on `callers` | Always `true` |
| `omitted` | `callees` when rows were withheld | Array of called names over the ambiguity limit |
| `omitted[].name` | Each omission | Called name |
| `omitted[].defs` | Each omission | Number of withheld rows |
| `unsupported_extensions` | Completed scans with `--extensions` | Counts by final suffix, totaling `skipped.unsupported_language` |
| `skipped` | Completed scans with `--extensions`. Every `symbol-not-found` answer. Also known disk `pr-context`, known `pr-context --changed-lines`, completed `at`, `callers --calls`, qualified or file-scoped lookups, and any other completed lookup with nonzero `nesting` | Paths excluded by the reader, counted once each |
| `skipped.unsupported_kind` | With `skipped` | Non-regular files, including symlinks and submodules, or tracked paths missing on disk |
| `skipped.unsupported_language` | With `skipped` | Unsupported extensions and unrecognized extensionless files |
| `skipped.size` | With `skipped` | File over 8 MiB, including an oversized old blob for `--changed-lines` |
| `skipped.encoding` | With `skipped` | Non-UTF-8 path or head content |
| `skipped.python_indentation` | With `skipped` | Python sources over 383 indent widths |
| `skipped.nesting` | With `skipped`, only when not zero | Files nested deeper than 65,535 syntax nodes. An edge query counts those that it had to parse |

`at` finds enclosing definitions. `callers` and `callees` match by name within
a language, treating JavaScript and TypeScript as one. A receiver or multiple
candidate definitions make an edge ambiguous. `callees` prefers same-file
definitions for calls without a receiver or on the object itself. If a
called name has more than five ambiguous rows, `callees` omits all its
ambiguous rows unless `--all` is set.

For plain calls in Rust, JavaScript, TypeScript and Python the reader also tries
the original name of an explicitly renamed top-level named import. The spelling
at the call and the inferred name both give ambiguous edges unless the
JavaScript and TypeScript caller rule below settles the original name.
Rust includes grouped imports such as `use api::{save as put, load as get}`.
Only file-level imports count. Globs, `self as`, `as _`, conflicting aliases
and renames inside modules or functions give no inferred name. A miss still
counts only written calls of that name.

For JavaScript and TypeScript, `callers` can settle an otherwise ambiguous
plain call when its spelling has exactly one binding in the calling file.
A parameter, local variable, nested function or second import anywhere in
that file can rule this out, even in a different scope. Assigning to the
name, including by destructuring, also prevents settlement. The binding must
be the file's own top-level definition or a named value import (possibly
renamed) from a relative path. The target must export its top-level value
directly by name or through a local `export { load }` for that name.
CommonJS exports, private definitions and reassigned values do not establish
an import target.
A call to a selected definition has `ambiguous: false` and survives
`--limit 0`. With `--in`, a call settled on a different file is left out.
Without `--in`, any matching definition is selected. This rule does not
change which receiver calls match an owner or how `callees` works.

Resolution uses the tracked paths in the selected tree, including for
`--rev`. It tries the exact path, then JavaScript and TypeScript extensions,
then `index` files. If the directory contains a tracked `package.json`, the
reader skips the `index` fallback and leaves the call ambiguous without
reading the manifest. A missing `.js` path can name a `.ts` or `.tsx` file.
When both `dual.js` and `dual.ts` exist, `./dual.js` selects `dual.js` even
if the TypeScript compiler would select `dual.ts`.
Multiple candidates at a step, missing paths and missing definitions leave
the call ambiguous. The reader does not follow re-exports, package names,
path mappings, default, namespace, dynamic or type-only imports. A parse
error in the calling file prevents settlement. In a target with parse
errors, only an intact direct named export counts. These answers
remain lower bounds.

Rust trait method signatures count as methods even without a body. Signatures
in extern blocks do not. A trait and its implementation can both contribute
a definition. In JavaScript, TypeScript and TSX an object property with an
identifier key and an arrow or function expression as its value defines a
function. These bodies can also be clone candidates. A string or computed
key contributes no such definition.

A generator function expression is a definition where a variable is declared
with it: `const g = function* () {}`, also with `let`, in JavaScript with
`var`, and in TypeScript under `as` or `satisfies`. As an object property, a
class field or an assigned export it is none, and its calls belong to the
definition around it.

In Python `raise X` and `raise m.X`, also with `from e`, are the calls that
`raise X()` and `raise m.X()` are, if the file binds the name at module scope
(`X` by a class or an import, `m` by an import, also inside `if` or `try`) and
no function around the `raise` binds it again as a parameter, a variable or an
import. The target of a comprehension is bound in the comprehension only. So
raising an instance (`raise err`) or a builtin (`raise ValueError`) without
parentheses is no call. Neither is the read of a property (`x.name`), although
it runs the getter: `callers` does not list it.

`callers` orders distinct rows by path, numeric line, name, kind and owner
(absent owner first). It keeps every row with `ambiguous: false` in place
and the first 100 ambiguous rows in that same order. `--limit N` sets the
ambiguous budget to a nonnegative integer, so zero keeps only unambiguous
rows. `--all` returns every row. Combining the flags is a usage error
(exit 2). These rules apply on disk and with `--rev`.
Only when rows are withheld, stderr gives the number omitted and suggests
`--all`, and the JSON includes both `total` and `has_more`. Neither flag
changes `query`. The count covers the rows found by this lookup, which
remains a lower bound on actual callers.

`callers --calls` adds `calls` to every row, also on a file-scope row, whose
own `line` stays 1. A row holds the first 20 lines and then `calls_total`.
`--all` lifts this bound as well. With `--calls`, even a known answer for a
bare name includes `skipped`.

Read the answer in this order. The first line that fits applies.

| Answer to `callers --calls` | What it says |
| --- | --- |
| `unknown` | No answer. `reason` says why |
| `known` with `has_more` | Rows were left out, so `symbols` can be empty although there are calls. Ask again with `--all` |
| `known`, no `has_more`, empty `symbols` | No call found in the files read. `skipped` counts the files that were not |
| `known`, no `has_more`, rows | Every row found. One with `ambiguous: true` has calls of the name that may mean another definition, one with `calls_total` has more lines than it shows |

With an owner or `--in`, a call such as `x.save()` is left out without a count
when the owner of `x` is not known. Ask for the bare name to see it.

None of them proves absence, since `floor` is always `true`. A tool that
checks whether a test calls a symbol must bring its own list of test files,
compare it with `symbols[].path`, and show by other means that the test ran.
alean reports where the call is, not what the code or the test does.

On `symbol-not-found`, `callers` and `callees` report a lower bound on call
sites by name in the files read. For a qualified query this counts the member
name across receivers. It does not establish which definition a call targets.
For `callees --in` the search covers only the selected file. Suggestions
have a 500 ms budget. When it runs out, a line says so in place of the
suggestions. One-character queries and those over 64 bytes get no
suggestions, two to four characters allow one edit, and longer queries allow
two. Up to five distinct defined names of at most 64 UTF-8 bytes are shown
in order of edit distance then spelling. No search is made when less than
500 ms is left for the answer.

The JSON carries the same hints right after `reason`: `similar`,
`similar_complete` and `calls_by_name`. Names in `similar` have their raw
spelling, while stderr quotes them. Without `similar_complete`, an absent
`similar` means that the search found no close name or that none was made, for
the reasons above. The search leaves out files that cannot be read and does not
count them: `skipped` is about the lookup of the exact name. Other answers have none of the three fields, including a
miss of `at` and an answer that ends as `truncated`. The wording on stderr is
for people and is outside the JSON contract. The exit status is 3.

`Owner.name`, `Owner::name` and `Owner#name` select the same single owner.
`query.arg` keeps the input spelling. A leading `r#` belongs to a Rust raw
identifier on either side of a separator. Use `r.name` or `r::name` for an
owner named `r`. Rust uses the impl type and Go uses
the method receiver type. A file scope (`--in`) restricts the requested
definitions and still permits callers and callees in other files. A bare
name without `--in` omits `owner` and `definitions`. If the lookup finds a
definition, it also omits `skipped` unless `--calls` or `--extensions` is set or `skipped.nesting`
is nonzero.

`at` counts skips for its requested path and keeps `skipped` on `file-not-read`.
`callers` and `callees` count skips across tracked paths in the selected tree.
On `symbol-not-found` they include `skipped` even for a bare name and even
when all counts are zero. If `skipped.unsupported_language` is positive, the
definition may be in an unread file. Try `alean rw . --callers=NAME` with the
optional engine, which reads more languages. An incomplete scan or failed
revision lookup omits `skipped` and `unsupported_extensions`.

For both `facts` and `clones`, `--extensions` groups unsupported paths by
their last suffix, including the dot and preserving case. `(none)` covers
names with no suffix, including `.profile` and names ending in a dot.
A completed scan with no such paths gives `{}`. The flag adds no key to
the `skipped` object. It does not expand the set of paths scanned.

Both forms of `pr-context BASE` without `--rev` compare the merge base of
BASE and HEAD with the disk snapshot described under [lean.delta](#leandelta).
`head` identifies HEAD. Both return `skipped` for changed destination paths.
With `--rev COMMIT`, the comparison uses the merge base with COMMIT and
the committed files only. Plain pinned queries omit `skipped` unless
`--extensions` is set or `skipped.nesting` is nonzero.

Plain `pr-context` includes all definitions in changed files. `--changed-lines`
selects definitions spanning added or replaced head
lines since the merge base. The zero-context diff uses `-M100%`. Edited
renames count as new files. Exact renames, mode-only changes, deletions and
edits outside definitions contribute no rows. Nested spans can both match.
There is no page or output limit for this query.

Plain `pr-context` records `base` after listing the changed paths and keeps
it if reading a source file then fails. With `--changed-lines`, the reader
records `base` only after it finishes selecting definitions. A missing
required blob, malformed diff or timeout during that work yields `unknown`
without `base`, even if Git found the merge base. Both modes keep a recorded
`base` if the final deadline check fails.

For shell, `.sh` and `.bash` share one language. Both `f() { ...; }` and
`function f { ...; }` define functions. Top-level assignments whose names
match `^[A-Z][A-Z0-9_]+$` are variables, including declared constants.
A plain command word counts as a call, including in pipelines and command
substitutions. Quoted names, expansions, paths and strings passed to
`eval` or `trap` do not. The reader does not follow `source`, `.` or aliases.
A builtin or external command can match a same-named shell function even
where it is never loaded. The ambiguity flag cannot distinguish these.
For a basename containing no dot, the first line must start with `#!`
and name `sh` or `bash` under `/bin` or `/usr/bin`, or use `/usr/bin/env`
followed by just `sh` or `bash`. Direct paths allow one flag group of
ASCII letters. The line is limited to 256 bytes before LF or CRLF.
Mode bits do not select the interpreter. Files with another suffix such
as `.zsh` stay outside this check. If an escaped apostrophe at the end
of a parameter pattern breaks the Bash parse, the reader retries once
with a same-width escape. It accepts a clean parse only when all affected
escapes are in expansion patterns. The same detection applies to
`clones` and comment scanning. Python reads `.py` and `.pyi` together.
A stub counts as its own definition even if a matching implementation
exists. Overloads are separate definitions. `.pyw` stays unsupported.
For Swift, C, Java and Ruby use `alean rw . --callers=NAME` and check
`alean rw . --skipped`. The engine has its own index and contracts.
Reading a Swift package manifest in `delta` does not enable Swift facts.

The reader supports Rust, TypeScript, JavaScript, Python, Go and shell. It skips
non-regular files, invalid UTF-8 paths or content, files over 8 MiB,
Python files with more than 383 indent widths and files nested deeper than
65,535 syntax nodes. The parser's query would lose calls and definitions in the
last without a word. An answer that leaves such a file out has `skipped.nesting`,
so a consumer that knows only the other five keys rejects it. Where only the
body of a Rust macro is that deep, the calls are missing and the definitions are
not, so `at` and `--changed-lines` read the file. The deadline is 30 seconds.
Unknown answers omit rows. Reasons are `not-a-git-work-tree`,
`git-failed: <detail>` (including missing Git, revisions, objects or a failed
diff), `file-not-read`, `file-unreadable: <path>: <detail>`,
`symbol-not-found` and `truncated` (deadline). For `--changed-lines`, reasons
over 256 bytes become `git-failed: check the revisions and local objects`.

## lean.debt

`alean debt --json` reads tracked files on disk. Exit 0 means a known ledger.
By default `--fail-on empty` gives exit 1 for any empty marker.
With `--comments --fail-on empty`, an empty marker in a verified comment takes precedence
(exit 1). Empty markers only in unsupported files give exit 3 with a known
ledger because their comment status is uncertain. No empty markers gives
exit 0 for a known ledger. An unknown ledger exits 3 with empty arrays and zero totals.

`--comments` restricts markers to comment spans. Rust uses lexical matching.
The other native languages use their grammars. When syntax errors, invalid
encoding or parser limits prevent a reliable scan, the whole file falls
back to line rules. Files outside the native languages also use line rules.
The first qualifying occurrence on each line wins, even after a literal.
Literal-only matches stay mentions. Other files retain the default rules.
Coverage lists only files with fallback markers. Inspect skipped files separately.

Each matching line contributes one marker or one mention. Marker text
includes continuations up to 400 UTF-8 bytes. Only complete issue references
within that text are returned.

| Field | Present | Meaning |
| --- | --- | --- |
| `kind` | Always | `lean.debt` |
| `comments` | Only with `--comments` | Comment scan coverage |
| `comments.unsupported_files` | With `comments` | Tracked files on disk with at least one fallback marker, sorted unique paths |
| `v` | Always | `1` |
| `status` | Always | `known` or `unknown` |
| `reason` | Unknown | `git-not-found`, `not-a-git-work-tree` or `git-failed: <detail>` |
| `root` | Always | Repository top directory, or starting directory before discovery |
| `head` | Always | Full HEAD commit ID, or `null` for an unborn branch or unknown ledger |
| `marker` | Always | Marker word, default `ponytail`. `--marker` takes a nonempty word without whitespace or colons |
| `markers` | Always | Array of marked comments |
| `markers[].path` | Each marker | Repository-relative path |
| `markers[].line` | Each marker | Starting line |
| `markers[].text` | Each marker | Explanation including continuations |
| `markers[].issues` | Each marker | Array of issue references in the explanation |
| `markers[].empty` | Each marker | Boolean indicating an empty explanation |
| `markers[].age` | `--age` with successful attribution | Blame result for the starting line |
| `markers[].age.commit` | With `age` | Full commit ID |
| `markers[].age.days` | With `age` | Whole days since the committer timestamp, at least zero |
| `age_unknown` | `--age` with any missing ages | Array of markers without attribution |
| `age_unknown[].path` | Each missing age | Marker path |
| `age_unknown[].line` | Each missing age | Marker line |
| `age_unknown[].reason` | Each missing age | `no-commits`, `uncommitted`, `not-attributed`, `shallow-boundary`, `git-not-found`, `git-failed: <detail>` or `blame-failed: <detail>` |
| `mentions` | Always | Array of matching lines without a marker |
| `mentions[].path` | Each mention | Repository-relative path |
| `mentions[].line` | Each mention | Occurrence line |
| `skipped` | Always | Array of tracked paths left unread |
| `skipped[].path` | Each skip | Repository-relative path |
| `skipped[].reason` | Each skip | `missing`, `symlink`, `submodule`, `unreadable`, `too-large` (over 8 MiB) or `binary` (NUL in first 8,000 bytes) |
| `totals` | Always | Ledger counts |
| `totals.markers` | Always | Number of markers |
| `totals.mentions` | Always | Number of mentions |
| `totals.empty` | Always | Number of empty markers |
| `totals.files` | Always | Files with a marker or mention |

## lean.delta

`alean delta A --worktree --json` compares A directly with a temporary
tree using the same disk selection as unpinned `pr-context`. The snapshot
has a 30-second budget, shared with the query deadline for facts. It uses
a private index and object store and leaves the source index, files and
objects unchanged. Keep files stable during capture.

- Reuse staged modes and blobs for stat-clean, skip-worktree and
  assume-unchanged entries. With repository `core.fileMode=false`, ignore
  executable-bit changes on disk and retain the indexed mode across content
  edits. Honor repository `core.trustctime` and `core.checkStat` for stat
  comparisons. Sparse paths outside the checkout remain in the comparison.
  Submodules use staged gitlinks. Unmerged entries yield `unknown`.
- Apply tracked deletions and edits, including file-to-directory changes.
  Add untracked files under `git ls-files --others --exclude-standard`
  with the user's ignore file. Exclude the snapshot's own scratch directory.
  Untracked nested repositories are omitted from delta. Each adds one to
  `skipped.unsupported_kind` in both disk context views.
- With `core.symlinks=false`, tracked links checked out as plain files
  remain link entries even after edits. Git's built-in conversions, including
  local `core.autocrlf` and in-tree line ending attributes, apply to disk
  content. The private snapshot disables `core.safecrlf` round-trip
  warnings because it never checks out files.
  External filters never run. For filtered files with matching index stat
  data, trust the index even when timestamps coincide. An edit that
  preserves all stat data can therefore be missed. A tracked filtered file
  with mismatched stat data makes the snapshot `unknown` (exit 3). Without
  running the filter, raw bytes cannot distinguish a timestamp change from
  a real edit. The reason quotes the first affected path. If it exceeds
  the changed-lines JSON limit, read the full message on stderr. Run `git status`
  to refresh an unchanged entry or `git add -- <file>` to stage an intended
  edit. Once stat data matches, retrying reads the clean indexed blob.
  Deletions remain observable. New untracked files use content
  before external cleaning, which can differ from the blob Git would stage.

Normal diff, rename, size and
encoding rules apply. Quality stays `not-computed`. Requesting `--quality`
with `--worktree` is a usage error (exit 2).

`alean delta A..B --json` compares two commits. Either empty side means
`HEAD`. Exit 0 means a known delta. Exit 3 means an unknown delta or an
explicit `--quality` request with unknown quality. Check both statuses.
An unknown delta keeps empty lists, zero totals and `quality.reason` set
to `not-computed`. All file paths are repository-relative.

| Field | Present | Meaning |
| --- | --- | --- |
| `kind` | Always | `lean.delta` |
| `comments` | Only with `--comments` | Comment scan coverage |
| `comments.unsupported_files` | With `comments` | Changed files from either revision, including both names of a rename when applicable with at least one fallback marker, sorted unique paths |
| `v` | Always | `1` |
| `status` | Always | `known` or `unknown` for the Git comparison |
| `reason` | Unknown | `git-not-found`, `not-a-git-work-tree`, `unknown-revision: <side>` or `git-failed: <detail>` |
| `root` | Always | Repository top directory, or starting directory if resolution failed |
| `base` | Always | Full left commit ID, or input revision if resolution failed |
| `head` | Always | `WORKTREE` with `--worktree`, otherwise full right commit ID or input revision if resolution failed |
| `worktree` | Only with `--worktree` | Always `true`, including unknown answers |
| `files` | Always | Array of changed paths |
| `files[].path` | Each file | Destination path, original path for a deletion |
| `files[].old_path` | Renames | Original path |
| `files[].change` | Each file | `added`, `modified`, `deleted`, `renamed` or `type` |
| `files[].added` | Each file | Lines added, `null` for a binary diff |
| `files[].removed` | Each file | Lines removed, `null` for a binary diff |
| `sql` | Changed .sql paths | Static migration statements by file |
| `sql.added` | With `sql` | New or edited statements on the head side |
| `sql.added[].path` | Each row | Migration file |
| `sql.added[].line` | Each row | First line of the statement, one-based |
| `sql.added[].operation` | Each row | create, alter or drop |
| `sql.added[].kind` | Each row | table, view or index |
| `sql.added[].name` | Each row | Object name with qualifiers and original identifier quotes |
| `sql.removed` | With `sql` | Removed or edited statements on the base side |
| `sql.removed[].path` | Each row | Migration file |
| `sql.removed[].line` | Each row | First line of the statement, one-based |
| `sql.removed[].operation` | Each row | create, alter or drop |
| `sql.removed[].kind` | Each row | table, view or index |
| `sql.removed[].name` | Each row | Object name with qualifiers and original identifier quotes |
| `sql.unread` | With `sql` | Migrations with partial or unavailable comparisons |
| `sql.unread[].path` | Each unread migration | File path |
| `sql.unread[].reason` | Each unread migration | Blob reason, `not-utf-8`, `partial-sql` or `unsupported-sql` |
| `dependencies` | Always | Dependency names compared per manifest path, ignoring version-only edits |
| `dependencies.added` | Always | Array of introduced names |
| `dependencies.added[].manifest` | Each addition | Manifest path |
| `dependencies.added[].name` | Each addition | Dependency name |
| `dependencies.removed` | Always | Array of dropped names |
| `dependencies.removed[].manifest` | Each removal | Manifest path |
| `dependencies.removed[].name` | Each removal | Dependency name |
| `dependencies.unread` | Always | Array of manifests left unexamined |
| `dependencies.unread[].path` | Each unread manifest | Manifest path |
| `dependencies.unread[].reason` | Each unread manifest | Blob reason below, `unsupported-manifest`, `not-utf-8` or `parse-error` |
| `markers` | Always | Marker texts compared per file, counting repetitions and ignoring moves within a file |
| `markers.word` | Always | `ponytail` |
| `markers.added` | Always | Array of new markers |
| `markers.added[].path` | Each addition | Head path |
| `markers.added[].line` | Each addition | Starting line at head |
| `markers.added[].text` | Each addition | Marker explanation |
| `markers.removed` | Always | Array of lost markers |
| `markers.removed[].path` | Each removal | Base path |
| `markers.removed[].line` | Each removal | Starting line at base |
| `markers.removed[].text` | Each removal | Marker explanation |
| `markers.unread` | Always | Array of paths where marker comparison failed |
| `markers.unread[].path` | Each unread file | Changed path |
| `markers.unread[].reason` | Each unread file | Blob reason below |
| `totals` | Always | Counts across the range |
| `totals.files` | Always | Changed files |
| `totals.added` | Always | Lines added, excluding binary diffs |
| `totals.removed` | Always | Lines removed, excluding binary diffs |
| `totals.new_files` | Always | Files with change `added` |
| `quality` | Always | Independent quality result |
| `quality.status` | Always | `known` or `unknown` |
| `quality.reason` | Quality unknown | Reason below |
| `quality.cached` | Quality known | `true` for a cache hit, `false` for a new computation |
| `quality.engine` | Quality known | SHA-256 of the pinned engine binary |
| `quality.regressions` | Quality known | Number of regressions |
| `quality.gating` | Quality known | Number marked as gating by the engine |
| `quality.minor` | Quality known | Number with minor severity |
| `quality.unscanned_langs` | When reported | Language codes outside defect-shape, or `["unknown"]` when unavailable |
| `quality.api_unread` | When reported | Language codes outside api-surface |
| `quality.coupling_unread_for_lang` | When reported | Language codes whose imports the coupling check could not read |
| `quality.rows` | Quality known | Array of regressions |
| `quality.rows[].kind` | Each regression | Engine finding kind |
| `quality.rows[].symbol` | Each regression | Symbol or member list as a string |
| `quality.rows[].path` | Each regression | File path or `null` if unlocated |
| `quality.rows[].line` | Each regression | Line or `null` if unlocated |
| `quality.rows[].was` | Each regression | Previous value as a string, or `null` |
| `quality.rows[].now` | Each regression | Current value as a string, or `null` |
| `quality.rows[].severity` | Each regression | `major` or `minor` |
| `quality.rows[].origin` | Each regression | `preexisting-worse`, `new-symbol` or `moved` |

SQL compares the tokens of CREATE, ALTER and DROP statements for tables,
indexes and views, including duplicates and index access methods such as
`USING gin`. A body edit removes the old
statement and adds the new one. Spacing and ordinary comments between
tokens do not matter. Transaction wrappers contribute no rows. This is a
header scan with opaque expressions. In a mixed migration, ordinary
INSERT INTO, UPDATE and DELETE FROM statements can be skipped. The same
holds for CREATE SEQUENCE, PostgreSQL functions with a single dollar-quoted
body after AS, and triggers using EXECUTE FUNCTION or PROCEDURE. A path
with skipped statements and supported declarations on either side stays
in `sql.unread` with `partial-sql` even if all declarations cancel.
Only the comparable statements produce rows. A file containing only
skipped statements, an unrecognized statement, unsafe boundaries or
over-budget input gives `unsupported-sql` and no rows for the path. The limits are 4,096 statements per file, 65,536 tokens per
statement and 1,024 bytes per qualified object name. No SQL runs.

The unread lists use `missing`, `symlink`, `submodule`, `too-large` (over
8 MiB per blob) and `binary` (NUL in the first 8,000 bytes). Dependency
extraction supports `Cargo.toml`, `package.json`, `pyproject.toml`, `go.mod` and static `Package.swift`.
Go compares module paths in direct and block `require` directives, including
indirect dependencies. Replacements and version changes do not add names.
Swift compares literal URLs and paths from the package dependency array,
excluding target dependencies. Dynamic manifests, interpolated values and
URLs containing user information, queries or fragments are reported as
`unsupported-manifest`. No manifest code is run.
With `--comments`, both revisions use the comment rules of `debt`.
Coverage includes readable fallback markers before pairing, even when
their texts cancel. Check `markers.unread` separately. An unknown result
does not establish coverage.

Marker comparisons use the same 400-byte text limit as `debt`. An unread
entry leaves the range known but can hide changes.

Quality uses a cached report when available. The cache keeps up to 512
entries keyed by both commits, engine hash, quality contract version and
the hash or absence of `.ripwire_quality_acks`. Only `--quality` runs the
engine on a miss. A complete report requires engine exit 0 or 2.

The rows are those of ripwire 0.7.3. A `coupling` row is a new import cycle
between two areas of the tree and never gates. Earlier engines also gave a
`coupling` row for every file, class or directory whose dependencies rose.
Those rows are gone, and `regressions` and `minor` no longer count them. In
0.7.1 a new import cycle outside test files gated. It no longer does, so
`gating` can drop too, and a new cycle inside one area, or one that already
crossed areas at the base, gives no row at all. The engine only counts what
it left out (`coupling_changes`, `coupling_cycles_folded`), and those counts
are not carried over. Its report-only sections (improvements, functions with similar
names, assertion grades of tests, dependency changes) are not carried over
either.

These language arrays preserve the order reported by the engine, including
on a cache hit. An absent field does not establish full coverage.

A known report can still lack rows of one kind where the engine has a limit
that it does not treat as a partial answer: `defect-shape` reads only C, C++,
Python, Bash and Markdown, and `api-surface` does not read every language. For
`coupling` the engine does not read the imports of every language
(`coupling_unread_for_lang`). There, no `coupling` row means unknown, not
unchanged. A shell file nested deeper than 64 levels, whose `defect-shape` scan the engine
drops, makes the report `engine-partial: shell-cut`. Of the engine's own
`RIPWIRE_*` variables only the memory limits `RIPWIRE_MAX_MEMORY` and
`RIPWIRE_MEM_BUDGET_MB` reach it for this report.

The engine runs in a process group of its own. It keeps source copies in a
private directory under the system temporary directory. On macOS the name is
`alean-quality-<pid>-<n>`. On Linux it is `alean-quality-<pid>-<n>-<ns>`, where
`<ns>` is the PID namespace number from the `/proc/self/ns/pid` link
(`pid:[<ns>]`). If alean cannot read or recognize the link, it omits `-<ns>`
and skips cleanup of earlier runs.

alean removes its own directory after the run. When `SIGINT`, `SIGTERM` or
`SIGHUP` ends alean during the run, alean first kills the engine group and
then ends by the same signal. A signal that was ignored when alean started
stays ignored. The directory is then left, as it is after `SIGKILL`, which
also leaves the engine running.

Before starting the engine, alean removes leftover directories of the current
user whose process no longer exists. On Linux it checks only directories with
its own PID namespace number. It keeps directories from other namespaces and
those without a number, including ones from older versions. Cleanup waits at
most 1 second and ignores failures. A cached report removes nothing.

On Linux this check holds only within one running kernel. Hosts or virtual
machines can have the same PID namespace number, and the number outside
containers is the same on every host. If they share a temporary directory, a run
on one can remove the directory of a live run on another, which then loses its
report. Sharing it between hosts is not supported for `--quality`: set `TMPDIR`
to a directory that is local to each host.

Unknown quality carries one of these reasons.

- `not-computed`, `engine-missing` or `acks-unreadable: <detail>`
- `engine-failed: exit <code>`, `engine-failed: signal` or `engine-failed: not started`
- `engine-timeout` (30 seconds) or `engine-output-too-large` (stdout over 8 MiB).
  The reader retains up to 64 KiB of stderr.
- `engine-output-unexpected` or `engine-partial: <why>`. The latter keeps
  up to 32 ASCII letters, digits or hyphens and defaults to `unstated`.

## lean.engine

`alean engine status --json` checks the data directory's `bin/ripwire`
first, then `PATH` in order. It checks each distinct resolved file once,
stops at the first matching binary SHA-256 and never runs the candidate.
Exit 0 means `verified`. Exit 3 means `missing` or `unsupported`.

| Field | Present | Meaning |
| --- | --- | --- |
| `kind` | Always | `lean.engine` |
| `v` | Always | `1` |
| `pin` | Always | Compiled-in release selection |
| `pin.version` | Always | Pinned ripwire version string |
| `pin.platform` | Always | Host OS and architecture, even if unsupported |
| `status` | Always | `verified`, `missing` (no match) or `unsupported` (no platform pin) |
| `path` | Verified | Absolute path of the chosen candidate before resolving symlinks |
| `rejected` | Always | Array of rejected candidates sorted by path, possibly empty |
| `rejected[].path` | Each rejection | Absolute candidate path |
| `rejected[].reason` | Each rejection | `not-found` (data-directory candidate), `inside-repo`, `unsupported-platform` or `hash-mismatch` |

The current pin supports `macos-arm64`, `linux-arm64` and `linux-x64`.
A path inside the current repository is ineligible by either its given
or resolved name. Rejection reasons appear only on individual candidates.

## lean.clones

`alean clones [DIR] --json` and `alean DIR --clones --json` scan the
directory on disk, including untracked files. In a git work tree they leave
out what git ignores. Exit 0 means `known`, even with no matches. Exit 3
means `unknown` or a write failure. Without
`--json` a failed scan writes diagnostics to stderr and leaves stdout empty.

| Field | Present | Meaning |
| --- | --- | --- |
| `kind` | Always | `lean.clones` |
| `v` | Always | `1` |
| `status` | Always | `known` or `unknown` |
| `root` | Always | Directory argument as supplied, default `.` |
| `reason` | Unknown | Scan failure below |
| `floor` | Known | `true`. Findings are lower bounds |
| `files` | Known | Source files analyzed |
| `skipped` | Known | Files skipped by the rules below |
| `unsupported_language` | Known JSON | Reached files outside supported languages, including documents and data |
| `unsupported_extensions` | Known JSON with `--extensions` | Counts by suffix as in `facts`, totaling `unsupported_language` |
| `total_loc` | Known | Sum of inclusive function spans, including short functions and overlaps |
| `dup_loc` | Known | Lines in matched spans, excluding one longest member per cluster |
| `dup_pct` | Known | Duplicated percentage of `total_loc` rounded to one decimal, zero if empty |
| `type2` | Known | Exact normalized groups |
| `type3` | Known | Similar pairs found |
| `type3_candidates` | Known | Distinct eligible normalized bodies, one per exact group or unmatched body |
| `type3_compared` | Known | Candidates fully compared in descending token count, with ties in scan order |
| `type3_capped` | Known | Boolean indicating the near-match search stopped at a budget |
| `clone_groups` | Known | Connected clusters of groups sharing members |
| `total` | Known | `type2` plus `type3` before paging |
| `shown` | Known | Groups returned on this page |
| `capped` | Known | `true` when `shown` differs from `total` |
| `offset` | Known | Zero-based starting index, default 0, at most `total` |
| `limit` | Known | Page size, 80 by default or for `--limit 0` |
| `has_more` | Known | `true` when later groups remain |
| `next_offset` | Known | `offset` plus `shown`, including on the last page |
| `groups` | Known | Array of groups on this page, exact groups first |
| `groups[].type` | Each group | Integer 2 for exact or 3 for near |
| `groups[].gid` | Each group | Zero-based cluster ID shared across pages of the same scan |
| `groups[].tokens` | Each group | Normalized body length in tokens, the longer length for a pair |
| `groups[].similarity` | Each group | `null` for type 2, similarity from 0 to 1 rounded to two decimals for type 3 |
| `groups[].members` | Each group | Array of matched functions or methods |
| `groups[].members[].path` | Each member | Path relative to the scan directory |
| `groups[].members[].name` | Each member | Definition name |
| `groups[].members[].line` | Each member | Starting line |
| `groups[].members[].end_line` | Each member | Inclusive last line |

In a git work tree the scan reads the tracked files below the directory and
the untracked ones that git does not ignore. Submodules, other repositories
inside the work tree and tracked files missing on disk are not read, and
`skipped` does not count them. Tracked names that the file system takes for
one file, as names that differ only in case on macOS, are read once, under the
first name git lists. Hard links are separate files, so a hard-linked file
tracked under two spellings is read under both. The rules are the
repository's own (`.gitignore`,
`.git/info/exclude` and a `core.excludesFile` in its configuration). Without
that setting the user's global ignore file counts, as for `git status`, but
not one named only in the system configuration. Nothing else of the user's
configuration applies. Without git on `PATH` (or with
the macOS `git` that only asks for the developer tools), outside a work
tree, or when the directory itself is ignored, the scan walks the directory
and reads ignored files too. A rule for the contents alone, such as `*` in the
directory's own `.gitignore`, does not make the directory itself ignored. The
repository is the one around the directory: an inherited `GIT_DIR`,
`GIT_WORK_TREE` or `GIT_INDEX_FILE` does not count. If git fails, or warns that
it cannot read a directory or an ignore file, the answer is `unknown`, never a
walk.

The scan uses the languages of `facts`. Files outside them count in
`unsupported_language` separately from `skipped`. The `--extensions` flag
also breaks down the table by suffix. XML omits both counts. For more languages try `alean rw DIR --clones`. The scan ignores
symlinks and, below the scan directory, directories named `.git`,
`.worktrees`, `target`, `node_modules`, `.venv` or `__pycache__`. It counts invalid UTF-8 file
paths in `skipped`, as well as selected files that exceed 8 MiB, contain
NUL or invalid UTF-8, or cease to be regular files.

Candidates need 40 normalized tokens. Type 3 compares one representative
per distinct body, longest first by normalized token count. Equal lengths
keep scan order. If a budget cuts the search short, the completed count
covers that longest-first prefix. Output pairs and their members still
follow scan order. The shorter needs at least 70% of the longer's length,
Jaccard similarity of five-token sets must reach 0.40, and twice the longest
common subsequence length divided by the sum of lengths must reach 0.80.
The index skips bodies outside the length range. Only visited entries
count toward the budget of 2 billion visits. The other limits are 128 million 64-bit word
operations and 10,000 near pairs. If a budget interrupts a comparison,
the partially processed body does not count toward `type3_compared`.
The table shows both counts when `type3_compared` is less than
`type3_candidates`. This sets `type3_capped` and retains exact groups
and a known answer.

Scan failure reasons are `expected a readable directory`, `cannot read directory`,
`cannot list directory`, `cannot read file type`, `cannot inspect source`,
`cannot read source`, `git-failed: ` with git's message, `truncated`
(30 seconds including git, 200,000 directory entries or listed files, 64 MiB of
file names, or a parser limit), `token-limit` (4 million tokens), `vocabulary-limit`
(65,536 distinct tokens), `python-indent-limit` (over 383 indent widths) and
`nesting-limit` (over 65,535 levels of syntax nodes).
