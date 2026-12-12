# agent-lean

`alean` is a standalone command line tool for any git repository. It needs no
agent-hub and no other tool from the same family. Its planned job is to list the
repository's marked shortcuts as data and to install, verify and run a pinned
ripwire engine. The specification is STAIxBWLB/agent-lean#1.

## Build

Requires Rust 1.93 (pinned in `rust-toolchain.toml`).

```sh
cargo build --release
./target/release/alean version
```

Run all checks (format, clippy with warnings denied, tests):

```sh
scripts/check.sh
```

## Commands

| Command | What it does |
| --- | --- |
| `alean version` | Prints the version and exits 0. |
| `alean debt [--json] [--marker WORD] [--age] [--fail-on empty]` | Lists the marked shortcuts (`ponytail:` by default) of the current git work tree. |
| `alean delta A..B [--quality] [--json]` | Facts about a committed range: files, dependencies added and removed, markers added and removed, and the engine's quality report. |
| `alean facts at <file>:<line> \| callers <symbol> \| callees <symbol> \| pr-context <base> [--root DIR]` | Checked facts from one run of the verified engine, always as `lean.facts/v1` JSON. |
| `alean engine status [--json]` | Reports whether a ripwire binary matching the compiled-in pin was found, and why other candidates were rejected. |
| `alean engine install` | Downloads the pinned ripwire release, checks the archive and binary hashes, and installs the binary and its LICENSE into the data directory. |
| `alean rw <arguments>` | Runs the verified engine with the arguments unchanged and returns its exit code. |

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

### `alean delta`

`alean delta A..B` reads only the two committed trees, with one `git rev-parse`,
one `git diff --raw --numstat -z -M` and one `git cat-file --batch`. Neither the
work tree nor the user's git configuration changes the result: the diff and the
blob reads run in a scratch git directory that borrows only the repository's
objects, so no configuration, gitattributes file, replace ref or promisor fetch
applies. The `rev-parse` that resolves the range also runs without replace refs,
a legacy graft file or lazy fetch. Every call runs with an empty protocol allow
list (`GIT_ALLOW_PROTOCOL`), so no git transport can reach a remote. A manifest
or code file that is a symlink or submodule on one side is listed as `unread`.
An empty side is `HEAD`; `A...B`, a negated side (`^X`) and the `:/text` form
(use `HEAD^{/text}`) are refused. Needs git 2.31 or later
(`rev-parse --path-format`); every guard above holds from that version on.

It reports the changed files with their line counts (`null` for a binary file),
dependencies added and removed per manifest (`Cargo.toml`, `package.json`,
`pyproject.toml`, where only `project.dependencies`, `project.optional-dependencies`
and `dependency-groups` are read, so `tool.poetry` or `tool.uv` tables are not
seen; a version change is not a new dependency; other known
manifests and a manifest that does not parse are listed as `unread`), and
`ponytail:` markers added and removed, compared as a multiset of text per file,
so a marker that only moved is neither. `--json` prints `lean.delta/v1`.

`--quality` runs the verified engine once as `--quality-delta=<base>..<head>`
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

`alean facts at <file>:<line>` names the definitions enclosing one line,
outermost first. `callers <symbol>` and `callees <symbol>` list the direct
edges, sorted by path, line and name, with `defs` (definitions the name
matched) and `floor` (the engine counts a lower bound). `pr-context <base>`
lists every symbol of each file changed since the merge base of `<base>` and
HEAD, whether or not the symbol itself changed; document headings are left out
and a deleted file has no rows. `base` is the merge base as a full hash, and the
engine's merge base, HEAD and direction (HEAD since the fork) are checked
against git's. `--root DIR` names the repository; the
file in `at` is relative to it.

Each call runs the verified engine once, from the repository root, with a 30 s
limit and an 8 MiB output limit; past either, the engine's whole process group
is killed. Its stderr is drained and never shown. Every field read from the
engine is checked (schema, echoed argument, counts against rows, paths relative
and inside the root); a failed check is `engine-output-unexpected`, never a
partial answer, and no engine text reaches the result. An answer the engine
paged, capped or trimmed is `truncated`. `symbol-not-found` means the engine
found no definition, not that none exists. The facts describe the files on
disk; `head` is the commit checked out, not a promise that the tree is clean.

