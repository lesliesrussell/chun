<!-- chun-ktf.4 -->
# Changelog

All notable changes to chun. Versions follow [Semantic Versioning](https://semver.org);
until 1.0, a minor version may change behaviour.

The release workflow publishes the section whose heading matches the tag as the
release notes, so every release needs one here before it is tagged.

## [Unreleased]

## [0.2.2] - 2026-12-24

<!-- chun-nwo -->
- Fixed programs that never ended, and used gigabytes of memory, when whoever
  read their output had gone (`app | head -1`). They now exit with status 141,
  or with their own when it is not 0. This holds for `chun run` and for
  executables made by `chun build`, which must be built again.
- Output that cannot be written for another reason, such as a full disk, is
  reported on stderr. The exit status is then 1, unless the program chose
  another than 0.
- A program's own `exit-handler` that raises no longer makes it run for ever.

## [0.2.1] - 2026-12-19

- Added `chun chezstro` to create, build, serve, and check Chezstro sites from
  Chun. The command forwards all arguments through Bun to the installed
  Chezstro CLI.
- Included the `chun(1)` manual in release archives.

## [0.2.0] - 2026-12-14

- Added the built-in `(chun json)` module for parsing and serializing JSON.
- Added the built-in `(chun sqlite)` module for synchronous SQLite queries.
- Added the built-in `(chun http)` server with routing and streamed responses.
- HTTP and HTTPS servers print their listening URL and actual port on startup.
- Added WebSocket upgrades and rooms in `(chun websocket)`.
- Added outbound HTTP with `fetch`, redirects, and request deadlines.
- Added verified HTTPS client connections and HTTPS serving through `(chun tls)`.
- Added an example API and static container tests for the standard modules.
- Added direct Git dependencies with `git:` URLs and `gh:` shorthand,
  including tags, branches, commit revisions, and package subdirectories.
- Git packages can depend on Git and Akku packages. Git locks record exact
  commits and tree checksums. Akku-only lockfiles retain format version 1.
- Added repository trust prompts, noninteractive approval with `--yes`, and
  optional OpenPGP or SSH signature verification by fingerprint.
- Added `install --offline` and `run --offline` for locked projects with
  cached packages, plus `tree`, `outdated`, and `cache list` / `cache clean`.
- Fixed named updates to preserve the complete lock entries for unmentioned
  packages, including Akku archive URLs, checksums, and dependency edges.
- Added a local chez-json-strict Git fixture to the Linux container checks.
- Git installs refuse submodules in the selected package and report their paths before updating the cache or lockfile.

## [0.1.0] - 2026-12-13

First preview. chun is a single-binary toolchain for Chez Scheme: it carries
Chez Scheme 10.4.1 inside it, so you don't need Chez installed.

### Commands

- `chun init`: create a project with `chun.toml`, an entry program, a library
  and a test.
- `chun run`: run a program. Imported libraries are compiled once and cached
  in `.chun/`. Outside a project, `chun run file.ss` works too.
- `chun test`: run every `*.test.ss` file in parallel, with filters.
- `chun build`: compile the whole program into one executable, with a
  `<name>.NOTICE` file holding the notices to ship with it.
- `chun run --watch` and `chun test --watch`: rerun when a source file,
  `chun.toml` or `chun.lock` changes.
- `chun add`, `chun install`, `chun remove`, `chun update`: packages from the
  Akku index. The index signature is checked with GPG keys built into chun,
  and each package against its SHA-256 from the index. Versions are resolved
  deterministically and recorded in `chun.lock`.
- `chun build --petite`: leave the compiler out of the executable, for a
  smaller file. At run time `eval` uses the interpreter and `compile` raises
  an error.

### Platforms

- **Linux** x86_64 and arm64: fully static binaries (musl) that run on any
  distribution. Programs that `chun build` makes are static too.
- **macOS** Apple Silicon. The release archive is built on macOS 15 and
  needs macOS 15 or newer. Homebrew builds chun for your own macOS version.
- Intel macOS and Windows are not supported.

### Also

- R7RS libraries (`.sld`), in packages and in your own project, are converted
  for Chez automatically.
- A `[registry]` section in `chun.toml` points chun at another index and key.
- Concurrent chun commands in one project are safe: they take a project lock,
  and compiled objects are written atomically.
