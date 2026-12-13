#!/usr/bin/env bash
# Pack one release archive: alean, the pinned upstream ripwire, LICENSE (agent-lean's) and
# LICENSE-ripwire. The engine archive and binary are checked against the pin in the source
# alean is built from (crates/lean-engine), never a second copy of the hashes.
#   scripts/package-release.sh <tag> <rust target> <path to alean> <output directory>
set -euo pipefail

tag="${1:?release tag is required}"
target="${2:?Rust target is required}"
binary="${3:?path to alean is required}"
output="${4:?output directory is required}"
max_bytes=$((20 * 1000 * 1000))

[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9]+([.-][A-Za-z0-9]+)*)?$ ]] ||
  { echo "Invalid release tag: $tag" >&2; exit 2; }
case "$target" in
  aarch64-apple-darwin) platform=macos-arm64 ;;
  x86_64-unknown-linux-gnu) platform=linux-x64 ;;
  aarch64-unknown-linux-gnu) platform=linux-arm64 ;;
  *) echo "Unsupported target: $target" >&2; exit 2 ;;
esac
[[ -f "$binary" && -x "$binary" ]] || { echo "Missing executable: $binary" >&2; exit 1; }

project="$(cd "$(dirname "$0")/.." && pwd)"
lib="$project/crates/lean-engine/src/lib.rs"
# The PIN table: `version: "x"`, then per platform `platform`, `archive_sha256`, `binary_sha256`.
read -r pin_version archive_sha binary_sha < <(awk -v want="$platform" '
  /^pub const PIN: PinTable/ { inpin = 1 }
  inpin && /version: "/ && !v { split($0, a, "\""); v = a[2] }
  inpin && /platform: "/ { split($0, a, "\""); p = a[2] }
  inpin && p == want && /archive_sha256: "/ { split($0, a, "\""); s = a[2] }
  inpin && p == want && /binary_sha256: "/ { split($0, a, "\""); b = a[2] }
  inpin && /^};/ { inpin = 0 }
  END { if (v && s && b) print v, s, b }
' "$lib") || true
[[ "${archive_sha:-}" =~ ^[0-9a-f]{64}$ && "${binary_sha:-}" =~ ^[0-9a-f]{64}$ ]] ||
  { echo "No pin for $platform in $lib" >&2; exit 1; }
releases="$(sed -n 's/^pub const RELEASES: &str = "\(https:[^"]*\)";$/\1/p' \
  "$project/crates/lean-engine/src/install.rs")"
[[ -n "$releases" ]] || { echo "No RELEASES url in lean-engine/src/install.rs" >&2; exit 1; }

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

root="ripwire-$pin_version-$platform"
url="$releases/v$pin_version/$root.tar.gz"
curl -q --fail --silent --show-error --location --proto =https --proto-redir =https \
  --output "$work/engine.tar.gz" "$url"
actual="$(sha256 "$work/engine.tar.gz")"
[[ "$actual" == "$archive_sha" ]] ||
  { echo "Engine archive sha256 $actual does not match the pin $archive_sha" >&2; exit 1; }
mkdir "$work/engine"
tar -xzf "$work/engine.tar.gz" -C "$work/engine" "$root/ripwire" "$root/LICENSE"
for f in ripwire LICENSE; do
  [[ -f "$work/engine/$root/$f" && ! -L "$work/engine/$root/$f" ]] ||
    { echo "$f is not a regular file in $url" >&2; exit 1; }
done
actual="$(sha256 "$work/engine/$root/ripwire")"
[[ "$actual" == "$binary_sha" ]] ||
  { echo "Engine binary sha256 $actual does not match the pin $binary_sha" >&2; exit 1; }

mkdir "$work/pack"
install -m 755 "$binary" "$work/pack/alean"
install -m 755 "$work/engine/$root/ripwire" "$work/pack/ripwire"
install -m 644 "$project/LICENSE" "$work/pack/LICENSE"
install -m 644 "$work/engine/$root/LICENSE" "$work/pack/LICENSE-ripwire"
[[ "$(sha256 "$work/pack/ripwire")" == "$binary_sha" ]] ||
  { echo "Engine changed while packing" >&2; exit 1; }

stem="alean-$tag-$target"
# No builder's user name in the archive. bsdtar would also store extended attributes that
# GNU tar warns about when unpacking.
if tar --version | grep -q bsdtar; then
  tar_flags=(--uid 0 --gid 0 --uname root --gname root --no-xattrs --no-mac-metadata -czf)
else
  tar_flags=(--owner=0 --group=0 --numeric-owner -czf)
fi
tar "${tar_flags[@]}" "$output/$stem.tar.gz" -C "$work/pack" alean ripwire LICENSE LICENSE-ripwire
size="$(wc -c <"$output/$stem.tar.gz" | tr -d ' ')"
if (( size > max_bytes )); then
  rm -f "$output/$stem.tar.gz"
  echo "$stem.tar.gz is $size bytes, above the budget of $max_bytes" >&2
  exit 1
fi
(cd "$output" && printf '%s  %s\n' "$(sha256 "$stem.tar.gz")" "$stem.tar.gz" >"$stem.sha256")
echo "$output/$stem.tar.gz: $size bytes"
