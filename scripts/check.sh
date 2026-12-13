#!/usr/bin/env bash
set -euo pipefail
# Under a git hook, GIT_DIR would make the fixtures' git commands write to the hook's repository.
# shellcheck disable=SC2046 # a list of variable names
unset $(git rev-parse --local-env-vars)
cd "$(dirname "$0")/.."
scripts/check-versions.sh
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace -- --test-threads=2
for target in aarch64-apple-darwin x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu; do
  scripts/notices.py "$target" >/dev/null
done
scripts/test-install.sh
if command -v dash >/dev/null; then TEST_SHELL=dash scripts/test-install.sh; fi
scripts/test-launcher.sh
if command -v dash >/dev/null; then TEST_SHELL=dash dash scripts/test-launcher.sh; fi
