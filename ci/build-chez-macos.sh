#!/usr/bin/env bash
# chun-i8d
# Builds the pinned Chez Scheme for macOS 11 and later, into chun's dev
# cache, where build.rs looks for it. Homebrew's Chez targets the macOS it was
# built on, so binaries linked against it would not run on older macOS.
set -euo pipefail
VERSION=10.4.1
MIN=11.0
PREFIX="${XDG_CACHE_HOME:-$HOME/.cache}/chun-dev/chez-$VERSION-macos${MIN%.0}"
if [ -x "$PREFIX/bin/scheme" ]; then echo "already built: $PREFIX"; exit 0; fi
work=$(mktemp -d); trap '/bin/rm -rf "$work"' EXIT
curl -fsSL "https://github.com/cisco/ChezScheme/releases/download/v$VERSION/csv$VERSION.tar.gz" | tar xz -C "$work"
cd "$work/csv$VERSION"
export MACOSX_DEPLOYMENT_TARGET=$MIN
./configure --disable-x11 --disable-curses --installprefix="$PREFIX" >/dev/null
make -j"$(sysctl -n hw.ncpu)" >/dev/null
make install >/dev/null
echo "built: $PREFIX"
