# chun — decision log

Each entry records a non-obvious choice, the alternatives rejected, and any open
question. Newest entries at the bottom of each section. Status tags:
**[decided]**, **[open — needs owner]**, **[assumption — unverified]**.

---

## D1. Spike first: single-binary embedding is feasible [decided]

**Result: proven on macOS arm64 (Chez 10.4.1).** Linux result: see D3.

Mechanism (all public Chez C API, `scheme.h`):

1. App is compiled with `compile-program` (with `generate-wpo-files #t`,
   `compile-imported-libraries #t`), then `compile-whole-program` into one `.so`.
   `compile-whole-program` returning a non-empty list is treated as a hard error
   (some library could not be whole-program compiled).
2. A tiny generic *launcher* is compiled into a boot file
   (`make-boot-file "launcher.boot" '("scheme" "petite") "launcher.so"`). Loading
   it sets `scheme-start`, `suppress-greeting`, `reset-handler` (exit 70 on an
   uncaught error instead of dropping into a REPL) and the keyboard-interrupt
   handler (exit 130).
3. `petite.boot`, `scheme.boot`, `launcher.boot` and `app.so` are linked into the
   executable with assembler `.incbin` (read-only section).
4. `main.c` calls `Sregister_boot_file_bytes` for the three boot files,
   `Sbuild_heap(NULL, register_symbols)`, then `Sscheme_start`. The launcher
   fetches the app bytes through a foreign symbol (`chun_app_bytes`, which
   returns a fresh bytevector) and runs it with `load-compiled-from-port`.
5. Linked against `libkernel.a`, `liblz4.a` and `libz.a` from the Chez install.

Verified (`spike/test-macos.sh`): a copy of the binary in a temp dir, with an
empty environment, under `sandbox-exec` denying every read below
`/opt/homebrew` and `/usr/local` (the sandbox is checked to really block `chez`),
prints the right output, passes exit codes through (`(exit 7)` gives 7) and turns
an uncaught error into exit 70 with Chez's normal message on stderr. `otool -L`
shows only `/usr/lib` system libraries (libSystem, libiconv, libncurses). The
binary is 4.0 MB with both boot files.

Pitfalls found (worth keeping):
- `Sforeign_symbol` **segfaults** if called before `Sbuild_heap`. Register symbols
  in `Sbuild_heap`'s second argument (custom init: heap exists, boot code has
  not run yet).
- On Apple arm64 assembler `;` starts a comment, so a one-line multi-statement
  `.incbin` macro silently assembles to nothing. Generate one directive per line.
- Boot bytes may live in a read-only section; Chez does not write to them.

Rejected alternatives:
- *Appending the payload to the end of the executable and reading
  `argv[0]`/`/proc/self/exe`*: breaks macOS code signatures, and finding the
  executable path portably is fragile.
- *A generated C array (`unsigned char x[] = {...}`)*: works, but multi-MB array
  literals are slow to compile. `.incbin` is instant. `#embed` is not yet
  reliable across the C compilers we target.
- *Putting `app.so` directly inside the app boot file*: the program would run
  during `Sbuild_heap`, before `command-line` is set and before error handlers
  are installed.

## D3. Linux and the Chez build we embed [decided]

**Proven on Linux arm64** (`spike/test-linux.sh`): built in a Debian trixie
container, the binary runs in a bare `debian:trixie-slim` (no `cc`, no
`scheme`) and depends only on `libc` and `libm`.

- Debian packages only Chez 10.0.0, and Homebrew has 10.4.1. **chun pins one
  Chez version (10.4.1) built from the upstream release tarball**, so the
  embedded runtime is identical everywhere. Linux builds use
  `./configure --disable-x11 --disable-curses`, so the kernel needs no
  ncurses/tinfo (often missing from minimal images). The cost: no expression
  editor in a Linux REPL. The macOS build uses Homebrew's 10.4.1, which links
  the system `libncurses` that every Mac has.
- Linux executables are fully static (musl). See D15: owner decision
  2026-12-12, "they should run in any distro". (The spike's original glibc
  build is kept in `spike/` as the record of the spike.)

## D2. CLI language: Rust [decided]

Chose **Rust** over Zig.
- Stability: Rust 1.x has strong backward-compatibility guarantees. Zig is
  pre-1.0 (0.16 here) and breaks the language and std between releases. The
  brief asks for boring, durable choices.
- Ecosystem for the boring parts: TOML parsing, JSON output, SHA-256 and HTTP are
  mature, audited crates.
- `include_bytes!` and `build.rs` make embedding the Chez runtime and linking
  `libkernel.a` straightforward.
- No Node dependency anywhere.

Zig's real advantage, which we are giving up: `zig cc` is a bundled C
toolchain plus cross-compiler, so `chun build` could have needed **no** system C
compiler and could cross-compile. The brief's "done" criterion already assumes a
C toolchain, so this was not decisive. Revisit if a no-C-toolchain build becomes
a goal (Rust chun could still shell out to `zig cc` if present).

## D4. Licensing of the bundled runtime [decided — see D12]

Owner decision (2026-12-12): chun uses Chez Scheme's license (Apache-2.0), and
`chun build` writes a NOTICE beside each executable telling the app author
what the license requires. Details in D12.

## D5. How `chun run` executes Scheme [decided]

- chun **links the Chez kernel and embeds petite/scheme boot files**, so `chun run`
  works with no Chez installed (tested under the no-Chez sandbox). Runtime path:
  `Sregister_boot_file_bytes` (petite, scheme, `driver.boot`) → `Sscheme_start`.
- `runtime/driver.ss` is chun's Scheme half. It is compiled to a boot file by
  `build.rs` with the pinned host Chez and speaks a small argv protocol
  (`<cmd> --lib SRC OBJ … -- rest`) to the Rust half. Rejected: evaluating
  driver source at every start (pays the compile cost every run) and calling
  Scheme through `Scall` (more FFI surface for no gain).
- Chez starts once per process. Work that needs several Chez sessions (parallel
  tests) re-executes the chun binary (`chun __driver …`).
- Imports are auto-compiled by Chez's own library manager
  (`compile-imported-libraries #t`, `compile-file-message #f`), with objects in
  `.chun/obj/<same relative path>`. The entry program is compiled in memory on
  each run (`load-program`). Measured: `chun run` ≈ 31 ms median, the same as
  `chez --program` (no measurable overhead).
