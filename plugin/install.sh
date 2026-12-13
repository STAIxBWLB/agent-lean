#!/bin/sh
# Install the alean release bundle (alean and its pinned ripwire engine) into the data
# directory. No argument: download this version's archive from the release. One argument:
# install that local archive, with its .sha256 next to it. Running it again updates.
# It changes no shell profile and no Claude settings, and needs no root.
set -eu

VERSION=0.1.0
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
data=$(cd "$data" && pwd -P)
caller_pwd=$(pwd -P)

# Remove staging directories left by an install that was killed.
for old in "$data"/.bundle-*; do
  [ -d "$old" ] || continue
  pid=${old##*/.bundle-}
  case $pid in '' | *[!0-9]*) continue ;; esac
  kill -0 "$pid" 2>/dev/null || rm -rf "$old"
done

stage=$data/.bundle-$$
placing=
done_ok=
cleanup() {
  status=$?
  trap - EXIT HUP INT TERM
  if [ -z "$done_ok" ]; then
    # Put back every file this run replaced, and remove the ones it added.
    for pair in $placing; do
      src=${pair%%:*} rel=${pair#*:}
      if [ -e "$stage/old/$rel" ]; then
        mv -f "$stage/old/$rel" "$data/$rel" || say "could not restore $data/$rel"
      elif [ ! -e "$stage/unpack/$src" ] && [ -e "$stage/new-$src" ]; then
        rm -f "$data/$rel"
      fi
    done
    [ "$status" -ne 0 ] || status=1
  fi
  rm -rf "$stage"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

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

# 2. Exactly the four expected names.
list=$(tar -tzf "$archive" | LC_ALL=C sort) || die "cannot read $archive"
expected=$(printf '%s\n' LICENSE LICENSE-ripwire alean ripwire)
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

# 4. The new alean is this version and accepts the new engine. The staged files form a data
# directory of their own, and alean runs with a minimal PATH from outside any repository:
# alean also accepts a ripwire on PATH, so only the reported path proves which one it took.
cand=$stage/cand/alean
mkdir -p "$cand/bin"
cp "$stage/unpack/alean" "$cand/bin/alean"
cp "$stage/unpack/ripwire" "$cand/bin/ripwire"
chmod 755 "$cand/bin/alean" "$cand/bin/ripwire"
run_staged() {
  (cd / && env -i HOME="$stage/cand" PATH=/usr/bin:/bin XDG_DATA_HOME="$stage/cand" \
    "$cand/bin/alean" "$@")
}
caller_cand=$data_given/.bundle-$$/cand/alean
run_from_caller() {
  (cd "$caller_pwd" && env -i HOME="$stage/cand" PATH=/usr/bin:/bin \
    XDG_DATA_HOME="$data_given/.bundle-$$/cand" \
    "$cand/bin/alean" "$@")
}
got=$(run_staged version 2>&1) || die "the new alean does not run: $got"
[ "$got" = "alean $VERSION" ] || die "the new alean reports '$got', expected 'alean $VERSION'"
got=$(run_staged engine status 2>&1) || die "the new alean does not accept the new engine: $got"
case $got in
  *": verified at $cand/bin/ripwire") ;;
  *) die "the new alean did not verify the bundled engine: $got" ;;
esac
got=$(run_staged rw --version 2>&1) || {
  case $(uname -s)-$(uname -m) in
    Linux-x86_64 | Linux-amd64)
      die "the bundled engine cannot run here; Linux bundles require glibc 2.28 or later and x86-64-v3: $got" ;;
    Linux-*) die "the bundled engine cannot run here; Linux bundles require glibc 2.28 or later: $got" ;;
    *) die "the bundled engine cannot run here: $got" ;;
  esac
}
case $got in
  ripwire*) ;;
  *) die "the bundled engine returned unexpected output: $got" ;;
esac
if got=$(run_from_caller engine status 2>&1); then
  caller_status=0
else
  caller_status=$?
fi
case $got in
  *"(inside-repo)"*) die "the data directory is inside the current repository; set XDG_DATA_HOME outside it" ;;
esac
[ "$caller_status" -eq 0 ] || die "the new alean failed from the caller's directory: $got"
case $got in
  *": verified at $caller_cand/bin/ripwire") ;;
  *) die "the staged engine is not usable from its data directory: $got" ;;
esac
rm -rf "$stage/cand"

# 5. Move into place, alean last. Each replaced file is kept until the end.
chmod 755 "$stage/unpack/alean" "$stage/unpack/ripwire"
chmod 644 "$stage/unpack/LICENSE" "$stage/unpack/LICENSE-ripwire"
mkdir -p "$data/bin"
pairs="ripwire:bin/ripwire LICENSE-ripwire:LICENSE LICENSE:LICENSE-alean alean:bin/alean"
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
placing=$pairs
for pair in $pairs; do
  mv -f "$stage/unpack/${pair%%:*}" "$data/${pair#*:}"
done
printf 'alean install: installed alean %s:\n%s\n%s\n%s\n%s\n' \
  "$VERSION" "$data/bin/alean" "$data/bin/ripwire" "$data/LICENSE" "$data/LICENSE-alean"
done_ok=1
