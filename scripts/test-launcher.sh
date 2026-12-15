#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
root=$(pwd -P)
launcher=$root/plugin/bin/alean
shell=${TEST_SHELL:-/bin/sh}
case $shell in
  */*) ;;
  *) shell=$(command -v "$shell") ;;
esac

base=${TMPDIR:-/tmp}
work=$base/alean-launcher-test-$$
repo_test=$root/.test-launcher-$$
[ ! -e "$work" ] && [ ! -e "$repo_test" ] || exit 1
mkdir -p "$work" "$repo_test" "$work/empty" "$work/home" "$work/cwd"
work=$(CDPATH= cd -P "$work" && pwd -P)
repo_test=$(CDPATH= cd -P "$repo_test" && pwd -P)
failures=0
sys_path=/usr/bin:/bin
trap 'rm -rf "$work" "$repo_test"' 0
trap 'exit 1' HUP INT TERM

check() {
  label=$1
  if [ "$2" = yes ]; then
    printf 'ok: %s\n' "$label"
  else
    printf 'not ok: %s\n' "$label" >&2
    failures=$((failures + 1))
  fi
}

make_echo_binary() {
  mkdir -p "${1%/*}"
  cat >"$1" <<'EOF'
#!/bin/sh
printf '%s\n' "$LABEL" >"$CALL_LOG"
printf '<%s>\n' "$@" >>"$CALL_LOG"
EOF
  chmod 755 "$1"
}

run_missing() {
  directory=$1
  path=$2
  log=$3
  : >"$log"
  if (cd "$directory" && HOME="$work/home" XDG_DATA_HOME="$work/empty-xdg" \
    CALL_LOG="$log" LABEL=unexpected PATH="$path" "$shell" "$launcher" version \
    >"$work/out" 2>"$work/err"); then
    status=0
  else
    status=$?
  fi
  [ "$status" -eq 3 ] && ! grep -q unexpected "$log" 2>/dev/null
}

no_binary_path=$work/empty:$sys_path
if (cd "$work/cwd" && HOME="$work/home" XDG_DATA_HOME="$work/no-xdg" CLAUDE_CONFIG_DIR="$work/no-config" \
  PATH="$no_binary_path" "$shell" "$launcher" hook session-start \
  >"$work/out" 2>"$work/err"); then status=$?; else status=$?; fi
expected='{"systemMessage":"alean is not installed. Ask for `alean version` to be run; it prints the install command."}'
check "missing binary session-start fallback" "$( [ "$status" -eq 0 ] && [ "$(cat "$work/out")" = "$expected" ] && [ ! -s "$work/err" ] && [ ! -e "$work/no-xdg" ] && [ ! -e "$work/no-config" ] && [ ! -e "$work/home/.local" ] && [ -z "$(ls -A "$work/cwd")" ] && echo yes || echo no )"

if (cd "$work/cwd" && HOME="$work/home" XDG_DATA_HOME="$work/no-xdg" CLAUDE_CONFIG_DIR="$work/no-config" PATH="$no_binary_path" \
  "$shell" "$launcher" hook subagent-start >"$work/out" 2>"$work/err"); then status=$?; else status=$?; fi
check "missing binary subagent-start is silent" "$( [ "$status" -eq 0 ] && [ ! -s "$work/out" ] && [ ! -s "$work/err" ] && [ ! -e "$work/no-xdg" ] && [ ! -e "$work/no-config" ] && [ -z "$(ls -A "$work/cwd")" ] && echo yes || echo no )"

if (HOME="$work/home" XDG_DATA_HOME="$work/no-xdg" PATH="$no_binary_path" \
  "$shell" "$launcher" version >"$work/out" 2>"$work/err"); then status=0; else status=$?; fi
expected_error="alean is not installed. Run: sh '$(printf '%s' "$root" | sed "s/'/'\\\\''/g")/plugin/install.sh'"
check "missing binary normal command exits 3" "$( [ "$status" -eq 3 ] && [ ! -s "$work/out" ] && [ "$(cat "$work/err")" = "$expected_error" ] && echo yes || echo no )"

# The printed command is pasted into a shell, so it must work for any path.
# shellcheck disable=SC2016 # the characters themselves
odd=$work/'it'"'"'s "a" $HOME `id` \ ''*'"'
"
mkdir -p "$odd/bin"
cp "$launcher" "$odd/bin/alean"
printf 'printf "stub ran\\n"\n' >"$odd/install.sh"
mkdir -p "$work/link-bin"
ln -s "$odd/bin/alean" "$work/link-bin/alean"
# The last one is the link again, named by way of the directory the shell is in.
for called in "$odd/bin" "$work/link-bin" /proc/self/cwd; do
  [ -e "$called" ] || continue
  if (cd "$work/link-bin" && HOME="$work/home" XDG_DATA_HOME="$work/no-xdg" PATH="$no_binary_path" \
    "$shell" "$called/alean" version >"$work/out" 2>"$work/err"); then status=0; else status=$?; fi
  sed 's/^alean is not installed. Run: //' "$work/err" >"$work/pasted"
  check "printed install command is safe to paste (${called##*/})" "$( [ "$status" -eq 3 ] && [ "$("$shell" "$work/pasted" 2>&1)" = "stub ran" ] && echo yes || echo no )"