- Outside a project, `chun run file.ss` looks up libraries next to the file and
  caches objects in `$XDG_CACHE_HOME/chun/obj/<hash of dir>` (falling back to
  `~/.cache`), so it never writes into the script's directory.
- **Bug found and fixed:** Chez's `exit` does not flush buffered output, so
  output was lost when stdout was a pipe. The driver (and the build launcher)
  wrap `exit-handler` to flush first, which also covers user calls to `exit`.
<!-- chun-nwo -->
- **Bug found and fixed:** when that flush failed because the reader of a pipe
  had gone, the error handler flushed again, failed again, and so on for ever.
  `runtime/ending.ss`, shared by the driver and the build launcher, now guards
  every write at the end: a gone reader → **141**, silently, as a shell reports
  SIGPIPE; another reason → the message, and 1; the program's own status is kept
  when it is not 0, and the message is still given.
  A program that catches the write error and then calls `(exit 0)` still gets
  141, as its text is still waiting to be written. A program that replaces
  `base-exception-handler` with one that prints is on its own: it can still
  go round for ever when the reader is gone.
- Exit codes: user program's `(exit n)` → n; uncaught error → **1** (Chez's
  message plus a `hint:` for known-fixable cases such as library not found);
  Ctrl-C → 130; driver protocol misuse (a chun bug) → 2. The spike used 70 for
  uncaught errors; changed to 1 to match other runtimes.

## D6. Rust dependencies [decided]

Kept to a minimum; each one must justify itself.
- `toml_edit`: parses chun.toml **and** edits it in place while keeping comments
  and formatting (`chun add` must not reformat the user's manifest). Rejected:
  `toml` with serde, which loses comments on write, and a hand-written parser
  (TOML has real edge cases).
- No CLI-parsing crate: the surface is small and hand-parsing keeps error
  messages under our control. Revisit if flags multiply.

## D7. Project layout and manifest [decided, open questions noted]

```
chun.toml          [package] name, version, entry (default src/main.ss),
                   libs (default ["src"]); [dependencies]
src/main.ss        entry program (R6RS top-level program)
src/<name>/*.sls   libraries: (a b c) ↔ <libdir>/a/b/c.sls (Chez's rule)
.chun/             regenerable state: obj/, deps/ (gitignored)
```
- Package names: `[a-z][a-z0-9-]*`, because the name becomes the first
  component of the project's library names.
- `chun run -- args` passes args to the entry; `chun run file args` runs a file.
- `chun run` outside a project with no file does **not** fall back to
  `./main.ss`. It fails with a hint (owner decision, 2026-12-12).

## D8. `chun build` [decided, open questions noted]

- Pipeline: (1) in-process Chez: `compile-program` with `generate-wpo-files #t`,
  then `compile-whole-program` (libraries not visible at run time); (2) write
  the toolchain embedded in chun (libkernel/liblz4/libz, scheme.h, boot files,
  launcher.boot, app_main.c) to `$cache/toolchain/chun<ver>-chez<ver>-<machine>/`,
  rewriting only files whose bytes differ, via write-then-rename; (3) generate
  `.chun/build/blobs.S` and link with `$CC` (default `cc`). A demo build takes
  ≈0.17 s.
- Build objects live in `.chun/obj-build/O<level>/`, **separate from `run`'s
  `.chun/obj/`**: objects compiled by `run` have no `.wpo` files, and Chez's
  library manager will not recompile an up-to-date `.so` to produce one. Each
  optimize level gets its own tree because Chez does not recompile when only
  compiler parameters change.
- Any library `compile-whole-program` cannot incorporate is a hard error, never
  a silent dynamic fallback.
- Defaults: `--optimize-level 2` (safe); `3` is allowed but documented as
  unsafe. `generate-inspector-information #f` for smaller output. Output is
  `build/<name>` (gitignored by `chun init`) or `-o PATH`.
- Both `petite.boot` and `scheme.boot` are embedded by default, so
  `eval`/`compile` behave as under `chun run`. **`--petite`** (owner decision,
  2026-12-12) embeds only `petite.boot` with a launcher boot that depends only on
  petite: the demo goes from 4.0 to 2.9 MB, `eval` uses the interpreter, and
  compiler entry points raise "compile package is not loaded" (tested). Code
  is still whole-program compiled at build time by chun's own compiler.
- Testable proof of whole-program mode: a library that is statically imported
  is not reachable through `(environment '(lib))` in the built binary, but is
  under `chun run` (`tests/build.rs::build_is_whole_program`).
- A missing C compiler is reported with an install hint (and `CC` override),
  not a raw spawn error.
- Linux check: `ci/e2e-linux.sh`. It now covers static binaries; see D15
  for what it checks.

## D9. `chun test` [decided, open questions noted]

- Discovery: `*.test.ss`, `*.test.sps`, `*.test.scm` anywhere in the project,
  skipping dot-directories and top-level `build/`, `target/`, `node_modules/`.
  Positional args are substring filters on the relative path (Bun-like).
  Finding no files is an error (exit 1), not a silent pass.
- Test library `(chun test)` is built into chun's boot image (no files
  written into the project): `test`, `describe`, `assert-equal`,
  `assert-true`, `assert-false`, `assert-raises`. Failed assertions show the
  source expression and the expected and actual values. Any other uncaught
  condition inside a `test` fails that test only.
- Isolation and parallelism: one process per file (`chun __driver run` with
  `CHUN_TEST_REPORT`), `-j N` workers (default: CPU count). A serial
  `test-prepare` pass first compiles shared imports so workers do not race on
  the same `.so`. Each test result is a flushed line in a per-file report, so a
  crash or timeout keeps the results gathered so far.
- File status: `pass`; `fail` (some test failed); `error` (non-zero exit, or no
  tests ran); `timeout` (default 120 s, `--timeout`). The exit code is 1 unless
  every file passes.
- Output: files print in sorted order as soon as all earlier files finish, so
  it is deterministic and still streams. Passing files take one line. A
  failing test shows its message, and the file's captured stdout/stderr is
  shown only when it did not pass (or with `-v`).
- `--json`: a single JSON document on stdout (`version`, `ok`, `summary`,
  `files[].tests[]`, captured stdout/stderr). `serde_json` is a
  **dev-dependency only**, used to validate this output in tests.
- Under plain `chun run`, a test file prints its results, and if any test
  failed the program exits 1 (owner decision, 2026-12-12). A successful
  exit (normal end, `(exit)`, `(exit 0)`) becomes 1; other exit codes pass
  through.
