#!/usr/bin/env bash
set -euo pipefail
# Under a git hook, GIT_DIR would make the fixtures' git commands write to the hook's repository.
git_env=$(awk 'BEGIN { for (name in ENVIRON) if (name ~ /^GIT_[A-Za-z0-9_]*$/) print name }')
# shellcheck disable=SC2086 # a list of variable names
unset $git_env GIT_DIR
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
cd "$(dirname "$0")/.."
scripts/check-versions.sh
python3 scripts/usage-report.py --self-check
scripts/test-l6.sh
scripts/test-l6-cases.sh
scripts/check-agents-size.sh
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace -- --test-threads=2
for target in aarch64-apple-darwin x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu; do
  notices=$(scripts/notices.py "$target")
  # Two that are in no dependency list: code copied into the standard library, and a crate in it.
  for name in "The Crossbeam Project Developers" "Amanieu d'Antras"; do
    case $notices in *"$name"*) ;; *) echo "no notice of $name for $target" >&2; exit 1 ;; esac
  done
done
scripts/test-install.sh
if command -v dash >/dev/null; then TEST_SHELL=dash scripts/test-install.sh; fi
scripts/test-launcher.sh
if command -v dash >/dev/null; then TEST_SHELL=dash dash scripts/test-launcher.sh; fi
