#!/bin/sh
# Offline tests for plugin/install.sh (spec #15, criterion 6): every refused archive and every
# stop halfway leaves the old installation as it was. A fake alean and engine are enough.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
installer=$root/plugin/install.sh
version=$(sed -n 's/^VERSION=//p' "$installer")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export COPYFILE_DISABLE=1
fails=0
shell=${TEST_SHELL:-sh}

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1"; else shasum -a 256 "$1"; fi
}

# A fake alean that reports $version and accepts the data-directory engine when it says GOOD.
# For any other engine it claims one on PATH, as the real alean would when one is there.
fake_alean() {
  cat <<EOF
#!/bin/sh
# build $1
case "\$1" in
  version) echo "alean ${2:-$version}" ;;
  engine)
    e="\$XDG_DATA_HOME/alean/bin/ripwire"
    root=\$(pwd -P)
    while [ "\$root" != / ]; do
      if [ -e "\$root/.git" ]; then
        real=\$(cd "\$(dirname "\$e")" && pwd -P)/\$(basename "\$e")
        for candidate in "\$e" "\$real"; do
          case "\$candidate" in
            "\$root"/* | "\$(pwd)"/*)
              echo "ripwire 0.7.1 for test: missing"
              echo "rejected \$e (inside-repo)"
              exit 3 ;;
          esac
        done
      fi
      root=\$(dirname "\$root")
    done
    if grep -q GOOD "\$e" 2>/dev/null; then
      echo "ripwire 0.7.1 for test: verified at \$e"
    else
      echo "ripwire 0.7.1 for test: verified at /usr/local/bin/ripwire"
    fi ;;
  rw)
    if grep -q NORUN "\$XDG_DATA_HOME/alean/bin/ripwire" 2>/dev/null; then
      echo "the fake bundled engine cannot run" >&2
      exit 126
    fi
    echo "ripwire 0.7.1 for test" ;;
  *) exit 2 ;;
esac
EOF
}

# make_archive NAME BUILD [variant]: build NAME.tar.gz and NAME.sha256 in $work/dist.
make_archive() {
  name=$1 build=$2 variant=${3:-}
  d=$work/src-$name
  rm -rf "$d"
  mkdir -p "$d" "$work/dist"
  fake_alean "$build" >"$d/alean"
  echo "GOOD engine $build" >"$d/ripwire"
  echo "alean license $build" >"$d/LICENSE"
  echo "ripwire license $build" >"$d/LICENSE-ripwire"
  chmod 755 "$d/alean" "$d/ripwire"
  files="LICENSE LICENSE-ripwire alean ripwire"
  case $variant in
    extra) echo x >"$d/extra"; files="$files extra" ;;
    missing) files="LICENSE alean ripwire" ;;
    symlink) rm "$d/ripwire"; ln -s /bin/sh "$d/ripwire" ;;
    badengine) echo "BAD engine" >"$d/ripwire" ;;
    badruntime) echo "GOOD NORUN engine" >"$d/ripwire" ;;
    oldversion) fake_alean "$build" 0.0.1 >"$d/alean" ;;
  esac
  # shellcheck disable=SC2086
  (cd "$d" && tar -czf "$work/dist/$name.tar.gz" $files)
  (cd "$work/dist" && sha256 "$name.tar.gz" >"$name.sha256")
  if [ "$variant" = badsum ]; then
    echo "0000000000000000000000000000000000000000000000000000000000000000  $name.tar.gz" \
      >"$work/dist/$name.sha256"
  fi
}

data=$work/xdg/alean
install_() { XDG_DATA_HOME=$work/xdg "$shell" "$installer" "$@" >"$work/out" 2>&1; }
install_closed_stdout() {
  XDG_DATA_HOME=$work/xdg "$shell" "$installer" "$@" >&- 2>"$work/out"
}
snapshot_at() {
  dir=$1
  (cd "$dir" && for f in bin/alean bin/ripwire LICENSE LICENSE-alean; do
    printf '%s %s\n' "$f" "$(cksum <"$f" 2>/dev/null || echo none)"
  done) 2>/dev/null || true
}
snapshot() { snapshot_at "$data"; }
check() {
  if [ "$2" = ok ]; then
    printf 'ok   %s\n' "$1"
  else
    printf 'FAIL %s\n' "$1"
    sed 's/^/     /' "$work/out"
    fails=$((fails + 1))
  fi
}
no_staging() {
  no_staging_at "$data"
}
no_staging_at() {
  dir=$1
  for d in "$dir"/.bundle-*; do [ ! -e "$d" ] || return 1; done
}

# Fresh installation.
make_archive good1 1
if install_ "$work/dist/good1.tar.gz" && grep -q 'build 1' "$data/bin/alean" &&
  grep -q 'GOOD engine 1' "$data/bin/ripwire" && grep -q 'ripwire license 1' "$data/LICENSE" &&
  grep -q 'alean license 1' "$data/LICENSE-alean" && [ -x "$data/bin/alean" ] && no_staging; then
  check "fresh installation" ok
else check "fresh installation" no; fi

# Every refused archive leaves installation 1 unchanged.
before=$(snapshot)
refused() {
  label=$1
  shift
  if install_ "$@"; then check "$label: refused" no; return; fi
  if [ "$(snapshot)" = "$before" ] && no_staging; then check "$label" ok; else check "$label" no; fi
}
for v in badsum extra missing symlink badengine badruntime oldversion; do
  make_archive "bad-$v" 9 "$v"
  refused "$v" "$work/dist/bad-$v.tar.gz"
done

# Stop halfway: an mv on PATH that fails, or signals the installer, when alean is placed.
mkdir -p "$work/stopbin"
cat >"$work/stopbin/mv" <<'EOF'
#!/bin/sh
case "$*" in
  */unpack/alean*)
    if [ "$STOP_MODE" = signal ]; then kill -TERM "$PPID"; fi
    exit 1 ;;
