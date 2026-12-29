#!/usr/bin/env bash
FULL_NAME=test
readonly MAX_RUNS=4
declare -r LAST_CMD=print
lower=not_a_constant
Z=short
print-line() { printf '%s\n' "$1"; }
function worker {
    LOCAL_NAME=ignored
    inner() { print-line "$LOCAL_NAME"; }
    inner | sort
    value=$(produce)
    eval 'quoted'
    trap 'cleanup' EXIT
    xargs dispatch
    echo "text only"
    ./relative
    /usr/bin/absolute
    "$dynamic"
    prefix"$suffix"
    'literal'
    cat <<'NOTE'
not_a_call
NOTE
}
source other.sh
. another.sh
worker
trim() { rest=${rest#*\'}; next; }
