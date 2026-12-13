#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
scripts/check-versions.sh
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace -- --test-threads=2
scripts/smoke.sh "${CARGO_TARGET_DIR:-$PWD/target}/debug/alean"
scripts/test-install.sh
if command -v dash >/dev/null; then TEST_SHELL=dash scripts/test-install.sh; fi
scripts/test-launcher.sh
if command -v dash >/dev/null; then TEST_SHELL=dash dash scripts/test-launcher.sh; fi
