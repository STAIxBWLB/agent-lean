#!/usr/bin/env bash
# Pack one release archive: alean, LICENSE with the notices of what is linked into it, and
# alean-block.md with the text of `alean block`.
#   scripts/package-release.sh <tag> <rust target> <path to alean> <output directory> [<block>]
# <block> is a file with the text of `alean block` of the same source, for a binary that does
# not run on this machine; without it the binary prints it.
set -euo pipefail

tag="${1:?release tag is required}"
target="${2:?Rust target is required}"
binary="${3:?path to alean is required}"
output="${4:?output directory is required}"
block="${5:-}"
max_bytes=$((5 * 1000 * 1000))

[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9]+([.-][A-Za-z0-9]+)*)?$ ]] ||
  { echo "Invalid release tag: $tag" >&2; exit 2; }
case "$target" in
  aarch64-apple-darwin | x86_64-unknown-linux-gnu | aarch64-unknown-linux-gnu) ;;
  *) echo "Unsupported target: $target" >&2; exit 2 ;;
esac
[[ -f "$binary" && -x "$binary" ]] || { echo "Missing executable: $binary" >&2; exit 1; }
# Run the given file, not a command of that name on PATH.
[[ "$binary" == */* ]] || binary="./$binary"

project="$(cd "$(dirname "$0")/.." && pwd)"

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi |
    cut -d' ' -f1
}

mkdir -p "$output"
output="$(cd "$output" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
unset TAR_OPTIONS
export COPYFILE_DISABLE=1

mkdir "$work/pack"
install -m 755 "$binary" "$work/pack/alean"
install -m 644 "$project/LICENSE" "$work/pack/LICENSE"
"$project/scripts/notices.py" "$target" >>"$work/pack/LICENSE"
if [[ -n "$block" ]]; then
  install -m 644 "$block" "$work/pack/alean-block.md"
else
  "$binary" block >"$work/pack/alean-block.md"
  chmod 644 "$work/pack/alean-block.md"
fi
[[ -s "$work/pack/alean-block.md" ]] || { echo "The block file is empty" >&2; exit 1; }

stem="alean-$tag-$target"
# No builder's user name in the archive. bsdtar would also store extended attributes that
# GNU tar warns about when unpacking.
if tar --version | grep -q bsdtar; then
  tar_flags=(--uid 0 --gid 0 --uname root --gname root --no-xattrs --no-mac-metadata -czf)
else
  tar_flags=(--owner=0 --group=0 --numeric-owner -czf)
fi
tar "${tar_flags[@]}" "$output/$stem.tar.gz" -C "$work/pack" alean LICENSE alean-block.md
size="$(wc -c <"$output/$stem.tar.gz" | tr -d ' ')"
if (( size > max_bytes )); then
  rm -f "$output/$stem.tar.gz"
  echo "$stem.tar.gz is $size bytes, above the budget of $max_bytes" >&2
  exit 1
fi
sum="$(sha256 "$output/$stem.tar.gz")"
printf '%s  %s\n' "$sum" "$stem.tar.gz" >"$output/$stem.sha256"
echo "$output/$stem.tar.gz: $size bytes"
