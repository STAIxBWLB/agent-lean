#!/bin/sh
# Install alean into the data directory. No argument: download this version's archive from the
# release. One argument: install that local archive, with its .sha256 next to it. Running it
# again updates. It installs no engine and leaves one that is already there alone.
# It changes no shell profile and no Claude settings, and needs no root.
set -eu

VERSION=0.2.0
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

# Remove staging directories left by an install that was killed, but not one that had begun to
# replace files: it may hold the only copy of an old file.
for old in "$data"/.bundle-*; do
  [ -d "$old" ] || continue
  pid=${old##*/.bundle-}
  case $pid in '' | *[!0-9]*) continue ;; esac
  ! kill -0 "$pid" 2>/dev/null || continue
  if [ -e "$old/placing" ]; then
    say "$old/old holds files of an installation that stopped halfway; remove $old when you do not need them"
  else
    rm -rf "$old"
  fi
done

stage=$data/.bundle-$$
[ ! -e "$stage/placing" ] || die "$stage is in use; run this again"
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
    # Put back every file this run replaced, and remove the ones it added.
    for pair in $placing; do
      src=${pair%%:*} rel=${pair#*:}
      if [ "$stage/old/$rel" -ef "$data/$rel" ]; then
        continue # not replaced yet, and GNU mv refuses two names of one file
      elif [ -e "$stage/old/$rel" ]; then
        mv -f "$stage/old/$rel" "$data/$rel" || lost="$lost $rel"
      elif [ ! -e "$stage/unpack/$src" ] && [ -e "$stage/new-$src" ]; then
        rm -f "$data/$rel"
      fi
    done
    [ "$status" -ne 0 ] || status=1
  fi
  for rel in $lost; do say "could not restore $data/$rel; the old file is $stage/old/$rel"; done
  [ -n "$lost" ] || rm -rf "$stage"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 141' PIPE

rm -rf "$stage"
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

# 2. Exactly the two expected names.
list=$(tar -tzf "$archive" | LC_ALL=C sort) || die "cannot read $archive"
expected=$(printf '%s\n' LICENSE alean)
[ "$list" = "$expected" ] ||
  die "unexpected file list in $archive; nothing was installed"

# 3. Unpack into staging; every member must be a regular file.
tar -xzf "$archive" -C "$stage/unpack" || die "cannot unpack $archive"
# shellcheck disable=SC2012 # the names were checked above
[ "$(ls -A "$stage/unpack" | LC_ALL=C sort)" = "$expected" ] ||
  die "unexpected files after unpacking; nothing was installed"
for f in $expected; do
  [ -f "$stage/unpack/$f" ] && [ ! -h "$stage/unpack/$f" ] ||
    die "$f is not a regular file in the archive; nothing was installed"
done
[ ! "$stage/unpack/LICENSE" -ef "$stage/unpack/alean" ] ||
  die "LICENSE and alean are one file in the archive; nothing was installed"

# 4. The new alean runs here and is this version, with a minimal environment.
chmod 755 "$stage/unpack/alean"
got=$(cd / && env -i HOME="$stage" PATH=/usr/bin:/bin "$stage/unpack/alean" version 2>&1) ||
  die "the new alean does not run: $got"
[ "$got" = "alean $VERSION" ] || die "the new alean reports '$got', expected 'alean $VERSION'"

# 5. Move into place, alean last. Each replaced file is kept until the end.
# $data/LICENSE belongs to the engine: `alean engine install` writes it.
chmod 644 "$stage/unpack/LICENSE"
mkdir -p "$data/bin"
# The device and the mount point, either of which may hold spaces: all but the four numbers.
mount_of() {
  df_out=$(df -P "$1") || return 1
  printf '%s\n' "$df_out" |
    awk 'NR == 2 && sub(/ +[-0-9]+ +[-0-9]+ +[-0-9]+ +[-0-9]+%? +/, "\n") { print; ok = 1 }
      END { exit !ok }'
}
{ data_mount=$(mount_of "$data") && bin_mount=$(mount_of "$data/bin"); } ||
  die "df does not name the file systems of $data and $data/bin; nothing was installed"
[ "$data_mount" = "$bin_mount" ] ||
  die "$data/bin is on another file system, so alean cannot be replaced in one step; nothing was installed"
pairs="LICENSE:LICENSE-alean alean:bin/alean"
# Keep a copy of each old file first; each new file then replaces its old one in one rename,
# so the old installation stays whole until the last rename.
for pair in $pairs; do
  src=${pair%%:*} rel=${pair#*:}
  if [ -e "$data/$rel" ]; then
    [ -f "$data/$rel" ] || die "$data/$rel is not a file; nothing was installed"
    ln "$data/$rel" "$stage/old/$rel" 2>/dev/null || cp -p "$data/$rel" "$stage/old/$rel"
  else
    : >"$stage/new-$src"
  fi
done
: >"$stage/placing"
placing=$pairs
for pair in $pairs; do
  mv -f "$stage/unpack/${pair%%:*}" "$data/${pair#*:}"
done
printf 'alean install: installed alean %s:\n%s\n%s\n' \
  "$VERSION" "$data/bin/alean" "$data/LICENSE-alean"
done_ok=1
