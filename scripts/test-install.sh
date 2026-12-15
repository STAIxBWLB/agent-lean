#!/bin/sh
# Offline tests for plugin/install.sh (spec #24, criterion 8): every refused archive and every
# stop halfway leaves the old installation as it was, and no run touches an installed engine.
# A fake alean is enough.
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

fake_alean() {
  cat <<EOF
#!/bin/sh
# build $1
case "\$1" in
  version) echo "alean ${2:-$version}" ;;
  *) exit 2 ;;
esac
EOF
}

# The files that 0.1.0 left in data directory $1: alean, the engine and both licences.
old_installation() {
  mkdir -p "$1/bin"
  printf 'old alean\n' >"$1/bin/alean"
  printf 'old engine\n' >"$1/bin/ripwire"
  printf 'old ripwire license\n' >"$1/LICENSE"
  printf 'old alean license\n' >"$1/LICENSE-alean"
}

# make_archive NAME BUILD [variant]: build NAME.tar.gz and NAME.sha256 in $work/dist.
make_archive() {
  name=$1 build=$2 variant=${3:-}
  d=$work/src-$name
  rm -rf "$d"
  mkdir -p "$d" "$work/dist"
  fake_alean "$build" >"$d/alean"
  echo "alean license $build" >"$d/LICENSE"
  chmod 755 "$d/alean"
  printf '## agent-lean rules %s\n' "$build" >"$d/alean-block.md"
  files="LICENSE alean alean-block.md"
  case $variant in
    # The file list of a 0.1.0 archive.
    engine) echo x >"$d/ripwire"; echo x >"$d/LICENSE-ripwire"; files="LICENSE alean LICENSE-ripwire ripwire" ;;
    missing) files=alean ;;
    # The file list of the releases up to 0.4.0: no block file.
    pinned) fake_alean "$build" 0.4.0 >"$d/alean"; files="LICENSE alean" ;;
    # A later release, with and without the block file.
    next) fake_alean "$build" 0.5.0 >"$d/alean" ;;
    nextnoblock) fake_alean "$build" 0.5.0 >"$d/alean"; files="LICENSE alean" ;;
    # The first version after the cutoff: 0.4.1.
    patch) fake_alean "$build" 0.4.1 >"$d/alean" ;;
    patchnoblock) fake_alean "$build" 0.4.1 >"$d/alean"; files="LICENSE alean" ;;
    fourth) echo x >"$d/README"; files="$files README" ;;
    blocklink) rm "$d/alean-block.md"; ln "$d/LICENSE" "$d/alean-block.md" ;;
    blocksymlink) rm "$d/alean-block.md"; ln -s /etc/hosts "$d/alean-block.md" ;;
    symlink) rm "$d/LICENSE"; ln -s /etc/hosts "$d/LICENSE" ;;
    hardlink) rm "$d/LICENSE"; ln "$d/alean" "$d/LICENSE" ;;
    norun) printf '#!/bin/sh\nexit 126\n' >"$d/alean" ;;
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
  for d in "$dir"/.bundle-* "$dir"/bin/.alean-*; do [ ! -e "$d" ] || return 1; done
}