done

data_bin=$work/data-xdg/alean/bin/alean
path_bin=$work/path-bin/alean
make_echo_binary "$data_bin"
make_echo_binary "$path_bin"
if (HOME="$work/home" XDG_DATA_HOME="$work/data-xdg" PATH="$work/path-bin:$sys_path" \
  CALL_LOG="$work/call.log" LABEL=data "$shell" "$launcher" version \
  'two words' 'a "quoted" argument' >"$work/out" 2>"$work/err"); then status=$?; else status=$?; fi
{
  printf '%s\n' data '<version>' '<two words>' '<a "quoted" argument>'
} >"$work/expected"
check "data-directory binary wins and arguments stay intact" "$( [ "$status" -eq 0 ] && cmp -s "$work/call.log" "$work/expected" && echo yes || echo no )"

if (HOME="$work/home" XDG_DATA_HOME="$work/no-xdg" PATH="$work/path-bin:$sys_path" \
  CALL_LOG="$work/call.log" LABEL=path "$shell" "$launcher" version \
  >"$work/out" 2>"$work/err"); then status=$?; else status=$?; fi
check "absolute PATH binary is found" "$( [ "$status" -eq 0 ] && [ "$(sed -n '1p' "$work/call.log")" = path ] && echo yes || echo no )"

home_fallback=$work/home-fallback
home_bin=$home_fallback/.local/share/alean/bin/alean
make_echo_binary "$home_bin"
if (HOME="$home_fallback" XDG_DATA_HOME=relative PATH="$work/path-bin:$sys_path" \
  CALL_LOG="$work/call.log" LABEL=home "$shell" "$launcher" version \
  >"$work/out" 2>"$work/err"); then status=$?; else status=$?; fi
check "relative XDG_DATA_HOME falls back to HOME data directory" "$( [ "$status" -eq 0 ] && [ "$(sed -n '1p' "$work/call.log")" = home ] && echo yes || echo no )"

repo_direct=$repo_test/direct/alean
make_echo_binary "$repo_direct"
if run_missing "$root" "$repo_test/direct:$sys_path" "$work/call.log"; then result=yes; else result=no; fi
check "binary named inside repository is skipped" "$result"

if [ -e /proc/self/cwd ]; then
  if run_missing "$repo_test/direct" "/proc/self/cwd:$sys_path" "$work/call.log"; then result=yes; else result=no; fi
  check "binary inside repository named through /proc/self is skipped" "$result"
fi

