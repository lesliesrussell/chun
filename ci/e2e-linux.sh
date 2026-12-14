#!/usr/bin/env bash
# chun-il6, chun-7ml
# The brief's "done" check, automated, for fully static Linux binaries:
#   1. build chun in the musl builder image, and check it is static;
#   2. in clean containers with ONLY the chun binary and a C compiler (no Chez,
#      no Rust): one glibc distro (Debian, gcc + libc6-dev) and one musl distro
#      (Alpine, gcc + musl-dev), run
#      `chun init demo && cd demo && chun run && chun test && chun build`,
#      and check the executable is static;
#   3. run the executables in an empty image (FROM scratch: no libc, no shell),
#      in bare Alpine and in bare Debian; run chun itself in scratch too.
set -euo pipefail
cd "$(dirname "$0")/.."
ENGINE=${ENGINE:-podman}
# chun-ktf.2
# CHUN_ARCH=amd64|arm64 runs everything as that Linux architecture (under
# Rosetta or QEMU on a host of the other architecture). Empty: native.
ARCH=${CHUN_ARCH:-}
PLAT=(); SUF=""
if [ -n "$ARCH" ]; then PLAT=(--platform "linux/$ARCH"); SUF="-$ARCH"; fi
BUILDER=${CHUN_BUILDER_IMAGE:-chun-musl-builder:latest$SUF}
STEPS=${CHUN_E2E_STEPS:-"run test build"}
out=$(mktemp -d); trap '/bin/rm -rf "$out"' EXIT

# The local image store may contain both architectures under the same base
# image tag. Use the builder's platform for every container in the matrix.
if [ -z "$ARCH" ]; then
    builder_arch=$("$ENGINE" image inspect --format '{{.Architecture}}' "$BUILDER")
    PLAT=(--platform "linux/$builder_arch")
fi

# Fails unless $1 (inside the container) is a static ELF: no program
# interpreter, no shared-library dependencies.
static_check='is_static() { test -s "$1" || { echo "$1 is missing"; exit 1; }; if readelf -lW "$1" | grep -q "INTERP" || readelf -dW "$1" | grep -q "(NEEDED)"; then echo "$1 is not static"; readelf -dW "$1" | grep NEEDED || true; exit 1; fi; echo "$1: static"; }'

echo "==> building chun in $BUILDER"
$ENGINE volume create chun-cargo-target-musl$SUF >/dev/null 2>&1 || true
$ENGINE run ${PLAT[@]+"${PLAT[@]}"} --rm -v "$PWD":/src:ro -v chun-cargo-target-musl$SUF:/target -v "$out":/out "$BUILDER" bash -euo pipefail -c "
  $static_check
  echo \"builder architecture: \$(uname -m)\"
  cd /src
  CARGO_TARGET_DIR=/target cargo build --release -q
  cp /target/release/chun /out/chun
  is_static /out/chun"

cc_image() { # name, base image, install command
    printf 'FROM %s\nRUN %s\n' "$2" "$3" | $ENGINE build ${PLAT[@]+"${PLAT[@]}"} -q -t "$1" - >/dev/null
}
cc_image chun-e2e-cc:latest$SUF docker.io/library/debian:trixie-slim \
    'apt-get update -qq && apt-get install -y -qq --no-install-recommends gcc libc6-dev binutils >/dev/null && rm -rf /var/lib/apt/lists/*'
cc_image chun-e2e-cc-alpine:latest$SUF docker.io/library/alpine:3.22 \
    'apk add --no-cache bash gcc musl-dev binutils >/dev/null'

for img in chun-e2e-cc chun-e2e-cc-alpine; do
    echo "==> init/run/test/build in clean $img"
    $ENGINE run ${PLAT[@]+"${PLAT[@]}"} --rm -v "$out":/out -e STEPS="$STEPS" "$img:latest$SUF" bash -euo pipefail -c "
      $static_check
      install -m755 /out/chun /usr/local/bin/chun
      if command -v scheme || command -v chez || command -v cargo; then echo 'image not clean'; exit 1; fi
      cd /tmp
      chun init demo
      cd demo
      for s in \$STEPS; do echo \"--- chun \$s\"; chun \$s; done
      is_static build/demo
      test -s build/demo.NOTICE
      grep -q 'musl C library' build/demo.NOTICE
      cp build/demo /out/demo-$img"
done

echo "==> run the executables where there is nothing else"
printf 'FROM scratch\nCOPY demo-chun-e2e-cc demo-chun-e2e-cc-alpine chun /\n' > "$out/Containerfile"
cp "$out/Containerfile" "$out/Dockerfile" # chun-ktf.3: docker only reads Dockerfile
$ENGINE build ${PLAT[@]+"${PLAT[@]}"} -q -t chun-e2e-scratch:latest$SUF "$out" >/dev/null
for d in demo-chun-e2e-cc demo-chun-e2e-cc-alpine; do
    got=$($ENGINE run ${PLAT[@]+"${PLAT[@]}"} --rm chun-e2e-scratch:latest$SUF "/$d" Linux)
    echo "scratch: $d -> $got"
    [ "$got" = "Hello, Linux!" ]
done
$ENGINE run ${PLAT[@]+"${PLAT[@]}"} --rm chun-e2e-scratch:latest$SUF /chun --version
for base in docker.io/library/alpine:3.22 docker.io/library/debian:trixie-slim; do
    for d in demo-chun-e2e-cc demo-chun-e2e-cc-alpine; do
        got=$($ENGINE run ${PLAT[@]+"${PLAT[@]}"} --rm -v "$out/$d":/demo:ro "$base" /demo Linux)
        echo "$base: $d -> $got"
        [ "$got" = "Hello, Linux!" ]
    done
done
echo "PASS: e2e-linux"
ci/e2e-runtime-linux.sh "$out" "${PLAT[1]}"
