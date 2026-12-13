#!/usr/bin/env bash
# chun-ktf.4
# Print the CHANGELOG.md section for the version in Cargo.toml (without its
# heading), for the GitHub release notes.
#   ci/release-notes.sh           the section must exist
#   ci/release-notes.sh --dated   ... and its heading must carry a release
#                                 date: "## [X.Y.Z] - YYYY-MM-DD" (for tags)
# With TAG set (e.g. TAG=v0.1.0), also fails unless TAG is v<version>.
set -euo pipefail
cd "$(dirname "$0")/.."

die() { echo "error: $*" >&2; exit 1; }
dated=0
case "${1:-}" in
    --dated) dated=1 ;;
    "") ;;
    *) die "usage: ci/release-notes.sh [--dated]" ;;
esac

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n1)
[ -n "$version" ] || die "no version in Cargo.toml"
if [ -n "${TAG:-}" ] && [ "$TAG" != "v$version" ]; then
    die "tag $TAG does not match Cargo.toml version $version (expected v$version)"
fi

esc=${version//./\\.}
heading=$(grep -E "^## \[$esc\]" CHANGELOG.md || true)
[ -n "$heading" ] || die "CHANGELOG.md has no section '## [$version]'"
[ "$(printf '%s\n' "$heading" | wc -l)" -eq 1 ] || die "CHANGELOG.md has more than one '## [$version]' section"
if [ $dated -eq 1 ] && ! printf '%s\n' "$heading" | grep -Eq "^## \[$esc\] - [0-9]{4}-[0-9]{2}-[0-9]{2}$"; then
    die "CHANGELOG.md heading '$heading' needs a release date: '## [$version] - YYYY-MM-DD'"
fi

notes=$(awk -v h="$heading" '$0 == h { on = 1; next } on && /^## \[/ { exit } on { print }' CHANGELOG.md)
[ -n "$(printf '%s' "$notes" | tr -d '[:space:]')" ] || die "CHANGELOG.md section '$heading' is empty"
printf '%s\n' "$notes"
