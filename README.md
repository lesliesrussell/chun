<!-- chun-ktf.1 -->
# chun

[![CI](https://github.com/lesliesrussell/chun/actions/workflows/ci.yml/badge.svg)](https://github.com/lesliesrussell/chun/actions/workflows/ci.yml)

A single-binary toolchain for [Chez Scheme](https://cisco.github.io/ChezScheme/),
in the spirit of [Bun](https://bun.sh): create a project, run it, add
packages, test it, and build it into one self-contained executable. You
don't need Chez Scheme installed to use chun. It carries Chez 10.4.1
inside it.

> **Status: 0.2.2 preview.** This release fixes programs that ran for ever,
> using ever more memory, when the reader of their output had gone. Rebuild
> executables made with an earlier chun.
> [0.2.2 release notes](https://github.com/lesliesrussell/chun/releases/tag/v0.2.2)

```sh
chun init hello && cd hello
chun run            # Hello, world!
chun test           # 2 passed, 0 failed
chun build          # build/hello: one file, runs without Chez
./build/hello Chez  # Hello, Chez!
```

## Install

<!-- chun-ktf.5 -->
**Homebrew** (macOS on Apple Silicon, and Linux):

```sh
brew install lesliesrussell/chun/chun
```

Run `man chun` for the installed command and flag reference.

On macOS, Homebrew builds chun from source against its own Chez Scheme, so
it runs on your macOS version. On Linux it installs the static release
binary.

**Release binaries** are on the
[releases page](https://github.com/lesliesrussell/chun/releases), with a
`SHA256SUMS` file:

- `chun-<version>-x86_64-unknown-linux-musl.tar.gz` and
  `chun-<version>-aarch64-unknown-linux-musl.tar.gz`: static binaries that
  run on any Linux distribution.
- `chun-<version>-aarch64-apple-darwin.tar.gz`: built on macOS 15, so it
  needs macOS 15 or newer on Apple Silicon. macOS may quarantine a
  downloaded binary (it is not notarized), so prefer Homebrew there.

```sh
v=0.2.2 t=x86_64-unknown-linux-musl
curl -LO https://github.com/lesliesrussell/chun/releases/download/v$v/chun-$v-$t.tar.gz
tar xzf chun-$v-$t.tar.gz
sudo install chun-$v-$t/chun /usr/local/bin/
```

### Building from source

You need Rust (stable) and Chez Scheme **10.4.1** exactly. chun embeds that
version.

- macOS: `brew install chezscheme sqlite libuv openssl@3 rust just`
- Linux: build in the Alpine image in `ci/musl-builder.Containerfile`
  (`just builder-image`). That is how the static binaries are made.

```sh
just build                       # target/release/chun
cargo install --path .           # or put it on your PATH
```

If chun's build can't find Chez, set `CHUN_CHEZ_LIB` to the directory
that contains `scheme.h` and `libkernel.a`, and `CHUN_CHEZ` to the
`scheme` executable.
Set `CHUN_SQLITE_PREFIX` if the SQLite headers and static archive are
under a custom build prefix.
Use `CHUN_LIBUV_PREFIX` for a custom libuv build prefix.
Use `CHUN_OPENSSL_PREFIX` for a custom OpenSSL 3 build prefix.

## Commands

| Command | What it does |
|---|---|
| `chun init [dir]` | Create a project: `chun.toml`, `src/main.ss`, a library and a test. |
| `chun run [--offline] [file] [args...]` | Run a program (default: the `entry` in `chun.toml`). Compiled libraries are cached in `.chun/` and rebuilt when their sources change. `chun run -- args` passes args to the entry. Outside a project, `chun run file.ss` finds libraries next to the file. |
| `chun run --watch ...` | Rerun whenever a source file, `chun.toml` or `chun.lock` changes. |
| `chun test [FILTER...]` | Run every `*.test.ss` file in the project in parallel. A file is selected when its path contains any FILTER. |
| `chun build` | Compile the whole program into one executable (default `build/<name>`). |
| `chun chezstro [args...]` | Run Chezstro to create, build, serve, and check static sites. |
| `chun add SOURCE... [--yes]` | Add an Akku package, a `git:<url>[@ref]` source, or a `gh:<owner>/<repo>[@ref]` source. |
| `chun install [--offline] [--yes]` | Install dependencies from `chun.lock` when it covers the manifest. |
| `chun remove pkg...` | Remove dependencies, and anything only they needed. |
| `chun update [pkg...\|--all]` | Refresh selected packages or all packages. Use `--yes` to approve new Git URLs in noninteractive sessions. |
| `chun tree` | Show the locked dependency graph with each package’s source. |
| `chun outdated` | Check whether locked Git tags and branches have moved. |
| `chun cache list` / `chun cache clean` | List or clear shared package content. |
| `chun --version` | Show chun's and Chez's versions. |

Every command exits non-zero on failure and says why, usually with a
`hint:` line.

### Chezstro sites

Install Bun and Chezstro and make sure both are on your `PATH`. Use
`chun chezstro --help` for the commands and options supported by your installed
Chezstro. Chun forwards arguments directly, so interactive setup and dev server
hotkeys work as they do in Chezstro.

| Command | What it does |
|---|---|
| `chun chezstro new [dir] [options]` | Create a site from a template. |
| `chun chezstro build [dir]` | Build the site into `dist/`. |
| `chun chezstro dev [dir] [options]` | Serve with rebuild-on-save and live reload. |
| `chun chezstro preview [dir] [options]` | Serve the built site and on-demand pages. |
| `chun chezstro serve [dir] [options]` | Run the production server, an alias for `preview`. |
| `chun chezstro add <name>... [dir]` | Set up integrations. |
| `chun chezstro routes [dir]` | List the routes in `src/pages`. |
| `chun chezstro info [dir]` | Show versions, install location, and project settings. |
| `chun chezstro check [dir]` | Build in a scratch directory and report broken links, missing anchors, and missing alt text. |

```sh
chun chezstro new my-site --template blog --title "My Site" --yes --no-git
chun chezstro build my-site
chun chezstro check my-site
chun chezstro dev my-site --port 4321 --open
```

### `chun test` options

- `--json`: machine-readable results.
- `-j N`: run N files at once (default: one per CPU).
- `--timeout S`: per-file limit in seconds (default 120).
- `--test-timeout MS`: per-test limit (default 5000).
- `--only`: run only tests marked `test-only`.
- `--watch`: rerun on changes.
- `-v`: show every test.

### `chun build` options

- `-o PATH`: where to write the executable.
- `--optimize-level 0-3`: Chez's optimize level (default 2).
- `--petite`: leave out the Chez compiler to reduce executable size.
  Your code is still fully compiled at build time. At run time `eval` uses the slower interpreter, and `compile`
  and friends raise an error.

Building needs a C compiler (`cc`) on the machine. It links the program
with chun's embedded Chez runtime.

## Projects

```toml
# chun.toml
[package]
name = "hello"
version = "0.1.0"
entry = "src/main.ss"     # what `chun run` and `chun build` start from
libs = ["src"]            # library search path: (hello greet) -> src/hello/greet.sls

[dependencies]
some-package = "^1.2.0"   # npm-style ranges: ^ ~ >= < = || *

[registry]                # optional: use a different package index
index = "https://example.org/Akku-index.scm"   # URL or path (relative to the project)
key = "keys/mirror.gpg"                        # OpenPGP key that signs that index
```

- `chun.lock` records the exact versions installed. Commit it.
- Installed packages live in `.chun/deps`. Compiled objects live in
  `.chun/obj`. Don't commit `.chun/`.
- `CHUN_AKKU_INDEX` and `CHUN_AKKU_KEY` override `[registry]` for one
  machine or CI.
- Every index download is checked against its OpenPGP signature. By default
  that is the Akku archive's key, built into chun. An unsigned or badly
  signed index is refused.

### Libraries

R6RS libraries go in `.sls` files at the path their name implies:
`(hello greet)` is in `src/hello/greet.sls`.

R7RS `define-library` files (`.sld`) work too. chun converts them for
Chez before each run. A program that imports `(scheme base)` and friends
needs the R7RS package: `chun add akku-r7rs`.

## Standard modules

### JSON

```scheme
(import (chezscheme) (chun json))

(let* ([request (json-parse "{\"name\":\"Chez\"}")]
       [name (cdr (assoc "name" (json-object-entries request)))])
  (display
    (json-stringify
      (make-json-object (list (cons "message" (string-append "Hello, " name)))))))
```

JSON objects hold ordered lists of string-keyed pairs. Arrays are vectors,
booleans are Scheme booleans, and `json-null` represents null.
`json-parse` reports malformed input with a zero-based character position.

### SQLite

```scheme
(import (chezscheme) (chun sqlite))

(let ([db (sqlite-open "api.sqlite")])
  (sqlite-execute db "create table if not exists note (body text)")
  (sqlite-transaction db
    (lambda () (sqlite-execute db "insert into note values (?)" "Hello, Chez")))
  (write (sqlite-execute db "select body from note"))
  (sqlite-close db))
```

Each result row is an association list keyed by column name. SQLite blobs
are bytevectors and SQL NULL is `sqlite-null`. For repeated queries use
`sqlite-prepare`, `sqlite-bind!`, and `sqlite-query`, then
`sqlite-finalize` before closing the database. Transactions commit when
the thunk returns and roll back when it exits early. SQLite calls run
synchronously. SQLite works with `chun build --petite`.

### HTTP

```scheme
(import (chezscheme) (chun http))

(serve
  (router
    (route "GET" "/hello/:name"
      (lambda (request)
        (response (string-append "Hello, " (cdr (assoc "name" (request-params request))))))))
  '(host . "0.0.0.0") '(port . 3000))
```

`serve` takes a request-to-response procedure and runs the shared I/O loop
on the caller. The default address is `127.0.0.1:3000`. After binding,
`serve` prints the listening URL and actual port to stderr. For a wildcard
bind, it prints the loopback URL for local access. Read headers with
`request-header`, query parameters with `request-query`, and the body as
bytes, text, or JSON. A route can end in `*` to capture the remaining path.
`response` accepts a string, bytevector, or producer procedure. A producer
returns the next string or bytevector after each previous write completes,
and returns `#f` to end the stream.

```scheme
(import (chezscheme) (chun http))

(let ([result (await-response (fetch "http://127.0.0.1:3000/hello/Chez"
                                     '(timeout . 2000)))])
  (display (response-text result)))
```

`fetch` returns a pending response. Outside a server, `await-response`
drives it to completion. A handler can return the pending response directly
or use `response-then` to transform it while other requests progress.
Fetch follows redirects by default and accepts `method`, `headers`,
`body`, `timeout` in milliseconds, and `redirect` options.

### WebSocket

```scheme
(import (chezscheme) (chun http) (chun websocket))

(define rooms (make-websocket-rooms))
(serve
  (lambda (request)
    (websocket-upgrade request
      (cons 'rooms rooms)
      (cons 'open (lambda (socket) (websocket-subscribe! socket "chat")))
      (cons 'message
        (lambda (socket message) (websocket-publish! rooms "chat" message))))))
```

The message callback receives strings for text frames and bytevectors for
binary frames. The optional close callback receives the socket, code and
reason. `websocket-send!` returns `#f` when its bounded send queue is full
or the connection is closing. Supply a `drain` callback to resume sending
once the queue empties. Ping frames receive automatic pong replies.

### TLS

```scheme
(import (chezscheme) (chun http) (chun tls))

(serve (lambda (request) (response "Hello over HTTPS"))
       '(port . 8443)
       (cons 'tls (tls-server-context "chain.pem" "key.pem")))
```

Provide your server certificate chain and an unencrypted PEM private key.
Outbound `fetch` supports `https://` URLs and verifies certificates
and hostnames by default against the embedded Mozilla CA bundle. For a
private CA, pass `(cons 'tls (tls-client-context "ca.pem"))` to `fetch`;
this uses the supplied CA bundle for that connection.

The [example API](examples/api) combines HTTP, JSON, SQLite, WebSocket rooms,
and an outbound HTTPS request. Run it with `chun run` from that directory,
and use `chun test` and `chun build` as with any project. All standard modules
work in `--petite` outputs.

The static libraries and embedded CA bundle increase binary size. On local
macOS arm64 release builds, `chun` grew from 10.31 MB in the 0.1.0 preview
to 27.96 MB. The built example API is 10.98 MB on macOS, 26.6–26.7 MB
on arm64 Linux, and 27.4 MB on x86_64 Linux.

## Tests

```scheme
;; test/greet.test.ss
(import (chezscheme) (chun test) (hello greet))

(describe "greet"
  (test "greets by name"
    (assert-equal "Hello, Chez!" (greet "Chez")))
  (test-skip "not ready yet" (assert-true #f))
  (test-timeout 100 "fast enough" (greet "x")))
```

`(chun test)` provides:
- `test`, `describe`
- `assert-equal` (expected first), `assert-true`, `assert-false`,
  `assert-raises`
- `test-skip`, `test-only` (run with `--only`), `test-timeout`
  (milliseconds first)

Running a test file directly with `chun run` also works. It exits 1 if any
test failed.

## Packages (Akku)

`chun add` resolves versions from the Akku index, downloads and verifies
each package (SHA-256 from the signed index), and installs it into
`.chun/deps`. Resolution is deterministic: the same `chun.toml`, `chun.lock`
and index always give the same result.

**Caveats:**
- Akku is much smaller than npm.
- Packages can contain files for other Schemes (`x.guile.sls`), which chun
  leaves out. A library chun can't read is skipped with a warning naming
  it.
- R7RS packages are converted automatically, but some contain bugs of
  their own. In a spot check, 6 of 12 imported cleanly.

## Packages from Git

Git dependencies use system Git to fetch sources. Git-only projects can resolve packages directly from their
repositories. Replace the repository URLs and selectors in these examples
with your own.

```sh
chun add git:https://github.com/OWNER/REPO@v1.0.0
chun add gh:OWNER/REPO@v1.0.0
chun add git:ssh://git@example.org/team/private-lib@main
chun add --yes git:file:///absolute/path/to/local-lib.git
```

A CLI ref may be a full commit hash or an unambiguous tag or branch name.
When a tag and branch share a name, choose one explicitly in the manifest.
Omit the ref to use the repository’s default branch. chun reports when it
uses that branch. Private repositories use your Git credential helpers or
SSH configuration.

```toml
[dependencies]
tagged-lib = { git = "https://github.com/OWNER/REPO", tag = "v1.0.0" }
pinned-lib = { git = "ssh://git@example.org/team/pinned-lib", rev = "0123456789abcdef0123456789abcdef01234567" }
tracking-lib = { git = "https://example.org/team/tracking-lib.git", branch = "main" }
foo = { git = "https://example.org/team/monorepo.git", tag = "v1", subdir = "libs/foo" }
local-lib = { git = "file:///absolute/path/to/local-lib.git" }
signed-lib = { git = "https://example.org/team/signed-lib.git", tag = "v1", verify = "0123456789abcdef0123456789abcdef01234567" }
```

chun reads `chun.toml` or `Akku.manifest` from the selected package directory.
If both are absent, it warns and uses `src` as the library root. A Git package
can depend on Akku packages or other Git packages. R7RS libraries use the
same conversion as Akku packages. Package manifests and build scripts are
data during resolution and installation.

When resolving a new Git URL, chun displays the URL, commit and tree
SHA-256 and prompts `Trust this Git repository? [y/N]`. Use `--yes` with `add`, `install` or `update` to
approve in noninteractive sessions. Approved URLs are stored in the project’s
`chun.toml` under `[trust]` in the `git` array. A `verify` fingerprint
requires a valid signature on the selected tag or commit. Use the full
OpenPGP fingerprint for a key in your GPG keyring, or the `SHA256:…` SSH
fingerprint for a key in your Git `gpg.ssh.allowedSignersFile`. Set that Git
option to an absolute path. [Git signing configuration](https://git-scm.com/docs/git-config/2.55.1)

Commit `chun.lock`. Locks containing Git packages use format version 2 and
record the URL, requested ref, exact commit, checked-out tree SHA-256,
package subdirectory and resolved dependencies. Akku-only locks still use
version 1. A locked install verifies the tree before using it. If an online
install needs to restore missing content, it checks whether the recorded
ref still resolves to the locked commit. `chun outdated` checks remote refs
even with a warm cache. Use `chun update NAME` to accept a moved ref for that
package, or `chun update --all` to refresh the entire graph. Unmentioned
entries stay pinned during a named update, including their content and edges.

```sh
chun install
chun run --offline
chun build
chun tree
chun cache list
```

`chun install --offline` and `chun run --offline` use the existing lock
and shared package cache. They work in a fresh checkout with a warm cache.
When cached content is missing, chun reports the package and its URL. An
online install can refill the cache if the locked source is still available
and its content matches.
`chun cache clean` clears cached package content for all projects.
The cache lives under `$XDG_CACHE_HOME/chun` or `~/.cache/chun`.

### Submodules

chun deliberately refuses packages that use Git submodules. Chez packages
rarely need them, and recursive clones have a history of security bugs.
[Git security advisory](https://github.blog/open-source/git/securing-git-addressing-5-new-vulnerabilities/)

The error says `chun does not support Git submodules` and identifies the
package, its URL and commit, and the submodule paths with URLs when readable.
A `.gitmodules` file at the package root also triggers the error. With
`subdir`, gitlinks in sibling directories are allowed. chun can read
repository-root `.gitmodules` to identify gitlinks inside the selected
package.

Depend on the submodule’s repository directly, or use a fork or release
that has the files vendored in.

### Try a local Git install

From a chun source checkout with a release build, use the bundled
chez-json-strict fixture to create a local tagged repository. The example
uses system Git and a C compiler.

```sh
chun_bin="$PWD/target/release/chun"
demo_dir=$(mktemp -d)
cp -R tests/fixtures/chez-json-strict "$demo_dir/chez-json-strict"
git -C "$demo_dir/chez-json-strict" init -q -b main
git -C "$demo_dir/chez-json-strict" add .
git -C "$demo_dir/chez-json-strict" -c user.name=Fixture -c user.email=fixture@example.org \
  commit -qm fixture --no-gpg-sign
git -C "$demo_dir/chez-json-strict" tag v0.1.0
"$chun_bin" init "$demo_dir/demo"
cd "$demo_dir/demo"
"$chun_bin" add --yes "git:file://$demo_dir/chez-json-strict@v0.1.0"

cat > src/main.ss <<'SCHEME'
(import (chezscheme) (json-strict))
(display (json->string (json-read-string "[1,true,null]")))
(newline)
SCHEME

"$chun_bin" run --offline
"$chun_bin" build
./build/demo
```

Both runs print `[1,true,null]`.

## What `chun build` produces

- **Linux:** a fully static executable (musl). It runs on any distribution,
  and even in an empty container.
- **macOS:** an executable that links only system libraries. It runs on the
  macOS version it was built on and newer, so build on the oldest macOS you
  need to support.
- Next to the executable chun writes `<name>.NOTICE`. It holds the license
  notices of what chun puts inside your program: Chez Scheme (Apache-2.0)
  and, on Linux, musl (MIT). **Ship that file with the executable.** Your
  own code can use any license.

## License

chun is licensed under Apache-2.0 (see `LICENSE` and `NOTICE`), like Chez
Scheme. Release bundles also include `THIRD-PARTY-LICENSES` for the Rust
crates inside chun.

Design decisions, with the reasoning and evidence behind them, are in
[DECISIONS.md](DECISIONS.md).
