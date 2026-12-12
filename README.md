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

Further commands arrive with the remaining L1 tasks.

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

## License

MIT
