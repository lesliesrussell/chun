#!/usr/bin/env bash
# chun-giv: spike acceptance test (Linux). Builds inside the Chez builder image,
# then runs the binary in a bare debian:trixie-slim (no compiler, no Chez).
set -euo pipefail
cd "$(dirname "$0")"
IMG=${CHUN_BUILDER_IMAGE:-chun-chez-builder:10.4.1}
out=$(mktemp -d); trap '/bin/rm -rf "$out"' EXIT
podman run --rm -v "$PWD":/src:ro -v "$out":/out "$IMG" bash -euo pipefail -c \
  'cp -r /src /w && cd /w && CHEZ=/opt/chez/bin/scheme CHEZ_LIB=$(echo /opt/chez/lib/csv*/t*) ./build.sh >/dev/null && cp build/hello /out/'
podman run --rm -v "$out/hello":/hello:ro docker.io/library/debian:trixie-slim bash -c '
  set -u; fail() { echo "FAIL: $*" >&2; exit 1; }
  ! command -v scheme && ! command -v cc || fail "image is not bare"
  [ "$(/hello bare)" = "hello, bare" ] || fail output
  /hello x --exit7 >/dev/null; [ $? = 7 ] || fail "exit code"
  err=$(/hello x --fail 2>&1 >/dev/null); [ $? = 70 ] || fail "error exit"
  case "$err" in *"deliberate failure"*) ;; *) fail "message: $err";; esac
  echo "PASS: spike binary runs in bare Linux container"'