engine_untouched() {
  [ "$(cat "$data/bin/ripwire" "$data/LICENSE")" = "old engine
old ripwire license" ]
}

# Fresh installation: alean and its licence, no engine, and not the block file.
make_archive good1 1
if install_ "$work/dist/good1.tar.gz" && grep -q 'build 1' "$data/bin/alean" &&
  grep -q 'alean license 1' "$data/LICENSE-alean" && [ -x "$data/bin/alean" ] &&
  [ ! -e "$data/bin/ripwire" ] && [ ! -e "$data/LICENSE" ] && no_staging &&
  [ "$(cd "$data" && find . | LC_ALL=C sort | tr '\n' ' ')" = ". ./LICENSE-alean ./bin ./bin/alean " ]; then
  check "fresh installation" ok
else check "fresh installation" no; fi

# Every refused archive leaves an installation of 0.1.0 unchanged.
old_installation "$data"
before=$(snapshot)
refused() {
  label=$1
  shift
  if install_ "$@"; then check "$label: refused" no; return; fi
  if [ "$(snapshot)" = "$before" ] && no_staging; then check "$label" ok; else check "$label" no; fi
}
for v in badsum engine missing fourth blocklink blocksymlink symlink hardlink norun oldversion; do
  make_archive "bad-$v" 9 "$v"
  refused "$v" "$work/dist/bad-$v.tar.gz"
done

# Stop halfway: an mv on PATH that fails, or signals the installer, when alean is placed.
mkdir -p "$work/stopbin"
cat >"$work/stopbin/mv" <<'EOF'
#!/bin/sh
case "$*" in
  */bin/.alean-[0-9]*)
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

# When the old licence cannot be put back either, its copy stays, also after the next run.
cat >"$work/stopbin/mv" <<'EOF'
#!/bin/sh
case "$*" in */bin/.alean-[0-9]* | */old/LICENSE-alean*) exit 1 ;; esac
exec /bin/mv "$@"
EOF
if stopped fail "$work/dist/good2.tar.gz"; then
  check "restoring fails: refused" no
else
  kept=$(sed -n 's/.*; the old file is //p' "$work/out")
  if install_ "$work/dist/good2.tar.gz" && grep -q 'build 2' "$data/bin/alean" &&
    [ "$(cat "$kept")" = 'old alean license' ] && grep -q 'stopped halfway' "$work/out"; then
    check "restoring fails: the copy is kept" ok
  else check "restoring fails: the copy is kept" no; fi
  rm -rf "$data"/.bundle-*
fi

# Stop halfway on a fresh installation removes what it added.
rm -rf "$work/xdg"
if stopped fail "$work/dist/good2.tar.gz"; then
  check "stop halfway (fresh): refused" no
elif [ ! -e "$data/bin/alean" ] && [ ! -e "$data/LICENSE-alean" ] && no_staging; then
  check "stop halfway (fresh)" ok
else check "stop halfway (fresh)" no; fi

# Update over an installation of 0.1.0: its engine stays.
old_installation "$data"
if install_ "$work/dist/good2.tar.gz" && grep -q 'build 2' "$data/bin/alean" &&
  grep -q 'alean license 2' "$data/LICENSE-alean" && engine_untouched && no_staging; then
  check "update over an installation with an engine" ok
else check "update over an installation with an engine" no; fi

# A failed success report must still roll an update back.
make_archive good3 3
before_report=$(snapshot)
if install_closed_stdout "$work/dist/good3.tar.gz"; then
  check "closed stdout: refused" no
elif [ "$(snapshot)" = "$before_report" ] && no_staging; then
  check "closed stdout restores old installation" ok
else check "closed stdout restores old installation" no; fi

# The same when the reader of the report is gone: the pipe has no read end.
mkfifo "$work/pipe"
install_no_reader() (
  # shellcheck disable=SC2094 # the point: open both ends, then close the read end
  exec 3<>"$work/pipe" 4>"$work/pipe" 3>&-
  XDG_DATA_HOME=$work/xdg "$shell" "$installer" "$@" >&4 2>"$work/out"
)
if install_no_reader "$work/dist/good3.tar.gz"; then
  check "report without a reader: refused" no
elif [ "$(snapshot)" = "$before_report" ] && no_staging; then
  check "report without a reader restores old installation" ok
else check "report without a reader restores old installation" no; fi

# Files are replaced inside their directory: an mv that copies from another one, and has removed
# the old file when that fails, as between two file systems.
cat >"$work/stopbin/mv" <<'EOF'
#!/bin/sh
case "$*" in */bin/.alean-*) ;; */bin/alean) rm -f "$data/bin/alean"; exit 1 ;; esac
exec /bin/mv "$@"
EOF
export data
if stopped fail "$work/dist/good3.tar.gz" && grep -q 'build 3' "$data/bin/alean" && no_staging; then
  check "alean is replaced from inside bin" ok
