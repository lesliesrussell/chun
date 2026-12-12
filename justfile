# chun task runner. Bare `just` lists recipes.
# chun-bru

set shell := ["bash", "-euo", "pipefail", "-c"]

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

# chun-il6
# Build the Linux builder image (pinned Chez 10.4.1 + Rust)
[group('verify')]
builder-image:
    podman build -t chun-builder:latest -f ci/builder.Containerfile ci

# The brief's done-check: clean container init/run/test/build, then run the output bare
[group('verify')]
e2e-linux:
    ci/e2e-linux.sh

# Remove build artifacts (keeps .beads, .omc and local state)
[group('clean')]
clean:
    rm -rf target spike/build
