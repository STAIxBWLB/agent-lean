#!/bin/sh
# Run a released alean without an engine (spec #24, criterion 2).
#   scripts/smoke.sh <absolute path to alean>
# The four fact verbs, debt and delta answer; what needs the engine exits 3 and names the command
# that installs it.
set -eu
alean=${1:?absolute path to alean is required}
case $alean in /*) ;; *) echo "not an absolute path: $alean" >&2; exit 2 ;; esac
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# None of the caller's git settings: GIT_DIR of a hook would put the commits below in its repository.
git_env=$(awk 'BEGIN { for (name in ENVIRON) if (name ~ /^GIT_[A-Za-z0-9_]*$/) print name }')
# shellcheck disable=SC2086 # a list of variable names
unset $git_env GIT_DIR
export HOME="$work" XDG_CONFIG_HOME="$work/config" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
# No engine: not in a data directory, and alean's PATH holds git only.
export XDG_DATA_HOME="$work/data" XDG_CACHE_HOME="$work/cache"
mkdir "$work/bin" "$work/repo"
SMOKE_GIT=$(command -v git)
case $SMOKE_GIT in /*) ;; *) SMOKE_GIT=$PWD/$SMOKE_GIT ;; esac
export SMOKE_GIT
# shellcheck disable=SC2016 # for the wrapper to expand
printf '%s\n' '#!/bin/sh' 'exec "$SMOKE_GIT" "$@"' >"$work/bin/git"
chmod 755 "$work/bin/git"
run() { PATH="$work/bin" "$alean" "$@"; }
git() { "$SMOKE_GIT" "$@"; }
cd "$work/repo"

commit() {
  git add -A
  git -c user.name=smoke -c user.email=smoke@example.invalid commit -q -m "$1"
}
git init -q
[ "$(git rev-parse --absolute-git-dir)" -ef "$work/repo/.git" ] ||
  { echo "git does not use the repository in $work" >&2; exit 1; }
printf 'fn callee() {}\n\nfn caller() {\n    callee();\n}\n' >a.rs
commit one
printf '// ponytail: smoke\nfn added() {}\n' >b.rs
commit two

# answers TEXT ARGUMENTS...: exit 0 and TEXT in the output.
answers() {
  text=$1
  shift
  out=$(run "$@") || { echo "alean $*: exit $?" >&2; exit 1; }
  case $out in *"$text"*) ;; *) echo "alean $*: no $text in: $out" >&2; exit 1 ;; esac
}
# needs_engine ARGUMENTS...: exit 3 and the install command.
needs_engine() {
  status=0
  out=$(run "$@" 2>&1) || status=$?
  case $status:$out in
    3:*"alean engine install"*) ;;
    *) echo "alean $*: exit $status: $out" >&2; exit 1 ;;
  esac
}

answers 'alean ' version
answers '"instructionBlock":"alean-block.md"' manifest --json
answers '## agent-lean rules' block
answers '"name": "caller"' facts at a.rs:4
answers '"name": "caller"' facts callers callee
answers '"name": "callee"' facts callees caller
answers '"name": "added"' facts pr-context HEAD^
answers 'b.rs' debt
answers 'b.rs' delta HEAD^..HEAD
mkdir test
for name in one two; do
  printf 'fn %s() { run(1); run(2); run(3); run(4); run(5); run(6); run(7); run(8); }\n' "$name"
done >test/example.rs
answers '<group type="2"' test --clones
answers '"type2":1' clones test --json
needs_engine rw --version
needs_engine delta HEAD^..HEAD --quality
echo "smoke passed: $(run version)"
