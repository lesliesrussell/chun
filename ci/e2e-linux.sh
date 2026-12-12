#!/usr/bin/env bash
# chun-il6
# The brief's "done" check, automated:
#   1. build chun for Linux in the builder image;
#   2. in a clean container with ONLY the chun binary and a C toolchain
#      (gcc + libc6-dev; no Chez, no Rust), run
#      `chun init demo && cd demo && chun run && chun test && chun build`;
#   3. run the resulting executable in a bare debian:trixie-slim (no compiler,
#      no Chez).
set -euo pipefail
cd "$(dirname "$0")/.."
ENGINE=${ENGINE:-podman}
BUILDER=${CHUN_BUILDER_IMAGE:-chun-builder:latest}
CC_IMAGE=chun-e2e-cc:latest
STEPS=${CHUN_E2E_STEPS:-"run test build"}
out=$(mktemp -d); trap '/bin/rm -rf "$out"' EXIT

echo "==> building chun in $BUILDER"
$ENGINE volume create chun-cargo-target >/dev/null 2>&1 || true
$ENGINE run --rm -v "$PWD":/src:ro -v chun-cargo-target:/target -v "$out":/out "$BUILDER" bash -euo pipefail -c \
  'cd /src && CARGO_TARGET_DIR=/target cargo build --release -q && cp /target/release/chun /out/chun'

echo "==> clean C-toolchain image"
printf 'FROM docker.io/library/debian:trixie-slim\nRUN apt-get update -qq && apt-get install -y -qq --no-install-recommends gcc libc6-dev >/dev/null && rm -rf /var/lib/apt/lists/*\n' \
  | $ENGINE build -q -t "$CC_IMAGE" - >/dev/null

echo "==> init/run/test/build in clean container"
$ENGINE run --rm -v "$out":/out -e STEPS="$STEPS" "$CC_IMAGE" bash -euo pipefail -c '
  install -m755 /out/chun /usr/local/bin/chun
  if command -v scheme || command -v chez || command -v cargo; then echo "image not clean"; exit 1; fi
  cd /tmp && chun init demo && cd demo
  for s in $STEPS; do echo "--- chun $s"; chun $s; done
  cp build/demo /out/demo'

echo "==> run the built executable in a bare container"
$ENGINE run --rm -v "$out/demo":/demo:ro docker.io/library/debian:trixie-slim bash -euo pipefail -c '
  if command -v cc || command -v scheme; then echo "image not bare"; exit 1; fi
  got=$(/demo Linux); echo "$got"
  [ "$got" = "Hello, Linux!" ]'
echo "PASS: e2e-linux"
