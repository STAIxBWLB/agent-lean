#!/bin/sh
# The crate, plugin manifest and installer versions must agree; with a tag argument
# (v0.1.0 or v0.1.0-rc.1), also the tag without its prerelease suffix.
set -eu
cd "$(dirname "$0")/.."
crate=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
installer=$(sed -n 's/^VERSION=//p' plugin/install.sh)
plugin=$(sed -n 's/^[[:space:]]*"version":[[:space:]]*"\([^"]*\)".*/\1/p' plugin/.claude-plugin/plugin.json)
fail=0
[ -n "$crate" ] || { echo "no version in Cargo.toml [workspace.package]" >&2; exit 1; }
[ -n "$plugin" ] || { echo "no version in plugin/.claude-plugin/plugin.json" >&2; exit 1; }
if [ "$installer" != "$crate" ]; then
  echo "plugin/install.sh VERSION=$installer, crate version $crate" >&2
  fail=1
fi
if [ "$plugin" != "$crate" ]; then
  echo "plugin.json version $plugin, crate version $crate" >&2
  fail=1
fi
if [ $# -gt 0 ]; then
  case $1 in
    v*) ;;
    *) echo "tag $1 does not start with v" >&2; fail=1 ;;
  esac
  release=${1#v}
  release=${release%%-*}
  if [ "$release" != "$crate" ]; then
    echo "tag $1 is version $release, crate version $crate" >&2
    fail=1
  fi
fi
[ "$fail" -ne 0 ] || echo "versions agree: $crate"
exit "$fail"