mkdir -p "$work/symlink-bin"
ln -s "$repo_direct" "$work/symlink-bin/alean"
if run_missing "$root" "$work/symlink-bin:$sys_path" "$work/call.log"; then result=yes; else result=no; fi
check "symlink resolving inside repository is skipped" "$result"

mkdir -p "$work/outside-bin"
make_echo_binary "$work/outside-bin/alean"
ln -s "$work/outside-bin" "$repo_test/dir-link"
if run_missing "$root" "$repo_test/dir-link:$sys_path" "$work/call.log"; then result=yes; else result=no; fi
check "binary named through a repository directory symlink is skipped" "$result"

# One step up for each name in the path, counted here: sed works by line and the
# path may hold a newline. Each check first shows that its path names the binary.
up='' rest=$root
while :; do
  case $rest in
    */*) up=$up/..; rest=${rest#*/} ;;
    *) break ;;
  esac
done
named=$root$up$work/outside-bin
if [ "$named/alean" -ef "$work/outside-bin/alean" ] && run_missing "$root" "$named:$sys_path" "$work/call.log"; then result=yes; else result=no; fi
check "external binary named by way of the repository is skipped" "$result"
if [ -e /proc/self/cwd ]; then
  # Three more steps than needed: as many as there are names in /proc/<id>/cwd.
  named=/proc/self/cwd$up/../../..$work/outside-bin
  if [ "$named/alean" -ef "$work/outside-bin/alean" ] && run_missing "$root" "$named:$sys_path" "$work/call.log"; then result=yes; else result=no; fi
  check "external binary named by way of /proc/self and the repository is skipped" "$result"
fi

# A repository whose name ends in a newline, next to one without it.
odd_repo="$work/odd-repo
"
make_echo_binary "$odd_repo/bin/alean"
mkdir -p "$odd_repo/.git" "$work/odd-repo"
if run_missing "$odd_repo" "$odd_repo/bin:$sys_path" "$work/call.log"; then result=yes; else result=no; fi
check "binary in a repository whose name ends in a newline is skipped" "$result"

mkdir -p "$repo_test/file-link"
ln -s "$work/outside-bin/alean" "$repo_test/file-link/alean"
if run_missing "$root" "$repo_test/file-link:$sys_path" "$work/call.log"; then result=yes; else result=no; fi
check "repository symlink to external binary is skipped" "$result"

alias_repo=$work/alias-repo
mkdir -p "$alias_repo/.git" "$alias_repo/cwd" "$alias_repo/repo/bin"
make_echo_binary "$work/alias-external/alean"
ln -s "$work/alias-external/alean" "$alias_repo/repo/bin/alean"
ln -s "$alias_repo" "$work/repo-parent"
if run_missing "$alias_repo/cwd" "$work/repo-parent/repo/bin:$sys_path" "$work/call.log"; then result=yes; else result=no; fi
check "symlinked parent spelling of repository binary is skipped" "$result"

if run_missing "$alias_repo/cwd" "$work/repo-parent/../repo-parent/repo/bin:$sys_path" "$work/call.log"; then result=yes; else result=no; fi
check "parent/../parent spelling of repository binary is skipped" "$result"

case_repo=$work/case-test/Real/Repo
mkdir -p "$case_repo/.git" "$case_repo/bin" "$case_repo/cwd"
if [ "$case_repo" -ef "$work/case-test/real/repo" ]; then
  make_echo_binary "$work/case-external/alean"
  ln -s "$work/case-external/alean" "$case_repo/bin/alean"
  if run_missing "$case_repo/cwd" "$work/case-test/real/repo/bin:$sys_path" "$work/call.log"; then result=yes; else result=no; fi
  check "lowercase PATH spelling of repository binary is skipped" "$result"

  if run_missing "$work/case-test/real/repo/cwd" "$case_repo/bin:$sys_path" "$work/call.log"; then result=yes; else result=no; fi
  check "lowercase cwd spelling rejects uppercase PATH binary" "$result"