- `test-skip`, `test-only`, and per-test time limits follow Bun (owner decision,
  2026-12-12):
  - Skipped tests are reported as `skip` and counted separately; they don't
    fail the run.
  - `test-only` matters only with `chun test --only`, which skips every other
    test. Otherwise it behaves like `test`.
  - Every test under `chun test` has a 5000 ms limit (Bun's default).
    `--test-timeout MS` changes it, and `(test-timeout MS "name" ...)` sets it
    for one test.
  - The limit uses Chez engines, so it stops runaway computation. A test that
    blocks inside a system call (`sleep`, I/O) is stopped by the per-file
    `--timeout` instead.
  - Under plain `chun run` only explicit `test-timeout` limits apply.
- **[open]** No snapshot testing. Add when needed.

## D10. Packages: `chun add` / `chun install` [decided, open questions noted]

D10 records the original Akku design and its revisions. D25 covers Git and
supersedes D10's original named-update policy.

- **Interface**: `pkg::Registry` (kind, source, snapshot, releases, suggest).
  `AkkuIndex` is the only implementation. Resolution, lockfile and install code
  depend only on the trait and on `Release` (name, version, url, sha256,
  deps), so a custom registry slots in without touching them.
- **Index parsing**: the Akku index is Scheme data, so Chez's own reader parses
  it (`chun __driver akku-index`), not a hand-written Rust parser. Every one of
  the 856 releases in the index snapshot examined for D10 has a URL+sha256 lock (363 `.tar.xz` from
  archive.akkuscm.org, 493 `.tgz` from snow-fort.org), so these Akku releases install without Git. Releases with unparseable versions or ranges are skipped, never
  guessed at.
- **Versions**: npm-style semver ranges (`^ ~ >= > <= < = || *`), including
  npm's prerelease rule. **[assumption — verified only against the index's
  forms]** Akku's semantics match npm's. Unit tests cover the forms in the live
  index (`^0.0.0-akku`, `>=0.0.0-akku.209 <1.0.0`, `^1.0.0-beta.3`, …).
- `chun add pkg` with no range picks the highest stable release, or the
  highest prerelease if a package has only prereleases (chez-srfi has only
  `0.0.0-akku.N`; the first attempt used `*`, which correctly matched nothing
  under the prerelease rule and failed loudly). It writes `^<version>` to
  chun.toml, as Akku does. `[dependencies]` is kept sorted.
- **Resolution** is deterministic: package names are visited in sorted order,
  the highest satisfying version wins, and a version pinned in chun.lock is kept
  while it still satisfies the constraints. The resolver below backtracks
  when a candidate conflicts and reports the first conflict if no solution exists.
- **Determinism claim, precisely**: the same chun.toml with the same chun.lock
  always installs the same tree (byte-for-byte, tested). The same chun.toml
  without a lock gives the same chun.lock *for the same index snapshot*
  (tested). The snapshot's sha256 is recorded in chun.lock. `chun add`
  refreshes the index; `chun install` uses only chun.lock when it covers the
  manifest, and an Akku-only locked install skips the index (tested with the
  index unreachable). D25 describes Git ref checks on a cache miss.
- **Effects are ordered** resolve → download/verify/install → write chun.lock →
  write chun.toml, so a failed add leaves both files untouched (tested for a
  conflict, a checksum mismatch, a package with no libraries and an unknown name).
- **Install layout** (`.chun/deps/lib`, rebuilt from scratch every time, in
  lock order):
  - Chez does **not** decode Akku's `%3a` file names (`srfi/%3a1.sls` is not
    found for `(srfi :1)`; verified), but chez-srfi locates its include files
    through `include/resolve ("srfi" "%3a1") …`. So the package tree is copied
    unchanged under the library-name prefix its paths imply, and each R6RS
    library also gets a copy at the path Chez computes from its name
    (`srfi/:1/lists.sls`).
  - `name.<impl>.sls` files for other implementations are not placed, in
    either the tree copy or the name copy;
    `.chezscheme.sls` is kept, and Chez's own `library-extensions` prefers it.
  - Two packages providing the same library file is an error. Two packages
    shipping the same non-library file (README) means first in lock order
    wins.
  - Archives are verified against the index sha256 before extraction and
    cached by hash. `tar` refuses entries that escape the destination.
- **Rust dependencies added** (D6): `ureq` (HTTPS, rustls plus bundled webpki
  roots, so it works in images with no CA bundle; verified in the clean
  container), `sha2`, `flate2`, `tar`, `lzma-rs`. All pure Rust, so no
  curl/tar/xz/openssl on the machine. Cost: release binary 4.3 MB → 7.4 MB.
- Index signatures: verified since chun-6gw (owner decision, 2026-12-12); see D13.
- R7RS packages: converted at install time since chun-ul5; see D14.
- `chun remove pkg...` (owner decision, 2026-12-12):
  - Drops the dependency from chun.toml, chun.lock and the tree, along with
    anything only it needed.
  - Works offline when chun.lock covers the remaining dependencies and their content is cached.
  - Naming a package that is not a dependency is an error.
  - Deleting a line from chun.toml and running `chun install` gives the same
    result.
- `chun update [pkg...]`:
  - Fetches the index and moves the named packages (all, if none are named)
    to the newest versions their chun.toml ranges allow.
  - D25 holds the entire lock entry of each unmentioned package. When a held
    package keeps a named one back, chun says so: `note: z 2.0.0 is allowed by chun.toml but
    needs other locked packages to change`.
  - Prints each change (`updated a 1.0.0 -> 1.1.0`).
  - Updates leave version requirements in chun.toml as written. To move past
    a range, use `chun add pkg@range`. Git updates can record new trusted URLs.
- **Resolver** (chun-kgg, reworked in chun-01y): a depth-first search.
  - Packages are decided in name order. Candidates go pinned version first,
    then newest first. Deterministic for the same index, manifest and lock.
  - Forward checking: a candidate is rejected at once if one of its
    dependencies would have no acceptable version left.
  - Conflict-directed backjumping: a failure carries the packages that caused
    it. When a package's choice played no part, the search skips that
    package's other versions instead of retrying them.
  - Why: review found the first version (plain backtracking) exponential.
    Six packages with ten versions each between a conflict and its cause hit
    the 200,000-step budget. Both review cases now finish in a few dozen
    steps (unit tests in resolve.rs).
  - If no solution exists, the first conflict met is reported. The step
    budget stays as a last guard.
