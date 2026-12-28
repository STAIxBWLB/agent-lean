#!/bin/sh
# Install alean into the data directory. No argument: download this version's archive from the
# release. One argument: install that local archive, with its .sha256 next to it. Running it
# again updates. It installs no engine and leaves one that is already there alone.
# It changes no shell profile and no Claude settings, and needs no root.
set -eu

VERSION=0.10.0
REPO_URL=https://github.com/STAIxBWLB/agent-lean

say() { printf 'alean install: %s\n' "$*" >&2; }
die() { say "$*"; exit 1; }

# GNU tar reads options from TAR_OPTIONS, and some of them run commands.
unset TAR_OPTIONS

case $# in
  0) archive= ;;
  1) archive=$1 ;;
  *) die "usage: sh install.sh [archive.tar.gz]" ;;
esac

# The same rule as data_dir() in lean-engine: a relative XDG_DATA_HOME is ignored.
case ${XDG_DATA_HOME:-} in
  /*) data_given=$XDG_DATA_HOME/alean ;;
  *)
    case ${HOME:-} in
      /*) data_given=$HOME/.local/share/alean ;;
      *) die "cannot find the data directory: set HOME or XDG_DATA_HOME to an absolute path" ;;
    esac
    ;;
esac

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

data=$data_given
mkdir -p "$data"
# -P as in plugin/bin/alean: without it, cd takes `link/..` for the directory that holds the link.
data=$(cd -P "$data" && pwd -P)

# plugin/bin/alean never runs an alean inside the repository it is called from, by the given name
# or by the resolved path, so an installation there would be of no use here.
root=$(pwd -P)
while [ "$root" != / ] && [ ! -e "$root/.git" ] && [ ! -L "$root/.git" ]; do
  root=${root%/*}
  root=${root:-/}
done
if [ -e "$root/.git" ] || [ -L "$root/.git" ]; then
  bin=$data/bin
  [ ! -d "$bin" ] || bin=$(cd "$bin" && pwd -P)
  for dir in "$data_given" "$data" "$bin"; do
    while :; do
      [ ! "$dir" -ef "$root" ] ||
        die "the data directory is inside the current repository; set XDG_DATA_HOME outside it"
      [ "$dir" != / ] || break
      dir=${dir%/*}
      dir=${dir:-/}
    done
  done
fi

# Remove what an install that was killed left, but only its staging directory and, in today's
# bin, a new alean that equals the one it unpacked. Anything else it may have left is named,
# never removed: bin can point to another volume since, where a file of the same name is
# another installation's. A staging directory that had begun to replace files may hold the only
# copy of an old file and stays. Nothing here may stop the installation: every step that can
# fail only says so. A run is named by its process id, with -N added when that name was taken.
# A run with this process id is not this one, which has made nothing yet: in a container the
# installer can be PID 1 on every retry. One installer per data directory at a time is
# assumed: two containers that share it, both PID 1, would take each other's staging for a
# leftover. A bin shared by installers with separate data directories is not supported either.
# Its notices are written best effort: one that cannot be written does not end the run.
note() { say "$@" || :; }
nl='
'
for old in "$data"/.bundle-*; do
  [ -d "$old" ] || continue
  id=${old##*/.bundle-}
  pid=${id%%-*}
  case $pid in '' | 0* | *[!0-9]* | ???????????*) continue ;; esac
  [ "$pid" -le 2147483647 ] || continue
  n=${id#"$pid"}
  case $n in '' | -[1-9] | -[1-9][0-9] | -100) ;; *) continue ;; esac
  [ "$pid" = $$ ] || ! kill -0 "$pid" 2>/dev/null || continue
  f=$data/bin/.alean-$id
  if [ -f "$f" ] && [ ! -h "$f" ] && [ -f "$old/unpack/alean" ] && cmp -s "$f" "$old/unpack/alean"; then
    rm -f "$f" 2>/dev/null || note "could not remove $f, left by a stopped installation; it stays"
  elif [ -e "$f" ] || [ -h "$f" ]; then
    note "$f could not be shown to be a copy left by a stopped installation; it stays"
  fi
  # The bin it wrote to, recorded with a trailing bar so that no trailing newline is lost. What
  # is there is only named.
  # Only a whole record is used: an absolute path, a newline and the bar.
  was=
  if [ -e "$old/bin" ] || [ -h "$old/bin" ]; then
    was=$(cat "$old/bin" 2>/dev/null) || was=
    case $was in
      /*"$nl|") was=${was%?|} ;;
      *) was= && note "$old/bin cannot be used; what that installation left in bin is not looked for" ;;
    esac
  fi
  if [ -n "$was" ]; then
    for f in "$was/.alean-$id" "$was/.alean-old-$id"; do
      [ "$f" != "$data/bin/.alean-$id" ] || [ ! -e "$f" ] || continue
      if [ -e "$f" ] || [ -h "$f" ]; then
        note "$f may be a file a stopped installation left; it stays"
      fi
    done
  fi
  if [ -e "$old/placing" ]; then
    note "$old holds files of an installation that stopped halfway; remove it when you do not need them"
  else
    rm -rf "$old" 2>/dev/null || note "could not remove all of $old, left by a stopped installation"
  fi
done

id=$$
n=0
while [ -e "$data/.bundle-$id" ] || [ -h "$data/.bundle-$id" ] ||
  [ -e "$data/bin/.alean-$id" ] || [ -h "$data/bin/.alean-$id" ] ||
  [ -e "$data/bin/.alean-old-$id" ] || [ -h "$data/bin/.alean-old-$id" ]; do
  n=$((n + 1))
  [ "$n" -le 100 ] || die "each staging name for process id $$ up to -100 is taken by $data/.bundle-<name> or $data/bin/.alean-<name> or .alean-old-<name>; look at what they keep before you remove any"
  id=$$-$n
done
stage=$data/.bundle-$id
new=$data/bin/.alean-$id
# The copy of an old file, set in $kept: in its own directory, so putting it back is a rename
# there, also when bin is a link to another volume. No command substitution: the cleanup runs
# when stdout may be closed.
backup() {
  case $1 in
    bin/alean) kept=$data/bin/.alean-old-$id ;;
    *) kept=$stage/old/$1 ;;
  esac
}
placing=
done_ok=
cleanup() {
  status=$?
  trap - EXIT HUP INT TERM
  # Nothing may end the restoring early, not even a message that nobody reads.
  trap '' PIPE
  set +e
  lost=
  if [ -z "$done_ok" ]; then
    # Put back every file this run replaced, and remove the ones it added, alean first. When a
    # file cannot be put back, the ones placed before it stay new, so that no new alean runs
    # with an old licence, and their old files are kept and named.
    reverse=
    for pair in $placing; do reverse="$pair $reverse"; done
    for pair in $reverse; do
      src=${pair%%:*} rel=${pair#*:}
      # Not replaced yet: a rename on one file system happens as a whole or not at all.
      [ ! -e "$data/$src" ] || continue
      backup "$rel"
      if [ -n "$lost" ]; then
        [ ! -e "$kept" ] || lost="$lost $rel"
      elif [ -e "$kept" ]; then
        mv -f "$kept" "$data/$rel" || [ ! -e "$kept" ] || lost="$lost $rel"
      elif [ -e "$stage/new-${rel#*/}" ]; then
        rm -f "$data/$rel"
      fi
    done
    [ "$status" -ne 0 ] || status=1
  fi
  for rel in $lost; do backup "$rel"; say "could not restore $data/$rel; the old file is $kept"; done
  rm -f "$new"
  backup bin/alean
  case " $lost " in *" bin/alean "*) ;; *) rm -f "$kept" ;; esac
  [ -n "$lost" ] || rm -rf "$stage"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 141' PIPE

