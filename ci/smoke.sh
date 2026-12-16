#!/usr/bin/env bash
# chun-ktf.4
# Smoke test one release archive as a user would get it:
#   ci/smoke.sh dist/chun-VERSION-TARGET.tar.gz
# checks its .sha256, that it holds exactly the expected files, then with
# only the unpacked chun on PATH: --version, init, run, test, build, and runs
# the executable it built. Needs a C compiler (for chun build), not Chez.
set -euo pipefail

die() { echo "error: $*" >&2; exit 1; }
[ $# -eq 1 ] || die "usage: ci/smoke.sh ARCHIVE"
archive=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
[ -s "$archive" ] || die "$archive is missing"
[ -s "$archive.sha256" ] || die "$archive.sha256 is missing"
(cd "$(dirname "$archive")" && shasum -a 256 -c "$(basename "$archive").sha256")

work=$(mktemp -d); trap '/bin/rm -rf "$work"' EXIT
tar -C "$work" -xzf "$archive"
name=$(basename "$archive" .tar.gz)
got=$(cd "$work" && find . -mindepth 1 | LC_ALL=C sort | tr '\n' ' ')
want="./$name ./$name/LICENSE ./$name/NOTICE ./$name/README.md ./$name/THIRD-PARTY-LICENSES ./$name/chun ./$name/chun.1 "
[ "$got" = "$want" ] || die "archive contents: got '$got', want '$want'"

if command -v scheme >/dev/null || command -v chez >/dev/null; then
    die "Chez Scheme is on PATH; the smoke test must run without it"
fi
export PATH="$work/$name:$PATH"
cd "$work"
chun --version
chun init demo
cd demo
chun run
chun test
chun build
out=$(./build/demo Smoke)
echo "build/demo -> $out"
[ "$out" = "Hello, Smoke!" ] || die "build/demo printed '$out'"
# On macOS, the binaries may link only system libraries (no Homebrew dylibs:
# a user who downloads chun has none).
if [ "$(uname -s)" = Darwin ]; then
    for f in "$work/$name/chun" build/demo; do
        bad=$(otool -L "$f" | tail -n +2 | awk '{print $1}' | grep -Ev '^(/usr/lib/|/System/Library/)' || true)
        [ -z "$bad" ] || die "$f links non-system libraries: $bad"
        echo "$f: system libraries only"
    done
fi
echo "PASS: smoke $name"