- **Index location** (owner decision, 2026-12-12; Bun layers bunfig.toml,
  a user file and env vars). chun uses two of those layers:
  - In chun.toml: `[registry] index = "<url or path>"` and
    `key = "<key file>"`. Paths are relative to the project. These are
    committed, so the whole team uses the same index.
  - Environment variables `CHUN_AKKU_INDEX` and `CHUN_AKKU_KEY` override
    them, for one machine or for CI.
  - Unknown `[registry]` keys are errors.
  - chun.lock records `index` as written in chun.toml, not this machine's
    absolute path, so the lock is the same for everyone.
  - The two variables override separately. With only `CHUN_AKKU_INDEX` set,
    the index is still checked against chun.toml's `key`. A mismatch fails
    loudly with the key named.
  - No user-wide config file until someone needs one.

## D11. Independent review and fixes [decided]

A separate reviewer (given the code, not my conclusions) reported 12 findings,
10 of them confirmed by running chun. All were fixed under bead `chun-icx`, each
with a regression test:

1. **Package install could write anywhere** through library-name components
   (`(library (|/abs/dir| x))`, `|..|`). Every component must now be a plain
   file name, and every write is checked to stay lexically inside
   `.chun/deps/lib`.
2. **Version strings could escape directories** (`1.0.0+/../../esc` from an
   index or a hand-edited lock). Versions now use semver's strict character
   set. chun.lock is validated on read (versions, sha256), and so are the
   index's sha256 values.
3. Removing a dependency from chun.toml did not remove it. Now pruned.
4. **Deleted libraries kept working from stale `.so` files**, because Chez
   loads an object without its source. `run`/`build`/`test` now delete objects
   whose source is gone.
5. `libs` entries outside the project put objects next to sources or shared
   them across optimize levels. Now rejected: libs must be relative and inside
   the project.
6. An unreadable chun.lock was treated as absent and overwritten. Now an error.
7. The resolver kept constraints from replaced choices and could report false
   conflicts. Constraints are now recomputed from reachable choices, and a
   conflict is reported only when no pending package can progress.
   Since chun-kgg (owner decision, 2026-12-12), resolution is a full
   backtracking search; see D10.
8. `chun test` could hang in the import-prepare step regardless of
   `--timeout`. It is now bounded by the same timeout.
9. A test file calling `(exit 0)` halfway was reported as PASS. The driver now
   writes an end marker; without it, the file is an error.
10. Other-implementation files were copied by the tree copy. They are not now.
11. Malformed `depends` entries were silently dropped, so a release could
    install without that dependency. The release is now skipped.
12. The package-name rule is now enforced on every manifest load, not only by
    `chun init` (a name is also used as the default build output path).

## D12. License and build NOTICE [decided]

- chun is Apache-2.0 (`LICENSE`, identical to Chez's and to the canonical
  apache.org text, checked by sha256). `NOTICE` reproduces Chez's NOTICE
  verbatim, as Apache 2.0 §4(d) requires of a work that embeds Chez.
