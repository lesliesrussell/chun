# chun task runner. Bare `just` lists recipes.
# chun-bru

set shell := ["bash", "-euo", "pipefail", "-c"]

# chun-ktf.3: container engine for the Linux recipes (CI uses docker)
engine := env('ENGINE', 'podman')

# List available recipes
[default]
[private]
default:
    @just --list --unsorted

# Fetch Rust dependencies
[group('setup')]
install:
    cargo fetch

# Run chun from source (e.g. `just run init demo`)
[group('dev')]
run *args:
    cargo run -q -- {{ args }}

# Build a release binary into target/release/chun
[group('build')]
build:
    cargo build --release

# chun-si4
# Generate dist/THIRD-PARTY-LICENSES for chun's Rust crates (needs cargo-about)
[group('build')]
licenses:
    @command -v cargo-about >/dev/null || { echo "error: cargo-about is not installed" >&2; echo "  hint: brew install cargo-about (or cargo install --locked cargo-about)" >&2; exit 1; }
    mkdir -p dist
    cargo about generate --fail -o dist/THIRD-PARTY-LICENSES about.hbs
    cat third_party/libuv/LICENSE third_party/libuv/LICENSE-extra >> dist/THIRD-PARTY-LICENSES
    cat third_party/openssl/LICENSE >> dist/THIRD-PARTY-LICENSES
    cat third_party/ca-certificates/README third_party/ca-certificates/LICENSE third_party/ca-certificates/ca-bundle.pem >> dist/THIRD-PARTY-LICENSES

# chun-si4
# Release bundle in dist/: chun, NOTICE, LICENSE and THIRD-PARTY-LICENSES
[group('build')]
release: build licenses
    cp -f target/release/chun NOTICE LICENSE dist/
    @ls -l dist

# chun-ktf.4
# Build the static Linux chun in the musl builder image into dist/linux-<uname -m>/chun; arch=amd64|arm64, default native
[group('build')]
build-linux arch='':
    mkdir -p dist
    {{ engine }} volume create chun-cargo-target-musl{{ if arch == '' { '' } else { '-' + arch } }} >/dev/null 2>&1 || true
    {{ engine }} run {{ if arch == '' { '' } else { '--platform linux/' + arch } }} --rm -v "{{ justfile_directory() }}":/src:ro -v chun-cargo-target-musl{{ if arch == '' { '' } else { '-' + arch } }}:/target -v "{{ justfile_directory() }}/dist":/out chun-musl-builder:latest{{ if arch == '' { '' } else { '-' + arch } }} bash -euo pipefail -c 'd=/out/linux-$(uname -m); mkdir -p $d && cd /src && CARGO_TARGET_DIR=/target cargo build --release -q && cp /target/release/chun $d/chun && if readelf -lW $d/chun | grep -q INTERP || readelf -dW $d/chun | grep -q NEEDED; then echo "error: $d/chun is not static" >&2; exit 1; fi && echo "$d/chun: static"'

# chun-ktf.4
# Release archive + .sha256 in dist/ for one target (e.g. `just package aarch64-apple-darwin target/release/chun`)
[group('build')]
package target bin: licenses
    ci/package.sh {{ target }} {{ bin }}

# Run the test suite (pass args through, e.g. `just test run_`)
[group('verify')]
test *args:
    cargo test -- {{ args }}

# chun-q6d
# Tests that need the network (real Akku archive)
[group('verify')]
test-network:
    cargo test --test add -- --ignored

# Clippy with warnings as errors
[group('verify')]
lint:
    cargo clippy --all-targets -- -D warnings

# Format Rust sources
[group('verify')]
fmt:
    cargo fmt

# Check formatting without changing files
[group('verify')]
fmt-check:
    cargo fmt --check

# Everything CI runs, in CI order
[group('verify')]
check: fmt-check lint test build

# Spike acceptance test on this Mac (Chez hidden by a sandbox)
[group('verify')]
spike-test:
    spike/test-macos.sh

# Spike acceptance test in a bare Linux container (needs podman + builder image)
[group('verify')]
spike-test-linux:
    spike/test-linux.sh

# chun-il6, chun-7ml
# Build the Linux builder image (Alpine/musl, pinned Chez 10.4.1 + Rust); arch=amd64|arm64, default native
[group('verify')]
builder-image arch='':
    # chun-ktf.2
    {{ engine }} build {{ if arch == '' { '' } else { '--platform linux/' + arch } }} -t chun-musl-builder:latest{{ if arch == '' { '' } else { '-' + arch } }} -f ci/musl-builder.Containerfile ci

# chun-7ml
# Run chun's own test suite on Linux, in the musl builder image; arch=amd64|arm64, default native
[group('verify')]
test-linux arch='':
    # chun-ktf.2
    {{ engine }} volume create chun-cargo-target-musl{{ if arch == '' { '' } else { '-' + arch } }} >/dev/null 2>&1 || true
    {{ engine }} run {{ if arch == '' { '' } else { '--platform linux/' + arch } }} --rm -v "{{ justfile_directory() }}":/src:ro -v chun-cargo-target-musl{{ if arch == '' { '' } else { '-' + arch } }}:/target chun-musl-builder:latest{{ if arch == '' { '' } else { '-' + arch } }} bash -euo pipefail -c 'uname -m && cd /src && CARGO_TARGET_DIR=/target cargo test -q'

# The brief's done-check, static binaries: clean glibc and musl distros, then run the output in scratch
[group('verify')]
e2e-linux arch='':
    CHUN_ARCH={{ arch }} ci/e2e-linux.sh # chun-ktf.2

# chun-si4
# Remove build artifacts (keeps .beads, .omc and local state)
[group('clean')]
clean:
    rm -rf target spike/build dist