else check "alean is replaced from inside bin" no; fi

# A bin directory on a file system that runs no programs, or that has no space left.
for tool in cp 'chmod a-x'; do
  cat >"$work/stopbin/cp" <<EOF
#!/bin/sh
case "\$*" in */bin/.alean-[0-9]*) for f do :; done; /bin/cp "\$@" && chmod a-x "\$f" && [ "$tool" != cp ]; exit ;; esac
exec /bin/cp "\$@"
EOF
  chmod 755 "$work/stopbin/cp"
  before=$(snapshot)
  if stopped fail "$work/dist/good2.tar.gz"; then check "bin refuses the new alean ($tool): refused" no
  elif [ "$(snapshot)" = "$before" ] && no_staging; then check "bin refuses the new alean ($tool)" ok
  else check "bin refuses the new alean ($tool)" no; fi
done
rm "$work/stopbin/cp"

# A link in the place of a file is the person's own, so it is refused and stays.
for f in LICENSE-alean bin/alean; do
  mv "$data/$f" "$work/target"
  ln -s "$work/target" "$data/$f"
  if install_ "$work/dist/good2.tar.gz"; then check "$f is a link: refused" no
  elif [ -h "$data/$f" ] && grep -q 'not a regular file' "$work/out" && no_staging; then
    check "$f is a link" ok
  else check "$f is a link" no; fi
  rm "$data/$f"
  mv "$work/target" "$data/$f"
done

# What a killed run left goes with its staging directory when it is provably a copy: the new
# alean it unpacked. A file named as its copy of the old alean stays and is named: it may be
# another installation's only copy.
(exit 0) & dead=$!
wait "$dead"
leftover() {
  mkdir -p "$data/.bundle-$dead/unpack"
  printf 'unpacked\n' >"$data/.bundle-$dead/unpack/alean"
}
leftover
cp "$data/.bundle-$dead/unpack/alean" "$data/bin/.alean-$dead"
(cd -P "$data/bin" && pwd -P && printf '|') >"$data/.bundle-$dead/bin"
cp "$data/bin/alean" "$data/bin/.alean-old-$dead"
if install_ "$work/dist/good3.tar.gz" && [ ! -e "$data/.bundle-$dead" ] &&
  [ ! -e "$data/bin/.alean-$dead" ] && [ -e "$data/bin/.alean-old-$dead" ] &&
  grep -q "/.alean-old-$dead may be a file" "$work/out"; then
  check "leftovers of a killed run" ok
else check "leftovers of a killed run" no; fi
rm -f "$data/bin/.alean-old-$dead"