mkdir -m 700 "$stage" "$stage/old" "$stage/old/bin" "$stage/unpack"

if [ -z "$archive" ]; then
  case $(uname -s)-$(uname -m) in
    Darwin-arm64) target=aarch64-apple-darwin ;;
    Linux-x86_64 | Linux-amd64) target=x86_64-unknown-linux-gnu ;;
    Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-gnu ;;
    *) die "no release for $(uname -s) $(uname -m)" ;;
  esac
  name=alean-v$VERSION-$target
  url=$REPO_URL/releases/download/v$VERSION
  for f in "$name.tar.gz" "$name.sha256"; do
    # -q first keeps ~/.curlrc out; HTTPS only, redirects included.
    curl -q --fail --silent --show-error --location --proto =https --proto-redir =https \
      --output "$stage/$f" "$url/$f" ||
      die "could not download $url/$f (is release v$VERSION published?)"
  done
  archive=$stage/$name.tar.gz
  sums=$stage/$name.sha256
else
  [ -f "$archive" ] || die "no archive at $archive"
  sums=${archive%.tar.gz}.sha256
  [ -f "$sums" ] || die "no checksum file at $sums"
fi

# 1. Checksum.
want=$(cut -d' ' -f1 <"$sums" | head -n 1)
have=$(sha256 "$archive")
[ -n "$want" ] && [ "$want" = "$have" ] ||
  die "checksum mismatch for $archive: expected $want, got $have; nothing was installed"