else
  printf 'skip: case-alias launcher checks require a case-insensitive filesystem\n'
fi

if run_missing "$root" ".test-launcher-$$/direct:$sys_path" "$work/call.log"; then result=yes; else result=no; fi
check "relative PATH entry is skipped" "$result"

repo_data=$repo_test/xdg/alean/bin/alean
make_echo_binary "$repo_data"
if (cd "$root" && HOME="$work/home" XDG_DATA_HOME="$repo_test/xdg" PATH="$sys_path" \
  CALL_LOG="$work/call.log" LABEL=unexpected "$shell" "$launcher" version \
  >"$work/out" 2>"$work/err"); then status=0; else status=$?; fi
check "data-directory binary inside repository is skipped" "$( [ "$status" -eq 3 ] && ! grep -q unexpected "$work/call.log" 2>/dev/null && echo yes || echo no )"

old_bin=$work/old-xdg/alean/bin/alean
mkdir -p "${old_bin%/*}"
cat >"$old_bin" <<'EOF'
#!/bin/sh
printf 'unknown command\n' >&2
exit 2
EOF
chmod 755 "$old_bin"
if (HOME="$work/home" XDG_DATA_HOME="$work/old-xdg" PATH="$sys_path" \
  "$shell" "$launcher" hook session-start >"$work/out" 2>"$work/err"); then status=$?; else status=$?; fi
check "older binary without hook is silent and successful" "$( [ "$status" -eq 0 ] && [ ! -s "$work/out" ] && [ ! -s "$work/err" ] && echo yes || echo no )"

mkdir -p "$work/one/bin" "$work/two/bin"
cp "$launcher" "$work/one/bin/alean"
cp "$launcher" "$work/two/bin/alean"
chmod 755 "$work/one/bin/alean" "$work/two/bin/alean"
if (HOME="$work/home" XDG_DATA_HOME="$work/no-xdg" PATH="$work/one/bin:$work/two/bin:$sys_path" \
  "$shell" "$work/one/bin/alean" version >"$work/out" 2>"$work/err"); then status=0; else status=$?; fi
check "two launchers stop at the recursion guard" "$( [ "$status" -eq 3 ] && [ "$(wc -l <"$work/err" | tr -d ' ')" -eq 1 ] && echo yes || echo no )"

# One executable that serves several commands and picks one by the name it is run as.
multi=$work/multi
mkdir -p "$multi/bin" "$multi/user" "$multi/xdg/alean/bin"
cat >"$multi/bin/.dispatcher" <<'EOF'
#!/bin/sh
{ printf '%s\n' "${0##*/}"; printf '<%s>\n' "$@"; } >>"$CALL_LOG"
[ "${0##*/}" = alean ] || exit 1
[ "$1" = hook ] && [ "$FAIL_HOOK" = no ] && { printf '{"name":"%s"}\n' "$2"; exit 0; }
printf 'noise\n' >&2
exit 7
EOF
chmod 755 "$multi/bin/.dispatcher"
ln -s .dispatcher "$multi/bin/alean"
ln -s ../bin/alean "$multi/user/alean"
ln -s "$multi/bin/.dispatcher" "$multi/xdg/alean/bin/alean"

run_multi() {
  path=$1
  xdg=$2
  shift 2
  : >"$work/call.log"
  if (cd "$work/cwd" && HOME="$work/home" XDG_DATA_HOME="$xdg" PATH="$path" \
    CALL_LOG="$work/call.log" FAIL_HOOK="$fail" "$shell" "$launcher" "$@" \
    >"$work/out" 2>"$work/err"); then status=0; else status=$?; fi
}

fail=no
printf '%s\n' alean '<facts>' '<two words>' "<it's \"quoted\">" '<-->' '<>' >"$work/expected"
for from in bin user xdg; do
  if [ "$from" = xdg ]; then path=$work/path-bin:$sys_path xdg=$multi/xdg; else path=$multi/$from:$sys_path xdg=$work/no-xdg; fi
  run_multi "$path" "$xdg" facts 'two words' "it's \"quoted\"" -- ''
  check "linked binary in $from keeps its name, arguments and exit code" "$( [ "$status" -eq 7 ] && cmp -s "$work/call.log" "$work/expected" && [ "$(cat "$work/err")" = noise ] && echo yes || echo no )"