# A file of that name that is not such a copy stays: bin may point to another volume since,
# where another installation keeps its files.
leftover
printf 'not the installer\n' >"$data/bin/.alean-$dead"
printf 'not the installer\n' >"$data/bin/.alean-old-$dead"
if install_ "$work/dist/good3.tar.gz" && [ ! -e "$data/.bundle-$dead" ] &&
  [ "$(cat "$data/bin/.alean-$dead" "$data/bin/.alean-old-$dead")" = 'not the installer
not the installer' ] && grep -q "it stays" "$work/out"; then
  check "sweep keeps files it did not make" ok
else check "sweep keeps files it did not make" no; fi
rm -f "$data/bin/.alean-$dead" "$data/bin/.alean-old-$dead"

# A run that stopped halfway while bin pointed elsewhere: its copy of the old alean is named
# where it is, and the file of that name in today's bin is left alone and not named. In that
# bin the sweep only names what it finds, also the new alean it had put there.
leftover
: >"$data/.bundle-$dead/placing"
mkdir -p "$work/bin-then"
(cd -P "$work/bin-then" && pwd -P && printf '|') >"$data/.bundle-$dead/bin"
printf 'old alean bytes\n' >"$work/bin-then/.alean-old-$dead"
printf 'unrelated\n' >"$data/bin/.alean-old-$dead"
cp "$data/.bundle-$dead/unpack/alean" "$work/bin-then/.alean-$dead"
if install_ "$work/dist/good3.tar.gz" && [ -e "$work/bin-then/.alean-$dead" ] &&
  grep -q "bin-then/.alean-$dead may be" "$work/out" &&
  grep -q "$(cd -P "$work/bin-then" && pwd -P)/.alean-old-$dead may be" "$work/out" &&
  ! grep -q "$data/bin/.alean-old-$dead" "$work/out" &&
  [ "$(cat "$work/bin-then/.alean-old-$dead")" = 'old alean bytes' ] &&
  [ "$(cat "$data/bin/.alean-old-$dead")" = unrelated ]; then
  check "halfway run with bin repointed since" ok
else check "halfway run with bin repointed since" no; fi
rm -rf "$data/.bundle-$dead"
rm -f "$data/bin/.alean-old-$dead" "$work/bin-then/.alean-$dead"

# Nothing the sweep does may stop the installation: a removal there that fails is only named,
# and the run installs under a fresh name. A run with this process id left a pending alean.
cat >"$work/stopbin/rm" <<'EOS'
#!/bin/sh
for f do :; done
case "$f" in */bin/.alean-*-*) ;; */bin/.alean-[0-9]*) echo "rm: read-only file system" >&2; exit 1 ;; esac
exec /bin/rm "$@"
EOS
chmod 755 "$work/stopbin/rm"
make_archive good6 6
# shellcheck disable=SC2016,SC2031 # expanded by the inner shell, whose $$ is the installer's
sweep_fails() {
  XDG_DATA_HOME=$work/xdg D=$data I=$installer PATH=$work/stopbin:$PATH "$shell" -c '
    mkdir -p "$D/.bundle-$$/unpack"
    printf "unpacked\n" >"$D/.bundle-$$/unpack/alean"
    cp "$D/.bundle-$$/unpack/alean" "$D/bin/.alean-$$"
    echo "$$" >"$D/pid"
    exec "$0" "$I" "$1"' "$shell" "$1" >"$work/out" 2>&1
}
if sweep_fails "$work/dist/good6.tar.gz" && grep -q 'build 6' "$data/bin/alean" &&
  grep -q 'alean license 6' "$data/LICENSE-alean" &&
  [ -e "$data/bin/.alean-$(cat "$data/pid")" ] && grep -q 'could not remove' "$work/out" &&
  [ ! -e "$data/.bundle-$(cat "$data/pid")" ] && [ ! -e "$data/.bundle-$(cat "$data/pid")-1" ]; then
  check "a removal that fails in the sweep stops nothing" ok
else check "a removal that fails in the sweep stops nothing" no; fi
rm "$work/stopbin/rm"
rm -f "$data/bin/.alean-$(cat "$data/pid")" "$data/pid"