- `third_party/chez-scheme/` holds verbatim license texts from the csv10.4.1
  release: Chez `LICENSE`/`NOTICE`, LZ4 (BSD-2: binary redistributions must
  reproduce its notice, which Chez's NOTICE only names), zlib, Nanopass (MIT),
  and the Unicode License v3 (the boot files contain Unicode data; the tarball
  ships no license file, so the text is from unicode.org).
- `chun build` writes `<exe>.NOTICE` beside the executable: what is inside, a
  plain-language list of obligations when redistributing (ship the licenses,
  keep the Chez notice, reproduce BSD/MIT/Unicode notices, no endorsement, mark
  modifications, no warranty), then every full license text. Shipping the
  executable with this one file is enough. It is named after the executable,
  not `NOTICE`, so it never overwrites a NOTICE of the user's own in that
  directory. Components added later (e.g. statically linked musl) append
  their license through `notice::Extra`.
- Copyright holder: Leslie Russell (owner decision, 2026-12-12), in `NOTICE`.
- **Releases of chun itself** (chun-si4, owner decision 2026-12-12: cargo
  about). `just release` builds chun and puts it in `dist/` with `NOTICE`,
  `LICENSE` and `THIRD-PARTY-LICENSES`.
  - `just licenses` produces `THIRD-PARTY-LICENSES` with `cargo about`
    (`about.toml`, `about.hbs`). It covers the normal dependencies of the
    macOS and Linux-musl targets.
  - `about.toml` lists the licenses accepted: Apache-2.0, MIT, ISC, BSD,
    Zlib, Unicode-3.0, CDLA-Permissive-2.0, Unlicense, 0BSD. A dependency
    under any other license stops generation, so a new license is a
    deliberate review, never a silent addition.
  - The first run caught `bzip2-1.0.6` (libbz2-rs-sys, via pgp's default
    `bzip2` feature). chun only verifies detached signatures, which are
    never compressed, so that feature is now off and the crate is gone.
  - cargo-about is a dev tool (`brew install cargo-about`), not a
    dependency of chun.

## D13. Akku index signature verification [decided]

- Mirrors Akku's own `update-index`: after downloading `Akku-index.scm`,
  fetch the detached signature at `<same dir>/by-sha1/<xx>/<sha1>.sig` (by
  hash, so an index update between the two downloads cannot cause a
  mismatch). Accept when **any** signature in the file is a good
  binary-document signature from a trusted key: its primary key, or a subkey
  whose binding verifies (`SignedPublicKey::verify`, so a forged subkey cannot
  be attached).
- Trusted key: `third_party/akku/akku-archive-2026.gpg`, copied from Akku 1.2.0's
  `keys.d` and pinned in chun (primary `8C52254751D42D9FE0529C296DDF761DFE42A1C3`,
  signing subkey `E5CB3DB1409E98F7619AE595392BBB674C2A7252`; a unit test checks
  the fingerprint). A subkey counts only if its binding signature grants the
  signing flag (an authentication- or encryption-only subkey does not). The live index carries two signatures: one by the 2026
  subkey, which verifies, and one by an older key `4A3D6149…DB68` that chun
  does not have.
- **No opt-out.** An index that is unsigned, badly signed or signed by an
  unknown key is refused with the signer and trusted fingerprints in the
  message. `CHUN_AKKU_KEY=<file>` *replaces* the trusted key, for mirrors that
  sign with their own key (and for the test suite). It cannot disable
  verification.
- The index is cached only after it verifies. Package archives keep sha256
  checks against the (now authenticated) index, so snow-fort's `http://`
  archive URLs are covered as well.
- Library: `pgp` (rPGP 0.16, pure Rust) plus `sha1` for the by-sha1 path.
  Rejected: shelling out to `gpgv` (not present in a clean container) and
  `sequoia-openpgp` (defaults to a C crypto backend). Cost: release binary
  7.4 → 9.7 MB.
- Tests sign fixture indexes with throwaway Ed25519 keys in `tests/fixtures`
  (marked TEST ONLY). The real RSA path is exercised by `just test-network`
  against the live archive. Covered: untrusted signer, tampered index (with
  the genuine signature moved to the new hash), missing signature, default
  key rejecting a foreign signature, unreadable key file. Also covered
  offline: a key whose signing is done by a subkey, as Akku's is; an
  auth-only subkey's signature rejected; a signature file whose first
  signature is unknown and whose second is good.
- **[open]** No key-expiry or revocation checking (the pinned key expires
  2037-10-01). When Akku rotates keys, chun needs a release with the new key.

## D14. R7RS packages [decided]

Owner decision (2026-12-12): support R7RS packages. They make up about a third
of the Akku index: 290 snow-fort packages, all depending on `akku-r7rs`.

- **Same approach as Akku.** Each `define-library` file (`.sld`, plain or
  `.chezscheme.sld`) is converted to an R6RS `library` at install time, in the
  driver (`r7-translate`), following Akku's `(akku lib r7rs)`:
  - Numeric name parts become `:N` (`(r7 v 2)` → `(r7 v :2)`), and
    `(srfi N ...)` imports become `(srfi :N ...)`.
  - `(rename a b)` exports are rewritten.
  - `cond-expand` is decided for Chez with Akku's feature list. `(library X)`
    is true for R7RS-small, `(rnrs ...)`, `(chezscheme ...)` and `(srfi ...)`.
  - `begin` bodies are spliced in.
  
  The standard libraries (`(scheme base)`, ...) come from the `akku-r7rs`
  package, which the index already lists as a dependency.
- **One deliberate difference: library-level `include`, `include-ci` and
  `include-library-declarations` are inlined** at conversion time, relative to
  the `.sld` file. Akku instead keeps `(include ...)` and resolves it at
  expansion time through a global table in `(akku metadata)`. Inlining has no
  global keyed lookup, nothing to copy, and the same result. chun still
  generates `(akku metadata)` (akku-r7rs imports it): `installed-libraries` is
  filled in, and `installed-assets` is empty. **Consequence:** an `(include
  ...)` used *inside a `begin` body* (rare) fails at expansion with akku-r7rs's
  "include is missing from (akku metadata)".
- **Reader.** Chez's reader lacks a few R7RS spellings, so a lexical pre-pass
  (aware of strings, comments and block comments) rewrites:
  - `#u8(` → `#vu8(`;
  - `#\null` and `#\escape` → `#\nul` and `#\esc`;
  - `|sym|` symbols, including R7RS `\|`, `\x41;`, `\n` and similar escapes,
    → R6RS identifiers with `\xHH;` escapes. Chez has no `\|` inside `|...|`
    and reads library files in a mode without `|...|` at all.
  
  Converted files are pretty-printed without `#n=` labels, because the reader
  shares objects such as `""`. Truly cyclic literals are refused.
- **Includes stay inside the package.** An include path that is absolute or
  contains `..` is refused, and chun does not unpack symlinks or hard links
  from archives. So a package cannot pull other files of the machine into
  its code at install time (and from there into built executables). Tested.
- Converted output goes to `<rel>.sls`, so `foo.sld` and `foo.sls` never
  collide. A package file `akku/metadata.*` that would shadow the generated
  `(akku metadata)` is an error. A library name part containing a tab or line
  break is refused (it would corrupt the driver-to-chun protocol).
- **A file that cannot be converted is skipped with a warning naming it**
  (packages ship tests and files for other systems). If that leaves the
  package with no libraries at all, install fails. An R6RS library of the same
  name in the same package wins over a converted one.
- **Known limitations, shared with Akku:**
  - R7RS self-evaluating vector literals (`#(1 2)` unquoted) are a syntax
    error in Chez.
- **Project code too** (chun-7e3, owner decision 2026-12-12):
  - `.sld` files in the project's library dirs are converted, before each
    `run`, `build` and `test`, into `.chun/r7/` at the path Chez derives from
    the library name. That dir is searched after `src/`.
  - Outputs are rewritten only when their content changes, so compiled
    objects stay fresh. Converted files whose source is gone are deleted.
  - In your own code a conversion error is an error (packages skip with a
    warning), and two files defining one library are refused.
  - Importing `(scheme ...)` without akku-r7rs gets a hint to
    `chun add akku-r7rs`.
  - Symlinked `.sld` files and directories are followed (as Chez follows
    symlinked `.sls`), with loop protection.
  - Errors: an empty library name; two names that differ only in case (they
    would share one file on macOS's case-insensitive disk); and any converter
    output chun does not recognize.
- **Concurrent commands** (review chun-01y).
  - Each `chun run`, `test` and `build` takes an exclusive lock on
    `.chun/lock` (`File::lock`, std) while it converts R7RS, prunes, and
    compiles imports.
  - `run` hands the lock to the driver, which compiles the program's imports
    and then closes it, before the program starts. A long-running program
    never blocks other commands.
  - Chez compiles each library to a per-process name and renames it into
    place. Two compiles of the same source differ, and a process that read
    one object half-way through and the other later fails.
  - Tested: 6 parallel `chun run` × 3 rounds on a fresh project; before the
    fix, 17 of 30 runs failed.
  - Pruning skips a temporary object (`<name>.tmp<pid>.so`) unless it is over
    an hour old (a crash leftover). Without this, a program compiling at run
    time (`eval` + `environment`) lost its object to another command's prune:
    12 of 48 runs failed in the verifier's reproduction, 0 of 48 with the fix.
- **Evidence.**
  - Offline test with a fixture: includes, include-ci, cond-expand, numeric
    names, a `(srfi N)` import, `#u8`, `#\null`, a `|a\|b\x41;|` symbol, a skipped
    broken file, and a skipped `.chibi.sld`. It runs and builds. A second
    test covers the review fixes: include escapes by `..`, by absolute path
    and through a symlink; `#;` datum comments; an R6RS-style
    `(library (name))` import; `.sld`/`.sls` collisions; metadata
    shadowing.
  - `just test-network` installs `(arvyy mustache)` with the real
    akku-r7rs, laesare and chez-srfi, then runs and builds it.
  - A spot check of 12 snow-fort packages: 6 import cleanly. 4 need SRFIs
    that chez-srfi does not provide (95, 112, 180) or a library missing from
    the package's declared dependencies. 2 define names they also import (an
    R6RS error, accepted by chibi). None of the failures was in conversion.

## D15. Static Linux binaries [decided]

Owner decision (2026-12-12): "they should run in any distro".

- **chun for Linux is built on Alpine** (`ci/musl-builder.Containerfile`):
  - Chez 10.4.1 built from the upstream release against musl 1.2.5;
  - Rust's musl target, which links statically by default;
  - so `chun` itself is one static ELF.
  
  The Debian/glibc builder is removed.
- **`chun build` outputs are static too.** chun ships musl's `libc.a`,
  `crt1.o`, `crti.o` and `crtn.o` in its embedded toolchain (≈2.5 MB). It
  links with the machine's own `cc`:
  
  `cc -static -nostdlib -no-pie crt1.o crti.o app_main.c blobs.S libkernel.a liblz4.a libz.a libc.a $(cc -print-libgcc-file-name) crtn.o`
  
  The distro's C library is never used, so a Debian, Fedora or Alpine
  machine with any C compiler produces the same kind of binary. This works
  because `app_main.c` includes no system headers (and `scheme.h` includes
  none). The compiler's runtime library (libgcc, or compiler-rt) supplies
  helpers such as aarch64 128-bit float operations used by musl's printf.
  Linking it is covered by the GCC Runtime Library Exception, with no
  conditions on the output. Missing compiler runtime: a clear error with a hint.
- **Licensing:** the per-build NOTICE gains musl's COPYRIGHT (MIT, verbatim
  from the 1.2.5 release; `third_party/musl/`) on Linux builds (D12).
