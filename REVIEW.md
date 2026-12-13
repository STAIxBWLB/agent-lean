# Review

- Compare the complete diff with the active phase spec issue. Name each acceptance criterion the PR claims and the test or recorded measurement that proves it.
- Important: a count, path or status in `lean.debt/v1` or `lean.engine/v1` that is guessed, silently dropped or differs between two runs on one tree. Unknown is stated with a reason.
- Important: a `lean.delta/v1` result that depends on the work tree, on the user's git configuration (renames, external diff, textconv, color, path quoting, gitattributes from any source, `core.bigFileThreshold`, replace refs, lazy fetch) or on the order of git's output; a dependency counted as added or removed for a version change; a marker counted as added or removed when it only moved; a blob read by path instead of by object id; more than the three git calls the spec names.
- Important: a `lean.facts/v1` field taken from the engine without a check (schema, echoed argument, counts against rows, paths relative and inside the root), a partial answer where the check failed, an answer the engine paged, capped or trimmed reported as `known`, or engine stdout or stderr text in a result or an error message.
- Important: an engine run in `facts` without the time and output limits, one that leaves a process of the engine's group running after a limit, or an engine started any other way than through `resolve` and `engine_command`.
- Important: in `crates/lean-code`, a definition or call reference that the change drops, adds or gives another kind without its line in the golden lists; a golden list written again without a stated reason for each changed line; a kind outside the list in the spec; a file with a supported extension left unread without a stated rule; a panic or an unbounded run on any input text.
- Important: a C build, a grammar or a query outside `crates/lean-code`, or `crates/lean-core` depending on it.
- Important: an engine quality run built in any form but `--quality-delta=<full base>..<full head>`, a partial or failed report shown as `known` or cached, a cache key that misses one of base, head, engine sha256, contract version and the acks file content, a cache entry used without checking its fields, or a cache write that can fail the command.
- Important: a changed meaning of a contract field without a new contract version.
- Important: an engine binary that runs without a sha256 match against the compiled-in pin table, that lies inside the git repository of the current directory (by the given name or the resolved path), or that a flag, environment variable or file selects.
- Important: a test-only pin table that a release build can reach.
- Important: network use anywhere other than `alean engine install` or `plugin/install.sh`, or an install that leaves files behind after a hash mismatch.
- Important: a hook that can fail a session, start a process, use the network or leak file content; a launcher that can run an `alean` inside the repository or loop; an `install.sh` that can leave a broken or mixed installation or skips a check; a bundled engine that is not byte-identical to the pin or is signed again; write permission outside the release job; an action not pinned by hash; a skill that tells an agent to change files or to read `unknown` as "none".
- Important: `alean rw` changing the engine's arguments, output or exit code, or letting a server mode through.
- Important: a dependency outside the spec's list, or a budget the spec sets that is exceeded or not recorded in the PR.
- Important: a site-specific hostname, address, account or person name, or an error message that omits the cause or the next step.
- Check that tests run offline against temporary directories.
- Do not report: formatting `rustfmt` enforces, naming preferences, `ponytail:` comments that state their ceiling and upgrade path, generated `Cargo.lock`. At most five nits.