esac
exec /bin/mv "$@"
EOF
chmod 755 "$work/stopbin/mv"
# shellcheck disable=SC2030,SC2031
stopped() (
  STOP_MODE=$1 PATH=$work/stopbin:$PATH
  export STOP_MODE PATH
  install_ "$2"
)
make_archive good2 2
for mode in fail signal; do
  if stopped "$mode" "$work/dist/good2.tar.gz"; then
    check "stop halfway ($mode): refused" no
  elif [ "$(snapshot)" = "$before" ] && no_staging; then
    check "stop halfway ($mode)" ok
  else check "stop halfway ($mode)" no; fi
done

# Stop halfway on a fresh installation removes what it added.
rm -rf "$work/xdg"
if stopped fail "$work/dist/good2.tar.gz"; then
  check "stop halfway (fresh): refused" no
elif [ ! -e "$data/bin/ripwire" ] && [ ! -e "$data/LICENSE" ] && no_staging; then
  check "stop halfway (fresh)" ok
else check "stop halfway (fresh)" no; fi

# Update over an old installation.
install_ "$work/dist/good1.tar.gz" || true
if install_ "$work/dist/good2.tar.gz" && grep -q 'build 2' "$data/bin/alean" &&
  grep -q 'GOOD engine 2' "$data/bin/ripwire" && grep -q 'ripwire license 2' "$data/LICENSE" &&
  no_staging; then
  check "update over an old installation" ok
else check "update over an old installation" no; fi

# A failed success report must still roll an update back.
make_archive good3 3
before_report=$(snapshot)
if install_closed_stdout "$work/dist/good3.tar.gz"; then
  check "closed stdout: refused" no
elif [ "$(snapshot)" = "$before_report" ] && no_staging; then
  check "closed stdout restores old installation" ok
else check "closed stdout restores old installation" no; fi

# A relative XDG_DATA_HOME is ignored, as in data_dir().
mkdir -p "$work/home" "$work/cwd"
if (cd "$work/cwd" && HOME=$work/home XDG_DATA_HOME=rel "$shell" "$installer" \
  "$work/dist/good1.tar.gz" >"$work/out" 2>&1) &&
  [ -x "$work/home/.local/share/alean/bin/alean" ] && [ ! -e "$work/cwd/rel" ]; then
  check "relative XDG_DATA_HOME ignored" ok
else check "relative XDG_DATA_HOME ignored" no; fi

# An installation path inside the caller's repository would be rejected by alean at runtime.
repo=$work/repo-local
mkdir -p "$repo/.git"
repo=$(cd "$repo" && pwd -P)
repo_data=$repo/xdg/alean
mkdir -p "$repo_data/bin"
printf 'old alean\n' >"$repo_data/bin/alean"
printf 'old engine\n' >"$repo_data/bin/ripwire"
printf 'old ripwire license\n' >"$repo_data/LICENSE"
printf 'old alean license\n' >"$repo_data/LICENSE-alean"
before_repo=$(snapshot_at "$repo_data")
make_archive repo-local 3
if (cd "$repo" && XDG_DATA_HOME="$repo/xdg" "$shell" "$installer" \
  "$work/dist/repo-local.tar.gz" >"$work/out" 2>&1); then
  check "repository-local data directory: refused" no
elif [ "$(snapshot_at "$repo_data")" = "$before_repo" ] && no_staging_at "$repo_data" &&
  grep -q 'set XDG_DATA_HOME outside it' "$work/out"; then
  check "repository-local data directory" ok
else check "repository-local data directory" no; fi

# A symlinked XDG path inside a repository is rejected even when its destination is outside.
repo_alias=$work/repo-alias
outside=$work/outside-data
alias_data=$outside/alean
mkdir -p "$repo_alias/.git" "$outside" "$alias_data/bin"
repo_alias=$(cd "$repo_alias" && pwd -P)
ln -s "$outside" "$repo_alias/xdg"
printf 'old alean\n' >"$alias_data/bin/alean"
printf 'old engine\n' >"$alias_data/bin/ripwire"
printf 'old ripwire license\n' >"$alias_data/LICENSE"
printf 'old alean license\n' >"$alias_data/LICENSE-alean"
before_alias=$(snapshot_at "$alias_data")
make_archive symlink-local 4
if (cd "$repo_alias" && XDG_DATA_HOME="$repo_alias/xdg" "$shell" "$installer" \
  "$work/dist/symlink-local.tar.gz" >"$work/out" 2>&1); then
  check "repository-local symlinked data directory: refused" no
elif [ "$(snapshot_at "$alias_data")" = "$before_alias" ] &&
  no_staging_at "$repo_alias/xdg/alean" && grep -q 'set XDG_DATA_HOME outside it' "$work/out"; then
  check "repository-local symlinked data directory" ok
else check "repository-local symlinked data directory" no; fi

[ "$fails" -eq 0 ] || { echo "$fails install test(s) failed" >&2; exit 1; }
echo "install tests passed (alean $version, $shell)"