- **macOS stays dynamic** against libSystem: Apple supports no static
  libc, and libSystem is on every Mac.
- **Minimum macOS = the build machine's** (owner decision, 2026-12-12; chun-gze).
  Homebrew's Chez is compiled for the macOS Homebrew built it on. So chun,
  and every program it builds, carries that version as its minimum: macOS 27
  here. A Mac on an older release refuses to launch them.
  - The owner chose this over pinning an older target. Apple drops old
    releases anyway, and a pin needs a Chez built from source.
  - A pin to macOS 11 was built and verified, then reverted (chun-i8d,
    chun-gze). If it's ever wanted: build Chez with
    `MACOSX_DEPLOYMENT_TARGET`, set the same for cargo, and link outputs
    with `-mmacosx-version-min`.
- **Evidence** (`just e2e-linux`, arm64):
  - chun is built in the musl builder and checked static (no `INTERP`, no
    `NEEDED`).
  - `chun init/run/test/build` runs in two clean images that have only a C
    compiler: Debian (glibc gcc) and Alpine (musl gcc). Both outputs are
    static and their NOTICE names musl.
  - Both outputs, and `chun --version`, run in an image built `FROM scratch`
    (no libc, no shell at all), in bare Alpine and in bare Debian.
  - `just test-linux` runs chun's whole test suite on Alpine.
- **x86_64 Linux** (chun-ktf.2, 2026-12-12): tested under Rosetta in
  podman.
  - `just builder-image amd64`, `just test-linux amd64` and
    `just e2e-linux amd64` run the same image, suite and done-check as
    linux/amd64. Without an argument they use the native architecture, as
    before.
  - Results: the full suite passed (14 + 19 + 8 + 15 + 11, network tests
    excluded). e2e passed: chun reports `Chez Scheme 10.4.1 ta6le`, its
    outputs are static, and they ran in scratch, Alpine and Debian.
  - No code changes were needed.
  - The native arm64 e2e was not rerun after the script change. A dry run
    (`ENGINE=echo`) shows identical commands, and the owner accepted that.
- **Intel macOS is untested and unsupported** for now: no x86_64 Mac and no
  Intel Chez build here.

## D16. Watch mode [decided]

Owner request, 2026-12-12 (chun-4ud).

- `chun run --watch [file] [args]` and `chun test --watch [...]` start the
  command as a child process and restart it when a watched file changes.
- **Watched files:** Scheme sources (`.ss .sls .sld .scm .sch .sps .sc`),
  `chun.toml` and `chun.lock`, under the project root. Hidden dirs (`.chun`,
  `.git`) and `build`, `dist`, `target` and `node_modules` are skipped.
  Outside a project, `run --watch file` watches the file's directory.
- **Polling, not OS file events** (kqueue/FSEvents/inotify through the
  `notify` crate). Every watched file is stat'ed every 300 ms, then chun
  waits 100 ms for a burst of saves to settle.
  - This needs no dependency and behaves the same on macOS, Linux and
    mounted file systems.
  - Measured: an idle watcher uses about 0.2% CPU.
  - Above 20,000 files chun warns that changes may be noticed late.
  - Revisit with `notify` if someone watches huge trees.
- **Restart:** the child is killed (SIGKILL) and started again. chun prints
  `[chun] <file> changed; restarting`, and `[chun] exited with code N;
  waiting for changes` when the child finishes on its own.
  - Ctrl-C stops both chun and the child, since they share the terminal's
    process group.
  - Killing only the watcher with `kill` leaves a running child behind.
- Like Bun's `--watch`, this is a full process restart, not `--hot` (which
  reloads code in place).

## D17. Continuous integration [decided]

GitHub Actions (chun-ktf.3, 2026-12-12), in `.github/workflows/ci.yml`.

- **Every push and pull request:**
  - macOS arm64 (`macos-15`, Homebrew Chez): `just check` and
    `just spike-test`.
  - Linux x86_64 (`ubuntu-24.04`) and arm64 (`ubuntu-24.04-arm`), on native
    runners with no emulation. Each builds the Alpine/musl builder image
    (cached between runs with buildx), then runs `just test-linux` and
    `just e2e-linux`.
- **Weekly, and on demand:** the real Akku index tests
  (`just test-network`). They depend on someone else's server, so they
  don't gate pushes.