# A retry with the process id of a run that was killed halfway, as PID 1 in a container: it
# installs under a fresh name and names the kept copies.
make_archive good4 4
# shellcheck disable=SC2016,SC2031 # expanded by the inner shell, whose $$ is the installer's
retry_same_pid() {
  XDG_DATA_HOME=$work/xdg D=$data I=$installer "$shell" -c '
    mkdir -p "$D/.bundle-$$/old"
    : >"$D/.bundle-$$/placing"
    (cd -P "$D/bin" && pwd -P && printf "|") >"$D/.bundle-$$/bin"
    printf "kept\n" >"$D/.bundle-$$/old/LICENSE-alean"
    printf "kept\n" >"$D/bin/.alean-old-$$"
    exec "$0" "$I" "$1"' "$shell" "$1" >"$work/out" 2>&1
}
if retry_same_pid "$work/dist/good4.tar.gz" && grep -q 'build 4' "$data/bin/alean" &&
  grep -q 'stopped halfway' "$work/out" && grep -q '/bin/.alean-old-' "$work/out" &&
  [ "$(cat "$data"/.bundle-*/old/LICENSE-alean "$data"/bin/.alean-old-*)" = 'kept
kept' ]; then
  check "retry with the same process id" ok
else check "retry with the same process id" no; fi
rm -rf "$data"/.bundle-*
rm -f "$data"/bin/.alean-*

# bin on another volume: a move into bin/alean from another directory removes it and fails.
# An update that fails after alean was placed is rolled back, and the old alean comes back.
cat >"$work/stopbin/mv" <<'EOS'
#!/bin/sh
for dst do src=${dst_prev:-}; dst_prev=$dst; done
case "$dst" in
  */bin/alean)
    echo "${src##*/}" >>"$MV_LOG"
    if [ "${src%/*}" != "${dst%/*}" ]; then rm -f "$dst"; exit 1; fi ;;
esac
exec /bin/mv "$@"
EOS
make_archive good5 5
before_volume=$(snapshot)
MV_LOG=$work/mv.log
export MV_LOG
: >"$MV_LOG"
# shellcheck disable=SC2031 # PATH is meant for this subshell only
if (PATH=$work/stopbin:$PATH install_closed_stdout "$work/dist/good5.tar.gz"); then
  check "rollback across volumes: refused" no
elif [ "$(snapshot)" = "$before_volume" ] && no_staging &&
  grep -q '^\.alean-[0-9]' "$MV_LOG" && grep -q '^\.alean-old-' "$MV_LOG"; then
  check "rollback across volumes" ok
else check "rollback across volumes" no; fi

# The review's case: another installation, whose bin is the same file system, stopped between
# its renames; its .alean-old-<id> equals its bin/alean. A dead run here with that id must not
# take it for its own copy.
leftover
(cd -P "$data/bin" && pwd -P && printf '|') >"$data/.bundle-$dead/bin"
cp "$data/bin/alean" "$work/alean.keep"
printf 'only copy\n' >"$data/bin/alean"
ln "$data/bin/alean" "$data/bin/.alean-old-$dead"
if install_ "$work/dist/good3.tar.gz" &&
  [ "$(cat "$data/bin/.alean-old-$dead")" = 'only copy' ]; then
  check "sweep keeps an equal copy of the old alean" ok
else check "sweep keeps an equal copy of the old alean" no; fi
mv "$work/alean.keep" "$data/bin/alean"

# When putting the old alean back fails, its copy stays where it is named, with the old bytes,
# also after the next run. The licence is not put back either: the new alean and its licence
# stay a pair, and the old licence is named too.
cat >"$work/stopbin/mv" <<'EOS'
#!/bin/sh
case "$*" in */bin/.alean-old-*) exit 1 ;; esac
exec /bin/mv "$@"
EOS
before_alean=$(cat "$data/bin/alean")
before_licence=$(cat "$data/LICENSE-alean")
# shellcheck disable=SC2031 # PATH is meant for this subshell only
if (PATH=$work/stopbin:$PATH install_closed_stdout "$work/dist/good5.tar.gz"); then
  check "restoring alean fails: refused" no
else
  kept=$(sed -n 's/.*could not restore .*bin\/alean; the old file is //p' "$work/out")
  kept_licence=$(sed -n 's/.*could not restore .*LICENSE-alean; the old file is //p' "$work/out")
  if [ -n "$kept" ] && [ "$(cat "$kept")" = "$before_alean" ] &&
    grep -q 'build 5' "$data/bin/alean" && grep -q 'alean license 5' "$data/LICENSE-alean" &&
    [ "$(cat "$kept_licence")" = "$before_licence" ] &&
    install_ "$work/dist/good5.tar.gz" && [ "$(cat "$kept")" = "$before_alean" ]; then
    check "restoring alean fails: the copy is kept" ok
  else check "restoring alean fails: the copy is kept" no; fi
  rm -f "$kept"
  rm -rf "$data"/.bundle-*