# 2. Exactly the three expected names. The block file (the text of `alean block`, named by
# `alean manifest --json`) is checked like the others but not installed.
# The status of tar itself: in a pipe, sh and dash return the status of sort.
members=$(tar -tzf "$archive") || die "cannot read $archive"
list=$(printf '%s\n' "$members" | LC_ALL=C sort)
expected=$(printf '%s\n' LICENSE alean alean-block.md)
# The releases up to 0.4.0 have no block file. While this installer downloads one of them,
# their two names are the whole list; from the first release with the block file it is required.
case $VERSION in
  0.[0-3].* | 0.4.0)
    older=$(printf '%s\n' LICENSE alean)
    [ "$list" != "$older" ] || expected=$older
    ;;
esac
[ "$list" = "$expected" ] ||
  die "unexpected file list in $archive, expected exactly LICENSE, alean and alean-block.md; nothing was installed"

# 3. Unpack into staging; every member must be a regular file.
tar -xzf "$archive" -C "$stage/unpack" || die "cannot unpack $archive"
# shellcheck disable=SC2012 # the names were checked above
[ "$(ls -A "$stage/unpack" | LC_ALL=C sort)" = "$expected" ] ||
  die "unexpected files after unpacking; nothing was installed"
for f in $expected; do
  [ -f "$stage/unpack/$f" ] && [ ! -h "$stage/unpack/$f" ] ||
    die "$f is not a regular file in the archive; nothing was installed"
done
for pair in LICENSE:alean LICENSE:alean-block.md alean:alean-block.md; do
  [ -e "$stage/unpack/${pair#*:}" ] || continue
  [ ! "$stage/unpack/${pair%:*}" -ef "$stage/unpack/${pair#*:}" ] ||
    die "${pair%:*} and ${pair#*:} are one file in the archive; nothing was installed"
done

# 4. The new alean runs in bin and is this version, with a minimal environment. bin may be a
# link to another file system: one that runs no programs, or that a file enters only by a copy.
chmod 755 "$stage/unpack/alean"
mkdir -p "$data/bin"
# Where bin is, for a later run that finds this one stopped halfway: the bar keeps a trailing
# newline of the path.
(cd -P "$data/bin" && pwd -P && printf '|') >"$stage/bin"
cp -p "$stage/unpack/alean" "$new"
got=$(cd / && env -i HOME="$stage" PATH=/usr/bin:/bin "$new" version 2>&1) ||
  die "the new alean does not run: $got"
[ "$got" = "alean $VERSION" ] || die "the new alean reports '$got', expected 'alean $VERSION'"

# 5. Move into place, alean last. Each replaced file is kept until the end.
# $data/LICENSE belongs to the engine: `alean engine install` writes it.
chmod 644 "$stage/unpack/LICENSE"
pairs=".bundle-$id/unpack/LICENSE:LICENSE-alean bin/.alean-$id:bin/alean"
# Keep a copy of each old file first; each new file then replaces its old one in one rename,
# so the old installation stays whole until the last rename.
for pair in $pairs; do
  rel=${pair#*:}
  if [ -e "$data/$rel" ] || [ -h "$data/$rel" ]; then
    [ -f "$data/$rel" ] && [ ! -h "$data/$rel" ] ||
      die "$data/$rel is not a regular file; nothing was installed"
    backup "$rel"
    ln "$data/$rel" "$kept" 2>/dev/null || cp -p "$data/$rel" "$kept"
  else
    : >"$stage/new-${rel#*/}"
  fi
done
: >"$stage/placing"
placing=$pairs
for pair in $pairs; do
  mv -f "$data/${pair%%:*}" "$data/${pair#*:}"
done
printf 'alean install: installed alean %s:\n%s\n%s\n' \
  "$VERSION" "$data/bin/alean" "$data/LICENSE-alean"
done_ok=1
