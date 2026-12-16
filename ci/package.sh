#!/usr/bin/env bash
# chun-ktf.4
# Package one release archive:
#   ci/package.sh TARGET BINARY
# makes dist/chun-VERSION-TARGET.tar.gz (VERSION from Cargo.toml) holding
# chun-VERSION-TARGET/{chun, chun.1, NOTICE, LICENSE, THIRD-PARTY-LICENSES, README.md},
# and dist/chun-VERSION-TARGET.tar.gz.sha256.
# Needs dist/THIRD-PARTY-LICENSES (`just licenses`). Fails on anything missing.
set -euo pipefail
cd "$(dirname "$0")/.."

die() { echo "error: $*" >&2; exit 1; }
[ $# -eq 2 ] || die "usage: ci/package.sh TARGET BINARY"
target=$1 bin=$2
case "$target" in
    aarch64-apple-darwin | x86_64-unknown-linux-musl | aarch64-unknown-linux-musl) ;;
    *) die "unknown target '$target'" ;;
esac
[ -x "$bin" ] || die "$bin is not an executable file"
[ -s dist/THIRD-PARTY-LICENSES ] || die "dist/THIRD-PARTY-LICENSES is missing (run: just licenses)"

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n1)
[ -n "$version" ] || die "no version in Cargo.toml"

name="chun-$version-$target"
stage=$(mktemp -d); trap '/bin/rm -rf "$stage"' EXIT
mkdir "$stage/$name"
/bin/cp "$bin" "$stage/$name/chun"
/bin/cp NOTICE LICENSE README.md man/chun.1 dist/THIRD-PARTY-LICENSES "$stage/$name/"
chmod 755 "$stage/$name/chun"

mkdir -p dist
# Owner fixed to root so the archive does not record the build machine's user.
# GNU tar (Linux) and bsdtar (macOS) spell that differently; bsdtar must also
# leave out extended attributes, or the archive gets AppleDouble ._ entries.
if tar --version | grep -q 'GNU tar'; then
    tar -C "$stage" -czf "dist/$name.tar.gz" --owner 0 --group 0 "$name"
else
    COPYFILE_DISABLE=1 tar -C "$stage" -czf "dist/$name.tar.gz" --no-xattrs --no-mac-metadata \
        --uid 0 --gid 0 --uname root --gname root "$name"
fi
if tar -tzf "dist/$name.tar.gz" | grep -q '/\._'; then die "dist/$name.tar.gz has AppleDouble ._ entries"; fi
(cd dist && shasum -a 256 "$name.tar.gz" >"$name.tar.gz.sha256")
echo "dist/$name.tar.gz"
cat "dist/$name.tar.gz.sha256"
