# agent-lean

`alean` helps coding agents write less code. It gives them a short set of rules
(reuse before writing, the standard library before a dependency, the least code
that works) and the facts to follow them: who calls a symbol, which functions repeat,
what a change added, and which shortcuts the repository has marked. It is one binary, works in
any git repository, and needs no agent-hub and no other tool of that family. A
pinned [ripwire](https://github.com/redhat-et/ripwire) engine can be added for
the code map and the quality report; nothing else needs it.

## Install

Platforms: macOS arm64, Linux x64 and Linux arm64, with glibc 2.17 or later.

### Through agent-suite

Where [agent-suite](https://github.com/STAIxBWLB/agent-suite) manages the other
tools, install `alean` with it (agent-suite 0.1.26 or later carries it in its
catalog):

```sh
asuite install alean
```

`asuite update alean` then installs a newer release, and `asuite rollback alean`
switches back after such an update. The
plugin below looks in the data directory first, then on `PATH`. Without a
standalone copy it finds the link Suite made (`command -v alean` in your own
terminal shows it), so that directory must be on the agent's `PATH`. A standalone copy already in the data directory takes
precedence and keeps its own version; to hand that path to Suite, follow the
migration and its undo in agent-suite's README, section "Install alean on
request". Suite installs no engine and writes no instruction file. The Suite
launcher writes to Suite's store on every start, even for `alean version`, so a
sandboxed agent shell that cannot write there cannot run it; run `alean
version` in that shell to check, and use the standalone installer where the
store stays read-only.

### As a Claude Code plugin

```sh
claude plugin marketplace add STAIxBWLB/agent-lean
claude plugin install alean@agent-lean
```

The plugin holds no binary and downloads nothing by itself. Until `alean` is
installed, each new session says so. Ask the agent to run `alean version`; it
prints the one command to run in your terminal. After that the rules are given to
each session and each subagent, the agent's shell finds `alean`, and three skills
are available:

| Skill | What it does |
| --- | --- |
| `/alean:use` | Answers a question about the code with the right `alean` command. |
| `/alean:review` | Reviews one diff for code that need not exist. Changes nothing. |
| `/alean:audit` | The same for the whole repository. Changes nothing. |

For maintainers, [six worked examples](docs/lean-examples.md) show when to
reuse code, keep behavior separate or leave a change alone.

Enable one rules plugin per profile. The ponytail plugin gives each session
rules of its own; with both enabled and active (their default), sessions and
subagents get two sets.
Disable one of them in that profile, for example
`claude plugin disable ponytail@ponytail --scope user`.

### Without the plugin

With agent-suite, skip the download below: it would add a second copy that the
plugin prefers. Otherwise:

```sh
curl -fsSLO https://raw.githubusercontent.com/STAIxBWLB/agent-lean/main/plugin/install.sh
sh install.sh
```

For another agent, add the rules to its instruction file:
`alean block >> AGENTS.md`.

### The optional engine

```sh
alean engine install
```

`alean rw` and `alean delta --quality` run ripwire, which the archive does not
hold; without it they exit 3 and say what to do: this command, or first a data
directory outside the current repository. A quality report already in the cache
is still shown. On Linux the engine needs glibc 2.28 or later, and on x64 a CPU
with x86-64-v3 (AVX2).

### What the installer does

It downloads the release archive of its own version, checks its sha256, checks
that the new `alean` runs, and only then moves it and its licence into
`$XDG_DATA_HOME/alean` or `~/.local/share/alean`. It installs no engine and
leaves one that is already there alone. A failure leaves the old installation as
it was. Running a newer `install.sh` is the way to update. It
needs no root and changes no shell profile, so add the `bin` directory there to
your `PATH` if you want `alean` in your own shell. `sh install.sh <archive>`
installs a downloaded archive with its `.sha256` file next to it, without
network. If a browser downloaded the archive on macOS, the first start of `alean`
opens a window that asks whether to open it, and the command waits until you
choose "Open"; an archive that `install.sh` downloads opens no window.

The checksum comes from the same release as the archive: it catches a damaged
download, not a replaced release. To check that an archive was built by this
repository's release workflow:

```sh
gh attestation verify alean-v0.12.0-aarch64-apple-darwin.tar.gz --repo STAIxBWLB/agent-lean \
  --signer-workflow STAIxBWLB/agent-lean/.github/workflows/release.yml
```

To remove a standalone installation, delete that directory and the cache in
`$XDG_CACHE_HOME/alean` or `~/.cache/alean` (the cache can be deleted at any
time). Remove the `## agent-lean rules` section from every instruction file you
added it to. If you use the plugin, also run:

```sh
claude plugin uninstall alean@agent-lean
claude plugin marketplace remove agent-lean
```

## Commands

The [JSON contract reference](docs/contracts.md) lists fields, reasons, limits
and exit codes for each command that returns a versioned answer.

| Command | What it does |
| --- | --- |
| `alean version` | Prints the version and exits 0. |
| `alean clones [DIR] [--json] [--extensions] [--limit N] [--offset N]` | Finds duplicate and similar functions without an engine. `alean DIR --clones` gives the XML view. |
| `alean debt [--comments] [--json] [--marker WORD] [--age] [--fail-on empty]` | Lists the marked shortcuts (`ponytail:` by default) of the current git work tree. |
| `alean delta A --worktree [--comments] [--json]` | Compares commit A directly with files on disk, including nonignored untracked files. |
| `alean delta A..B [--comments] [--quality] [--json]` | Facts about a committed range: files, dependencies added and removed, markers added and removed, and with `--quality` the engine's quality report. |
| `alean facts at <file>:<line> \| callers <symbol> [--in FILE] [--limit N \| --all] [--calls] \| callees <symbol> [--in FILE] [--all] \| pr-context <base> [--changed-lines] [--rev COMMIT] [--root DIR]` | Code facts read from the files git tracks or from a commit, always as `lean.facts/v1` JSON. |
| `alean facts pr-context BASE [--rev HEAD] --changed-lines [--root DIR]` | Definitions spanning an added or replaced line on disk or at the specified commit, compared with the merge base. |
| `alean engine status [--json]` | Reports whether a ripwire binary matching the compiled-in pin was found, and why other candidates were rejected. |
| `alean engine install` | Downloads the pinned ripwire release, checks the archive and binary hashes, and installs the binary and its LICENSE into the data directory. |
| `alean rw <arguments>` | Runs the engine, once installed, with the arguments unchanged and returns its exit code. |
| `alean block` | Prints the rules for an `AGENTS.md` or `CLAUDE.md` file. |
| `alean hook session-start \| subagent-start` | Prints the same rules as Claude Code hook output. The plugin calls it. |

### `alean clones`

```sh
alean test --clones                  # XML groups in the test directory
alean clones test                    # the same findings as text
alean clones test --json --limit 10  # the first ten groups
alean clones                         # search the current directory
```

`test` is a directory. Use `tests` or another path if that is where the code
lives. Both forms read the directory on disk, including untracked files. In a
Git work tree they leave out what Git ignores, by the repository's rules or
your global ignore file. Name an ignored directory to scan it
anyway. They need neither Git nor ripwire: outside a work tree, or without
Git, ignored files are read too. Paths in the result are relative to that
directory, with one-based lines. Use `--offset N` to skip groups. The default page and
`--limit 0` show up to 80 groups. Totals cover the full scan.

The JSON field `unsupported_language` counts files the scan reached outside
the supported languages, including documents. The table reports nonzero
counts. Use `alean clones DIR --extensions` to break down the total by
suffix, or add `--json` for `unsupported_extensions`. For Swift and other
languages, try `alean rw DIR --clones`.

The detector reads named functions and methods in the same languages as
`facts`. It ignores comments and spacing, normalizes identifiers and literals,
and keeps operators and control flow. It also considers the structure inside
template strings, common in tests that generate programs. Anonymous callbacks
are outside the scan. A candidate can span languages.

- **Type 2** groups share a normalized body of at least 40 tokens.
- **Type 3** pairs compare one representative per distinct body. The shorter
  must have at least 70% of the longer body's token count. The two sets of
  five-token sequences must have a Jaccard similarity of at least 0.40. A pair
  needs a score of at least 0.80, twice the longest common subsequence length
  divided by the two token counts added together.
- Groups linked by a shared member have the same `gid`. For each cluster,
  `dup_loc` counts the lines of all members except one longest member.
  `total_loc` includes short functions. These are function spans, so nested
  definitions can overlap. Inspect both bodies before extracting a helper.

The directory-first XML view uses `lean.clones/v1`, with `group` elements and
`f` members carrying `n` (name) and `p` (path and line). Both forms accept
`--json` for structured members and counts. The native detector can differ
from [ripwire](https://github.com/redhat-et/ripwire/blob/v0.7.1/src/clones.h)
in parsing, tokenization and candidate selection. For upstream output, including
its idiom and exemption labels, use `alean rw test --clones` with the engine.

To see only the groups that cover one source line, filter the JSON. A `--limit`
above the number of groups returns them all from one scan. This needs Bash and
`jq`. The path is the one `clones` prints, relative to the scanned directory:

```bash
set -o pipefail
alean clones crates --json --limit 1000000 |
  jq -c --arg path lean-cli/tests/delta.rs --argjson line 540 '
    if .status != "known" then . else
      {status, root, files, skipped, floor, type3_capped, has_more,
       type3_compared, type3_candidates,
       groups: [.groups[] | select(any(.members[];
         .path == $path and .line <= $line and $line <= .end_line))]}
    end'
```

Each group keeps all its members, so the counterpart is there. An empty
`groups` means no reported match at that line, never that the code is unique:
the file may be skipped, absent or too short to compare. A failed scan stays
`unknown` with exit 3. A match is no reason to merge by itself. The two tests
found here share their shape, but one checks an unread dependency manifest and
the other unread markers, so both stay.

The root must be a directory. Its parent path resolves normally. The scan
rejects a symlink as the root and skips links inside it, along with directories named `.git`, `.worktrees`, `target`,
`node_modules`, `.venv` and `__pycache__`. In a Git work tree it also leaves out
submodules and other repositories inside it. The `skipped` count includes invalid
UTF-8 paths and supported files that contain a NUL, exceed 8 MiB or are not
UTF-8. Counts are lower bounds. `capped` describes paging, while
`type3_capped` means the near-match search stopped at a budget of 2 billion
index visits, 128 million 64-bit word operations or 10,000 pairs.
`type3_compared` counts fully compared functions out of `type3_candidates`,
one per distinct normalized body. The search compares the longest bodies
first by token count, breaking ties in scan order. It skips index entries
outside the allowed length range without spending the visit budget.
If the search stops early, the table shows both counts. Narrow the directory
to search further. Exact groups are still shown.
A missing directory, read failure, Git failure, parser limit or exhausted input
budget (30 seconds, 200,000 entries or 4 million tokens) gives exit 3 and
`unknown` in JSON. Both JSON answers include the requested `root`. A write
failure also gives exit 3. Exit 0 includes scans with no matches. Invalid
arguments give exit 2.

### `alean debt`

Reads the files git tracks (`git ls-files`) from disk; it needs no engine and no
network. A marker is `<word>:` right after a comment leader (`//`, `/*`, a
line-leading `*`, `#`, `--`, `<!--`), or, in a code file, later in a comment
that starts at the line start or after whitespace. Every other occurrence is a
mention: counted and located, without text. Binary files and files over 8 MiB
are skipped and listed with the reason.

`--json` prints the `lean.debt/v1` contract, byte-stable for one tree. Exit
codes: 0 known, 3 unknown (for example outside a git work tree), 2 usage error,
1 only with `--fail-on empty` when a marker has no text. `--age` adds the
commit and age in days of each marker from `git blame`.

Use `alean debt --comments` to restrict markers to comments. Rust uses
a lexical scan that skips literals and tracks nested block comments.
JavaScript, TypeScript, Python, Go and shell use their syntax trees.
If a parse fails, line rules apply and fallback markers are listed.
A line with only a literal example stays a mention. A real marker later on
that line counts. The default scan still accepts examples inside strings.

Other files, including prose, keep the line rules. Check the listed fallback
paths (`comments.unsupported_files` in JSON) before treating their markers
as comments. With `--comments --fail-on empty`, an empty marker in a verified comment
exits 1 even if other files have empty markers. If only fallback markers
are empty, the known ledger exits 3. Otherwise a known ledger exits 0.

### `alean delta`

Run `alean delta HEAD --worktree` to review local changes. The comparison
uses the staged blob for paths Git considers unchanged, including sparse
paths, and reads edits and nonignored untracked files from disk. Nested
untracked repositories are left out. Built-in line ending conversion applies.
External filters never run. If a tracked file with a filter loses its index
stat match, even a timestamp change can require cleaning to distinguish it
from an edit. The snapshot returns `unknown` and names the first such file.
Run `git status` to refresh an unchanged file. If you intend to stage an
edit, run `git add -- <file>`. Retry the query to read the indexed blob.
See the [snapshot rules](docs/contracts.md#leandelta).
It uses a disposable index and object store. Only this mode emits
`worktree: true` and sets `head` to `WORKTREE`. It skips the quality cache
and rejects `--quality`. Use a committed range for engine quality.

`alean delta A..B --comments` applies the same scan to changed blobs on
both sides. It lists fallback paths from either revision even when the
marker text is unchanged. Only `--comments` adds the coverage object.

`alean delta A..B` reads only the two committed trees, with one `git rev-parse`,
one `git diff --raw --numstat -z -M` and one `git cat-file --batch`. Neither the
work tree nor the user's git configuration changes the result: the diff and the
blob reads run in a scratch git directory that borrows only the repository's
objects, so no configuration, gitattributes file, replace ref or promisor fetch
applies. The `rev-parse` that resolves the range also runs without replace refs,
a legacy graft file or lazy fetch. Git calls in `debt`, `delta` and `facts`
ignore system and global configuration and environment settings
(`GIT_CONFIG_PARAMETERS`, `GIT_CONFIG_COUNT`) with one exception. Disk
snapshots for `delta --worktree` and unpinned `pr-context` consult global
configuration only to locate `core.excludesFile`. The repository setting
takes precedence. If neither sets it, Git uses `$XDG_CONFIG_HOME/git/ignore`
or `~/.config/git/ignore`. A failed lookup yields `unknown`. No global
`safe.directory` entries pass on: on a git with the ownership check (2.35.2
and later, or one with it backported) a repository owned by another user that git
finds by discovery fails the check, and the command reports `unknown`, unless git
accepts it on its own (as root under `sudo`, the owner `SUDO_UID` names); a git
without the check, or a repository named through `GIT_DIR`, skips it. To trust
such a repository, list it in `ALEAN_SAFE_DIRECTORY` (#70), separated like `PATH`:
each absolute path, or `*` for every repository, becomes a `safe.directory` entry
of git's command-line configuration (a relative or empty entry is left out), and the
variable itself does not pass on to git. A list too large for the system's limit on
the environment leaves git unstarted: the reason is `git-failed: cannot start git:`
with the system's error. Git honors the entries from 2.38. On 2.35.2 to 2.37
the repository stays refused. Use the physical work tree root as shown by
`git rev-parse --show-toplevel`, without a trailing slash.
Git 2.38 through 2.46 compares the spelling, so a
symlink component or trailing slash can cause a refusal. From Git 2.46,
a trailing `/*` trusts a subtree. From Git 2.38 a bare repository is used
only when named (`safe.bareRepository=explicit`),
so discovery never opens one found inside a work tree: run in the work tree, or
give that to `facts --root`. Since `HOME` points away from the
user's files, a repository setting that names a file under `~` (such as
`blame.ignoreRevsFile` for `debt --age`) finds none. The engine that `--quality` runs on a
cache miss starts git itself and gets the same environment, but keeps `HOME` and
`XDG_CONFIG_HOME`: on git before 2.32, which ignores `GIT_CONFIG_GLOBAL`, it still reads
the global file there, and a report it cached then stays after a git upgrade: remove
`~/.cache/alean/delta` (or `$XDG_CACHE_HOME/alean/delta`) to compute it again. It also reads the trees as `delta` does: without replace refs or a
graft file, and with no attributes but the repository's own (no `core.attributesFile`,
system file or `GIT_ATTR_SOURCE`): an `export-ignore` of the user's own drops no file
from its `git archive`, and a repository's `tar.umask` leaves the extracted files
writable (`0022`). Each run gets a `TMPDIR` of its own, removed after it, so the
engine reuses no base snapshot that `alean rw` left there with the user's settings.
Of the engine's own `RIPWIRE_*` variables only the two memory limits reach it here
(`RIPWIRE_MAX_MEMORY`, `RIPWIRE_MEM_BUDGET_MB`), since others can move that directory or
drop rows. `alean rw` still passes them all on.
A report cached by an alean that ran the engine with those settings carries an older
contract version and is not read. The cache key leaves out the repository's own
attributes (`.git/info/attributes`): after changing them, remove the cache as above. Every git call alean makes itself runs with an empty protocol
allow list (`GIT_ALLOW_PROTOCOL`), so no git transport can reach a remote, and without
`GIT_TRACE*`, since alean reads git's messages; the engine sets its own allow list,
which admits no transport either. A miss names its side by what
`rev-parse` resolved before it, not by git's message (#71). A manifest
or code file that is a symlink or submodule on one side is listed as `unread`.
An empty side is `HEAD`; `A...B`, a negated side (`^X`) and the `:/text` form
(use `HEAD^{/text}`) are refused. Needs git 2.31 or later
(`rev-parse --path-format`); the ownership check and `safe.bareRepository` hold
from the versions named above.

It reports the changed files with their line counts (`null` for a binary file),
dependencies added and removed per manifest (`Cargo.toml`, `package.json`,
`go.mod` require paths, static `Package.swift` package URLs or paths,
`pyproject.toml`, where only `project.dependencies`, `project.optional-dependencies`
and `dependency-groups` are read, so `tool.poetry` or `tool.uv` tables are not
seen; a version change is not a new dependency; other known
manifests including dynamic `Package.swift` declarations and a manifest that does not parse are listed as `unread`), and
`ponytail:` markers added and removed, compared as a multiset of text per file,
so a marker that only moved is neither. `--json` prints `lean.delta/v1`.

For changed `.sql` migrations, check `sql.added`, `sql.removed` and
`sql.unread` for table, view and index statements. A removed DROP means
the migration no longer contains that statement. A file marked `partial-sql`
can still have rows. For example, a migration that creates a table and inserts
seed data reports the table and flags the gap. Ambiguous boundaries make the
whole file unread. The comparison never connects to a database.

`--quality` needs the optional engine unless the report is in the cache. It runs
the verified engine once as `--quality-delta=<base>..<head>`
with the two full hashes (never the form without a range, which can rewrite a
baseline file in the work tree), within 30 s and 8 MiB, and adds its report:
`regressions`, `gating`, `minor` and one row per finding the change made worse
(`kind`, `symbol`, `path`, `line`, `was`, `now`, `severity`, `origin`). Engine
exit codes 0 and 2 are both a report; the report is checked (schema, both
hashes, counts against rows, paths inside the root) or the part is `unknown`.
A report the engine marks as narrowed (kinds skipped, changed-files ingest, a
memory stop, unread history, ack facts skipped) is `unknown` with
`engine-partial: <why>` and is never cached. The cache is read without the
engine; the engine is resolved only to compute.
Check `quality.unscanned_langs` (defect-shape), `quality.api_unread` and
`quality.coupling_unread_for_lang` for languages missed by individual checks.
A known report with no rows does not prove those checks ran.
A report is cached in `$XDG_CACHE_HOME/alean/delta` (or `~/.cache/alean/delta`),
one file per key over base, head, the engine's sha256, the contract version and
the content of `.ripwire_quality_acks` (or its absence); entries are checked
when read, written under a temporary name and renamed, mode 0600, at most 512.
A timed-out or failed run is never cached, and a cache that cannot be written
does not fail the command. Without `--quality` the cached report is shown, or
`unknown` with `not-computed`; `cached` is the only field that differs between
two runs on one range. Exit 0 known, 3 unknown (also when `--quality` was given
and its part is unknown), 2 usage error.

### `alean facts`

Reads Rust, TypeScript, JavaScript, Python, Go and shell without an engine
or network. Python includes `.pyi` stubs. A stub and its implementation
can both define the same name, making calls ambiguous. Shell includes `.sh`,
`.bash` and extensionless files starting with a sh or bash shebang such as
`#!/bin/sh` or `#!/usr/bin/env bash`. The reader never runs the script.

| What you need | Command |
|---|---|
| Native definitions and calls in Rust, JS/JSX, TS/TSX, Python, Go or shell | `alean facts callers NAME --calls` |
| Swift, C, C++, Objective-C, Java, Kotlin, C#, Ruby, PHP and other engine languages | `alean rw . --callers=NAME` or `alean rw . --callees=NAME` |
| Reasons files are missing from the engine index | `alean rw . --skipped` |
| Changed SQL tables, views and indexes | `alean delta HEAD^..HEAD --json` |

The engine also reads configuration keys, Markdown headings and Protobuf
declarations. A symbol in the map does not guarantee any call information.
Use `alean rw --help` for the pinned engine's language list.

`alean facts at <file>:<line>` names the definitions enclosing one
line, outermost first. `callers <symbol>` and `callees <symbol>` list the direct
edges, sorted by path, line and name, with `defs` (definitions of that name).
`pr-context <base>` lists every definition in each file changed since the merge
base of `<base>` and HEAD, whether or not the definition itself changed; a
deleted file has no rows. `base` is the merge base as a full hash. `--root DIR`
names the repository; the file in `at` and `--in` is relative to its top
directory.

A Rust trait signature and its implementation count separately.
In JS, TS and TSX, `{ run: () => work() }` defines a function named `run`.
Its body can also appear in clone results.

To distinguish definitions of `run`, use `Job.run`, `Job::run` or `Job#run`.
All three select the same owner. Both edge queries accept `--in FILE` to
restrict the definitions counted in `defs`. Calls can still cross files.
Rust raw identifiers retain their `r#` prefix, as in `r#match` or
`Job::r#match`. For an owner literally named `r`, use `r.name` or `r::name`.

```sh
alean facts callers Job.run --in src/job.rs
alean facts callees Job::run --rev HEAD
alean facts callers --in src/job.rs run
```

For a qualified name or `--in`, `definitions` gives the path, inclusive line
range, kind and owner of each match. Each `symbols` row also has an `owner`,
as it does for `at`. This is the nearest enclosing type or module, or `null`
at top level. Rust methods use the implementing type, including in
`impl<T> Trait for Job<T>`. Go methods use the declared receiver type.
Only one owner is matched. The reader recognizes explicit qualifiers and
self calls. For a plain call through a top-level named import such as
`use db::save as put`, `import { save as put }` or `from db import save as put`,
the lookup keeps `put` and can also find `save`. Both matches are ambiguous
unless JavaScript or TypeScript `callers` can identify the definition of
`save` as described below. The reader cannot infer variable types, follow
re-exports or distinguish overloads by signature.

When `callers` or `callees` finds no definition, it returns `unknown` with
`symbol-not-found` and `skipped` counts, even for a bare name. If
`skipped.unsupported_language` is positive, an unread file may define the
name. Try `alean rw . --callers=NAME` with the optional engine, which reads
more languages. An incomplete lookup omits `skipped`.

Use `alean facts callers NAME --extensions` to see which file types were
left out. This flag works with every facts verb. A completed scan includes
`skipped` and a top-level `unsupported_extensions` object. For example,
`{".swift":2,"(none)":1}` counts two Swift files and one file with no
extension. The counts describe only the paths reached by that query.

A bare name without `--in` omits `owner` and `definitions`. When a definition
is found, the answer also omits `skipped` unless you use `--calls`, `--extensions` or a file
was nested too deep to read (`skipped.nesting`). A bounded caller result can
still include `total` and `has_more`.

For line-level review, run `alean facts pr-context BASE --changed-lines`.
Both this and plain `pr-context` compare the merge base of BASE and HEAD
with files on disk, including nonignored untracked files. Both report
`skipped` on disk. Add `--rev COMMIT` to use that commit instead of HEAD
and its committed files instead of disk. The line filter uses zero lines
of context and exact rename
detection (`-M100%`). An added file or a rename with edits counts as new content.
Exact renames, deleted files and deletion-only hunks contribute no lines.

The response echoes `query.scope = "changed-lines"`. A known answer has
`floor = true` and lists each matching definition once, ordered by
`(path, line, name, kind, end_line)`. Both line numbers are inclusive.
An edit inside a nested definition can select it and its enclosing definitions.
An edit outside all definitions produces no row, including no file-scope row.
An empty result cannot establish that a file was untouched.

For this scope, `skipped` counts changed head paths once each by the first
applicable rule. `unsupported_kind` counts non-regular files, `encoding` counts
non-UTF-8 names, `unsupported_language` counts files outside the supported languages,
`size` counts blobs over 8 MiB, `encoding` also counts non-UTF-8 content,
and `python_indentation` counts Python sources with more than 383 indent widths.
`nesting`, present only when not zero, counts files nested deeper than 65,535
syntax nodes.
The CLI applies no row or output cap. A failed diff, missing required object or
invalid hunk yields `unknown` without rows or skip counts. The 30-second deadline
takes precedence and yields `unknown` with reason `truncated`.

`callers` keeps every unambiguous row and the first 100 ambiguous rows
in path and line order. Use `--limit N` to change that count (zero keeps
only unambiguous rows) or `--all` to retrieve every row. When rows are
left out, stderr says how many and the answer includes `has_more: true`
and `total` counting both kinds before the limit.

`callers SYMBOL --calls` adds the lines of the calls to each row, as
`"calls": [{"line": 5, "ambiguous": false}]`. A call outside any definition has
a `<file-scope>` row whose `line` is 1, so `calls` is where its place is. A row
gives the first 20 lines and, when there are more, `calls_total`. `--all` gives
every line. With `--calls`, a bare lookup reports `skipped` even when it finds
the definition but no callers. To check that a test calls a symbol, compare
the paths with your own list of test files. The answer does not say that the
test ran or what it checks.

A called name that many definitions share says little about what is called. When
`callees` has more than 5 ambiguous rows of one name, it leaves them out and
names it once in `omitted`, as `{"name": "get", "defs": 218}` with the number of
rows left out; the field is absent when nothing was. A row with `ambiguous: false`
always stays. `--all` gives every row. `query.in` echoes the normalized
file path when `--in` is set.

Edges match names within a language. TypeScript and JavaScript count as one.
A receiver or multiple definitions normally make a call ambiguous.
`callees` prefers same-file definitions for a plain call or a call on the
object itself (`self.f()`, `this.f()`).

In JavaScript and TypeScript, `callers` can identify a plain call even when
several files define the name. The called name must have one binding and no
reassignment anywhere in the calling file. A top-level definition in that
file or a relative named import of an exported definition can settle the
call. A match has `ambiguous: false` and survives `--limit 0`. With `--in`,
a call settled on another file is left out. See the
[caller rules](docs/contracts.md) for path and export limits.

Only known answers to `callers`, `callees` and `pr-context --changed-lines`
carry `floor = true`. Rows can be missing, so an empty list cannot prove absence.
Every facts answer identifies the reader in `engine` as `"native <version>"`.

Except for `pr-context` and explicit `at` paths, disk queries use tracked files.
`head` is the commit checked
out, not a promise that the tree is clean. With `--rev COMMIT` they are the files
of that commit, read from git's objects, and the work tree is neither read nor
written. Left out are symlinks, files over 8 MiB, files whose text or name is not
UTF-8, Python files with more than 383 indent widths, and files nested deeper
than 65,535 syntax nodes.

On `symbol-not-found`, `callers` and `callees` also write to stderr. The first
line gives the number of calls found by that name, a lower bound. If there are
some, the name may come from a package or may have been removed. For `A.run` the
count is of every call to a `run`, so the calls can also belong to another owner,
and with `--in` the definition can be in another file. The second line lists up
to five defined names that are close in spelling. It is missing when there are
none and when there was no search: the name has one character or more than 64
bytes, or less than the 500 ms of a search is left for the answer. When the
search runs out of its 500 ms, the line says that instead.

The JSON has the same hints after `reason`, so they are not lost with stderr.
`calls_by_name` is the number of calls, a lower bound. `similar` lists the close
names and is absent when there are none or there was no search.
`similar_complete: false` says that the search ran out of time, so close names
may exist that the answer does not give. The exit code stays 3.

Reasons: `not-a-git-work-tree`, `git-failed: <message>`, `symbol-not-found` (no
definition found, with `--in` in that file, not that none exists), `file-not-read` (`at` on a file that is
missing, in another language or left out), `file-unreadable: <file>: <message>` (a
file that is there and cannot be read), `truncated` (30 s passed; never a
partial answer). A symbol, base or commit that is empty, starts with `-` or holds
a control character is a usage error. Exit 0 known, 3 unknown, 2 usage error.

### `alean engine status`

The engine is ripwire 0.7.3, pinned by the sha256 of its upstream release
archive and of the `ripwire` binary, for macOS arm64, Linux x64 and Linux arm64.
Candidates are the data-directory binary (`$XDG_DATA_HOME/alean/bin/ripwire` or
`~/.local/share/alean/bin/ripwire`), then `ripwire` on `PATH`. A candidate is
used only when its hash matches the pin and it is not inside the repository you
are in, by the name given or by its resolved path (a repository you only name in
the arguments of `alean rw` is not checked). A match is remembered per
file identity, so later calls cost a `stat`. Rejections are reported as
`hash-mismatch`, `inside-repo`, `unsupported-platform` or `not-found`. No
variable, flag or file selects another binary or pin. `--json` prints the
`lean.engine/v1` contract. Exit 0 when a verified engine was found, 3 otherwise.

### `alean engine install` and `alean rw`

The release archive holds no engine; `engine install` fetches it and is the only
network use in the tool. It downloads the pinned
archive from the upstream GitHub release with the system `curl`, checks its
sha256, unpacks only `ripwire` and `LICENSE` with the system `tar`, checks the
binary's sha256 and moves both into the data directory. Upstream skills and hook
scripts are not installed. A mismatch removes what was unpacked and exits 1.

`rw` runs the verified engine with the arguments unchanged: its output, exit
code and signals are the engine's own. The server modes (`--mcp`, `--lsp`,
`--listen`) are refused with exit 2; `alean` runs the engine one-shot only. Without a
verified engine it prints what to do, as a rule the install command, and exits 3.

### `alean block` and `alean hook`

Both give the same fixed text, at most 1,024 bytes. `hook` prints nothing when
the rules are already in an instruction file, that is, when one of these has the
exact line `## agent-lean rules`: `AGENTS.md` or `CLAUDE.md` in the current
directory or a parent up to the repository root, `$CLAUDE_CONFIG_DIR/CLAUDE.md`
or `~/.claude/CLAUDE.md`. Imports (`@file`) are not followed. A file that is
missing, unreadable, a symlink or over 1 MiB counts as "no rules". A hook always
exits 0, starts no process, runs no engine and uses no network.

## Build from source

Requires Rust 1.93 (pinned in `rust-toolchain.toml`).

```sh
cargo build --release
./target/release/alean version
```

Run all checks (format, clippy with warnings denied, tests):

```sh
scripts/check.sh
```

## Credits

- [ponytail](https://github.com/DietrichGebert/ponytail) (MIT, Copyright (c)
  2026 DietrichGebert): the `ponytail:` marker, the idea of the rules and the
  review vocabulary (`delete`, `stdlib`, `native`, `yagni`, `shrink`). The full
  notice is in `plugin/LICENSE`.
- [ripwire](https://github.com/redhat-et/ripwire) (Apache-2.0): the optional
  engine, and the model for which definitions and calls `alean facts` finds.
- [tree-sitter](https://github.com/tree-sitter/tree-sitter) and its grammars for
  Rust, TypeScript, JavaScript, Python, Go and shell (all MIT): the parsers behind
  `alean facts`.

The specifications are STAIxBWLB/agent-lean#1, #8, #15, #24, #32 and #39.

## License

MIT

The `LICENSE` in a release archive also holds the notices of the software linked
into `alean`, collected by `scripts/notices.py`.