done

run_multi "$multi/user" "$work/no-xdg" facts
check "linked binary is found when PATH holds only its directory" "$( [ "$status" -eq 7 ] && echo yes || echo no )"

mkdir -p "$multi/odd"
cp "$multi/bin/.dispatcher" "$multi/odd/file
"
ln -s "file
" "$multi/odd/alean"
run_multi "$multi/odd:$sys_path" "$work/no-xdg" facts
check "linked binary whose file name ends in a newline is found" "$( [ "$status" -eq 7 ] && echo yes || echo no )"

for event in session-start subagent-start; do
  run_multi "$multi/user:$sys_path" "$work/no-xdg" hook "$event"
  check "linked binary answers $event once" "$( [ "$status" -eq 0 ] && [ "$(cat "$work/out")" = "{\"name\":\"$event\"}" ] && [ ! -s "$work/err" ] && [ "$(grep -c '^<hook>$' "$work/call.log")" -eq 1 ] && echo yes || echo no )"
  fail=yes
  run_multi "$multi/user:$sys_path" "$work/no-xdg" hook "$event"
  fail=no
  check "failing linked binary is silent on $event" "$( [ "$status" -eq 0 ] && [ -s "$work/call.log" ] && [ ! -s "$work/out" ] && [ ! -s "$work/err" ] && echo yes || echo no )"
done

mkdir -p "$work/via-file" "$work/via-dir" "$work/via-alias" "$work/newline" "$work/dangling" "$work/cycle"
ln -s "$repo_test/file-link/alean" "$work/via-file/alean"
ln -s "$repo_test/dir-link/alean" "$work/via-dir/alean"
ln -s "$repo_test/dir-link" "$work/alias"
ln -s "$work/alias/alean" "$work/via-alias/alean"
# The shell drops a newline at the end of what readlink prints: not the same file.
make_echo_binary "$work/newline/file"
ln -s "$repo_direct" "$work/newline/file
"
ln -s "file
" "$work/newline/alean"
ln -s "$work/nothing" "$work/dangling/alean"
ln -s other "$work/cycle/alean"
ln -s alean "$work/cycle/other"
for link in via-file via-dir via-alias newline dangling cycle; do
  if run_missing "$root" "$work/$link:$sys_path" "$work/call.log"; then result=yes; else result=no; fi
  check "external symlink ($link) is skipped" "$result"
done

# A3: at session start, one notice when the binary and the plugin differ in version. The fake
# binary prints $VERSION_LINE for `version` (fails when it is empty) and $ANSWER for the hook.
plugin_version=$(sed -n 's/^[[:space:]]*"version":[[:space:]]*"\([^"]*\)".*/\1/p' "$root/plugin/.claude-plugin/plugin.json")
versioned=$work/versioned/alean/bin/alean
mkdir -p "${versioned%/*}"
cat >"$versioned" <<'EOF'
#!/bin/sh
printf '<%s>\n' "$@" >>"$CALL_LOG"
case $1 in
  version) [ -n "$VERSION_LINE" ] || exit 2; printf '%s\n' "$VERSION_LINE" ;;
  hook) [ -z "$ANSWER" ] || printf '%s\n' "$ANSWER" ;;