- **No job is allowed to fail.** If Homebrew moves past Chez 10.4.1, the
  macOS job fails loudly at build.rs's version check (D3), as intended.
- **`ENGINE`** chooses the container tool for the Linux recipes: podman
  locally, docker in CI. The e2e script also writes a `Dockerfile`, because
  docker doesn't read `Containerfile`.
- **First green run:**
  https://github.com/lesliesrussell/chun/actions/runs/49049970833


## D18. Release pipeline [decided]

<!-- chun-ktf.4 -->
GitHub Actions (chun-ktf.4, 2026-12-13), in `.github/workflows/release.yml`.

- **Trigger:** pushing a `v*` tag. A manual run (workflow_dispatch) is a
  dry run: it does everything except publish, and keeps the archives as
  workflow artifacts.
- **Gate first:** the tag must be `v<Cargo.toml version>`, and CHANGELOG.md
  must have a dated `## [X.Y.Z] - YYYY-MM-DD` section. That section becomes
  the release notes (`ci/release-notes.sh`). So the release commit sets the
  date, and an "unreleased" heading can't be shipped by accident.
- **Targets:** Rust triples, so names are unambiguous and match what
  Homebrew and installers expect: `aarch64-apple-darwin`,
  `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`. Each target is
  built on a native runner. The release job reruns the tests (`just check`,
  or `just test-linux` plus `just e2e-linux`) instead of trusting an
  earlier CI run.
- **Archive:** `chun-VERSION-TARGET.tar.gz` holds one directory with `chun`,
  NOTICE, LICENSE, README.md and THIRD-PARTY-LICENSES (cargo-about, D12),
  owned by root and not the build user. Each has a `.sha256`, and the
  release also carries a combined `SHA256SUMS` (`ci/package.sh`).
- **Smoke test:** before upload, each archive is checked against its
  checksum and its file list, then the unpacked `chun` runs
  `init`, `run`, `test` and `build` with no Chez on PATH (`ci/smoke.sh`). On
  macOS, Homebrew's Chez is unlinked first.
- **0.x is a GitHub prerelease.** The macOS archive is built on
  `macos-15`, so it needs macOS 15 or newer (D15). Homebrew (chun-ktf.5)
  builds from source instead. The macOS smoke test fails if `chun` or the
  program it builds links anything outside `/usr/lib` and `/System`.
- **A manual run never publishes,** even when started on a tag: publishing
  needs a tag push event.
- **Not signed or notarized.** macOS quarantines a downloaded binary.
  Homebrew avoids that for macOS users. Signing needs an Apple Developer
  account, and is not part of 0.1.0.

## D19. Embedded standard libraries and JSON [decided]

- Standard library sources ship inside chun. Run, test and build materialize
  them under the active object root while holding the existing compile lock.
  Chez compiles them through its normal import machinery, so a build can use
  whole-program optimization, include just the libraries it needs, and keep
  working with the petite launcher. The existing test-reporting library
  remains registered in the driver boot image.
- JSON is implemented in Scheme. A dedicated reader enforces JSON syntax and
  reports zero-based character offsets. Arrays are vectors and objects wrap
  ordered lists of string-keyed pairs, preserving member order and duplicate
  keys. Booleans use Scheme booleans and the symbol `null` represents JSON
  null. Integers are exact and decimal and exponent forms use Chez flonums.
  The parser rejects numeric overflow and unpaired UTF-16 surrogate escapes.
  Parsing and serialization cap nesting at 512 levels.

## D20. Synchronous SQLite and static native entry points [decided]

- Both chun and its generated executables link the same SQLite archive.
  Source builds use Alpine's sqlite-dev/sqlite-static packages and Homebrew's
  sqlite formula, with CHUN_SQLITE_PREFIX for alternate build prefixes.
  The Chez heap-init hook registers the FFI entry points by name. A small C
  archive holds that registration and the C-only SQLite macros. The app
  launcher still compiles without platform headers. See the upstream SQLite
  public domain dedication at https://sqlite.org/copyright.html.
- SQLite is synchronous on the Scheme caller. Connections disable auxiliary
  SQLite workers through SQLITE_LIMIT_WORKER_THREADS and disallow setting
  PRAGMA threads, so running a query never starts a separate I/O worker.
- Scheme records track open database and statement handles. Closing with
  live statements is an error, so callers can finalize them and retry.
  Statements carry one SQL command, bind positional values with copies and
  reset after every query. Results are lists of rows with ordered column-name
  pairs, preserving duplicate column names. Database text preserves embedded
  NULs. Transactions use BEGIN/COMMIT with unwind cleanup and reject nesting.
- Both default and petite launchers register the same native functions.

## D21. One networking loop and HTTP/1 server [decided]

- libuv provides the shared TCP event loop, cross-platform readiness, and
  write completion. It replaces separate blocking socket workers for server
  connections and avoids distinct kqueue and Linux implementations. The
  existing Rust package downloader is independent of application networking.
- A small C adapter owns libuv handle/request memory and copies queued writes.
  Scheme consumes events after uv_run returns, without calling Scheme from a
  native callback. Reads and writes advance one operation at a time per
  connection. Scheme owns HTTP framing and dispatch.
- Requests use HTTP/1.0 or 1.1 with a single request per connection. Header
  fields are ordered lowercase name/value pairs. Ambiguous body framing
  (multiple Content-Length fields or transfer encoding plus length) is
  rejected. Requests have a 32 KiB header limit and a 1 MiB decoded body limit.
  Chunked request bodies are accepted, and HTTP/1.1 streams use chunked
  encoding. HTTP/1.0 streams end with connection close.
- Responses carry status, headers and bytes, text or a zero-argument body
  producer. A producer advances after the previous write completion. The
  server writes its own framing headers. Routers match in declaration order,
  splitting paths before decoding so an escaped slash stays in its segment.
- The libuv archive and headers come from Alpine or Homebrew, following the
  SQLite packaging approach. See https://docs.libuv.org/en/v1.x/loop.html
  and https://www.rfc-editor.org/rfc/rfc9112 for the underlying contracts.

## D22. WebSocket upgrades from HTTP handlers [decided]

- Upgrade descriptors switch an existing TCP connection over to a WebSocket
  session once the HTTP handshake write completes. The session gets any
  bytes received after the HTTP request, so a frame is not lost when the
  handshake and the frame arrive together.