fi

# A notice of the sweep that cannot be written does not end the run: stderr is closed.
make_archive good7 7
mkdir -p "$data/.bundle-$dead"
: >"$data/.bundle-$dead/placing"
if XDG_DATA_HOME=$work/xdg "$shell" "$installer" "$work/dist/good7.tar.gz" >"$work/out" 2>&- &&
  grep -q 'build 7' "$data/bin/alean" && grep -q 'alean license 7' "$data/LICENSE-alean"; then
  check "sweep notice to a closed stderr" ok
else check "sweep notice to a closed stderr" no; fi
rm -rf "$data/.bundle-$dead"

# A record of bin that is cut off is not used: it would name a file in another directory.
mkdir -p "$data/.bundle-$dead" "$work/cut"
printf '%s' "$work/cut" >"$data/.bundle-$dead/bin"
: >"$work/cut/.alean-old-$dead"
if install_ "$work/dist/good7.tar.gz" && grep -q 'cannot be used' "$work/out" &&
  ! grep -q "cut/.alean-old-$dead" "$work/out"; then
  check "a cut record of bin is not used" ok
else check "a cut record of bin is not used" no; fi
rm -rf "$data/.bundle-$dead" "$work/cut"

# A name whose process id part no process id can have is not a stopped run's.
mkdir "$data/.bundle-2147483648-1"
if install_ "$work/dist/good7.tar.gz" && [ -d "$data/.bundle-2147483648-1" ]; then
  check "an impossible process id is left alone" ok
else check "an impossible process id is left alone" no; fi
rm -rf "$data/.bundle-2147483648-1"

# The releases up to 0.4.0 have no block file: while this installer downloads one of them, that
# list is whole. From the first release with the block file, it is required.
sed 's/^VERSION=.*/VERSION=0.4.0/' "$installer" >"$work/install-pinned.sh"
make_archive pinned 9 pinned
if XDG_DATA_HOME=$work/xdg-pinned "$shell" "$work/install-pinned.sh" "$work/dist/pinned.tar.gz" >"$work/out" 2>&1 &&
  grep -q 'build 9' "$work/xdg-pinned/alean/bin/alean"; then
  check "a release archive without the block file, up to 0.4.0" ok
else check "a release archive without the block file, up to 0.4.0" no; fi
sed 's/^VERSION=.*/VERSION=0.5.0/' "$installer" >"$work/install-next.sh"
make_archive next-ok 9 next
make_archive next-noblock 9 nextnoblock
if XDG_DATA_HOME=$work/xdg-next "$shell" "$work/install-next.sh" "$work/dist/next-noblock.tar.gz" \
  >"$work/out" 2>&1; then
  check "no block file after 0.4.0: refused" no
elif grep -q 'expected exactly LICENSE, alean and alean-block.md' "$work/out" &&
  [ ! -e "$work/xdg-next/alean/bin/alean" ] &&
  XDG_DATA_HOME=$work/xdg-next "$shell" "$work/install-next.sh" "$work/dist/next-ok.tar.gz" \
    >"$work/out" 2>&1 && grep -q 'build 9' "$work/xdg-next/alean/bin/alean"; then
  check "no block file after 0.4.0" ok
else check "no block file after 0.4.0" no; fi

# The same for 0.4.1, the first version after the cutoff: two files are refused, three installed.
sed 's/^VERSION=.*/VERSION=0.4.1/' "$installer" >"$work/install-patch.sh"
make_archive patch-ok 9 patch
make_archive patch-noblock 9 patchnoblock
if XDG_DATA_HOME=$work/xdg-patch "$shell" "$work/install-patch.sh" "$work/dist/patch-noblock.tar.gz" \
  >"$work/out" 2>&1; then
  check "no block file at 0.4.1: refused" no