esac
EOF
chmod 755 "$versioned"
answer='{"hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":"rules \"quoted\"\nline"}}'
run_versioned() {
  : >"$work/call.log"
  if (cd "$work/cwd" && HOME="$work/home" XDG_DATA_HOME="$work/versioned" PATH="$sys_path" \
    CALL_LOG="$work/call.log" VERSION_LINE="$1" ANSWER="$2" "$shell" "$3" hook "$4" \
    >"$work/out" 2>"$work/err"); then status=0; else status=$?; fi
}
json_path=$(printf '%s' "$root/plugin/install.sh" | sed 's/\\/\\\\/g; s/"/\\"/g')
notice="\"systemMessage\":\"alean 9.9.9 is installed, but the alean plugin is version $plugin_version. To install alean $plugin_version, run: sh '$json_path'\""

run_versioned 'alean 9.9.9' "$answer" "$launcher" session-start
check "other version: rules and one notice" "$( [ "$status" -eq 0 ] && [ "$(cat "$work/out")" = "${answer%?},$notice}" ] && [ ! -s "$work/err" ] && [ "$(grep -c '^<version>$' "$work/call.log")" -eq 1 ] && echo yes || echo no )"

run_versioned 'alean 9.9.9' '' "$launcher" session-start
check "other version, no rules: the notice alone" "$( [ "$status" -eq 0 ] && [ "$(cat "$work/out")" = "{$notice}" ] && echo yes || echo no )"

run_versioned "alean $plugin_version" "$answer" "$launcher" session-start
check "equal version: answer unchanged" "$( [ "$status" -eq 0 ] && [ "$(cat "$work/out")" = "$answer" ] && echo yes || echo no )"

run_versioned 'alean 9.9.9' "$answer" "$launcher" subagent-start
check "subagent start: no notice" "$( [ "$status" -eq 0 ] && [ "$(cat "$work/out")" = "$answer" ] && ! grep -q '^<version>$' "$work/call.log" && echo yes || echo no )"

run_versioned '' "$answer" "$launcher" session-start
check "version that fails: no notice, rules kept" "$( [ "$status" -eq 0 ] && [ "$(cat "$work/out")" = "$answer" ] && echo yes || echo no )"

# A plugin directory whose path holds a quote, a backslash and a newline: still one JSON line.
# shellcheck disable=SC1003 # a backslash in the name, not an escaped quote
odd_plugin=$work/'q'"'"'"b\'"
"'p'
mkdir -p "$odd_plugin/bin" "$odd_plugin/.claude-plugin"
cp "$launcher" "$odd_plugin/bin/alean"
cp "$root/plugin/.claude-plugin/plugin.json" "$odd_plugin/.claude-plugin/plugin.json"
run_versioned 'alean 9.9.9' "$answer" "$odd_plugin/bin/alean" session-start
if command -v python3 >/dev/null 2>&1; then
  check "notice for an odd plugin path is valid JSON" "$( [ "$status" -eq 0 ] && [ "$(wc -l <"$work/out" | tr -d ' ')" -eq 1 ] && python3 -c '
import json, sys
v = json.load(open(sys.argv[1]))
assert v["hookSpecificOutput"]["additionalContext"] == "rules \"quoted\"\nline"
assert v["systemMessage"].endswith(sys.argv[2])
assert "9.9.9" in v["systemMessage"]
' "$work/out" "run: sh '$(printf '%s' "$odd_plugin/install.sh" | sed "s/'/'\\\\''/g")'" && echo yes || echo no )"
else
  check "notice for an odd plugin path is one line" "$( [ "$status" -eq 0 ] && [ "$(wc -l <"$work/out" | tr -d ' ')" -eq 1 ] && echo yes || echo no )"
fi

for skill in use review audit; do
  file=plugin/skills/$skill/SKILL.md
  bytes=$(wc -c <"$file" | tr -d ' ')
  description=$(sed -n 's/^description: //p' "$file")
  if [ "$bytes" -le 2500 ] && [ "${#description}" -le 300 ]; then result=yes; else result=no; fi
  check "$skill skill size and description limits" "$result"
done

if [ "$failures" -ne 0 ]; then
  printf '%s launcher check(s) failed\n' "$failures" >&2
  exit 1
fi
printf 'launcher checks passed under %s\n' "$shell"