- The WebSocket handshake uses OpenSSL's SHA1 and Base64 functions over the
  RFC 6455 challenge, which is a protocol identifier and provides no
  authentication. Application authentication and Origin checks belong in the
  HTTP handler. The OpenSSL crypto archive is statically linked.
- Scheme validates masking, frame lengths, control frames, text UTF-8 and
  fragmented messages. Ping/pong and close frames are handled by the session
  while the application receives complete text and binary messages.
- A 1 MiB per-session queue and write completions provide backpressure.
  Individual sends report admission; room publication reports the count
  admitted, including the sender when subscribed. Room tables are explicit
  Scheme objects, and closing a connection removes all its subscriptions.
- A server-initiated close waits for the peer's close frame for up to five
  seconds on the shared timer queue. The close callback receives the peer's
  code and reason, or 1006 when the connection ends without a close frame.

## D23. Outbound HTTP on the shared dispatcher [decided]

- The dispatcher routes each libuv event to the handler for its socket or timer.
  Connect, writes and reads are asynchronous. DNS uses libuv's shared resolver
  worker pool, with no application-owned worker threads or second loop.
- Fetch creates a pending response. On a command-line program, await-response
  drives the shared loop. Inside serve, return the pending response (optionally
  mapped with response-then) to leave the loop available to other connections.
  An integration test fetches from the same listening server.
- One libuv deadline spans DNS, connect, redirects and reading the body.
  HTTP/1 responses support fixed-length, chunked and end-of-stream framing.
  Each response body is buffered within a bounded receive limit.
- Follow up to 20 redirects by default. Also support manual and error modes.
  Follow 307/308 without rewriting the request, and rewrite POST on 301/302
  and non-HEAD requests on 303 to GET, dropping their entity. Strip Cookie,
  Authorization and Proxy-Authorization on origin changes.

## D24. Verified HTTPS in the static runtime [decided]

- OpenSSL 3 handles TLS on the same libuv TCP connections as HTTP and
  WebSocket. A native adapter moves encrypted records through memory BIOs
  and reports the existing plaintext read/write events to Scheme. Handshake
  and write progress use the shared loop. Server handshakes have a 10-second
  deadline, and client handshakes share the fetch deadline.
- TLS 1.2 is the minimum. HTTPS clients require certificate chain and
  hostname or IP verification, with SNI for DNS names. The default trust
  store is a pinned Mozilla CA PEM bundle, embedded in both chun and
  generated programs. This works without /etc/ssl and without inheriting a
  build machine's local trust additions. Applications can explicitly supply
  a private PEM trust bundle. Server contexts take PEM chain and key paths.
- Linux links both OpenSSL archives statically into CLI and generated
  programs. macOS uses the same static runtime dependencies alongside
  Apple's system libraries. The native setup is shared by both launchers,
  so TLS and all other modules are available with --petite.
- The Linux e2e keeps the original static shell-program check and adds the
  example API, built from a fresh chun init with both glibc and musl system
  compilers. It exercises HTTP, WebSocket, SQLite, JSON and an outbound
  HTTPS request in scratch, Alpine and Debian. HTTPS uses a deliberately
  public localhost fixture key and explicit trust for deterministic tests.
  Separate TLS tests reject the test certificate with default trust and
  reject a mismatching hostname even with explicit trust.
- Container checks pass the builder's platform to application builds and
  runtime containers. This keeps the native run reliable after an emulated
  run has pulled a different architecture under the same base image tag.

## D25. Direct Git dependencies [decided]

- A dependency is an Akku range or a Git source with a URL, one optional
  selector (tag, branch, or full commit revision), an optional package
  subdirectory, and an optional signing fingerprint. An omitted selector
  means the remote's default branch. CLI ref names resolve to a tag or
  branch, with an error when both exist. The gh shorthand expands to HTTPS.
  Private repositories use the user's system Git authentication.
- Resolve Git sources by commit, read chun.toml first and then Akku.manifest
  as data, and use src with a warning when neither exists. Reuse Akku's
  library placement and R7RS conversion. Resolve mixed graphs deterministically
  and report conflicting requirements with their origins. Git selectors
  identify sources directly, without version range solving.
- Keep the Akku-only version 1 lock format readable and writable. Use
  version 2 for mixed or Git-only locks. Each Git entry records its URL,
  requested selector, resolved commit, canonical tree SHA-256, optional
  subdirectory and fingerprint, and resolved dependency names. An entry's
  concrete source is independent of how the user found it, so a future shelf
  can supply the same Git source.
- Store verified Git content in the per-user cache by tree SHA-256. The hash
  covers sorted paths, file bytes, executable bits and symlink targets,
  independent of timestamps and checkout configuration. Read tracked objects
  through system Git with argument vectors. Reject path traversal and links
  escaping the package root. The cache uses private directories and rejects
  corrupt content on use. Reject gitlinks inside the package and a
  .gitmodules file at the package root. For subdir dependencies, use
  repository-root metadata to explain in-scope gitlinks and ignore sibling
  gitlinks. Legacy empty directory markers outside the package contribute
  only their paths and directory type to the hash. Stage all Git snapshots
  until the graph passes these checks. Read bounded .gitmodules blobs for
  diagnostics with includes disabled. Recursive cloning has a history of
  security bugs and Chez packages rarely need submodules. A future design
  could offer explicit opt-in. Treat manifests, hooks and build scripts
  as data.
- A warm locked install verifies content locally. An offline cache miss
  identifies the dependency and URL. On a cold online install, resolve the
  selector and fail if it moved or disappeared, then verify the pinned
  content before use. Outdated checks the remote explicitly. Update can
  accept a changed selector. This extends D10's covered-lock behavior to Git.
- A named update holds every unmentioned lock entry in full, including Akku
  archive URL, checksum and dependency edges. If a held entry must change,
  report the conflict. An explicit --all releases all holds. Keep the
  existing bare update invocation as an alias for updating all packages.
- Trust exact repository URLs in the root chun.toml. On first use show the
  URL, commit and tree hash and require confirmation or --yes. A fingerprint
  requires a valid signature on the selected tag or commit from that key.
  This uses the user's OpenPGP keyring or SSH allowed signers configuration.
  Akku index signature verification continues to apply to Akku dependencies.
- Remove prunes the locked graph, tree displays each concrete source, and
  cache list and clean manage the shared package cache. Local bare Git
  fixtures exercise resolution and cache behavior without network access.
