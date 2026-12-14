#!/usr/bin/env bash
# Called after e2e-linux.sh has built chun and the clean compiler images.
set -euo pipefail
out=$1
platform=(--platform "$2")
engine=${ENGINE:-podman}
arch=${CHUN_ARCH:-}
suffix=""
if [ -n "$arch" ]; then suffix="-$arch"; fi
fixtures="$PWD/tests/fixtures/tls"
server=""
cleanup() {
    if [ -n "$server" ]; then "$engine" rm -f "$server" >/dev/null; fi
}
trap cleanup EXIT

for compiler in chun-e2e-cc chun-e2e-cc-alpine; do
    "$engine" run ${platform[@]+"${platform[@]}"} --rm -v "$out":/out -v "$PWD/examples/api":/example:ro \
        -e "COMPILER=$compiler" "$compiler:latest$suffix" bash -euo pipefail -c '
        install -m755 /out/chun /usr/local/bin/chun
        cd /tmp
        chun init api
        cd api
        cp /example/src/main.ss src/main.ss
        cp /example/test/api.test.ss test/api.test.ss
        chun test
        chun build
        if readelf -lW build/api | grep -q INTERP || readelf -dW build/api | grep -q NEEDED; then
            echo "example is not static" >&2
            exit 1
        fi
        cp build/api "/out/api-$COMPILER"'
done

mkdir -p "$out/runtime"
cp "$out"/api-chun-e2e-cc "$out"/api-chun-e2e-cc-alpine "$out/runtime/"
printf 'FROM scratch\nCOPY api-chun-e2e-cc api-chun-e2e-cc-alpine /\n' > "$out/runtime/Dockerfile"
scratch="chun-e2e-runtime-scratch:latest$suffix"
"$engine" build ${platform[@]+"${platform[@]}"} -q -t "$scratch" "$out/runtime" >/dev/null

check() {
    local image=$1 binary=$2
    shift 2
    local args=() certificate=() cert_mount=() port
    if [ "$#" -ne 0 ]; then
        args=(/certs/localhost.pem /certs/localhost-key.pem)
        certificate=("$fixtures/localhost.pem")
        cert_mount=(-v "$fixtures":/certs:ro)
    fi
    server=$("$engine" run ${platform[@]+"${platform[@]}"} -d -p 127.0.0.1::3000 \
        ${cert_mount[@]+"${cert_mount[@]}"} ${mount[@]+"${mount[@]}"} "$image" "/$binary" ${args[@]+"${args[@]}"})
    port=$("$engine" port "$server" 3000/tcp)
    if ! python3 ci/runtime-client.py "${port##*:}" ${certificate[@]+"${certificate[@]}"}; then
        "$engine" logs "$server" >&2 || true
        return 1
    fi
    cleanup
    server=""
}

for image in "$scratch" docker.io/library/alpine:3.22 docker.io/library/debian:trixie-slim; do
    for binary in api-chun-e2e-cc api-chun-e2e-cc-alpine; do
        mount=()
        if [ "$image" != "$scratch" ]; then mount=(-v "$out/$binary":"/$binary":ro); fi
        echo "==> standard modules in $image ($binary)"
        check "$image" "$binary"
        check "$image" "$binary" tls
    done
done
echo "PASS: e2e-runtime-linux"