elif grep -q 'expected exactly LICENSE, alean and alean-block.md' "$work/out" &&
  [ ! -e "$work/xdg-patch/alean/bin/alean" ] &&
  XDG_DATA_HOME=$work/xdg-patch "$shell" "$work/install-patch.sh" "$work/dist/patch-ok.tar.gz" \
    >"$work/out" 2>&1 && grep -q 'build 9' "$work/xdg-patch/alean/bin/alean"; then
  check "no block file at 0.4.1" ok
else check "no block file at 0.4.1" no; fi

# A relative XDG_DATA_HOME is ignored, as in data_dir().
mkdir -p "$work/home" "$work/cwd"
if (cd "$work/cwd" && HOME=$work/home XDG_DATA_HOME=rel "$shell" "$installer" \
  "$work/dist/good1.tar.gz" >"$work/out" 2>&1) &&
  [ -x "$work/home/.local/share/alean/bin/alean" ] && [ ! -e "$work/cwd/rel" ]; then
  check "relative XDG_DATA_HOME ignored" ok
else check "relative XDG_DATA_HOME ignored" no; fi

# `link/..` is the parent of the link's destination, as for the launcher.
mkdir -p "$work/physical/sub" "$work/logical/alean"
ln -s "$work/physical/sub" "$work/logical/link"
if XDG_DATA_HOME="$work/logical/link/.." "$shell" "$installer" "$work/dist/good1.tar.gz" \
  >"$work/out" 2>&1 &&
  [ -x "$work/physical/alean/bin/alean" ] && [ -z "$(ls -A "$work/logical/alean")" ]; then
  check "data directory through link/.." ok
else check "data directory through link/.." no; fi

# The launcher runs no alean inside the caller's repository, so none is installed there.
repo=$work/repo-local
mkdir -p "$repo/.git"
repo=$(cd "$repo" && pwd -P)
repo_data=$repo/xdg/alean
old_installation "$repo_data"
before_repo=$(snapshot_at "$repo_data")
make_archive repo-local 3
mkdir "$repo/sub"
if (cd "$repo/sub" && XDG_DATA_HOME="$repo/xdg" "$shell" "$installer" \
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
mkdir -p "$repo_alias/.git" "$outside"
repo_alias=$(cd "$repo_alias" && pwd -P)
ln -s "$outside" "$repo_alias/xdg"
old_installation "$alias_data"
before_alias=$(snapshot_at "$alias_data")
make_archive symlink-local 4
if (cd "$repo_alias" && XDG_DATA_HOME="$repo_alias/xdg" "$shell" "$installer" \
  "$work/dist/symlink-local.tar.gz" >"$work/out" 2>&1); then
  check "repository-local symlinked data directory: refused" no
elif [ "$(snapshot_at "$alias_data")" = "$before_alias" ] &&
  no_staging_at "$repo_alias/xdg/alean" && grep -q 'set XDG_DATA_HOME outside it' "$work/out"; then
  check "repository-local symlinked data directory" ok
else check "repository-local symlinked data directory" no; fi

# The same for a bin directory that is a link into the repository.
mkdir -p "$work/linked-bin/alean" "$repo/bin"
ln -s "$repo/bin" "$work/linked-bin/alean/bin"
if (cd "$repo" && XDG_DATA_HOME="$work/linked-bin" "$shell" "$installer" \
  "$work/dist/symlink-local.tar.gz" >"$work/out" 2>&1); then
  check "bin linked into the repository: refused" no
elif [ -z "$(ls -A "$repo/bin")" ] && no_staging_at "$work/linked-bin/alean" &&
  grep -q 'set XDG_DATA_HOME outside it' "$work/out"; then
  check "bin linked into the repository" ok
else check "bin linked into the repository" no; fi

[ "$fails" -eq 0 ] || { echo "$fails install test(s) failed" >&2; exit 1; }
echo "install tests passed (alean $version, $shell)"
