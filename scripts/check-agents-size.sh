#!/bin/sh
# The byte budget of the root AGENTS.md (#51), and that it still fits in 32 KiB together with a
# 12 KiB personal file, as a client joins them. The personal file is synthetic: no real home
# directory is read.
set -eu
cd "$(dirname "$0")/.."
root_max=12000
personal_size=12288
combined_max=32768

tmp=$(mktemp -d "${TMPDIR:-/tmp}/alean-agents-size.XXXXXX")
trap 'rm -rf "$tmp"' 0
trap 'exit 1' 1 2 15

bytes() { wc -c <"$1" | tr -d ' '; }

# filler SIZE FILE: SIZE bytes of text.
filler() { awk -v n="$1" 'BEGIN { while (n-- > 0) printf "x" }' >"$2"; }

# root_fits FILE
root_fits() { [ "$(bytes "$1")" -le "$root_max" ]; }

# combined_fits PERSONAL ROOT: both files with their source headers and the separator.
combined_fits() {
  {
    printf '# Instructions from /home/user/.config/agent/AGENTS.md\n\n'
    cat "$1"
    printf '\n\n--- project-doc ---\n\n'
    printf '# Instructions from /home/user/workspace/agent-lean/AGENTS.md\n\n'
    cat "$2"
  } >"$tmp/combined"
  [ "$(bytes "$tmp/combined")" -le "$combined_max" ]
}

fail() {
  echo "$1" >&2
  exit 1
}

# The checks themselves, at each limit and one byte over it.
filler "$root_max" "$tmp/root"
root_fits "$tmp/root" || fail "check-agents-size: a root of $root_max bytes was refused"
filler $((root_max + 1)) "$tmp/root"
if root_fits "$tmp/root"; then fail "check-agents-size: an oversized root was not detected"; fi

filler "$personal_size" "$tmp/personal"
: >"$tmp/empty"
combined_fits "$tmp/personal" "$tmp/empty" || fail "check-agents-size: an empty root was refused"
room=$((combined_max - $(bytes "$tmp/combined")))
filler "$room" "$tmp/root"
combined_fits "$tmp/personal" "$tmp/root" ||
  fail "check-agents-size: a combined size of $combined_max bytes was refused"
filler $((room + 1)) "$tmp/root"
if combined_fits "$tmp/personal" "$tmp/root"; then
  fail "check-agents-size: an oversized combined case was not detected"
fi

# The real file.
[ -e AGENTS.md ] || fail "AGENTS.md is missing at the repository root: restore it from git"
[ -f AGENTS.md ] || fail "AGENTS.md is not a regular file: restore it from git"
[ -r AGENTS.md ] || fail "AGENTS.md cannot be read: check its permissions"
size=$(bytes AGENTS.md)
root_fits AGENTS.md ||
  fail "AGENTS.md is $size bytes, over the budget of $root_max: shorten it, or ask the repository owner for an exception (#51)"
combined_fits "$tmp/personal" AGENTS.md ||
  fail "AGENTS.md ($size bytes) with a $personal_size byte personal file is $(bytes "$tmp/combined") bytes, over $combined_max: shorten AGENTS.md"
echo "AGENTS.md fits: $size of $root_max bytes, $(bytes "$tmp/combined") of $combined_max with a personal file"
