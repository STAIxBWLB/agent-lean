#!/usr/bin/env bash
# Pack one release archive: alean, and LICENSE with the notices of what is linked into it.
#   scripts/package-release.sh <tag> <rust target> <path to alean> <output directory>
set -euo pipefail

tag="${1:?release tag is required}"
target="${2:?Rust target is required}"
binary="${3:?path to alean is required}"
output="${4:?output directory is required}"
max_bytes=$((5 * 1000 * 1000))

[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9]+([.-][A-Za-z0-9]+)*)?$ ]] ||
  { echo "Invalid release tag: $tag" >&2; exit 2; }
case "$target" in
  aarch64-apple-darwin | x86_64-unknown-linux-gnu | aarch64-unknown-linux-gnu) ;;
  *) echo "Unsupported target: $target" >&2; exit 2 ;;
esac
[[ -f "$binary" && -x "$binary" ]] || { echo "Missing executable: $binary" >&2; exit 1; }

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
notices="$("$project/scripts/notices.py" "$target")"
printf '%s\n%s\n' "$(cat "$project/LICENSE")" "$notices" >"$work/pack/LICENSE"
chmod 644 "$work/pack/LICENSE"

stem="alean-$tag-$target"
# No builder's user name in the archive. bsdtar would also store extended attributes that
# GNU tar warns about when unpacking.
if tar --version | grep -q bsdtar; then
  tar_flags=(--uid 0 --gid 0 --uname root --gname root --no-xattrs --no-mac-metadata -czf)
else
  tar_flags=(--owner=0 --group=0 --numeric-owner -czf)
fi
tar "${tar_flags[@]}" "$output/$stem.tar.gz" -C "$work/pack" alean LICENSE
size="$(wc -c <"$output/$stem.tar.gz" | tr -d ' ')"
if (( size > max_bytes )); then
  rm -f "$output/$stem.tar.gz"
  echo "$stem.tar.gz is $size bytes, above the budget of $max_bytes" >&2
  exit 1
fi
(cd "$output" && printf '%s  %s\n' "$(sha256 "$stem.tar.gz")" "$stem.tar.gz" >"$stem.sha256")
echo "$output/$stem.tar.gz: $size bytes"
