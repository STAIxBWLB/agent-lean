# Review

- Compare the complete diff with the active phase spec issue. Name each acceptance criterion the PR claims and the test or recorded measurement that proves it.
- Important: a count, path or status in `lean.debt/v1` or `lean.engine/v1` that is guessed, silently dropped or differs between two runs on one tree. Unknown is stated with a reason.
- Important: a changed meaning of a contract field without a new contract version.
- Important: an engine binary that runs without a sha256 match against the compiled-in pin table, that lies inside the git repository of the current directory (by the given name or the resolved path), or that a flag, environment variable or file selects.
- Important: a test-only pin table that a release build can reach.
- Important: network use outside `alean engine install`, or an install that leaves files behind after a hash mismatch.
- Important: `alean rw` changing the engine's arguments, output or exit code, or letting a server mode through.
- Important: a dependency outside the spec's list, or a budget the spec sets that is exceeded or not recorded in the PR.
- Important: a site-specific hostname, address, account or person name, or an error message that omits the cause or the next step.
- Check that tests run offline against temporary directories.
- Do not report: formatting `rustfmt` enforces, naming preferences, `ponytail:` comments that state their ceiling and upgrade path, generated `Cargo.lock`. At most five nits.
