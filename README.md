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

Further commands arrive with the remaining L1 tasks.

## License

MIT