Reasons: `engine-missing`, `not-a-git-work-tree`, `git-failed: <message>`,
`symbol-not-found`, `truncated`, `engine-timeout`, `engine-output-too-large`,
`engine-failed: exit <code>`, `engine-output-unexpected`. A symbol or base that
is empty, starts with `-` or holds a control character is a usage error. Exit 0
known, 3 unknown, 2 usage error.

### `alean engine status`

The engine is ripwire 0.7.1, pinned by the sha256 of its upstream release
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

`engine install` is the only network use in the tool. It downloads the pinned
archive from the upstream GitHub release with the system `curl`, checks its
sha256, unpacks only `ripwire` and `LICENSE` with the system `tar`, checks the
binary's sha256 and moves both into the data directory. Upstream skills and hook
scripts are not installed. A mismatch removes what was unpacked and exits 1.

`rw` runs the verified engine with the arguments unchanged: its output, exit
code and signals are the engine's own. The server modes (`--mcp`, `--lsp`,
`--listen`) are refused with exit 2; they belong to the warm server. Without a
verified engine it prints the install command and exits 3.

### `alean serve`

`alean serve` runs the warm engine server in the foreground, `alean serve status
[--json]` lists its engines (root, state, resident memory, idle time; `--json`
prints `lean.serve/v1`), and `alean serve stop` asks it to exit. There is one
server per user and `alean` version. It lives in `<data dir>/run` (mode 0700,
refused when it is a symbolic link, another user's or open to others); the
socket (mode 0600) is named after the `alean` version and the first 12 hex digits
of the engine pin, so two versions never talk to each other, and both sides
check that the peer runs as the same user. A lock file next to the socket, never
removed, decides which server runs: a second one exits 0, and only the holder
replaces a socket a killed server left behind.

A request is one JSON line, `{ "v", "root", "verb", "symbol" }`, with `verb` one
`uses` or `slice` (at most 64 KiB); the reply is `answer` with the engine's text
(at most 8 MiB), `cold` or `declined`. The two verbs map to the engine's
read-only tools of the same name; no request can name a tool, so the engine's tools
that edit files stay unreachable. The first request for a root is answered
`cold`; the second starts its engine (`--mcp --mcp-legend=inline` on a pipe,
resolved and verified as for `rw`) in the background. One engine runs at a time:
a new root stops the least recently used idle one. An engine above 512 MB of
resident memory after any reply is stopped and its root declined for the rest of
the server's life. The server exits after 5 minutes without a request; a killed
server closes the pipe, which ends its engine. A socket path too long for a Unix
socket means no server, and callers run one-shot. `facts` never asks the server.
The engine starts without any `RIPWIRE_*` variable, since the server outlives the
shell that started it.

`alean rw` asks the server only for `rw DIR --uses=SYMBOL` and `rw DIR
--slice=SYMBOL`, when stdout is not a terminal, no `RIPWIRE_*` variable is set
and `ALEAN_SERVER` is not `off`. Every other form, `--impact` included, runs
one-shot, and so does a `--uses=` symbol that contains `:` (a location or a
file-scoped name). A warm `--uses` answer is discarded and one-shot runs when the
directory contains C-family source files: the CLI adds alias and function-like
macro use sites that the MCP answer omits. An answer is also dropped when the repository's own git
configuration (`local` or `worktree` scope) sets a `filter.*` driver or
`core.fsmonitor`, because one-shot then writes to stderr, or when git cannot
tell. Only an `answer` is used, with the `root` attribute set back to the
directory as given; `cold`, `declined`, a timeout of 2 s or no server runs
one-shot, so stdout, stderr and exit code are the engine's own either way. A
client that finds no server starts one detached and does not wait for it.

`ALEAN_SERVER=off` turns the warm server off for every caller.

## License

MIT
